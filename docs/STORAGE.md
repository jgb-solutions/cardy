# Storage

Social cards: Speed returns URLs, never image bytes. A card is drawn once, written to object storage, and served from then on by the bucket's own domain (and its CDN), so Speed's CPU is spent only on new cards and no image bytes stay in Speed's memory after the write. Stream clips are the exception, and why: they are temporary, so they live on a local disk and travel as bytes (see [the rule](#the-rule-bucket-for-permanent-disk-for-temporary)).

## Flow for one `GetCard`

1. Validate and normalize the request, then compute its key (below).
2. **Known-key cache.** Speed remembers keys it has seen exist for `KNOWN_KEYS_TTL_SECS` (10 minutes, up to 20,000 keys; keys only, no bytes). A hit answers at once (`created: false`).
3. **Known-cards index** (when `KNOWN_DB` is set; the image sets it). A key missing from memory is looked up in a SQLite file on a volume before any HEAD; a row younger than `KNOWN_INDEX_TTL_DAYS` answers at once (metric result `hit_index`), so a restart doesn't HEAD every card again. Rows are written after a HEAD finds the card or Speed stores it. See [Known-cards index](#known-cards-index).
4. **HEAD** the key in the bucket. Found: remember it and answer (`created: false`).
5. Missing: check the app's render limit, draw the PNG, check it is under 2 MiB, **PUT** it, remember the key, answer (`created: true`). The PNG bytes are dropped as soon as the PUT returns.

Concurrent calls for the same new key wait on the first one: the card is drawn and written once. Each HEAD and PUT has a `STORAGE_TIMEOUT_MS` deadline (5 s); a slow or failing store gives `UNAVAILABLE` and the app uses its default card.

## Keys

```
<app>/socialcards/<format>/<locale>/<hash>.png
demo/socialcards/link/fr/3f2a…c91e.png
```

- `app`: from the caller's token, never from the request.
- `format`: `link`, `square`, `portrait`, `story`. `locale`: `en`, `fr`, `es`, `ht`.
- `hash`: blake3 (keyed derivation, context `speed socialcards key v1`) over the design version of the app's template ([KEYS.md](KEYS.md#card-design-versions)), the app, and the canonical request (protobuf encoding after trimming, NFC and defaults are applied), cut to 32 hex characters (128 bits).

The same card always gives the same key and URL. A design change bumps that template's version, so that template's cards (and only those) get new keys: there is never a stale image under an old URL, and nothing has to be purged from any cache. Old objects stay until removed (see Clean-up).

Objects are written with `Content-Type: image/png` and `Cache-Control: public, max-age=31536000, immutable`, which is safe because a key's content never changes.

## The rule: bucket for permanent, disk for temporary

The rule: **the bucket holds permanent outputs only**, such as social cards, whose key never changes content. **Anything temporary or refreshing** (stream clips, any output with a TTL, now and in future features) **goes on Speed's local disk behind a CDN cache**:

