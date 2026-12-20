#!/usr/bin/env bash
# Builds the minimal ffmpeg SlicerCam bundles for network cameras, from the pinned, checksum-verified source
# in scripts/ffmpeg.env, into binaries/ffmpeg-<target>[.exe] (the name cargo-packager's external-binaries expects).
#
# Only what a camera feed needs: RTSP/RTP (and MJPEG over HTTP) in, H.264/H.265/MJPEG decode, scale and pad,
# raw RGBA out to SlicerCam. No other formats, codecs or system libraries, which keeps it small (a few MB),
# LGPL-only and with little attack surface. (Adapted from MakerMon's build.)
#
#   scripts/build-ffmpeg.sh aarch64-apple-darwin      # on a Mac
#   scripts/build-ffmpeg.sh x86_64-pc-windows-msvc    # on Linux, cross-compiled with mingw-w64 (apt install mingw-w64 nasm)
set -euo pipefail
target=${1:?usage: build-ffmpeg.sh <rust target triple>}
root=$(cd "$(dirname "$0")/.." && pwd)
source "$root/scripts/ffmpeg.env"

ext=""; [[ $target == *windows* ]] && ext=".exe"
out="$root/binaries/ffmpeg-$target$ext"
stamp="$out.version"
if [[ -f $out && "$(cat "$stamp" 2>/dev/null)" == "$FFMPEG_VERSION" ]]; then
  echo "ffmpeg $FFMPEG_VERSION for $target already built"; exit 0
fi

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cd "$work"
curl -fsSL -o ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
sum=$( (command -v sha256sum >/dev/null && sha256sum ffmpeg.tar.xz || shasum -a 256 ffmpeg.tar.xz) | cut -d' ' -f1)
if [[ $sum != "$FFMPEG_SHA256" ]]; then echo "ffmpeg source checksum mismatch: got $sum" >&2; exit 1; fi
tar xf ffmpeg.tar.xz && cd "ffmpeg-$FFMPEG_VERSION"

# What src/camera.rs asks of it: -rtsp_transport tcp -i <url> -vf scale,pad,fps -f rawvideo -pix_fmt rgba -
args=(
  --disable-everything --disable-autodetect --disable-doc --disable-debug --disable-ffplay --disable-ffprobe
  --disable-shared --enable-static --enable-network
  --enable-protocol=tcp,udp,rtp,http,pipe
  --enable-demuxer=rtsp,rtp,sdp,mjpeg,mpjpeg
  --enable-decoder=h264,hevc,mjpeg
  --enable-parser=h264,hevc,mjpeg
  --enable-encoder=rawvideo --enable-muxer=rawvideo
  --enable-filter=fps,scale,pad,format,null
)
case $target in
  aarch64-apple-darwin) args+=(--arch=arm64 --cc=clang --extra-cflags=-mmacosx-version-min=11.0 --extra-ldflags=-mmacosx-version-min=11.0) ;;
  x86_64-apple-darwin) args+=(--arch=x86_64 --cc=clang --extra-cflags=-mmacosx-version-min=10.13 --extra-ldflags=-mmacosx-version-min=10.13) ;;
  x86_64-pc-windows-msvc) args+=(--enable-cross-compile --target-os=mingw32 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32- --extra-ldflags=-static) ;;
  x86_64-unknown-linux-gnu) ;;
  *) echo "unsupported target $target" >&2; exit 1 ;;
esac
# e.g. FFMPEG_EXTRA_CONFIGURE=--disable-x86asm when nasm isn't installed (slower decoding)
# (unquoted on purpose: split into words; safe with macOS's bash 3.2 when empty, unlike an empty array under set -u)
# shellcheck disable=SC2206
args+=(${FFMPEG_EXTRA_CONFIGURE:-})
./configure "${args[@]}"
# Plain make: with everything else disabled it builds just ffmpeg (ffmpeg.exe when cross-compiling for Windows).
make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || sysctl -n hw.ncpu)"
mkdir -p "$(dirname "$out")"
cp "ffmpeg$ext" "$out"
case $target in
  *windows*) x86_64-w64-mingw32-strip "$out" ;;
  *) strip "$out" ;;
esac
echo "$FFMPEG_VERSION" > "$stamp"
ls -la "$out"
