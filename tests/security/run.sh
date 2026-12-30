#!/bin/bash
# Run one immutable source snapshot. Only the Cargo build is shared. Every
# test script creates a new project with fresh data, networks and identities.
set -euo pipefail
cd "$(dirname "$0")/../.."
test -x node_modules/.bin/tsc || { echo "Install dependencies with npm ci first." >&2; exit 1; }
commit=$(git rev-parse --verify 'HEAD^{commit}')
echo "Checking committed snapshot $commit (uncommitted edits excluded)"
dir=$(mktemp -d "${TMPDIR:-/tmp}/docketed-matrix.XXXXXXXX")
build=""
cleanup() {
  local status=$?
  trap - EXIT
  if [[ -n "$build" ]]; then docker volume rm "$build" >/dev/null || status=1; fi
  if [[ -n "$dir" && "$dir" == */docketed-matrix.* ]]; then
    node -e 'require("node:fs").rmSync(process.argv[1],{force:true,recursive:true})' "$dir" || status=1
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
git archive --format=tar "$commit" | tar xf - -C "$dir"
cmp package-lock.json "$dir/package-lock.json"
cp -R node_modules "$dir/"
build=$(docker volume create)
(
  cd "$dir"
  node - "$build" <<'JS'
const fs=require("node:fs");
const file="compose.test.yaml", source=fs.readFileSync(file,"utf8");
const match=/^  build:$/gm;
if(source.match(match)?.length!==1 || !/^[0-9a-f]{64}$/.test(process.argv[2]))
  throw Error("Expected one disposable build volume");
fs.writeFileSync(file,source.replace(match,"  build:\n    external: true\n    name: "+process.argv[2]));
JS
  for suite in core access events audit monitoring workspaces bridge mcpproxy clients delegation oidc access-ui dashboard-ui unified server tls; do
    echo "MATRIX START $suite"
    if [[ "$suite" == core ]]; then
      bash scripts/test-docker.sh
    else
      bash "tests/$suite/run.sh"
    fi
    echo "MATRIX PASS $suite"
  done
)
echo "All security and isolation checks passed for $commit"
