#!/usr/bin/env bash
# Self-test of the contour's session-cost step (T-280, decisions #398, option A: log, step summary and
# $OUT/cost.txt; contour-upload.yml stays unchanged). `make check-contour-cost`.
#
# Interface assumptions (the developer builds to these):
#   scripts/ci/contour-cost.yml (owned copy of the step "      - name: Session cost" of
#   .github/workflows/teamwright-agent.yml)
#     - Line 1 is `      - name: Session cost`, a line `        if: always()`, and a block scalar `        run: |`
#       whose body (10 spaces of indent) is run here as `bash -e <body>` with OUT, GITHUB_STEP_SUMMARY set. It
#       holds no token and runs no script of the tree (no `scripts/`, no `secrets.`).
#     - It reads the last `type: result` event of $OUT/session.jsonl (lines that are not JSON are skipped) and
#       prints exactly one line starting `Session cost: `: `Session cost: <n> USD` when its total_cost_usd is a JSON
#       number, else `Session cost: unknown (<reason>)`, never `Session cost: 0` for an absent, null or non-numeric
#       value. The same line is appended to $GITHUB_STEP_SUMMARY and written to $OUT/cost.txt ($OUT is created when
#       missing). It always exits 0.
#   .github/workflows/teamwright-agent.yml holds the line `      - name: Session cost` exactly once; from it, for the
#   length of the copy, the lines equal the copy byte for byte; an empty line follows; the step lies after
#   `      - name: The stage` and before `      - name: Did the stage commit?`.
#
# The harness checks itself: a reference body must pass every case and wrong bodies (0 for unknown, first result,
# no cost.txt, non-zero exit) must fail some; placement mutations of the workflow must be refused. A mutation that
# changed nothing is itself a FAIL.
#
# Usage: scripts/ci/contour-cost.test.sh   (host bash, jq, awk)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
wf=.github/workflows/teamwright-agent.yml
yml=scripts/ci/contour-cost.yml
command -v jq >/dev/null 2>&1 || { echo "contour-cost.test: cannot run: no jq" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "contour-cost.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/empty"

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
need() {
  local f="$1" label="$2"
  shift 2
  if [ ! -f "$f" ]; then
    fail "$label: missing $f (the developer creates it; see the interface assumptions at the top of $0)"
  else
    expect "$label" "$@"
  fi
}

# ---- placement in the workflow ---------------------------------------------------------------------------------------
T_STEP='      - name: Session cost'
T_STAGE='      - name: The stage'
T_COMMITS='      - name: Did the stage commit?'
lineno() { grep -n -x -F -- "$2" "$1" | cut -d: -f1; }
# placement_ok <workflow> <copy>
placement_ok() {
  local w="$1" c="$2" n s k len
  [ -f "$w" ] && [ -f "$c" ] || return 1
  [ "$(grep -c -x -F -- "$T_STEP" "$w")" = 1 ] || return 1
  [ "$(grep -c -x -F -- "$T_STAGE" "$w")" = 1 ] || return 1
  [ "$(grep -c -x -F -- "$T_COMMITS" "$w")" = 1 ] || return 1
  n="$(lineno "$w" "$T_STEP")"
  s="$(lineno "$w" "$T_STAGE")"
  k="$(lineno "$w" "$T_COMMITS")"
  len="$(wc -l < "$c" | tr -d ' ')"
  [ "$len" -gt 3 ] || return 1
  cmp -s <(sed -n "${n},$((n + len - 1))p" "$w") "$c" || return 1
  [ -z "$(sed -n "$((n + len))p" "$w")" ] && [ "$(sed -n "$((n + len))p" "$w" | wc -c | tr -d ' ')" = 1 ] || return 1
  [ "$s" -lt "$n" ] && [ "$n" -lt "$k" ] || return 1
  return 0
}
need "$yml" "$yml: line 1 is the step title '$T_STEP'" test "$(head -n 1 "$yml" 2>/dev/null)" = "$T_STEP"
need "$yml" "$yml: if: always()" grep -q -x -F '        if: always()' "$yml"
need "$wf" "$wf: the step '$T_STEP' occurs exactly once" test "$(grep -c -x -F -- "$T_STEP" "$wf")" = 1
need "$yml" "$wf holds $yml byte for byte from the step line, an empty line follows, the step lies between '$T_STAGE' and '$T_COMMITS'" \
  placement_ok "$wf" "$yml"

# Mutations of the workflow: each must be refused by placement_ok (and must change the file).
if placement_ok "$wf" "$yml"; then
  wmut() { # <name> <awk program>
    awk "$2" "$wf" > "$tmp/wf-$1.yml"
    if cmp -s "$wf" "$tmp/wf-$1.yml"; then fail "workflow fixture $1 did not apply (the mutation changed nothing)"; return; fi
    if placement_ok "$tmp/wf-$1.yml" "$yml"; then fail "workflow fixture $1 accepted by placement_ok (placement check toothless)"; else pass "workflow fixture $1 refused"; fi
  }
  len="$(wc -l < "$yml" | tr -d ' ')"
  # after-commits: drop the step block, re-insert it right before "Push task/<ID>"
  wmut after-commits "BEGIN{L=$len} /^      - name: Session cost\$/{skip=L; blk=\"\"} skip>0{blk=blk \$0 \"\\n\"; skip--; if(skip==0) getline; next} /^      - name: Push task\/<ID>/{printf \"%s\\n\", blk} {print}"
  wmut changed-byte "BEGIN{L=$len} /^        if: always\\(\\)\$/ && f==0 && seen{ sub(/always\\(\\)/, \"success()\"); f=1 } /^      - name: Session cost\$/{seen=1} {print}"
  wmut duplicated "BEGIN{L=$len} {print} /^      - name: Session cost\$/{print \"      - name: Session cost\"}"
  wmut no-blank "BEGIN{L=$len} /^      - name: Session cost\$/{skip=L} skip>0{print; skip--; if(skip==0){getline; if(\$0!=\"\") print} next} {print}"
else
  fail "workflow placement mutation self-checks need the real placement to pass first"
fi

# ---- the run: body -------------------------------------------------------------------------------------------------
rep_body() { awk '/^        run: \|[-+]?$/ { r = 1; next } r { if ($0 ~ /^          /) print substr($0, 11); else if ($0 ~ /^ *$/) print ""; else exit }' "$1" 2>/dev/null; }
need "$yml" "$yml: the run: body has a body, runs no script of the tree ('scripts/') and holds no token" \
  bash -c '[ -n "$1" ] && ! grep -q -F "scripts/" <<<"$1" && ! grep -q -i -E "secrets\.|token" <<<"$1"' _ "$(rep_body "$yml")"

R1='{"type":"system","subtype":"init","session_id":"s-fake-1"}'
A1='{"type":"assistant","message":{"content":[]}}'
CASES="ok-single ok-last-of-two ok-events-after ok-garbage-mixed ok-integer nofile nodir empty no-result truncated field-missing last-lacks-field null string garbage-only"
fixture() { # <case>: the stream on stdout; "NOFILE" for none
  case "$1" in
    ok-single) printf '%s\n%s\n' "$R1" '{"type":"result","subtype":"success","total_cost_usd":0.4519734}' ;;
    ok-last-of-two) printf '%s\n%s\n%s\n' '{"type":"result","total_cost_usd":0.1}' "$A1" '{"type":"result","total_cost_usd":2.900822}' ;;
    ok-events-after) printf '%s\n%s\n%s\n' "$R1" '{"type":"result","total_cost_usd":1.25}' "$A1" ;;
    ok-garbage-mixed) printf '%s\n%s\n%s\n%s\n%s\n' 'not json at all' "$R1" '{"type":"result","total_cost_usd":0.75}' '{"type":"assis' '[1,2' ;;
    ok-integer) printf '%s\n' '{"type":"result","total_cost_usd":3}' ;;
    nofile | nodir) echo NOFILE ;;
    empty) : ;;
    no-result) printf '%s\n%s\n' "$R1" "$A1" ;;
    truncated) printf '%s\n%s\n%s' "$R1" "$A1" '{"type":"result","total_cost_usd":0.' ;;
    field-missing) printf '%s\n%s\n' "$R1" '{"type":"result","subtype":"success"}' ;;
    last-lacks-field) printf '%s\n%s\n' '{"type":"result","total_cost_usd":0.5}' '{"type":"result","subtype":"error_max_turns"}' ;;
    null) printf '%s\n' '{"type":"result","total_cost_usd":null}' ;;
    string) printf '%s\n' '{"type":"result","total_cost_usd":"0.45"}' ;;
    garbage-only) printf '%s\n%s\n' 'oops' '{{{' ;;
  esac
}
want() { # <case>: the expected value: a number text or "unknown"
  case "$1" in
    ok-single) echo 0.4519734 ;; ok-last-of-two) echo 2.900822 ;; ok-events-after) echo 1.25 ;;
    ok-garbage-mixed) echo 0.75 ;; ok-integer) echo 3 ;; *) echo unknown ;;
  esac
}
# run_cases <body file> <prefix> <report|quiet>: sets cases_bad (count of cases that differ).
run_cases() {
  local body="$1" pfx="$2" mode="$3" n d fx w out rc line why
  cases_bad=0
  for n in $CASES; do
    d="$tmp/c-$pfx-$n"
    mkdir -p "$d"
    : > "$d/summary"
    fx="$(fixture "$n"; echo x)"
    fx="${fx%x}"
    if [ "$fx" != $'NOFILE\n' ]; then
      mkdir -p "$d/out"
      printf '%s' "$fx" > "$d/out/session.jsonl"
    elif [ "$n" = nofile ]; then
      mkdir -p "$d/out"
    fi
    (cd "$tmp/empty" && env OUT="$d/out" GITHUB_STEP_SUMMARY="$d/summary" bash -e "$body" > "$d/stdout" 2> "$d/stderr")
    rc=$?
    w="$(want "$n")"
    why=""
    [ "$rc" = 0 ] || why="exit $rc, want 0"
    if [ -z "$why" ]; then
      [ "$(grep -c '^Session cost: ' "$d/stdout")" = 1 ] || why="want exactly one 'Session cost: ' line on stdout"
    fi
    if [ -z "$why" ]; then
      line="$(grep '^Session cost: ' "$d/stdout")"
      if [ "$w" = unknown ]; then
        grep -q -E '^Session cost: unknown \(.+\)$' <<<"$line" || why="want 'Session cost: unknown (<reason>)', got '$line'"
      else
        [ "$line" = "Session cost: $w USD" ] || why="want 'Session cost: $w USD', got '$line'"
      fi
    fi
    if [ -z "$why" ]; then
      [ "$(grep -c -x -F -- "$line" "$d/summary")" = 1 ] || why="step summary does not hold the line exactly once"
    fi
    if [ -z "$why" ]; then
      [ "$(grep -c -x -F -- "$line" "$d/out/cost.txt" 2>/dev/null)" = 1 ] || why="\$OUT/cost.txt does not hold the line exactly once"
    fi
    if [ -n "$why" ]; then
      cases_bad=$((cases_bad + 1))
      [ "$mode" = report ] && fail "cost step, $n: $why" "$(cat "$d/stdout" "$d/stderr" 2>/dev/null)"
    else
      [ "$mode" = report ] && pass "cost step, $n: ${line}"
    fi
  done
}

