#!/usr/bin/env bash
# macos-deps.sh: rebuilds the macOS codec archives that are committed under src/os/third_party (the Windows ones sit
# beside them; src/os/third_party/MACOS-ARCHIVES.md records what is committed). A normal build never runs this:
# src/os/build.rs links the committed archives. Run it on an Apple-silicon Mac to reproduce or update them.
#
#   macos-deps.sh codecs [<dir>]      static arm64 opus, libvpx (VP8/VP9 decoders only) and dav1d, at the versions of
#                                     linux-deps.sh, for macOS 12.0 and later, into <dir>/{opus,vpx,dav1d}/macos-arm64/
#                                     (default <dir>: src/os/third_party). Prints each archive's size, SHA-256 and
#                                     minimum macOS.
#
# Build-time needs: Xcode's command-line tools (clang, make, libtool, otool), curl, git, meson and ninja (dav1d).
# Nothing of Homebrew is linked into the archives.
set -euo pipefail

OPUS=1.5.2      # the versions of scripts/build/linux-deps.sh and of the Windows archives
VPX=v1.14.0
DAV1D=1.5.1
MINOS=12.0      # docs/DECISIONS.md §11 D3
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
JOBS=$(sysctl -n hw.ncpu)

codecs() {
    local dest prefix work name dir
    dest=${1:-$ROOT/src/os/third_party}
    [ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo "macos-deps.sh: needs an arm64 Mac"; exit 1; }
    for tool in clang make curl git meson ninja otool lipo shasum; do
        command -v "$tool" > /dev/null || { echo "macos-deps.sh: $tool is not on PATH"; exit 1; }
    done
    # a fixed folder: libvpx keeps its configure line (with --prefix) in vpx_config.c, so the path is in the archive
    work=/tmp/nxrs-macos-codecs
    prefix=$work/prefix
    rm -rf "$work"
    mkdir -p "$prefix"
    # every object for macOS 12.0; archives without timestamps, so a rebuild of the same sources is comparable
    export MACOSX_DEPLOYMENT_TARGET=$MINOS
    export ZERO_AR_DATE=1
    export CC=clang
    export CFLAGS="-arch arm64 -mmacosx-version-min=$MINOS"
    cd "$work"
    curl -fsSL "https://downloads.xiph.org/releases/opus/opus-$OPUS.tar.gz" | tar -xz
    (cd "opus-$OPUS" && ./configure --prefix="$prefix" --libdir="$prefix/lib" --enable-static --disable-shared \
        --with-pic --disable-doc --disable-extra-programs && make -j"$JOBS" && make install)
    git clone -q --depth 1 --branch "$VPX" https://chromium.googlesource.com/webm/libvpx
    # darwin21 is macOS 12
    (cd libvpx && ./configure --target=arm64-darwin21-gcc --prefix="$prefix" --libdir="$prefix/lib" --enable-static \
        --disable-shared --enable-pic --disable-vp8-encoder --disable-vp9-encoder --disable-examples --disable-tools \
        --disable-docs --disable-unit-tests && make -j"$JOBS" && make install)
    curl -fsSL "https://code.videolan.org/videolan/dav1d/-/archive/$DAV1D/dav1d-$DAV1D.tar.gz" | tar -xz
    (cd "dav1d-$DAV1D" && meson setup build --prefix="$prefix" --libdir=lib --buildtype=release \
        --default-library=static -Db_staticpic=true -Denable_tools=false -Denable_tests=false \
        && ninja -C build install)
    clang --version | head -1
    for name in opus vpx dav1d; do
        test -s "$prefix/lib/lib$name.a" || { echo "missing $prefix/lib/lib$name.a"; exit 1; }
        dir=$dest/$name/macos-arm64
        mkdir -p "$dir"
        cp "$prefix/lib/lib$name.a" "$dir/lib$name.a"
        echo "$name: $(stat -f %z "$dir/lib$name.a") bytes, sha256 $(shasum -a 256 "$dir/lib$name.a" | cut -d' ' -f1)"
        echo "  architectures: $(lipo -archs "$dir/lib$name.a"); minimum macOS of its objects: $(otool -l \
            "$dir/lib$name.a" | awk '$1 == "minos" { print $2 }' | sort | uniq -c | tr -s ' \n' ' ')(objects, version)"
    done
    cd /
    rm -rf "$work"
}

case "${1:-}" in
    codecs) codecs "${2:-}" ;;
    *) sed -n '2,13p' "$0"; exit 2 ;;
esac
