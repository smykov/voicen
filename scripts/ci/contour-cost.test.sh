#!/usr/bin/env bash
# Self-test of the contour's session-cost step (T-280, decisions #398, option A: log, step summary and
# $OUT/cost.txt; contour-upload.yml stays unchanged). `make check-contour-cost`.
#
# Interface assumptions (the developer builds to these):
#   scripts/ci/contour-cost.yml (owned copy of the step "      - name: Session cost" of
#   .github/workflows/teamwright-agent.yml)
#     - Line 1 is `      - name: Session cost`, a line `        if: always()`, and a block scalar `        run: |`
#       whose body (10 spaces of indent) is run here as `bash -e <body>` under `env -i` with exactly PATH, OUT and
#       GITHUB_STEP_SUMMARY set (plus TEAMWRIGHT_AUTH_MODE in a glm case that names a mode): no variable of the caller's
#       environment reaches the body (T-294), so the body may rely on nothing else.
#     - The whole copy, comments included, holds none of the raw texts `${{`, `secrets`, `token`, `scripts/`,
#       `env:`, `shell:` (any case; T-281, decisions #417 Q1 (b)): a raw, fail-closed absence check (copy_clean, no
#       YAML reader, P-020); with the byte pin it holds for the workflow step too.
#     - It reads the last `type: result` event of $OUT/session.jsonl (lines that are not JSON are skipped) and
#       prints exactly one line starting `Session cost: `: `Session cost: <n> USD` when its total_cost_usd is a JSON
#       number, else `Session cost: unknown (<reason>)`, never `Session cost: 0` for an absent, null or non-numeric
#       value. The same line is appended to $GITHUB_STEP_SUMMARY and written to $OUT/cost.txt ($OUT is created when
#       missing). It always exits 0. A missing jq or a non-zero jq exit on a non-empty stream gives
#       `Session cost: unknown (<a reason naming jq>)` (T-281), not the "no result event" reason.
#   .github/workflows/teamwright-agent.yml holds the line `      - name: Session cost` exactly once; from it, for the
#   length of the copy, the lines equal the copy byte for byte; an empty line follows; the step lies after
#   `      - name: The stage` and before `      - name: Did the stage commit?`.
#
# The harness checks itself: a reference body must pass every case and wrong bodies (0 for unknown, first result,
# no cost.txt, non-zero exit, jq branches dropped) must fail some; placement mutations of the workflow must be
# refused; token mutations of the copy must be refused by copy_clean, and the env:-with-a-secret mutation of the copy
# and the workflow together must pass the byte pin (so the pin alone does not refuse it) and be refused by
# copy_clean. A mutation that changed nothing is itself a FAIL. T-294: the base cases must pass with
# TEAMWRIGHT_AUTH_MODE=glm in the harness's own environment, a wrong body that adds the glm suffix with no mode
# named must fail, and a body run by a case must see only the variables its case names (an env -i oracle).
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
need "$yml" "$yml: the run: body is not empty" test -n "$(rep_body "$yml")"

# ---- the whole copy holds no token, env, shell or tree script (T-281) ------------------------------------------------
# copy_clean <file>: true only when grep read the file and found none of the texts (rc 1); a missing or unreadable
# file (rc 2) or a match (rc 0) refuses. Raw text, any case, comments included; no YAML reader (P-020).
copy_clean() {
  local rc
  [ -f "$1" ] || return 1
  grep -q -i -F -e '${{' -e secrets -e token -e scripts/ -e env: -e shell: -- "$1"
  rc=$?
  [ "$rc" = 1 ]
}
need "$yml" "$yml: no \${{, secrets, token, scripts/, env:, shell: anywhere (any case)" copy_clean "$yml"