if [ -f "$yml" ] && [ -n "$(rep_body "$yml")" ]; then
  rep_body "$yml" > "$tmp/real.sh"
  run_cases "$tmp/real.sh" real report
else
  fail "cost step run: body: missing or empty run: body in $yml (the developer creates it)"
fi

# ---- harness self-check: a reference body passes every case, wrong bodies fail some --------------------------------
cat > "$tmp/ref.sh" <<'REF'
mkdir -p "$OUT"
f="$OUT/session.jsonl"
v="$(jq -R -r 'fromjson? | select(type=="object" and .type=="result") | if (.total_cost_usd|type)=="number" then "N \(.total_cost_usd)" else "X" end' "$f" 2>/dev/null | tail -n 1)" || true
case "$v" in
  "N "*) line="Session cost: ${v#N } USD" ;;
  X) line="Session cost: unknown (no numeric total_cost_usd)" ;;
  *) line="Session cost: unknown (no result event)" ;;
esac
echo "$line"
echo "$line" >> "$GITHUB_STEP_SUMMARY"
echo "$line" > "$OUT/cost.txt"
exit 0
REF
run_cases "$tmp/ref.sh" ref quiet
expect "harness self-check: the reference body passes every case (bad: $cases_bad)" test "$cases_bad" = 0
wrong() { # <name> <bash substitution old> <new>
  local ref old="$2" new="$3"
  ref="$(cat "$tmp/ref.sh")"
  printf '%s\n' "${ref//"$old"/"$new"}" > "$tmp/w-$1.sh"
  if cmp -s "$tmp/ref.sh" "$tmp/w-$1.sh"; then fail "wrong body $1 did not apply (the mutation changed nothing)"; return; fi
  run_cases "$tmp/w-$1.sh" "w-$1" quiet
  if [ "$cases_bad" -gt 0 ]; then pass "harness self-check: wrong body $1 fails $cases_bad case(s)"; else fail "harness self-check: wrong body $1 passes every case (cases toothless)"; fi
}
wrong zero-for-bad-value 'Session cost: unknown (no numeric total_cost_usd)' 'Session cost: 0 USD'
wrong zero-for-no-result 'Session cost: unknown (no result event)' 'Session cost: 0 USD'
wrong first-result 'tail -n 1' 'head -n 1'
wrong no-cost-file 'echo "$line" > "$OUT/cost.txt"' ':'
wrong no-summary 'echo "$line" >> "$GITHUB_STEP_SUMMARY"' ':'
wrong exit-nonzero 'exit 0' 'exit 1'

# ---- summary --------------------------------------------------------------------------------------------------------
if [ "$failed" -gt 0 ]; then
  echo "contour-cost.test: FAIL: $failed case(s) differ, $passed as expected (T-280)" >&2
  exit 1
fi
echo "contour-cost.test: ok: $passed cases as expected"
