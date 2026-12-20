/**
 * Renders the 0.3 design samples (Fable's spec, 2026-12-13) into samples/: Cinetta and OnAir page cards in
 * en, fr and es, long and short titles, Cinetta poster cards, and a Top Facts ranking card, wide and tall.
 *
 * The apps' logos and fonts aren't in this public repo: they're read from the apps' own checkouts next to
 * this one (`--apps <dir>`, default ../../.. from here) and from `--fonts <dir>`:
 *   Inter.woff2 (variable), BricolageGrotesque.woff2 (variable), and SpaceGrotesk.woff2 (Cinetta's heading:
 *   space-grotesk-latin-700-normal.woff2 from @fontsource/space-grotesk; Inter Bold stands in without it).
 * Run: bun scripts/samples.ts --fonts <dir> [--apps <dir>]
 */
import { mkdir } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { Renderer } from '@takumi-rs/core'
import { type CardInput, createCardy, type Theme } from '../src/native.ts'

const { values } = parseArgs({ options: { fonts: { type: 'string' }, apps: { type: 'string' } } })
if (!values.fonts) throw new Error('--fonts <dir> is required')
const fontsDir = values.fonts
const apps = values.apps ?? resolve(import.meta.dir, '../../../..')
const out = resolve(import.meta.dir, '../samples')
await mkdir(out, { recursive: true })

const read = async (p: string) => new Uint8Array(await Bun.file(p).arrayBuffer())
const exists = (p: string) => Bun.file(p).exists()

/** The logo SVG and its size, from its viewBox. */
async function logo(path: string) {
  const svg = await read(path)
  const box = /viewBox="([^"]+)"/
    .exec(new TextDecoder().decode(svg.subarray(0, 600)))?.[1]
    ?.split(/\s+/)
    .map(Number)
  if (!box || box.length !== 4) throw new Error(`no viewBox in ${path}`)
  return { image: svg, width: box[2] as number, height: box[3] as number }
}

const inter = await read(join(fontsDir, 'Inter.woff2'))
const bricolage = await read(join(fontsDir, 'BricolageGrotesque.woff2'))
const groteskPath = join(fontsDir, 'SpaceGrotesk.woff2')
const hasGrotesk = await exists(groteskPath)

const cinetta: Theme = {
  app: 'cinetta',
  versions: { emoji: '2026-12-13.1', page: '2026-12-13.1' },
  domain: 'cinetta.app',
  logo: await logo(join(apps, 'cinetta/branding/logo-on-dark.svg')),
  colors: {
    background: '#0B0B10',
    ink: '#F1F1F6',
    muted: '#B3B4C0',
    accent: '#F59E0B',
    accentInk: '#14110A',
    tile: '#222331',
    tileTo: '#15161F',
  },
  fonts: {
    heading: hasGrotesk
      ? { family: 'Space Grotesk', data: await read(groteskPath), weight: 700 }
      : { family: 'Inter Display', data: inter, weight: 700 },
    body: { family: 'Inter', data: inter },
  },
}

const onair: Theme = {
  app: 'onair',
  versions: { emoji: '2026-12-13.1', page: '2026-12-13.1' },
  domain: 'onairnow.app',
  logo: await logo(join(apps, 'on-air/branding/logo-on-dark.svg')),
  colors: {
    background: '#0B0B0E',
    ink: '#EEEEF1',
    muted: '#AAAAB2',
    accent: '#FD7466',
    accentFill: '#F5312C',
    accentInk: '#FFFFFF',
    tile: '#1B1B21',
    tileTo: '#111115',
  },
  fonts: { heading: { family: 'Inter Heavy', data: inter, weight: 800 }, body: { family: 'Inter', data: inter } },
}

// Section 3 has no Top Facts values: these come from Top Facts' branding README (Night, text on dark, the
// "Facts on dark" pink → violet) and its fonts (Bricolage Grotesque ExtraBold, Inter).
const topFacts: Theme = {
  app: 'top-facts',
  versions: { emoji: '2026-12-13.1', page: '2026-12-13.1', ranking: '2026-12-13.1' },
  domain: 'top-facts.jgb.solutions',
  logo: await logo(join(apps, 'Top-Facts/branding/logo-on-dark.svg')),
  colors: {
    background: '#0c0816',
    ink: '#f6f4fb',
    muted: '#b9b3cc',
    accent: '#f472b6',
    accentFill: '#a78bfa',
    accentInk: '#1c172b',
    tile: '#221a36',
    panel: '#151024',
    row: '#211936',
  },
  fonts: {
    heading: { family: 'Bricolage Grotesque', data: bricolage, weight: 800 },
    body: { family: 'Inter', data: inter },
  },
}

