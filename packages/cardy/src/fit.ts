/**
 * Text fitting: measures text with the card's fonts so the layout can pick the
 * largest font size that fits its box, instead of letting the renderer wrap
 * mid-word or cut the text with an ellipsis.
 *
 * A width is the sum of the characters' advance widths (no kerning or shaping),
 * exact enough for the Latin-script text these cards carry, and the same rule
 * Cardy's Rust service uses, so both pick the same sizes. Advances come from
 * the renderer itself (each character measured once, then cached); whether a
 * font has a character comes from its `cmap` table.
 */
import { SPACES } from './validate.ts'

/** Share of the box width a measured line may use. */
const SAFETY = 0.96
/** Advance used for a character the font lacks (drawn by a fallback font). */
const MISSING_EM = 0.6
/** Size characters are measured at; widths are then read in ems. */
const PROBE_PX = 10_000

/** The part of a takumi renderer fitting needs (native and wasm have it). */
export type Measurer = {
  measure(node: never, options?: never): Promise<{ children: { runs: { width: number }[] }[] }>
}

/** Code points a TrueType/OpenType font maps (cmap formats 4 and 12). */
export function cmapCodePoints(font: Uint8Array): (cp: number) => boolean {
  const view = new DataView(font.buffer, font.byteOffset, font.byteLength)
  // WOFF and WOFF2 are compressed: their cmap can't be read without unpacking. Treat every character as
  // present; the renderer measures each one in this family (and falls back itself for missing glyphs).
  const magic = font.byteLength >= 4 ? view.getUint32(0) : 0
  if (magic === 0x774f4646 /* wOFF */ || magic === 0x774f4632 /* wOF2 */) return () => true
  const numTables = view.getUint16(4)
  let cmap = -1
  for (let i = 0; i < numTables; i++) {
    const rec = 12 + i * 16
    if (view.getUint32(rec) === 0x636d6170 /* 'cmap' */) cmap = view.getUint32(rec + 8)
  }
  if (cmap < 0) throw new Error('font has no cmap table')
  const subtables = view.getUint16(cmap + 2)
  let best = -1
  let bestFormat = 0
  for (let i = 0; i < subtables; i++) {
    const platform = view.getUint16(cmap + 4 + i * 8)
    const encoding = view.getUint16(cmap + 6 + i * 8)
    const offset = cmap + view.getUint32(cmap + 8 + i * 8)
    const format = view.getUint16(offset)
    const unicode = platform === 0 || (platform === 3 && (encoding === 1 || encoding === 10))
    if (!unicode) continue
    if (format === 12 || (format === 4 && bestFormat !== 12)) {
      best = offset
      bestFormat = format
    }
  }
  if (best < 0) throw new Error('font has no Unicode cmap')
  const ranges: [number, number][] = []
  if (bestFormat === 12) {
    const groups = view.getUint32(best + 12)
    for (let i = 0; i < groups; i++) {
      const g = best + 16 + i * 12
      if (view.getUint32(g + 8) !== 0) ranges.push([view.getUint32(g), view.getUint32(g + 4)])
    }
  } else {
    const segX2 = view.getUint16(best + 6)
    const ends = best + 14
    const starts = ends + segX2 + 2
    const deltas = starts + segX2
    const offsets = deltas + segX2
    for (let i = 0; i < segX2 / 2; i++) {
      const start = view.getUint16(starts + i * 2)
      const end = view.getUint16(ends + i * 2)
      const delta = view.getUint16(deltas + i * 2)
      const rangeOffset = view.getUint16(offsets + i * 2)
      for (let c = start; c <= end && c !== 0xffff; c++) {
        let glyph: number
        if (rangeOffset === 0) glyph = (c + delta) & 0xffff
        else {
          const at = offsets + i * 2 + rangeOffset + (c - start) * 2
          const raw = view.getUint16(at)
          glyph = raw === 0 ? 0 : (raw + delta) & 0xffff
        }
        if (glyph !== 0) ranges.push([c, c])
      }
    }
  }
  ranges.sort((a, b) => a[0] - b[0])
  return (cp) => {
    let lo = 0
    let hi = ranges.length - 1
    while (lo <= hi) {
      const mid = (lo + hi) >> 1
      const r = ranges[mid] as [number, number]
      if (cp < r[0]) hi = mid - 1
      else if (cp > r[1]) lo = mid + 1
      else return true
    }
    return false
  }
}

/** One font at one weight, measuring in ems. Call {@link Face.load} before measuring. */
export class Face {
  private readonly ems = new Map<string, number>()
  constructor(
    readonly family: string,
    readonly weight: number,
    private readonly has: (cp: number) => boolean,
  ) {}

  /** Measures every character of `texts` not measured yet, in one renderer call. */
  async load(renderer: Measurer, texts: readonly string[]): Promise<void> {
    const missing = new Set<string>()
    for (const t of texts) {
      for (const c of t) {
        if (!this.ems.has(c) && this.has(c.codePointAt(0) ?? 0)) missing.add(c)
      }
    }
    if (missing.size === 0) return
    const chars = [...missing]
    const node = {
      type: 'container',
      style: { display: 'flex', flexDirection: 'column', alignItems: 'flex-start' },
      children: chars.map((text) => ({
        type: 'text',
        text,
        style: {
          fontFamily: this.family,
          fontWeight: this.weight,
          fontSize: PROBE_PX,
          lineHeight: 1,
          whiteSpace: 'pre',
        },
      })),
    }
    const measured = await renderer.measure(node as never)
    chars.forEach((c, i) => {
      const run = measured.children[i]?.runs[0]
      this.ems.set(c, run ? run.width / PROBE_PX : MISSING_EM)
    })
  }

  /** Width of `text` in pixels at `px`. */
  width(text: string, px: number): number {
    let ems = 0
    for (const c of text) ems += this.ems.get(c) ?? MISSING_EM
    return ems * px
  }

  /**
   * Lines `text` takes at `px` in a box `width` wide, breaking at spaces, or
   * `undefined` when one word alone is wider than the box (it would be split).
   */
  lines(text: string, px: number, width: number): number | undefined {
    const max = width * SAFETY
    const space = this.width(' ', px)
    let lines = 1
    let line = 0
    for (const word of text.split(SPACES)) {
      if (word === '') continue
      const w = this.width(word, px)
      if (w > max) return undefined
      if (line === 0) line = w
      else if (line + space + w <= max) line += space + w
      else {
        lines += 1
        line = w
      }
    }
    return lines
  }

  /** Whether `text` fits on one line at `px` in a box `width` wide. */
  fits(text: string, px: number, width: number): boolean {
    return this.width(text, px) <= width * SAFETY
  }
}

/** Splits after the last `/`, keeping the page's slug whole on the second line. */
export function splitAtLastSlash(text: string): [string, string] | undefined {
  const i = text.lastIndexOf('/')
  if (i < 0) return undefined
  const b = text.slice(i + 1)
  return b === '' ? undefined : [text.slice(0, i + 1), b]
}

/**
 * Splits in two after a `/` or `-`, where the longer half is shortest, so a long
 * address never breaks inside a word.
 */
export function splitAtSeparator(face: Face, text: string, px: number): [string, string] | undefined {
  let best: [string, string] | undefined
  let bestWidth = Infinity
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (c !== '/' && c !== '-') continue
    const a = text.slice(0, i + 1)
    const b = text.slice(i + 1)
    if (a === '' || b === '') continue
    const w = Math.max(face.width(a, px), face.width(b, px))
    if (w < bestWidth) {
      best = [a, b]
      bestWidth = w
    }
  }
  return best
}