# mut_after <in> <out> <anchor line> <text>: <text> (may hold newlines) after the first exact '        if: always()'
# that follows <anchor line>. mut_sub <in> <out> <old line> <new line>: the first exact <old line> replaced.
mut_after() {
  A="$3" INS="$4" awk '$0 == ENVIRON["A"] { s = 1 } s && !d && $0 == "        if: always()" { print; print ENVIRON["INS"]; d = 1; next } { print }' "$1" > "$2"
}
mut_sub() {
  O="$3" N="$4" awk '!d && $0 == ENVIRON["O"] { print ENVIRON["N"]; d = 1; next } { print }' "$1" > "$2"
}
if copy_clean "$yml" && placement_ok "$wf" "$yml"; then
  # Acceptance failure branch: an env: with a secret added to the step and its copy together.
  FB_ENV=$'        env:\n          T: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}'
  mut_after "$yml" "$tmp/cc-fb.yml" "$T_STEP" "$FB_ENV"
  mut_after "$wf" "$tmp/wf-fb.yml" "$T_STEP" "$FB_ENV"
  if cmp -s "$yml" "$tmp/cc-fb.yml" || cmp -s "$wf" "$tmp/wf-fb.yml"; then
    fail "copy fixture env-secret-both did not apply (the mutation changed nothing)"
  else
    expect "copy fixture env-secret-both: the byte pin alone accepts it (copy and workflow changed together)" \
      placement_ok "$tmp/wf-fb.yml" "$tmp/cc-fb.yml"
    if copy_clean "$tmp/cc-fb.yml"; then fail "copy fixture env-secret-both accepted by copy_clean (token check toothless)"; else pass "copy fixture env-secret-both refused by copy_clean"; fi
  fi
  cmut() { # <name> after|sub <arg> [<arg>]
    local name="$1" how="$2"
    shift 2
    if [ "$how" = after ]; then mut_after "$yml" "$tmp/cc-$name.yml" "$T_STEP" "$1"; else mut_sub "$yml" "$tmp/cc-$name.yml" "$1" "$2"; fi
    if cmp -s "$yml" "$tmp/cc-$name.yml"; then fail "copy fixture $name did not apply (the mutation changed nothing)"; return; fi
    if copy_clean "$tmp/cc-$name.yml"; then fail "copy fixture $name accepted by copy_clean (token check toothless)"; else pass "copy fixture $name refused by copy_clean"; fi
  }
  cmut shell-key after '        shell: bash'
  cmut env-key after $'        env:\n          A: b'
  cmut env-github-index after $'        env:\n          G: ${{ github[\'token\'] }}'
  cmut expr-in-if sub '        if: always()' '        if: ${{ always() }}'
  cmut scripts-in-run sub '          mkdir -p "$OUT" || true' $'          mkdir -p "$OUT" || true\n          bash scripts/x || true'
  cmut secrets-upper sub '          exit 0' $'          # SECRETS.X\n          exit 0'
  cmut gh-token-var sub '          exit 0' $'          echo "${GH_TOKEN:-}" > /dev/null\n          exit 0'
  cmut github-token-comment sub '          exit 0' $'          # github.token\n          exit 0'
  # Fail-closed: a missing file and a directory in its place refuse.
  if copy_clean "$tmp/no-such-copy.yml"; then fail "copy_clean accepts a missing file (not fail-closed)"; else pass "copy_clean refuses a missing file"; fi
  if copy_clean "$tmp/empty"; then fail "copy_clean accepts a directory (not fail-closed)"; else pass "copy_clean refuses a directory"; fi
else
  fail "copy token mutation self-checks need the real copy to be clean and placed first"
fi

R1='{"type":"system","subtype":"init","session_id":"s-fake-1"}'
A1='{"type":"assistant","message":{"content":[]}}'
CASES="ok-single ok-last-of-two ok-events-after ok-garbage-mixed ok-integer nofile nodir empty no-result truncated field-missing last-lacks-field null string garbage-only jq-missing jq-fails"
# Per-case PATH (T-281): jq-missing has only what the body needs besides jq (mkdir, tail; bash is run by absolute
# path); jq-fails has a fake jq that exits 5 first on PATH.
mkdir -p "$tmp/bin-nojq" "$tmp/bin-jqfail"
for t in mkdir tail; do
  tp="$(command -v "$t")" || { echo "contour-cost.test: cannot run: no $t" >&2; exit 3; }
  printf '#!/bin/sh\nexec %s "$@"\n' "$tp" > "$tmp/bin-nojq/$t"
  chmod +x "$tmp/bin-nojq/$t"
