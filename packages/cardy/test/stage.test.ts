/** The 0.3 designs: ranking validation, keys, and the fitting rules of page and ranking cards. */
import { describe, expect, test } from 'bun:test'
import { Face } from '../src/fit.ts'
import { createCardy, demoTheme } from '../src/native.ts'
import { type CardInput, CardValidationError, storageKey, validateCard } from '../src/shared.ts'
import { alpha, fitRowTitle, fitSubtitle, palette } from '../src/stage.ts'

/** A face where every character is 0.5 em wide, so widths are easy to reason about. */
function monoFace(): Face {
  const face = new Face('Mono', 400, () => true)
  ;(face as unknown as { ems: Map<string, number> }).ems = new Proxy(new Map<string, number>(), {
    get: (target, prop) => (prop === 'get' ? () => 0.5 : Reflect.get(target, prop)),
  })
  return face
}

const ranking = (rows: unknown, extra: Record<string, unknown> = {}): CardInput =>
  ({ template: { kind: 'ranking', emoji: '🏝️', title: 'countries', rows, ...extra } }) as unknown as CardInput

function rule(input: CardInput): string {
  try {
    validateCard(input)
  } catch (e) {
    expect(e).toBeInstanceOf(CardValidationError)
    return `${(e as CardValidationError).field}: ${(e as CardValidationError).rule}`
  }
  return 'ok'
}

describe('ranking validation', () => {
  test('normalizes rows and text', () => {
    const card = validateCard(
      ranking([{ title: ' Sweden ', subtitle: '267,570' }, { title: 'Norway' }], { highlight: 'Top 10' }),
    )
    expect(card.template).toEqual({
      kind: 'ranking',
      emoji: '🏝️',
      title: 'countries',
      highlight: 'Top 10',
      label: '',
      rows: [
        { title: 'Sweden', subtitle: '267,570' },
        { title: 'Norway', subtitle: '' },
      ],
      updated: '',
    })
  })
  test('needs one to three rows, each with a title', () => {
    expect(rule(ranking([]))).toBe('ranking.rows: required')
    expect(rule(ranking('x'))).toBe('ranking.rows: required')
    expect(rule(ranking([{ title: 'a' }, { title: 'b' }, { title: 'c' }, { title: 'd' }]))).toBe(
      'ranking.rows: too many',
    )
    expect(rule(ranking([null]))).toBe('ranking.rows: must be rows')
    expect(rule(ranking([{ title: '' }]))).toBe('ranking.rows.title: required')
    expect(rule(ranking([{ title: 'a‮b' }]))).toBe('ranking.rows.title: contains control or hidden characters')
  })
  test('the page chip takes text and one emoji', () => {
    const card = validateCard({ template: { kind: 'page', title: 'Live', label: 'Live TV', labelEmoji: '🔴' } })
    expect(card.template).toMatchObject({ label: 'Live TV', labelEmoji: '🔴' })
    expect(rule({ template: { kind: 'page', title: 'Live', labelEmoji: 'red' } })).toBe('page.labelEmoji: not an emoji')
  })
})

describe('keys', () => {
  test('a page card without a chip keeps its 0.2 key', () => {
    // Taken from 0.2.0-beta.0 for this card and version: the chip fields are left out when empty.
    const card = validateCard({ template: { kind: 'page', title: 'Flags', emoji: ['🇭🇹'] } })
    const withChip = validateCard({ template: { kind: 'page', title: 'Flags', emoji: ['🇭🇹'], label: 'New' } })
    expect(storageKey('app', 'v1', card)).toBe('app/socialcards/link/en/30658b66a3f6d1f23f7d7fdd0d4d089a.png')
    expect(storageKey('app', 'v1', withChip)).not.toBe(storageKey('app', 'v1', card))
  })
  test('rankings get their own keys, per format', () => {
    const wide = validateCard(ranking([{ title: 'Sweden' }]))
    const tall = validateCard({ ...ranking([{ title: 'Sweden' }]), format: 'tall' })
    expect(storageKey('app', 'v1', wide)).not.toBe(storageKey('app', 'v1', tall))
    expect(storageKey('app', 'v1', tall)).toStartWith('app/socialcards/tall/en/')
  })
})

describe('fitting', () => {
  const face = monoFace()
  test('a subtitle that fits keeps every word, at the largest size', () => {
    expect(fitSubtitle(face, 'Short and sweet.', 600)).toEqual({ text: 'Short and sweet.', px: 30 })
  })
  test('a long subtitle drops its last clause, never with an ellipsis', () => {
    // 600 px at 26 px and 0.5 em is about 46 characters a line, 2 lines.
    const long =
      'What the world is streaming right now, updated every day from the charts and from what people share with friends.'
    const fit = fitSubtitle(face, long, 600)
    expect(fit.px).toBe(26)
    expect(long.startsWith(fit.text)).toBe(true)
    expect(fit.text).not.toContain('…')
    expect(fit.text).toBe('What the world is streaming right now')
  })
  test('a row title shrinks, then ends in an ellipsis at a word', () => {
    expect(fitRowTitle(face, 'Sweden', 30, 26, 400)).toEqual({ text: 'Sweden', px: 30 })
    const fit = fitRowTitle(face, 'Norway, the land of fjords, mountains and islands', 30, 26, 400)
    expect(fit.px).toBe(26)
    expect(fit.text.endsWith('…')).toBe(true)
    expect(fit.text).not.toMatch(/,…$/)
  })
  test('alpha and default tokens', () => {
    expect(alpha('#F5312C', 0.16)).toBe('rgba(245, 49, 44, 0.16)')
    expect(alpha('#fff', 1)).toBe('rgba(255, 255, 255, 1)')
    const p = palette(demoTheme)
    expect([p.muted, p.accent, p.tileTo]).toEqual([demoTheme.colors.ink, demoTheme.colors.ink, demoTheme.colors.tile])
  })
})

describe('formats', () => {
  test('tall is for rankings only', async () => {
    const cardy = await createCardy()
    expect(cardy.supports('tall', 'ranking')).toBe(true)
    expect(cardy.supports('tall', 'page')).toBe(false)
    await expect(cardy.render({ format: 'tall', template: { kind: 'page', title: 'x' } })).rejects.toThrow(
      'format: not drawn yet',
    )
  })
})
