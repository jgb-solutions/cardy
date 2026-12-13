#!/bin/sh
# Builds the minimal ffmpeg that stream frames run: only what decoding a few
# HLS segments to raw frames needs, and nothing that can reach a network.
#
#   scripts/build-ffmpeg.sh <ffmpeg source dir> <install prefix> [extra configure flags]
#
# The Dockerfile runs it with --extra-ldflags=-static on Linux; it also builds
# on macOS for local tests (SPEED_TEST_FFMPEG=<prefix>/bin/ffmpeg cargo test).
#
# Enabled, everything else off (--disable-everything, no autodetected libraries):
#   input   pipe: protocol only; mpegts and mov (MP4/fMP4) demuxers
#   decode  h264, hevc, mpeg2video (and their parsers)
#   filters fps, scale (+ the graph's own buffer/format plumbing)
#   output  ppm encoder into the image2pipe muxer
set -eu
src=$1
prefix=$2
shift 2
cd "$src"
./configure \
  --prefix="$prefix" \
  --disable-everything \
  --disable-autodetect \
  --disable-network \
  --disable-doc \
  --disable-debug \
  --disable-ffplay \
  --disable-ffprobe \
  --disable-avdevice \
  --disable-shared \
  --enable-static \
  --enable-protocol=pipe \
  --enable-demuxer=mpegts,mov \
  --enable-parser=h264,hevc,mpegvideo \
  --enable-decoder=h264,hevc,mpeg2video \
  --enable-filter=buffer,buffersink,format,fps,null,scale \
  --enable-encoder=ppm \
  --enable-muxer=image2pipe \
  "$@"
make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)"
make install
