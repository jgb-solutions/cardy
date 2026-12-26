/**
 * The 0.3 designs (Fable's spec, 2026-12-13): the page card (a dark stage, one
 * accent, a glowing art tile) and the ranking card (a top-3 list, wide 1200×630
 * and tall 1080×1350). The emoji card stays in `layout.ts`, pixel for pixel the
 * Rust service's.
 */
import type { Face } from './fit.ts'
import { splitAtLastSlash, splitAtSeparator } from './fit.ts'
import type { Node } from './layout.ts'
import type { Theme } from './theme.ts'

type Style = Record<string, string | number>

/** Faces the 0.3 designs measure with. */
export type StageFaces = {
  /** Page and ranking titles: the heading font at its title weight. */
  display: Face
  /** Body font, 400: subtitles. */
  body: Face
  /** Body font, 700: footer address. */
  bodyBold: Face
}

const text = (value: string, style: Style): Node => ({ type: 'text', text: value, style })
const box = (children: Node[], style: Style): Node => ({ type: 'container', style, children })
const image = (src: Uint8Array, style: Style): Node => ({ type: 'image', src, style })

/** `#rgb` or `#rrggbb` with an alpha, as `rgba()`; any other colour is returned as it is. */
export function alpha(color: string, a: number): string {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color.trim())
  if (!m) return color
  let h = m[1] as string
  if (h.length === 3) h = [...h].map((c) => c + c).join('')
  const n = Number.parseInt(h, 16)
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`
}

/** `color` mixed toward white by `t` (0–1): default panel and row fills. */
function lighten(color: string, t: number): string {
  const m = /^#([0-9a-f]{6})$/i.exec(color.trim())
  if (!m) return color
  const n = Number.parseInt(m[1] as string, 16)
  const ch = (v: number) =>
    Math.round(v + (255 - v) * t)
      .toString(16)
      .padStart(2, '0')
  return `#${ch((n >> 16) & 255)}${ch((n >> 8) & 255)}${ch(n & 255)}`
}

/** The theme's colours with every optional token filled in. */
export function palette(theme: Theme) {
  const c = theme.colors
  const accent = c.accent ?? c.ink
  const panel = c.panel ?? lighten(c.background, 0.05)
  return {
    background: c.background,
    ink: c.ink,
    muted: c.muted ?? c.ink,
    accent,
    accentInk: c.accentInk ?? c.background,
    fill: c.accentFill ?? accent,
    tile: c.tile,
    tileTo: c.tileTo ?? c.tile,
    panel,
    row: c.row ?? lighten(panel, 0.05),
  }
}
type Palette = ReturnType<typeof palette>

function logo(theme: Theme, faces: StageFaces, height: number): Node {
  const { image: src, width: w, height: h, text: name } = theme.logo
  const mark = image(src, { width: Math.round((w * height) / h), height })
  if (name === undefined || name === '') return mark
  return box(
    [
      mark,
      text(name, {
        fontFamily: faces.display.family,
        fontWeight: faces.display.weight,
        fontSize: Math.round(height * 0.62),
        marginLeft: 12,
      }),
    ],
    {
      display: 'flex',
      flexDirection: 'row',
      alignItems: 'center',
    },
  )
}

// ---------------------------------------------------------------- page card

const PAGE_W = 1200
const PAGE_H = 630
const MARGIN = 64
const ART = 360
const GUTTER = 64
const CONTENT_W = PAGE_W - 2 * MARGIN
const TITLE_STEPS: readonly (readonly [number, number, number])[] = [
  [80, 1.05, 2],
  [72, 1.05, 2],
  [64, 1.08, 2],
  [56, 1.1, 3],
  [48, 1.12, 3],
]
const SUBTITLE_STEPS = [30, 28, 26] as const
const SUBTITLE_LINES = 2
const ADDRESS_MAX_PX = 24
const ADDRESS_MIN_PX = 20

