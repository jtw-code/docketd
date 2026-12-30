#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
test "$(uname -sm)" = "Darwin arm64"
version=$(node -p "require('./package.json').version")
app=src-tauri/target/release/bundle/macos/docketed.app
image="src-tauri/target/release/bundle/dmg/docketed-$version-arm64.dmg"
if [[ ${1:-} != --image-only ]]; then
  npm run tauri build -- --bundles app --ci
fi
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")" = "$version"
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")" = "dev.docketed.desktop"
test -x "$app/Contents/MacOS/docketed"
grep -Fxq "version = \"$version\"" Cargo.toml
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/docketed.app"
ln -s /Applications "$stage/Applications"
mkdir -p "$(dirname "$image")"
hdiutil create -ov -volname "docketed $version" -srcfolder "$stage" -format UDZO "$image"
hdiutil verify "$image"
shasum -a 256 "$image"
