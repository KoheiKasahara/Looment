#!/bin/sh
# Run from the root of the authenticated FFmpeg 9.1 source tree with w64devkit.
set -eu

# GNU ld uses the original P0-B PE timestamp for the two executable images.
export SOURCE_DATE_EPOCH=1795418968

sh ./configure \
    --target-os=mingw32 --arch=x86_64 --cc=gcc \
    --disable-autodetect --disable-network --disable-everything \
    --disable-gpl --disable-nonfree --disable-version3 \
    --enable-shared --disable-static --disable-debug --disable-doc \
    --disable-x86asm --disable-ffplay --disable-avdevice \
    --enable-mediafoundation --enable-d3d11va \
    --enable-protocol=file \
    --enable-demuxer=image2,mov --enable-muxer=mp4,null,image2 \
    --enable-decoder=ppm,h264 --enable-encoder=h264_mf,wrapped_avframe,ppm \
    --enable-filter=fps,scale,format

# The build-time DLL aliases only need copies on Windows. This avoids requiring
# Developer Mode or administrator rights for symlink creation.
make -j4 V=1 'LN_S=cp -f'
