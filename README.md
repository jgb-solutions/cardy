<img src="branding/icon.svg" alt="Cardy logo" width="72" height="72">

# Cardy

A small, fast Rust service that draws **social share cards** (`og:image`, `twitter:image`, square posts, Pinterest pins, stories) for your pages, in the page's language, and stores them in any S3-compatible bucket. It can also make **stream frames**: a 3-second silent loop and a still of a live video channel, for channel tiles and player posters.

## How it works

![How Cardy works](architecture/cardy-architecture.png)

The source and how to update it: [architecture/](architecture/README.md).

- **Stored, not streamed.** A card is drawn once, written to your bucket, and served from then on by the bucket's domain and its CDN. The same request always gives the same URL, so caches never go stale.
- **Fast.** About 20 ms of one CPU core for a new 1200×630 card; a known card answers in 1–2 ms.
- **Safe by default.** Per-app bearer tokens stored only as hashes, rate limits and daily caps per app, deadlines on every call, no network fetches on behalf of a request (no SSRF), a read-only distroless image running as non-root, and logs without secrets or personal data.
- **Typed API.** gRPC and gRPC-Web on one port, contracts in `proto/`, so any language can generate a client. gRPC-Web works from Cloudflare Workers, Bun, Node and Deno.

```
app server ──gRPC-Web or gRPC + Bearer token──▶ Cardy :8080 ──▶ renderer ──▶ S3-compatible bucket ──▶ CDN ──▶ social networks
                                                       :9090 /healthz /metrics (internal only)
```

