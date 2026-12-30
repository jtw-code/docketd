#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Run npm ci first." >&2
  exit 1
}
project=$(node -p "'docketed-access-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated authentication contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/access/compose.yaml -p "$project" "$@"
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
compose up -d --no-deps access-server
compose run --rm --no-deps -T access-client

# Replace the process with an authenticated restore. The source stays private
# on the server volume and the operator uses a fresh enrollment handoff.
compose exec -T access-server sh -ec '
  umask 077
  server=/build/target/debug/docketed-server
  "$server" backup /tmp/portable.json --database /data/test.db
  "$server" verify /tmp/portable.json
  "$server" restore /tmp/portable.json --database /data/recovered.db
  "$server" enroll --database /data/recovered.db --admin-name "Recovery operator" --auth-token-file /enrollment/recovery'
compose up -d --no-deps --force-recreate access-server
compose run --rm --no-deps -T access-client node tests/access/check.mjs recovery
