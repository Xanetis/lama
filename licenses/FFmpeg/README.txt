FFmpeg in Lama
==============

Lama plays music with the FFmpeg libraries (https://ffmpeg.org), Copyright
the FFmpeg developers, licensed under the GNU Lesser General Public License,
version 3 or later: LGPL-3.0.txt, which supplements the GNU General Public
License in GPL-3.0.txt.

The libraries are the separate files next to lama.exe:
  avcodec-62.dll, avformat-62.dll, avutil-60.dll, swresample-6.dll

They are unmodified files of an LGPL build by BtbN:
  version:        n8.1.4-43-gfc652537fd-20261220
  package:        ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip
  from:           https://github.com/BtbN/FFmpeg-Builds/releases

Source code
-----------
  FFmpeg:         https://github.com/FFmpeg/FFmpeg/tree/fc652537fd
  build scripts, which name the sources of the libraries built in:
                  https://github.com/BtbN/FFmpeg-Builds
  Copies of both are attached to the releases of Lama:
                  https://github.com/Xanetis/lama/releases

Using your own build
--------------------
Close Lama and replace the DLLs with those of any shared FFmpeg 8.1 build
with the same file names. Lama does not check where they come from. You may
also reverse engineer Lama to debug such changes.

Configuration of this build
---------------------------
The options "--enable-lib..." name the other libraries built in, each under
its own license: the full texts are in libraries.txt.

  --prefix=/ffbuild/prefix
  --pkg-config-flags=--static
  --pkg-config=pkg-config
  --cross-prefix=x86_64-w64-mingw32-
  --arch=x86_64
  --target-os=mingw32
  --enable-version3
  --disable-debug
  --enable-shared
  --disable-static
  --disable-w32threads
  --enable-pthreads
  --enable-iconv
  --enable-zlib
  --enable-libxml2
  --enable-libvmaf
  --enable-fontconfig
  --enable-libharfbuzz
  --enable-libfreetype
  --enable-libfribidi
  --enable-lcms2
  --enable-vulkan
  --enable-libshaderc
  --enable-libdav1d
  --enable-libvorbis
  --enable-librav1e
  --enable-librsvg
  --disable-libxcb
  --disable-xlib
  --disable-libpulse
  --enable-gmp
  --enable-lzma
  --enable-liblcevc-dec
  --enable-opencl
  --enable-amf
  --enable-libaom
  --disable-avisynth
  --enable-chromaprint
  --disable-libdavs2
  --disable-libdvdread
  --disable-libdvdnav
  --disable-libfdk-aac
  --enable-ffnvcodec
  --enable-cuda-llvm
  --disable-frei0r
  --enable-libgme
  --enable-libkvazaar
  --enable-libaribb24
  --enable-libaribcaption
  --enable-libass
  --enable-libbluray
  --enable-libjxl
  --enable-libmp3lame
  --enable-libopus
  --enable-libplacebo
  --enable-librist
  --enable-libssh
  --enable-libtheora
  --enable-libvpx
  --enable-libwebp
  --enable-libzmq
  --enable-lv2
  --enable-libvpl
  --enable-openal
  --enable-liboapv
  --enable-libopencore-amrnb
  --enable-libopencore-amrwb
  --enable-libopenh264
  --enable-libopenjpeg
  --enable-libopenmpt
  --disable-librubberband
  --enable-schannel
  --enable-sdl2
  --enable-libsnappy
  --enable-libsoxr
  --enable-libsrt
  --enable-libsvtav1
  --enable-libtwolame
  --enable-libuavs3d
  --disable-libdrm
  --enable-vaapi
  --enable-vapoursynth
  --disable-libvidstab
  --enable-libvvenc
  --disable-whisper
  --disable-libx264
  --disable-libx265
  --disable-libxavs2
  --disable-libxvid
  --enable-libzimg
  --disable-libzvbi
  --extra-cflags=-DLIBTWOLAME_STATIC
  --extra-cxxflags=
  --extra-libs=-lgomp
  --extra-ldflags=-pthread
  --extra-ldexeflags=
  --cc=x86_64-w64-mingw32-gcc
  --cxx=x86_64-w64-mingw32-g++
  --ar=x86_64-w64-mingw32-gcc-ar
  --ranlib=x86_64-w64-mingw32-gcc-ranlib
  --nm=x86_64-w64-mingw32-gcc-nm
  --extra-version=20261220
