#!/bin/bash
# Builds Orson's hands, the small app inside Orson Code that may use other apps on a Mac.
#
#   scripts/hands.sh [debug|release]
#
# It ends up in target/hands. macOS remembers what the user allowed by a fingerprint of the whole
# app, so the same source has to give the same app every time.
set -euo pipefail
cd "$(dirname "$0")/.."
kind=${1:-release}
if [ "$kind" = release ]; then cargo build --release --locked -p orson-hands; else cargo build -p orson-hands; fi
app="target/hands/Orson Hands.app"
rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp hands/Info.plist "$app/Contents/Info.plist"
cp "target/$kind/orson-hands" "$app/Contents/MacOS/orson-hands"
cp app/icons/icon.icns "$app/Contents/Resources/icon.icns"
xattr -cr "$app"
# With the hardened runtime nobody can load code of their own into it, and so use what the user allowed it.
codesign --force --options runtime --sign "${ORSON_SIGN:--}" --identifier code.orson.hands "$app"
codesign --verify --strict "$app"
codesign -dvvv "$app" 2>&1 | grep -E '^(Identifier|CDHash)='
