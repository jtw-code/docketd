#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || { echo "Run npm ci first."; exit 1; }
project=$(node -p "'docketed-delegation-'+require('node:crypto').randomBytes(12).toString('hex')")
echo "$project"
compose() { docker compose --env-file /dev/null -p "$project" -f compose.test.yaml -f tests/oidc/compose.yaml -f tests/delegation/compose.yaml --profile oidc "$@"; }
cleanup() { compose down --volumes --remove-orphans; }
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
task() { compose run --rm --no-deps -T "$@"; }
image=$(compose config --images proxy | grep "^ghcr.io/smart-mcp-proxy/")
if ! docker image inspect "$image" >/dev/null 2>&1; then
  (
    anonymous=$(mktemp -d)
    trap 'rmdir "$anonymous"' EXIT
    endpoint=$(docker context inspect --format '{{.Endpoints.docker.Host}}')
    docker --config "$anonymous" --host "$endpoint" pull "$image"
  )
fi
task prepare
task tools
task roots
task realm
task seed config
compose up -d --no-deps oidc-server
task seed seed
compose restart oidc-server
compose up -d --no-deps proxy
task probe trial
compose restart oidc-server proxy
task probe restart "${DOCKETED_SOAK_CYCLES:-1}"
