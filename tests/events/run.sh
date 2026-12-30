#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/eventsource-parser || {
  echo "Run npm ci first." >&2
  exit 1
}
project=$(node -p "'docketed-events-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated notification contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/events/compose.yaml -p "$project" "$@"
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
compose up -d --no-deps events-server
compose run --rm --no-deps -T events-client node tests/events/check.mjs first &
client=$!
# A nonsecret barrier ensures both subscriptions are active during shutdown.
compose exec -T events-server sh -ec '
  for i in $(seq 1 500); do
    test ! -e /signals/failed || exit 1
    test ! -e /signals/subscribed || exit 0
    sleep 0.1
  done
  exit 1'
compose stop -t 10 events-server
wait "$client"
compose up -d --no-deps --force-recreate events-server
compose run --rm --no-deps -T events-client node tests/events/check.mjs restart
