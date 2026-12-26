/**
 * Turns card input into a validated, normalized card, or a field error.
 *
 * Text is trimmed and put in Unicode NFC, so the same words always give the same
 * key however the caller's platform composed them. Errors name the field and the
 * rule, never the value, so nothing the caller sent ends up in logs.
 */
import { IMAGE_MAX_BYTES, IMAGE_MAX_SIDE, IMAGE_MIN_SIDE, imageInfo } from './image.ts'

export const LOCALES = ['en', 'fr', 'es', 'ht'] as const
export type Locale = (typeof LOCALES)[number]

export const FORMATS = ['link', 'square', 'portrait', 'story', 'tall'] as const
export type Format = (typeof FORMATS)[number]

/** Pixel size of each format. Every card is a PNG. */
export const FORMAT_SIZES: Readonly<Record<Format, readonly [number, number]>> = {
  link: [1200, 630],
  square: [1080, 1080],
  portrait: [1000, 1500],
  story: [1080, 1920],
  tall: [1080, 1350],
}

export const TITLE_MAX = 80
export const SUBTITLE_MAX = 160
export const LABEL_MAX = 40
export const ADDRESS_MAX = 80
export const PAGE_EMOJI_MAX = 4
export const HIGHLIGHT_MAX = 24
export const ROW_TITLE_MAX = 80
export const ROW_SUBTITLE_MAX = 40
export const UPDATED_MAX = 48
export const RANKING_ROWS_MAX = 3
export const MAX_EMOJI_CODE_POINTS = 16
export const POSTER_DETAILS_MAX = 4
export const DETAIL_MAX = 32
export const CREDIT_MAX = 240

/** What a caller asks for. Optional text may be left out or empty. */
export type CardInput = {
  /** Defaults to `en`. */
  locale?: Locale | undefined
  /** Defaults to `link`. */
  format?: Format | undefined
  template: EmojiInput | PageInput | RankingInput | PosterInput
}

export type EmojiInput = {
  kind: 'emoji'
  emoji: string
  title: string
  subtitle?: string | undefined
  /** Small line above the title (a category, say). */
  label?: string | undefined
  /** Page address for the footer, without a scheme; empty for the theme's domain. */
  address?: string | undefined
}

export type PageInput = {
  kind: 'page'
  title: string
  subtitle?: string | undefined
  /** Up to four emoji, drawn beside the text. */
  emoji?: readonly string[] | undefined
  /** Chip above the title (`TRENDING`, `LIVE TV`), drawn uppercase. */
  label?: string | undefined
  /** One emoji before the chip's text (a red dot, say). */
  labelEmoji?: string | undefined
  address?: string | undefined
}

/** A top-3 list: tile, label, title (with an accent prefix), three rows, the update date. */
export type RankingInput = {
  kind: 'ranking'
  /** The tile: a flag or an emoji. */
  emoji: string
  title: string
  /** Start of the title drawn in the accent colour (`Top 10`). The title follows it after a space. */
  highlight?: string | undefined
  /** Small line above the title. */
  label?: string | undefined
  /** One to three rows, first place first. */
  rows: readonly { title: string; subtitle?: string | undefined }[]
  /** Already localized (`Updated 13 December 2026`). */
  updated?: string | undefined
}

/**
 * A title or a person: their poster or photo on the left, the text on the right, and the same
 * picture blurred behind the card. `link` format (1200×630) only.
 */
export type PosterInput = {
  kind: 'poster'
  /** PNG, JPEG or WebP bytes, at most 4 MB, 64 to 2500 px a side; drawn 2:3, cropped to fill. ~668×1002 is plenty. */
  poster: Uint8Array
  title: string
  subtitle?: string | undefined
  /** Chip above the title (`MOVIE`, `TV SHOW`), drawn uppercase. */
  label?: string | undefined
  /** Up to four short facts on one line under the title (`2024`, `2h 46m`, `PG-13`); the last ones are dropped if the line is full. */
  details?: readonly string[] | undefined
  address?: string | undefined
  /**
   * The picture's credit, already in the card's language (`Photo: Jane Doe, CC BY-SA 4.0`), small and muted beside the
   * footer. Drawn whole or not at all: never cut, and left out when it can't fit or the fonts lack one of its characters.
   */
  credit?: string | undefined
}

