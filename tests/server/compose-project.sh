#!/bin/sh
# Exercise the project selection without looking at any real Docker volumes.
set -eu
cd "$(dirname "$0")/../.."
dir=$(mktemp -d)
trap 'rm -f "$dir/docker"; rmdir "$dir"' EXIT
cat >"$dir/docker" <<'STUB'
#!/bin/sh
set -eu
case "$1" in
  volume)
    test "$2" = ls || exit 2
    test "$VOLUMES" != unavailable || exit 3
    printf '%s\n' "$VOLUMES"
    ;;
  compose)
    test "$4" = --project-name && printf '%s\n' "$5"
    ;;
  *) exit 2 ;;
esac
STUB
chmod +x "$dir/docker"
PATH="$dir:$PATH"
export PATH
unset COMPOSE_PROJECT_NAME
select_project() { VOLUMES="$1" deploy/compose.sh config; }
test "$(select_project '')" = docketed
test "$(select_project other_docketd_data)" = docketed
test "$(select_project docketd_data)" = docketd
test "$(select_project docketed_data)" = docketed
both=$(printf 'docketed_data\ndocketd_data')
if select_project "$both" 2>/dev/null || select_project unavailable; then exit 1; fi
test "$(COMPOSE_PROJECT_NAME=team select_project "$both")" = team
echo "Verified clean, legacy, explicit, ambiguous and unavailable Docker volume selection"
