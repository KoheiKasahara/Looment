#!/bin/sh
# BGM suite: the P0-B configuration plus local music decoding and aac_mf.
# Run from the root of the authenticated FFmpeg 9.1 source tree with w64devkit.
set -eu

# Keep the P0-B timestamp so the build stays reproducible from the same inputs.
export SOURCE_DATE_EPOCH=1795418968

sh ./configure \
    --target-os=mingw32 --arch=x86_64 --cc=gcc \
    --disable-autodetect --disable-network --disable-everything \
    --disable-gpl --disable-nonfree --disable-version3 \
    --enable-shared --disable-static --disable-debug --disable-doc \
    --disable-x86asm --disable-ffplay --disable-avdevice \
    --enable-mediafoundation --enable-d3d11va \
    --enable-protocol=file \
    --enable-demuxer=image2,mov,mp3,flac,wav,pcm_s16le \
    --enable-muxer=mp4,null,image2,pcm_s16le \
    --enable-decoder=ppm,h264,aac,alac,mp3float,flac,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_u8 \
    --enable-encoder=h264_mf,aac_mf,wrapped_avframe,ppm,pcm_s16le \
    --enable-filter=fps,scale,format,aresample,afade,apad

# The build-time DLL aliases only need copies on Windows. This avoids requiring
# Developer Mode or administrator rights for symlink creation.
make -j4 V=1 'LN_S=cp -f'
