/**
 * `@jgb-solutions/cardy/frames`: a silent loop (animated WebP) and a still
 * (WebP) from about 3 s of a live stream's segments, decoded by the system's
 * ffmpeg. Bun and Node on Linux and macOS; not Workers or browsers (they
 * can't start a process).
 */
import { accessSync, constants, statSync } from 'node:fs'
import { delimiter, isAbsolute, join, resolve } from 'node:path'
import { EncodeError, encodeLoop, encodeStill } from './frames/encode.ts'
import { FPS, GrabError, findPrlimit, grab } from './frames/grab.ts'
import { pickFrames } from './frames/pick.ts'
import { type SegmentsInput, validateSegments } from './frames/validate.ts'

export { EncodeError, webpSize } from './frames/encode.ts'
export { GrabError, type GrabErrorCode } from './frames/grab.ts'
export {
  InvalidSegments,
  type InvalidReason,
  MAX_INIT_BYTES,
  MAX_MEDIA_BYTES,
  MAX_SEGMENTS,
  type SegmentsInput,
} from './frames/validate.ts'

/** Largest loop and still, as the service: a bigger file is an encode error. */
export const MAX_LOOP_BYTES = 3 * 1024 * 1024
export const MAX_STILL_BYTES = 512 * 1024
/** Longest `timeoutMs` (Node timers overflow past 2^31 - 1 ms). */
const MAX_TIMEOUT_MS = 120_000

/** An absolute ffmpeg path: a bare name is looked up on this process's PATH. */
function resolveFfmpeg(name: string): string {
  // Checked here: behind prlimit (Linux) a missing binary would only look like empty output.
  const found = isAbsolute(name) ? (executable(name) ? name : undefined) : whichOnPath(name)
  if (!found) throw new GrabError('spawn', `${name} not found or not executable: pass its path as \`ffmpeg\``)
  return found
}

function whichOnPath(name: string): string | undefined {
  if (name.includes('/')) return executable(resolve(name)) ? resolve(name) : undefined
  for (const dir of (process.env.PATH ?? '').split(delimiter)) {
    if (!dir) continue
    const p = join(dir, name)
    if (executable(p)) return p
  }
  return undefined
}

function executable(p: string): boolean {
  try {
    accessSync(p, constants.X_OK)
    return statSync(p).isFile()
  } catch {
    return false
  }
}

export interface StreamFramesOptions {
  /** Path to ffmpeg. Default: `ffmpeg`, found on PATH. */
  ffmpeg?: string
  /** ffmpeg is killed after this long. Default 10 000 ms. */
  timeoutMs?: number
  /** ffmpeg processes at once. Default 2. */
  concurrency?: number
  /** Calls allowed to wait for a free slot; more are refused with `BusyError`. Default 8. */
  maxQueued?: number
  /**
   * Linux: start ffmpeg through util-linux's `prlimit` (address space, CPU
   * time, no core, no file writes) when it's on the system. Default true.
   */
  rlimits?: boolean
}

export interface StreamClip {
  /** Animated WebP, 10 frames a second, looping forever. */
  loop: Uint8Array
  /** WebP of the loop's first frame. */
  still: Uint8Array
  width: number
  height: number
}

/** All ffmpeg slots and the queue are full: try again later. */
export class BusyError extends Error {
  override readonly name = 'BusyError'
  constructor() {
    super('stream frames are busy')
  }
}

export interface StreamFrames {
  /**
   * The loop and the still, or `null` when no frame is usable (black, a
   * single colour, or nothing ffmpeg could decode).
   *
   * Throws `InvalidSegments` (refused before decoding), `BusyError`,
   * `GrabError` with code `timeout` or `spawn`, or `EncodeError`.
   */
  extract(input: SegmentsInput): Promise<StreamClip | null>
}

/** A small semaphore with a bounded queue. */
function limiter(slots: number, maxQueued: number) {
  let free = slots
  const waiting: Array<() => void> = []
  return {
    async run<T>(fn: () => Promise<T>): Promise<T> {
      if (free > 0) free--
      else if (waiting.length >= maxQueued) throw new BusyError()
      else await new Promise<void>((r) => waiting.push(r))
      try {
        return await fn()
      } finally {
        const next = waiting.shift()
        if (next) next()
        else free++
      }
    },
  }
}

export function createStreamFrames(options: StreamFramesOptions = {}): StreamFrames {
  // ffmpeg runs with an empty environment (no PATH): find it here, on the caller's PATH.
  const ffmpeg = resolveFfmpeg(options.ffmpeg ?? 'ffmpeg')
  const timeoutMs = options.timeoutMs ?? 10_000
  const concurrency = options.concurrency ?? 2
  const maxQueued = options.maxQueued ?? 8
  if (!Number.isInteger(concurrency) || concurrency < 1) throw new RangeError('concurrency must be 1 or more')
  if (!Number.isInteger(maxQueued) || maxQueued < 0) throw new RangeError('maxQueued must be 0 or more')
  if (!Number.isFinite(timeoutMs) || timeoutMs <= 0 || timeoutMs > MAX_TIMEOUT_MS) {
    throw new RangeError(`timeoutMs must be between 1 and ${MAX_TIMEOUT_MS}`)
  }
  const prlimit = options.rlimits === false ? undefined : findPrlimit()
  if (process.platform === 'linux' && options.rlimits !== false && !prlimit) {
    console.warn('@jgb-solutions/cardy/frames: prlimit not found, ffmpeg runs without memory and CPU limits (install util-linux)')
  }
  const slots = limiter(concurrency, maxQueued)

  return {
    async extract(input) {
      const valid = validateSegments(input)
      // Decode and encode both hold the slot, so `concurrency` bounds all the work.
      return slots.run(async () => {
        let grabbed
        try {
          grabbed = await grab({ ffmpeg, container: valid.container, parts: valid.parts, timeoutMs, prlimit })
        } catch (e) {
          // Output we refuse (bad or hostile input) is "no frame", as in the service.
          if (e instanceof GrabError && (e.code === 'output' || e.code === 'too_much_output')) return null
          throw e
        }
        const frames = pickFrames(grabbed.frames)
        const first = frames[0]
        if (!first) return null
        const [loop, still] = await Promise.all([encodeLoop(frames, 1000 / FPS), encodeStill(first)])
        if (loop.length > MAX_LOOP_BYTES || still.length > MAX_STILL_BYTES) {
          throw new EncodeError('clip over the size cap')
        }
        return { loop, still, width: first.width, height: first.height }
      })
    },
  }
}
