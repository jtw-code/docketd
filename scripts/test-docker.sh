#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ ! -d node_modules/@modelcontextprotocol/sdk || ! -f node_modules/.bin/tsc ]]; then
  echo "Install the locked JavaScript dependencies with npm ci first." >&2
  exit 1
fi
project=$(node -p "'docketed-test-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated tests in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -p "$project" "$@"
}
cleanup() {
  local status=$?
  trap - EXIT
  if ((status != 0)); then
    compose logs server >&2 || true
  fi
  compose down --volumes --remove-orphans || status=1
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Copy only public registry metadata and crate archives, never Cargo credentials.
registry=${CARGO_HOME:-$HOME/.cargo}/registry
index=index.crates.io-1949cf8c6b5b557f
prepare=(run --rm --no-deps -T)
if [[ -d "$registry/cache/$index" && -d "$registry/index/$index" ]]; then
  prepare+=(-v "$registry/index/$index:/seed/index/$index:ro"
        -v "$registry/cache/$index:/seed/cache/$index:ro")
fi
compose run --rm --no-deps -T client
compose "${prepare[@]}" prepare
compose run --rm --no-deps -T units
compose up -d --no-deps server
compose run --rm --no-deps -T client node tests/docker.mjs seed
compose up -d --no-deps --force-recreate server
compose run --rm --no-deps -T client node tests/docker.mjs verify
