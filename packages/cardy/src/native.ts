/**
 * Bun and Node servers: the native takumi renderer (prebuilt for macOS, Linux
 * glibc and musl, and Windows, on x64 and arm64). Fonts and emoji art come from
 * the package's own files.
 */
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { Renderer } from '@takumi-rs/core'
import { artFromTar, type EmojiArt } from './art.ts'
import { type Cardy, type CardFonts, type TakumiRenderer, createCardyWith } from './cardy.ts'
import type { Theme } from './theme.ts'

export * from './shared.ts'

/**
 * A package file: from `assetsDir` (flat) when given, else next to this module.
 * Compiled Bun binaries need `assetsDir`: inside one, `import.meta.url` points
 * into the binary's virtual file system, where the package files aren't.
 */
const file = (path: string, assetsDir?: string) =>
  readFile(assetsDir ? join(assetsDir, path.slice(path.lastIndexOf('/') + 1)) : new URL(path, import.meta.url)).then(
    (b) => new Uint8Array(b.buffer, b.byteOffset, b.byteLength),
  )

/** The two fonts shipped in the package, or the same files in `assetsDir`. */
export async function bundledFonts(assetsDir?: string): Promise<CardFonts> {
  const [notoSans, bagelFatOne] = await Promise.all([
    file('../fonts/NotoSans-wdth-wght.ttf', assetsDir),
    file('../fonts/BagelFatOne-Regular.ttf', assetsDir),
  ])
  return { notoSans, bagelFatOne }
}

async function zstd(bytes: Uint8Array): Promise<Uint8Array> {
  if (typeof Bun !== 'undefined') return Bun.zstdDecompressSync(bytes)
  const zlib = await import('node:zlib')
  return new Uint8Array(zlib.zstdDecompressSync(bytes))
}

const arts = new Map<string, Promise<EmojiArt>>()

/** The Noto emoji SVGs shipped in the package (Apache 2.0), or the same file in `assetsDir`, unpacked into memory once. */
export function bundledArt(assetsDir?: string): Promise<EmojiArt> {
  const key = assetsDir ?? ''
  let art = arts.get(key)
  if (!art) {
    art = file('../assets/noto-emoji-svg.tar.zst', assetsDir).then(zstd).then(artFromTar)
    art.catch(() => arts.delete(key))
    arts.set(key, art)
  }
  return art
}

export type CreateCardyOptions = {
  theme?: Theme | undefined
  /** Defaults to the bundled Noto emoji. */
  art?: EmojiArt | undefined
  /** Defaults to the bundled fonts. */
  fonts?: CardFonts | undefined
  /**
   * A folder holding `NotoSans-wdth-wght.ttf`, `BagelFatOne-Regular.ttf` and
   * `noto-emoji-svg.tar.zst`, read instead of the package's own files. Needed
   * in a compiled Bun binary (`bun build --compile`): copy the three files next
   * to it. Ignored for what `fonts` and `art` already give.
   */
  assetsDir?: string | undefined
  /** Glyph and image cache of the renderer, in bytes. */
  cacheBytes?: number | undefined
}

/** One Cardy per process: the renderer keeps fonts and caches between cards. */
export async function createCardy(options: CreateCardyOptions = {}): Promise<Cardy> {
  const renderer = new Renderer(options.cacheBytes ? { cache: { maxBytes: options.cacheBytes } } : undefined)
  const [fonts, emoji] = await Promise.all([options.fonts ?? bundledFonts(options.assetsDir), options.art ?? bundledArt(options.assetsDir)])
  return createCardyWith(renderer as unknown as TakumiRenderer, fonts, { theme: options.theme, art: emoji })
}
