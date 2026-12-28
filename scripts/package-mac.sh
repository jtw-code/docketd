#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
test "$(uname -sm)" = "Darwin arm64"
version=$(node -p "require('./package.json').version")
app=src-tauri/target/release/bundle/macos/docketd.app
image="src-tauri/target/release/bundle/dmg/docketd-$version-arm64.dmg"
if [[ ${1:-} != --image-only ]]; then
  npm run tauri build -- --bundles app --ci
fi
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")" = "$version"
grep -Fxq "version = \"$version\"" src-tauri/Cargo.toml
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/docketd.app"
ln -s /Applications "$stage/Applications"
mkdir -p "$(dirname "$image")"
hdiutil create -ov -volname "docketd $version" -srcfolder "$stage" -format UDZO "$image"
hdiutil verify "$image"
shasum -a 256 "$image"