done
printf '#!/bin/sh\nexit 5\n' > "$tmp/bin-jqfail/jq"
chmod +x "$tmp/bin-jqfail/jq"
casepath() {
  case "$1" in
    jq-missing) echo "$tmp/bin-nojq" ;;
    jq-fails) echo "$tmp/bin-jqfail:$PATH" ;;
    *) echo "$PATH" ;;
  esac
}
fixture() { # <case>: the stream on stdout; "NOFILE" for none
  case "$1" in
    ok-single | jq-missing | jq-fails) printf '%s\n%s\n' "$R1" '{"type":"result","subtype":"success","total_cost_usd":0.4519734}' ;;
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
    ok-garbage-mixed) echo 0.75 ;; ok-integer) echo 3 ;; jq-missing | jq-fails) echo unknown-jq ;; *) echo unknown ;;
  esac
}
# run_body <body file> <case dir> <PATH> [<NAME=value> ...]: the one way a case starts the step body (T-294). It runs
# `bash -e <body file>` from $tmp/empty under `env -i` with exactly the case's list: PATH, OUT=<case dir>/out,
# GITHUB_STEP_SUMMARY=<case dir>/summary and each further NAME=value (TEAMWRIGHT_AUTH_MODE in a glm case that names a
# mode). No variable of the caller's environment reaches the body: beyond the case's list a body sees only what bash
# sets itself (PWD, SHLVL), which the T-294 oracle has too. stdout and stderr go to <case dir>/stdout and
# <case dir>/stderr; the exit status is the body's.
run_body() {
  local body="$1" d="$2" path="$3"
  shift 3
  (cd "$tmp/empty" && env -i PATH="$path" OUT="$d/out" GITHUB_STEP_SUMMARY="$d/summary" "$@" "$BASH" -e "$body" > "$d/stdout" 2> "$d/stderr")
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
    run_body "$body" "$d" "$(casepath "$n")"
    rc=$?
    w="$(want "$n")"
    why=""
    [ "$rc" = 0 ] || why="exit $rc, want 0"
    if [ -z "$why" ]; then
      [ "$(grep -c '^Session cost: ' "$d/stdout")" = 1 ] || why="want exactly one 'Session cost: ' line on stdout"
    fi
    if [ -z "$why" ]; then
      line="$(grep '^Session cost: ' "$d/stdout")"
      if [ "$w" = unknown-jq ]; then
        grep -q -E '^Session cost: unknown \(.*jq.*\)$' <<<"$line" || why="want 'Session cost: unknown (<a reason naming jq>)', got '$line'"
      elif [ "$w" = unknown ]; then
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
rc=0
out="$(jq -R -r 'fromjson? | select(type=="object" and .type=="result") | if (.total_cost_usd|type)=="number" then "N \(.total_cost_usd)" else "X" end' "$f" 2>/dev/null)" || rc=$?
v="$(printf '%s\n' "$out" | tail -n 1)" || v=""
if [ ! -s "$f" ]; then
  line="Session cost: unknown (no session stream)"
elif ! command -v jq >/dev/null 2>&1; then
  line="Session cost: unknown (jq not found)"
elif [ "$rc" != 0 ]; then
  line="Session cost: unknown (jq failed, exit $rc)"
else
  case "$v" in
    "N "*) line="Session cost: ${v#N } USD" ;;
    X) line="Session cost: unknown (no numeric total_cost_usd)" ;;
    *) line="Session cost: unknown (no result event)" ;;
  esac
fi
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
wrong no-jq-branch $'elif ! command -v jq >/dev/null 2>&1; then\n  line="Session cost: unknown (jq not found)"\nelif [ "$rc" != 0 ]; then\n  line="Session cost: unknown (jq failed, exit $rc)"\n' ''
wrong no-jq-status 'elif [ "$rc" != 0 ]; then' 'elif false; then'

