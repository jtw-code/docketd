#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
npm run build
image="docketed-browser-$(od -An -tx1 -N12 /dev/urandom | tr -d ' \n')"
docker build --tag "$image" - < tests/browser/Dockerfile
trap 'docker image rm "$image" >/dev/null' EXIT
docker run --rm --network none --read-only --tmpfs /tmp --tmpfs /home/node \
  -v "$PWD/dist:/lab/dist:ro" -v "$PWD/tests/browser/check.mjs:/lab/check.mjs:ro" \
  "$image" node check.mjs