type Sample = [name: string, theme: Theme, input: CardInput]
const page = (
  locale: 'en' | 'fr' | 'es',
  title: string,
  subtitle: string,
  emoji: string[],
  label = '',
  labelEmoji = '',
): CardInput => ({ locale, template: { kind: 'page', title, subtitle, emoji, label, labelEmoji } })

const samples: Sample[] = [
  [
    'cinetta-en-long',
    cinetta,
    page(
      'en',
      'Trending movies and TV shows everyone is watching this week',
      'What the world is streaming right now, updated every day from the charts.',
      ['🔥'],
      'Trending',
    ),
  ],
  [
    'cinetta-en-short',
    cinetta,
    page('en', 'Top rated movies', 'The best-reviewed films of all time, by audiences and critics.', ['⭐']),
  ],
  [
    'cinetta-en-home',
    cinetta,
    page('en', 'Find something to watch tonight', 'Movies and shows on every streaming service, in one place.', ['🍿']),
  ],
  [
    'cinetta-fr-long',
    cinetta,
    page(
      'fr',
      'Les films et séries les plus regardés de la semaine dans le monde',
      'Ce que tout le monde regarde en ce moment, mis à jour chaque jour.',
      ['🔥'],
      'Tendances',
    ),
  ],
  [
    'cinetta-fr-short',
    cinetta,
    page('fr', 'Films d’horreur', 'Les meilleurs films pour avoir peur ce soir, sur toutes les plateformes.', ['👻']),
  ],
  [
    'cinetta-es-long',
    cinetta,
    page(
      'es',
      'Las mejores películas de ciencia ficción para ver en streaming',
      'Viajes en el tiempo, otros planetas y futuros posibles, en todas las plataformas.',
      ['🚀'],
    ),
  ],
  [
    'cinetta-es-person',
    cinetta,
    page(
      'es',
      'Penélope Cruz',
      'Actriz española: sus películas y series, de la más reciente a la primera.',
      ['🌟'],
      'Persona',
    ),
  ],
  [
    'onair-en-long',
    onair,
    page(
      'en',
      'Live TV channels from France, free to watch online',
      'News, sport and entertainment channels streaming live right now.',
      ['📺', '🇫🇷'],
      'Live TV',
      '🔴',
    ),
  ],
  [
    'onair-en-short',
    onair,
    page('en', 'Podcasts', 'Shows from around the world, in every language.', ['🎙️'], 'Podcasts', '🔴'),
  ],
  [
    'onair-fr-long',
    onair,
    page(
      'fr',
      'Les radios en direct de Belgique, à écouter gratuitement',
      'Musique, info et sport : toutes les stations belges en un seul endroit.',
      ['📻', '🇧🇪'],
      'Radio',
      '🔴',
    ),
  ],
  [
    'onair-es-long',
    onair,
    page(
      'es',
      'Canales de televisión en vivo de México para ver gratis',
      'Noticias, deportes y entretenimiento en directo, desde cualquier lugar.',
      ['📺', '🇲🇽'],
      'TV en vivo',
      '🔴',
    ),
  ],
  [
    'onair-es-short',
    onair,
    page('es', 'Fútbol en vivo', 'Los partidos de hoy en televisión y radio.', ['⚽'], 'TV en vivo', '🔴'),
  ],
]

// Poster cards with the invented pictures in test/fixtures (scripts/poster-fixtures.ts).
const fixture = (name: string) => read(resolve(import.meta.dir, '../test/fixtures', name))
const [posterJpg, photoWebp] = await Promise.all([fixture('poster.jpg'), fixture('photo.webp')])
samples.push(
  [
    'cinetta-en-poster',
    cinetta,
    {
      locale: 'en',
      template: {
        kind: 'poster',
        poster: posterJpg,
        label: 'Movie',
        title: 'The Long Dusk',
        details: ['2026', '2h 14m', 'PG-13', 'Drama'],
        subtitle: 'A lighthouse keeper and her estranged son share one last summer on a vanishing island.',
      },
    },
  ],
  [
    'cinetta-fr-poster-long',
    cinetta,
    {
      locale: 'fr',
      template: {
        kind: 'poster',
        poster: posterJpg,
        label: 'Série',
        title: 'Les Chroniques de la Longue Nuit : Saison 3, Épisode 7',
        details: ['2026', '52 min'],
        subtitle: "Quand la lumière ne revient plus, le village doit choisir entre partir et attendre l'aube qui ne vient pas.",
      },
    },
  ],
  [
    'cinetta-es-poster-person',
    cinetta,
    {
      locale: 'es',
      template: {
        kind: 'poster',
        poster: photoWebp,
        label: 'Persona',
        title: 'Marisol Etxeberria',
        details: ['Actuación', 'Nacida en 1984'],
        subtitle: 'Conocida por La larga noche, Mareas y El faro.',
      },
    },
  ],
)

