#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/eventsource-parser || {
  echo "Run npm ci first." >&2
  exit 1
}
project=$(node -p "'docketed-proxy-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated MCPProxy contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/events/compose.yaml -f tests/mcpproxy/compose.yaml -p "$project" "$@"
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

# Pull the pinned public image anonymously even if the developer uses GHCR.
image=$(compose config --images proxy | grep "^ghcr.io/smart-mcp-proxy/")
if ! docker image inspect "$image" >/dev/null 2>&1; then
  (
    anonymous=$(mktemp -d)
    trap 'rmdir "$anonymous"' EXIT
    endpoint=$(docker context inspect --format '{{.Endpoints.docker.Host}}')
    docker --config "$anonymous" --host "$endpoint" pull "$image"
  )
fi

registry=${CARGO_HOME:-$HOME/.cargo}/registry
index=index.crates.io-1949cf8c6b5b557f
prepare=(run --rm --no-deps -T)
if [[ -d "$registry/cache/$index" && -d "$registry/index/$index" ]]; then
  prepare+=(-v "$registry/index/$index:/seed/index/$index:ro"
            -v "$registry/cache/$index:/seed/cache/$index:ro")
fi
compose "${prepare[@]}" prepare sh -ec '
  if test -d /seed; then
    mkdir -p /build/cargo/registry
    cp -R /seed/index /seed/cache /build/cargo/registry/
  fi
  cargo build --locked --package docketed-server
'
compose up -d --no-deps events-server
client() {
  compose run --rm --no-deps -T events-client node tests/mcpproxy/check.mjs "$1"
}
client seed
compose up -d --no-deps proxy
client check
compose stop -t 10 proxy
client reconfigure
compose stop -t 10 events-server
compose up -d --no-deps --force-recreate events-server
compose up -d --no-deps --force-recreate proxy
client restart
