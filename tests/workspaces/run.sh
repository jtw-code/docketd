#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
project="docketed-workspaces-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -p "$project" "$@"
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
# The units container has network_mode: none. Its two server processes and
# the client share only that container's private loopback interface.
compose run --rm --no-deps -T -e "WORKSPACES_DOCKER_RUN_ID=$project" units \
  cargo test --locked --offline -p docketed-client --test workspaces -- --ignored
