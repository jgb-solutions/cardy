/**
 * The /frames entry with the Rust module faked: the real one is built and tested in CI
 * (crates/Dockerfile), with its own Rust tests against the minimal ffmpeg.
 */
import { describe, expect, it, mock, spyOn } from 'bun:test'
import { fileURLToPath } from 'node:url'
import { codeOf, loadStreamFrames, platformPackage, streamFramesFrom } from '../src/frames.ts'

const fakeModule = (renderFrames: (...args: unknown[]) => Promise<unknown>) => ({
  init: mock(() => {}),
  renderFrames: mock(renderFrames),
})
const picture = { animation: new Uint8Array([1, 2]), still: new Uint8Array([3]), width: 640, height: 360 }
const segment = new Uint8Array([0x47, 0, 0, 0])
const paths = { modulePath: '/m/stream-frames.node', ffmpegPath: '/m/ffmpeg' }

describe('streamFramesFrom', () => {
  it('passes Buffers over the same bytes and the ffmpeg path, and names the loop', async () => {
    const native = fakeModule(async () => picture)
    const frames = streamFramesFrom(native, paths)
    expect(frames.ffmpegPath).toBe('/m/ffmpeg')
    const init = new Uint8Array([0, 0, 0, 8])
    expect(await frames.render([segment], init)).toEqual({
      ok: true,
      frames: { loop: picture.animation, still: picture.still, width: 640, height: 360 },
    })
    const [ffmpeg, segments, initArg] = native.renderFrames.mock.calls[0] as [string, Buffer[], Buffer]
    expect(ffmpeg).toBe('/m/ffmpeg')
    expect(Buffer.isBuffer(segments[0])).toBe(true)
    expect(segments[0]?.buffer).toBe(segment.buffer)
    expect(Buffer.isBuffer(initArg)).toBe(true)
    await frames.render([segment])
    expect(native.renderFrames.mock.calls[1]?.[2]).toBeNull()
  })

  it("turns the module's rejections into codes, and reports only its own failures", async () => {
    const onError = mock(() => {})
    for (const code of ['invalid', 'too_big', 'not_ts_or_mp4', 'no_frame', 'timeout', 'busy'] as const) {
      const frames = streamFramesFrom(
        fakeModule(() => Promise.reject(new Error(code))),
        paths,
        onError,
      )
      expect(await frames.render([segment])).toEqual({ ok: false, error: code })
    }
    expect(onError).toHaveBeenCalledTimes(0)
    const broken = streamFramesFrom(
      fakeModule(() => Promise.reject(new Error('segfault?'))),
      paths,
      onError,
    )
    expect(await broken.render([segment])).toEqual({ ok: false, error: 'unavailable' })
    const odd = streamFramesFrom(
      fakeModule(async () => ({ animation: 'no' })),
      paths,
      onError,
    )
    expect(await odd.render([segment])).toEqual({ ok: false, error: 'unavailable' })
    expect(onError).toHaveBeenCalledTimes(2)
  })

  it('reads codes from errors only', () => {
    expect(codeOf(new Error('no_frame'))).toBe('no_frame')
    expect(codeOf('no_frame')).toBe('unavailable')
    expect(codeOf(new Error('no_frame: extra'))).toBe('unavailable')
  })
})

describe('loadStreamFrames', () => {
  const here = fileURLToPath(import.meta.url)

  it('names a package for Linux x64 and arm64 only', () => {
    expect(platformPackage('linux', 'x64')).toBe('@jgb-solutions/cardy-frames-linux-x64-gnu')
    expect(platformPackage('linux', 'arm64')).toBe('@jgb-solutions/cardy-frames-linux-arm64-gnu')
    expect(platformPackage('darwin', 'arm64')).toBeUndefined()
    expect(platformPackage('linux', 'ia32')).toBeUndefined()
  })

  it('is off without the module or ffmpeg', () => {
    expect(loadStreamFrames({ env: { STREAM_FRAMES_MODULE: '/nonexistent/stream-frames.node', FFMPEG_PATH: here } })).toBeNull()
    expect(loadStreamFrames({ env: { STREAM_FRAMES_MODULE: here, FFMPEG_PATH: '/nonexistent/ffmpeg' } })).toBeNull()
    // No platform package is installed here (macOS or a dev checkout), so no paths means off.
    expect(loadStreamFrames({ env: {} })).toBeNull()
  })

  it('loads the module, sets up its fence once, and renders through it; options beat env', async () => {
    const native = fakeModule(async () => picture)
    const dlopen = spyOn(process, 'dlopen').mockImplementation((mod: { exports: unknown }) => {
      mod.exports = native
    })
    const frames = loadStreamFrames({
      modulePath: here,
      ffmpegPath: here,
      env: { STREAM_FRAMES_MODULE: '/nonexistent', FFMPEG_PATH: '/nonexistent' },
    })
    expect(dlopen).toHaveBeenCalledTimes(1)
    expect(native.init).toHaveBeenCalledTimes(1)
    expect((await frames?.render([segment]))?.ok).toBe(true)
    expect(native.renderFrames.mock.calls[0]?.[0]).toBe(here)
    dlopen.mockImplementation((mod: { exports: unknown }) => {
      mod.exports = {}
    })
    expect(() => loadStreamFrames({ env: { STREAM_FRAMES_MODULE: here, FFMPEG_PATH: here } })).toThrow('missing exports')
    dlopen.mockRestore()
  })
})
