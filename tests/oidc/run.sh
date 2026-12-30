#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ $# -gt 1 || -n "${1:-}" && $1 != --provider-only ]]; then
  echo "Usage: tests/oidc/run.sh [--provider-only]" >&2
  exit 1
fi
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Run npm ci first." >&2
  exit 1
}
project=$(node -p "'docketed-oidc-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated OpenID Connect contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/oidc/compose.yaml --profile oidc -p "$project" "$@"
}
cleanup() {
  local status=$?
  trap - EXIT
  compose unpause identity >/dev/null 2>&1 || true
  compose down --volumes --remove-orphans || status=1
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Pull the pinned public image anonymously without loading registry credentials.
image=$(compose config --images identity | grep "^quay.io/keycloak/keycloak:")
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
compose run --rm --no-deps -T roots
compose run --rm --no-deps -T realm
compose up -d --no-deps identity
browser() { compose run --rm --no-deps -T browser "$1"; }
if [[ ${1:-} = --provider-only ]]; then
  browser provider
  exit 0
fi

compose "${prepare[@]}" prepare
compose up -d --no-deps oidc-server
browser enforced
compose -f tests/oidc/recovery.yaml up -d --no-deps --force-recreate oidc-server
browser recovery
compose -f tests/oidc/managed.yaml up -d --no-deps --force-recreate oidc-server
browser managed-seed
compose restart oidc-server
browser managed-restart
compose pause identity
browser managed-outage
compose unpause identity
browser managed-recover
