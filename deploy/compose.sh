#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
DOCKETED_VERSION=$(awk -F '"' '/^\[workspace.package\]/ {package=1; next} /^\[/ {package=0} package && /^version *=/ {print $2; exit}' Cargo.toml)
export DOCKETED_VERSION

# The project controls the persistent volume name. Never guess between
# populated installations, or treat a Docker error as an empty installation.
project=${COMPOSE_PROJECT_NAME:-}
if [ -z "$project" ]; then
  volumes=$(docker volume ls --format '{{.Name}}')
  project=docketed
  if printf '%s\n' "$volumes" | grep -Fxq docketd_data; then
    if printf '%s\n' "$volumes" | grep -Fxq docketed_data; then
      echo "Both data volumes exist. Set COMPOSE_PROJECT_NAME to docketd or docketed." >&2
      exit 1
    fi
    project=docketd
  fi
fi
exec docker compose --env-file /dev/null --project-name "$project" -f deploy/compose.yaml "$@"
