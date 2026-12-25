# @jgb-solutions/cardy

Share cards (`og:image`, `twitter:image`) drawn in your own server, with no service to run. The same templates, fonts and keys as the [Cardy](https://github.com/jgb-solutions/cardy) Rust service, in TypeScript on [takumi](https://takumi.kane.tw)'s prebuilt renderers. Nothing is compiled when you install it.

- **Four templates.** An emoji card (one big emoji, a title, a subtitle, a label), a page card (a chip, a title, a subtitle, one to four emoji on glowing tiles) and a poster card (your poster or photo at 2:3 beside a chip, a title, a line of details and a subtitle, with the picture blurred behind), at 1200×630; and a ranking card (a top 3 with medals), at 1200×630 or 1080×1350. Samples: [`samples/`](https://github.com/jgb-solutions/cardy/tree/main/packages/cardy/samples).
- **Four languages.** English, French, Spanish and Haitian Creole, with each language's line breaking and the Noto emoji set.
- **Drawn on request.** A route renders the card when it's asked for and sends the PNG with a long `cache-control`, so your CDN keeps it. No bucket, no storage step.
- **Checked input.** Text is trimmed, normalized and bounded; control and direction-override characters, unknown emoji and URLs with a scheme are refused with a `CardValidationError` that names the field and the rule, never the value.
- **Stream frames.** `@jgb-solutions/cardy/frames` turns about 3 s of a live stream's segments into a looping WebP and a still, with a prebuilt Rust module and a minimal ffmpeg fenced by seccomp and rlimits. Linux only, nothing to compile or install besides the package.
- **Fast.** About 2 ms per card with the native renderer and 8 ms with WebAssembly, on an Apple M4 (`bun run bench`).

## Install

```bash
bun add @jgb-solutions/cardy
```

## Where it runs

| Runtime | Entry | Renderer |
|---|---|---|
| Bun 1.2+, Node 22.15+ | `@jgb-solutions/cardy` (or `/native`) | `@takumi-rs/core`, prebuilt for macOS, Linux (glibc and musl) and Windows on x64 and arm64 |
| Cloudflare Workers, Vercel Edge, browsers | `@jgb-solutions/cardy` (`workerd`, `edge-light` and `browser` conditions, or `/wasm`) | `@takumi-rs/wasm` |

The native entry reads its fonts and emoji from the package. The wasm entry has no file system, so you pass the fonts and a way to find emoji art.

## TanStack Start server route

The page's `og:image` points at this route, for example `/og/emoji/face-with-tears-of-joy.png`. The card is drawn when a crawler asks for it, and the CDN keeps it after that.

```ts
// src/routes/og/emoji/$slug[.]png.ts
import { createFileRoute } from '@tanstack/react-router'
import { createCardy, CardValidationError } from '@jgb-solutions/cardy'

const cardy = createCardy({ theme: myTheme }) // once per process

export const Route = createFileRoute('/og/emoji/$slug.png')({
  server: {
    handlers: {
      GET: async ({ params }) => {
        const emoji = await findEmoji(params.slug) // your own data: never free text from the URL
        if (!emoji) return new Response('Not found', { status: 404 })
        try {
          const { png } = await (await cardy).render({
            locale: 'fr',
            template: { kind: 'emoji', emoji: emoji.char, title: emoji.name, address: `example.com/fr/emoji/${params.slug}` },
          })
          return new Response(png, {
            headers: { 'content-type': 'image/png', 'cache-control': 'public, max-age=86400, s-maxage=31536000' },
          })
        } catch (e) {
          if (e instanceof CardValidationError) return new Response(`${e.field}: ${e.rule}`, { status: 400 })
          throw e
        }
      },
    },
  },
})
```

## SvelteKit `+server.ts`

```ts
import { error } from '@sveltejs/kit'
import { createCardy, CardValidationError } from '@jgb-solutions/cardy'
import type { RequestHandler } from './$types'

const cardy = createCardy({ theme: myTheme })

export const GET: RequestHandler = async ({ params }) => {
  const page = await loadPage(params.slug)
  try {
    const { png } = await (await cardy).render({
      locale: page.locale,
      template: { kind: 'page', title: page.title, subtitle: page.summary, emoji: page.emoji },
    })
    return new Response(png, { headers: { 'content-type': 'image/png', 'cache-control': 'public, max-age=31536000, immutable' } })
  } catch (e) {
    if (e instanceof CardValidationError) error(400, `${e.field}: ${e.rule}`)
    throw e
  }
}
```

Cards are fast enough to draw on every request (about 2 ms native, 8 ms WebAssembly), so there is nothing to store. When a card's content changes, put a version in its URL (`?v=2`, or the date it changed) so caches fetch the new one. `key()` still gives each card a stable name, if you ever want one.

## Cloudflare Worker (WebAssembly)

The `workerd` condition picks the wasm build, and takumi's `@takumi-rs/wasm/auto` gives the Worker its compiled module with no bundler setup. Import the fonts as bytes (a `Data` module rule for `**/*.ttf`), and serve the emoji SVGs as static assets:

```bash
mkdir -p public/emoji
tar --zstd -xf node_modules/@jgb-solutions/cardy/assets/noto-emoji-svg.tar.zst -C public/emoji
```

```ts
import { createCardy, type Cardy } from '@jgb-solutions/cardy'
import notoSans from '@jgb-solutions/cardy/fonts/NotoSans-wdth-wght.ttf'
import bagelFatOne from '@jgb-solutions/cardy/fonts/BagelFatOne-Regular.ttf'

let cardy: Promise<Cardy> | undefined

export default {
  async fetch(request, env) {
    cardy ??= createCardy({
      theme: myTheme,
      fonts: { notoSans: new Uint8Array(notoSans), bagelFatOne: new Uint8Array(bagelFatOne) },
      art: async (code) => {
        const res = await env.ASSETS.fetch(`https://assets.invalid/emoji/${code}.svg`)
        return res.ok ? new Uint8Array(await res.arrayBuffer()) : undefined
      },
    })
    const { png } = await (await cardy).render({ template: { kind: 'emoji', emoji: '🎉', title: 'Party popper' } })
    return new Response(png, { headers: { 'content-type': 'image/png' } })
  },
} satisfies ExportedHandler<Env>
```

`code` is always lowercase hex code points joined by `_` (`1f389`, `1f1ed_1f1f9`), checked before your function is called, so it is safe to put in a path.

## Your theme

```ts
import { demoTheme, type Theme } from '@jgb-solutions/cardy'

