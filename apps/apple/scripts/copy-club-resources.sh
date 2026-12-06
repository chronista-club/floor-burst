#!/usr/bin/env bash
# copy-club-resources.sh — Copies clubs/, assets/, and shaders/ into the .app bundle preserving hierarchy
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
DEST_RES="${TARGET_BUILD_DIR}/${UNLOCALIZED_RESOURCES_FOLDER_PATH}"

mkdir -p "$DEST_RES/clubs" "$DEST_RES/assets" "$DEST_RES/shaders"
cp -R "$REPO_ROOT/clubs/"*.kdl "$DEST_RES/clubs/"
cp -R "$REPO_ROOT/assets/"* "$DEST_RES/assets/"
cp -R "$REPO_ROOT/shaders/"*.metal "$DEST_RES/shaders/"
