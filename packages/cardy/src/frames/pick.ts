/** Frame choice, ported from the service (`src/streamframes/picture.rs`). */

/** One decoded frame, packed RGB (3 bytes a pixel, rows top to bottom). */
export interface Frame {
  width: number
  height: number
  rgb: Uint8Array
}

/** A frame darker than this (mean luma, 0–255) is treated as black. */
const MIN_MEAN_LUMA = 20
/** A frame whose luma varies less than this (standard deviation) is a single colour: a slate, a fade or a blank test card. */
const MIN_LUMA_SPREAD = 10
/** Pixels sampled per row and column when measuring a frame. */
const SAMPLES = 64

/** Mean and standard deviation of luma (BT.601) on a sparse grid. */
export function lumaStats(f: Frame): { mean: number; spread: number } {
  const { width: w, height: h, rgb } = f
  const sx = Math.min(w, SAMPLES)
  const sy = Math.min(h, SAMPLES)
  let sum = 0
  let sq = 0
  let n = 0
  for (let j = 0; j < sy; j++) {
    const y = Math.floor((j * h) / sy)
    for (let i = 0; i < sx; i++) {
      const x = Math.floor((i * w) / sx)
      const p = (y * w + x) * 3
      if (p + 3 > rgb.length) continue
      const l = 0.299 * rgb[p]! + 0.587 * rgb[p + 1]! + 0.114 * rgb[p + 2]!
      sum += l
      sq += l * l
      n++
    }
  }
  if (n === 0) return { mean: 0, spread: 0 }
  const mean = sum / n
  return { mean, spread: Math.sqrt(Math.max(0, sq / n - mean * mean)) }
}

export function usable(f: Frame): boolean {
  const { mean, spread } = lumaStats(f)
  return mean >= MIN_MEAN_LUMA && spread >= MIN_LUMA_SPREAD
}

/**
 * The frames to encode: from the first usable one (a segment often opens on
 * black) up to the first size change (a mid-stream resolution switch).
 * Empty when no frame is usable.
 */
export function pickFrames(frames: readonly Frame[]): Frame[] {
  const start = frames.findIndex(usable)
  if (start < 0) return []
  const first = frames[start]!
  const out: Frame[] = []
  for (const f of frames.slice(start)) {
    if (f.width !== first.width || f.height !== first.height) break
    out.push(f)
  }
  return out
}
