#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -f node_modules/.bin/tsc || { echo "Run npm ci first." >&2; exit 1; }

image=node:22-bookworm-slim
volume=$(docker volume create)
trap 'docker volume rm "$volume" >/dev/null' EXIT
# Dependency installation has no workspace access. Tests run offline.
docker run --rm -v "$volume:/dom/node_modules" -w /dom "$image" npm install \
  --ignore-scripts --no-fund --no-audit --no-save --package-lock=false jsdom@26.1.0
docker run --rm --network none -w /source \
  -v "$volume:/source/tests/dashboard-ui/node_modules:ro" \
  -v "$PWD/ui:/source/ui:ro" -v "$PWD/node_modules:/source/node_modules:ro" \
  -v "$PWD/tsconfig.json:/source/tsconfig.json:ro" \
  -v "$PWD/tests/dashboard-ui/check.mjs:/source/tests/dashboard-ui/check.mjs:ro" \
  "$image" sh -ec 'node_modules/.bin/tsc && node --experimental-default-type=module --test tests/dashboard-ui/check.mjs'
