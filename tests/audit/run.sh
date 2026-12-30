#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
project=$(node -p "'docketed-audit-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated audit contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/audit/compose.yaml -p "$project" "$@"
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
compose up -d --no-deps audit-server
compose run --rm --no-deps -T audit-client node tests/audit/check.mjs first
compose stop -t 10 audit-server
compose up -d --no-deps --force-recreate audit-server
compose run --rm --no-deps -T audit-client node tests/audit/check.mjs restart