/** The first step at which `title` fits its line limit, else the smallest. */
export function titleStep(face: Face, title: string, width: number, steps = TITLE_STEPS) {
  return (
    steps.find(([px, , max]) => {
      const n = face.lines(title, px, width)
      return n !== undefined && n <= max
    }) ?? (steps[steps.length - 1] as readonly [number, number, number])
  )
}

/**
 * The subtitle at the largest size that fits two lines; if none does, the
 * last clause (then the last word) is dropped until it fits at 26 px. Never an
 * ellipsis.
 */
export function fitSubtitle(face: Face, subtitle: string, width: number): { text: string; px: number } {
  for (const px of SUBTITLE_STEPS) {
    const n = face.lines(subtitle, px, width)
    if (n !== undefined && n <= SUBTITLE_LINES) return { text: subtitle, px }
  }
  const px = SUBTITLE_STEPS[SUBTITLE_STEPS.length - 1] as number
  let s = subtitle
  while (s !== '') {
    const clause = s.search(/[.!?;:,—–][^.!?;:,—–]*$/u)
    s = (clause > 0 ? s.slice(0, clause) : s.replace(/\s*\S+$/u, '')).trimEnd()
    const n = face.lines(s, px, width)
    if (n !== undefined && n <= SUBTITLE_LINES) break
  }
  return { text: s.replace(/[,;:—–]$/u, ''), px }
}

function chip(p: Palette, faces: StageFaces, label: string, icon: Uint8Array | undefined): Node {
  const children: Node[] = []
  if (icon) children.push(image(icon, { width: 22, height: 22, marginRight: 8 }))
  children.push(
    text(label, {
      fontFamily: faces.bodyBold.family,
      fontSize: 20,
      fontWeight: 700,
      letterSpacing: 1.5,
      textTransform: 'uppercase',
      color: p.accent,
      lineHeight: 1,
    }),
  )
  return box(children, {
    display: 'flex',
    flexDirection: 'row',
    alignItems: 'center',
    alignSelf: 'flex-start',
    height: 40,
    padding: '0 16px',
    borderRadius: 20,
    backgroundColor: alpha(p.fill, 0.16),
    marginBottom: 20,
  })
}

function pageFooter(theme: Theme, p: Palette, faces: StageFaces, address: string, width: number): Node {
  const style = (px: number): Style => ({
    fontFamily: faces.bodyBold.family,
    fontSize: px,
    fontWeight: 700,
    lineHeight: 1.25,
    color: p.accent,
    whiteSpace: 'nowrap',
  })
  if (theme.footer !== 'path' || address === '') return text(theme.domain, style(ADDRESS_MAX_PX))
  const face = faces.bodyBold
  for (let px = ADDRESS_MAX_PX; px >= ADDRESS_MIN_PX; px--) {
    if (face.fits(address, px, width)) return text(address, style(px))
  }
  for (let px = ADDRESS_MAX_PX; px >= ADDRESS_MIN_PX; px--) {
    const split = [splitAtLastSlash(address), splitAtSeparator(face, address, px)].find(
      (s) => s !== undefined && face.fits(s[0], px, width) && face.fits(s[1], px, width),
    )
    if (split)
      return box([text(split[0], style(px)), text(split[1], style(px))], { display: 'flex', flexDirection: 'column' })
  }
  return text(address, { ...style(ADDRESS_MIN_PX), overflow: 'hidden', textOverflow: 'ellipsis', maxWidth: width })
}

/** A rounded, gradient-filled tile holding one emoji. */
function artTile(
  p: Palette,
  art: Uint8Array,
  size: number,
  radius: number,
  emoji: number,
  rotate: number,
  extra: Style = {},
): Node {
  const big = size >= 300
  return box([image(art, { width: emoji, height: emoji })], {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    width: size,
    height: size,
    flexShrink: 0,
    borderRadius: radius,
    backgroundImage: `linear-gradient(180deg, ${p.tile}, ${p.tileTo})`,
    border: `2px solid ${alpha(p.fill, 0.45)}`,
    boxShadow: big ? `0 24px 64px ${alpha(p.fill, 0.35)}` : `0 16px 40px ${alpha(p.fill, 0.3)}`,
    ...(rotate === 0 ? {} : { transform: `rotate(${rotate}deg)` }),
    ...extra,
  })
}

