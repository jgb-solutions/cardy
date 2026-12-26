/**
 * The runtime-neutral core: validation, keys, layout and rendering on any takumi
 * renderer. `@jgb-solutions/cardy` picks the native renderer on Bun and Node and
 * the WebAssembly one on Workers and in browsers; both call {@link createCardyWith}.
 */
import { type EmojiArt, emojiCode } from './art.ts'
import { Face, cmapCodePoints } from './fit.ts'
import { type Faces, HEADING_FAMILY, type Node, SANS_FAMILY, emojiCard } from './layout.ts'
import { type StageFaces, pageCard, posterCard, rankingCard } from './stage.ts'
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
  private readonly stage: StageFaces
  private readonly art: EmojiArt
  /** Whether the fonts have a character (Noto Sans, which stands in for what a theme's font lacks). */
  private readonly canDraw: (cp: number) => boolean

  /** Use `createCardy` from the package entry instead. */
  constructor(renderer: TakumiRenderer, faces: Faces, stage: StageFaces, theme: Theme, art: EmojiArt, canDraw: (cp: number) => boolean) {
    this.renderer = renderer
    this.faces = faces
    this.stage = stage
    this.theme = theme
    this.art = art
    this.canDraw = canDraw
  }

  /** Validates and normalizes input. Throws `CardValidationError`. */
  validate(input: CardInput): Card {
    return validateCard(input)
  }

  /** The storage key of a validated card for this theme. Same card, same key. */
  key(card: Card): string {
    const v = this.theme.versions
    const kind = card.template.kind
    const version =
      kind === 'emoji' ? v.emoji : kind === 'page' ? v.page : kind === 'ranking' ? (v.ranking ?? v.page) : (v.poster ?? v.page)
    return storageKey(this.theme.app, version, card)
  }

  /** Whether a format can be drawn yet: `link` (1200×630) for every template, `tall` (1080×1350) for rankings. */
  supports(format: Card['format'], kind: Card['template']['kind'] = 'page'): boolean {
    return format === 'link' || (format === 'tall' && kind === 'ranking')
  }

  private async artFor(field: string, emoji: string): Promise<Uint8Array> {
    const svg = await this.art(emojiCode(emoji))
    if (!svg) throw new CardValidationError(field, 'unknown emoji')
    return svg
  }

  /** Validates `input` (or takes a validated card) and draws it as a PNG. */
  async render(input: CardInput | Card): Promise<RenderedCard> {
    const card = validateCard(input as CardInput)
    const t = card.template
    if (!this.supports(card.format, t.kind)) throw new CardValidationError('format', 'not drawn yet')
    const [width, height] = FORMAT_SIZES[card.format]
    let node: Node
    if (t.kind === 'emoji') {
      await Promise.all([
        this.faces.heading.load(this.renderer, [t.title]),
        this.faces.sansBold.load(this.renderer, [' ', t.address]),
      ])
      const art = await this.artFor('emoji.emoji', t.emoji)
      node = emojiCard(this.theme, this.faces, { ...t, art })
    } else if (t.kind === 'page') {
      await Promise.all([
        this.stage.display.load(this.renderer, [t.title]),
        this.stage.body.load(this.renderer, [' ', t.subtitle]),
        this.stage.bodyBold.load(this.renderer, [' ', t.address]),
      ])
      const [art, labelIcon] = await Promise.all([
        Promise.all(t.emoji.map((e) => this.artFor('page.emoji', e))),
        t.labelEmoji === '' ? undefined : this.artFor('page.labelEmoji', t.labelEmoji),
      ])
      node = pageCard(this.theme, this.stage, { ...t, art, labelIcon })
    } else if (t.kind === 'poster') {
      await Promise.all([
        this.stage.display.load(this.renderer, [t.title]),
        this.stage.body.load(this.renderer, [' ', t.subtitle, t.credit]),
        this.stage.bodyBold.load(this.renderer, [' ·', t.label, ...t.details, t.address, this.theme.domain]),
      ])
      // A name no font here can draw would come out as empty boxes: no credit rather than that.
      const credit = [...t.credit].every((c) => this.canDraw(c.codePointAt(0) ?? 0)) ? t.credit : ''
      node = posterCard(this.theme, this.stage, { ...t, credit })
    } else {
      await this.stage.display.load(this.renderer, [' …', `${t.highlight} ${t.title}`, ...t.rows.map((r) => r.title)])
      const [tile, ...medals] = await Promise.all([
        this.artFor('ranking.emoji', t.emoji),
        ...MEDALS.slice(0, t.rows.length).map((m) => this.artFor('ranking.medal', m)),
      ])
      const rows = t.rows.map((r, i) => ({ ...r, medal: medals[i] as Uint8Array }))
      node = rankingCard(this.theme, this.stage, { ...t, tile: tile as Uint8Array, rows, tall: card.format === 'tall' })
    }
    if (node.type === 'container') node.lang = card.locale
    const png = await this.renderer.render(node as never, { width, height, format: 'png', lang: card.locale })
    return { png, width, height, contentType: 'image/png', key: this.key(card) }
  }
}

const MEDALS = ['🥇', '🥈', '🥉'] as const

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
  const headingWeight = own.heading?.weight ?? (own.heading ? 700 : 400)
  if (!Number.isInteger(headingWeight) || headingWeight < 100 || headingWeight > 900) {
    throw new TypeError('theme heading weight: 100 to 900')
  }
  const bodyFamily = own.body?.family ?? SANS_FAMILY
  const bodyHas = cmapCodePoints(own.body?.data ?? fonts.notoSans)
  const stage: StageFaces = {
    display: new Face(own.heading?.family ?? HEADING_FAMILY, headingWeight, cmapCodePoints(own.heading?.data ?? fonts.bagelFatOne)),
    body: new Face(bodyFamily, 400, bodyHas),
    bodyBold: new Face(bodyFamily, 700, bodyHas),
  }
  return new Cardy(renderer, faces, stage, theme, options.art, cmapCodePoints(fonts.notoSans))
}
