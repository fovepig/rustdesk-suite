#!/usr/bin/env bash
# Sync client/ server/ (and vendored hbb_common) from upstream master snapshots.
# Usage: scripts/sync-upstream.sh [--commit]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cd "$TMP"
for r in rustdesk rustdesk-server hbb_common; do
  git clone --depth 1 "https://github.com/rustdesk/$r.git" "$r"
done

sync_dir() {  # $1 src  $2 dst
  rsync -a --delete --exclude .git "$1/" "$2/"
}
sync_dir rustdesk "$ROOT/client"
sync_dir rustdesk-server "$ROOT/server"

for dst in "$ROOT/client/libs/hbb_common" "$ROOT/server/libs/hbb_common"; do
  sync_dir hbb_common "$dst"
done
rm -f "$ROOT/client/.gitmodules" "$ROOT/server/.gitmodules"

for r in rustdesk rustdesk-server hbb_common; do
  echo "$r: $(git -C "$r" log -1 --format='%h %ad %s' --date=short)"
done
if [ "${1:-}" = "--commit" ]; then
  cd "$ROOT"
  git add -A
  git commit -m "chore: sync upstream snapshots ($(date +%F))"
fi
