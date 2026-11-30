#!/usr/bin/env bash
# T-279 (docs/tasks/T-279.md; docs/decisions/ci-toolchain.md): the offline tripwire that ties the kit version of
# the project's installed-kit record to KIT_SHA in .github/workflows/teamwright-agent.yml, through the owned table
# scripts/ci/kit-pins.txt. The agent job's runtime compare (plugin.json of the KIT_SHA checkout against the record)
# stays the online backstop against a mistyped table line.
#
# Usage: scripts/ci/kit-pin.sh [<kit-record.json> [<kit-pins.txt> [<workflow.yml>]]]
#   Defaults (relative to this script's repo root): .teamwright/installed.json, scripts/ci/kit-pins.txt,
#   .github/workflows/teamwright-agent.yml.
#   - version = the record's .["@kit"].version.
#   - The table holds "<version> <commit>" lines (blank and # lines ignored, version compared whole); exactly
#     one line for the version.
#   - The workflow holds exactly one ^[[:space:]]*KIT_SHA: line (a comment does not count), equal to the
#     table's commit.
# Exit 0: one "ok" line on stdout. Exit 1: a mismatch, message on stderr, nothing on stdout. Exit 2: more than
# three arguments, an unreadable file, or a record without a kit version.
# Host bash, jq and awk; offline.
set -uo pipefail

name="kit-pin"
[ "$#" -le 3 ] || { echo "usage: $name [<kit-record.json> [<kit-pins.txt> [<workflow.yml>]]]" >&2; exit 2; }
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)" || { echo "$name: cannot find the repo root" >&2; exit 2; }
record="${1:-$root/.teamwright/installed.json}"
pins="${2:-$root/scripts/ci/kit-pins.txt}"
workflow="${3:-$root/.github/workflows/teamwright-agent.yml}"

for f in "$record" "$pins" "$workflow"; do
  [ -f "$f" ] && [ -r "$f" ] || { echo "$name: cannot read $f" >&2; exit 2; }
done

version="$(jq -r '.["@kit"].version // empty | strings' "$record" 2>/dev/null)" ||
  { echo "$name: $record is not a JSON kit record" >&2; exit 2; }
[ -n "$version" ] || { echo "$name: $record has no @kit.version" >&2; exit 2; }

# Table: the commits of every non-comment line whose first word is exactly the version.
commits="$(awk -v v="$version" '/^[[:space:]]*(#|$)/ { next } $1 == v { print ($2 == "" ? "-" : $2) }' "$pins")" ||
  { echo "$name: cannot read $pins" >&2; exit 2; }
n_commits="$(grep -c . <<<"$commits")"
if [ "$n_commits" -eq 0 ]; then
  echo "$name: kit $version (installed) has no line in $pins; add '$version <commit>' from" \
    "git ls-remote https://github.com/smykov/teamwright.git 'refs/tags/v$version^{}'" >&2
  exit 1
fi
if [ "$n_commits" -gt 1 ]; then
  echo "$name: kit $version has $n_commits lines in $pins (want exactly one)" >&2
  exit 1
fi
want="$commits"

# Workflow: exactly one KIT_SHA: line outside comments.
lines="$(grep -E '^[[:space:]]*KIT_SHA:' "$workflow")"
n_lines="$(grep -c . <<<"$lines")"
if [ "$n_lines" -ne 1 ]; then
  echo "$name: $workflow has $n_lines KIT_SHA: lines (want exactly one)" >&2
  exit 1
fi
got="$(sed -E 's/^[[:space:]]*KIT_SHA:[[:space:]]*//; s/[[:space:]]+$//; s/^"(.*)"$/\1/; s/^'"'"'(.*)'"'"'$/\1/' <<<"$lines")"

if [ "$got" != "$want" ]; then
  echo "$name: kit $version (installed) is commit $want in $pins, but KIT_SHA in $workflow is $got" >&2
  exit 1
fi
printf 'ok kit %s KIT_SHA %s\n' "$version" "$got"
