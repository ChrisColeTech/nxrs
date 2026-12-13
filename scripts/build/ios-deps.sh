#!/usr/bin/env bash
# ios-deps.sh: rebuilds the iOS archives that are committed under src/os/third_party and src/graphics/third_party
# (docs/47 P3, P4; src/os/third_party/IOS-ARCHIVES.md records what is committed). A normal build never runs this:
# the build scripts link the committed archives. Run it on an Apple-silicon Mac with Xcode's iOS platform.
#
#   ios-deps.sh codecs [<dir>]     static arm64 opus, libvpx (VP8/VP9 decoders only) and dav1d, at the versions of
#                                  macos-deps.sh, for iOS 17.0 and later: a device build into
#                                  <dir>/{opus,vpx,dav1d}/ios-arm64/ and a simulator build into .../ios-arm64-sim/
#                                  (default <dir>: src/os/third_party). Compiled for the oldest supported chip
#                                  (-mcpu=apple-m1): dav1d runs every CPU feature its compile target promises.
#   ios-deps.sh moltenvk [<dir>]   MoltenVK's static library from Khronos's release, checked against the SHA-256
#                                  below: the device slice and the simulator's arm64 slice, into
#                                  <dir>/moltenvk/{ios-arm64,ios-arm64-sim}/ (default <dir>: src/graphics/third_party),
#                                  with its licence.
#
# Build-time needs: Xcode with the iOS platform (xcrun, clang, lipo, otool), make, curl, git, meson and ninja (dav1d).
set -euo pipefail

OPUS=1.5.2      # the versions of scripts/build/macos-deps.sh
VPX=v1.14.0
DAV1D=1.5.1
MINOS=17.0      # docs/47 P6
CPU=apple-m1    # the oldest supported chip (an M1 iPad; iPhones from the A17 Pro)
MOLTENVK=1.4.2  # the version the macOS port was measured on (docs/43 R1)
MOLTENVK_IOS_SHA=b5d947b1660e6e9fed40b9cd2387e160aaab9e80b775c0cef7e14059405178c1   # MoltenVK-ios.tar
MOLTENVK_ALL_SHA=562a15a29bc358446a56a4091c5f7e08f604184187c1d34f712148b61ef17276   # MoltenVK-all.tar
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
JOBS=$(sysctl -n hw.ncpu)

need() {
    [ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo "ios-deps.sh: needs an arm64 Mac"; exit 1; }
    for tool in "$@"; do
        command -v "$tool" > /dev/null || { echo "ios-deps.sh: $tool is not on PATH"; exit 1; }
    done
}

# what an archive is: bytes, SHA-256, and the platform and minimum iOS of its objects (2 = iOS, 7 = simulator)
describe() {
    echo "$1: $(stat -f %z "$1") bytes, sha256 $(shasum -a 256 "$1" | cut -d' ' -f1)"
    echo "  architectures: $(lipo -archs "$1"); objects by platform and minimum iOS: $(otool -l "$1" \
        | awk '$1 == "platform" { p = $2 } $1 == "minos" { print "platform " p " minos " $2 }' | sort | uniq -c \
        | tr -s ' \n' ' ')"
}

