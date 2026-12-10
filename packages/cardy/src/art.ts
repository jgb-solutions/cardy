/**
 * Emoji art: an SVG per emoji, found by its code (code points as lowercase hex,
 * at least four digits, joined by `_`, without FE0F: `❤️` → `2764`).
 *
 * The package ships Google's Noto emoji SVGs (Apache 2.0) as a zstd-compressed
 * tar; {@link artFromTar} reads such an archive once it is decompressed. Apps can
 * also pass any loader of their own (a folder, a bucket, a CDN).
 */

/** Returns the SVG bytes for an emoji code, or nothing when there is no art. */
export type EmojiArt = (code: string) => Uint8Array | undefined | Promise<Uint8Array | undefined>

/** Largest SVG accepted from an archive. */
const MAX_SVG_BYTES = 1024 * 1024
/** Most files read from an archive. */
const MAX_FILES = 8192
const CODE = /^[0-9a-f]+(_[0-9a-f]+)*$/

/** The art file name for `emoji`. */
export function emojiCode(emoji: string): string {
  return Array.from(emoji)
    .filter((c) => c !== '️')
    .map((c) => (c.codePointAt(0) ?? 0).toString(16).padStart(4, '0'))
    .join('_')
}

function octal(block: Uint8Array, start: number, length: number): number {
  let n = 0
  for (let i = start; i < start + length; i++) {
    const b = block[i] ?? 0
    if (b === 0 || b === 0x20) {
      if (n > 0) break
      continue
    }
    if (b < 0x30 || b > 0x37) throw new Error('bad tar header')
    n = n * 8 + (b - 0x30)
  }
  return n
}

const decoder = new TextDecoder()

/**
 * Reads an uncompressed (ustar) tar of `<code>.svg` files into a lookup. Files
 * with other names are skipped. The returned art shares `tar`'s memory.
 */
export function artFromTar(tar: Uint8Array): EmojiArt & { size: number } {
  const files = new Map<string, Uint8Array>()
  let at = 0
  while (at + 512 <= tar.length) {
    const header = tar.subarray(at, at + 512)
    if (header.every((b) => b === 0)) break
    const nameEnd = header.indexOf(0)
    const raw = decoder.decode(header.subarray(0, nameEnd < 0 || nameEnd > 100 ? 100 : nameEnd))
    const prefixEnd = header.indexOf(0, 345)
    const prefix = header[257] === 0x75 ? decoder.decode(header.subarray(345, prefixEnd < 0 || prefixEnd > 500 ? 500 : prefixEnd)) : ''
    const name = (prefix ? `${prefix}/${raw}` : raw).replace(/^\.\//, '')
    const size = octal(header, 124, 12)
    const type = header[156]
    const body = at + 512
    if (body + size > tar.length) throw new Error('truncated tar')
    if ((type === 0x30 || type === 0) && name.endsWith('.svg')) {
      const code = name.slice(0, -4).toLowerCase()
      if (CODE.test(code)) {
        if (size > MAX_SVG_BYTES) throw new Error('emoji art file too large')
        files.set(code, tar.subarray(body, body + size))
        if (files.size > MAX_FILES) throw new Error('too many emoji art files')
      }
    }
    at = body + Math.ceil(size / 512) * 512
  }
  if (files.size === 0) throw new Error('no emoji art in the archive')
  const art = (code: string) => files.get(code)
  return Object.assign(art, { size: files.size })
}
