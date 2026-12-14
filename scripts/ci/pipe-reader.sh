#!/usr/bin/env bash
# T-234 (rca, recurrence of T-181; F-035, class pipefail-early-reader; decisions #387): no shell source in
# scripts/ci, scripts/hooks or scripts/licenses pipes into an early-exit reader. Under pipefail a reader
# that stops before EOF sends SIGPIPE (141) to a writer that still writes, and the pipeline's status turns
# a true match into a failure (or, under ! or || exit 0, a failure into a pass) at random. Such a reader
# takes its input only from a file or a here-string.
#
# The rule is lexical (decides_on in docs/tasks/T-234.md); it reads text, not shell grammar:
#   - A line whose first non-blank character is # is skipped, and never starts a join.
#   - A pipe character directly after a backslash is escaped: never a shell pipe (a \| in a grep, sed or
#     awk pattern). The rule looks at one character only, so \\| (escaped backslash, then a real pipe)
#     also reads as escaped.
#   - A line ending in a single pipe (not || and not \|) or in a backslash is joined with the next line;
#     a hit is named at the first line of the joined text.
#   - Every single pipe (a pipe character, not escaped, with no pipe next to it) starts a stage, running
#     to the next single pipe. An unescaped pipe inside a quoted regex is still a pipe; text inside
#     bash -c quotes counts.
#   - A stage is an early-exit reader when its command word (after { ( ! command exec and NAME=value
#     words) is: grep / egrep / fgrep whose leading options hold a short cluster with q, m, l or L, or
#     --quiet, --silent, --max-count, --files-with-matches, --files-without-match; head; read; awk with
#     the word exit in the stage; sed with a q or Q command.
# File set: every regular file under the three trees (recursive) whose name ends in .sh or whose first
# line is a #! line naming bash or sh, minus this checker's own fixture dir scripts/ci/fixtures/pipe-reader/.
# Not caught (review-only residuals): a pipe hidden in a variable or eval, a reader reached through a
# function name (x then a pipe into f, where f runs grep -q), grep options after the pattern.
#
# Usage: scripts/ci/pipe-reader.sh [<root>]   (default: the repo root two levels above this script)
# Exit 0: no hit, no output. Exit 1: one "<path>:<line>: ..." per hit (path relative to <root>).
# Exit 3: cannot run (<root> or a tree missing, find or awk failed); never a pass.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
root="${1:-$here}"
root="${root%/}"
cannot_run() { echo "pipe-reader: cannot run: $1" >&2; exit 3; }

[ -d "$root" ] || cannot_run "root $root not found"
for tree in ci hooks licenses; do
  [ -d "$root/scripts/$tree" ] || cannot_run "tree $root/scripts/$tree not found"
done
cd "$root" || cannot_run "cannot enter $root"

list="$(mktemp)" || cannot_run "mktemp failed"
trap 'rm -f "$list"' EXIT
find scripts/ci scripts/hooks scripts/licenses -type f -print0 >"$list" || cannot_run "find failed"
mapfile -d '' all <"$list"

