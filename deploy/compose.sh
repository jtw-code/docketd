#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
DOCKETED_VERSION=$(awk -F '"' '/^\[workspace.package\]/ {package=1; next} /^\[/ {package=0} package && /^version *=/ {print $2; exit}' Cargo.toml)
export DOCKETED_VERSION

exec docker compose --env-file /dev/null --project-name "${COMPOSE_PROJECT_NAME:-docketed}" -f deploy/compose.yaml "$@"