# ---- T-292 (decisions #445): the engine mode of the job ----------------------------------------------------------------
# The step learns the mode from the job environment: the variable TEAMWRIGHT_AUTH_MODE (written to GITHUB_ENV by the
# preflight), never from an env: block or an expression of its own (copy_clean). In glm mode the CLI's USD figure is
# still printed but the line says it is an estimate at Anthropic list prices that does not apply, and that real usage
# is in the z.ai console (the copy must avoid that word, see copy_clean above). Any other mode, or none, is today's line.
# glm_case <body file> <mode|-> <fixture case> <label>: sets gbad (0/1) and gwhy.
glm_case() {
  local body="$1" mode="$2" n="$3" d fx line rc
  d="$tmp/g-$(basename "$body")-$mode-$n"
  mkdir -p "$d/out"
  : > "$d/summary"
  fx="$(fixture "$n"; echo x)"
  fx="${fx%x}"
  printf '%s' "$fx" > "$d/out/session.jsonl"
  if [ "$mode" = - ]; then
    run_body "$body" "$d" "$PATH"
  else
    run_body "$body" "$d" "$PATH" "TEAMWRIGHT_AUTH_MODE=$mode"
  fi
  rc=$?
  gbad=1 gwhy=""
  [ "$rc" = 0 ] || { gwhy="exit $rc, want 0"; return; }
  [ "$(grep -c '^Session cost: ' "$d/stdout")" = 1 ] || { gwhy="want exactly one 'Session cost: ' line on stdout"; return; }
  line="$(grep '^Session cost: ' "$d/stdout")"
  [ "$(grep -c -x -F -- "$line" "$d/summary")" = 1 ] && [ "$(grep -c -x -F -- "$line" "$d/out/cost.txt" 2>/dev/null)" = 1 ] || { gwhy="summary or cost.txt does not hold the line exactly once"; return; }
  case "$mode:$n" in
    glm:ok-single)
      grep -q -E '^Session cost: 0\.4519734 USD' <<<"$line" || { gwhy="glm: the line must still start with the figure, got '$line'"; return; }
      grep -q -i -F 'Anthropic list prices' <<<"$line" || { gwhy="glm: the line does not say 'Anthropic list prices': '$line'"; return; }
      grep -q -i -F 'does not apply' <<<"$line" || { gwhy="glm: the line does not say 'does not apply': '$line'"; return; }
      grep -q -i -F 'z.ai console' <<<"$line" || { gwhy="glm: the line does not point to the 'z.ai console': '$line'"; return; }
      ;;
    glm:no-result)
      grep -q -E '^Session cost: unknown \(.+\)$' <<<"$line" || { gwhy="glm, no figure: want 'Session cost: unknown (<reason>)', got '$line'"; return; }
      ;;
    *)
      [ "$line" = "Session cost: 0.4519734 USD" ] || { gwhy="mode '$mode': want exactly 'Session cost: 0.4519734 USD', got '$line'"; return; }
      ;;
  esac
  gbad=0
}
if [ -f "$yml" ] && [ -n "$(rep_body "$yml")" ]; then
  for pair in "glm ok-single" "glm no-result" "subscription ok-single" "- ok-single"; do
    set -- $pair
    glm_case "$tmp/real.sh" "$1" "$2"
    if [ "$gbad" = 0 ]; then pass "T-292 cost step, mode $1, $2: ok"; else fail "T-292 cost step, mode $1, $2: $gwhy"; fi
  done
else
  # Never a silent skip: a block that cannot run is a FAIL, or the summary counts fewer cases and stays ok.
  fail "T-292 cost step run: body: missing or empty run: body in $yml (the developer creates it)"
fi
# harness self-check: the reference body ignores the mode, so the glm figure case must fail on it, the others pass.
glm_case "$tmp/ref.sh" glm ok-single
expect "T-292 harness self-check: a body that ignores the mode fails the glm case (the case bites)" test "$gbad" = 1
glm_case "$tmp/ref.sh" subscription ok-single
expect "T-292 harness self-check: the reference body passes the subscription case" test "$gbad" = 0

# ---- T-294 (class self-test-env-inheritance): the caller's environment must not reach the body -----------------------------
# Since T-292 the body reads TEAMWRIGHT_AUTH_MODE, and until T-294 the base cases started it with `env NAME=value ...`,
# which adds to the caller's environment instead of replacing it: in a glm contour session the five ok-* cases read the
# glm suffix and fail. A case's environment is the case's own: run_body starts every body under `env -i` with the case's
# list (PATH, OUT, GITHUB_STEP_SUMMARY, and TEAMWRIGHT_AUTH_MODE only in a glm case that names a mode); run_cases and
# glm_case go through it, and nothing else in this file starts the body. The checks below are the tests of that.
refbody="$(cat "$tmp/ref.sh")"

# 1. The reproducing test (Acceptance 1 and 4): the real body through the base cases with TEAMWRIGHT_AUTH_MODE=glm
#    exported in the harness's own shell (a subshell: nothing leaks to the other cases). The base cases name no mode,
#    so the five ok-* cases must read the bare 'Session cost: <n> USD', whatever the caller's environment holds.
poison="$tmp/poison.log"
( export TEAMWRIGHT_AUTH_MODE=glm
  run_cases "$tmp/real.sh" poison report
  echo "$cases_bad" > "$tmp/poison.bad" ) > "$poison" 2>&1
