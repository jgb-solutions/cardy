/**
 * WebP encoding of the picked frames: the still with Bun's built-in
 * `Bun.Image` (sharp under Node), the loop with sharp.
 *
 * Why sharp for the loop: `Bun.Image` (Bun 1.4.5) has no animated encode;
 * an animated GIF in comes out as a single-frame WebP, whatever the options.
 * Move the loop to `Bun.Image` once Bun can write an animated WebP.
 */
import type { Frame } from './pick.ts'

/** WebP quality (0–100) of the still, as the service. */
export const STILL_QUALITY = 70
/** WebP quality of each loop frame: lower than the still, frames are on screen for 100 ms. */
export const LOOP_QUALITY = 45

/** Encoding failed, or sharp isn't installed. */
export class EncodeError extends Error {
  override readonly name = 'EncodeError'
}

type Sharp = typeof import('sharp').default
let sharpModule: Promise<Sharp> | undefined

/** sharp, loaded on first use: it's an optional peer dependency, only frames need it. */
function loadSharp(): Promise<Sharp> {
  sharpModule ??= import('sharp').then(
    (m) => m.default,
    () => {
      sharpModule = undefined
      throw new EncodeError('stream frames need sharp: add it to your dependencies (bun add sharp)')
    },
  )
  return sharpModule
}

function checkSize(f: Frame): void {
  if (f.width <= 0 || f.height <= 0 || f.rgb.length !== f.width * f.height * 3) {
    throw new EncodeError('WebP encoding failed: size')
  }
}

/**
 * A 24-bit BMP of the frame: `Bun.Image` decodes encoded images only, not
 * raw RGB. Rows bottom-up, BGR, each padded to 4 bytes.
 */
export function toBmp(f: Frame): Uint8Array {
  checkSize(f)
  const { width: w, height: h, rgb } = f
  const row = (w * 3 + 3) & ~3
  const size = 54 + row * h
  const out = new Uint8Array(size)
  const v = new DataView(out.buffer)
  out[0] = 0x42
  out[1] = 0x4d
  v.setUint32(2, size, true)
  v.setUint32(10, 54, true)
  v.setUint32(14, 40, true)
  v.setInt32(18, w, true)
  v.setInt32(22, h, true)
  v.setUint16(26, 1, true)
  v.setUint16(28, 24, true)
  v.setUint32(34, row * h, true)
  for (let y = 0; y < h; y++) {
    let src = y * w * 3
    let dst = 54 + (h - 1 - y) * row
    for (let x = 0; x < w; x++, src += 3, dst += 3) {
      out[dst] = rgb[src + 2]!
      out[dst + 1] = rgb[src + 1]!
      out[dst + 2] = rgb[src]!
    }
  }
  return out
}

/** Lossy WebP still at {@link STILL_QUALITY}. */
export async function encodeStill(f: Frame): Promise<Uint8Array> {
  checkSize(f)
  try {
    const BunImage = (globalThis as { Bun?: { Image?: typeof Bun.Image } }).Bun?.Image
    if (BunImage) return await new BunImage(toBmp(f)).webp({ quality: STILL_QUALITY }).bytes()
    const sharp = await loadSharp()
    const buf = await sharp(f.rgb, { raw: { width: f.width, height: f.height, channels: 3 } })
      .webp({ quality: STILL_QUALITY })
      .toBuffer()
    return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
  } catch (e) {
    if (e instanceof EncodeError) throw e
    throw new EncodeError('WebP encoding failed: still')
  }
}

/** An animated WebP that loops forever, `frameMs` per frame, at {@link LOOP_QUALITY}. All frames share one size. */
export async function encodeLoop(frames: readonly Frame[], frameMs: number): Promise<Uint8Array> {
  const first = frames[0]
  if (!first) throw new EncodeError('WebP encoding failed: no frames')
  const { width, height } = first
  const page = width * height * 3
  const all = new Uint8Array(page * frames.length)
  frames.forEach((f, i) => {
    checkSize(f)
    if (f.width !== width || f.height !== height) throw new EncodeError('WebP encoding failed: size')
    all.set(f.rgb, i * page)
  })
  const sharp = await loadSharp()
  try {
    const buf = await sharp(all, {
      raw: { width, height: height * frames.length, channels: 3, pageHeight: height },
    })
      .webp({ quality: LOOP_QUALITY, loop: 0, delay: frames.map(() => frameMs) })
      .toBuffer()
    return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
  } catch {
    throw new EncodeError('WebP encoding failed: loop')
  }
}

/**
 * The canvas size of a WebP file, read from its header (`VP8X`, `VP8L` or
 * `VP8 ` chunk); `undefined` when it isn't one.
 */
export function webpSize(b: Uint8Array): { width: number; height: number } | undefined {
  const tag = (i: number) => (b.length >= i + 4 ? String.fromCharCode(b[i]!, b[i + 1]!, b[i + 2]!, b[i + 3]!) : '')
  if (tag(0) !== 'RIFF' || tag(8) !== 'WEBP') return undefined
  const u24 = (i: number) => (b.length >= i + 3 ? b[i]! | (b[i + 1]! << 8) | (b[i + 2]! << 16) : undefined)
  const u16 = (i: number) => (b.length >= i + 2 ? b[i]! | (b[i + 1]! << 8) : undefined)
  switch (tag(12)) {
    case 'VP8X': {
      const w = u24(24)
      const h = u24(27)
      return w === undefined || h === undefined ? undefined : { width: w + 1, height: h + 1 }
    }
    case 'VP8L': {
      if (b[20] !== 0x2f || b.length < 25) return undefined
      const bits = (b[21]! | (b[22]! << 8) | (b[23]! << 16) | (b[24]! << 24)) >>> 0
      return { width: (bits & 0x3fff) + 1, height: ((bits >>> 14) & 0x3fff) + 1 }
    }
    case 'VP8 ': {
      if (b[23] !== 0x9d || b[24] !== 0x01 || b[25] !== 0x2a) return undefined
      const w = u16(26)
      const h = u16(28)
      return w === undefined || h === undefined ? undefined : { width: w & 0x3fff, height: h & 0x3fff }
    }
    default:
      return undefined
  }
}