const myTheme: Theme = {
  ...demoTheme,
  app: 'my-app', // key namespace
  versions: { emoji: '2027-01-01.1', page: '2027-01-01.1', ranking: '2027-01-01.1', poster: '2027-01-01.1' }, // bump to give a template new keys
  domain: 'example.com', // page and ranking footers
  logo: { image: logoSvgBytes, width: 177, height: 64 }, // your lockup SVG; drawn 48 px tall on page cards
  colors: {
    background: '#0B0B10',
    ink: '#F1F1F6', // titles
    muted: '#B3B4C0', // subtitles (default: ink)
    accent: '#F59E0B', // chip, footer, ranking label and highlight (default: ink)
    accentFill: '#F59E0B', // glow, borders, shadows, when they need another shade than the text (default: accent)
    accentInk: '#14110A', // text on an accent fill (default: background)
    tile: '#222331', // art tile, top of its gradient
    tileTo: '#15161F', // art tile, bottom (default: tile)
    panel: '#151024', // ranking panel (default: a lighter background)
    row: '#211936', // ranking rows (default: a lighter panel)
  },
  backdrop: undefined, // optional 1200×630 SVG or PNG behind page cards, instead of the accent glow
  footer: 'domain', // page cards: 'domain' (default) or 'path' (the card's address, shrunk to fit)
  // Optional: your brand fonts (TTF, OTF, WOFF or WOFF2 bytes). Leave out for Bagel Fat One and Noto Sans.
  fonts: {
    heading: { family: 'My Brand Display', data: headingFontBytes, weight: 700 }, // titles; weight for page and ranking cards
    body: { family: 'My Brand Text', data: bodyFontBytes }, // label, subtitle, footer (400, 600 and 700)
  },
}
```

Colours are `#rrggbb`. The page and ranking designs follow the spec's checks: titles and subtitles at 7:1 contrast or more on the background, chips, footers and row subtitles at 4.5:1. [`samples/CHECKS.md`](https://github.com/jgb-solutions/cardy/blob/main/packages/cardy/samples/CHECKS.md) shows how the sample themes measure; `bun scripts/samples.ts --fonts <dir>` redraws them.

