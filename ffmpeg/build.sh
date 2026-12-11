#!/usr/bin/env bash
# Builds the small FFmpeg (`ffmpeg` + `ffprobe`) that osmium carries inside its binary (crates/osm-assets/build.rs embeds whatever is in
# target/ffmpeg/<rust target>/, and the game writes it out next to itself on first use). Only what osmium runs FFmpeg for is in it:
# decoders for beatmap videos (avi / flv / mp4 / m4v / mpg / wmv), and video export (x264, NVENC, AMF, AAC).
#
#   ffmpeg/build.sh [x86_64-unknown-linux-gnu | x86_64-pc-windows-gnu]   (default: this machine's target)
#
# Needs a C compiler, make, curl, git (Windows: mingw-w64 gcc + winpthreads-static, as for `cargo osmium-win`). nasm is built here when
# it isn't installed. The result is GPL (x264): target/ffmpeg/<target>/README.txt says where its sources come from.
set -euo pipefail

TARGET=${1:-$(rustc -vV | sed -n 's/^host: //p')}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$ROOT/target/ffmpeg-build/$TARGET
OUT=$ROOT/target/ffmpeg/$TARGET
JOBS=$(nproc 2>/dev/null || echo 4)

FFMPEG=9.1
X264=b35605ace3ddf7c1a5d67a2eb553f034aef41d55 # x264's stable branch, 2025-06-08
NVHDR=12.1.14.0 # NVENC API 12.1: NVIDIA drivers 530 and newer
AMF=1.5.3
NASM=3.01

case $TARGET in
    x86_64-unknown-linux-gnu) CROSS=(); EXE= ;;
    x86_64-pc-windows-gnu) CROSS=(--target-os=mingw32 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32- --extra-ldflags=-static); EXE=.exe ;;
    *) echo "ffmpeg/build.sh: no recipe for $TARGET" >&2; exit 1 ;;
esac

mkdir -p "$WORK/src" "$WORK/prefix/include" "$WORK/prefix/lib/pkgconfig"
P=$WORK/prefix
cd "$WORK/src"