function pageArt(p: Palette, art: readonly Uint8Array[]): Node | undefined {
  const [a, b] = art
  if (!a) return undefined
  const column: Style = {
    display: 'flex',
    width: ART,
    height: ART,
    marginLeft: GUTTER,
    flexShrink: 0,
    alignSelf: 'center',
  }
  if (art.length === 1) return box([artTile(p, a, ART, 80, 232, -4)], column)
  if (art.length === 2 && b) {
    // The first emoji (a kind) stands behind, top right; the second (a flag) in front, bottom left.
    return box(
      [
        artTile(p, a, 232, 52, 148, 6, { position: 'absolute', left: ART - 232, top: 0 }),
        artTile(p, b, 232, 52, 148, -6, { position: 'absolute', left: 0, top: ART - 232 }),
      ],
      { ...column, position: 'relative' },
    )
  }
  return box(
    art.map((x) => artTile(p, x, 168, 38, 108, 0)),
    { ...column, flexWrap: 'wrap', gap: 24, alignContent: 'center', justifyContent: 'center' },
  )
}

function stageRoot(
  theme: Theme,
  p: Palette,
  faces: StageFaces,
  w: number,
  h: number,
  pad: number | string,
  children: Node[],
): Node {
  const style: Style = {
    display: 'flex',
    flexDirection: 'row',
    position: 'relative',
    width: w,
    height: h,
    padding: pad,
    backgroundColor: p.background,
    color: p.ink,
    fontFamily: faces.body.family,
  }
  return box(children, style)
}

/** The accent glow, bottom right (or the theme's backdrop), behind a page card. */
function backdrop(theme: Theme, p: Palette): Node {
  if (theme.backdrop)
    return image(theme.backdrop, { position: 'absolute', left: 0, top: 0, width: PAGE_W, height: PAGE_H })
  return box([], {
    position: 'absolute',
    left: 0,
    top: 0,
    width: PAGE_W,
    height: PAGE_H,
    backgroundImage: `radial-gradient(560px circle at 980px 600px, ${alpha(p.fill, 0.22)}, ${alpha(p.fill, 0)})`,
  })
}

export type PageCard = {
  title: string
  subtitle: string
  art: Uint8Array[]
  label: string
  labelIcon: Uint8Array | undefined
  address: string
}

export function pageCard(theme: Theme, faces: StageFaces, card: PageCard): Node {
  const p = palette(theme)
  const art = pageArt(p, card.art)
  const width = art ? CONTENT_W - ART - GUTTER : CONTENT_W
  const [px, lineHeight, lines] = titleStep(faces.display, card.title, width)
  const block: Node[] = []
  if (card.label !== '') block.push(chip(p, faces, card.label, card.labelIcon))
  block.push(
    text(card.title, {
      fontFamily: faces.display.family,
      fontWeight: faces.display.weight,
      fontSize: px,
      lineHeight,
      letterSpacing: '-0.02em',
      lineClamp: lines,
      color: p.ink,
      textWrap: 'balance',
    }),
  )
  if (card.subtitle !== '') {
    const sub = fitSubtitle(faces.body, card.subtitle, width)
    if (sub.text !== '') {
      block.push(
        text(sub.text, {
          fontFamily: faces.body.family,
          fontWeight: 400,
          fontSize: sub.px,
          lineHeight: 1.4,
          lineClamp: SUBTITLE_LINES,
          color: p.muted,
          marginTop: 20,
          textWrap: 'pretty',
        }),
      )
    }
  }
  const left = box(
    [
      logo(theme, faces, 48),
      box([], { flexGrow: 1 }),
      box(block, { display: 'flex', flexDirection: 'column' }),
      box([pageFooter(theme, p, faces, card.address, width)], { display: 'flex', marginTop: 32 }),
    ],
    { display: 'flex', flexDirection: 'column', width, height: PAGE_H - 2 * MARGIN, flexShrink: 0 },
  )
  const children = [backdrop(theme, p), left]
  if (art) children.push(art)
  return stageRoot(theme, p, faces, PAGE_W, PAGE_H, MARGIN, children)
}

