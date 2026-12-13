import { describe, expect, test } from 'bun:test'
import { type Card, canonicalBytes, storageKey, validateCard } from '../src/shared.ts'

const V = 'v1'
const card = (title: string, locale: Card['locale'] = 'en', address = ''): Card =>
  validateCard({ locale, template: { kind: 'emoji', emoji: '😀', title, address } })

describe('storage keys', () => {
  test('shape', () => {
    const k = storageKey('demo', V, card('Grinning face', 'fr'))
    expect(k).toMatch(/^demo\/socialcards\/link\/fr\/[0-9a-f]{32}\.png$/)
  })
  test('stable and sensitive', () => {
    const a = storageKey('demo', V, card('Grinning face'))
    expect(storageKey('demo', V, card('Grinning face'))).toBe(a)
    expect(storageKey('demo', V, card('Grinning face', 'fr'))).not.toBe(a)
    expect(storageKey('demo', V, card('Grinning face!'))).not.toBe(a)
    expect(storageKey('other', V, card('Grinning face'))).not.toBe(a)
    expect(storageKey('demo', 'v2', card('Grinning face'))).not.toBe(a)
    expect(storageKey('demo', V, { ...card('Grinning face'), format: 'square' })).not.toBe(a)
    expect(storageKey('demo', V, card('Grinning face', 'en', 'example.com/en/emoji/grinning'))).not.toBe(a)
  })
  test('empty strings are left out of the encoding (proto3)', () => {
    // locale=1, format=1, emoji card { emoji: "😀", title: "Grinning face" }
    const expected = [0x08, 1, 0x10, 1, 0x52, 21, 0x0a, 4, 0xf0, 0x9f, 0x98, 0x80, 0x12, 13, ...new TextEncoder().encode('Grinning face')]
    expect([...canonicalBytes(card('Grinning face'))]).toEqual(expected)
  })
  test('fixed vectors', () => {
    // Regression vectors. The same code reproduces, byte for byte, keys the Rust
    // service stored for a live app (checked outside this public repo).
    const page = validateCard({ locale: 'ht', template: { kind: 'page', title: 'Drapo', emoji: ['🇭🇹', '🇫🇷'], address: 'www.example.com/ht/flags' } })
    expect(storageKey('demo', V, card('Grinning face', 'fr'))).toBe('demo/socialcards/link/fr/82d1ed4f43942c3d17840c05cc9d403b.png') // ggignore
    expect(storageKey('demo', V, page)).toBe('demo/socialcards/link/ht/df8f1669147629f8de68319dfbde61ce.png') // ggignore
  })
  test('app names are checked', () => {
    expect(() => storageKey('Bad App', V, card('x'))).toThrow()
    expect(() => storageKey('../x', V, card('x'))).toThrow()
  })
})
