#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
test -d node_modules/@modelcontextprotocol/sdk || {
  echo "Install the locked JavaScript dependencies with npm ci first." >&2
  exit 1
}
COMPOSE_PROJECT_NAME="docketed-tls-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')"
export COMPOSE_PROJECT_NAME
compose() {
  deploy/compose.sh -f tests/tls/compose.yaml "$@"
}
image=$(compose config --images | grep "^$COMPOSE_PROJECT_NAME:" | head -n 1)
test -n "$image"
cleanup() {
  status=$?
  trap - EXIT
  if [ "$status" != 0 ]; then compose logs server backend proxy >&2 || true; fi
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

compose run --rm --no-deps -T certificates
compose build server
compose run --rm --no-deps -T enroll
compose up -d --no-deps proxy
TEST_PROXY_IP=$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(compose ps -q proxy)")
test -n "$TEST_PROXY_IP"
export TEST_PROXY_IP
compose up -d --no-deps --no-build server backend
compose run --rm --no-deps -T client node tests/tls/client.mjs seed

# Credential and bind errors must occur before a database is opened.
compose exec -T server sh -ec '
  printf "invalid-private-content" >/tmp/invalid.pem
  for key in /keys/wrong-key.pem /tmp/invalid.pem /keys/server.pem; do
    if timeout 5 docketed-server --database /tmp/unused.sqlite3 --tls-cert-file /keys/chain.pem --tls-key-file "$key" 2>/tmp/error; then exit 1; fi
    if [ "$key" = /keys/server.pem ]; then
      grep -qi "bind.*127.0.0.1:47831" /tmp/error
    else
      grep -q "Cannot load TLS credentials" /tmp/error
      if grep -q "invalid-private-content" /tmp/error; then exit 1; fi
    fi
    test ! -e /tmp/unused.sqlite3
  done'
server=$(compose ps -q server)
compose stop -t 15 server
test "$(docker inspect -f '{{.State.ExitCode}}' "$server")" = 0
compose start server
compose restart proxy
compose run --rm --no-deps -T client node tests/tls/client.mjs verify
