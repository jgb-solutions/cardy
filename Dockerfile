# syntax=docker/dockerfile:1.7
# Base images are pinned by digest (the tag is kept for reading): a bump
# changes both, so a rebuild never pulls a different image silently.
# ffmpeg for stream frames: a minimal static build from the release tarball
# (checksum pinned), with no network protocols. See scripts/build-ffmpeg.sh.
FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS ffmpeg
ARG FFMPEG_VERSION=9.1
ARG FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential nasm pkg-config curl ca-certificates xz-utils \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /build
RUN curl -fsSLo ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
 && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
 && tar -xJf ffmpeg.tar.xz
COPY scripts/build-ffmpeg.sh ./
COPY tests/fixtures/streamframes/hevc-360p.ts tests/fixtures/streamframes/h264-1080p.ts ./
# Then check it: no network protocol compiled in, and it decodes both codecs
# with the fence Speed applies (256 MiB of address space, one malloc arena,
# 1080p pixel cap).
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
 && mkdir -p /empty/frames

# Build: Speed, release profile. protoc compiles the contracts.
FROM rust:1.100-slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto proto
COPY src src
COPY assets assets
COPY brands brands
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && cp target/release/speed /speed \
 && ls -l /speed
# The emoji art database (read-only, opened immutable at run time).
RUN /speed build-emoji-db assets/emoji/noto-emoji-svg.tar.zst /emoji.sqlite \
 && ls -l /emoji.sqlite \
 && mkdir -p /empty/index

# Run: distroless (CA certificates included, for the bucket), no shell, non-root.
# Fonts and logos are inside the binary; the emoji art is a read-only SQLite
# file in the image (EMOJI_DB); social cards go to the bucket. Two folders
# want volumes (the root stays read-only), each owned by nonroot so a new
# named volume starts writable: /data/frames for stream clips (temporary) and
# /data/index for the known-cards index (KNOWN_DB; back it up with Litestream
# if you like). ffmpeg is a static binary Speed starts
# per clip (stdin in, stdout out, no files).
FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=build /speed /usr/local/bin/speed
COPY --from=ffmpeg /opt/ffmpeg/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=build /emoji.sqlite /usr/local/share/speed/emoji.sqlite
COPY --from=ffmpeg --chown=65532:65532 /empty/frames /data/frames
COPY --from=build --chown=65532:65532 /empty/index /data/index
ENV LISTEN_ADDR=0.0.0.0:8080 \
    EMOJI_DB=/usr/local/share/speed/emoji.sqlite \
    KNOWN_DB=/data/index/known.sqlite \
    FFMPEG_PATH=/usr/local/bin/ffmpeg \
    FRAMES_DIR=/data/frames \
    ADMIN_ADDR=0.0.0.0:9090 \
    RUST_LOG=info
EXPOSE 8080 9090
USER nonroot
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["/usr/local/bin/speed", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/speed"]
