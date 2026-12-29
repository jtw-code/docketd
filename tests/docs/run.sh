#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/markdown-it || { echo 'Run npm ci first.' >&2; exit 1; }

# Send NUL-separated path/content pairs. Only Markdown needs its contents read.
# Include new guides under review, omit deleted files and never follow symlinks.
git ls-files --cached --others --exclude-standard -z |
  while IFS= read -r -d '' file; do
    [[ -f "$file" && ! -L "$file" ]] || continue
    printf '%s\0' "$file"
    if [[ "$file" == *.md ]]; then cat < "$file"; fi
    printf '\0'
  done |
  docker run --rm -i --network none --read-only -w /source \
    -v "$PWD/node_modules:/source/node_modules:ro" \
    -v "$PWD/tests/docs:/source/tests/docs:ro" \
    node:22-bookworm-slim sh -ec 'node --test tests/docs/links.test.mjs </dev/null && node tests/docs/check.mjs'
