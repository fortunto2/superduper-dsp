#!/bin/bash
# Build VST3 + AUv2 wrappers around the Rust CLAP plugins.
#
# Prerequisites: cargo, cmake ≥ 3.21, the .clap bundles already built
# (run ./scripts/build_release.sh or ./scripts/build_all_bundles.sh first).
#
# Usage:
#   ./scripts/build_wrappers.sh              # configure + build
#   ./scripts/build_wrappers.sh --install    # also copy to ~/Library/Audio/Plug-Ins
#   ./scripts/build_wrappers.sh --clean      # nuke build/ and rebuild from scratch

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

BUILD_DIR="${ROOT}/build-wrappers"
INSTALL_LOCAL=OFF
CLEAN=0

for arg in "$@"; do
    case "$arg" in
        --install) INSTALL_LOCAL=ON ;;
        --clean)   CLEAN=1 ;;
        -h|--help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *) echo "unknown arg: $arg" >&2 ; exit 1 ;;
    esac
done

if [ "$CLEAN" = "1" ] && [ -d "$BUILD_DIR" ]; then
    echo "==> wiping ${BUILD_DIR}"
    rm -rf "$BUILD_DIR"
fi

# Refresh the submodule pointer first (in case the user just cloned).
if [ ! -f "${ROOT}/tools/clap-wrapper/CMakeLists.txt" ]; then
    echo "==> initialising clap-wrapper submodule"
    git -C "$ROOT" submodule update --init --recursive tools/clap-wrapper
fi

# Apply local clap-wrapper patches (macOS 26 SDK compatibility, VST3 SDK
# pin to 3.7.6, AudioUnitSDK to 1.4.0). Idempotent — we re-apply only
# if `git apply --check` says the patch hasn't landed yet.
PATCH_DIR="${ROOT}/tools/clap-wrapper-patches"
if [ -d "$PATCH_DIR" ]; then
    for patch in "$PATCH_DIR"/*.patch; do
        [ -f "$patch" ] || continue
        if (cd "$ROOT/tools/clap-wrapper" && git apply --check "$patch") 2>/dev/null; then
            echo "==> applying $(basename "$patch")"
            (cd "$ROOT/tools/clap-wrapper" && git apply "$patch")
        else
            echo "==> $(basename "$patch") already applied (skipping)"
        fi
    done
fi

echo "==> configuring CMake in ${BUILD_DIR}"
# `-Wno-unknown-warning-option` is needed because the clap-wrapper
# patches add `-Wno-error=perf-constraint-implies-noexcept` and
# `-Wno-error=gnu-statement-expression-from-macro-expansion` which
# only exist on Apple Clang 20+ (macOS 26 SDK). On the GitHub
# `macos-14` runner the bundled clang is older and rejects unknown
# flags by default — this turns that into a silent warning so the
# patch works the same on both old and new Apple Clang.
cmake -B "$BUILD_DIR" -S "$ROOT" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCLAP_WRAPPER_DOWNLOAD_DEPENDENCIES=ON \
    -DSDSP_WRAPPERS_INSTALL_LOCAL="$INSTALL_LOCAL" \
    -DCMAKE_CXX_FLAGS="-Wno-unknown-warning-option" \
    -DCMAKE_C_FLAGS="-Wno-unknown-warning-option"

echo "==> building wrappers"
# A bare `--parallel` is `make -j` with no limit: 210 clang processes and 15 GB at
# once on a laptop, hours of swap on a 3-core 7 GB release runner. One job per core.
JOBS="${SDSP_WRAPPER_JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || nproc)}"
cmake --build "$BUILD_DIR" --config Release --parallel "$JOBS"

echo
echo "==> built wrappers:"
find "$BUILD_DIR" -maxdepth 4 \( -name "*.vst3" -o -name "*.component" \) -type d 2>/dev/null | sort

if [ "$INSTALL_LOCAL" = "ON" ]; then
    # The linker signs only the binary; Ableton Live's scanner then refuses the
    # bundle ("code has no resources but signature indicates they must be
    # present") and lists the plugin nowhere. Seal each installed bundle, as the
    # release workflow does.
    for b in ~/Library/Audio/Plug-Ins/VST3/SuperDuper*.vst3 ~/Library/Audio/Plug-Ins/Components/SuperDuper*.component; do
        [ -d "$b" ] && codesign --force --sign - --deep "$b"
    done
    echo
    echo "==> installed copies:"
    find ~/Library/Audio/Plug-Ins/VST3 ~/Library/Audio/Plug-Ins/Components \
        -maxdepth 1 -name "SuperDuper*" 2>/dev/null | sort
fi
