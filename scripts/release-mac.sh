#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
if [[ $# -gt 1 || ( $# -eq 1 && $1 != --draft ) ]]; then
  fail "Usage: npm run release:mac [-- --draft]"
fi
[[ $(uname -sm) == "Darwin arm64" ]] || fail "Build on Apple Silicon."
version=$(node -p "require('./package.json').version")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Expected a stable version."
tag="mac-v$version"
repo=jtw-code/docketd
commit=$(git rev-parse HEAD)
check_source() {
  [[ -z $(git status --porcelain) && $(git rev-parse HEAD) == "$commit" ]] || fail "Commit changes before building a release."
}
check_source
node -e '
  const version = require("./package.json").version
  const lock = require("./package-lock.json")
  const tauri = require("./src-tauri/tauri.conf.json")
  if ([lock.version, lock.packages[""].version, tauri.version].some(v => v !== version))
    throw Error("Version mismatch in npm or Tauri configuration")
'
cargo metadata --locked --no-deps --format-version 1 --manifest-path src-tauri/Cargo.toml |
  node -e 'const project = JSON.parse(require("fs").readFileSync(0, "utf8")).packages.find(p => p.name === "docketd")
    if (project.version !== require("./package.json").version) throw Error("Cargo version mismatch")'
if [[ ${1:-} == --draft ]]; then
  [[ $(gh api "repos/$repo" --jq .private) == true ]] || fail "Personal builds require a private repository."
  [[ $(gh api "repos/$repo/commits/main" --jq .sha) == "$commit" ]] || fail "Push the release commit to main first."
  existing=$(git ls-remote --tags "https://github.com/$repo.git" "refs/tags/$tag")
  [[ -z $existing ]] || fail "Tag already exists. Bump the version."
fi
npm test
npm run package:mac
check_source
if [[ ${1:-} == --draft ]]; then
  gh release create "$tag" "src-tauri/target/release/bundle/dmg/docketd-$version-arm64.dmg" \
    --repo "$repo" --target "$commit" --draft --title "docketd $version for Apple Silicon" \
    --notes "Personal build for Apple Silicon. Ad hoc signed without Apple notarization."
fi
