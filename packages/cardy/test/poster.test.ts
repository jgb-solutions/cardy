import { describe, expect, test } from 'bun:test'
import { imageInfo } from '../src/image.ts'
import { storageKey } from '../src/keys.ts'
import { CardValidationError, validateCard } from '../src/validate.ts'
import type { CardInput } from '../src/shared.ts'
import { createCardy } from '../src/native.ts'
import { PHOTO, POSTER } from './cases.ts'

const card = (template: Record<string, unknown>): CardInput =>
  ({ template: { kind: 'poster', poster: POSTER, title: 'The Long Dusk', ...template } }) as CardInput
const rule = (input: CardInput) => {
  try {
    validateCard(input)
  } catch (e) {
    if (e instanceof CardValidationError) return `${e.field}: ${e.rule}`
    throw e
  }
  return 'ok'
}

/** A PNG header (signature + IHDR) of the given size; enough for the sniffer. */
function pngHeader(w: number, h: number): Uint8Array {
  const b = new Uint8Array(33)
  b.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52])
  new DataView(b.buffer).setUint32(16, w)
  new DataView(b.buffer).setUint32(20, h)
  return b
}

describe('image headers', () => {
  test('reads JPEG, WebP and PNG sizes', () => {
    expect(imageInfo(POSTER)).toEqual({ format: 'jpeg', width: 668, height: 1002 })
    expect(imageInfo(PHOTO)).toEqual({ format: 'webp', width: 500, height: 750 })
    expect(imageInfo(pngHeader(300, 450))).toEqual({ format: 'png', width: 300, height: 450 })
  })
  test('anything else is not an image', () => {
    expect(imageInfo(new Uint8Array([1, 2, 3, 4]))).toBeUndefined()
    expect(imageInfo(new TextEncoder().encode('<svg xmlns="http://www.w3.org/2000/svg"/>'))).toBeUndefined()
    expect(imageInfo(POSTER.subarray(0, 10))).toBeUndefined()
    expect(imageInfo(new Uint8Array(0))).toBeUndefined()
  })
})

describe('poster card', () => {
  test('accepts and normalizes', () => {
    const t = validateCard(card({ label: ' Movie ', details: [' 2026 ', '2h'], subtitle: 'Cafe\u0301' })).template
    expect(t).toMatchObject({ kind: 'poster', label: 'Movie', details: ['2026', '2h'], subtitle: 'Café', address: '' })
    expect(validateCard(card({ poster: PHOTO })).template.kind).toBe('poster')
  })
  test('refuses pictures it cannot draw', () => {
    expect(rule(card({ poster: undefined }))).toBe('poster.poster: required')
    expect(rule(card({ poster: 'https://image.example.com/p.jpg' }))).toBe('poster.poster: required')
    expect(rule(card({ poster: new Uint8Array([1, 2, 3]) }))).toBe('poster.poster: not a PNG, JPEG or WebP image')
    expect(rule(card({ poster: pngHeader(40, 60) }))).toBe('poster.poster: too small')
    expect(rule(card({ poster: pngHeader(8000, 12000) }))).toBe('poster.poster: too large')
    const huge = new Uint8Array(4 * 1024 * 1024 + 1)
    huge.set(POSTER)
    expect(rule(card({ poster: huge }))).toBe('poster.poster: too large')
  })
  test('checks the text', () => {
    expect(rule(card({ title: '' }))).toBe('poster.title: required')
    expect(rule(card({ details: ['a', 'b', 'c', 'd', 'e'] }))).toBe('poster.details: too many')
    expect(rule(card({ details: ['x'.repeat(33)] }))).toBe('poster.details: too long')
    expect(rule(card({ details: [''] }))).toBe('poster.details: required')
    expect(rule(card({ details: ' 2026' }))).toBe('poster.details: must be a list')
  })
  test('keys follow the picture and the text', () => {
    const key = (input: CardInput) => storageKey('cinetta', '1', validateCard(input))
    expect(key(card({}))).toBe(key(card({})))
    expect(key(card({ poster: PHOTO }))).not.toBe(key(card({})))
    expect(key(card({ details: ['2026'] }))).not.toBe(key(card({})))
    expect(key(card({}))).toMatch(/^cinetta\/socialcards\/link\/en\/[0-9a-f]{32}\.png$/)
  })
})

describe('the credit', () => {
  const NAME = 'Photo: Avery Doe, CC BY-SA 2.0'
  test('is checked like the other text, and is part of the key only when there is one', () => {
    expect(validateCard(card({ credit: ` ${NAME} ` })).template).toMatchObject({ credit: NAME })
    expect(rule(card({ credit: 'x'.repeat(241) }))).toBe('poster.credit: too long')
    expect(rule(card({ credit: 'Photo: \u202eeoD' }))).toBe('poster.credit: contains control or hidden characters')
    const key = (input: CardInput) => storageKey('cinetta', '1', validateCard(input))
    expect(key(card({ credit: '' }))).toBe(key(card({})))
    expect(key(card({ credit: NAME }))).not.toBe(key(card({})))
  })
  test('is drawn whole or not at all', async () => {
    const cardy = await createCardy()
    const draw = async (credit?: string) => Bun.hash((await cardy.render(card({ credit }))).png)
    const without = await draw()
    expect(await draw(NAME)).not.toBe(without)
    expect(await draw(`Photo: ${'Avery Doe and '.repeat(4)}others, CC BY 4.0`)).not.toBe(without)
    // Too long for two lines, one word too wide, and characters no font here has.
    expect(await draw(`Photo: ${'Avery Doe and '.repeat(15)}others, CC BY 4.0`)).toBe(without)
    expect(await draw(`Photo: ${'x'.repeat(120)}, CC BY 4.0`)).toBe(without)
    expect(await draw('Photo: 山田太郎, CC BY 4.0')).toBe(without)
  })
})
