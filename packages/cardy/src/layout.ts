/**
 * The 1200×630 link card, as a takumi node tree: logo, eyebrow, title, subtitle
 * and footer on the left, the emoji tile or grid on the right. A port of Cardy's
 * Rust template, kept pixel for pixel.
 */
import type { Face } from './fit.ts'
import { splitAtLastSlash, splitAtSeparator } from './fit.ts'
import type { Theme } from './theme.ts'

export const HEADING_FAMILY = 'Bagel Fat One'
export const SANS_FAMILY = 'Noto Sans'

type Style = Record<string, string | number>
export type Node =
  | { type: 'container'; style: Style; children: Node[]; lang?: string }
  | { type: 'text'; text: string; style: Style }
  | { type: 'image'; src: Uint8Array; style: Style }

export type Faces = { heading: Face; sansBold: Face }

const ADDRESS_MAX_PX = 26
const ADDRESS_MIN_PX = 18
const ADDRESS_FLOOR_PX = 12
const INNER_WIDTH = 1056
const TILE_SPACE = 456
const GRID_SPACE = 396
const TITLE_STEPS: readonly (readonly [number, number, number])[] = [
  [76, 1.08, 2],
  [68, 1.08, 2],
  [60, 1.1, 3],
  [54, 1.1, 3],
  [48, 1.12, 3],
  [42, 1.12, 3],
]

const LEFT: Style = {
  display: 'flex',
  flexDirection: 'column',
  justifyContent: 'space-between',
  height: '100%',
  flex: 1,
  minWidth: 0,
}
const COLUMN: Style = { display: 'flex', flexDirection: 'column' }
const EYEBROW: Style = { fontSize: 24, fontWeight: 700, letterSpacing: 2, opacity: 0.75, marginBottom: 14 }
const SUBTITLE: Style = { fontSize: 30, fontWeight: 700, lineHeight: 1.35, marginTop: 22, lineClamp: 3 }
const DOMAIN: Style = { fontSize: 26, fontWeight: 700 }
const BIG_EMOJI: Style = { width: 260, height: 260 }
const GRID_CELL: Style = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: 156,
  height: 156,
}
const GRID_EMOJI: Style = { width: 132, height: 132 }
const GRID: Style = {
  display: 'flex',
  flexWrap: 'wrap',
  justifyContent: 'center',
  alignContent: 'center',
  gap: 28,
  width: 340,
  marginLeft: 56,
  flexShrink: 0,
}

const text = (value: string, style: Style): Node => ({ type: 'text', text: value, style })
const box = (children: Node[], style: Style): Node => ({ type: 'container', style, children })
const image = (src: Uint8Array, style: Style): Node => ({ type: 'image', src, style })

function root(theme: Theme, faces: Faces, children: Node[]): Node {
  return box(children, {
    display: 'flex',
    flexDirection: 'row',
    alignItems: 'center',
    width: 1200,
    height: 630,
    padding: '64px 72px',
    backgroundColor: theme.colors.background,
    color: theme.colors.ink,
    fontFamily: faces.sansBold.family,
  })
}

function tile(theme: Theme, art: Uint8Array): Node {
  return box([image(art, BIG_EMOJI)], {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    width: 400,
    height: 400,
    marginLeft: 56,
    flexShrink: 0,
    backgroundColor: theme.colors.tile,
    border: `6px solid ${theme.colors.ink}`,
    borderRadius: 64,
    boxShadow: `14px 14px 0 ${theme.colors.ink}`,
  })
}

function logo(theme: Theme, faces: Faces): Node {
  const { image: src, width, height, text: name } = theme.logo
  const mark = image(src, { width, height })
  if (name === undefined || name === '') return mark
  return box(
    [mark, text(name, { fontFamily: faces.heading.family, fontSize: 34, marginLeft: 14 })],
    { display: 'flex', flexDirection: 'row', alignItems: 'center' },
  )
}

function titleStyle(faces: Faces, title: string, width: number): Style {
  const step =
    TITLE_STEPS.find(([px, , max]) => {
      const n = faces.heading.lines(title, px, width)
      return n !== undefined && n <= max
    }) ?? (TITLE_STEPS[TITLE_STEPS.length - 1] as readonly [number, number, number])
  const [px, lineHeight, lines] = step
  return { fontFamily: faces.heading.family, fontSize: px, lineHeight, lineClamp: lines }
}

const addressStyle = (px: number): Style => ({
  fontSize: px,
  fontWeight: 700,
  lineHeight: 1.3,
  whiteSpace: 'nowrap',
})

function footer(theme: Theme, faces: Faces, address: string, width: number): Node {
  if (address === '') return text(theme.domain, DOMAIN)
  const face = faces.sansBold
  for (let px = ADDRESS_MAX_PX; px >= ADDRESS_MIN_PX; px--) {
    if (face.fits(address, px, width)) return text(address, addressStyle(px))
  }
  for (let px = ADDRESS_MAX_PX; px >= ADDRESS_MIN_PX; px--) {
    const split = [splitAtLastSlash(address), splitAtSeparator(face, address, px)].find(
      (s) => s !== undefined && face.fits(s[0], px, width) && face.fits(s[1], px, width),
    )
    if (split) {
      const style = addressStyle(px)
      return box([text(split[0], style), text(split[1], style)], COLUMN)
    }
  }
  for (let px = ADDRESS_MIN_PX - 1; px >= ADDRESS_FLOOR_PX; px--) {
    if (face.fits(address, px, width)) return text(address, addressStyle(px))
  }
  return text(address, addressStyle(ADDRESS_FLOOR_PX))
}

function left(
  theme: Theme,
  faces: Faces,
  eyebrow: string,
  title: string,
  subtitle: string,
  address: string,
  width: number,
): Node {
  const middle: Node[] = []
  if (eyebrow !== '') middle.push(text(eyebrow, EYEBROW))
  middle.push(text(title, titleStyle(faces, title, width)))
  if (subtitle !== '') middle.push(text(subtitle, SUBTITLE))
  return box([logo(theme, faces), box(middle, COLUMN), footer(theme, faces, address, width)], LEFT)
}

export function emojiCard(
  theme: Theme,
  faces: Faces,
  card: { art: Uint8Array; title: string; subtitle: string; label: string; address: string },
): Node {
  return root(theme, faces, [
    left(theme, faces, card.label, card.title, card.subtitle, card.address, INNER_WIDTH - TILE_SPACE),
    tile(theme, card.art),
  ])
}

export function pageCard(
  theme: Theme,
  faces: Faces,
  card: { art: Uint8Array[]; title: string; subtitle: string; address: string },
): Node {
  let beside: Node | undefined
  let width = INNER_WIDTH
  const [first] = card.art
  if (card.art.length === 1 && first) {
    beside = tile(theme, first)
    width = INNER_WIDTH - TILE_SPACE
  } else if (card.art.length > 1) {
    beside = box(
      card.art.map((a) => box([image(a, GRID_EMOJI)], GRID_CELL)),
      GRID,
    )
    width = INNER_WIDTH - GRID_SPACE
  }
  const children = [left(theme, faces, '', card.title, card.subtitle, card.address, width)]
  if (beside) children.push(beside)
  return root(theme, faces, children)
}
