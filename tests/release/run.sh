#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
image=docketed-release-tests-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')
# Only tool installation has network access. Its build context is empty.
docker build --quiet --tag "$image" - <<'DOCKER'
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3 git minisign
DOCKER
trap 'docker image rm "$image" >/dev/null' EXIT
docker run --rm --network none \
  -v "$PWD/scripts/release:/source/scripts/release:ro" \
  -v "$PWD/tests/release:/source/tests/release:ro" \
  "$image" python3 -I -B /source/tests/release/check.py
