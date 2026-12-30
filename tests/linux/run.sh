#!/bin/bash
# Build a committed native Linux desktop in a scratch volume. Never use a
# host display, home directory, credential service, DBus socket or MCP port.
set -euo pipefail
cd "$(dirname "$0")/../.."
test -x node_modules/.bin/tsc || { echo "Run npm ci first." >&2; exit 1; }
commit=$(git rev-parse --verify 'HEAD^{commit}')
echo "Linux desktop smoke at $commit"
volume=$(docker volume create)
image=docketed-linux-smoke-${volume:0:16}
cleanup() {
  local status=$?
  trap - EXIT
  docker volume rm "$volume" >/dev/null || status=1
  if docker image inspect "$image" >/dev/null 2>&1; then docker image rm "$image" >/dev/null || status=1; fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
docker build -t "$image" - < tests/linux/Dockerfile
base=(--rm -v "$volume:/lab" -w /lab/source)
git archive --format=tar "$commit" | docker run -i "${base[@]}" --network none "$image" tar xf -
registry=${CARGO_HOME:-$HOME/.cargo}/registry
index=index.crates.io-1949cf8c6b5b557f
seed=()
if [[ -d "$registry/cache/$index" && -d "$registry/index/$index" ]]; then
  seed=(-v "$registry/index/$index:/seed/index/$index:ro" -v "$registry/cache/$index:/seed/cache/$index:ro")
fi
# Fetch public crates without any desktop runtime or credential mounts.
docker run "${base[@]}" "${seed[@]}" -e CARGO_HOME=/lab/cargo -e RUSTUP_HOME=/lab/rustup "$image" sh -ec '
  if test -d /seed; then
    mkdir -p /lab/cargo/registry
    cp -R /seed/index /seed/cache /lab/cargo/registry/
  fi
  cargo fetch --locked --target "$(rustc -vV | sed -n "s/^host: //p")"'
isolated=("${base[@]}" --network none -v "$PWD/node_modules:/lab/source/node_modules:ro")
docker run "${isolated[@]}" -e CARGO_HOME=/lab/cargo -e RUSTUP_HOME=/lab/rustup -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_BUILD_JOBS=3 "$image" sh -ec '
  node node_modules/typescript/bin/tsc && node build.mjs
  cargo test --offline --locked -p docketed
  cargo build --offline --locked -p docketed
  uname -m
  stat -c "Debug executable %s bytes" src-tauri/target/debug/docketed'
docker run "${isolated[@]}" --user nobody:nogroup --read-only --cap-drop ALL \
  --tmpfs /tmp:exec,mode=1777 --shm-size=256m -e HOME=/tmp -e DOCKETED_DISPOSABLE_VM=1 \
  -e WEBKIT_DISABLE_DMABUF_RENDERER=1 -e LIBGL_ALWAYS_SOFTWARE=1 \
  -e IDLE_PROBE=/lab/source/tests/linux/idle.mjs "$image" \
  dbus-run-session -- xvfb-run -a node tests/smoke.mjs