// The footer's opt-in mode: the page's path, split and shrunk to fit (default is the domain only).
const cinettaPath: Theme = { ...cinetta, footer: 'path' }
samples.push(
  [
    'cinetta-en-footer-path',
    cinettaPath,
    {
      locale: 'en',
      template: {
        kind: 'page',
        title: 'Best crime movies',
        subtitle: 'Heists, detectives and the people who chase them.',
        emoji: ['🕵️'],
        address: 'cinetta.app/genres/crime-movies-to-watch-tonight',
      },
    },
  ],
  [
    'cinetta-en-four-genres',
    cinetta,
    page('en', 'Movie genres', 'Drama, comedy, horror and more: browse films by what you feel like.', [
      '🎭',
      '😂',
      '👻',
      '🚀',
    ]),
  ],
)

const ranking = (format: 'link' | 'tall'): CardInput => ({
  locale: 'en',
  format,
  template: {
    kind: 'ranking',
    emoji: '🏝️',
    label: 'Geography',
    highlight: 'Top 10',
    title: 'countries with the most islands in the world',
    rows: [
      { title: 'Sweden', subtitle: '267,570 islands' },
      { title: 'Norway', subtitle: '239,057 islands' },
      { title: 'Finland', subtitle: '178,947 islands' },
    ],
    updated: 'Updated 13 December 2026',
  },
})
samples.push(
  ['top-facts-ranking-wide', topFacts, ranking('link')],
  ['top-facts-ranking-tall', topFacts, ranking('tall')],
)
samples.push([
  'top-facts-ranking-long-rows',
  topFacts,
  {
    locale: 'fr',
    template: {
      kind: 'ranking',
      emoji: '🇯🇵',
      label: 'Culture',
      highlight: 'Top 5',
      title: 'des plus anciens temples encore debout au Japon',
      rows: [
        { title: 'Hōryū-ji, le temple bouddhiste de Nara classé au patrimoine mondial', subtitle: 'Construit en 607' },
        { title: 'Shitennō-ji', subtitle: 'Fondé en 593' },
        { title: 'Asuka-dera', subtitle: 'Fondé en 596' },
      ],
      updated: 'Mis à jour le 13 décembre 2026',
    },
  },
])

// ---- Section 5 checks that can be measured: contrast (2), PNG size (12), thumbnails (11). The rest hold by
// construction in src/stage.ts (margins, sizes, line limits, gaps, emoji fill); CHECKS.md lists them.
function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16)
  const ch = (v: number) => {
    const c = v / 255
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  }
  return 0.2126 * ch((n >> 16) & 255) + 0.7152 * ch((n >> 8) & 255) + 0.0722 * ch(n & 255)
}
function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((m, n) => n - m) as [number, number]
  return (x + 0.05) / (y + 0.05)
}
/** `fg` at `a` alpha over `bg`, as `#rrggbb`. */
function over(fg: string, a: number, bg: string): string {
  const f = Number.parseInt(fg.slice(1), 16)
  const g = Number.parseInt(bg.slice(1), 16)
  const mix = (sh: number) => Math.round(((f >> sh) & 255) * a + ((g >> sh) & 255) * (1 - a))
  return `#${[16, 8, 0].map((sh) => mix(sh).toString(16).padStart(2, '0')).join('')}`
}

const report: string[] = []
const line = (name: string, value: number, min: number) =>
  report.push(`| ${name} | ${value.toFixed(1)}:1 | ≥ ${min} | ${value >= min ? 'pass' : '**FAIL**'} |`)