# fetch <url> <sha256>: each archive is checked against its pinned hash
fetch() {
    local f=${1##*/}
    [ -f "$f" ] || { curl -fL --retry 3 -o "$f.part" "$1" && mv "$f.part" "$f"; }
    echo "$2  $f" | sha256sum -c --quiet || { rm -f "$f"; echo "ffmpeg/build.sh: $f doesn't match its hash" >&2; exit 1; }
}
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz" 1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
fetch "https://github.com/FFmpeg/nv-codec-headers/releases/download/n$NVHDR/nv-codec-headers-$NVHDR.tar.gz" 62b30ab37e4e9be0d0c5b37b8fee4b094e38e570984d56e1135a6b6c2c164c9f
fetch "https://github.com/GPUOpen-LibrariesAndSDKs/AMF/releases/download/v$AMF/AMF-headers-v$AMF.tar.gz" 0f521ad98041f8001147cded4a660127f18b1c27a801a5cd691bda1fa48381be
# (code.videolan.org's archive downloads sit behind a bot check: x264 comes by git, pinned to its commit)
if [ ! -d x264 ]; then
    git init -q x264.part && git -C x264.part fetch -q --depth 1 https://code.videolan.org/videolan/x264.git $X264 && git -C x264.part checkout -q FETCH_HEAD
    mv x264.part x264
fi
[ "$(git -C x264 rev-parse HEAD)" = $X264 ]

if ! command -v nasm >/dev/null; then
    if [ ! -x "$WORK/nasm/bin/nasm" ]; then
        fetch "https://www.nasm.us/pub/nasm/releasebuilds/$NASM/nasm-$NASM.tar.xz" b7324cbe86e767b65f26f467ed8b12ad80e124e3ccb89076855c98e43a9eddd4
        rm -rf "nasm-$NASM" && tar -xJf "nasm-$NASM.tar.xz"
        (cd "nasm-$NASM" && ./configure -q --prefix="$WORK/nasm" && make -s -j"$JOBS" nasm && mkdir -p "$WORK/nasm/bin" && cp nasm "$WORK/nasm/bin/")
    fi
    export PATH=$WORK/nasm/bin:$PATH
fi

# headers only: FFmpeg loads the NVIDIA / AMD driver libraries at run time, so the binary runs without either
rm -rf "nv-codec-headers-$NVHDR" && tar -xzf "nv-codec-headers-$NVHDR.tar.gz"
make -s -C "nv-codec-headers-$NVHDR" PREFIX="$P" install
rm -rf amf && mkdir amf && tar -xzf "AMF-headers-v$AMF.tar.gz" -C amf --strip-components=1 && rm -rf "$P/include/AMF" && cp -r amf/AMF "$P/include/"

# (8-bit 4:2:0 only: all osmium encodes)
if [ ! -f "$P/lib/libx264.a" ]; then
    xhost=(); [ -n "$EXE" ] && xhost=(--host=x86_64-w64-mingw32 --cross-prefix=x86_64-w64-mingw32-)
    (cd x264 && ./configure --prefix="$P" --enable-static --disable-cli --enable-pic --bit-depth=8 --chroma-format=420 --disable-opencl --disable-lavf --disable-swscale \
        --disable-ffms --disable-gpac --disable-lsmash "${xhost[@]}" && make -s -j"$JOBS" && make -s install)
fi

rm -rf "ffmpeg-$FFMPEG" && tar -xJf "ffmpeg-$FFMPEG.tar.xz"
cd "ffmpeg-$FFMPEG"
# nothing found on the build machine gets in (--disable-autodetect): the binary needs only the C runtime (glibc on Linux; on
# Windows it is linked statically)
PKG_CONFIG_PATH=$P/lib/pkgconfig PKG_CONFIG_LIBDIR=$P/lib/pkgconfig ./configure --prefix="$P" "${CROSS[@]}" \
    --pkg-config=pkg-config --pkg-config-flags=--static --extra-cflags="-I$P/include" --extra-ldflags="-L$P/lib" \
    --enable-gpl --enable-static --disable-shared --disable-doc --disable-ffplay --disable-network --disable-autodetect --disable-debug \
    --disable-everything \
    --enable-libx264 --enable-ffnvcodec --enable-nvenc --enable-amf \
    --enable-protocol=file,pipe,fd \
    --enable-demuxer=avi,flv,live_flv,mov,matroska,mpegps,mpegts,mpegvideo,m4v,h264,hevc,asf,ogg,rawvideo,pcm_f32le,pcm_s16le,wav,mp3,aac,flac \
    --enable-decoder=h264,hevc,mpeg4,msmpeg4v1,msmpeg4v2,msmpeg4v3,h263,h263i,h263p,flv,vp6,vp6a,vp6f,vp8,vp9,mpeg1video,mpeg2video,wmv1,wmv2,wmv3,vc1,mjpeg,theora,rawvideo,wrapped_avframe \
    --enable-decoder=pcm_f32le,pcm_s16le,mp3float,mp3,vorbis,aac,flac \
    --enable-encoder=libx264,h264_nvenc,h264_amf,aac,rawvideo,wrapped_avframe,pcm_s16le,pcm_f32le \
    --enable-muxer=mp4,mov,matroska,webm,avi,null,rawvideo,pcm_f32le,wav \
    --enable-parsers --enable-bsfs \
    --enable-indev=lavfi \
    --enable-filter=scale,format,null,anull,aresample,aformat,amix,color,trim,atrim,setpts,asetpts,fps,copy,acopy,nullsink,anullsink,split,asplit,apad
make -s -j"$JOBS"

mkdir -p "$OUT"
for b in ffmpeg ffprobe; do
    if [ -n "$EXE" ]; then x86_64-w64-mingw32-strip -o "$OUT/$b$EXE" "$b$EXE"; else strip -o "$OUT/$b" "$b"; fi
done
cat > "$OUT/README.txt" <<EOF
FFmpeg $FFMPEG with x264 ($X264), built for osmium by ffmpeg/build.sh. Licensed under the GNU GPL version 2 or later (COPYING.GPLv2).
Sources: https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz
         https://code.videolan.org/videolan/x264 (commit $X264)
         https://github.com/FFmpeg/nv-codec-headers (n$NVHDR), https://github.com/GPUOpen-LibrariesAndSDKs/AMF (v$AMF, headers)
Configuration: see ffmpeg/build.sh in osmium.
EOF
cp COPYING.GPLv2 "$OUT/"
ls -la "$OUT"