poison_bad="$(cat "$tmp/poison.bad" 2>/dev/null)"
if [ "$poison_bad" = 0 ]; then
  pass "T-294: the real body passes every base case with TEAMWRIGHT_AUTH_MODE=glm in the harness's own environment"
else
  fail "T-294: the real body with TEAMWRIGHT_AUTH_MODE=glm in the harness's own environment: ${poison_bad:-?} of 17 base cases differ" "$(grep '^FAIL ' "$poison")"
fi

# 2. Acceptance 3, second half: the suffix stays keyed to the mode. The wrong body always-glm is the reference body
#    with the glm suffix on the figure whatever the mode: it must fail the glm cases of mode - and subscription (they
#    want the bare line) and at least one base case (the base cases name no mode). Green before and after the fix; red
#    when the harness accepts the suffix where no mode is named (a loosened comparison, a mode forced into a case).
glm_suffix=" (glm mode: the CLI's estimate at Anthropic list prices, which does not apply; real usage is in the z.ai console)"
ag_old='    "N "*) line="Session cost: ${v#N } USD" ;;'
ag_new="    \"N \"*) line=\"Session cost: \${v#N } USD$glm_suffix\" ;;"
printf '%s\n' "${refbody//"$ag_old"/"$ag_new"}" > "$tmp/w-always-glm.sh"
if cmp -s "$tmp/ref.sh" "$tmp/w-always-glm.sh"; then
  fail "wrong body always-glm did not apply (the reference body has no '\"N \"*) line=\"Session cost: \${v#N } USD\"' line)"
else
  run_cases "$tmp/w-always-glm.sh" w-always-glm quiet
  ag_base=$cases_bad
  glm_case "$tmp/w-always-glm.sh" - ok-single
  ag_dash=$gbad
  glm_case "$tmp/w-always-glm.sh" subscription ok-single
  ag_sub=$gbad
  ag_why=""
  if [ "$ag_dash" != 1 ]; then ag_why="the glm case of mode - passes it (gbad $ag_dash)"
  elif [ "$ag_sub" != 1 ]; then ag_why="the glm case of mode subscription passes it (gbad $ag_sub)"
  elif [ "$ag_base" -lt 1 ]; then ag_why="every base case passes it (the suffix is accepted where no mode is named)"
  fi
  if [ -z "$ag_why" ]; then
    pass "harness self-check: wrong body always-glm (the glm suffix with no mode check) fails the glm cases of mode - and subscription and $ag_base base case(s)"
  else
    fail "harness self-check: wrong body always-glm: $ag_why"
  fi
fi

# 3. The invariant (analysis.invariant, decides_on): a body run by a case sees only the variables its case names.
#    The recorder body is the reference body plus one line that writes the names exported in the body (compgen -e, bash
#    only) to $OUT/env-names.txt. The harness's own shell exports a sentinel for the run, so the check is red on any
#    host before the fix whatever the caller's environment holds. The expected names are what the owned start gives: an
#    oracle the test starts itself under env -i with the case's list (PATH, OUT, GITHUB_STEP_SUMMARY), plus
#    TEAMWRIGHT_AUTH_MODE in a glm case that names a mode. This tells apart a start that only removes the mode (the rest
#    of the caller's environment still reaches the body) and one that forces a mode into the base cases.
# names_match <seen file> <expected file>: 0 when both hold the same set of names.
names_match() { cmp -s <(sort -u "$1") <(sort -u "$2"); }
# names_diff <seen file> <expected file>: how the two sets differ (a count, then up to 8 names, each way; the
# sentinel first when it is among them).
names_diff() {
  local -a extra missing
  local xs ms
  mapfile -t extra < <(comm -23 <(sort -u "$1") <(sort -u "$2"))
  mapfile -t missing < <(comm -13 <(sort -u "$1") <(sort -u "$2"))
  xs="${extra[*]:0:8}"
  case " ${extra[*]} " in *" T294_CALLER_SENTINEL "*) xs="T294_CALLER_SENTINEL ${xs#T294_CALLER_SENTINEL }" ;; esac
  ms="${missing[*]:0:8}"
  printf '%d beyond the owned start (%s), %d missing from it (%s)' "${#extra[@]}" "${xs:-none}" "${#missing[@]}" "${ms:-none}"
}
printf 'compgen -e\n' > "$tmp/names.sh"
printf '%s\n' "${refbody//'mkdir -p "$OUT"'/'mkdir -p "$OUT"; compgen -e > "$OUT/env-names.txt"'}" > "$tmp/env-rec.sh"
if cmp -s "$tmp/ref.sh" "$tmp/env-rec.sh"; then
  fail "recorder body did not apply (the reference body has no 'mkdir -p \"$OUT\"' line)"
