#!/bin/sh
# Rebuilds the stream-frame test segments: our own synthetic test patterns
# (ffmpeg's testsrc2 and a black slate), no broadcast content. Run from this
# folder with any recent ffmpeg that has libx264 and libx265.
set -eu
common="-hide_banner -loglevel error -y -an"

# 1080p H.264 TS: 0.5 s of black, then 0.5 s of test pattern; a key frame
# every 12 frames, so the first key frame is black and the second is not.
ffmpeg $common -f lavfi -i "color=black:s=1920x1080:r=24:d=0.5" \
  -f lavfi -i "testsrc2=s=1920x1080:r=24:d=0.5" \
  -filter_complex "[0][1]concat=n=2:v=1" \
  -c:v libx264 -preset veryfast -crf 38 -g 12 -keyint_min 12 -sc_threshold 0 -pix_fmt yuv420p \
  -f mpegts h264-1080p.ts

# 640x360 HEVC TS, test pattern only.
ffmpeg $common -f lavfi -i "testsrc2=s=640x360:r=24:d=0.5" \
  -c:v libx265 -preset veryfast -crf 36 -x265-params log-level=error -pix_fmt yuv420p \
  -f mpegts hevc-360p.ts

# fMP4 (HLS with EXT-X-MAP): an init section and one media segment.
tmp=$(mktemp -d)
ffmpeg $common -f lavfi -i "testsrc2=s=854x480:r=24:d=0.5" \
  -c:v libx264 -preset veryfast -crf 38 -g 12 -pix_fmt yuv420p \
  -f hls -hls_segment_type fmp4 -hls_time 1 -hls_list_size 0 \
  -hls_fmp4_init_filename init.mp4 -hls_segment_filename "$tmp/seg%d.m4s" "$tmp/index.m3u8"
cp "$tmp/init.mp4" fmp4-init.mp4
cp "$tmp/seg0.m4s" fmp4-480p.m4s
rm -rf "$tmp"

# Black only: no usable frame.
ffmpeg $common -f lavfi -i "color=black:s=320x180:r=24:d=0.5" \
  -c:v libx264 -preset veryfast -crf 40 -g 12 -pix_fmt yuv420p \
  -f mpegts black.ts

# Benchmark clip (tests/render.rs, bench_realistic_clip): two 2 s segments of a
# moving 720p test pattern with grain at a broadcast-like 2.5 Mbps, as an HLS
# channel serves them. The bench renders them like a live channel's frames.
tmp=$(mktemp -d)
ffmpeg $common -f lavfi -i "testsrc2=s=1280x720:r=25:d=4" \
  -vf "noise=alls=12:allf=t" \
  -c:v libx264 -preset veryfast -b:v 2500k -maxrate 2500k -bufsize 5000k -g 50 -keyint_min 50 -sc_threshold 0 -pix_fmt yuv420p \
  -f hls -hls_time 2 -hls_list_size 0 -hls_segment_filename "$tmp/seg%d.ts" "$tmp/index.m3u8"
cp "$tmp/seg0.ts" bench-720p-a.ts
cp "$tmp/seg1.ts" bench-720p-b.ts
rm -rf "$tmp"