Built with Tokio, tonic and tonic-web, Axum, [takumi](https://github.com/kane50613/takumi) (layout and rendering), object_store and the sentry crate (any Sentry-protocol error tracker).

> The binary, the settings and the proto packages still carry the project's first name, `speed` (`speed`, `SPEED_*`, `speed.socialcards.v1`).

## Features

| Feature | Proto package | Status |
|---|---|---|
| Social cards in en, fr, es and ht, with emoji art drawn from Noto's SVG set | `speed.socialcards.v1` | link format (1200×630); square, portrait and story to come |
| Stream frames: an animated WebP loop and a WebP still of a live channel, from video segments your backend sends | `speed.streamframes.v1` | 640×360, on a local disk volume |

Stream frames fetch nothing: your backend asks for work (`NextClips`, under a global daily cap), downloads ~3 s of the stream itself and sends the bytes. Cardy decodes them with a minimal static ffmpeg (no network protocols, video decoders only) run as a fenced subprocess with memory, CPU and time limits, picks the first frame that isn't black or flat, and swaps the new loop and still in atomically. Pages load them from Cardy's one public, read-only route (`GET /frames/<app>/<channel>/loop.webp` and `still.webp`) behind your CDN.

## Or draw in your own server

No service to run: [`@jgb-solutions/cardy`](packages/cardy/README.md) draws the same cards, with the same keys, in TypeScript on takumi's prebuilt native and WebAssembly renderers, for Bun, Node, Cloudflare Workers and other edge runtimes. Its tests match this repo's golden images pixel for pixel. Its `/frames` entry makes stream frames (loop and still) in Bun or Node on Linux, with a prebuilt Rust module and minimal ffmpeg installed as a platform package ([docs/STREAM-FRAMES.md](docs/STREAM-FRAMES.md)).

## Quick start

Needs Rust 1.100+, `protoc`, and Bun for the end-to-end tests.

```bash
cargo build
DEV_TOKEN=$(./target/debug/speed new-token)
export SPEED_TOKENS="demo=$(printf '%s' "$DEV_TOKEN" | ./target/debug/speed hash-token)"
SPEED_STORAGE_DIR=./tmp/cards SPEED_PUBLIC_BASE_URL=http://localhost:8000 ./target/debug/speed
```

That serves the API on `:8080` and writes cards to `./tmp/cards`. The app name in `SPEED_TOKENS` picks the card theme: the bundled theme is `demo` (`src/socialcards/render/demo.rs`), a starting point to copy for your own app. Then call it from TypeScript:

```ts
import { createClient } from "@connectrpc/connect";
import { createGrpcWebTransport } from "@connectrpc/connect-web";
import { SocialCardService, Locale, CardFormat } from "./gen/speed/socialcards/v1/social_cards_pb";

const cards = createClient(
  SocialCardService,
  createGrpcWebTransport({
    baseUrl: process.env.SPEED_URL!,
    interceptors: [(next) => (req) => { req.header.set("authorization", `Bearer ${process.env.SPEED_TOKEN}`); return next(req); }],
  }),
);

const card = await cards.getCard(
  { locale: Locale.EN, format: CardFormat.LINK, template: { case: "emoji", value: { emoji: "😂", title: "Face with tears of joy" } } },
  { timeoutMs: 1500 },
);
// <meta property="og:image" content={card.url}>
```

`packages/harness` is a complete working client (`bun install && bun run generate`). With Docker:

```bash
docker build -t cardy .
docker run --rm cardy new-token
```

## API

| RPC | What |
|---|---|
| `SocialCardService.GetCard` | Draws (once) and stores a card; returns its URL, width and height |
| `StreamFramesService.SetChannels` | Registers the channels that may be refreshed |
| `StreamFramesService.NextClips` | Leases the channels to refresh now (daily cap, at most one per channel every 30 min) |
| `StreamFramesService.ExtractClip` | Takes ~3 s of video segments and stores the loop and still |
| `StreamFramesService.GetClip` | A clip's state and URLs |
| `StreamFramesService.ReportFailure` | The stream couldn't be fetched: back off |
| `GET /frames/<app>/<channel>/{loop,still}.webp` | Public, read-only, cacheable |

Fields, limits and error codes: [docs/API.md](docs/API.md).

## Benchmarks

Load test on a release build (`bun run --filter @speed/harness bench`), 2-vCPU x86 Linux, `RENDER_CONCURRENCY=2`, local storage, 1200×630 link cards:

| Phase | Calls | Concurrency | p50 ms | p95 ms | p99 ms | Calls/s |
|---|---|---|---|---|---|---|
| Cold (render + write) | 60 | 4 | 22 | 30 | 35 | 177 |
| Storage hit (HEAD) | 60 | 32 | 2.1 | 3.2 | 3.2 | 11,483 |
| Memory hit | 5,000 | 32 | 1.4 | 3.5 | 4.6 | 18,973 |

| Size and build | |
|---|---|
| Release binary | 26 MiB |
| Docker image | 23.8 MB compressed (distroless, with the static ffmpeg and the emoji database) |
| Card size | 35–50 KB PNG at 1200×630 |
| Stream clip | ~200–300 KB per channel (loop + still); about 0.2 s of decode and 0.25 s of WebP encoding |
| Cold Docker build in CI | 638 s (Rust release build plus ffmpeg from source); cached rebuilds are much faster |

Reproduce the load table with `cargo build --release` and `SPEED_BIN=target/release/speed bun run --filter @speed/harness bench`.

## Docs

| File | What |
|---|---|
| [docs/API.md](docs/API.md) | The RPCs, fields, limits and error codes |
| [docs/CLIENTS.md](docs/CLIENTS.md) | Calling it from an app: deadlines, the fallback card, caching, mobile apps, stream frames |
| [docs/STREAM-FRAMES.md](docs/STREAM-FRAMES.md) | Stream frames on npm: the Rust module and minimal ffmpeg, their platform packages, built once per change |
| [docs/SELF-HOSTING.md](docs/SELF-HOSTING.md) | Running it: Docker, every setting, CDN rules, metrics, logs, load |
| [docs/KEYS.md](docs/KEYS.md) | App tokens (making, hashing, rotating) and card design versions |
| [docs/STORAGE.md](docs/STORAGE.md) | Storage keys, the bucket, the disk, why PNG, costs |
| [docs/ADDING-A-FEATURE.md](docs/ADDING-A-FEATURE.md) | How to add a feature module or a card theme |

## Layout

| Path | What |
|---|---|
| `proto/speed/<feature>/v1/` | The contracts (buf lint: STANDARD). Only fields are added once published |
| `src/auth.rs` | Per-app bearer tokens, stored as hashes, compared in constant time |
| `src/limits.rs` | Per-app rate limits |
| `src/server.rs` | One gRPC/gRPC-Web server for every feature: auth on every service, deadlines, per-connection concurrency |
| `src/storage.rs` | S3-compatible or local-folder storage, with a timeout on every call |
| `src/admin.rs` | `/healthz` and `/metrics` (Prometheus) |
| `src/config.rs` | Settings from the environment; secrets redacted in debug output |
| `src/socialcards/` | Social cards: validation, keys, the RPC, renderers (`render/`, one theme per app) |
| `src/streamframes/` | Stream frames: validation, the ffmpeg fence, frame choice and WebP, the disk store, leases and the daily cap, the public route |
| `scripts/build-ffmpeg.sh` | The minimal ffmpeg build the image ships |
| `brands/<app>/` | Each theme's logo |
| `assets/` | Bundled fonts (OFL) and Noto emoji SVGs (Apache 2.0) |
| `tests/golden/` | Golden PNGs, every template × en/fr/es/ht |
| `packages/harness` | A Connect-ES client, the end-to-end tests and the load test |
| `packages/cardy` | `@jgb-solutions/cardy`: the share cards in TypeScript on takumi's prebuilt renderers, for apps that draw in-process |

## Development

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
bun install && bun run generate   # TS client from the protos (buf + protoc-gen-es)
bun run check && bun run test     # types, then the end-to-end tests against target/debug/speed
```

The stream-frames tests need an `ffmpeg` on `PATH` (or `SPEED_TEST_FFMPEG=/path/to/ffmpeg`). After a deliberate design change to a card, bump that card's version constant in its theme (e.g. `EMOJI_CARD_VERSION`; see [docs/KEYS.md](docs/KEYS.md#card-design-versions)) and refresh the goldens with `UPDATE_GOLDEN=1 cargo test --test golden`.

## Fonts and emoji

Fonts are bundled under the SIL Open Font License (texts in `assets/fonts/`): Noto Sans and Bagel Fat One. Emoji are drawn from Noto's SVG set (Apache 2.0, see `assets/emoji/`), kept as a 3.9 MB zstd archive; the image build turns it into a read-only SQLite file, and the service reads one emoji at a time, keeping up to 4 MB of art in memory. Nothing is fetched at render time.

## License

[MIT](LICENSE). Bundled fonts and emoji art keep their own licenses (OFL and Apache 2.0, in `assets/`).

Made by [JGB Solutions](https://jgb.solutions).