for (const theme of [cinetta, onair, topFacts]) {
  const c = theme.colors
  const accent = c.accent ?? c.ink
  const fill = c.accentFill ?? accent
  report.push(`\n**${theme.app}**\n`, '| Pair | Contrast | Needs | |', '|---|---|---|---|')
  if (theme === topFacts) {
    const panel = c.panel as string
    const row = c.row as string
    line('title on panel', contrast(c.ink, panel), 7)
    line('label / highlight on panel', contrast(accent, panel), 4.5)
    line('row title on row', contrast(c.ink, row), 7)
    line('row subtitle on row', contrast(c.muted ?? c.ink, row), 4.5)
    line('footer on panel', contrast(c.muted ?? c.ink, panel), 4.5)
  } else {
    // The glow brightens the bottom right up to 22 % of the fill colour; text sits left of it, so the
    // worst case for text is checked on a 10 % blend.
    const glow = over(fill, 0.1, c.background)
    line('title on background', contrast(c.ink, c.background), 7)
    line('subtitle on background', contrast(c.muted ?? c.ink, c.background), 7)
    line('subtitle on glow (10 %)', contrast(c.muted ?? c.ink, glow), 7)
    line('chip text on chip (fill 16 %)', contrast(accent, over(fill, 0.16, c.background)), 4.5)
    line('footer address on background', contrast(accent, c.background), 4.5)
  }
}

const BY_DESIGN = `These hold by construction in src/stage.ts, for every card:

1. Margins: page text and art sit 64 px in; the rotated art tile and its shadow stay inside 40 px. Ranking panels are inset 40 (wide) and 48 (tall).
3. Sizes: page title 48–80 px, subtitle 26–30 px, chip 20 px, footer 20–24 px; ranking text 22 px and up (wide), 28 px and up (tall).
4. Line limits: page title 2 lines (3 at 56 and 48 px), subtitle 2; ranking title 2 (wide) or 3 (tall); row titles 1.
5. No "…" in page titles or subtitles: titles step down in size, subtitles drop their last clause; titles use text-wrap: balance, subtitles text-wrap: pretty (no orphan word). Row titles alone may end in "…", at a word.
6. Gaps: chip → title 20, title → subtitle 20, block → footer 32, text column → art 64; ranking rows 12 (wide) and 20 (tall) apart.
7. Logo: the app's lockup SVG at 48 px (page, wide ranking) and 56 px (tall ranking).
8. Accent: chip, footer address, glow and tile border only on page cards; label, highlight and tile on ranking cards.
9. Emoji fill: 232/360 = 64 %, 148/232 = 64 %, 108/168 = 64 %, 76/120 = 63 %, 100/160 = 63 %.
10. Stress: the samples run en, fr and es with long and short titles; see the pictures.
11. Thumbnails: thumbnails-400x210.png shows every link card at feed size.`

const sizes: string[] = []
const thumbs: Uint8Array[] = []
const cardies = new Map<Theme, Awaited<ReturnType<typeof createCardy>>>()
for (const [name, theme, input] of samples) {
  let cardy = cardies.get(theme)
  if (!cardy) {
    cardy = await createCardy({ theme })
    cardies.set(theme, cardy)
  }
  const { png, width, height } = await cardy.render(input)
  await Bun.write(join(out, `${name}.png`), png)
  const kb = png.length / 1024
  sizes.push(`| ${name}.png | ${width}×${height} | ${kb.toFixed(0)} KB | ${kb < 300 ? 'pass' : '**FAIL**'} |`)
  if (width === 1200) thumbs.push(png)
  console.log(`${name}.png  ${width}×${height}  ${kb.toFixed(0)} KB`)
}

// Check 11: every link card at 400×210, the size a feed shows it.
const cols = 3
const rowsN = Math.ceil(thumbs.length / cols)
const W = cols * 400 + (cols + 1) * 16
const H = rowsN * 210 + (rowsN + 1) * 16
const contact = await new Renderer().render(
  {
    type: 'container',
    style: { display: 'flex', flexWrap: 'wrap', gap: 16, padding: 16, width: W, height: H, backgroundColor: '#ffffff' },
    children: thumbs.map((src) => ({ type: 'image', src, style: { width: 400, height: 210 } })),
  } as never,
  { width: W, height: H, format: 'png' } as never,
)
await Bun.write(join(out, 'thumbnails-400x210.png'), contact)

await Bun.write(
  join(out, 'CHECKS.md'),
  `# Section 5 checks (generated by scripts/samples.ts)\n\n${BY_DESIGN}\n\n## Contrast (check 2)\n${report.join('\n')}\n\n## PNG size (check 12)\n\n| Card | Size | Bytes | < 300 KB |\n|---|---|---|---|\n${sizes.join('\n')}\n`,
)
if (!hasGrotesk)
  console.log('Cinetta headings: Inter Bold stands in for Space Grotesk (no SpaceGrotesk.woff2 in --fonts).')