export type EmojiTemplate = {
  kind: 'emoji'
  emoji: string
  title: string
  subtitle: string
  label: string
  address: string
}

export type PageTemplate = {
  kind: 'page'
  title: string
  subtitle: string
  emoji: string[]
  label: string
  labelEmoji: string
  address: string
}

export type RankingTemplate = {
  kind: 'ranking'
  emoji: string
  title: string
  highlight: string
  label: string
  rows: { title: string; subtitle: string }[]
  updated: string
}

export type PosterTemplate = {
  kind: 'poster'
  poster: Uint8Array
  title: string
  subtitle: string
  label: string
  details: string[]
  address: string
  credit: string
}

/** A card that passed validation: trimmed NFC text, explicit locale and format. */
export type Card = {
  locale: Locale
  format: Format
  template: EmojiTemplate | PageTemplate | RankingTemplate | PosterTemplate
}

export class CardValidationError extends Error {
  readonly field: string
  readonly rule: string
  constructor(field: string, rule: string) {
    super(`${field}: ${rule}`)
    this.name = 'CardValidationError'
    this.field = field
    this.rule = rule
  }
}

export type ValidateOptions = {
  /**
   * Whether the art set has this emoji. Without it, only the emoji's shape is
   * checked and an unknown emoji fails later, at render time.
   */
  hasEmoji?: ((emoji: string) => boolean) | undefined
}

/** Unicode White_Space, as Rust's `char::is_whitespace` (JS `\s` differs). */
const WHITE_SPACE = '\\t\\n\\v\\f\\r \\u0085\\u00A0\\u1680\\u2000-\\u200A\\u2028\\u2029\\u202F\\u205F\\u3000'
const TRIM = new RegExp(`^[${WHITE_SPACE}]+|[${WHITE_SPACE}]+$`, 'g')
const HAS_SPACE = new RegExp(`[${WHITE_SPACE}]`)
export const SPACES = new RegExp(`[${WHITE_SPACE}]+`)

export function trim(value: string): string {
  return value.replace(TRIM, '')
}

/**
 * Bidi overrides and isolates can reorder or hide text; zero-width and BOM
 * characters, fillers, soft hyphens and tag characters can hide it; line and
 * paragraph separators break lines.
 */
function isForbiddenFormat(cp: number): boolean {
  return (
    cp === 0x00ad ||
    cp === 0x034f ||
    cp === 0x061c ||
    cp === 0x115f ||
    cp === 0x1160 ||
    cp === 0x180e ||
    cp === 0x3164 ||
    cp === 0xffa0 ||
    (cp >= 0x206a && cp <= 0x206f) ||
    cp === 0x200b ||
    cp === 0x200e ||
    cp === 0x200f ||
    (cp >= 0x2028 && cp <= 0x202e) ||
    (cp >= 0x2060 && cp <= 0x2064) ||
    (cp >= 0x2066 && cp <= 0x2069) ||
    cp === 0xfeff ||
    (cp >= 0xfff9 && cp <= 0xfffb)
  )
}

/** Tag characters: invisible in text (they belong only in subdivision flag emoji). */
function isTag(cp: number): boolean {
  return cp >= 0xe0000 && cp <= 0xe007f
}

/** Unicode general category Cc. */
function isControl(cp: number): boolean {
  return cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f)
}

const encoder = new TextEncoder()

function utf8Length(value: string): number {
  return encoder.encode(value).length
}

function codePoints(value: string): number[] {
  return Array.from(value, (c) => c.codePointAt(0) ?? 0)
}

