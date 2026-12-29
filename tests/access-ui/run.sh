#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -f node_modules/.bin/tsc || {
  echo "Run npm ci first." >&2
  exit 1
}

# Only dependency preparation has network access. It sees no repository files.
image=node:22-bookworm-slim
volume=$(docker volume create)
trap 'docker volume rm "$volume" >/dev/null' EXIT
docker run --rm -v "$volume:/dom/node_modules" -w /dom "$image" npm install \
  --ignore-scripts --no-fund --no-audit --no-save --package-lock=false jsdom@26.1.0
docker run --rm --network none -w /source \
  -v "$volume:/source/tests/access-ui/node_modules:ro" \
  -v "$PWD/ui:/source/ui:ro" -v "$PWD/node_modules:/source/node_modules:ro" \
  -v "$PWD/tsconfig.json:/source/tsconfig.json:ro" \
  -v "$PWD/tests/access-ui/updates.mjs:/source/tests/access-ui/updates.mjs:ro" \
  -v "$PWD/tests/access-ui/oidc.mjs:/source/tests/access-ui/oidc.mjs:ro" \
  -v "$PWD/tests/access-ui/workspaces.mjs:/source/tests/access-ui/workspaces.mjs:ro" -v "$PWD/tests/access-ui/check.mjs:/source/tests/access-ui/check.mjs:ro" \
  "$image" sh -ec 'node_modules/.bin/tsc && node --experimental-default-type=module --test tests/access-ui/check.mjs tests/access-ui/workspaces.mjs tests/access-ui/oidc.mjs tests/access-ui/updates.mjs'
