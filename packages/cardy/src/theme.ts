/**
 * A theme is an app's brand on the shared card design: its logo, colours, the
 * domain shown when a card has no address, and the design versions that go into
 * storage keys. Bump a version whenever a change would alter that template's
 * pixels, so stored cards get new keys.
 */

/** A brand font: one font file (TTF, OTF, WOFF or WOFF2; a variable font covers every weight). */
export type ThemeFont = {
  /** Family name the card uses for it, 1 to 63 characters. */
  family: string
  data: Uint8Array
  /** Weight of page and ranking titles in this font (heading only). Default 700. */
  weight?: number | undefined
}

export type Theme = {
  /** Key namespace: `[a-z0-9-]`, 1 to 63 long. */
  app: string
  /** Design version of each template, part of every key. */
  versions: { emoji: string; page: string; ranking?: string | undefined; poster?: string | undefined }
  /** Footer text of a card without an address. */
  domain: string
  logo: {
    /** SVG or PNG bytes. */
    image: Uint8Array
    width: number
    height: number
    /** Name set beside the image in the heading font; leave out for a word-mark image. */
    text?: string | undefined
  }
  colors: {
    background: string
    /** Titles and row titles. */
    ink: string
    /** Emoji template tile; the top of page and ranking art tiles. */
    tile: string
    /** Subtitles, row subtitles, ranking footer. Default `ink`. */
    muted?: string | undefined
    /** Accent text: chip, footer address, ranking label and highlight. Default `ink`. Use `#rrggbb`. */
    accent?: string | undefined
    /** Text on an accent fill. Default `background`. */
    accentInk?: string | undefined
    /**
     * Accent for fills, borders, the glow and shadows, when it differs from the
     * text accent (a red too dark for small text, say). Default `accent`.
     */
    accentFill?: string | undefined
    /** Bottom of page art tiles' gradient. Default `tile`. */
    tileTo?: string | undefined
    /** Ranking panel. Default a lighter `background`. */
    panel?: string | undefined
    /** Ranking rows. Default a lighter `panel`. */
    row?: string | undefined
  }
  /**
   * Page cards: a 1200×630 SVG or PNG drawn behind everything, instead of the
   * accent glow.
   */
  backdrop?: Uint8Array | undefined
  /**
   * Page card footer: `domain` (default) shows `domain` only; `path` shows the
   * card's address when it has one.
   */
  footer?: 'domain' | 'path' | undefined
  /**
   * The app's own fonts. `heading`: titles and the logo name (default Bagel Fat
   * One). `body`: the label, subtitle and footer, drawn at 400 and 700 (default
   * Noto Sans). Characters a font lacks fall back to the bundled fonts. Bump
   * `versions` when you change them: the pixels change.
   */
  fonts?: { heading?: ThemeFont | undefined; body?: ThemeFont | undefined } | undefined
}

const DEMO_LOGO =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" role="img" aria-label="Demo mark"><rect x="2" y="2" width="60" height="60" rx="16" fill="#422B0D"/><path d="M32 12 L37.5 26.5 L52 32 L37.5 37.5 L32 52 L26.5 37.5 L12 32 L26.5 26.5 Z" fill="#FCC21B"/></svg>'

/** The neutral theme Cardy's golden images are drawn with. */
export const demoTheme: Theme = {
  app: 'demo',
  versions: { emoji: '2026-12-07.1', page: '2026-12-13.1', ranking: '2026-12-13.1', poster: '2026-12-20.1' },
  domain: 'your-app.example.com',
  logo: { image: new TextEncoder().encode(DEMO_LOGO), width: 44, height: 44, text: 'your-app' },
  colors: { background: '#FCC21B', ink: '#422B0D', tile: '#FFFFFF' },
}
