#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Install the locked JavaScript dependencies with npm ci first." >&2
  exit 1
}
sh tests/server/compose-project.sh
COMPOSE_PROJECT_NAME="docketed-lifecycle-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')"
export COMPOSE_PROJECT_NAME
compose() {
  deploy/compose.sh -f tests/server/compose.yaml "$@"
}
image=$(compose config --images | grep "^$COMPOSE_PROJECT_NAME:")
cleanup() {
  status=$?
  trap - EXIT
  if [ "$status" != 0 ]; then compose logs server >&2 || true; fi
  compose down --volumes --remove-orphans || status=1
  if docker image inspect "$image" >/dev/null 2>&1; then
    docker image rm "$image" || status=1
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

compose build server
compose up -d --no-deps server
server=$(compose ps -q server)
compose run --rm --no-deps -T client node tests/server/lifecycle.mjs seed &
seed=$!
# Wait until the MCP client has a write queued behind a SQLite lock.
compose exec -T server sh -ec '
  for i in $(seq 1 150); do
    test ! -e /var/lib/docketed/pending || exit 0
    sleep 0.1
  done
  exit 1'
compose stop -t 15 server
wait "$seed"
test "$(docker inspect -f '{{.State.ExitCode}}' "$server")" = 0
compose up -d --no-deps --force-recreate server
test "$(compose ps -q server)" != "$server"
compose run --rm --no-deps -T client node tests/server/lifecycle.mjs verify
# Export from the running service's volume. The restored database and both
# private JSON snapshots live only in this disposable container's tmpfs.
compose exec -T server sh -ec '
  docketed-server backup /tmp/first.json --config /etc/docketed/server.toml
  docketed-server verify /tmp/first.json
  docketed-server restore /tmp/first.json --database /tmp/restored.sqlite3
  docketed-server backup /tmp/second.json --database /tmp/restored.sqlite3
  test "$(sha256sum </tmp/first.json)" = "$(sha256sum </tmp/second.json)"
  if docketed-server restore /tmp/first.json --database /tmp/restored.sqlite3 2>/tmp/error; then exit 1; fi
  grep -q "Refusing to overwrite" /tmp/error
  if docketed-server backup /tmp/first.json --config /etc/docketed/server.toml 2>/tmp/error; then exit 1; fi
  grep -q "Refusing to overwrite" /tmp/error'
# Binding failure must be reported before SQLite opens a new data file.
compose exec -T server sh -ec '
  db=/var/lib/docketed/unused.sqlite3
  if error=$(docketed-server --database "$db" 2>&1); then exit 1; fi
  echo "$error" | grep -qi "bind.*127.0.0.1:47831"
  test ! -e "$db"'
echo "Standalone server shutdown, persistence, replacement, backup, restore and port conflict passed."