A variable body font draws both weights; a single-weight file is made bold by the renderer. Characters a brand font lacks fall back to the bundled fonts. Changing fonts changes pixels, so bump `versions` with it. Check the font's licence allows embedding in images.

## Card input

| Field | Rule |
|---|---|
| `locale` | `en` (default), `fr`, `es`, `ht` |
| `format` | `link` (default, 1200×630); `tall` (1080×1350) for rankings. `square`, `portrait` and `story` validate and key, but `render` refuses them until they are drawn (`supports(format, kind)`). |
| `emoji.emoji` | one emoji, up to 16 code points |
| `title` | 1 to 80 characters |
| `subtitle` | up to 160 |
| `emoji.label` | up to 40 |
| `page.emoji` | up to 4: one tile, two stacked (the first behind), or a 2×2 grid |
| `page.label`, `page.labelEmoji` | the chip above the title, up to 40, drawn uppercase; one emoji before it |
| `address` | a host name and path, no scheme or spaces, up to 80. Emoji cards show it in the footer; page cards when the theme's `footer` is `'path'` |
| `ranking.emoji` | the tile's emoji or flag |
| `ranking.highlight` | up to 24, the start of the title, drawn in the accent (`Top 10`) |
| `ranking.label` | up to 40, above the title |
| `ranking.rows` | 1 to 3 of `{ title (1–80), subtitle (up to 40) }`, first place first; medals 🥇🥈🥉 |
| `ranking.updated` | up to 48, already in the card's language (`Updated 13 December 2026`) |
| `poster.poster` | PNG, JPEG or WebP bytes, at most 4 MB and 64 to 2500 px a side (read from the file's header), drawn 2:3 and cropped to fill. About 668×1002 is plenty |
| `poster.label` | up to 40, the chip above the title (`Movie`), drawn uppercase |
| `poster.details` | up to 4 of 1 to 32 characters, on one line under the title in the accent (`2026 · 2h 14m · PG-13`); the last ones are left out when the line is full |
| `poster.credit` | up to 240, the picture's credit in the card's language (`Photo: Jane Doe, CC BY-SA 4.0`), small and muted beside the footer. It shrinks (18 to 16 px) and takes a second line (down to 14 px); one that still doesn't fit whole, or that has a character the fonts lack, is left out, never cut |

Page titles shrink (80 to 48 px), and poster titles (72 to 42 px), rather than end in "…"; a subtitle too long for two lines loses its last clause. Only ranking row titles may end in "…", at a word.

Text is trimmed and NFC-normalised. Control characters, bidi overrides and other hidden or invisible characters are refused. `key()` checks only the shape of an emoji; `render()` also checks that the emoji has art, so render before you store.

## Compiled Bun binaries

In a `bun build --compile` binary the package's files aren't on disk. The default entry looks for its fonts and emoji next to `import.meta.url`, which points into the binary, and it can't find takumi's native renderer (a `.node` file) either. Two ways work, both tested with a binary run away from any `node_modules`:

| | WebAssembly, one file | Native, files beside the binary |
|---|---|---|
| Ships | the binary alone | the binary and a `cardy-assets/` folder |
| Setup | three imports | copy four files, set one environment variable |
| Speed | about 8 ms a card | about 2 ms a card |

**WebAssembly, one file.** Import the `/wasm` entry, and embed the fonts and emoji with Bun's file imports: `bun build --compile` packs them into the binary, and the wasm renderer is in it already.

```ts
import { artFromTar, createCardy } from '@jgb-solutions/cardy/wasm'
import notoSans from '@jgb-solutions/cardy/fonts/NotoSans-wdth-wght.ttf' with { type: 'file' }
import bagelFatOne from '@jgb-solutions/cardy/fonts/BagelFatOne-Regular.ttf' with { type: 'file' }
import emoji from '@jgb-solutions/cardy/assets/noto-emoji-svg.tar.zst' with { type: 'file' }

const bytes = (path: string) => Bun.file(path).bytes()
const cardy = await createCardy({
  fonts: { notoSans: await bytes(notoSans), bagelFatOne: await bytes(bagelFatOne) },
  art: artFromTar(Bun.zstdDecompressSync(await bytes(emoji))),
})
```

**Native, files beside the binary.** Faster, for apps that draw many cards. Copy the fonts, the emoji and the renderer of the machine the binary runs on next to it:

```bash
bun build --compile src/server.ts --outfile dist/server
mkdir -p dist/cardy-assets
cp node_modules/@jgb-solutions/cardy/fonts/*.ttf \
   node_modules/@jgb-solutions/cardy/assets/noto-emoji-svg.tar.zst \
   node_modules/@takumi-rs/core-linux-x64-gnu/core.linux-x64-gnu.node \
   dist/cardy-assets/
```

Pick the `@takumi-rs/core-*` package that matches where the binary runs (`linux-x64-gnu`, `linux-arm64-gnu`, `linux-x64-musl`, `darwin-arm64`, …). For a `--target` cross-compile, install it first with `bun add -d @takumi-rs/core-linux-x64-gnu`.

```ts
import { dirname, join } from 'node:path'
import { createCardy } from '@jgb-solutions/cardy'

const cardy = await createCardy({ assetsDir: join(dirname(process.execPath), 'cardy-assets') })
```

Then set `TAKUMI_CORE_TARGET` to the `.node` file's absolute path in the process's environment (Docker `ENV`, the systemd unit or the shell), for example `TAKUMI_CORE_TARGET=/app/cardy-assets/core.linux-x64-gnu.node`. It has to be there before the binary starts: the bundled renderer loads before your own code runs, so setting `process.env` in the app is too late.

Both are tested for cards. Stream frames in a compiled binary are not tested yet: they also load sharp, which has native files of its own.

## Stream frames

A looping animated WebP (10 frames a second, up to 3 s) and a WebP still from a live stream's last segments, for a channel's preview. MPEG-TS segments, or fMP4 with its init section; H.264, HEVC or MPEG-2. Black and flat frames at the start are skipped, and the result is fitted in 640×360.

The work is done by a Rust Node-API module and a minimal static ffmpeg it runs inside a fence ([crates/](https://github.com/jgb-solutions/cardy/tree/main/crates)). Both come prebuilt in a platform package that npm, Bun and pnpm install on their own as an optional dependency: `@jgb-solutions/cardy-frames-linux-x64-gnu` or `-linux-arm64-gnu`. Nothing is compiled on install, and you don't need ffmpeg on the machine. **Linux with glibc 2.36+ only** (Debian 12, Ubuntu 23.04 and later): elsewhere `loadStreamFrames` returns `null`. Card-only users and Workers never load it: it's only in the `/frames` entry.

In beta: `bun add @jgb-solutions/cardy@next` until it reaches `latest`.

```ts
import { loadStreamFrames } from '@jgb-solutions/cardy/frames'

// Once, at startup: loads the module and sets up the fence. null off Linux (a Mac, say).
const frames = loadStreamFrames()

// The newest 1 to 4 segments of the stream's playlist, as bytes (fMP4: pass the init section too).
const result = await frames?.render([seg1, seg2])
if (result?.ok) {
  // A clip is made every few minutes, not per request: keep the latest one where your pages read it.
  await Bun.write(`/srv/live/${channel}/loop.webp`, result.frames.loop)
  await Bun.write(`/srv/live/${channel}/still.webp`, result.frames.still)
} else if (result) {
  console.log(result.error) // invalid, too_big, not_ts_or_mp4, no_frame, timeout, busy or unavailable
}
```

`render` never throws; it answers `{ ok: true, frames: { loop, still, width, height } }` or `{ ok: false, error }`:

| Code | Meaning |
|---|---|
| `invalid` | 0 or more than 4 segments, or an empty one |
| `too_big` | over 8 MiB of segments, a 256 KiB init section, or a picture too big |
| `not_ts_or_mp4` | the segments aren't MPEG-TS or (fragmented) MP4 |
| `no_frame` | nothing decodable, or only black or single-colour frames |
| `timeout` | the decode took over 15 s |
| `busy` | two renders are already running (each may use 256 MiB) |
| `unavailable` | ffmpeg can't run, or the module failed (reported to `onError`, `console.error` by default) |

**Paths.** By default the module and ffmpeg come from the installed platform package. `STREAM_FRAMES_MODULE` and `FFMPEG_PATH`, or the `modulePath` and `ffmpegPath` options, point elsewhere. A compiled Bun binary has no `node_modules`: copy `stream-frames.node` and `ffmpeg` from the platform package next to it (in your Docker image, say) and pass their paths.

**The fence.** The segments come from other people's streams, so ffmpeg is treated as hostile: bytes in on stdin and frames out on stdout, no files, the pipe protocol only, a fixed demuxer, one thread and an empty environment; rlimits (256 MiB of address space, 15 s of CPU, no core dumps or file writes, 32 file descriptors); a seccomp filter (no sockets, no opening files for writing, no signals or ptrace to other processes); an OOM score of 1000; killed after 15 s, output capped. `loadStreamFrames` compiles the filter and makes your process non-dumpable, so a compromised ffmpeg can't read its memory. Still, fetch segments only from streams you chose (your own channel list), never from URLs visitors send.

**ffmpeg's licence.** The platform packages ship an LGPL-2.1-or-later ffmpeg build (no GPL, version3 or nonfree parts), with its licence, its source tarball's URL and checksum, and its exact configure line (`FFMPEG.txt`). The rest is MIT.

## Safety

- User text is only ever drawn as text: nothing in a card is fetched, and image sources are bytes you supply.
- A poster must be a PNG, JPEG or WebP whose header says 64 to 2500 px a side and at most 4 MB, so a small file that would decode to a huge image is refused before decoding. Fetch posters from sources you chose (your own image CDN, sized for the card), never from a URL a visitor gives, and with a timeout and a size cap.
- A card shows whatever title and address it is given, so draw cards only for your own content (a page, an item), not for free text from any visitor.
- Rendering costs CPU: draw cards only for things that exist in your data (look the slug up, 404 otherwise), so a visitor can't make you draw endless cards. Add a rate limit if visitors can choose what is drawn.
- Errors (`CardValidationError`) name the field and the rule, never the value.

## Licenses

Code: MIT. Fonts: Noto Sans and Bagel Fat One, SIL Open Font License (`fonts/`). Emoji: Noto Emoji, Apache 2.0 (`assets/`).

## Publishing

Maintainers: set `version` in `packages/cardy/package.json`, merge, then push the tag `v<version>` from `main`. [`.github/workflows/publish-npm.yml`](../../.github/workflows/publish-npm.yml) tests, builds and publishes with npm trusted publishing (OIDC): no npm token is stored, and npm attaches a provenance statement that links each version to this repo and workflow run.