files=()
for f in "${all[@]}"; do
  case "$f" in
    scripts/ci/fixtures/pipe-reader/*) continue ;;
    *.sh) files+=("$f"); continue ;;
  esac
  first=""
  IFS= read -r first <"$f" || [ -n "$first" ] || continue
  if [[ "$first" =~ ^\#!.*[/[:space:]](ba)?sh([[:space:]]|$) ]]; then
    files+=("$f")
  fi
done
[ "${#files[@]}" -gt 0 ] || exit 0

# The awk program writes a pipe in a pattern as [|] so this file passes its own rule.
awk '
function trim(s) { sub(/^[[:space:]]+/, "", s); sub(/[[:space:]]+$/, "", s); return s }
function is_comment(s) { return s ~ /^[[:space:]]*#/ }
# ends_join: the line (trailing blanks cut) ends in a backslash, or in one pipe that is not || or \|.
function ends_join(s,   n) {
  sub(/[[:space:]\r]+$/, "", s)
  n = length(s)
  if (n == 0) return 0
  if (substr(s, n, 1) == "\\") return 1
  if (substr(s, n, 1) != "|") return 0
  if (n > 1 && substr(s, n - 1, 1) == "|") return 0
  if (n > 1 && substr(s, n - 1, 1) == "\\") return 0
  return 1
}
function cut_join(s) {
  sub(/[[:space:]\r]+$/, "", s)
  if (substr(s, length(s), 1) == "\\") s = substr(s, 1, length(s) - 1)
  return s
}
# cmd_word: the token with leading ( { and trailing ) ; quotes and backticks removed.
function cmd_word(t) {
  sub(/^[({]+/, "", t)
  sub(/[);`"\047]+$/, "", t)
  return t
}
function grep_early(toks, n, i,   t, c, j, ch) {
  for (; i <= n; i++) {
    t = toks[i]
    if (t == "--") return 0
    if (substr(t, 1, 2) == "--") {
      if (t == "--quiet" || t == "--silent") return 1
      if (index(t, "--max-count") == 1) return 1
      if (index(t, "--files-with-matches") == 1 || index(t, "--files-without-match") == 1) return 1
      continue
    }
    if (substr(t, 1, 1) != "-" || length(t) < 2) return 0
    c = substr(t, 2)
    for (j = 1; j <= length(c); j++) {
      ch = substr(c, j, 1)
      if (ch == "q" || ch == "m" || ch == "l" || ch == "L") return 1
      if (index("efABCdD", ch) > 0) {
        if (j == length(c)) i++
        break
      }
    }
  }
  return 0
}
function sed_quits(s) {
  return s ~ /(^|[0-9$\/;{}\047"[:space:]])[qQ][0-9]*([;}\047"[:space:]]|$)/
}
# stage_early: the stage text (between two single pipes) starts an early-exit reader.
function stage_early(st,   n, toks, i, w) {
  n = split(st, toks, /[[:space:]]+/)
  i = 1
  if (n >= 1 && toks[1] == "") i = 2
  for (; i <= n; i++) {
    w = toks[i]
    if (w == "{" || w == "(" || w == "!" || w == "&" || w == "command" || w == "exec") continue
    if (w ~ /^[A-Za-z_][A-Za-z0-9_]*=/) continue
    break
  }
  if (i > n) return 0
  w = cmd_word(toks[i])
  if (w == "head" || w == "read") return 1
  if (w == "grep" || w == "egrep" || w == "fgrep") return grep_early(toks, n, i + 1)
  if (w == "awk") return st ~ /(^|[^A-Za-z0-9_])exit([^A-Za-z0-9_]|$)/
  if (w == "sed") { sub(/^[[:space:]]*[^[:space:]]+/, "", st); return sed_quits(st) }
  return 0
}
# check: split the joined text at every single unescaped pipe and test each stage after one.
function check(text, file, line,   n, i, ch, prev, nxt, start, st) {
  n = length(text)
  start = 0
  for (i = 1; i <= n; i++) {
    ch = substr(text, i, 1)
    if (ch != "|") continue
    prev = (i > 1) ? substr(text, i - 1, 1) : ""
    nxt = (i < n) ? substr(text, i + 1, 1) : ""
    if (prev == "\\") continue
    if (prev == "|" || nxt == "|") continue
    if (start > 0) {
      st = substr(text, start, i - start)
      if (stage_early(st)) { report(file, line); return }
    }
    start = i + 1
  }
  if (start > 0 && start <= n) {
    st = substr(text, start)
    if (stage_early(st)) report(file, line)
  }
}
function report(file, line) {
  printf "%s:%d: pipe into an early-exit reader (T-234, F-035): read from a file or a here-string\n", file, line
  hits++
}
function flush() {
  if (joined != "") check(joined, jfile, jline)
  joined = ""
}
FNR == 1 { flush() }
{
  sub(/\r$/, "")
  if (is_comment($0)) next
  if (joined == "") { jfile = FILENAME; jline = FNR; joined = cut_join($0) }
  else joined = joined " " cut_join($0)
  if (!ends_join($0)) flush()
}
END { flush(); exit (hits > 0) ? 1 : 0 }
' "${files[@]}"
rc=$?
case "$rc" in
  0 | 1) exit "$rc" ;;
  *) cannot_run "awk failed (exit $rc)" ;;
esac
