#!/usr/bin/env bash
# macOS launcher release: the signed `nxrs.app` bundle beside `nxrs-engine/`.
#
# Mirrors scripts/build/build.ps1 (the Windows release builder). The launcher is its own workspace
# (src/launcher, building into the repository's target/ via its .cargo/config.toml); the engine
# workspace (nxrs-build, nxfront/nxrt libraries, tools/dmsh_xlate, tools/spirv-val) is a separate
# wave and is assembled into dist/nxrs/nxrs-engine best-effort, so the bundle is complete the moment
# those artifacts land without this script changing.
#
# Layout (dist/nxrs, which the launcher's release_dir() discovers as "the folder holding nxrs.app"):
#   nxrs.app/Contents/MacOS/nxrs   the launcher (ad-hoc signed; no Developer ID)
#   nxrs.app/Contents/Info.plist   CFBundleIdentifier com.chriscoletech.nxrs, floor 14.4
#   nxrs-engine/                   nxrs-build, engine.json, the static libs, tools/ (when built)
#
# Usage:
#   scripts/build/build_macos.sh              # build, assemble dist/nxrs, sign, verify
#   scripts/build/build_macos.sh --run        # also open dist/nxrs/nxrs.app
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
launcher="$root/src/launcher"
target="$root/target"
release="$target/release"
dist="$root/dist/nxrs"
app="$dist/nxrs.app"

echo "building the launcher (its own workspace, into $target)"
(cd "$launcher" && cargo build --release --locked)

echo "assembling $app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$release/nxrs" "$app/Contents/MacOS/nxrs"
cp "$launcher/assets/Info.plist" "$app/Contents/Info.plist"

# nxrs-engine beside the app: what a self-contained release ships (the engine wave builds it). Every
# artifact is copied when present and named when not, so a partial engine is unmistakable, never silent.
engine="$dist/nxrs-engine"
mkdir -p "$engine/tools"
missing=()
for lib in libnxfront.a libnxfront3ds.a libnxrt.a; do
    if [[ -f "$release/$lib" ]]; then cp "$release/$lib" "$engine/"; else missing+=("$release/$lib"); fi
done
if [[ -f "$release/nxrs-build" ]]; then cp "$release/nxrs-build" "$engine/"; else
    missing+=("$release/nxrs-build")
fi
for tool in dmsh_xlate spirv-val; do
    if [[ -f "$root/build/tools/$tool/$tool" ]]; then
        cp "$root/build/tools/$tool/$tool" "$engine/tools/"
    else
        missing+=("build/tools/$tool/$tool")
    fi
done
if ((${#missing[@]})); then
    echo "note: the engine bundle is not fully built yet; these were not copied:"
    printf '  - %s\n' "${missing[@]}"
else
    echo "nxrs-engine assembled from target/release and build/tools"
fi

echo "ad-hoc signing ${app}"
codesign --force --deep --sign - "$app"
codesign -dv "$app"
codesign -v "$app"

echo "dist/nxrs ready: $app [+ nxrs-engine]"
if [[ "${1:-}" == "--run" ]]; then open "$app"; fi
