#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
DOCKETD_VERSION=$(awk -F '"' '/^\[workspace.package\]/ {package=1; next} /^\[/ {package=0} package && /^version *=/ {print $2; exit}' Cargo.toml)
export DOCKETD_VERSION
exec docker compose --env-file /dev/null --project-name "${COMPOSE_PROJECT_NAME:-docketd}" -f deploy/compose.yaml "$@"
