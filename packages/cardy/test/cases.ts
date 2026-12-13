/** The golden cases (tests/golden.rs) and the pixel comparison, shared by tests and the bench. */
import { decode } from 'fast-png'
import type { CardInput } from '../src/shared.ts'

export const CHANNEL_TOLERANCE = 24
export const MAX_DIFF_RATIO = 0.002
export const GOLDEN = new URL('../../../tests/golden/', import.meta.url)
const LONG_ADDRESS = 'www.your-app.example.com/ht/emoji/smiling-face-with-open-hands-and-tears-of-joy1'
const FLAGS = ['🇭🇹', '🇫🇷', '🇪🇸', '🇺🇸']

type Locale = NonNullable<CardInput['locale']>
const emoji = (locale: Locale, title: string, subtitle: string, label: string, e = '😂', address = ''): CardInput => ({
  locale,
  format: 'link',
  template: { kind: 'emoji', emoji: e, title, subtitle, label, address },
})
const page = (locale: Locale, title: string, subtitle: string, address = ''): CardInput => ({
  locale,
  format: 'link',
  template: { kind: 'page', title, subtitle, emoji: FLAGS, address },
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

