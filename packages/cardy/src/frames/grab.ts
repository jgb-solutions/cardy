/**
 * Runs ffmpeg on the segments and returns about 3 s of frames as RGB: 10 per
 * second, fitted in 640x360. Ported from the service (`src/streamframes/grab.rs`),
 * with the same arguments.
 *
 * ffmpeg is a separate process, fenced in:
 * - bytes go in on stdin and frames come out on stdout: no files, and
 *   `-protocol_whitelist pipe` refuses every other protocol;
 * - the demuxer is fixed (`-f mpegts` or `-f mov`), never probed;
 * - one decoding thread and one filter thread, and an empty environment
 *   except one glibc setting (a single malloc arena, so the address-space
 *   limit below isn't spent on per-thread arenas);
 * - decoders refuse pictures larger than 1080p in area (`-max_pixels`);
 * - on Linux, when util-linux's `prlimit` is on the system: 256 MiB of
 *   address space, 15 s of CPU, no core dumps, no file writes, 32 open files;
 * - on Linux, an OOM score of 1000, so the kernel kills ffmpeg before the app;
 * - killed after the timeout, and stdout is read up to an output cap.
 *
 * Not kept from the service: its seccomp filter (no sockets, no writes, no
 * signals to other processes). Node and Bun can't install one before exec.
 */
import { spawn } from 'node:child_process'
import { existsSync, writeFileSync } from 'node:fs'
import { type Container, demuxer } from './validate.ts'
import type { Frame } from './pick.ts'

/** Frames are fitted inside this box, never enlarged. */
export const MAX_WIDTH = 640
export const MAX_HEIGHT = 360
/** Frames per second in the loop. */
export const FPS = 10
/** Frames read, at most: 3 s. */
export const MAX_FRAMES = 3 * FPS
/** Thirty 640x360 RGB frames and their headers fit with room to spare. */
export const MAX_OUTPUT_BYTES = MAX_FRAMES * (MAX_WIDTH * MAX_HEIGHT * 3 + 32) + 4096
/** The largest picture a decoder accepts, in pixels: 1920x1080. */
export const MAX_INPUT_PIXELS = 1920 * 1080
/** ffmpeg's address-space limit (Linux, with prlimit), in bytes. */
export const MAX_ADDRESS_SPACE = 256 * 1024 * 1024
/** One malloc arena for all of ffmpeg's threads (glibc); harmless elsewhere. */
export const MALLOC_TUNABLES = 'glibc.malloc.arena_max=1'
/** ffmpeg's error output kept for logs. */
const MAX_STDERR_BYTES = 2048

export type GrabErrorCode = 'spawn' | 'timeout' | 'too_much_output' | 'output'

/** ffmpeg could not run, ran too long, or wrote something that isn't the expected frames. */
export class GrabError extends Error {
  override readonly name = 'GrabError'
  constructor(
    readonly code: GrabErrorCode,
    message: string,
  ) {
    super(message)
  }
}

export interface Grabbed {
  frames: Frame[]
  exitOk: boolean
  /** The start of ffmpeg's error output, for logs only. */
  stderr: string
}

/** ffmpeg's arguments for one clip, read with `demuxer` from stdin. */
export function ffmpegArgs(demux: string): string[] {
  const vf =
    `fps=${FPS},scale=w=min(${MAX_WIDTH}\\,iw):h=min(${MAX_HEIGHT}\\,ih):` +
    'force_original_aspect_ratio=decrease:force_divisible_by=2'
  return [
    '-hide_banner',
    '-nostdin',
    '-loglevel',
    'error',
    '-threads',
    '1',
    '-filter_threads',
    '1',
    '-protocol_whitelist',
    'pipe',
    '-max_pixels',
    String(MAX_INPUT_PIXELS),
    '-f',
    demux,
    '-i',
    'pipe:0',
    '-map',
    '0:v:0',
    '-an',
    '-sn',
    '-dn',
    '-vf',
    vf,
    '-fps_mode',
    'passthrough',
    '-frames:v',
    String(MAX_FRAMES),
    '-c:v',
    'ppm',
    '-f',
    'image2pipe',
    'pipe:1',
  ]
}

const PRLIMIT_PATHS = ['/usr/bin/prlimit', '/bin/prlimit']

/** util-linux's prlimit, on Linux only; `undefined` when it isn't there. */
export function findPrlimit(): string | undefined {
  if (process.platform !== 'linux') return undefined
  return PRLIMIT_PATHS.find((p) => existsSync(p))
}

/** The command line: ffmpeg, behind prlimit when there is one. */
export function commandLine(ffmpeg: string, demux: string, prlimit: string | undefined): [string, string[]] {
  const args = ffmpegArgs(demux)
  if (!prlimit) return [ffmpeg, args]
  return [
    prlimit,
    [`--as=${MAX_ADDRESS_SPACE}`, '--cpu=15', '--core=0', '--fsize=0', '--nofile=32', '--', ffmpeg, ...args],
  ]
}

let oomWarned = false

/** Linux: ffmpeg goes first when memory runs out. Best effort. */
function raiseOomScore(pid: number | undefined): void {
  if (process.platform !== 'linux' || pid === undefined) return
  try {
    writeFileSync(`/proc/${pid}/oom_score_adj`, '1000')
  } catch {
    if (!oomWarned) {
      oomWarned = true
      console.warn("cardy frames: could not raise ffmpeg's OOM score")
    }
  }
}