# one build of the three codecs: <folder name> <sdk> <clang target>
codecs_for() {
    local folder=$1 sdk=$2 target=$3 dest=$4 work prefix sysroot name dir
    # a fixed folder: libvpx keeps its configure line (with --prefix) in vpx_config.c, so the path is in the archive
    work=/tmp/nxrs-ios-codecs/$folder
    prefix=$work/prefix
    rm -rf "$work"
    mkdir -p "$prefix"
    sysroot=$(xcrun --sdk "$sdk" --show-sdk-path)
    # archives without timestamps, so a rebuild of the same sources is comparable; no macOS deployment target in
    # the environment (clang would take it over the -target's)
    unset MACOSX_DEPLOYMENT_TARGET
    export ZERO_AR_DATE=1
    export CC="$(xcrun --sdk "$sdk" --find clang)"
    export CFLAGS="-target $target -isysroot $sysroot -mcpu=$CPU -O2"
    export LDFLAGS="-target $target -isysroot $sysroot"
    cd "$work"
    curl -fsSL "https://downloads.xiph.org/releases/opus/opus-$OPUS.tar.gz" | tar -xz
    (cd "opus-$OPUS" && ./configure --host=aarch64-apple-darwin --prefix="$prefix" --libdir="$prefix/lib" \
        --enable-static --disable-shared --with-pic --disable-doc --disable-extra-programs \
        && make -j"$JOBS" && make install)
    git clone -q --depth 1 --branch "$VPX" https://chromium.googlesource.com/webm/libvpx
    # libvpx's arm64-darwin21 target (the macOS archives') gives the arm64 NEON code and the Mach-O assembler
    # syntax; the platform is the compiler's -target, passed again as extra flags (every object comes out as
    # platform iOS or simulator, checked by describe)
    (cd libvpx && ./configure --target=arm64-darwin21-gcc --prefix="$prefix" --libdir="$prefix/lib" \
        --enable-static --disable-shared --enable-pic --disable-vp8-encoder --disable-vp9-encoder \
        --disable-examples --disable-tools --disable-docs --disable-unit-tests --disable-runtime-cpu-detect \
        --extra-cflags="$CFLAGS" && make -j"$JOBS" && make install)
    curl -fsSL "https://code.videolan.org/videolan/dav1d/-/archive/$DAV1D/dav1d-$DAV1D.tar.gz" | tar -xz
    cat > "$work/cross.ini" <<EOF
[binaries]
c = '$CC'
ar = '$(xcrun --sdk "$sdk" --find ar)'
strip = '$(xcrun --sdk "$sdk" --find strip)'
[built-in options]
c_args = ['-target', '$target', '-isysroot', '$sysroot', '-mcpu=$CPU']
c_link_args = ['-target', '$target', '-isysroot', '$sysroot']
[host_machine]
system = 'darwin'
subsystem = 'ios'
cpu_family = 'aarch64'
cpu = 'aarch64'
endian = 'little'
EOF
    (cd "dav1d-$DAV1D" && env -u CC -u CFLAGS -u LDFLAGS meson setup build --cross-file "$work/cross.ini" \
        --prefix="$prefix" --libdir=lib --buildtype=release --default-library=static -Db_staticpic=true \
        -Denable_tools=false -Denable_tests=false && ninja -C build install)
    for name in opus vpx dav1d; do
        test -s "$prefix/lib/lib$name.a" || { echo "missing $prefix/lib/lib$name.a"; exit 1; }
        dir=$dest/$name/$folder
        mkdir -p "$dir"
        cp "$prefix/lib/lib$name.a" "$dir/lib$name.a"
        describe "$dir/lib$name.a"
    done
    cd /
    rm -rf "$work"
}

codecs() {
    local dest=${1:-$ROOT/src/os/third_party}
    need xcrun make curl git meson ninja otool lipo shasum
    "$(xcrun --sdk iphoneos --find clang)" --version | head -1
    codecs_for ios-arm64 iphoneos "arm64-apple-ios$MINOS" "$dest"
    codecs_for ios-arm64-sim iphonesimulator "arm64-apple-ios$MINOS-simulator" "$dest"
}

moltenvk() {
    local dest=${1:-$ROOT/src/graphics/third_party} work base static
    need curl tar lipo otool shasum
    work=/tmp/nxrs-ios-moltenvk
    rm -rf "$work"
    mkdir -p "$work"
    cd "$work"
    base=https://github.com/KhronosGroup/MoltenVK/releases/download/v$MOLTENVK
    # the device slice is in MoltenVK-ios.tar; the simulator's only in MoltenVK-all.tar
    curl -fsSL -o ios.tar "$base/MoltenVK-ios.tar"
    curl -fsSL -o all.tar "$base/MoltenVK-all.tar"
    echo "$MOLTENVK_IOS_SHA  ios.tar" | shasum -a 256 -c -
    echo "$MOLTENVK_ALL_SHA  all.tar" | shasum -a 256 -c -
    static=MoltenVK/MoltenVK/static/MoltenVK.xcframework
    tar -xf ios.tar "$static/ios-arm64/libMoltenVK.a" MoltenVK/LICENSE
    tar -xf all.tar "$static/ios-arm64_x86_64-simulator/libMoltenVK.a"
    mkdir -p "$dest/moltenvk/ios-arm64" "$dest/moltenvk/ios-arm64-sim"
    cp "$static/ios-arm64/libMoltenVK.a" "$dest/moltenvk/ios-arm64/libMoltenVK.a"
    # rustc bundles a thin archive into the engine's library; the simulator slice ships fat (x86_64 + arm64)
    lipo -thin arm64 "$static/ios-arm64_x86_64-simulator/libMoltenVK.a" \
        -output "$dest/moltenvk/ios-arm64-sim/libMoltenVK.a"
    cp MoltenVK/LICENSE "$ROOT/LICENSES/MoltenVK.txt"
    describe "$dest/moltenvk/ios-arm64/libMoltenVK.a"
    describe "$dest/moltenvk/ios-arm64-sim/libMoltenVK.a"
    cd /
    rm -rf "$work"
}

case "${1:-}" in
    codecs) codecs "${2:-}" ;;
    moltenvk) moltenvk "${2:-}" ;;
    *) sed -n '2,16p' "$0"; exit 2 ;;
esac
