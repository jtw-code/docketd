#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Run npm ci first." >&2
  exit 1
}
project="docketed-monitor-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')"
compose() {
  docker compose --env-file /dev/null -p "$project" -f compose.test.yaml \
    -f tests/monitoring/compose.yaml -f tests/grafana/compose.yaml "$@"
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
compose up -d --no-deps monitor-server
compose run --rm --no-deps -T grafana-client standalone
compose up -d --no-deps monitor-prometheus grafana
compose run --rm --no-deps -T grafana-client baseline
compose run --rm --no-deps -T monitor-client
compose run --rm --no-deps -T grafana-client verify
