/**
 * Input checks, ported from the service (`src/streamframes/validate.rs`).
 * Everything here is cheap and runs before ffmpeg starts.
 */

/** Media bytes decoded per call, all segments together. */
export const MAX_MEDIA_BYTES = 8 * 1024 * 1024
/** Segments per call: enough for 3 s of 1-second segments, plus one. */
export const MAX_SEGMENTS = 4
/** Largest fMP4 init section. Real ones are a few KB. */
export const MAX_INIT_BYTES = 256 * 1024

export type Container = 'mpegts' | 'mp4'

/** ffmpeg's `-f` value for a container: the demuxer is fixed, never probed. */
export const demuxer = (c: Container): 'mpegts' | 'mov' => (c === 'mp4' ? 'mov' : 'mpegts')

export type InvalidReason = 'segments' | 'too_large' | 'init_too_large' | 'container'

const MESSAGES: Record<InvalidReason, string> = {
  segments: 'send 1 to 4 non-empty segments',
  too_large: 'segments are over 8 MiB in all',
  init_too_large: 'init segment is over 256 KiB',
  container: 'segments are neither MPEG-TS nor MP4',
}

/** The input was refused before decoding. The message names the rule, never the bytes. */
export class InvalidSegments extends Error {
  override readonly name = 'InvalidSegments'
  constructor(readonly reason: InvalidReason) {
    super(MESSAGES[reason])
  }
}

/** What the caller sends: about 3 s of one variant's segments, in order. */
export interface SegmentsInput {
  segments: readonly Uint8Array[]
  /** The fMP4 init section (`#EXT-X-MAP`), when the stream has one. */
  init?: Uint8Array
}

export interface ValidSegments {
  container: Container
  /** What ffmpeg reads, in order: the init section (if any), then the segments. */
  parts: Uint8Array[]
}

/**
 * MPEG-TS packets start with 0x47 every 188 bytes. A segment may also start
 * with a 4-byte timecode (M2TS, 192-byte packets): ffmpeg's demuxer reads both.
 */
function looksLikeTs(b: Uint8Array): boolean {
  const sync = (stride: number, at: number) => {
    for (let i = 0; i < 3; i++) {
      const p = at + i * stride
      if (p >= b.length) break
      if (b[p] !== 0x47) return false
    }
    return true
  }
  return (b[0] === 0x47 && sync(188, 0)) || (b[4] === 0x47 && sync(192, 4))
}

const BOXES = new Set(['ftyp', 'styp', 'moof', 'moov', 'sidx', 'emsg', 'prft'])

/** An ISO BMFF box header: 4-byte size then a known type. */
function looksLikeMp4(b: Uint8Array): boolean {
  if (b.length < 8) return false
  return BOXES.has(String.fromCharCode(b[4]!, b[5]!, b[6]!, b[7]!))
}

export function validateSegments(input: SegmentsInput): ValidSegments {
  const segs: unknown = input.segments
  const init: unknown = input.init ?? new Uint8Array()
  // Plain JavaScript callers can pass anything: bytes only.
  if (!Array.isArray(segs) || !segs.every((s) => s instanceof Uint8Array) || !(init instanceof Uint8Array)) {
    throw new InvalidSegments('segments')
  }
  if (segs.length === 0 || segs.length > MAX_SEGMENTS || segs.some((s) => s.length === 0)) {
    throw new InvalidSegments('segments')
  }
  if (segs.reduce((n, s) => n + s.length, 0) > MAX_MEDIA_BYTES) throw new InvalidSegments('too_large')
  if (init.length > MAX_INIT_BYTES) throw new InvalidSegments('init_too_large')
  // Every segment must match one container: a fixed demuxer never guesses.
  const container: Container = init.length > 0 || looksLikeMp4(segs[0]!) ? 'mp4' : 'mpegts'
  const fits =
    container === 'mp4'
      ? (init.length === 0 || looksLikeMp4(init)) && segs.every(looksLikeMp4)
      : segs.every(looksLikeTs)
  if (!fits) throw new InvalidSegments('container')
  return { container, parts: init.length > 0 ? [init, ...segs] : [...segs] }
}