// ------------------------------------------------------------- ranking card

type RankingSize = {
  w: number
  h: number
  inset: number
  radius: number
  pad: string
  padX: number
  tile: number
  tileRadius: number
  tileEmoji: number
  stacked: boolean
  label: number
  labelGap: number
  titleSteps: readonly (readonly [number, number, number])[]
  rowsGap: number
  rowH: number
  rowGap: number
  rowRadius: number
  rowPadX: number
  medal: number
  medalGap: number
  rowTitle: readonly [number, number]
  rowSub: number
  subBelow: boolean
  logo: number
  foot: number
}

const WIDE: RankingSize = {
  w: 1200,
  h: 630,
  inset: 40,
  radius: 40,
  pad: '40px 56px',
  padX: 56,
  tile: 120,
  tileRadius: 28,
  tileEmoji: 76,
  stacked: false,
  label: 22,
  labelGap: 28,
  titleSteps: [
    [52, 1.1, 2],
    [46, 1.1, 2],
    [40, 1.1, 2],
  ],
  rowsGap: 28,
  rowH: 68,
  rowGap: 12,
  rowRadius: 20,
  rowPadX: 24,
  medal: 40,
  medalGap: 20,
  rowTitle: [30, 26],
  rowSub: 24,
  subBelow: false,
  logo: 48,
  foot: 22,
}

const TALL: RankingSize = {
  w: 1080,
  h: 1350,
  inset: 48,
  radius: 56,
  pad: '56px',
  padX: 56,
  tile: 160,
  tileRadius: 36,
  tileEmoji: 100,
  stacked: true,
  label: 28,
  labelGap: 32,
  titleSteps: [
    [72, 1.1, 3],
    [64, 1.1, 3],
    [56, 1.1, 3],
  ],
  rowsGap: 48,
  rowH: 156,
  rowGap: 20,
  rowRadius: 32,
  rowPadX: 32,
  medal: 64,
  medalGap: 24,
  rowTitle: [40, 34],
  rowSub: 30,
  subBelow: true,
  logo: 56,
  foot: 28,
}

/**
 * A row title on one line: the largest size from `max` down to `min` that fits,
 * else cut at a word boundary with "…" (the one place the designs allow it).
 */
export function fitRowTitle(
  face: Face,
  title: string,
  max: number,
  min: number,
  width: number,
): { text: string; px: number } {
  for (let px = max; px >= min; px -= 2) if (face.fits(title, px, width)) return { text: title, px }
  const words = title.split(/\s+/u)
  while (words.length > 1) {
    words.pop()
    const cut = `${words.join(' ').replace(/[,;:—–-]$/u, '')}…`
    if (face.fits(cut, min, width)) return { text: cut, px: min }
  }
  return { text: title, px: min }
}

export type RankingCard = {
  tile: Uint8Array
  label: string
  title: string
  highlight: string
  rows: { title: string; subtitle: string; medal: Uint8Array }[]
  updated: string
  tall: boolean
}

