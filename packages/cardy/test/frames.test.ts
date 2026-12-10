/**
 * Stream frames: the service's unit tests ported, then end to end against
 * the system ffmpeg on the service's fixtures (tests/fixtures/streamframes).
 * ffmpeg: FFMPEG_PATH, else the first `ffmpeg` on PATH.
 */
import { describe, expect, test } from 'bun:test'
import { join, resolve } from 'node:path'
import sharp from 'sharp'
import {
  BusyError,
  createStreamFrames,
  GrabError,
  InvalidSegments,
  MAX_INIT_BYTES,
  MAX_MEDIA_BYTES,
  webpSize,
} from '../src/frames.ts'
import { encodeLoop, encodeStill, toBmp } from '../src/frames/encode.ts'
import { commandLine, ffmpegArgs, MAX_WIDTH, parsePpmStream } from '../src/frames/grab.ts'
import { type Frame, pickFrames, usable } from '../src/frames/pick.ts'
import { validateSegments } from '../src/frames/validate.ts'

const FIXTURES = resolve(import.meta.dir, '../../../tests/fixtures/streamframes')
const fixture = async (name: string) => new Uint8Array(await Bun.file(join(FIXTURES, name)).arrayBuffer())
const FFMPEG = process.env.FFMPEG_PATH ?? Bun.which('ffmpeg')
const enc = new TextEncoder()

function ts(n: number): Uint8Array {
  const v = new Uint8Array(188 * n)
  for (let p = 0; p < n; p++) v[p * 188] = 0x47
  return v
}

const reason = (f: () => unknown) => {
  try {
    f()
  } catch (e) {
    return e instanceof InvalidSegments ? e.reason : 'other'
  }
  return 'ok'
}

function solid(w: number, h: number, v: number): Frame {
  return { width: w, height: h, rgb: new Uint8Array(w * h * 3).fill(v) }
}

/** Vertical stripes, moved `shift` pixels to the right. */
function stripes(w: number, h: number, shift: number): Frame {
  const rgb = new Uint8Array(w * h * 3)
  let i = 0
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const v = Math.floor((x + shift) / 8) % 2 === 0 ? 230 : 40
      rgb[i++] = v
      rgb[i++] = v >> 1
      rgb[i++] = 255 - v
    }
  }
  return { width: w, height: h, rgb }
}

const isAnimated = (b: Uint8Array) => Buffer.from(b).includes('ANIM')

describe('segments are checked before ffmpeg', () => {
  test('sizes and containers', () => {
    const ok = validateSegments({ segments: [ts(3), ts(2)] })
    expect(ok.container).toBe('mpegts')
    expect(ok.parts.reduce((n, p) => n + p.length, 0)).toBe(188 * 5)
    expect(reason(() => validateSegments({ segments: [] }))).toBe('segments')
    expect(reason(() => validateSegments({ segments: [ts(1), new Uint8Array()] }))).toBe('segments')
    expect(reason(() => validateSegments({ segments: Array(5).fill(ts(1)) }))).toBe('segments')
    const half = new Uint8Array(MAX_MEDIA_BYTES / 2 + 1).fill(0x47)
    expect(reason(() => validateSegments({ segments: [half, half] }))).toBe('too_large')
    expect(reason(() => validateSegments({ segments: [ts(1)], init: new Uint8Array(MAX_INIT_BYTES + 1) }))).toBe(
      'init_too_large',
    )
    expect(reason(() => validateSegments({ segments: [enc.encode('<html>nope</html>')] }))).toBe('container')
    const moof = enc.encode('\0\0\0\x10moof\0\0\0\0\0\0\0\0')
    const ftyp = enc.encode('\0\0\0\x10ftypiso6\0\0\0\0')
    const fmp4 = validateSegments({ segments: [moof, moof], init: ftyp })
    expect(fmp4.container).toBe('mp4')
    expect(fmp4.parts[0]).toBe(ftyp)
    expect(reason(() => validateSegments({ segments: [moof], init: enc.encode('garbage!') }))).toBe('container')
    // Mixed containers are refused.
    expect(reason(() => validateSegments({ segments: [moof, ts(2)], init: ftyp }))).toBe('container')
    expect(reason(() => validateSegments({ segments: [ts(2), moof] }))).toBe('container')
    // A TS stream with a broken second packet is not TS.
    const bad = ts(3)
    bad[188] = 0
    expect(reason(() => validateSegments({ segments: [bad] }))).toBe('container')
  })

  test('errors name the rule, never the bytes', () => {
    try {
      validateSegments({ segments: [enc.encode('secret-looking payload')] })
    } catch (e) {
      expect((e as Error).message).not.toContain('secret')
    }
  })
})

