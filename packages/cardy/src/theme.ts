/**
 * A theme is an app's brand on the shared card design: its logo, colours, the
 * domain shown when a card has no address, and the design versions that go into
 * storage keys. Bump a version whenever a change would alter that template's
 * pixels, so stored cards get new keys.
 */

/** A brand font: one font file (TTF or OTF; a variable font covers every weight). */
export type ThemeFont = {
  /** Family name the card uses for it, 1 to 63 characters. */
  family: string
  data: Uint8Array
}

export type Theme = {
  /** Key namespace: `[a-z0-9-]`, 1 to 63 long. */
  app: string
  /** Design version of each template, part of every key. */
  versions: { emoji: string; page: string }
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
    ink: string
    tile: string
  }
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
  versions: { emoji: '2026-12-07.1', page: '2026-12-07.1' },
  domain: 'your-app.example.com',
  logo: { image: new TextEncoder().encode(DEMO_LOGO), width: 44, height: 44, text: 'your-app' },
  colors: { background: '#FCC21B', ink: '#422B0D', tile: '#FFFFFF' },
}
