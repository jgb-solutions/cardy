# Plan: stream frames on npm

Status: proposal, not built. Follows `@jgb-solutions/cardy` (share cards).

## Goal

Apps import the stream-frames picture step from npm, the way they now import cards: give it about 3 s of
a live stream's segments, get back a silent loop (animated WebP) and a still (WebP). No Rust compiled in
the app's build.

## What moves into the package, and what stays out

| Part of `src/streamframes/` | In the package? |
|---|---|
| `validate.rs`: container (MPEG-TS or MP4/MOV), segment count and size, channel id | Yes, ported to TS |
| `grab.rs`: ffmpeg arguments, stdin in, PPM frames out, output cap, timeout, kill | Yes, ported to TS (same arguments) |
| `picture.rs`: skip black or single-colour frames (luma on a 64×64 grid), loop and still | Yes: frame choice in TS, WebP encoding by a prebuilt encoder (below) |
| `sandbox.rs`: seccomp filter, OOM score | Partly (below) |
| `demand.rs`, `store.rs`, `public.rs`: leases, daily cap, disk store, public route | No: that is the service's scheduling and storage; an app that draws in-process keeps its own |

API sketch:

```ts
import { createStreamFrames } from '@jgb-solutions/cardy/frames'

const frames = createStreamFrames({ ffmpeg: '/usr/bin/ffmpeg', timeoutMs: 20_000, concurrency: 2 })
const clip = await frames.extract({ container: 'mpegts', segments: [bytes1, bytes2] })
// clip: { loop: Uint8Array, still: Uint8Array, width, height } | null (no usable frame)
```

## Do we need Rust (napi)? No

Plain TypeScript calling the system ffmpeg is enough. The Rust service's heavy work is ffmpeg's decoding,
which stays in ffmpeg. What Rust adds on top is small: picking frames (a few thousand pixel reads) and
calling libwebp. The one thing TS can't do is the seccomp filter (below).

**WebP encoding is the open choice.** Checked on this Mac: Homebrew's ffmpeg 9.1 has **no WebP
encoder** (`ffmpeg -encoders | grep webp` is empty); Debian and Ubuntu builds do have one. So "the system
ffmpeg encodes the WebP" can't be relied on. Options:

1. **sharp (Recommended).** Prebuilt libvips with libwebp for Linux x64/arm64 (glibc and musl), macOS and
   Windows, installed as optional packages: no compiling, nothing of ours published per platform. It
   writes animated WebP from raw RGB frames (one tall image with `pageHeight`, `delay`, `loop: 0`) and the
   still. ffmpeg only decodes, as it does in the service today.
2. **ffmpeg encodes too.** A second ffmpeg run takes the chosen frames on stdin and writes
   `libwebp_anim` and `libwebp`. No new dependency, but only works where ffmpeg was built with libwebp;
   the package would check at start and refuse otherwise.
3. **Rust napi** (port `grab.rs` and `picture.rs` with libwebp, plus seccomp). Closest to the service,
   but it means building and publishing a binary per platform (napi-rs optional packages), which the brief
   wants avoided unless needed.

## The fence around ffmpeg, without Rust

Kept, in TS: input on stdin and frames on stdout only, `-protocol_whitelist pipe`, fixed demuxer (never
probed), one thread, `-max_pixels` 1080p, empty environment (plus the one-malloc-arena setting on glibc),
output cap, timeout and kill, a concurrency limit with a short queue.

On Linux, also kept: the OOM score (the package writes `/proc/<pid>/oom_score_adj` = 1000 for its own
child, no privilege needed) and the rlimits (address space, CPU time, no core, no file writes), applied
by starting ffmpeg through `prlimit` from util-linux when it's on the system.

**Lost: the seccomp filter** (no sockets, no file writes, no signals to other processes). Node and Bun
can't install one before `exec`. The remaining fence still blocks network protocols and file outputs at
ffmpeg's level, but a decoder bug that got code execution would not be stopped by the kernel. Apps that
need that keep calling the service; the README says so. If the owner wants it in-process, a tiny
prebuilt helper (Rust, seccomp then exec) can be added later as an optional package.

## Platforms

Bun and Node on Linux and macOS (Windows: ffmpeg works, the Linux-only fences don't). **Not Workers or
browsers**: they can't start a process, and ffmpeg in WebAssembly is too big and slow for a request.
The `frames` entry point has no wasm build.

## Tests and bench

- Port `tests/streamframes.rs`' fixtures: the same segments give a loop and a still of the same size and
  frame count, black-first segments start at the first usable frame, hostile inputs (wrong container,
  oversize picture, truncated) return no clip and never hang.
- Golden checks compare decoded WebP frames to the Rust service's within a tolerance (lossy encoders
  differ by build).
- Bench: ms per clip against the service, same machine.
- CI installs ffmpeg from apt.

## Steps once approved

1. `packages/cardy/src/frames/` (validate, grab, pick, encode), `./frames` export, README section.
2. Tests and bench as above; architecture picture updated.
3. Released with the next `v*` tag.