describe('ffmpeg is fenced', () => {
  test('arguments match the service', () => {
    const a = ffmpegArgs('mpegts')
    const at = (s: string) => a.indexOf(s)
    expect(a[at('-protocol_whitelist') + 1]).toBe('pipe')
    expect(a[at('-f') + 1]).toBe('mpegts')
    expect(at('-max_pixels')).toBeLessThan(at('-i'))
    expect(a[at('-filter_threads') + 1]).toBe('1')
    expect(a[at('-max_pixels') + 1]).toBe('2073600')
    expect(a[at('-i') + 1]).toBe('pipe:0')
    expect(a.at(-1)).toBe('pipe:1')
    expect(a[at('-frames:v') + 1]).toBe('30')
    expect(a[at('-vf') + 1]!.startsWith('fps=10,scale=w=min(640')).toBe(true)
    expect(a.some((x) => x.includes('http'))).toBe(false)
  })

  test('prlimit wraps ffmpeg with the rlimits', () => {
    expect(commandLine('/usr/bin/ffmpeg', 'mov', undefined)[0]).toBe('/usr/bin/ffmpeg')
    const [cmd, args] = commandLine('/usr/bin/ffmpeg', 'mov', '/usr/bin/prlimit')
    expect(cmd).toBe('/usr/bin/prlimit')
    expect(args.slice(0, 7)).toEqual([
      '--as=268435456',
      '--cpu=15',
      '--core=0',
      '--fsize=0',
      '--nofile=32',
      '--',
      '/usr/bin/ffmpeg',
    ])
  })

  test('PPM output is parsed strictly', () => {
    const ppm = (w: number, h: number, v: number) =>
      Buffer.concat([Buffer.from(`P6\n${w} ${h}\n255\n`), Buffer.alloc(w * h * 3, v)])
    const s = Buffer.concat([ppm(4, 2, 10), Buffer.from('P6 # comment\n 2 2 255 '), Buffer.alloc(12, 7)])
    const f = parsePpmStream(new Uint8Array(s))
    expect(f.map((x) => [x.width, x.height, x.rgb.length])).toEqual([
      [4, 2, 24],
      [2, 2, 12],
    ])
    expect(f[1]!.rgb.every((c) => c === 7)).toBe(true)
    expect(parsePpmStream(new Uint8Array())).toEqual([])
    const bad = [
      Buffer.from('P5\n1 1\n255\n\0'),
      Buffer.from('P6\n1 1\n65535\n\0\0\0\0\0\0'),
      ppm(4, 2, 1).subarray(0, -1),
      ppm(MAX_WIDTH + 2, 2, 0),
      Buffer.from('P6\n99999999 1\n255\n'),
    ]
    for (const b of bad) expect(() => parsePpmStream(new Uint8Array(b))).toThrow(GrabError)
  })
})

describe('frame choice and encoding', () => {
  test('black and flat frames are skipped', () => {
    expect(usable(solid(64, 36, 0))).toBe(false)
    expect(usable(solid(64, 36, 8))).toBe(false)
    expect(usable(solid(64, 36, 180))).toBe(false)
    expect(usable(stripes(64, 36, 0))).toBe(true)
    expect(pickFrames([solid(8, 8, 0), solid(8, 8, 255)])).toEqual([])
    expect(pickFrames([])).toEqual([])
  })

  test('a size change ends the loop there', () => {
    const frames = [solid(64, 36, 0), stripes(64, 36, 0), stripes(64, 36, 4), stripes(32, 18, 0), stripes(64, 36, 8)]
    expect(pickFrames(frames).length).toBe(2)
  })

  test('the BMP wrapper keeps the pixels', async () => {
    const f = stripes(13, 5, 3) // odd width: padded rows
    // libvips can't read BMP: decode with Bun.Image, lossless PNG, then raw.
    const png = await new Bun.Image(toBmp(f)).png().bytes()
    const raw = await sharp(png).removeAlpha().raw().toBuffer()
    expect(Buffer.compare(raw, Buffer.from(f.rgb))).toBe(0)
  })

  test('loop and still', async () => {
    const frames = pickFrames([solid(640, 360, 0), ...Array.from({ length: 30 }, (_, i) => stripes(640, 360, i * 4))])
    expect(frames.length).toBe(30)
    const [loop, still] = await Promise.all([encodeLoop(frames, 100), encodeStill(frames[0]!)])
    expect(webpSize(loop)).toEqual({ width: 640, height: 360 })
    expect(webpSize(still)).toEqual({ width: 640, height: 360 })
    expect(isAnimated(loop)).toBe(true)
    expect(isAnimated(still)).toBe(false)
    const meta = await sharp(loop, { animated: true }).metadata()
    expect([meta.pages, meta.pageHeight, meta.loop]).toEqual([30, 360, 0])
    expect(meta.delay?.every((d) => d === 100)).toBe(true)
    // The still is the first frame, close to the source.
    const back = new Uint8Array(await sharp(still).raw().toBuffer())
    let diff = 0
    for (let i = 0; i < back.length; i++) diff += Math.abs(back[i]! - frames[0]!.rgb[i]!)
    // Hard 8-pixel stripes are the worst case for lossy WebP at quality 70.
    expect(diff / back.length).toBeLessThan(12)
    await expect(encodeLoop([], 100)).rejects.toThrow()
    await expect(encodeStill({ width: 2, height: 2, rgb: new Uint8Array(3) })).rejects.toThrow()
  })

  test('webpSize reads only WebP headers', () => {
    expect(webpSize(enc.encode('RIFF\0\0\0\0WEBPVP8X'))).toBeUndefined()
    expect(webpSize(enc.encode('not a webp at all'))).toBeUndefined()
    expect(webpSize(new Uint8Array())).toBeUndefined()
  })
})

