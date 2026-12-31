#!/usr/bin/env bash
# Sync client/, server/ (and each repo's pinned hbb_common submodule revision) from upstream master.
# Usage: scripts/sync-upstream.sh [--commit]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cd "$TMP"
git clone --depth 1 https://github.com/rustdesk/rustdesk.git rustdesk
git clone --depth 1 https://github.com/rustdesk/rustdesk-server.git rustdesk-server
git clone https://github.com/rustdesk/hbb_common.git hbb_common

sync_dir() {  # $1 src  $2 dst
  rsync -a --delete --exclude .git "$1/" "$2/"
}
sync_dir rustdesk "$ROOT/client"
sync_dir rustdesk-server "$ROOT/server"
rm -f "$ROOT/client/.gitmodules" "$ROOT/server/.gitmodules"

# Vendor the exact hbb_common commit each upstream repo pins as a submodule
# (master of hbb_common can be ahead of server's Cargo.lock; using the pinned SHA keeps --locked working).
for pair in "rustdesk:client" "rustdesk-server:server"; do
  repo="${pair%%:*}"; dir="${pair##*:}"
  sha="$(git -C "$repo" ls-tree HEAD libs/hbb_common | awk '{print $3}')"
  git -C hbb_common fetch -q --depth 1 origin "$sha" 2>/dev/null || git -C hbb_common fetch -q origin "$sha"
  rm -rf "$ROOT/$dir/libs/hbb_common"
  mkdir -p "$ROOT/$dir/libs/hbb_common"
  git -C hbb_common archive "$sha" | tar -x -C "$ROOT/$dir/libs/hbb_common"
  echo "$dir: hbb_common @ $sha"
done

for r in rustdesk rustdesk-server hbb_common; do
  echo "$r: $(git -C "$r" log -1 --format='%h %ad %s' --date=short)"
done
if [ "${1:-}" = "--commit" ]; then
  cd "$ROOT"
  git add -A
  git commit -m "chore: sync upstream snapshots ($(date +%F))"
fi
