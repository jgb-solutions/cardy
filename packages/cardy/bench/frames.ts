/**
 * Milliseconds per stream clip (ffmpeg decode, frame pick, WebP loop and still)
 * over the stream-frame fixtures. Run: `bun bench/frames.ts [rounds]` (default 5).
 * ffmpeg: FFMPEG_PATH, else the first `ffmpeg` on PATH.
 */
import { join, resolve } from 'node:path'
import { createStreamFrames, type SegmentsInput } from '../src/frames.ts'

const rounds = Number(process.argv[2] ?? 5)
const dir = resolve(import.meta.dir, '../../../tests/fixtures/streamframes')
const read = async (n: string) => new Uint8Array(await Bun.file(join(dir, n)).arrayBuffer())
const ffmpeg = process.env.FFMPEG_PATH ?? Bun.which('ffmpeg')
if (!ffmpeg) throw new Error('ffmpeg not found')
const frames = createStreamFrames({ ffmpeg, concurrency: 1 })

const cases: Array<[string, SegmentsInput]> = [
  ['h264 1080p TS', { segments: [await read('h264-1080p.ts')] }],
  ['hevc 360p TS', { segments: [await read('hevc-360p.ts')] }],
  ['fmp4 480p', { segments: [await read('fmp4-480p.m4s')], init: await read('fmp4-init.mp4') }],
]

for (const [name, input] of cases) {
  await frames.extract(input) // warm the disk cache
  const times: number[] = []
  let bytes = 0
  for (let r = 0; r < rounds; r++) {
    const t = performance.now()
    const clip = await frames.extract(input)
    times.push(performance.now() - t)
    bytes = (clip?.loop.length ?? 0) + (clip?.still.length ?? 0)
  }
  times.sort((a, b) => a - b)
  const mean = (times.reduce((a, b) => a + b, 0) / times.length).toFixed(0)
  const p50 = (times[Math.floor((times.length - 1) / 2)] ?? 0).toFixed(0)
  console.log(`${name.padEnd(14)} n=${times.length}  mean ${mean} ms  p50 ${p50}  max ${(times.at(-1) ?? 0).toFixed(0)}  out ${(bytes / 1024).toFixed(0)} KiB`)
}
