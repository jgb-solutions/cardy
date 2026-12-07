# Calling Speed from an app

## Who calls Speed

Only an app's **server** calls Speed: a Cloudflare Worker or a Bun app, holding `SPEED_URL` and `SPEED_TOKEN` as secrets.

- **Websites** call it from the server, in the route loader that builds the page's `<head>`, through the app's oRPC procedure (the website's server function calls the procedure in-process, as for everything else).
- **Mobile apps** never call Speed and never hold a token. They call their site's oRPC procedure (e.g. `shareCard`) over `/api/rpc`, which calls Speed.
- Browsers never call Speed.

```
page loader / mobile app ──▶ app's oRPC procedure ──▶ cache (request → URL) ──miss──▶ Speed (deadline) ──▶ URL
                                                                     └─ error or timeout ─▶ default card
```

## The client

Generate a client from the protos in `proto/` with any gRPC or gRPC-Web toolchain. For TypeScript, [Connect-ES](https://connectrpc.com/docs/web/) v2 with its gRPC-Web transport runs on Cloudflare Workers, Bun, Node and Deno; `packages/harness` in this repo is a minimal working example (`bun run generate` builds it with buf and protoc-gen-es). Keep the URL and token out of the client code: the app passes `SPEED_URL` and `SPEED_TOKEN` in.

## Settings in each app

| Variable | Value |
|---|---|
| `SPEED_URL` | where Cardy listens, e.g. `https://cardy.example.com` (an app on the same Docker network can use `http://cardy:8080`) |
| `SPEED_TOKEN` | the app's own token ([KEYS.md](KEYS.md)); a secret, never in code |

## Three rules

1. **Short deadline.** 1500 ms for a call made while a page is rendering, 3 s from a background job. A first-time card takes a render (see the load test numbers in the PR); a known card answers in a few ms. When the deadline passes, Speed still finishes drawing and storing the card, so the next view gets it.
2. **Fall back to the default card.** Any error or timeout gives the app's static share image (`branding/share-1200x630.png`, served by the app itself). A page must never fail or wait longer because of Speed. Log the error code (not the request) and move on.
3. **Cache request → URL.** Cache the answer under a key built from the request (e.g. `sharecard:v1:<locale>:<format>:<template>:<sha256 of the fields>`), so most page views make no call at all:
   - Workers: KV (`expirationTtl` 30 days), or the Cache API for a per-colo cache.
   - Bun apps: the app's SQLite (a `share_cards` table) or an in-memory LRU.
   - Cache a fallback only briefly (60 s), so an outage costs one call a minute per page, not one per view; real Speed answers get the long TTL.

   URLs never change content (a design change makes new URLs), so a long TTL is safe; after a design change the cache simply ages out to the new design.

## Example (oRPC procedure on a Worker)

```ts
// packages/core: the procedure the website and the mobile app both use.
export const shareCard = os
  .input(ShareCardInput)
  .handler(async ({ input, context }) => {
    const cacheKey = `sharecard:v1:${await sha256(JSON.stringify(input))}`;
    const cached = await context.env.CACHE.get(cacheKey);
    if (cached) return JSON.parse(cached) as ShareCard;
    try {
      const res = await context.speed.socialCards.getCard(toSpeedRequest(input), { timeoutMs: 1500 });
      const card = { url: res.url, width: res.width, height: res.height };
      await context.env.CACHE.put(cacheKey, JSON.stringify(card), { expirationTtl: 60 * 60 * 24 * 30 });
      return card;
    } catch (error) {
      console.warn("share card fallback", ConnectError.from(error).code);
      return DEFAULT_SHARE_CARD; // { url: "/share-1200x630.png", width: 1200, height: 630 }
    }
  });
```

The page's head then sets `og:image`, `og:image:width`, `og:image:height`, `og:image:type` (`image/png`) and `twitter:image` from the result.

## Which format where

| Format | Size | Use |
|---|---|---|
| `LINK` | 1200×630 | `og:image`, `twitter:image`, and the share buttons' image (every page) |
| `SQUARE` | 1080×1080 | feed posts (Instagram, Facebook) |
| `PORTRAIT` | 1000×1500 | Pinterest pins (`data-pin-media`) |
| `STORY` | 1080×1920 | stories and reels |

Only `LINK` is drawn today; the others answer `UNIMPLEMENTED` (fall back as for any error).

## Stream frames (straight from Speed, behind Cloudflare's cache)

Clips are temporary, so they live on Speed's disk. Pages load them **straight from Speed's public read-only route** through Cloudflare's cache: a view runs no Worker and no app code, and a page never waits on a decode. Speed fetches nothing: the app's backend fetches the stream when Speed asks. Full contract: [API.md](API.md#stream-frames-speedstreamframesv1streamframesservice).

```text
<img src="https://<speed host>/frames/<app>/<channel>/still.webp">
      ──▶ Cloudflare cache ─hit─▶ image
              │ miss
              ▼
         Speed (disk): FRESH 200, max-age = time left
                       STALE 200 (old clip), max-age 60  ─┐ marks the channel
                       MISSING 404, max-age 60 → logo    ─┘ "wanted"
app backend, every minute:
   NextClips ──▶ leased ids (daily cap, ≥ 30 min per channel)
   for each: app egress fetches ~3 s of HLS ──bytes──▶ ExtractClip
             (fetch failed: ReportFailure)
```

What the app builds:

- **Show it, with the logo as fallback.** `<img src="https://<speed host>/frames/<app>/<channel>/still.webp" onerror="this.onerror=null; this.src='<logo>'">` on the web; React Native `<Image source={{ uri }} onError={() => setUri(logo)} />`. Set `width` and `height` (640×360 or smaller, 16:9 for most channels) to reserve space. **The still on channel grids, the loop (`loop.webp`) only in the player** (15–30 times larger; also keep the still for slow networks and `prefers-reduced-motion`). The page's CSP needs the Speed host in `img-src`.
- **Register the online channels.** `SetChannels` with the ids of every channel that is online: at startup, after each catalog sync, and whenever `NextClips` answers `registered = 0` (Speed restarted). Only registered ids are ever regenerated; channels the app knows are geo-blocked or offline stay out of the list and keep the logo.
- **Refresh on Speed's schedule.** A cron every minute calls `NextClips({ max: 5 })`. For each id: fetch the channel's playlist through the app's egress, pick the variant nearest 640 wide, take the last 1–4 segments covering ~3 s (≤ 8 MiB in all, 10 s fetch timeout; for fragmented MP4 also the `EXT-X-MAP` init section), and call `ExtractClip` with a **15 s deadline** within 10 minutes of the lease. If the fetch fails (offline, geo-blocked, too slow), call `ReportFailure` so the channel backs off. Ignore `ABORTED` `in_progress`; on `RESOURCE_EXHAUSTED` retry once later in the 10 minutes. Nothing to purge: the new clip's 404 or stale answer was cached for 60 s only.
- **Speed fetches nothing.** The app's allow-list and geo rules apply to the stream fetch; Speed never sees a stream URL.
- **Cost.** Viewing: 0 Worker requests. Each regeneration: the app's egress fetches (about 3–4 requests: playlist, variant playlist, 1–2 segments). The global cap (`FRAMES_PER_DAY`, 500 by default) bounds both.
- **Secrets.** One token for the app in `SPEED_TOKENS` ([KEYS.md](KEYS.md)); only the backend that calls `SetChannels`/`NextClips`/`ExtractClip` holds `SPEED_URL` and `SPEED_TOKEN`. Pages need no token.

## Adding an app

1. For social cards: a theme for the app in `src/socialcards/render/` (colours, logo in `brands/<app>/`, layout), with golden tests. Until then the app gets `FAILED_PRECONDITION`. Stream frames need no theme.
2. A token ([KEYS.md](KEYS.md)).
3. In the app: a generated client, a server-side function like the one above, and `SPEED_URL` and `SPEED_TOKEN` as secrets.
