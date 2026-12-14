#!/usr/bin/env bash
# Task-record size warning (T-256, PRINCIPLES.md P-019, decisions #388 Q1 (a), Q3 (a)).
#
# Usage: scripts/ci/task-size.sh [TASKS_DIR]
#   TASKS_DIR  the directory of task records; default: docs/tasks under the repository root
#              (this script's ../..).
#
# Decides on: the raw byte count (`wc -c`) of each file in TASKS_DIR whose basename matches the
# owned literal ^T-[0-9]+\.md$ (so `T-<n>.history.md` and `_task-template.md` never match),
# compared with the owned threshold 40960 bytes. No Markdown, YAML or section parsing.
#
# Output: one stdout line per record strictly over the threshold, sorted by numeric ID:
#   warning: <dir>/T-NNN.md is <bytes> bytes, over P-019's 40960: move its older history to <dir>/T-NNN.history.md
# Nothing on stderr for a readable tree.
#
# Exit 0: always for a directory (a warning, not a failure: owner decision #388 Q1 (a)).
# Exit 3: cannot run (TASKS_DIR is not a directory).
set -uo pipefail

limit=40960
pattern='^T-[0-9]+\.md$'

if [ "$#" -ge 1 ]; then
  dir="$1"
  shown="$1"
else
  dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/docs/tasks"
  shown="docs/tasks"
fi
shown="${shown%/}"

if [ ! -d "$dir" ]; then
  echo "task-size: cannot run: $dir is not a directory" >&2
  exit 3
fi

names=()
for path in "$dir"/*; do
  [ -f "$path" ] || continue
  name="${path##*/}"
  [[ "$name" =~ $pattern ]] || continue
  names+=("$name")
done

[ "${#names[@]}" -gt 0 ] || exit 0

while IFS= read -r name; do
  bytes="$(wc -c <"$dir/$name")"
  bytes="${bytes//[[:space:]]/}"
  if [ "$bytes" -gt "$limit" ]; then
    id="${name%.md}"
    echo "warning: $shown/$name is $bytes bytes, over P-019's $limit: move its older history to $shown/$id.history.md"
  fi
done < <(printf '%s\n' "${names[@]}" | sort -t- -k2,2n)

exit 0
