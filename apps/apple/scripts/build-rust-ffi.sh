#!/usr/bin/env bash
# build-rust-ffi.sh — Xcode Pre-Build phase: builds libfloor_burst.a for macOS / visionOS / visionOS Simulator
set -euo pipefail

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APPLE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$APPLE_DIR/../.." && pwd)"

if [ ! -d "$APPLE_DIR/FloorBurst/Assets.xcassets" ] || [ ! -d "$APPLE_DIR/FloorBurst/AssetsVision.xcassets" ]; then
    swift "$SCRIPT_DIR/make-appicons.swift"
fi

case "${PLATFORM_NAME:-macosx}" in
    macosx)
        RUST_TARGET="aarch64-apple-darwin"
        ;;
    xros)
        RUST_TARGET="aarch64-apple-visionos"
        ;;
    xrsimulator)
        RUST_TARGET="aarch64-apple-visionos-sim"
        ;;
    *)
        echo "Unsupported PLATFORM_NAME=${PLATFORM_NAME:-unknown}" >&2
        exit 1
        ;;
esac

PROFILE_FLAG=""
PROFILE_DIR="debug"
if [ "${CONFIGURATION:-Debug}" = "Release" ]; then
    PROFILE_FLAG="--release"
    PROFILE_DIR="release"
fi

echo "==> Building libfloor_burst.a for ${RUST_TARGET} (${PROFILE_DIR})"
(cd "$REPO_ROOT" && cargo build --lib --target "$RUST_TARGET" $PROFILE_FLAG)

mkdir -p "${BUILT_PRODUCTS_DIR}"
cp "$REPO_ROOT/target/$RUST_TARGET/$PROFILE_DIR/libfloor_burst.a" "${BUILT_PRODUCTS_DIR}/libfloor_burst.a"
