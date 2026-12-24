#!/usr/bin/env bash
# T-279 (docs/tasks/T-279.md; docs/decisions/ci-toolchain.md): the offline tripwire that ties the kit version of
# the project's installed-kit record to KIT_SHA in .github/workflows/teamwright-agent.yml, through the owned table
# scripts/ci/kit-pins.txt. The agent job's runtime compare (plugin.json of the KIT_SHA checkout against the record)
# stays the online backstop against a mistyped table line.
#
# Usage: scripts/ci/kit-pin.sh [<kit-record.json> [<kit-pins.txt> [<workflow.yml>]]]
#        scripts/ci/kit-pin.sh --rev <commit>
#   Defaults (relative to this script's repo root): .teamwright/installed.json, scripts/ci/kit-pins.txt,
#   .github/workflows/teamwright-agent.yml.
#   - version = the record's .["@kit"].version.
#   - The table holds "<version> <commit>" lines (blank and # lines ignored, version compared whole); exactly
#     one line for the version.
#   - The workflow holds exactly one ^[[:space:]]*KIT_SHA: line (a comment does not count), equal to the
#     table's commit.
#   --rev (T-287): the same rules on the three default paths in <commit> (":" = the index), read as git objects
#   of the repository of the current directory, not of the script's own root: scripts/hooks/pre-push checks each
#   pushed tip and pre-commit the index with it, and the contour's push keeps this file outside any repository.
# Exit 0: one "ok" line on stdout. Exit 1: a mismatch, message on stderr, nothing on stdout. Exit 2: more than
# three arguments, --rev without exactly one commit, an unreadable file or git object, or a record without a kit
# version.
# Host bash, jq and awk (git with --rev); offline.
set -uo pipefail

name="kit-pin"
usage() {
  echo "usage: $name [<kit-record.json> [<kit-pins.txt> [<workflow.yml>]]] | $name --rev <commit>" >&2
  exit 2
}
record=.teamwright/installed.json
pins=scripts/ci/kit-pins.txt
workflow=.github/workflows/teamwright-agent.yml

# $record, $pins and $workflow name the sources in the messages; the rules below read only the *_text.
if [ "${1:-}" = "--rev" ]; then
  [ "$#" -eq 2 ] || usage
  rev=""
  if [ "$2" != ":" ]; then
    rev="$(git rev-parse --verify -q --end-of-options "$2^{commit}" 2>/dev/null)" ||
      { echo "$name: cannot read the commit $2 in the repository of $PWD" >&2; exit 2; }
  fi
  record="$rev:$record" pins="$rev:$pins" workflow="$rev:$workflow"
  read_source() { git cat-file blob "$1" 2>/dev/null; }
else
  [ "$#" -le 3 ] || usage
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)" ||
    { echo "$name: cannot find the repo root" >&2; exit 2; }
  record="${1:-$root/$record}" pins="${2:-$root/$pins}" workflow="${3:-$root/$workflow}"
  read_source() { [ -f "$1" ] && cat -- "$1" 2>/dev/null; }
fi
record_text="$(read_source "$record")" || { echo "$name: cannot read $record" >&2; exit 2; }
pins_text="$(read_source "$pins")" || { echo "$name: cannot read $pins" >&2; exit 2; }
workflow_text="$(read_source "$workflow")" || { echo "$name: cannot read $workflow" >&2; exit 2; }

version="$(jq -r '.["@kit"].version // empty | strings' <<<"$record_text" 2>/dev/null)" ||
  { echo "$name: $record is not a JSON kit record" >&2; exit 2; }
[ -n "$version" ] || { echo "$name: $record has no @kit.version" >&2; exit 2; }

# Table: the commits of every non-comment line whose first word is exactly the version.
commits="$(awk -v v="$version" '/^[[:space:]]*(#|$)/ { next } $1 == v { print ($2 == "" ? "-" : $2) }' <<<"$pins_text")" ||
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
lines="$(grep -E '^[[:space:]]*KIT_SHA:' <<<"$workflow_text")"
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