- one file per item on a disk volume (the container root stays read-only), replaced by write-then-rename and the old one gone at once;
- regenerated only when a request finds it stale (for stream clips: the request marks it wanted, and the app's backend refreshes it when `NextClips` hands out a lease), never on a blind schedule, so idle items cost nothing;
- served from a public URL (for stream clips, Speed's own read-only `GET /frames/…` route) with `Cache-Control: max-age = time left`, so the CDN answers almost every request;
- regenerable from scratch: a lost or empty disk only means the next request makes it again (design for a cold cache);
- swept when nobody has refreshed it for a day.

## Stream clips on disk

```
<FRAMES_DIR>/<app>/<hash>/loop.webp
<FRAMES_DIR>/<app>/<hash>/still.webp
```

- `hash`: blake3 (keyed derivation, context `speed streamframes key v1`) over the app and the `channel_id`, cut to 32 hex characters. The channel id never appears on disk in clear. `app` comes from the token on the RPCs; on the public route it must be an app with a token, and the id must pass the same check, so a URL can only ever name `<FRAMES_DIR>/<known app>/<hash>/<fixed name>`.
- A new clip is written to a temporary file in the same folder and renamed over the old one (still first, then loop), so a reader sees the old file or the new one, never half of either. The file's modification time is when the clip was made: `GetClip` and the public route compare it to `FRAME_TTL_SECS` (30 min).
- A failed extract writes nothing, so the last good clip stays (served as `STALE` for up to a day, then `MISSING`).
- Every hour Speed deletes clips older than a day (channels nobody watched), temporary files older than 10 minutes (left by a crash) and empty folders.
- `<FRAMES_DIR>/.budget` holds today's regeneration count (`<UTC day> <count>`), so a restart doesn't reset the daily cap. Deleting it only resets today's count.
- Size: two files per channel, ~200–300 KB together; 1,000 channels are ~300 MB. The volume can be wiped at any time.
- WebP: every current browser shows it, animated included. The loop is quality 45, the still 70.

## Why PNG

Every card is a PNG, in every format:

- Every social network and link scraper accepts PNG (Facebook, X, LinkedIn, WhatsApp, Telegram, Pinterest, Slack, Discord, iMessage).
- LinkedIn's scraper and older Facebook scrapers refuse WebP `og:image`s, and AVIF support is patchier still. A card that fails there shows no image at all, which is worse than a larger file.
- Cards are flat colour, text and emoji art, which PNG compresses well: the link cards are 35–50 KB at 1200×630.

When a page wants to show a card inside the page itself (not as a share image), it can ask wsrv.nl for a WebP or AVIF version of the PNG URL: `https://wsrv.nl/?url=<card url>&output=webp&w=600`. The share tags keep the PNG.

## Known-cards index

A SQLite file (`KNOWN_DB`, `/data/index/known.sqlite` in the image) on a volume: one row per key Speed has seen in the bucket, `known(key PRIMARY KEY, checked_at)` plus an index on `checked_at`. WAL mode, `synchronous = NORMAL`, a 5 s busy timeout, one connection; every statement is a single-row read or upsert by primary key (a test checks the query plans). Lookups and writes run on the blocking pool, and writes happen after the answer, so a slow disk never delays a call. Any index error is logged, counted in `speed_known_index_errors_total{op}`, and the call falls back to a HEAD: the bucket stays the truth.

- **Rows age out.** A row older than `KNOWN_INDEX_TTL_DAYS` (30) counts as unknown: the next call HEADs again and refreshes it. A daily prune deletes old rows 1,000 at a time.
- **Backup is optional.** [Litestream](https://litestream.io) can copy it to a private bucket and restore it when the volume is empty. Losing it costs only HEADs.
- **Size:** about 100 bytes a key, so 100,000 cards ≈ 10 MB on disk.

## Emoji art database

Noto's SVGs ship as a read-only SQLite file in the image (`EMOJI_DB`), built at image build time by `speed build-emoji-db assets/emoji/noto-emoji-svg.tar.zst <out>` (`art(code PRIMARY KEY, svg)`: 3,963 rows, 36 MB on disk, 6.4 MB gzipped against the 3.9 MB archive the binary used to carry; the binary is 1.9 MB smaller). Speed opens it read-only and immutable (no locks, no files written beside it), reads one row per emoji it hasn't seen lately, and keeps up to 4 MB of art in an LRU. The key is built from code points only (hex digits and `_`) and is a bound parameter.

## Backends

**S3-compatible** (Cloudflare R2, AWS S3, MinIO, Backblaze B2…). Any S3-compatible store works:

| Variable | Meaning |
|---|---|
| `SPEED_S3_ENDPOINT` | e.g. `https://<account-id>.r2.cloudflarestorage.com`; leave unset for AWS S3 |
| `SPEED_S3_REGION` | default `auto` (R2) |
| `SPEED_S3_BUCKET` | the bucket |
| `SPEED_S3_ACCESS_KEY_ID`, `SPEED_S3_SECRET_ACCESS_KEY` | a token scoped to this bucket |
| `SPEED_PUBLIC_BASE_URL` | the bucket's public domain, e.g. `https://cards.example.com`; the URL is `<base>/<key>` |

Speed uses path-style requests when an endpoint is set (R2, MinIO and others need it).

**Local folder** (tests and demos): set `SPEED_STORAGE_DIR` instead of `SPEED_S3_BUCKET`. Files go under `<dir>/<key>`; `SPEED_PUBLIC_BASE_URL` should point at something serving that folder.

## Bucket setup

Speed never creates buckets or tokens. It needs:

1. **A bucket** for cards, with a **public custom domain** cached by a CDN (on R2: R2 → bucket → Settings → Custom Domains; not the rate-limited `r2.dev` URL).
2. **An API token scoped to that one bucket**, with object read and write only. Speed only ever does HEAD and PUT.
3. Optionally, for a Litestream backup of the known-cards index: a second, **private** bucket and its own scoped token (never the public cards bucket).

## Costs

R2 storage is $0.015 per GB-month after 10 GB free; class A (PUT) operations $4.50 per million after 1 million free; class B (HEAD) $0.36 per million after 10 million free; no egress fees. 100,000 link cards at ~50 KB are ~5 GB, inside the free 10 GB. Most calls never reach R2 (known-key cache and index) and apps cache key → URL too.

**Litestream (index backup)**, worst case, with changes every minute all day: at most one WAL upload a minute (1,440), compactions at 30 s, 5 min and 1 h only when there's something new (≤ 1,440 + 288 + 24), one snapshot a day, plus the listings Litestream makes to enforce retention: about 3,500 class A operations a day, ~105,000 a month, inside the free million (shared with card PUTs). Quiet hours upload nothing. Deletes are free; reads (class B) happen only on a restore. Storage: the index (~10 MB per 100,000 cards) plus a day of history.

Stream clips cost nothing in R2: they live on Speed's disk. Their cost is decode CPU on the host (about 0.2 s of ffmpeg and 0.25 s of WebP encoding per clip, at most one per watched channel every 30 minutes) and the app's own egress to fetch ~3 s of stream.

## Clean-up

Objects under an old template version are no longer requested but may still be in social networks' caches, so they are not deleted on a design change. **No lifecycle rule:** apps may cache their pages for a long time (up to a year), and a cached page keeps pointing at its card URL; a card deleted under it stays broken until that page is purged, because nothing asks Speed to draw it again. Any cleanup of old cards (and every card design change) goes with a purge of the apps' cached pages (bump their page-cache epoch, or purge by tag). Speed's known-cards index can also hold a deleted key for up to `KNOWN_INDEX_TTL_DAYS` (30 days), during which its URL answers 404: delete the index (and its Litestream replica) after a cleanup. Stream clips are never in the bucket (see the rule above); they clean themselves up on disk.