export function rankingCard(theme: Theme, faces: StageFaces, card: RankingCard): Node {
  const p = palette(theme)
  const z = card.tall ? TALL : WIDE
  const inner = z.w - 2 * z.inset - 2 * z.padX
  const tile = box([image(card.tile, { width: z.tileEmoji, height: z.tileEmoji })], {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    width: z.tile,
    height: z.tile,
    flexShrink: 0,
    borderRadius: z.tileRadius,
    backgroundImage: `linear-gradient(135deg, ${p.accent}, ${p.fill})`,
    boxShadow: `0 16px 40px ${alpha(p.fill, 0.3)}`,
    transform: 'rotate(-6deg)',
  })
  const titleWidth = z.stacked ? inner : inner - z.tile - z.labelGap
  const full = card.highlight === '' ? card.title : `${card.highlight} ${card.title}`
  const [px, lineHeight, lines] = titleStep(faces.display, full, titleWidth, z.titleSteps)
  const titleStyle: Style = {
    display: 'block',
    fontFamily: faces.display.family,
    fontWeight: faces.display.weight,
    fontSize: px,
    lineHeight,
    letterSpacing: '-0.01em',
    lineClamp: lines,
    color: p.ink,
    textWrap: 'balance',
  }
  const title =
    card.highlight === ''
      ? text(card.title, titleStyle)
      : box(
          [text(`${card.highlight} `, { display: 'inline', color: p.accent }), text(card.title, { display: 'inline' })],
          titleStyle,
        )
  const words: Node[] = []
  if (card.label !== '') {
    words.push(
      text(card.label, {
        fontFamily: faces.bodyBold.family,
        fontSize: z.label,
        fontWeight: 700,
        letterSpacing: 3,
        textTransform: 'uppercase',
        color: p.accent,
        lineHeight: 1.2,
        marginBottom: z.stacked ? 12 : 8,
      }),
    )
  }
  words.push(title)
  const header = z.stacked
    ? box([tile, box(words, { display: 'flex', flexDirection: 'column', marginTop: z.labelGap })], {
        display: 'flex',
        flexDirection: 'column',
      })
    : box(
        [tile, box(words, { display: 'flex', flexDirection: 'column', marginLeft: z.labelGap, flex: 1, minWidth: 0 })],
        {
          display: 'flex',
          flexDirection: 'row',
          alignItems: 'center',
          minHeight: z.tile,
        },
      )

  const subMax = z.subBelow ? inner - 2 * z.rowPadX - z.medal - z.medalGap : 300
  const rows = card.rows.map((r) => {
    const titleW = inner - 2 * z.rowPadX - z.medal - z.medalGap - (z.subBelow || r.subtitle === '' ? 0 : subMax + 20)
    const t = fitRowTitle(faces.display, r.title, z.rowTitle[0], z.rowTitle[1], titleW)
    const rowTitle = text(t.text, {
      fontFamily: faces.display.family,
      fontWeight: 700,
      fontSize: t.px,
      lineHeight: 1.15,
      color: p.ink,
      whiteSpace: 'nowrap',
    })
    const sub =
      r.subtitle === ''
        ? undefined
        : text(r.subtitle, {
            fontFamily: faces.body.family,
            fontWeight: 600,
            fontSize: z.rowSub,
            lineHeight: 1.2,
            color: p.muted,
            whiteSpace: 'nowrap',
            overflow: 'hidden',
            textOverflow: 'ellipsis',
            maxWidth: subMax,
            ...(z.subBelow ? { marginTop: 8 } : { marginLeft: 20, flexShrink: 0 }),
          })
    const words = z.subBelow
      ? box(sub ? [rowTitle, sub] : [rowTitle], { display: 'flex', flexDirection: 'column', flex: 1, minWidth: 0 })
      : box([box([rowTitle], { display: 'flex', flex: 1, minWidth: 0 }), ...(sub ? [sub] : [])], {
          display: 'flex',
          flexDirection: 'row',
          alignItems: 'center',
          flex: 1,
          minWidth: 0,
        })
    return box([image(r.medal, { width: z.medal, height: z.medal, marginRight: z.medalGap, flexShrink: 0 }), words], {
      display: 'flex',
      flexDirection: 'row',
      alignItems: 'center',
      height: z.rowH,
      padding: `0 ${z.rowPadX}px`,
      borderRadius: z.rowRadius,
      backgroundColor: p.row,
    })
  })

  const muted: Style = {
    fontFamily: faces.body.family,
    fontSize: z.foot,
    fontWeight: 600,
    color: p.muted,
    whiteSpace: 'nowrap',
  }
  // Wide: lockup and domain on the left, the date on the right. Tall: too narrow for that, so the
  // domain and the date stack on the right of the lockup.
  const footer = box(
    z.stacked
      ? [
          logo(theme, faces, z.logo),
          box(
            [
              text(theme.domain, muted),
              ...(card.updated === '' ? [] : [text(card.updated, { ...muted, marginTop: 6 })]),
            ],
            {
              display: 'flex',
              flexDirection: 'column',
              alignItems: 'flex-end',
            },
          ),
        ]
      : [
          box([logo(theme, faces, z.logo), text(theme.domain, { ...muted, marginLeft: 16 })], {
            display: 'flex',
            flexDirection: 'row',
            alignItems: 'center',
          }),
          ...(card.updated === '' ? [] : [text(card.updated, muted)]),
        ],
    { display: 'flex', flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', marginTop: 'auto' },
  )

  const panel = box(
    [header, box(rows, { display: 'flex', flexDirection: 'column', gap: z.rowGap, marginTop: z.rowsGap }), footer],
    {
      display: 'flex',
      flexDirection: 'column',
      width: z.w - 2 * z.inset,
      height: z.h - 2 * z.inset,
      padding: z.pad,
      borderRadius: z.radius,
      backgroundColor: p.panel,
    },
  )
  return stageRoot(theme, p, faces, z.w, z.h, z.inset, [panel])
}

// -------------------------------------------------------------- poster card

const POSTER_W = 334
const POSTER_H = 502
const POSTER_GUTTER = 60
const POSTER_TEXT_W = CONTENT_W - POSTER_W - POSTER_GUTTER
const POSTER_TITLE_STEPS: readonly (readonly [number, number, number])[] = [
  [72, 1.05, 2],
  [64, 1.06, 2],
  [56, 1.08, 3],
  [48, 1.1, 3],
  [42, 1.12, 3],
]
const DETAILS_PX = 24
const DETAIL_SEPARATOR = '  ·  '

export type PosterCard = {
  poster: Uint8Array
  title: string
  subtitle: string
  label: string
  details: string[]
  address: string
  credit: string
}

const CREDIT_GAP = 21
const CREDIT_LINE = 26
/** The credit's sizes: on one line, then on two. */
const CREDIT_STEPS: readonly (readonly [number, number])[] = [
  [18, 1],
  [17, 1],
  [16, 1],
  [16, 2],
  [15, 2],
  [14, 2],
]

/** The largest size at which the whole credit fits beside the footer; none when it can't, since a name is never cut. */
export function fitCredit(face: Face, credit: string, width: number): { px: number; lines: number } | undefined {
  if (credit === '') return undefined
  for (const [px, lines] of CREDIT_STEPS) {
    // One line never wraps, so it may use the whole width; two leave the room wrapping needs.
    const fits = lines === 1 ? face.width(credit, px) <= width : (face.lines(credit, px, width) ?? Infinity) <= lines
    if (fits) return { px, lines }
  }
  return undefined
}

/** The footer, with the picture's credit beside it. */
function posterFooter(theme: Theme, p: Palette, faces: StageFaces, card: PosterCard, width: number): Node {
  const footer = pageFooter(theme, p, faces, card.address, width)
  const shown = theme.footer === 'path' && card.address !== '' ? card.address : theme.domain
  const room = Math.floor(width - faces.bodyBold.width(shown, ADDRESS_MAX_PX) - CREDIT_GAP)
  const fit = fitCredit(faces.body, card.credit, room)
  if (!fit) return box([footer], { display: 'flex', marginTop: 28 })
  const credit = text(card.credit, {
    fontFamily: faces.body.family,
    fontWeight: 400,
    fontSize: fit.px,
    lineHeight: fit.lines === 1 ? CREDIT_LINE / fit.px : 1.25,
    color: p.muted,
    marginLeft: CREDIT_GAP,
    ...(fit.lines === 1 ? { whiteSpace: 'nowrap' } : { width: room }),
  })
  return box([footer, credit], { display: 'flex', flexDirection: 'row', alignItems: 'center', marginTop: 28 })
}

/** As many details as fit on one line, first ones first. */
export function fitDetails(face: Face, details: readonly string[], width: number): string {
  for (let n = details.length; n > 0; n--) {
    const line = details.slice(0, n).join(DETAIL_SEPARATOR)
    if (face.fits(line, DETAILS_PX, width)) return line
  }
  return ''
}

/**
 * A title or a person (1200×630): the picture blurred behind everything and faded into the
 * background toward the text, the picture itself on the left at 2:3, and on the right the logo,
 * chip, title, one line of details, the subtitle and the footer, with the picture's credit beside it.
 */
export function posterCard(theme: Theme, faces: StageFaces, card: PosterCard): Node {
  const p = palette(theme)
  const width = POSTER_TEXT_W
  const [px, lineHeight, lines] = titleStep(faces.display, card.title, width, POSTER_TITLE_STEPS)
  const block: Node[] = []
  if (card.label !== '') block.push(chip(p, faces, card.label, undefined))
  block.push(
    text(card.title, {
      fontFamily: faces.display.family,
      fontWeight: faces.display.weight,
      fontSize: px,
      lineHeight,
      letterSpacing: '-0.02em',
      lineClamp: lines,
      color: p.ink,
      textWrap: 'balance',
    }),
  )
  const details = fitDetails(faces.bodyBold, card.details, width)
  if (details !== '') {
    block.push(
      text(details, {
        fontFamily: faces.bodyBold.family,
        fontWeight: 700,
        fontSize: DETAILS_PX,
        lineHeight: 1.3,
        color: p.accent,
        whiteSpace: 'nowrap',
        marginTop: 16,
      }),
    )
  }
  if (card.subtitle !== '') {
    const sub = fitSubtitle(faces.body, card.subtitle, width)
    if (sub.text !== '') {
      block.push(
        text(sub.text, {
          fontFamily: faces.body.family,
          fontWeight: 400,
          fontSize: sub.px,
          lineHeight: 1.4,
          lineClamp: SUBTITLE_LINES,
          color: p.muted,
          marginTop: details === '' ? 20 : 14,
          textWrap: 'pretty',
        }),
      )
    }
  }
  const right = box(
    [
      logo(theme, faces, 44),
      box([], { flexGrow: 1, minHeight: 28 }),
      box(block, { display: 'flex', flexDirection: 'column' }),
      posterFooter(theme, p, faces, card, width),
    ],
    {
      display: 'flex',
      flexDirection: 'column',
      width,
      height: PAGE_H - 2 * MARGIN,
      marginLeft: POSTER_GUTTER,
      flexShrink: 0,
      position: 'relative',
    },
  )
  // The picture, blurred and dimmed, filling the card; a fade to the background keeps the text readable.
  const blur = image(card.poster, {
    position: 'absolute',
    left: -60,
    top: -60,
    width: PAGE_W + 120,
    height: PAGE_H + 120,
    objectFit: 'cover',
    filter: 'blur(40px)',
    opacity: 0.5,
  })
  const fade = box([], {
    position: 'absolute',
    left: 0,
    top: 0,
    width: PAGE_W,
    height: PAGE_H,
    backgroundImage: `linear-gradient(90deg, ${alpha(p.background, 0.25)}, ${alpha(p.background, 0.9)} 45%, ${alpha(p.background, 0.97)})`,
  })
  // Positioned like the layers behind it, so it paints above them (CSS painting order).
  const poster = image(card.poster, {
    position: 'relative',
    width: POSTER_W,
    height: POSTER_H,
    flexShrink: 0,
    objectFit: 'cover',
    borderRadius: 20,
    border: `2px solid ${alpha(p.ink, 0.14)}`,
    boxShadow: `0 24px 64px ${alpha('#000000', 0.55)}`,
  })
  return stageRoot(theme, p, faces, PAGE_W, PAGE_H, MARGIN, [blur, fade, poster, right])
}
