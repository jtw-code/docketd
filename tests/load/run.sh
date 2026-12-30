#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -d node_modules/eventsource-parser || { echo "Run npm ci first." >&2; exit 1; }
project=$(node -p "'docketed-load-' + require('node:crypto').randomBytes(12).toString('hex')")
echo "Running isolated load and recovery contracts in $project"
compose() {
  docker compose --env-file /dev/null -f compose.test.yaml -f tests/load/compose.yaml -p "$project" "$@"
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
compose up -d --no-deps primary shadow
worker() { compose run --rm --no-deps -T worker "$@"; }
worker seed
worker reader &
reader=$!
worker race left &
left=$!
worker race right &
right=$!
wait "$left"
wait "$right"
wait "$reader"
worker measure
compose exec -T primary sh -ec '
  uname -m
  rustc --version
  rss=$(awk "/^VmHWM:/ {print \$2}" /proc/1/status)
  cpu=$(awk "/^usage_usec / {print \$2}" /sys/fs/cgroup/cpu.stat)
  disk=$(du -sk /data | cut -f1)
  echo "Primary peak RSS ${rss} KiB, CPU ${cpu} us, allocated data ${disk} KiB"
  test "$rss" -le 131072
  test "$cpu" -le 60000000
  test "$disk" -le 65536'

# Exit only after the writer is queued and the event stream is open.
compose run --rm --no-deps -T fault fault &
pending=$!
compose exec -T primary sh -ec '
  for n in $(seq 1 200); do
    test ! -e /signals/locked || exit 0
    sleep 0.05
  done
  exit 1'
compose kill -s SIGKILL primary
wait "$pending"
compose up -d --no-deps --force-recreate primary
worker restart

# Recover into a private, initially empty volume. Interrupt the first import
# once its staging WAL is present, then retry the exact same destination.
compose run --rm --no-deps -T operator sh -ec '
  server=/build/target/debug/docketed-server
  archive=/recovery/backup.json
  database=/recovery/restored.db
  timeout 30 "$server" backup "$archive" --database /data/load.db
  timeout 90 "$server" verify "$archive"
  "$server" restore "$archive" --database "$database" &
  pending=$!
  staged=no
  # An incremental restore can finish in less than one 50 ms polling
  # interval. Look in the private staging directory without spawning find.
  for n in $(seq 1 2000); do
    for wal in /recovery/.tmp*/*-wal /recovery/.tmp*/.*-wal; do
      if test -s "$wal"; then
        kill -STOP "$pending"
        staged=yes
        break 2
      fi
    done
    kill -0 "$pending" 2>/dev/null || break
    sleep 0.002
  done
  kill -KILL "$pending"
  status=0
  wait "$pending" || status=$?
  test "$staged" = yes
  test "$status" = 137
  test ! -e "$database"
  timeout 90 "$server" restore "$archive" --database "$database"
  timeout 30 "$server" backup /recovery/again.json --database "$database"
  cmp "$archive" /recovery/again.json'
compose up -d --no-deps recovered
worker restore
compose exec -T primary sh -ec '
  for result in /signals/slow-*; do
    test ! -e "$result" || { cat "$result"; echo; failed=yes; }
  done
  test "${failed:-no}" = no'
