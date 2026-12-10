/**
 * Cloudflare Workers, other edge runtimes and browsers: takumi's WebAssembly
 * renderer. These runtimes have no file system, so the app passes the fonts
 * and the emoji art (see the README for a Worker setup).
 */
import { Renderer, initSync } from '@takumi-rs/wasm'
import wasmModule from '@takumi-rs/wasm/auto'
import type { EmojiArt } from './art.ts'
import { type Cardy, type CardFonts, type TakumiRenderer, createCardyWith } from './cardy.ts'
import type { Theme } from './theme.ts'

export * from './shared.ts'

type WasmSource = WebAssembly.Module | BufferSource

let ready: Promise<void> | undefined

function init(module?: WasmSource): Promise<void> {
  ready ??= (async () => {
    // `@takumi-rs/wasm/auto` gives a compiled module on workerd, bytes (or a
    // promise of them) under Vite and in browsers, and is already set up on Bun.
    const source: unknown = module ?? (await (wasmModule as unknown))
    if (typeof source === 'function') return
    initSync({ module: source as WasmSource })
  })()
  return ready
}

export type CreateCardyOptions = {
  theme?: Theme | undefined
  art: EmojiArt
  fonts: CardFonts
  /** The takumi wasm module or its bytes, when the bundler can't supply it. */
  wasm?: WasmSource | undefined
}

/** One Cardy per isolate: the renderer keeps fonts and caches between cards. */
export async function createCardy(options: CreateCardyOptions): Promise<Cardy> {
  await init(options.wasm)
  const renderer = new Renderer()
  return createCardyWith(renderer as unknown as TakumiRenderer, options.fonts, {
    theme: options.theme,
    art: options.art,
  })
}