function text(field: string, value: unknown, min: number, max: number): string {
  if (value === undefined || value === null) value = ''
  if (typeof value !== 'string') throw new CardValidationError(field, 'must be text')
  const trimmed = trim(value)
  // Cheap bound first, so a huge string is never walked character by character.
  // NFD input can be longer than its NFC form, hence the extra room.
  if (trimmed.length > max * 8) throw new CardValidationError(field, 'too long')
  if (!trimmed.isWellFormed()) throw new CardValidationError(field, 'contains control or hidden characters')
  const nfc = trimmed.normalize('NFC')
  const cps = codePoints(nfc)
  if (cps.length < min) throw new CardValidationError(field, 'required')
  if (cps.length > max) throw new CardValidationError(field, 'too long')
  if (cps.some((cp) => isControl(cp) || isForbiddenFormat(cp) || isTag(cp))) {
    throw new CardValidationError(field, 'contains control or hidden characters')
  }
  return nfc
}

function isEmojiCodePoint(cp: number): boolean {
  return (
    (cp >= 0x30 && cp <= 0x39) ||
    cp === 0x23 ||
    cp === 0x2a ||
    cp === 0x200d ||
    (cp >= 0xfe00 && cp <= 0xfe0f) ||
    cp === 0x20e3 ||
    cp === 0xa9 ||
    cp === 0xae ||
    (cp >= 0x2000 && cp <= 0x2bff) ||
    (cp >= 0x3000 && cp <= 0x303f) ||
    (cp >= 0x3290 && cp <= 0x329f) ||
    (cp >= 0x1f000 && cp <= 0x1faff) ||
    (cp >= 0xe0020 && cp <= 0xe007f)
  )
}

function emoji(field: string, value: unknown, options: ValidateOptions): string {
  if (typeof value !== 'string') throw new CardValidationError(field, 'required')
  const trimmed = trim(value)
  if (trimmed === '') throw new CardValidationError(field, 'required')
  if (trimmed.length > MAX_EMOJI_CODE_POINTS * 4 || utf8Length(trimmed) > MAX_EMOJI_CODE_POINTS * 4) {
    throw new CardValidationError(field, 'too long')
  }
  const cps = codePoints(trimmed)
  if (cps.length > MAX_EMOJI_CODE_POINTS) throw new CardValidationError(field, 'too long')
  if (!cps.every(isEmojiCodePoint) || cps.some(isForbiddenFormat)) {
    throw new CardValidationError(field, 'not an emoji')
  }
  if (options.hasEmoji && !options.hasEmoji(trimmed)) {
    throw new CardValidationError(field, 'unknown emoji')
  }
  return trimmed
}

const LABEL = /^[A-Za-z0-9-]+$/

function address(field: string, raw: unknown): string {
  const value = text(field, raw, 0, ADDRESS_MAX)
  if (value === '') return value
  if (value.includes('://')) throw new CardValidationError(field, 'must not have a scheme')
  if (HAS_SPACE.test(value)) throw new CardValidationError(field, 'must not contain spaces')
  const slash = value.indexOf('/')
  const host = slash < 0 ? value : value.slice(0, slash)
  const path = slash < 0 ? '' : value.slice(slash + 1)
  const labelsOk = host
    .split('.')
    .every((l) => l.length > 0 && l.length <= 63 && !l.startsWith('-') && !l.endsWith('-') && LABEL.test(l))
  if (!host.includes('.') || !labelsOk) throw new CardValidationError(field, 'must start with a host name')
  return path === '' ? host.toLowerCase() : `${host.toLowerCase()}/${path}`
}

function oneOf<T extends string>(field: string, value: unknown, allowed: readonly T[], fallback: T): T {
  if (value === undefined || value === null || value === '') return fallback
  if (typeof value === 'string' && (allowed as readonly string[]).includes(value)) return value as T
  throw new CardValidationError(field, 'unknown')
}

