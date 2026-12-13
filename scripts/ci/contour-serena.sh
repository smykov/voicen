#!/usr/bin/env bash
# T-240 (decisions #332, amends #16 for the contour runner only): the contour preflight's only way
# to give Serena a project config. Copies the tracked list scripts/ci/serena-project.yml byte for
# byte into .serena/project.yml, so `serena project index` on the runner never runs with a config
# Serena generated itself (rust only). The list is never read as YAML; its language_servers block
# is pinned by scripts/ci/serena-pin.sh L7. Host test: scripts/ci/contour-serena.test.sh.
#
# Usage: scripts/ci/contour-serena.sh [root]   (default: the repository root)
# Exit 0: .serena/project.yml is a copy of the list (an existing one is replaced).
# Exit 1: the list is missing, not a regular file or unreadable (stderr names it), or the copy
#         failed; nothing is written in the first case.
set -uo pipefail
root="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
list_rel=scripts/ci/serena-project.yml

refuse() { echo "contour-serena: $1" >&2; exit 1; }
cd "$root" 2>/dev/null || refuse "cannot enter $root, so $list_rel cannot be read"
# -f follows a symlink: a dangling one or a directory is refused here.
[ -f "$list_rel" ] || refuse "$list_rel is missing or not a regular file: Serena would index with a config it generated itself"
[ -r "$list_rel" ] || refuse "$list_rel is not readable: Serena would index with a config it generated itself"
mkdir -p .serena || refuse ".serena cannot be created, so $list_rel was not copied"
cp -- "$list_rel" .serena/project.yml || refuse "copying $list_rel to .serena/project.yml failed"
echo "contour-serena: .serena/project.yml is a copy of $list_rel"
exit 0
