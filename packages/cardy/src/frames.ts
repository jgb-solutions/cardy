/**
 * Stream frames: a few seconds of a live stream's segments in, a looping animated WebP and a WebP still
 * out. The work is done by a Rust Node-API module and a minimal static ffmpeg it runs inside a fence
 * (crates/ in this repo). Both ship prebuilt in a per-platform package
 * (`@jgb-solutions/cardy-frames-linux-x64-gnu`, `-linux-arm64-gnu`), installed as an optional
 * dependency, so nothing is compiled on install. Linux only: elsewhere {@link loadStreamFrames} returns
 * `null`.
 */
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'

/** Why no frames came out. */
export type FramesError =
  /** 0 or more than 4 segments, or an empty one. */
  | 'invalid'
  /** Over 8 MiB of segments, a 256 KiB init section, or a picture too big. */
  | 'too_big'
  /** The segments aren't MPEG-TS or (fragmented) MP4. */
  | 'not_ts_or_mp4'
  /** Nothing decodable, or only black or single-colour frames. */
  | 'no_frame'
  /** The decode took over 15 s. */
  | 'timeout'
  /** Two renders are already running. */
  | 'busy'
  /** ffmpeg can't run, or the module failed. */
  | 'unavailable'

export const FRAMES_ERRORS: readonly FramesError[] = [
  'invalid',
  'too_big',
  'not_ts_or_mp4',
  'no_frame',
  'timeout',
  'busy',
  'unavailable',
]

/** The loop (animated WebP, 10 fps, up to 3 s, fitted in 640×360), the still (WebP) and their size. */
export type Frames = { loop: Uint8Array; still: Uint8Array; width: number; height: number }
export type FramesResult = { ok: true; frames: Frames } | { ok: false; error: FramesError }

/** The Node-API module's own interface (crates/stream-frames-node). */
export type NativeFrames = {
  init(): void
  renderFrames(ffmpeg: string, segments: Buffer[], init?: Buffer | null): Promise<unknown>
}

export type StreamFrames = {
  /**
   * Renders 1–4 segments of one stream (with the fMP4 init section, when the stream has one). Never
   * throws: a failure is `{ ok: false, error }`.
   */
  render(segments: readonly Uint8Array[], init?: Uint8Array): Promise<FramesResult>
  /** Where the module and ffmpeg were found. */
  readonly modulePath: string
  readonly ffmpegPath: string
}

export type LoadStreamFramesOptions = {
  /**
   * The `stream-frames.node` file. Default: `STREAM_FRAMES_MODULE`, then the installed platform package.
   * A compiled Bun binary has no node_modules: copy the module and ffmpeg next to it and pass both paths.
   */
  modulePath?: string | undefined
  /** The ffmpeg to run. Default: `FFMPEG_PATH`, then the platform package's own minimal ffmpeg. */
  ffmpegPath?: string | undefined
  /** Read for the two variables above. Default: `process.env`. */
  env?: Record<string, string | undefined> | undefined
  /** Called with a render that failed as `unavailable` (the input isn't at fault). Default: `console.error`. */
  onError?: ((error: unknown) => void) | undefined
}

/** The platform package for this machine, or undefined where none is built. */
export function platformPackage(platform: string = process.platform, arch: string = process.arch): string | undefined {
  if (platform !== 'linux') return undefined
  if (arch === 'x64') return '@jgb-solutions/cardy-frames-linux-x64-gnu'
  if (arch === 'arm64') return '@jgb-solutions/cardy-frames-linux-arm64-gnu'
  return undefined
}

/** The installed platform package's folder, or undefined when it isn't installed. */
function packageDir(): string | undefined {
  const name = platformPackage()
  if (!name) return undefined
  try {
    return dirname(createRequire(import.meta.url).resolve(`${name}/package.json`))
  } catch {
    return undefined
  }
}

function isNative(value: unknown): value is NativeFrames {
  return (
    typeof value === 'object' &&
    value !== null &&
    'init' in value &&
    typeof value.init === 'function' &&
    'renderFrames' in value &&
    typeof value.renderFrames === 'function'
  )
}

/** The module rejects with the code alone as the message; anything else counts as unavailable. */
export function codeOf(error: unknown): FramesError {
  const message = error instanceof Error ? error.message : ''
  return FRAMES_ERRORS.find((code) => code === message) ?? 'unavailable'
}

/** A Buffer over the same bytes, which Node-API's buffer arguments expect (no copy). */
const asBuffer = (bytes: Uint8Array) => Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength)

/** The renderer over a loaded module. Exported for tests, which pass a fake module. */
export function streamFramesFrom(
  native: NativeFrames,
  paths: { modulePath: string; ffmpegPath: string },
  onError: (error: unknown) => void = (e) => console.error('cardy frames: render failed', e),
): StreamFrames {
  return {
    ...paths,
    async render(segments, init) {
      let out: unknown
      try {
        out = await native.renderFrames(paths.ffmpegPath, segments.map(asBuffer), init ? asBuffer(init) : null)
      } catch (error) {
        const code = codeOf(error)
        // A decoder that can't run is the host's to fix; the other codes describe the input.
        if (code === 'unavailable') onError(error)
        return { ok: false, error: code }
      }
      if (
        typeof out !== 'object' ||
        out === null ||
        !('animation' in out && out.animation instanceof Uint8Array) ||
        !('still' in out && out.still instanceof Uint8Array) ||
        !('width' in out && typeof out.width === 'number') ||
        !('height' in out && typeof out.height === 'number')
      ) {
        onError(new Error('the module gave an unexpected result'))
        return { ok: false, error: 'unavailable' }
      }
      return { ok: true, frames: { loop: out.animation, still: out.still, width: out.width, height: out.height } }
    },
  }
}

/**
 * Loads the module, sets up its fence once (compiles the seccomp filter ffmpeg runs under and makes this
 * process non-dumpable, so a compromised ffmpeg can't read its memory) and returns the renderer. Returns
 * `null` when the module or ffmpeg isn't there (macOS, Windows, musl, or the optional package skipped).
 * Throws when the module is there but broken, or the fence can't be set up. Call it once, at startup.
 */
export function loadStreamFrames(options: LoadStreamFramesOptions = {}): StreamFrames | null {
  const env = options.env ?? process.env
  const dir = packageDir()
  const modulePath =
    options.modulePath?.trim() ||
    env.STREAM_FRAMES_MODULE?.trim() ||
    (dir ? join(dir, 'stream-frames.node') : undefined)
  const ffmpegPath = options.ffmpegPath?.trim() || env.FFMPEG_PATH?.trim() || (dir ? join(dir, 'ffmpeg') : undefined)
  if (!modulePath || !ffmpegPath || !existsSync(modulePath) || !existsSync(ffmpegPath)) return null
  const mod: { exports: unknown } = { exports: {} }
  process.dlopen(mod, modulePath)
  const native = mod.exports
  if (!isNative(native)) throw new Error('stream-frames.node: missing exports')
  native.init()
  return streamFramesFrom(native, { modulePath, ffmpegPath }, options.onError)
}