else
  # 3a. Through the base cases (all 17: one start line; the per-case PATH differs in value only).
  rc_res="$(
    export T294_CALLER_SENTINEL=sentinel
    (cd "$tmp/empty" && env -i PATH="$PATH" OUT="$tmp/oracle-out" GITHUB_STEP_SUMMARY="$tmp/oracle-summary" "$BASH" -e "$tmp/names.sh") > "$tmp/oracle.names"
    run_cases "$tmp/env-rec.sh" env quiet
    rc_bad=0 rc_first=""
    for n in $CASES; do
      f="$tmp/c-env-$n/out/env-names.txt"
      [ -f "$f" ] && names_match "$f" "$tmp/oracle.names" && continue
      rc_bad=$((rc_bad + 1))
      [ -n "$rc_first" ] || rc_first="$n: $([ -f "$f" ] && names_diff "$f" "$tmp/oracle.names" || echo 'no env-names.txt')"
    done
    printf '%s;%s' "$rc_bad" "$rc_first"
  )"
  if [ "${rc_res%%;*}" = 0 ]; then
    pass "T-294 harness: a body run by the base cases sees only what env -i with the case's list gives (PATH, OUT, GITHUB_STEP_SUMMARY), nothing of the caller's environment"
  else
    fail "T-294 harness: a body run by the base cases sees the caller's environment: ${rc_res%%;*} of 17 base cases differ; first: ${rc_res#*;}"
  fi
  # 3b. Through the glm cases: a named mode sees the oracle's names plus TEAMWRIGHT_AUTH_MODE, mode - the oracle's names.
  gc_res="$(
    export T294_CALLER_SENTINEL=sentinel
    (cd "$tmp/empty" && env -i PATH="$PATH" OUT="$tmp/oracle-out" GITHUB_STEP_SUMMARY="$tmp/oracle-summary" "$BASH" -e "$tmp/names.sh") > "$tmp/oracle.names"
    { cat "$tmp/oracle.names"; echo TEAMWRIGHT_AUTH_MODE; } > "$tmp/oracle-glm.names"
    glm_case "$tmp/env-rec.sh" glm ok-single
    glm_case "$tmp/env-rec.sh" - ok-single
    gc_bad=0 gc_first=""
    f="$tmp/g-env-rec.sh-glm-ok-single/out/env-names.txt"
    if [ -f "$f" ] && names_match "$f" "$tmp/oracle-glm.names"; then :; else
      gc_bad=$((gc_bad + 1)); gc_first="glm ok-single: $([ -f "$f" ] && names_diff "$f" "$tmp/oracle-glm.names" || echo 'no env-names.txt')"
    fi
    f="$tmp/g-env-rec.sh---ok-single/out/env-names.txt"   # glm_case's dir g-<body>-<mode>-<case>: mode - gives three dashes
    if [ -f "$f" ] && names_match "$f" "$tmp/oracle.names"; then :; else
      gc_bad=$((gc_bad + 1)); [ -n "$gc_first" ] || gc_first="- ok-single: $([ -f "$f" ] && names_diff "$f" "$tmp/oracle.names" || echo 'no env-names.txt')"
    fi
    printf '%s;%s' "$gc_bad" "$gc_first"
  )"
  if [ "${gc_res%%;*}" = 0 ]; then
    pass "T-294 harness: a body run by the glm cases sees only what env -i with the case's list gives (plus TEAMWRIGHT_AUTH_MODE where the case names a mode)"
  else
    fail "T-294 harness: a body run by the glm cases sees the caller's environment: ${gc_res%%;*} of 2 glm cases differ; first: ${gc_res#*;}"
  fi
fi

# ---- summary --------------------------------------------------------------------------------------------------------
if [ "$failed" -gt 0 ]; then
  echo "contour-cost.test: FAIL: $failed case(s) differ, $passed as expected (T-280)" >&2
  exit 1
fi
echo "contour-cost.test: ok: $passed cases as expected"
