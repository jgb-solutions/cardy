# @jgb-solutions/cardy

Share cards (`og:image`, `twitter:image`) drawn in your own server, with no service to run. The same templates, fonts and keys as the [Cardy](https://github.com/jgb-solutions/cardy) Rust service, in TypeScript on [takumi](https://takumi.kane.tw)'s prebuilt renderers. Nothing is compiled when you install it.

- **Two templates.** An emoji card (one big emoji, a title, a subtitle, a label) and a page card (a title, a subtitle, up to four emoji), at 1200×630.
- **Four languages.** English, French, Spanish and Haitian Creole, with each language's line breaking and the Noto emoji set.
- **Stable keys.** `key` gives `<app>/socialcards/<format>/<locale>/<hash>.png`, the same for the same card, so you can store a card once and serve it from your bucket or CDN for good. The keys are the Rust service's, byte for byte.
- **Checked input.** Text is trimmed, normalized and bounded; control and direction-override characters, unknown emoji and URLs with a scheme are refused with a `CardValidationError` that names the field and the rule, never the value.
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

## TanStack Start server function

```ts
import { createServerFn } from '@tanstack/react-start'
import { createCardy, CardValidationError } from '@jgb-solutions/cardy'

const cardy = createCardy({ theme: myTheme }) // once per process

export const shareCard = createServerFn({ method: 'POST' })
  .validator((input: { slug: string; title: string; emoji: string }) => input)
  .handler(async ({ data }) => {
    const c = await cardy
    const card = c.validate({
      locale: 'fr',
      template: { kind: 'emoji', emoji: data.emoji, title: data.title, address: `example.com/fr/emoji/${data.slug}` },
    })
    const key = c.key(card)
    if (!(await bucket.exists(key))) await bucket.put(key, (await c.render(card)).png, { contentType: 'image/png' })
    return { url: `https://cdn.example.com/${key}` }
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

Drawing on every request is fine behind a CDN; storing by `key` is cheaper when the same card is asked for often.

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
  versions: { emoji: '2027-01-01.1', page: '2027-01-01.1' }, // bump to give a template new keys
  domain: 'example.com', // footer of a card without an address
  logo: { image: logoSvgBytes, width: 44, height: 44, text: 'My App' },
  colors: { background: '#FCC21B', ink: '#422B0D', tile: '#FFFFFF' },
}
```

## Card input

| Field | Rule |
|---|---|
| `locale` | `en` (default), `fr`, `es`, `ht` |
| `format` | `link` (default, 1200×630). `square`, `portrait` and `story` validate and key, but `render` refuses them until they are drawn (`supports(format)`). |
| `emoji.emoji` | one emoji, up to 16 code points |
| `title` | 1 to 80 characters |
| `subtitle` | up to 160 |
| `emoji.label` | up to 40 |
| `page.emoji` | up to 4 |
| `address` | a host name and path, no scheme or spaces, up to 80; shown in the footer instead of the theme's domain |

Text is trimmed and NFC-normalised. Control characters, bidi overrides and other hidden or invisible characters are refused. `key()` checks only the shape of an emoji; `render()` also checks that the emoji has art, so render before you store.

## Safety

- User text is only ever drawn as text: nothing in a card is fetched, and image sources are bytes you supply.
- A card shows whatever title and address it is given, so draw cards only for your own content (a page, an item), not for free text from any visitor.
- Rendering costs CPU, and every distinct card is a new stored file: put the route behind your own sign-in or rate limit if visitors can choose what is drawn.
- Errors (`CardValidationError`) name the field and the rule, never the value.

## Licenses

Code: MIT. Fonts: Noto Sans and Bagel Fat One, SIL Open Font License (`fonts/`). Emoji: Noto Emoji, Apache 2.0 (`assets/`).

## Publishing

Maintainers: set `version` in `packages/cardy/package.json`, merge, then push the tag `v<version>` from `main`. [`.github/workflows/publish-npm.yml`](../../.github/workflows/publish-npm.yml) tests, builds and publishes with npm trusted publishing (OIDC): no npm token is stored, and npm attaches a provenance statement that links each version to this repo and workflow run.