/** Validates and normalizes `input`. Throws {@link CardValidationError}. */
export function validateCard(input: CardInput, options: ValidateOptions = {}): Card {
  if (typeof input !== 'object' || input === null) throw new CardValidationError('card', 'required')
  const locale = oneOf('locale', input.locale, LOCALES, 'en')
  const format = oneOf('format', input.format, FORMATS, 'link')
  const t = input.template as EmojiInput | PageInput | RankingInput | PosterInput | undefined
  if (typeof t !== 'object' || t === null) throw new CardValidationError('template', 'required')
  if (t.kind === 'emoji') {
    return {
      locale,
      format,
      template: {
        kind: 'emoji',
        emoji: emoji('emoji.emoji', t.emoji, options),
        title: text('emoji.title', t.title, 1, TITLE_MAX),
        subtitle: text('emoji.subtitle', t.subtitle, 0, SUBTITLE_MAX),
        label: text('emoji.label', t.label, 0, LABEL_MAX),
        address: address('emoji.address', t.address),
      },
    }
  }
  if (t.kind === 'page') {
    const list: unknown = t.emoji ?? []
    if (!Array.isArray(list)) throw new CardValidationError('page.emoji', 'must be a list')
    if (list.length > PAGE_EMOJI_MAX) throw new CardValidationError('page.emoji', 'too many')
    return {
      locale,
      format,
      template: {
        kind: 'page',
        title: text('page.title', t.title, 1, TITLE_MAX),
        subtitle: text('page.subtitle', t.subtitle, 0, SUBTITLE_MAX),
        emoji: list.map((e: unknown) => emoji('page.emoji', e, options)),
        label: text('page.label', t.label, 0, LABEL_MAX),
        labelEmoji:
          t.labelEmoji === undefined || t.labelEmoji === '' ? '' : emoji('page.labelEmoji', t.labelEmoji, options),
        address: address('page.address', t.address),
      },
    }
  }
  if (t.kind === 'ranking') {
    const rows: unknown = t.rows
    if (!Array.isArray(rows) || rows.length === 0) throw new CardValidationError('ranking.rows', 'required')
    if (rows.length > RANKING_ROWS_MAX) throw new CardValidationError('ranking.rows', 'too many')
    return {
      locale,
      format,
      template: {
        kind: 'ranking',
        emoji: emoji('ranking.emoji', t.emoji, options),
        title: text('ranking.title', t.title, 1, TITLE_MAX),
        highlight: text('ranking.highlight', t.highlight, 0, HIGHLIGHT_MAX),
        label: text('ranking.label', t.label, 0, LABEL_MAX),
        rows: rows.map((r: unknown) => {
          if (typeof r !== 'object' || r === null) throw new CardValidationError('ranking.rows', 'must be rows')
          const row = r as { title?: unknown; subtitle?: unknown }
          return {
            title: text('ranking.rows.title', row.title, 1, ROW_TITLE_MAX),
            subtitle: text('ranking.rows.subtitle', row.subtitle, 0, ROW_SUBTITLE_MAX),
          }
        }),
        updated: text('ranking.updated', t.updated, 0, UPDATED_MAX),
      },
    }
  }
  if (t.kind === 'poster') {
    const list: unknown = t.details ?? []
    if (!Array.isArray(list)) throw new CardValidationError('poster.details', 'must be a list')
    if (list.length > POSTER_DETAILS_MAX) throw new CardValidationError('poster.details', 'too many')
    return {
      locale,
      format,
      template: {
        kind: 'poster',
        poster: posterImage('poster.poster', t.poster),
        title: text('poster.title', t.title, 1, TITLE_MAX),
        subtitle: text('poster.subtitle', t.subtitle, 0, SUBTITLE_MAX),
        label: text('poster.label', t.label, 0, LABEL_MAX),
        details: list.map((d: unknown) => text('poster.details', d, 1, DETAIL_MAX)),
        address: address('poster.address', t.address),
        credit: text('poster.credit', t.credit, 0, CREDIT_MAX),
      },
    }
  }
  throw new CardValidationError('template', 'unknown')
}

/** PNG, JPEG or WebP bytes within the size limits (src/image.ts). */
function posterImage(field: string, value: unknown): Uint8Array {
  if (!(value instanceof Uint8Array) || value.length === 0) throw new CardValidationError(field, 'required')
  if (value.length > IMAGE_MAX_BYTES) throw new CardValidationError(field, 'too large')
  const info = imageInfo(value)
  if (!info) throw new CardValidationError(field, 'not a PNG, JPEG or WebP image')
  const sides = [info.width, info.height]
  if (sides.some((n) => n < IMAGE_MIN_SIDE)) throw new CardValidationError(field, 'too small')
  if (sides.some((n) => n > IMAGE_MAX_SIDE)) throw new CardValidationError(field, 'too large')
  return value
}
