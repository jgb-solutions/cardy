# The native half of @jgb-solutions/cardy/frames (docs/STREAM-FRAMES.md): the stream-frames Node-API
# module and the minimal ffmpeg it runs. CI (.github/workflows/frames-native.yml) builds it once per change
# of crates/, per CPU (linux/amd64 and linux/arm64, on GitHub's runners), keyed by git's tree hash of
# crates/ (this file included), and the npm publish reuses that build. Never built on a dev machine.
#   docker build -f crates/Dockerfile crates --output type=local,dest=out
# Base images are pinned by digest (multi-arch indexes; the tag is kept for reading).
#
# ffmpeg: a static build from the release tarball (checksum pinned) with no network protocols
# (crates/stream-frames/build-ffmpeg.sh), then checked: no network protocol compiled in, and it decodes
# both codecs inside the fence the server applies (256 MiB of address space, one malloc arena, 1080p cap).
FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS ffmpeg
ARG FFMPEG_VERSION=9.1
ARG FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential pkg-config nasm curl ca-certificates xz-utils \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /build
RUN curl -fsSLo ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
 && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
 && tar -xJf ffmpeg.tar.xz
COPY stream-frames/build-ffmpeg.sh ./
COPY stream-frames/tests/fixtures/hevc-360p.ts stream-frames/tests/fixtures/h264-1080p.ts ./
RUN ./build-ffmpeg.sh "ffmpeg-${FFMPEG_VERSION}" /opt/ffmpeg --extra-ldflags=-static \
 && strip /opt/ffmpeg/bin/ffmpeg \
 && ls -l /opt/ffmpeg/bin/ffmpeg \
 && ! /opt/ffmpeg/bin/ffmpeg -hide_banner -protocols | grep -qE '^ +(http|https|tcp|udp|tls|rtmp|file|hls|crypto)$' \
 && for f in hevc-360p.ts h264-1080p.ts; do \
      (ulimit -v 262144 && env -i GLIBC_TUNABLES=glibc.malloc.arena_max=1 /opt/ffmpeg/bin/ffmpeg -hide_banner -loglevel error -threads 1 -filter_threads 1 -protocol_whitelist pipe \
        -max_pixels 2073600 -f mpegts -i pipe:0 \
        -map 0:v:0 -vf 'fps=10,scale=w=min(640\,iw):h=min(360\,ih):force_original_aspect_ratio=decrease:force_divisible_by=2' \
        -frames:v 30 -c:v ppm -f image2pipe pipe:1 < "$f") | head -c 2 | grep -q P6 || exit 1; \
    done \
 && /opt/ffmpeg/bin/ffmpeg -hide_banner -L | grep -q 'GNU Lesser General Public' \
 && ! /opt/ffmpeg/bin/ffmpeg -hide_banner -version | grep -qE 'enable-(gpl|nonfree|version3)' \
 && cp "ffmpeg-${FFMPEG_VERSION}/COPYING.LGPLv2.1" /opt/ffmpeg/COPYING.LGPLv2.1 \
 && { echo "ffmpeg ${FFMPEG_VERSION}, LGPL-2.1-or-later (no GPL, version3 or nonfree parts)"; \
      echo "source: https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz"; \
      echo "sha256: ${FFMPEG_SHA256}"; \
      /opt/ffmpeg/bin/ffmpeg -hide_banner -version | grep '^configuration:'; } > /opt/ffmpeg/FFMPEG.txt \
 && cat /opt/ffmpeg/FFMPEG.txt

# The Rust crate: formatted, linted, tested against the ffmpeg above (fixtures, the seccomp fence, the
# address-space headroom), benchmarked on a realistic clip (its line, "bench: …", is in the build log),
# then the Node-API library built as /stream-frames.node. The Node-API crate
# links against the runtime's symbols, so it is only built (as a library Bun loads), not tested here.
FROM rust:1.100-slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS frames
# The slim image ships rustc and cargo only; the checks below need rustfmt and clippy too.
RUN rustup component add rustfmt clippy
COPY --from=ffmpeg /opt/ffmpeg/bin/ffmpeg /usr/local/bin/ffmpeg
WORKDIR /src/crates
COPY . ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/crates/target \
    cargo fmt --check \
 && cargo clippy --release --locked --all-targets -- -D warnings \
 && STREAM_FRAMES_FFMPEG=/usr/local/bin/ffmpeg cargo test --release --locked -p stream-frames \
 && STREAM_FRAMES_FFMPEG=/usr/local/bin/ffmpeg cargo test --release --locked -p stream-frames --test render bench -- --ignored --nocapture \
 && cargo build --release --locked -p stream-frames-node \
 && cp target/release/libstream_frames_node.so /stream-frames.node \
 && ls -l /stream-frames.node

# What the platform package ships: the module, ffmpeg, ffmpeg's licence and how it was built.
FROM scratch
COPY --from=frames /stream-frames.node /stream-frames.node
COPY --from=ffmpeg /opt/ffmpeg/bin/ffmpeg /ffmpeg
COPY --from=ffmpeg /opt/ffmpeg/COPYING.LGPLv2.1 /opt/ffmpeg/FFMPEG.txt /