describe.skipIf(!FFMPEG)('end to end with ffmpeg', () => {
  // Built only when ffmpeg exists: the block is skipped otherwise, but its body still runs.
  const frames = FFMPEG ? createStreamFrames({ ffmpeg: FFMPEG, timeoutMs: 20_000 }) : (undefined as never)

  test('H.264 TS: black frames skipped, fitted in 640x360', async () => {
    const clip = await frames.extract({ segments: [await fixture('h264-1080p.ts')] })
    expect(clip).not.toBeNull()
    expect([clip!.width, clip!.height]).toEqual([640, 360])
    expect(isAnimated(clip!.loop)).toBe(true)
    expect(isAnimated(clip!.still)).toBe(false)
    const meta = await sharp(clip!.loop, { animated: true }).metadata()
    // 1 s at 10 fps, half black slate: the loop starts after it.
    expect(meta.pages).toBeGreaterThanOrEqual(3)
    expect(meta.pages).toBeLessThan(10)
    expect(webpSize(clip!.still)).toEqual({ width: 640, height: 360 })
  })

  test('HEVC TS keeps its size', async () => {
    const clip = await frames.extract({ segments: [await fixture('hevc-360p.ts')] })
    expect([clip?.width, clip?.height]).toEqual([640, 360])
  })

  test('fMP4 with its init section is fitted', async () => {
    const clip = await frames.extract({
      segments: [await fixture('fmp4-480p.m4s')],
      init: await fixture('fmp4-init.mp4'),
    })
    expect([clip?.width, clip?.height]).toEqual([640, 360])
  })

  test('black and garbage give no clip', async () => {
    expect(await frames.extract({ segments: [await fixture('black.ts')] })).toBeNull()
    const junk = new Uint8Array(188 * 50).map((_, i) => (i % 188 === 0 ? 0x47 : (i * 31) % 251))
    expect(await frames.extract({ segments: [junk] })).toBeNull()
  })

  test('slow decodes are killed', async () => {
    const quick = createStreamFrames({ ffmpeg: FFMPEG ?? 'ffmpeg', timeoutMs: 1 })
    const err = await quick.extract({ segments: [await fixture('h264-1080p.ts')] }).catch((e: unknown) => e)
    expect(err).toBeInstanceOf(GrabError)
    expect((err as GrabError).code).toBe('timeout')
  })

  test('ffmpeg is found on PATH, or creation fails', () => {
    expect(() => createStreamFrames({ ffmpeg: 'no-such-ffmpeg-here' })).toThrow(GrabError)
    expect(() => createStreamFrames({ ffmpeg: 'ls' })).not.toThrow()
    expect(() => createStreamFrames({ timeoutMs: Infinity, ffmpeg: '/x' })).toThrow(RangeError)
  })

  test('non-byte segments are refused, not crashed on', async () => {
    const f = createStreamFrames({ ffmpeg: FFMPEG ?? 'ffmpeg' })
    const bad = { segments: [Array(188 * 3).fill(0x47)] } as unknown as { segments: Uint8Array[] }
    await expect(f.extract(bad)).rejects.toBeInstanceOf(InvalidSegments)
  })

  test('a missing ffmpeg is a spawn error', async () => {
    const none = createStreamFrames({ ffmpeg: '/nonexistent/ffmpeg' })
    const err = await none.extract({ segments: [await fixture('hevc-360p.ts')] }).catch((e: unknown) => e)
    expect((err as GrabError).code).toBe('spawn')
  })

  test('calls past the slots and queue are refused', async () => {
    const one = createStreamFrames({ ffmpeg: FFMPEG ?? 'ffmpeg', concurrency: 1, maxQueued: 1 })
    const seg = await fixture('hevc-360p.ts')
    const runs = [1, 2, 3].map(() => one.extract({ segments: [seg] }).then(() => 'ok', (e: unknown) => e))
    const out = await Promise.all(runs)
    expect(out.filter((r) => r === 'ok').length).toBe(2)
    expect(out.filter((r) => r instanceof BusyError).length).toBe(1)
  })
})
