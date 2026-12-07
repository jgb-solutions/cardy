# Self-hosting

Cardy is one static binary (`speed`, the name it had before it was open-sourced) in a small distroless image. It needs:

- **object storage** for social cards: any S3-compatible bucket with a public domain (Cloudflare R2, AWS S3, MinIO, Backblaze B2…), or a local folder for tests and demos;
- **a disk volume** for stream clips and the known-cards index, if you use them;
- **a CDN or cache** in front of port 8080 if you serve stream clips publicly (optional for social cards, which are served by the bucket's domain).

Ports: **8080** is the public API (gRPC, gRPC-Web) and the read-only `GET /frames/…` route. **9090** serves `/healthz` and `/metrics` and must never be exposed publicly.

## Run it with Docker

```bash
docker build -t cardy .
docker run --rm cardy new-token                      # make a token for your app
printf '%s' "$TOKEN" | docker run -i --rm cardy hash-token
```

A minimal Compose service:

```yaml
services:
  cardy:
    image: cardy
    read_only: true
    ports: ["8080:8080"]          # put a reverse proxy or CDN in front
    expose: ["9090"]              # health and metrics: internal only
    environment:
      SPEED_TOKENS: ${SPEED_TOKENS}                     # app=<hash>,app=<hash>
      SPEED_S3_ENDPOINT: ${SPEED_S3_ENDPOINT}           # omit for AWS S3
      SPEED_S3_BUCKET: ${SPEED_S3_BUCKET}
      SPEED_S3_ACCESS_KEY_ID: ${SPEED_S3_ACCESS_KEY_ID}
      SPEED_S3_SECRET_ACCESS_KEY: ${SPEED_S3_SECRET_ACCESS_KEY}
      SPEED_PUBLIC_BASE_URL: https://cards.example.com
    volumes:
      - frames:/data/frames       # stream clips (temporary)
      - index:/data/index         # known-cards index
    mem_limit: 512m
    cpus: 2
volumes:
  frames:
  index:
```

The image runs as uid 65532 with a read-only root; the two volumes start writable. The container's health check runs `speed healthcheck`.

## Settings (environment)

Keep secrets in your platform's secret store, never in git. Speed refuses to start when a required one is missing or invalid, and its startup log prints the settings with every secret redacted.

| Variable | Default | Meaning |
|---|---|---|
| `SPEED_TOKENS` | required, secret | `app=<hash>,app=<hash>`, each hash 20 characters from `speed hash-token` ([KEYS.md](KEYS.md)) |
| `SPEED_S3_ENDPOINT` | AWS | S3-compatible endpoint (R2: `https://<account-id>.r2.cloudflarestorage.com`) |
| `SPEED_S3_REGION` | `auto` | |
| `SPEED_S3_BUCKET` | — | Bucket; set this or `SPEED_STORAGE_DIR` |
| `SPEED_S3_ACCESS_KEY_ID`, `SPEED_S3_SECRET_ACCESS_KEY` | required with a bucket, secret | Scoped to the bucket (Object Read & Write) |
| `SPEED_STORAGE_DIR` | — | Local folder instead of a bucket (tests, demos) |
| `SPEED_PUBLIC_BASE_URL` | required | Public base of card URLs (the bucket's custom domain) |
| `SPEED_SENTRY_DSN` | off, secret | Sentry-protocol DSN (Sentry, Bugsink, GlitchTip); errors only, no personal data |
| `LISTEN_ADDR` | `0.0.0.0:8080` | gRPC, gRPC-Web, Connect; the only port to expose publicly |
| `ADMIN_ADDR` | `0.0.0.0:9090` | `/healthz`, `/metrics`; never expose it publicly |
| `STORAGE_TIMEOUT_MS` | 5000 | Per HEAD or PUT |
| `KNOWN_KEYS_TTL_SECS` | 600 | How long a key is remembered in memory as existing (up to 20,000 keys) |
| `KNOWN_DB` | unset (off); the image sets `/data/index/known.sqlite` | Absolute path of the known-cards index, a SQLite file on a volume ([STORAGE.md](STORAGE.md#known-cards-index)). Unset, unwritable or broken: logged, and calls fall back to a HEAD |
| `KNOWN_INDEX_TTL_DAYS` | 30 | How long an index row counts as present before the next call HEADs again; also how long a card deleted from the bucket by hand can still be taken as there |
| `EMOJI_DB` | `/usr/local/share/speed/emoji.sqlite` (in the image) | The read-only emoji art database, built by `speed build-emoji-db <archive> <out>`. Missing or empty: Speed refuses to start |
| `RENDER_CONCURRENCY` | 2 | Renders at once (each uses one core) |
| `RENDER_TIMEOUT_MS` | 5000 | Per render |
| `RENDERS_PER_SEC` / `RENDER_BURST` | 10 / 30 | Per app, new cards only |
| `RENDERS_PER_DAY` | 20000 | Per app, new cards a day (refilled evenly); caps storage growth if a token leaks or a caller puts IDs in titles. A first backfill of a big app may hit it: the rest falls back and is drawn the next day |
| `CALLS_PER_SEC` / `CALL_BURST` | 100 / 200 | Per app, every call |
| `GLYPH_CACHE_MAX_MB` | 48 | takumi's glyph cache |
| `FRAMES_DIR` | unset (off); the image sets `/data/frames` | Absolute folder for stream clips, on a volume (the root file system is read-only). Unset turns stream frames off: every call answers `UNAVAILABLE` "stream frames are off" |
| `FRAME_TTL_SECS` | 1800 | How long a clip stays fresh (the `max-age` sent to your CDN); a stale clip is still served for up to 24 h while a new one is made, and the hourly sweep deletes clips older than that |
| `FFMPEG_PATH` | `/usr/local/bin/ffmpeg` | The minimal static ffmpeg the image ships; stream frames only |
| `FRAME_CONCURRENCY` | 2 | ffmpeg decodes at once (one thread each); up to 8 more calls wait, the rest get "busy" |
| `FRAME_TIMEOUT_MS` | 10000 | Per decode (up to 30 frames); ffmpeg is killed at the deadline |
| `FRAMES_PER_HOUR` | 600 | Per app, clip extractions an hour (refilled evenly); reads from disk don't count |
| `FRAMES_PER_DAY` | 500 | Global cap on regenerations (leases from `NextClips`) per UTC day, for all apps. Over it, no leases until midnight UTC and pages show the logo or the stale clip. The count is kept in `FRAMES_DIR/.budget` across restarts (synced to disk on each lease). It fails closed: a `.budget` that exists but can't be read or parsed counts as a spent day (an error is logged; fix or delete the file and restart), and after a failed save no lease is given until a save succeeds. It bounds both Speed's CPU and the apps' egress: raise it only when the apps' egress budget allows |
| `FRAMES_PACED` | `true` | Spreads `FRAMES_PER_DAY` through the day: by any hour only that hour's share may be spent (`cap × (hours so far + 1) / 24`), and what isn't used carries over. A burst in the morning can't leave the evening with nothing. `false` gives the whole cap at once (tests) |
| `RUST_LOG` | `info` | Log level (JSON logs on stdout) |

Memory: the glyph cache, up to 4 MB of emoji art in use (an LRU over the read-only `EMOJI_DB`), the in-memory known-key cache (≤ 20,000 keys), and a few MB per running render; 512 MB and 2 CPUs is a comfortable container limit. Stream frames add up to ~8.3 MB per waiting extraction (the segments, written to ffmpeg straight from the request, never joined) and, per running one, ~25 MB in Speed (30 raw 640x360 frames, read once and used in place, then the WebP encoder) plus one ffmpeg process capped by rlimits at 256 MB of address space (measured peak: ~58 MB for a 1080p H.264 segment, ~21 MB for 360p HEVC) and 15 s of CPU. Decoders refuse pictures over the 1080p area (`-max_pixels`), so a 4K variant fails cleanly instead of growing ffmpeg. With the defaults (2 running, 8 waiting): about 2 × (60 + 25) MB + 10 × 8.3 MB ≈ 250 MB resident on top, inside the cap; the rlimit is a hard ceiling (address space, not resident memory) that a runaway decode hits long before the container does. The public route streams files in 64 KB chunks, never whole. Clips themselves live on disk, not in memory: a few hundred KB per channel (see the sizes in [API.md](API.md#stream-frames-speedstreamframesv1streamframesservice)).

**The ffmpeg fence.** ffmpeg runs only as a child process of Speed: no shell, an empty environment, stdin and stdout piped (the segment in, raw frames out), `-protocol_whitelist pipe` and a fixed demuxer (MPEG-TS or MP4, chosen by Speed from the first bytes), so no input can make it open a file or a URL. The build itself has no network protocols, no devices and only the H.264, HEVC and MPEG-2 decoders (`scripts/build-ffmpeg.sh`; the image build fails if any network protocol shows up). Decoders refuse pictures over 1920x1080 in area (`-max_pixels`). ffmpeg runs one decoding thread and one filter thread, with a single glibc malloc arena (`GLIBC_TUNABLES=glibc.malloc.arena_max=1`, the only variable in its environment): without it, each of ffmpeg's pipeline threads may reserve its own 64 MB arena, which counts against the address-space limit. On Linux each child gets rlimits (address space 256 MB, CPU 15 s, no core files, no file writes, 32 open files), is killed when the call's timeout passes or its output passes 30 raw frames, and is reaped when dropped.

**The ffmpeg fence** above applies to stream frames only. Social cards never run ffmpeg.

## Serving stream clips through a CDN

Clips are served by the binary itself at `GET /frames/<app>/<channel>/loop.webp` and `still.webp`, with `Cache-Control: public, max-age=<time left>` on fresh clips, `max-age=60` on stale clips and 404s, and `no-store` on 503. Put a cache in front of that path that:

- caches when the origin sends `Cache-Control`, and bypasses otherwise;
- ignores the query string in the cache key, so `?x=…` can't reach the origin;
- respects the origin's TTL for browsers.

On Cloudflare that is one Cache Rule on `/frames/*` (eligible for cache, edge TTL "use cache-control header if present, bypass if not", ignore query string). The route needs no token: it only reads files Cardy made, and it limits wanted marks per IP itself.

## Metrics

All on `:9090/metrics`. Labels never hold request content: `app` comes from the token table, the rest are fixed words.

| Series | Meaning |
|---|---|
| `speed_requests_total{feature,app,result}` | Answered calls; `result` is `hit_memory`, `hit_index` (known-cards index), `hit_storage` (HEAD) or `created` (social cards), `fresh`, `stale` or `missing` (GetClip), `registered` (SetChannels), `next` (NextClips), `created`, `recent`, `no_frame` or `error` (ExtractClip) and `reported` (ReportFailure) (stream frames) |
| `speed_request_seconds{feature,result}` | Call latency (histogram) |
| `speed_render_seconds{feature,template}` | Render time (histogram) |
| `speed_storage_seconds{op}` | HEAD and PUT latency (histogram) |
| `speed_streamframes_grab_seconds{result}` | ffmpeg run time per call (histogram); `result` is `ok`, `timeout`, `no_frame` or `error` |
| `speed_streamframes_encode_seconds` | WebP encode time per clip (histogram) |
| `speed_streamframes_disk_seconds{op}` | Clip `read` and `write` latency on the volume (histogram) |
| `speed_streamframes_bytes{variant}` | Size of each stored `loop` and `still` (histogram) |
| `speed_streamframes_leases_total{app}` | Leases handed out by `NextClips` (each one a regeneration counted against the daily cap) |
| `speed_streamframes_regenerations_today`, `speed_streamframes_regeneration_cap` | Leases handed out today (UTC) and `FRAMES_PER_DAY` (gauges); the alert fires at 80% |
| `speed_streamframes_capped_total{app,reason}` | `NextClips` calls cut short: `reason` is `day` (the daily cap), `paced` (this hour's share, see `FRAMES_PACED`) or `unsaved` (the count couldn't be saved). `day` and `unsaved` alert |
| `speed_streamframes_registered{app}` | Ids registered by the app's last `SetChannels` (gauge) |
| `speed_streamframes_served_total{app,result}` | Public route answers; `result` is `fresh`, `stale`, `missing`, `invalid` (bad path; `app` is `-`), `off` or `error` |
| `speed_streamframes_wanted_total{app,result}` | Wanted marks from stale or missing reads; `result` is `queued`, `already` (already queued), `popular` (a second IP asked: leased first), `unregistered` (id not in `SetChannels`) or `limited` (that IP's mark rate) |
| `speed_streamframes_no_frame_total{app}` | Segments with no usable frame (black, flat or undecodable) |
| `speed_rejected_total{feature,app,reason}` | Refused or failed calls; `reason` is `rate_calls`, `rate_renders`, `quota_renders`, `invalid`, `no_theme`, `format`, `storage`, `render`, `timeout`; for stream frames also `off`, `no_lease`, `rate_frames`, `queue_full`, `in_progress`, `no_frame`, `ffmpeg`, `encode`, `disk` |
| `speed_known_index_errors_total{op}` | Known-cards index errors (`op` is `read` or `write`); each call falls back to a HEAD. A steady rise: check the index volume |
| `speed_unauthenticated_total` | Calls with no or a bad token |
| `process_cpu_seconds_total`, `process_resident_memory_bytes` | Process CPU and memory (Linux) |
| `process_start_time_seconds` | When the process started (Unix time); the restart alert counts its changes |
| `speed_disk_writable{dir}` | 1 when the folder (`frames`, `index`) passed its last write probe, 0 when not (probed at start-up and every 5 minutes; `/healthz` says `degraded` and names it) |

**Server errors** are the `storage`, `render`, `timeout`, `ffmpeg`, `encode` and `disk` reasons; the others are the caller's doing (or, for `no_frame`, the stream's: a black or broken segment).

### Suggested alerts

- Server error rate (the server-error reasons above) above 5% over 10 minutes.
- `speed_streamframes_regenerations_today / speed_streamframes_regeneration_cap > 0.8`, and any `speed_streamframes_capped_total{reason=~"day|unsaved"}`.
- `speed_disk_writable == 0` for 5 minutes.
- `changes(process_start_time_seconds[1h]) > 2`.
- `process_resident_memory_bytes` above ~80% of the container limit.
- The `/metrics` scrape failing for 5 minutes.

## Logs

JSON lines on stdout. Logged: start-up settings (secrets redacted), each stored card (`app`, `template`, `bytes`), and errors. Never logged: tokens, request text, emoji, IP addresses or other personal data. Error messages name the field and rule, never the value.

## Load

Measured by the CI `load` job (`bun run --filter @speed/harness bench` against a release build) on a 2-vCPU x86 Linux runner, `RENDER_CONCURRENCY=2`, local storage, link cards, 2026-12-06:

| Phase | Calls | Concurrency | p50 ms | p95 ms | p99 ms | Calls/s |
|---|---|---|---|---|---|---|
| Cold (render + write) | 60 | 4 | 22 | 30 | 35 | 177 |
| Storage hit (HEAD) | 60 | 32 | 2.1 | 3.2 | 3.2 | 11,483 |
| Memory hit | 5,000 | 32 | 1.4 | 3.5 | 4.6 | 18,973 |

With a remote bucket add its latency to the cold and storage-hit rows: one HEAD (and one PUT for a new card), typically tens of ms. Behind a CDN or tunnel add its round trip. So a new card answers well inside the 800 ms page deadline, and the render limits (10 a second per app, 20,000 a day) are far below what the CPU can do.

A cold card costs one render (about 20 ms of one core); known cards cost a cache lookup. `RENDER_CONCURRENCY` caps CPU use; extra renders queue behind it until their timeout. Scale up by raising `RENDER_CONCURRENCY` together with the container's CPU limit. Each CI run's summary repeats the table for that commit.
