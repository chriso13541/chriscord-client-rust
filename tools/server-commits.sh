#!/bin/sh
# Writes chriscord-server's official history into the app, so it can tell
# whether a server runs an official, current build without asking anyone
# (src/official.rs). Run it before a release, and commit what it makes:
#   tools/server-commits.sh
# It keeps a copy of the commits only (a few hundred KB) in ~/.cache. Your own
# clone of the server isn't used, so commits not pushed yet never count.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
url=${CHRISCORD_SERVER_URL:-https://github.com/chriso13541/chriscord-server}
cache=${XDG_CACHE_HOME:-$HOME/.cache}/chriscord-server.git
if [ -d "$cache" ]; then git --git-dir="$cache" fetch --quiet --force "$url" +refs/heads/main:refs/heads/main; else mkdir -p "$(dirname "$cache")"; git clone --quiet --bare --filter=tree:0 "$url" "$cache"; fi
out="$here/assets/server-commits.txt"
{
  echo "# chriscord-server's official history (main), newest first: commit, commit time (Unix)."
  echo "# Made by tools/server-commits.sh. Don't edit it."
  git --git-dir="$cache" log --topo-order --format='%H %ct' refs/heads/main
} > "$out.tmp"
mv "$out.tmp" "$out"
echo "$(grep -cv '^#' "$out") commits, the latest $(git --git-dir="$cache" log -1 --format='%h (%cs)' refs/heads/main)"
