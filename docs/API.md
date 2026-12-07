# API

Speed speaks gRPC and gRPC-Web (not the Connect protocol) on one port (8080), over HTTP/2 or HTTP/1.1. Each feature has its own proto package, `speed.<feature>.v1`, under `proto/`.

## Every call

- **Auth.** `authorization: Bearer <token>`. The token says which app is calling ([KEYS.md](KEYS.md)); there is no app field in any request. No token, or an unknown one: `UNAUTHENTICATED`. No RPC answers without a valid token. The one exception is not an RPC: the read-only `GET /frames/…` route for stream clips ([below](#public-route-get-framesappchannel_idloopwebp-and-stillwebp)), which only reads files Speed made.
- **Limits per app.** 100 calls a second (burst 200) for every call, and 10 renders a second (burst 30) for calls that draw something new. Over the limit: `RESOURCE_EXHAUSTED`. Back off and use your fallback.
- **Size.** Requests over 16 KiB are refused (`RESOURCE_EXHAUSTED` from the transport); stream frames' `ExtractClip` takes up to 8 MiB + 320 KiB (segments, init section and framing).
- **Deadline.** The server cuts a call off after the larger of the render timeout and 2 × the frame timeout, + 2 × storage timeout + 2 s (32 s by default). `GetClip` reads a local disk and answers in milliseconds. Clients should set their own, much shorter, deadline ([CLIENTS.md](CLIENTS.md)).
- **Errors** name the field and the rule (`emoji.title: too long`), never the value.

## Social cards: `speed.socialcards.v1.SocialCardService`

Contract: [`proto/speed/socialcards/v1/social_cards.proto`](../proto/speed/socialcards/v1/social_cards.proto) (frozen: fields are only ever added).

### `GetCard(GetCardRequest) → GetCardResponse`

Returns the URL of the card for these parameters, making it first if needed.

**Request**

| Field | Type | Rules |
|---|---|---|
| `locale` | `Locale` | `EN`, `FR`, `ES`, `HT`; unspecified means `EN`. Every text field arrives already in this language |
| `format` | `CardFormat` | `LINK` 1200×630 (og:image, twitter:image); `SQUARE` 1080×1080; `PORTRAIT` 1000×1500 (Pinterest); `STORY` 1080×1920. Unspecified means `LINK`. Only `LINK` is drawn today; the others answer `UNIMPLEMENTED` |
| `template` | oneof | exactly one of `emoji`, `page` |

`EmojiCard` (a page about one emoji):

| Field | Rules |
|---|---|
| `emoji` | required; one emoji (ZWJ, keycap, flag and tag sequences included), at most 16 code points, and one Speed has artwork for |
| `title` | required, 1–80 characters |
| `subtitle` | optional, up to 160 characters |
| `label` | optional, up to 40 characters (e.g. the category) |
| `address` | optional page address for the footer, shown instead of the app's domain (see below) |

`PageCard` (home, category, list pages):

| Field | Rules |
|---|---|
| `title` | required, 1–80 characters |
| `subtitle` | optional, up to 160 characters |
| `emoji` | 0–4 emoji, each as `EmojiCard.emoji` |
| `address` | optional page address for the footer, shown instead of the app's domain (see below) |

`address` (both templates) is the page's own address without a scheme, e.g. `example.com/ht/emoji/firecracker`: up to 80 characters, no spaces, starting with a host name (dot-separated labels of letters, digits and `-`). The host is lower-cased and a bare trailing `/` dropped, so `Example.com/` and `example.com` give the same card. It is part of the card's key; leaving it empty keeps the keys cards had before the field existed. The address prints on one line at the largest size that fits, from 26 px (the domain's size) down to 18 px. If no size fits, it prints on two lines at the largest size, again 26 px down to 18 px, where both lines fit: broken after the last `/` (so the page's slug stays whole) or, when that doesn't fit, after the `/` or `-` that balances the lines best, never inside a word. If no break fits either (one long word), it goes back to one line, shrunk down to 12 px; at 12 px it prints as is, even if wider than the footer. An address is never cut with "…".

Titles (both templates) print at the largest size at which they fit without breaking a word: 76 or 68 px on up to two lines, then 60, 54, 48 and 42 px on up to three. Only a title too long even at 42 px ends with "…".

All text is trimmed and put in Unicode NFC, so the same words give the same card however the caller's platform composed them. Control characters, bidi overrides and isolates, zero-width characters and BOMs are refused. Emoji typed inside text fields are not drawn; use the emoji fields.

The app picks the look: colours, logo and fonts live in Speed (`src/socialcards/render/`), never in the request. An app with no theme yet gets `FAILED_PRECONDITION`.

**Response**

| Field | Meaning |
|---|---|
| `url` | Public HTTPS URL of the stored PNG, on the bucket's own domain. Use it as `og:image` |
| `width`, `height` | Pixel size, for `og:image:width` and `og:image:height` |
| `content_type` | `image/png` |
| `created` | `true` when this call drew and stored the card; `false` when it already existed |
| `key` | Storage key, `<app>/socialcards/<format>/<locale>/<hash>.png` ([STORAGE.md](STORAGE.md)) |

The same request always gives the same `key` and `url`, until that app's template gets a new design version (then the next call draws the new design under a new key).

**Codes**

| Code | When |
|---|---|
| `UNAUTHENTICATED` | missing or unknown token |
| `INVALID_ARGUMENT` | a field breaks a rule above |
| `FAILED_PRECONDITION` | the calling app has no card theme |
| `UNIMPLEMENTED` | a format not drawn yet |
| `RESOURCE_EXHAUSTED` | call or render rate limit, or request too large |
| `DEADLINE_EXCEEDED` | the render took longer than its timeout (5 s) |
| `UNAVAILABLE` | storage is down or slow, or Speed is shutting down |
| `INTERNAL` | the render failed; reported to the error tracker when `SPEED_SENTRY_DSN` is set |

For every code except `INVALID_ARGUMENT`, use the default card and try again on a later page view.

### Example (TypeScript, a Connect-ES client generated from the protos)

```ts
const res = await speed.socialCards.getCard(
  { locale: Locale.FR, format: CardFormat.LINK, template: { case: "emoji", value: { emoji: "😂", title, subtitle, label } } },
  { timeoutMs: 800 },
);
// <meta property="og:image" content={res.url}> + og:image:width/height
```

See [CLIENTS.md](CLIENTS.md) for the full pattern with caching and the fallback card.

## Stream frames: `speed.streamframes.v1.StreamFramesService`

Contract: [`proto/speed/streamframes/v1/streamframes.proto`](../proto/speed/streamframes/v1/streamframes.proto) (frozen once an app uses it: fields are only ever added).

A short silent loop (animated WebP, about 3 s) and a still of a live channel, for its tile and player poster. Temporary output, so it lives on Speed's local disk, never in the bucket ([STORAGE.md](STORAGE.md#stream-clips-on-disk)): one loop and one still per channel, fresh for 30 minutes (`FRAME_TTL_SECS`).

Viewers load both **straight from Speed's public read-only route**, behind Cloudflare's cache, so a view runs no Worker and no app code. **Speed fetches nothing**: a stale or missing clip marks the channel as wanted; the app's backend asks `NextClips` once a minute which channels to refresh, downloads ~3 s of each stream through its own egress and sends the bytes. Idle channels cost nothing. A global daily cap (`FRAMES_PER_DAY`, 500 by default, for all apps) and at least 30 minutes between two regenerations of one channel bound the work and the app's egress.

```text
viewer → GET /frames/<app>/<channel>/loop.webp → Cloudflare cache ─hit→ image
                                                     │ miss
                                                     ▼
                       Speed reads its disk: FRESH → 200, max-age = time left
                                             STALE → 200 old clip, max-age 60 ─┐
                                             MISSING → 404, max-age 60 ────────┤ marks "wanted"
                                       (the page shows the logo: onerror)      │ (registered ids,
                                                                               ▼  limited per IP)
 app backend, every minute: NextClips → leases (daily cap, 30 min per channel)
                            → fetch ~3 s of HLS → ExtractClip (or ReportFailure)
```

### Public route: `GET /frames/<app>/<channel_id>/loop.webp` and `/still.webp`

No token. The one unauthenticated route on the public port, and it only reads: it never decodes, never writes a clip and never fetches. `GET` and `HEAD` only.

- `<app>` is an app name with a token on this server (e.g. `tvapp`); `<channel_id>` is checked like every channel id (1–64 characters of `a-z 0-9 . _ -`); the file is `loop.webp` or `still.webp`. The raw path is checked, with no percent-decoding, so anything else (`%2e%2e`, upper case, an extra segment) is a 404 before the disk is touched. The file read is always `FRAMES_DIR/<app>/<hash of the id>/<fixed name>`.
- **Fresh** (younger than 30 minutes): `200`, `image/webp`, `Cache-Control: public, max-age=<seconds left>`.
- **Stale** (up to a day old): `200` with the last good clip and `max-age=60`; the channel is marked wanted.
- **Missing** (none, or over a day old), an unknown app or a bad path, or stream frames off: `404`, empty, `max-age=60`. Pages show the channel's logo (`<img onerror>`, React Native `<Image onError>`). A missing clip of a valid path is marked wanted.
- **Any query string:** `404`, empty, `no-store`, without touching the disk. A clip's address never has one; with the Cache Rule ignoring the query string, Cloudflare answers a cached clip anyway.
- **Disk error**: `503`, `no-store`.
- **Revalidation:** clips carry `ETag` and `Last-Modified`; a matching `If-None-Match` (or `If-Modified-Since`) gets `304` with the same `Cache-Control` and no body, so Cloudflare refreshes an expired copy without fetching it again.
- Every answer carries `X-Content-Type-Options: nosniff`, `Cross-Origin-Resource-Policy: cross-origin` and `X-Robots-Tag: noindex`.

**Wanted marks** count only for ids the app registered with `SetChannels`; each channel sits in the queue once. They are limited per client IP (`CF-Connecting-IP`, else the TCP peer): a burst of 60, then one a second. Marks past that are dropped, the answer is the same.

Use the still on channel grids and the loop only in the player (it is 15–30 times larger).

### `GetClip(GetClipRequest) → GetClipResponse`

The same read as the public route, for the app's own server (gRPC). Reads the disk; never decodes and never waits on a decode (a few ms). Counts against the per-app call rate only. A stale or missing clip marks the channel as wanted.

| Field | Type | Rules |
|---|---|---|
| `channel_id` | string | required; the app's own id for the channel, 1–64 characters of `a-z 0-9 . _ -` |
| `variant` | enum | `VARIANT_LOOP` (animated WebP) or `VARIANT_STILL` (WebP of the loop's first frame) |

| Response field | Meaning |
|---|---|
| `state` | `FRESH` (younger than the TTL), `STALE` (older, up to a day: the last good one), `MISSING` (none, or over a day old) |
| `image` | `image/webp` bytes; empty when `MISSING` |
| `max_age_seconds` | Cache lifetime for this answer: the time left in the TTL when `FRESH`, 60 when `STALE` or `MISSING` |
| `captured_at` | When the clip was made (Unix seconds); 0 when `MISSING` |

### `SetChannels(SetChannelsRequest) → SetChannelsResponse`

`{ channel_ids }`: the app's online channels, 0 to 20,000 ids (duplicates ignored), replacing the previous list. Only these can be marked wanted and leased; an empty list stops all regeneration for the app. The list lives in memory: send it at startup, after each catalog sync, and whenever `NextClips` answers `registered = 0` (Speed restarted). Answers `{ registered }`, the number of distinct ids.

### `NextClips(NextClipsRequest) → NextClipsResponse`

`{ max }` (1–20). Hands out leases: up to `max` wanted channels to regenerate now, oldest want first, skipping channels whose clip is fresh and channels inside their minimum interval. Call it about once a minute.

| Response field | Meaning |
|---|---|
| `channel_ids` | Channels leased to the caller now (maybe none). For each: fetch ~3 s of the stream and call `ExtractClip` within 10 minutes, or `ReportFailure` |
| `registered` | Ids registered for the app; `0` means send `SetChannels` again |
| `regenerations_left_today` | Leases left today (UTC) under the global cap, for all apps |

**Leases.** Each lease counts against the daily cap (`FRAMES_PER_DAY`; the count survives restarts in `FRAMES_DIR/.budget`). The cap is spread through the day (by any hour only that hour's share, unused leases carried over), and channels asked for by two viewers or more (distinct IPs), or by the app's own `GetClip`, are leased before channels only one viewer asked for. Over the cap, no leases until midnight UTC (over the hour's share, until the next hour): wanted channels stay queued and pages keep the logo or the stale clip. After a lease, the channel gets no other for 30 minutes (the TTL). After failures of the stream (no frame, a decode timeout, or `ReportFailure`) the wait grows: 30 minutes for the first two, then 1, 2, 4 … hours, up to 12; a success resets it. Speed's own errors (disk, ffmpeg won't start, encode, shutdown) count as no failure: the lease reopens for a retry. A lease stays open 10 minutes for `ExtractClip`.

### `ExtractClip(ExtractClipRequest) → ExtractClipResponse`

| Field | Type | Rules |
|---|---|---|
| `channel_id` | string | as above |
| `segments` | repeated bytes | 1 to 4 consecutive media segments of one variant, in order, 8 MiB in all. MPEG-TS (`.ts`, also M2TS), or fragmented-MP4 fragments (`.m4s`); all the same container, recognised by their first bytes |
| `init_segment` | bytes | fragmented MP4 only: the playlist's `EXT-X-MAP` init section, up to 256 KiB |

Video only: H.264, HEVC and MPEG-2; the first video stream is used, audio and subtitles ignored. Speed reads up to 3 s at 10 fps, fitted in 640×360 (never enlarged). Pick the variant nearest 640 pixels wide: larger ones only cost the app bandwidth and Speed decode time.

| Response field | Meaning |
|---|---|
| `loop` | The new animated WebP: from the first frame that is neither black nor flat, up to 30 frames at 100 ms, looping forever |
| `still` | WebP of the loop's first frame |
| `width`, `height` | Pixel size of both |
| `captured_at` | When it was made (Unix seconds) |
| `max_age_seconds` | The TTL (1800): cache both for this long |

The new files replace the old ones atomically (write, then rename): readers see the old clip or the new one, never half. Needs an open lease from `NextClips` for the channel (else `FAILED_PRECONDITION` `no_lease`). If a clip younger than a minute is already on disk, it is returned without decoding, without a lease and without spending the hourly limit. Only one extract per channel runs at a time; another gets `ABORTED` `in_progress`. The work runs in its own task, so it finishes and is stored even if the caller leaves.

Typical sizes (synthetic 3 s test patterns, high motion): loop 190–300 KB, still 7–11 KB. Real channels with less motion come out smaller. Caps: loop 3 MiB, still 512 KiB (over that is `INTERNAL`).

**Limits.** Every call limit above, plus 600 extracts an hour per app (`FRAMES_PER_HOUR`, refilled evenly). Two decodes run at once on the server and up to eight more wait; past that, `RESOURCE_EXHAUSTED` with "busy: retry later". Requests may be up to 8 MiB + 320 KiB (this service only; the others keep 16 KiB).

### `ReportFailure(ReportFailureRequest) → ReportFailureResponse`

`{ channel_id }`. The lease holder could not fetch the stream (offline, geo-blocked, too slow): the channel backs off as after a failed extract.

**Codes**

| Code | When | What to do |
|---|---|---|
| `UNAUTHENTICATED` | missing or unknown token | fix the token |
| `INVALID_ARGUMENT` | bad `channel_id` or `variant`, `max` outside 1–20, over 20,000 ids, no or oversized segments, mixed containers, or bytes that are neither MPEG-TS nor MP4 | fix the caller; don't retry the same bytes |
| `FAILED_PRECONDITION` `no_lease` | `ExtractClip` without an open lease for this channel | only extract channels `NextClips` returned, within 10 minutes |
| `FAILED_PRECONDITION` `no_frame` | nothing decodable, or only black or flat frames | keep serving the logo; the channel backs off |
| `ABORTED` `in_progress` | this channel is being extracted now | nothing: the other call stores the clip |
| `RESOURCE_EXHAUSTED` | call rate, hourly limit, decode queue full, or request too large | back off and retry within the lease's 10 minutes |
| `DEADLINE_EXCEEDED` | decoding took longer than `FRAME_TIMEOUT_MS` (10 s) | nothing; a later lease retries |
| `UNAVAILABLE` | stream frames are off (`FRAMES_DIR` unset), the disk failed, or Speed is shutting down | serve the logo |
| `INTERNAL` | the decoder is missing or the image could not be encoded; reported to the error tracker | serve the logo |

**Speed never blocks a page.** Pages load the public route directly and fall back to the logo on any error (`onerror` / `onError`); Cloudflare keeps a 404 for 60 s, so the next view tries again. App servers calling `GetClip` use a short deadline (1.5 s) and the logo on any error.

### Example (TypeScript, a Connect-ES client generated from the protos)

```ts
// At startup, after each catalog sync, and when registered === 0:
await speed.streamFrames.setChannels({ channelIds: onlineIds });

// Every minute (a cron):
const { channelIds, registered } = await speed.streamFrames.nextClips({ max: 5 });
if (registered === 0) await speed.streamFrames.setChannels({ channelIds: onlineIds });
for (const channelId of channelIds) {
  const seg = await fetchSegments(channelId); // ~3 s of HLS through the app's egress
  if (seg) await speed.streamFrames.extractClip({ channelId, ...seg });
  else await speed.streamFrames.reportFailure({ channelId });
}
```

```html
<!-- Grids: the still. Player: the loop. Logo on any error. -->
<img src="https://<speed host>/frames/tvapp/news-24/still.webp" alt="News 24"
     onerror="this.onerror=null; this.src='/logos/news-24.png'">
```
