#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Run npm ci first." >&2
  exit 1
}
project=$(node -p "'docketed-compatibility-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated version compatibility contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/events/compose.yaml -f tests/compatibility/compose.yaml -p "$project" "$@"
}
cleanup() {
  local status=$?
  trap - EXIT
  compose down --volumes --remove-orphans || status=1
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

registry=${CARGO_HOME:-$HOME/.cargo}/registry
index=index.crates.io-1949cf8c6b5b557f
prepare=(run --rm --no-deps -T)
if [[ -d "$registry/cache/$index" && -d "$registry/index/$index" ]]; then
  prepare+=(-v "$registry/index/$index:/seed/index/$index:ro"
            -v "$registry/cache/$index:/seed/cache/$index:ro")
fi
compose "${prepare[@]}" prepare
compose run --rm --no-deps -T units
compose up -d --no-deps events-server
compose up -d --no-deps anonymous
compose run --rm --no-deps -T events-client