export interface GrabOptions {
  ffmpeg: string
  container: Container
  parts: readonly Uint8Array[]
  timeoutMs: number
  /** prlimit's path, or `undefined` to run ffmpeg without rlimits. */
  prlimit: string | undefined
}

/** Feeds the segments to ffmpeg and collects its frames, within the timeout. */
export function grab(o: GrabOptions): Promise<Grabbed> {
  const [cmd, args] = commandLine(o.ffmpeg, demuxer(o.container), o.prlimit)
  return new Promise((resolve, reject) => {
    let child: ReturnType<typeof spawn>
    try {
      child = spawn(cmd, args, {
        env: { GLIBC_TUNABLES: MALLOC_TUNABLES },
        cwd: '/',
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
      })
    } catch (e) {
      reject(new GrabError('spawn', `ffmpeg could not start: ${(e as Error).message}`))
      return
    }
    raiseOomScore(child.pid)

    let settled = false
    const fail = (err: GrabError) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      child.kill('SIGKILL')
      reject(err)
    }
    const timer = setTimeout(() => fail(new GrabError('timeout', 'ffmpeg timed out')), o.timeoutMs)

    const out: Uint8Array[] = []
    let outLen = 0
    child.stdout!.on('data', (chunk: Uint8Array) => {
      outLen += chunk.length
      if (outLen > MAX_OUTPUT_BYTES) {
        fail(new GrabError('too_much_output', 'ffmpeg wrote more than the output cap'))
        return
      }
      out.push(chunk)
    })
    const err: Uint8Array[] = []
    let errLen = 0
    // Read all of stderr (so ffmpeg never blocks on a full pipe), keep the start.
    child.stderr!.on('data', (chunk: Uint8Array) => {
      if (errLen < MAX_STDERR_BYTES) err.push(chunk.subarray(0, MAX_STDERR_BYTES - errLen))
      errLen += chunk.length
    })

    // ffmpeg may stop reading early (it has its frames): not an error.
    const stdin = child.stdin!
    stdin.on('error', () => {})
    ;(async () => {
      for (const part of o.parts) {
        if (settled || stdin.destroyed) break
        if (!stdin.write(part)) await new Promise<void>((r) => {
          const done = () => {
            stdin.off('drain', done)
            stdin.off('close', done)
            r()
          }
          stdin.once('drain', done)
          stdin.once('close', done)
        })
      }
      stdin.end()
    })().catch(() => fail(new GrabError('spawn', 'ffmpeg input could not be written')))

    child.on('error', (e) => fail(new GrabError('spawn', `ffmpeg could not start: ${e.message}`)))
    child.on('close', (code) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      try {
        resolve({
          frames: parsePpmStream(concat(out, outLen)),
          exitOk: code === 0,
          stderr: new TextDecoder().decode(concat(err, Math.min(errLen, MAX_STDERR_BYTES))).trim(),
        })
      } catch (e) {
        reject(e)
      }
    })
  })
}

function concat(chunks: readonly Uint8Array[], len: number): Uint8Array {
  const all = new Uint8Array(len)
  let at = 0
  for (const c of chunks) {
    all.set(c.subarray(0, len - at), at)
    at += Math.min(c.length, len - at)
  }
  return all
}

const isSpace = (c: number | undefined) => c === 0x20 || (c !== undefined && c >= 0x09 && c <= 0x0d)
const isDigit = (c: number | undefined) => c !== undefined && c >= 0x30 && c <= 0x39

/** Reads concatenated binary PPM (P6, maxval 255) images. Pixels are views into `all`, not copies. */
export function parsePpmStream(all: Uint8Array): Frame[] {
  const frames: Frame[] = []
  let at = 0
  while (at < all.length) {
    const { width, height, start, len } = parsePpm(all, at)
    frames.push({ width, height, rgb: all.subarray(start, start + len) })
    at = start + len
  }
  return frames
}

/** One P6 header at `at`: its size, and where its pixels start (absolute) and how long they are. */
function parsePpm(b: Uint8Array, at: number): { width: number; height: number; start: number; len: number } {
  if (b[at] !== 0x50 || b[at + 1] !== 0x36) throw new GrabError('output', 'not a P6 image')
  let i = at + 2
  const fields: number[] = []
  for (let f = 0; f < 3; f++) {
    // Whitespace and # comments.
    for (;;) {
      if (isSpace(b[i])) i++
      else if (b[i] === 0x23) {
        while (i < b.length && b[i] !== 0x0a) i++
      } else break
    }
    let digits = 0
    let v = 0
    while (isDigit(b[i]) && digits <= 5) {
      v = v * 10 + (b[i]! - 0x30)
      i++
      digits++
    }
    if (digits === 0 || digits > 5) throw new GrabError('output', 'bad P6 header')
    fields.push(v)
  }
  const [width, height, maxval] = fields as [number, number, number]
  // Exactly one whitespace byte ends the header.
  if (!isSpace(b[i])) throw new GrabError('output', 'bad P6 header')
  i++
  if (maxval !== 255 || width === 0 || height === 0 || width > MAX_WIDTH || height > MAX_HEIGHT) {
    throw new GrabError('output', 'unexpected frame size')
  }
  const len = width * height * 3
  if (b.length - i < len) throw new GrabError('output', 'truncated frame')
  return { width, height, start: i, len }
}
