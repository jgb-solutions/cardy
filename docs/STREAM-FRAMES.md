# Stream frames on npm

`@jgb-solutions/cardy/frames`: a few seconds of a live stream's segments in, a looping animated WebP and a
WebP still out, in Bun or Node on Linux, with nothing to compile. How to call it is in the package's
README ("Stream frames"); this page is how it's built and shipped.

The code came from OnAir on 2026-12-13 (owner: "add it to Cardy and [use] it from there. No rebuild."),
which had it from Speed (2026-12-06). It replaces the TypeScript port that `/frames` held before, which
was never published. The Rust service's own copy (`src/streamframes/`) still stands apart; sharing one
crate between them is a later change.

## The parts

| Part | What it is |
| --- | --- |
| `crates/stream-frames` | The logic: `validate` (container and size checks), `grab` (ffmpeg as a fenced child), `picture` (drops black frames, encodes with libwebp), `sandbox` (the seccomp filter, Linux). |
| `crates/stream-frames-node` | The Node-API wrapper (napi-rs): `init()` and `renderFrames(ffmpeg, segments, init)`, at most two at once, on a worker thread. Rejects with the error code alone as the message. |
| `crates/stream-frames/build-ffmpeg.sh` | A minimal static ffmpeg: pipe input only, the mpegts and mov demuxers, h264, hevc and mpeg2 decoders, PPM out. No network protocols. LGPL only. |
| `crates/Dockerfile` | Builds ffmpeg (pinned version and checksum), checks it (no network protocol, decodes under the fence, LGPL only), then `cargo fmt --check`, `clippy -D warnings`, the tests and the bench against it, then the `.node` library. |
| `packages/cardy/src/frames.ts` | `loadStreamFrames()`: finds the module and ffmpeg, calls `init()` once, and turns the module's answers into `{ ok, frames }` or `{ ok: false, error }`. |
| `@jgb-solutions/cardy-frames-linux-x64-gnu`, `-linux-arm64-gnu` | The platform packages: `stream-frames.node`, `ffmpeg`, `COPYING.LGPLv2.1` and `FFMPEG.txt` (version, source URL, checksum, configure line). Optional dependencies of `@jgb-solutions/cardy`, at the same version. |

## Built once per change

`.github/workflows/frames-native.yml` runs on GitHub's own runners (`ubuntu-latest` and `ubuntu-24.04-arm`;
this repo is public, so never self-hosted) when a pull request or main touches `crates/`, and from the npm
publish. Each run names the build by git's tree hash of `crates/` (`git rev-parse --short=16 HEAD:crates`,
the Dockerfile included) and looks for `ghcr.io/jgb-solutions/cardy/frames-native:<hash>-<arch>`. Found, it
takes the files from it; not found, it builds (tests included) and pushes it. So a change of `crates/` is
built and tested once, in its pull request, and main and every later publish reuse that build. A
change that doesn't touch `crates/` never compiles Rust or ffmpeg.

`publish-npm.yml`, on a `v*` tag: the native job above, then `scripts/frames-packages.ts` writes the two
platform packages and points `optionalDependencies` at them (only then: in the repo they'd point at an
unpublished version), and npm publishes the platform packages first, then the main package. Each of the
three packages has its own trusted publisher on npmjs.com (this repo, `publish-npm.yml`, the `npm`
environment).

## The fence around ffmpeg

The segments come from other people's streams, so ffmpeg is treated as hostile:

- bytes in on stdin, frames out on stdout; no files; `-protocol_whitelist pipe`; a fixed demuxer, never
  probed; one thread; an empty environment;
- rlimits: 256 MiB of address space, 15 s of CPU, no core dumps, no file writes, 32 file descriptors;
- a seccomp filter: no sockets, no opening files for writing, no signals or ptrace to other processes;
- an OOM score of 1000, so the kernel kills ffmpeg before the host process; killed after 15 s; output capped.

At startup `init()` compiles the filter and makes the host process non-dumpable, so a compromised ffmpeg
(same user) can't read its memory.

## Tests

- **Rust**, in the Docker build on both CPUs: unit tests for each module, and `tests/render.rs` against
  that ffmpeg with synthetic fixtures (`tests/fixtures/make.sh`): H.264 1080p TS with a black opening,
  HEVC TS, fMP4 with an init section, black, garbage, a timeout, every error code, the seccomp fence (a
  child that tries to write, connect and signal) and the address-space headroom.
- **Benchmark**, in the same build (`bench_realistic_clip`): two 2 s segments of 720p H.264 at 2.5 Mbps
  rendered 20 times; the `bench:` line in the build log has wall p50/p95, CPU per render and peak memory.
- **Bun**: `packages/cardy/test/frames.test.ts`, the loader and its answers with the module faked.
