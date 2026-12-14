import { describe, expect, test } from 'bun:test'
import { ADDRESS_MAX, type CardInput, CardValidationError, validateCard } from '../src/shared.ts'

const emoji = (e: string, title: string, address = ''): CardInput => ({
  locale: 'fr',
  template: { kind: 'emoji', emoji: e, title, label: 'U+1F600', address },
})

function fails(input: CardInput, field: string, rule: string) {
  try {
    validateCard(input)
  } catch (e) {
    expect(e).toBeInstanceOf(CardValidationError)
    expect({ field: (e as CardValidationError).field, rule: (e as CardValidationError).rule }).toEqual({ field, rule })
    return
  }
  throw new Error('expected a validation error')
}

const address = (a: string) => {
  const t = validateCard(emoji('😀', 'x', a)).template
  if (t.kind !== 'emoji') throw new Error('expected an emoji card')
  return t.address
}

describe('address', () => {
  test('accepts and normalizes', () => {
    expect(address('')).toBe('')
    expect(address(' Example.com/ht/emoji/firecracker ')).toBe('example.com/ht/emoji/firecracker')
    expect(address('example.com/')).toBe('example.com')
    expect(address('sub.example.co.uk')).toBe('sub.example.co.uk')
    expect(address('example.com/fr/émoji/café')).toBe('example.com/fr/émoji/café')
    const long = `example.com/${'a'.repeat(ADDRESS_MAX - 12)}`
    expect(long.length).toBe(ADDRESS_MAX)
    expect(address(long)).toBe(long)
  })
  test('rejects bad values', () => {
    const field = 'emoji.address'
    fails(emoji('😀', 'x', 'https://example.com/x'), field, 'must not have a scheme')
    fails(emoji('😀', 'x', 'example.com/a b'), field, 'must not contain spaces')
    for (const bad of ['/ht/emoji', 'localhost/x', '-a.com/x', 'a..com', 'exa_mple.com', '例子.com/x', 'javascript:alert(1)']) {
      fails(emoji('😀', 'x', bad), field, 'must start with a host name')
    }
    fails(emoji('😀', 'x', `example.com/${'a'.repeat(ADDRESS_MAX)}`), field, 'too long')
    expect(() => address('example.com/a‮b')).toThrow(CardValidationError)
    expect(() => address('example.com/a\tb')).toThrow(CardValidationError)
  })
})

describe('text and emoji', () => {
  test('accepts and trims', () => {
    expect(validateCard(emoji(' 😀 ', '  Visage souriant '))).toEqual({
      locale: 'fr',
      format: 'link',
      template: { kind: 'emoji', emoji: '😀', title: 'Visage souriant', subtitle: '', label: 'U+1F600', address: '' },
    })
  })
  test('refuses hidden characters and lone surrogates in text', () => {
    for (const bad of ['a\u00adb', 'a\u061cb', 'a\u3164b', 'a\u{e0041}b', 'a\ud800b']) {
      expect(() => validateCard(emoji('😀', bad))).toThrow(CardValidationError)
    }
  })
  test('normalizes to NFC', () => {
    expect(validateCard(emoji('😀', 'Café'))).toEqual(validateCard(emoji('😀', 'Café')))
  })
  test('accepts real sequences', () => {
    for (const e of ['👨‍👩‍👧‍👦', '🏴󠁧󠁢󠁥󠁮󠁧󠁿', '1️⃣', '🇭🇹', '❤️', '🫨', '©️']) expect(() => validateCard(emoji(e, 'x'))).not.toThrow()
  })
  test('rejects text in the emoji slot', () => {
    fails(emoji('hello', 'x'), 'emoji.emoji', 'not an emoji')
    expect(() => validateCard(emoji('😀<b>', 'x'))).toThrow(CardValidationError)
    expect(() => validateCard(emoji('😀'.repeat(17), 'x'))).toThrow(CardValidationError)
  })
  test('rejects bad text', () => {
    fails(emoji('😀', ''), 'emoji.title', 'required')
    fails(emoji('😀', 'é'.repeat(81)), 'emoji.title', 'too long')
    expect(() => validateCard(emoji('😀', 'a‮b'))).toThrow(CardValidationError)
    expect(() => validateCard(emoji('😀', 'a\nb'))).toThrow(CardValidationError)
    expect(() => validateCard(emoji('😀', 'x'.repeat(1_000_000)))).toThrow(CardValidationError)
  })
  test('accepts accents and Kreyòl', () => {
    for (const t of ['Visage qui pleure de joie', 'Cara llorando de risa', 'Figi k ap ri jiskaske l kriye', 'Œuf à la coque, ñandú']) {
      expect(() => validateCard(emoji('😂', t))).not.toThrow()
    }
  })
  test('errors never carry the value', () => {
    try {
      validateCard(emoji('😀', 'secret‮text'))
    } catch (e) {
      expect((e as Error).message).not.toContain('secret')
    }
  })
})

describe('card', () => {
  test('rejects a missing template and unknown enums', () => {
    fails({ locale: 'en' } as unknown as CardInput, 'template', 'required')
    fails({ ...emoji('😀', 'x'), locale: 'de' } as unknown as CardInput, 'locale', 'unknown')
    fails({ ...emoji('😀', 'x'), format: 'banner' } as unknown as CardInput, 'format', 'unknown')
  })
  test('caps page emoji', () => {
    fails({ template: { kind: 'page', title: 'Flags', emoji: Array(5).fill('🏁') } }, 'page.emoji', 'too many')
  })
  test('defaults to en and link', () => {
    const c = validateCard({ template: { kind: 'page', title: 'Flags' } })
    expect([c.locale, c.format]).toEqual(['en', 'link'])
  })
})
