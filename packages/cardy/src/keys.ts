/**
 * Storage keys: `<app>/socialcards/<format>/<locale>/<hash>.png`.
 *
 * The hash is BLAKE3 (key-derivation mode) over the design version of the
 * card's template, the app, and the card's canonical protobuf encoding. The same
 * card always gives the same key; any change, or a new design version, gives a
 * new one. These are byte for byte the keys Cardy's Rust service makes, so cards
 * it already stored keep their addresses.
 */
import { blake3 } from '@noble/hashes/blake3.js'
import type { Card, Format, Locale } from './validate.ts'

/** The derivation context, unchanged from the first service so existing keys stay valid. */
const CONTEXT = new TextEncoder().encode('speed socialcards key v1')
/** Hex characters of the hash kept in the key (128 bits). */
const HASH_HEX = 32

const LOCALE_NUMBER: Record<Locale, number> = { en: 1, fr: 2, es: 3, ht: 4 }
const FORMAT_NUMBER: Record<Format, number> = { link: 1, square: 2, portrait: 3, story: 4, tall: 5 }

const encoder = new TextEncoder()
const APP = /^[a-z0-9-]{1,63}$/

class Writer {
  private bytes: number[] = []

  varint(value: number): void {
    let v = value >>> 0
    while (v > 0x7f) {
      this.bytes.push((v & 0x7f) | 0x80)
      v >>>= 7
    }
    this.bytes.push(v)
  }

  tag(field: number, wire: number): void {
    this.varint((field << 3) | wire)
  }

  /** proto3: a zero enum is left out. */
  enumField(field: number, value: number): void {
    if (value === 0) return
    this.tag(field, 0)
    this.varint(value)
  }

  bytesField(field: number, value: Uint8Array): void {
    this.tag(field, 2)
    this.varint(value.length)
    for (const b of value) this.bytes.push(b)
  }

  /** proto3: an empty singular string is left out. */
  stringField(field: number, value: string): void {
    if (value === '') return
    this.bytesField(field, encoder.encode(value))
  }

  /** Repeated strings are always written, empty ones included. */
  repeatedString(field: number, values: readonly string[]): void {
    for (const v of values) this.bytesField(field, encoder.encode(v))
  }

  finish(): Uint8Array {
    return Uint8Array.from(this.bytes)
  }
}

/** The card as the `GetCardRequest` message, encoded in field order. */
export function canonicalBytes(card: Card): Uint8Array {
  const inner = new Writer()
  const t = card.template
  if (t.kind === 'emoji') {
    inner.stringField(1, t.emoji)
    inner.stringField(2, t.title)
    inner.stringField(3, t.subtitle)
    inner.stringField(4, t.label)
    inner.stringField(5, t.address)
  } else if (t.kind === 'page') {
    inner.stringField(1, t.title)
    inner.stringField(2, t.subtitle)
    inner.repeatedString(3, t.emoji)
    inner.stringField(4, t.address)
    // New in 0.3 (no Rust counterpart): empty ones are left out, so older page cards keep their keys.
    inner.stringField(5, t.label)
    inner.stringField(6, t.labelEmoji)
  } else if (t.kind === 'poster') {
    inner.stringField(1, t.title)
    inner.stringField(2, t.subtitle)
    inner.stringField(3, t.label)
    inner.repeatedString(4, t.details)
    inner.stringField(5, t.address)
    // The picture by its BLAKE3 digest: a new poster is a new card, without hashing it twice into the key.
    inner.bytesField(6, blake3(t.poster))
    // New in 0.5: an empty one is left out, so cards without a credit keep their keys.
    inner.stringField(7, t.credit)
  } else {
    inner.stringField(1, t.emoji)
    inner.stringField(2, t.title)
    inner.stringField(3, t.highlight)
    inner.stringField(4, t.label)
    for (const row of t.rows) {
      const r = new Writer()
      r.stringField(1, row.title)
      r.stringField(2, row.subtitle)
      inner.bytesField(5, r.finish())
    }
    inner.stringField(6, t.updated)
  }
  const outer = new Writer()
  outer.enumField(1, LOCALE_NUMBER[card.locale])
  outer.enumField(2, FORMAT_NUMBER[card.format])
  // Ranking (12) and poster (13) are TS only, like the page chip: the Rust service's proto has no such cards yet.
  const field = { emoji: 10, page: 11, ranking: 12, poster: 13 }[t.kind]
  outer.bytesField(field, inner.finish())
  return outer.finish()
}

function hex(bytes: Uint8Array): string {
  let s = ''
  for (const b of bytes) s += b.toString(16).padStart(2, '0')
  return s
}

/** 32 hex characters naming this card for `app` at design `version`. */
export function cardHash(app: string, version: string, card: Card): string {
  const h = blake3.create({ context: CONTEXT })
  h.update(encoder.encode(version))
  h.update(new Uint8Array([0]))
  h.update(encoder.encode(app))
  h.update(new Uint8Array([0]))
  h.update(canonicalBytes(card))
  return hex(h.digest()).slice(0, HASH_HEX)
}

/** `<app>/socialcards/<format>/<locale>/<hash>.png`. `app` is `[a-z0-9-]`, 1 to 63 long. */
export function storageKey(app: string, version: string, card: Card): string {
  if (!APP.test(app)) throw new Error('app must be 1-63 characters of a-z, 0-9 and -')
  return `${app}/socialcards/${card.format}/${card.locale}/${cardHash(app, version, card)}.png`
}
