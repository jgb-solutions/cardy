/**
 * Bun and Node servers: the native takumi renderer (prebuilt for macOS, Linux
 * glibc and musl, and Windows, on x64 and arm64). Fonts and emoji art come from
 * the package's own files.
 */
import { readFile } from 'node:fs/promises'
import { Renderer } from '@takumi-rs/core'
import { artFromTar, type EmojiArt } from './art.ts'
import { type Cardy, type CardFonts, type TakumiRenderer, createCardyWith } from './cardy.ts'
import type { Theme } from './theme.ts'

export * from './shared.ts'

const file = (path: string) => readFile(new URL(path, import.meta.url)).then((b) => new Uint8Array(b.buffer, b.byteOffset, b.byteLength))

/** The two fonts shipped in the package. */
export async function bundledFonts(): Promise<CardFonts> {
  const [notoSans, bagelFatOne] = await Promise.all([
    file('../fonts/NotoSans-wdth-wght.ttf'),
    file('../fonts/BagelFatOne-Regular.ttf'),
  ])
  return { notoSans, bagelFatOne }
}

async function zstd(bytes: Uint8Array): Promise<Uint8Array> {
  if (typeof Bun !== 'undefined') return Bun.zstdDecompressSync(bytes)
  const zlib = await import('node:zlib')
  return new Uint8Array(zlib.zstdDecompressSync(bytes))
}

let art: Promise<EmojiArt> | undefined

/** The Noto emoji SVGs shipped in the package (Apache 2.0), unpacked into memory once. */
export function bundledArt(): Promise<EmojiArt> {
  art ??= file('../assets/noto-emoji-svg.tar.zst').then(zstd).then(artFromTar)
  return art
}

export type CreateCardyOptions = {
  theme?: Theme | undefined
  /** Defaults to the bundled Noto emoji. */
  art?: EmojiArt | undefined
  /** Defaults to the bundled fonts. */
  fonts?: CardFonts | undefined
  /** Glyph and image cache of the renderer, in bytes. */
  cacheBytes?: number | undefined
}

/** One Cardy per process: the renderer keeps fonts and caches between cards. */
export async function createCardy(options: CreateCardyOptions = {}): Promise<Cardy> {
  const renderer = new Renderer(options.cacheBytes ? { cache: { maxBytes: options.cacheBytes } } : undefined)
  const [fonts, emoji] = await Promise.all([options.fonts ?? bundledFonts(), options.art ?? bundledArt()])
  return createCardyWith(renderer as unknown as TakumiRenderer, fonts, { theme: options.theme, art: emoji })
}
