#!/usr/bin/env bash
# Self-test of the mutant-catalog tripwire (T-275, rca class mutant-catalog-drift, decisions #412 Q1 (a)).
# `make check-mutant-catalogs` (the developer wires it into `check:` and `.PHONY`).
#
# Interface assumptions (the developer builds to these):
#   scripts/ci/mutant-catalogs.sh [--baseline <file>] [<root>]
#     <root>      the tree to scan; default: the repository root (the script's ../..).
#     --baseline  default: <root>/scripts/ci/mutant-catalog-stale.txt. Lines `T-NNN/<entry>` (<entry> = the
#                 .mutant file name without `.mutant`); blank lines and `#` lines are ignored.
#     Scans every top-level <root>/docs/tasks/*.mutants/*.mutant. Not scanned: subdirectories (`retired/`),
#     files not ending in `.mutant` (`test-command`, `PLANNED-MUTANTS.txt`). Parses each entry as
#     scripts/tw-mutants does (fields, then text between `--- old` / `--- new` / `--- end`, not stripped, `#`
#     lines inside a block are text) and skips an entry whose `equivalent:` is non-empty after parsing.
#     An entry is a problem when it does not parse, its `file:` is not readable under <root>, or its old text
#     occurs a number of times other than 1. Every problem is one line on stdout or stderr, nothing is
#     stopped at the first:
#       T-NNN <entry> <file>: found <N> times            (N is 0 or 2 or more)
#       T-NNN <entry> <file>: not readable ...           (the `file:` of the entry is missing)
#       T-NNN <entry> docs/tasks/T-NNN.mutants/<entry>.mutant: <reason>   (no parse; reason has `unknown line`
#                                                          for an unknown field such as `expected:`, and
#                                                          `--- end` for a block that is not closed)
#     An entry listed in the baseline is allowed to be a problem (no line); a listed entry that applies is
#     reported as `T-NNN/<entry>: applies; remove it from the baseline`. The baseline is matched on task and
#     entry together. Exit 1 when any line was printed, 0 otherwise. On the repository itself, with the real
#     baseline, it exits 0 (the developer generates the baseline at the implementing commit).
#
# Fixtures: scripts/ci/fixtures/mutant-catalogs/<case>/ holds only what differs: docs/tasks/<ID>.mutants/*,
# src/*, baseline.txt. The harness copies a case to a temporary root and adds `test-command` to each catalog
# and src/a.txt ("alpha\nbeta\n") when the case has none.
#
# The harness checks itself: fixture ground truth against scripts/tw-mutants --check (the parse reference),
# a reference checker must pass every case, wrong checkers must each fail some case, and a mutation that
# changed nothing is itself a FAIL.
#
# Usage: scripts/ci/mutant-catalogs.test.sh   (host bash, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
chk=scripts/ci/mutant-catalogs.sh
fx=scripts/ci/fixtures/mutant-catalogs
command -v python3 >/dev/null 2>&1 || { echo "mutant-catalogs.test: cannot run: no python3" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "mutant-catalogs.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/empty"
: > "$tmp/empty-baseline"

failed=0
passed=0
fail() {
  echo "FAIL $1" >&2
  [ -z "${2:-}" ] || sed 's/^/       | /' <<<"$2" >&2
  failed=$((failed + 1))
}
pass() {
  echo "ok   $1"
  passed=$((passed + 1))
}
expect() {
  local label="$1"
  shift
  if "$@"; then pass "$label"; else fail "$label"; fi
}

CASES="apply missing-text twice missing-file unknown-field equivalent blank-and-hash retired-and-others baselined-stale baselined-applies baseline-task-scoped all-reported no-guarantee no-end not-utf8"
# ground truth of scripts/tw-mutants --check per fixture task: 0 = loads, 2 = refuses the catalog, 1 = crashes (not UTF-8)
TW_TRUTH="T-901:0 T-902:2 T-903:2 T-904:2 T-905:2 T-906:0 T-907:0 T-908:0 T-909:2 T-910:0 T-911:2 T-912:2 T-913:2 T-914:2 T-915:2 T-916:2 T-917:1"

# materialise <case> <dest>: a root the checker can scan; sets BASELINE
materialise() {
  local c="$1" d="$2" cat
  rm -rf "$d"
  mkdir -p "$d"
  cp -R "$fx/$c/." "$d/"
  [ -f "$d/src/a.txt" ] || { mkdir -p "$d/src"; printf 'alpha\nbeta\n' > "$d/src/a.txt"; }
  for cat in "$d"/docs/tasks/*.mutants; do
    [ -d "$cat" ] && echo "cargo test -p fixture" > "$cat/test-command"
  done
  # not-utf8: the fixture is text (the commit hooks read diffs as UTF-8); the invalid bytes are appended here
  [ "$c" != not-utf8 ] || printf '\377\376\n' >> "$d/docs/tasks/T-917.mutants/01-binary.mutant"
  BASELINE="$d/baseline.txt"
  [ -f "$BASELINE" ] || BASELINE="$tmp/empty-baseline"
}

# ---- fixtures exist ---------------------------------------------------------------------------------------------------
for c in $CASES; do
  expect "fixture $fx/$c exists" test -d "$fx/$c"
done

# ---- fixture ground truth: scripts/tw-mutants --check (the parse reference) -----------------------------------------------
tw_check() { # <case> <task> -> rc
  local c="$1" t="$2"
  materialise "$c" "$tmp/tw-root-$c"
  rm -rf "$tmp/tw-tree-$c"
  cp -R "$tmp/tw-root-$c" "$tmp/tw-tree-$c"
  (cd "$tmp/empty" && TEAMWRIGHT_ROOT="$tmp/tw-root-$c" TEAMWRIGHT_CONFIG="$root/.teamwright/config.yml" \
    bash "$root/scripts/tw-mutants" core "$t" --tree "$tmp/tw-tree-$c" --check > "$tmp/tw-out-$c-$t" 2>&1)
}
tw_ok=1
for c in $CASES; do
  for d in $fx/$c/docs/tasks/*.mutants; do
    t="$(basename "$d" .mutants)"
    want="$(tr ' ' '\n' <<<"$TW_TRUTH" | grep "^$t:" | cut -d: -f2)"
    tw_check "$c" "$t"
    rc=$?
    if [ "$rc" = "$want" ]; then
      pass "ground truth: tw-mutants --check $t ($c) exits $want"
    else
      fail "ground truth: tw-mutants --check $t ($c) exits $rc, want $want (a fixture is wrong, or tw-mutants cannot run here)" "$(cat "$tmp/tw-out-$c-$t")"
      tw_ok=0
    fi
  done
done

# ---- expectations per case --------------------------------------------------------------------------------------------
# case_why <case> <rc> <out>: prints why the result differs from the contract, nothing when it matches
case_why() {
  local c="$1" rc="$2" out="$3" wantrc=1 n=-1 why="" r
  local -a has=() hasnt=()
  case "$c" in
    apply | equivalent | blank-and-hash | retired-and-others | baselined-stale) wantrc=0; n=0 ;;
    missing-text) has=('^T-902 01-gone src/a\.txt: found 0 times$'); n=1 ;;
    twice) has=('^T-903 01-dup src/a\.txt: found 2 times$'); n=1 ;;
    missing-file) has=('^T-904 01-nofile src/nope\.txt: .*not readable'); n=1 ;;
    unknown-field) has=('^T-905 01-expected docs/tasks/T-905\.mutants/01-expected\.mutant: .*unknown line'); n=1 ;;
    baselined-applies) has=('^T-910/01-ok: .*remove it from the baseline$'); n=1 ;;
    baseline-task-scoped) has=('^T-914 01-same src/a\.txt: found 0 times$'); hasnt=('T-913'); n=1 ;;
    all-reported)
      has=('^T-911 01-zero src/b\.txt: found 0 times$' '^T-911 02-two src/a\.txt: found 2 times$'
        '^T-911 03-nofile src/nope\.txt: .*not readable' '^T-912 01-expected docs/tasks/T-912\.mutants/01-expected\.mutant: .*unknown line')
      hasnt=('04-listed' '05-ok'); n=4 ;;
    no-guarantee) has=('^T-915 01-noguar docs/tasks/T-915\.mutants/01-noguar\.mutant: '); n=1 ;;
    not-utf8) has=('^T-917 01-binary docs/tasks/T-917\.mutants/01-binary\.mutant: '); n=1 ;;
    no-end) has=('^T-916 01-noend docs/tasks/T-916\.mutants/01-noend\.mutant: .*--- end'); n=1 ;;
  esac
  [ "$rc" = "$wantrc" ] || why="exit $rc, want $wantrc"
  for r in ${has[@]+"${has[@]}"}; do
    [ -n "$why" ] || { grep -q -E -- "$r" <<<"$out" || why="no line matching /$r/"; }
  done
  for r in ${hasnt[@]+"${hasnt[@]}"}; do
    [ -n "$why" ] || { ! grep -q -E -- "$r" <<<"$out" || why="a line matches /$r/ but must not"; }
  done
  if [ -z "$why" ] && [ "$n" -ge 0 ]; then
    [ "$(grep -c '^T-' <<<"$out")" = "$n" ] || why="want exactly $n report line(s) starting 'T-', got $(grep -c '^T-' <<<"$out")"
  fi
  echo "$why"
}

# run_cases <runner> <checker> <prefix> <report|quiet>: sets cases_bad (cases that differ)
run_cases() {
  local runner="$1" checker="$2" pfx="$3" mode="$4" c out rc why
  cases_bad=0
  for c in $CASES; do
    materialise "$c" "$tmp/r-$pfx-$c"
    out="$(cd "$tmp/empty" && $runner "$checker" --baseline "$BASELINE" "$tmp/r-$pfx-$c" 2>&1)"
    rc=$?
    why="$(case_why "$c" "$rc" "$out")"
    if [ -n "$why" ]; then
      cases_bad=$((cases_bad + 1))
      [ "$mode" = report ] && fail "checker, $c: $why" "$out"
    else
      [ "$mode" = report ] && pass "checker, $c"
    fi
  done
}

# ---- the checker under test -------------------------------------------------------------------------------------------
if [ -f "$chk" ]; then
  run_cases bash "$root/$chk" real report
else
  fail "$chk: missing (the developer creates it; see the interface assumptions at the top of $0)"
fi

# agreement with tw-mutants: with an empty baseline, the checker reports a task iff tw-mutants refuses its catalog
agree() { # <case> <task>
  local c="$1" t="$2" out n
  materialise "$c" "$tmp/ag-$c"
  out="$(cd "$tmp/empty" && bash "$root/$chk" --baseline "$tmp/empty-baseline" "$tmp/ag-$c" 2>&1)"
  n="$(grep -c -E "^$t[ /]" <<<"$out")"
  tw_check "$c" "$t"
  if [ $? -eq 0 ]; then [ "$n" = 0 ]; else [ "$n" -ge 1 ]; fi
}
for c in $CASES; do
  for d in $fx/$c/docs/tasks/*.mutants; do
    t="$(basename "$d" .mutants)"
    if [ -f "$chk" ]; then
      expect "agreement with tw-mutants --check: $t ($c)" agree "$c" "$t"
    else
      fail "agreement with tw-mutants --check: $t ($c): $chk missing"
    fi
  done
done

# the repository itself, with its real baseline (the developer generates scripts/ci/mutant-catalog-stale.txt)
real_tree() {
  local out
  out="$(cd "$root" && bash "$chk" 2>&1)"
  rc=$?
  [ "$rc" = 0 ] || { fail "real tree: $chk exits $rc, want 0 (every entry applies or is in scripts/ci/mutant-catalog-stale.txt)" "$(head -n 20 <<<"$out")"; return 1; }
  [ -z "$out" ] || { fail "real tree: exit 0 but output" "$(head -n 20 <<<"$out")"; return 1; }
  return 0
}
if [ -f "$chk" ]; then
  real_tree && pass "real tree: the checker passes on the repository with its baseline"
else
  fail "real tree: $chk missing"
fi
expect "scripts/ci/mutant-catalog-stale.txt exists and is sorted" bash -c 'f=scripts/ci/mutant-catalog-stale.txt; [ -f "$f" ] && LC_ALL=C sort -c "$f"'

# ---- harness self-check: a reference checker passes every case, wrong ones fail some ---------------------------------------
cat > "$tmp/ref.py" <<'REF'
import glob, os, sys
sys.dont_write_bytecode = True
FIELDS = ("guarantee", "file", "added_by", "test", "equivalent")
args = sys.argv[1:]
bl = None
root = None
while args:
    a = args.pop(0)
    if a == "--baseline":
        bl = args.pop(0)
    else:
        root = a
bad = 0
def rep(msg):
    global bad
    print(msg)
    bad += 1
def read_base(p):
    out = set()
    if os.path.exists(p):
        for l in open(p, encoding="utf-8"):
            l = l.strip()
            if l and not l.startswith("#"):
                out.add(l)
    return out
base = read_base(bl)
def parse(path):
    m, block, buf = {}, None, []
    for line in open(path, encoding="utf-8").read().split("\n"):
        if line.strip() in ("--- old", "--- new", "--- end"):
            if block:
                m[block] = "\n".join(buf)
            block, buf = {"--- old": "old", "--- new": "new", "--- end": None}[line.strip()], []
            continue
        if block: buf.append(line)
        elif line.strip() and not line.startswith("#"):
            k, sep, v = line.partition(":")
            if not sep or k.strip() not in FIELDS:
                raise ValueError("unknown line %r" % line)
            m[k.strip()] = v.strip()
    if block is not None: raise ValueError("no --- end after --- %s" % block)
    for k in ("guarantee", "file", "old", "new"):
        if k not in m or (k != "new" and not m[k]):
            raise ValueError("%s missing" % k)
    if m["old"] == m["new"]:
        raise ValueError("new text equals old text")
    return m
pat = "docs/tasks/*.mutants/*.mutant"
for path in sorted(glob.glob(os.path.join(root, pat), recursive=True)):
    rel = os.path.relpath(path, root)
    task = rel.split("/")[2][:-len(".mutants")]
    name = os.path.basename(path)[:-len(".mutant")]
    key = task + "/" + name
    why = None
    shown = rel
    try:
        m = parse(path)
        if m.get("equivalent"):
            continue
        shown = os.path.normpath(m["file"])
        try:
            text = open(os.path.join(root, shown), encoding="utf-8").read()
        except OSError as e:
            why = "not readable: %s" % e.strerror
        else:
            k = text.count(m["old"])
            if k != 1:
                why = "found %d times" % k
    except ValueError as e:
        why = str(e)
    if key in base:
        if why is None: rep("%s: applies; remove it from the baseline" % key)
        continue
    if why is not None:
        rep("%s %s %s: %s" % (task, name, shown, why))
sys.exit(1 if bad else 0)
REF
run_cases "python3 -I" "$tmp/ref.py" ref quiet
expect "harness self-check: the reference checker passes every case (bad: $cases_bad)" test "$cases_bad" = 0
wrong() { # <name> <old> <new> [<old> <new>]...: the reference with substitutions
  local name="$1" ref old new
  shift
  ref="$(cat "$tmp/ref.py")"
  while [ $# -ge 2 ]; do
    old="$1"; new="$2"; shift 2
    ref="${ref//"$old"/"$new"}"
  done
  printf '%s\n' "$ref" > "$tmp/w-$name.py"
  if cmp -s "$tmp/ref.py" "$tmp/w-$name.py"; then fail "wrong checker $name did not apply (the mutation changed nothing)"; return; fi
  run_cases "python3 -I" "$tmp/w-$name.py" "w-$name" quiet
  if [ "$cases_bad" -gt 0 ]; then pass "harness self-check: wrong checker $name fails $cases_bad case(s)"; else fail "harness self-check: wrong checker $name passes every case (cases toothless)"; fi
}
wrong stop-at-first 'bad += 1' 'sys.exit(1)'
wrong strip-blank-lines 'm[block] = "\n".join(buf)' 'm[block] = "\n".join(buf).strip("\n")'
wrong skip-hash-in-block 'if block: buf.append(line)' 'if block and not line.startswith("#"): buf.append(line)'
wrong descend-into-retired 'pat = "docs/tasks/*.mutants/*.mutant"' 'pat = "docs/tasks/*.mutants/**/*.mutant"'
wrong ignore-baselined-applying 'if why is None: rep("%s: applies; remove it from the baseline" % key)' 'pass'
wrong accept-twice 'if k != 1:' 'if k == 0:'
wrong unknown-field-ignored 'if not sep or k.strip() not in FIELDS:' 'if not sep:'
wrong swallow-missing-file 'why = "not readable: %s" % e.strerror' 'why = None'
wrong baseline-by-entry-name 'out.add(l)' 'out.add(l.split("/")[-1])' 'key = task + "/" + name' 'key = name'
wrong ignore-baseline 'if key in base:' 'if False:'
wrong accept-unclosed-block 'if block is not None: raise' 'if False: raise'
wrong accept-missing-guarantee 'for k in ("guarantee", "file", "old", "new"):' 'for k in ("file", "old", "new"):'

# ---- summary ----------------------------------------------------------------------------------------------------------
if [ "$failed" -gt 0 ]; then
  echo "mutant-catalogs.test: FAIL: $failed case(s) differ, $passed as expected (T-275)" >&2
  exit 1
fi
echo "mutant-catalogs.test: ok: $passed cases as expected"
