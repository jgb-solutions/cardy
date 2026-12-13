/**
 * The runtime-neutral core: validation, keys, layout and rendering on any takumi
 * renderer. `@jgb-solutions/cardy` picks the native renderer on Bun and Node and
 * the WebAssembly one on Workers and in browsers; both call {@link createCardyWith}.
 */
import { type EmojiArt, emojiCode } from './art.ts'
import { Face, cmapCodePoints } from './fit.ts'
import { type Faces, HEADING_FAMILY, type Node, SANS_FAMILY, emojiCard, pageCard } from './layout.ts'
import { storageKey } from './keys.ts'
import type { Theme } from './theme.ts'
import { demoTheme } from './theme.ts'
import { type Card, type CardInput, CardValidationError, FORMAT_SIZES, validateCard } from './validate.ts'

/** What Cardy needs from a takumi `Renderer` (native or wasm). */
export type TakumiRenderer = {
  registerFont(font: {
    data: Uint8Array
    name?: string
    generic?: 'sans-serif' | 'fantasy'
  }): Promise<unknown>
  render(node: never, options: { width: number; height: number; format: 'png'; lang: string }): Promise<Uint8Array>
  measure(node: never, options?: never): Promise<{ children: { runs: { width: number }[] }[] }>
}

/** The two font files the design uses (bundled with the package, SIL OFL). */
export type CardFonts = {
  /** Noto Sans, variable (`NotoSans-wdth-wght.ttf`). */
  notoSans: Uint8Array
  /** Bagel Fat One (`BagelFatOne-Regular.ttf`). */
  bagelFatOne: Uint8Array
}

export type CardyOptions = {
  /** The app's brand. Defaults to the neutral demo theme. */
  theme?: Theme | undefined
  /** Emoji SVG lookup. Required to draw emoji. */
  art: EmojiArt
}

export type RenderedCard = {
  /** PNG bytes. */
  png: Uint8Array
  width: number
  height: number
  contentType: 'image/png'
  /** `<app>/socialcards/<format>/<locale>/<hash>.png` */
  key: string
}

export class Cardy {
  readonly theme: Theme
  private readonly renderer: TakumiRenderer
  private readonly faces: Faces
  private readonly art: EmojiArt

  /** Use `createCardy` from the package entry instead. */
  constructor(renderer: TakumiRenderer, faces: Faces, theme: Theme, art: EmojiArt) {
    this.renderer = renderer
    this.faces = faces
    this.theme = theme
    this.art = art
  }

  /** Validates and normalizes input. Throws `CardValidationError`. */
  validate(input: CardInput): Card {
    return validateCard(input)
  }

  /** The storage key of a validated card for this theme. Same card, same key. */
  key(card: Card): string {
    const version = card.template.kind === 'emoji' ? this.theme.versions.emoji : this.theme.versions.page
    return storageKey(this.theme.app, version, card)
  }

  /** Whether a format can be drawn yet (only `link`, 1200×630, today). */
  supports(format: Card['format']): boolean {
    return format === 'link'
  }

  private async artFor(field: string, emoji: string): Promise<Uint8Array> {
    const svg = await this.art(emojiCode(emoji))
    if (!svg) throw new CardValidationError(field, 'unknown emoji')
    return svg
  }

  /** Validates `input` (or takes a validated card) and draws it as a PNG. */
  async render(input: CardInput | Card): Promise<RenderedCard> {
    const card = validateCard(input as CardInput)
    if (!this.supports(card.format)) throw new CardValidationError('format', 'not drawn yet')
    const [width, height] = FORMAT_SIZES[card.format]
    const t = card.template
    await Promise.all([
      this.faces.heading.load(this.renderer, [t.title]),
      this.faces.sansBold.load(this.renderer, [' ', t.address]),
    ])
    let node: Node
    if (t.kind === 'emoji') {
      const art = await this.artFor('emoji.emoji', t.emoji)
      node = emojiCard(this.theme, this.faces, { ...t, art })
    } else {
      const art = await Promise.all(t.emoji.map((e) => this.artFor('page.emoji', e)))
      node = pageCard(this.theme, this.faces, { ...t, art })
    }
    if (node.type === 'container') node.lang = card.locale
    const png = await this.renderer.render(node as never, { width, height, format: 'png', lang: card.locale })
    return { png, width, height, contentType: 'image/png', key: this.key(card) }
  }
}

/** Builds Cardy on a takumi renderer with the design's fonts registered on it. */
export async function createCardyWith(
  renderer: TakumiRenderer,
  fonts: CardFonts,
  options: CardyOptions,
): Promise<Cardy> {
  const theme = options.theme ?? demoTheme
  await renderer.registerFont({ data: fonts.notoSans, generic: 'sans-serif' })
  await renderer.registerFont({ data: fonts.bagelFatOne, generic: 'fantasy' })
  const own = theme.fonts ?? {}
  for (const f of [own.heading, own.body]) {
    if (!f) continue
    if (!/^[\p{L}\p{N} ._-]{1,63}$/u.test(f.family) || f.family.trim() !== f.family) {
      throw new TypeError('theme font family: 1 to 63 letters, digits, spaces, dots, dashes or underscores')
    }
    if (!(f.data instanceof Uint8Array) || f.data.length === 0) throw new TypeError('theme font data: font file bytes')
    await renderer.registerFont({ data: f.data, name: f.family })
  }
  const faces: Faces = {
    heading: own.heading
      ? new Face(own.heading.family, 400, cmapCodePoints(own.heading.data))
      : new Face(HEADING_FAMILY, 400, cmapCodePoints(fonts.bagelFatOne)),
    sansBold: own.body
      ? new Face(own.body.family, 700, cmapCodePoints(own.body.data))
      : new Face(SANS_FAMILY, 700, cmapCodePoints(fonts.notoSans)),
  }
  return new Cardy(renderer, faces, theme, options.art)
}
