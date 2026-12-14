/**
 * The golden cases and the pixel comparison, shared by tests and the bench. Emoji cards compare with the
 * PNGs Cardy's Rust service draws (tests/golden.rs); page and ranking cards (0.3 designs, TS only) with
 * test/golden/, written by `UPDATE_GOLDEN=1 bun test test/golden.test.ts`.
 */
import { decode } from 'fast-png'
import type { CardInput } from '../src/shared.ts'

export const CHANNEL_TOLERANCE = 24
export const MAX_DIFF_RATIO = 0.002
export const GOLDEN = new URL('../../../tests/golden/', import.meta.url)
export const TS_GOLDEN = new URL('golden/', import.meta.url)

/** Whether a case's golden is drawn by this package (page, ranking) rather than the Rust service (emoji). */
export const isTsGolden = (name: string) => !name.startsWith('emoji-')
export const goldenFile = (name: string) => new URL(`${name}.png`, isTsGolden(name) ? TS_GOLDEN : GOLDEN)
const LONG_ADDRESS = 'www.your-app.example.com/ht/emoji/smiling-face-with-open-hands-and-tears-of-joy1'
const FLAGS = ['🇭🇹', '🇫🇷', '🇪🇸', '🇺🇸']

type Locale = NonNullable<CardInput['locale']>
const emoji = (locale: Locale, title: string, subtitle: string, label: string, e = '😂', address = ''): CardInput => ({
  locale,
  format: 'link',
  template: { kind: 'emoji', emoji: e, title, subtitle, label, address },
})
const page = (locale: Locale, title: string, subtitle: string, address = '', emoji: string[] = FLAGS, label = '', labelEmoji = ''): CardInput => ({
  locale,
  format: 'link',
  template: { kind: 'page', title, subtitle, emoji, address, label, labelEmoji },
})
const ranking = (format: 'link' | 'tall', locale: Locale = 'en'): CardInput => ({
  locale,
  format,
  template: {
    kind: 'ranking',
    emoji: '🏝️',
    label: 'Geography',
    highlight: 'Top 10',
    title: 'countries with the most islands in the world',
    rows: [
      { title: 'Sweden', subtitle: '267,570 islands' },
      { title: 'Norway, the land of fjords, mountains and many thousands of small islands', subtitle: '239,057 islands' },
      { title: 'Finland' },
    ],
    updated: 'Updated 13 December 2026',
  },
})

const HT = ['ht', 'Figi k ap kriye ak lajwa', 'Sa li vle di, kopye-kole, ak jan moun itilize l nan chat.', 'SOURI AK EMOSYON'] as const

export const CASES: [string, CardInput][] = [
  ['emoji-en', emoji('en', 'Face with Tears of Joy', 'Meaning, copy and paste, and how people use it in chats.', 'SMILEYS & EMOTION')],
  ['emoji-fr', emoji('fr', 'Visage riant aux larmes', 'Signification, copier-coller et usages dans les conversations.', 'SMILEYS ET ÉMOTIONS')],
  ['emoji-es', emoji('es', 'Cara llorando de risa', 'Significado, copiar y pegar, y cómo se usa en los chats.', 'CARAS Y EMOCIONES')],
  ['emoji-ht', emoji(...HT)],
  ['page-en', page('en', 'Flags', 'Every country and region flag emoji, ready to copy.')],
  ['page-fr', page('fr', 'Drapeaux', 'Tous les émojis de drapeaux de pays et de régions, prêts à copier.')],
  ['page-es', page('es', 'Banderas', 'Todos los emojis de banderas de países y regiones, listos para copiar.')],
  ['page-ht', page('ht', 'Drapo', 'Tout emoji drapo peyi ak rejyon yo, pare pou kopye.')],
  ['emoji-ht-address', emoji(...HT, '😂', 'www.your-app.example.com/ht/emoji/joy')],
  [
    'emoji-fr-address-80',
    emoji(
      'fr',
      'Visage souriant avec les mains ouvertes et des larmes de joie',
      'Signification, copier-coller et usages dans les conversations de tous les jours.',
      'SMILEYS ET ÉMOTIONS',
      '😂',
      LONG_ADDRESS,
    ),
  ],
  [
    'emoji-es-long-address',
    emoji(
      'es',
      'Persona en silla de ruedas eléctrica: hacia la derecha',
      'Cópialo y pégalo con un clic.',
      'Personas y cuerpo',
      '🧑‍🦼‍➡️',
      'www.your-app.example.com/es/emoji/person-in-motorized-wheelchair-facing-right',
    ),
  ],
  [
    'emoji-es-long-title',
    emoji(
      'es',
      'Cara revolviéndose de la risa',
      'Cópialo y pégalo con un clic.',
      'Emoticonos y emociones',
      '🤣',
      'www.your-app.example.com/es/emoji/rolling-on-the-floor-laughing',
    ),
  ],
  ['page-en-address-80', page('en', 'Flags', 'Every country and region flag emoji, ready to copy.', LONG_ADDRESS)],
  [
    'page-en-chip-one',
    page('en', 'Trending movies and TV shows everyone is watching this week', 'What the world is streaming right now, updated every day from the charts and from what people share.', '', ['🔥'], 'Trending', '🔴'),
  ],
  ['page-fr-two', page('fr', 'Les radios en direct de Belgique', 'Musique, info et sport.', '', ['📻', '🇧🇪'], 'Radio')],
  ['page-es-none', page('es', 'Banderas', 'Todos los emojis de banderas de países y regiones, listos para copiar.', '', [])],
  ['ranking-en-wide', ranking('link')],
  ['ranking-fr-tall', ranking('tall', 'fr')],
]

/** Share of pixels where some channel differs by more than the tolerance. */
export function diffRatio(a: Uint8Array, b: Uint8Array): number {
  const pa = decode(a)
  const pb = decode(b)
  if (pa.width !== pb.width || pa.height !== pb.height) return 1
  const ca = pa.channels
  const cb = pb.channels
  let diff = 0
  const n = pa.width * pa.height
  for (let i = 0; i < n; i++) {
    for (let c = 0; c < 3; c++) {
      if (Math.abs((pa.data[i * ca + c] ?? 0) - (pb.data[i * cb + c] ?? 0)) > CHANNEL_TOLERANCE) {
        diff++
        break
      }
    }
  }
  return diff / n
}

