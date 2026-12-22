#!/usr/bin/env bash
# T-261 (decisions #361, option A; docs/tasks/T-261.md; checker: true, analysis.decides_on (2)): host test of the
# contour's background prebuild, scripts/ci/contour-prebuild.sh, of the report step's run: block and of the pins
# that tie the script to the gate's own Rust commands.
#
# INTERFACE ASSUMPTIONS (the developer implements to these; every line is pinned by a case below):
#
#   contour-prebuild.sh
#     - Is a file with the executable bit (the step may call it directly) and also runs as `bash <file>`. It runs
#       with the hop's tree as cwd (the step's working directory) and calls `scripts/tw-run core -- ...` by that
#       relative path, so a fixture tree with its own scripts/tw-run, scripts/hooks/_config.py and
#       .teamwright/config.yml is enough to run it against a stub docker.
#     - Reads RUNNER_TEMP (required), GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT (the container name) and
#       TW_PREBUILD_TIMEOUT (seconds, default 1500). TW_DOCKER (honoured by scripts/tw-run: "docker-compatible
#       binary") is the docker client of the tw-run calls AND of the script's own `docker rm -f`.
#     - Exports TW_DOCKER_ARGS='--name tw-prebuild-<GITHUB_RUN_ID>-<GITHUB_RUN_ATTEMPT> -e CARGO_BUILD_JOBS=2' (so
#       every tw-run call gets them), with an inherited TW_DOCKER_ARGS (T-285: the agent job's
#       '-e CARGO_INCREMENTAL=0') prepended, never overwritten, and runs, in order, under ONE host-side timeout,
#       the lines of the file that (leading blanks stripped) start with 'scripts/tw-run core -- '. Those lines are the Makefile's recipe
#       lines of check-core, check-whisper and check-shell-windows byte for byte, the one line
#       'scripts/tw-run core -- cargo test -p voicen-core' with ' --no-run' appended (no make parsing: owned lines).
#     - Writes the exit code of the sequence to $RUNNER_TEMP/prebuild.rc (a single number: 0, or non-zero; 124 on
#       the timeout) and the output to $RUNNER_TEMP/prebuild.log. Never exits non-zero (any failed line, a missing
#       docker, a timeout). On the timeout it runs `<TW_DOCKER> rm -f tw-prebuild-<id>-<attempt>` (killing the
#       docker client does not stop the container).
#
#   contour-prebuild.yml (owned copy of the step "      - name: Prebuild before the stage")
#     - Line 1 is that title, `id: prebuild` is a line of it, it starts the script with nohup and a trailing `&`
#       (the step ends at once); no `if:` is required (default success()).
#     - T-284 (decisions #443 Q1 (a)): the whole copy, comments included, holds none of the raw texts `${{`,
#       `secrets`, `token`, `env:`, `shell:` (any case; one occurrence refuses; a missing or unreadable file
#       refuses): a raw, fail-closed absence check (pb_clean, no YAML reader, P-020). `scripts/` is allowed by
#       design: the step starts scripts/ci/contour-prebuild.sh. With the byte pin (release-guard.test.sh pb_check:
#       the workflow step equals its copy) it holds for the workflow step too.
#
#   contour-prebuild-report.yml (owned copy of the step "      - name: Prebuild report")
#     - Line 1 is that title, a line `        if: always() && steps.prebuild.outcome == 'success'`, and a block
#       scalar `        run: |` whose body (10 spaces of indent) is run here as `bash -e <body>` with a stub `docker`
#       first on PATH and RUNNER_TEMP, GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT set. It runs no script of the tree (the
#       session can edit the tree) and reaches no secret or context value: T-284 (decisions #417 Q1 (b), Q2 (a)),
#       the whole copy, comments included, holds none of the raw texts `${{`, `secrets`, `token`, `scripts/`,
#       `env:`, `shell:` (any case; one occurrence refuses; a missing or unreadable file refuses): a raw, fail-closed
#       absence check (rep_clean, no YAML reader, P-020). With the byte pin it holds for the workflow step too.
#       It calls `docker rm -f tw-prebuild-<id>-<attempt>` (always) and prints exactly one `::warning::` line
#       unless $RUNNER_TEMP/prebuild.rc holds exactly 0 (missing, empty, non-zero, 124: one warning). It never
#       exits non-zero (also when docker rm fails).
#     - T-268: when $RUNNER_TEMP/prebuild.pid holds a number (the sequence is still running), it sends TERM to that
#       process group and waits a short while BEFORE `docker rm -f` (the remove ends the running `docker run --rm`
#       client, and a sequence still alive would go on to its next tw-run line and start a new container under the
#       same name). After the body returns, that process group is gone and the docker log holds no `run` after the
#       rm.
#
# Usage: scripts/ci/contour-prebuild.test.sh   (host bash, awk)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
script=scripts/ci/contour-prebuild.sh
pbyml=scripts/ci/contour-prebuild.yml
repyml=scripts/ci/contour-prebuild-report.yml
mk=Makefile
tmp="$(mktemp -d)" || { echo "contour-prebuild.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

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
# expect <label> <command...>
expect() {
  local label="$1"
  shift
  if "$@"; then pass "$label"; else fail "$label"; fi
}
# need <file> <label> <command...>: like expect, but a missing owned file is its own clear FAIL.
need() {
  local f="$1" label="$2"
  shift 2
  if [ ! -f "$f" ]; then
    fail "$label: missing $f (the developer creates it; see the interface assumptions at the top of $0)"
  else
    expect "$label" "$@"
  fi
}

# ---- owned lines: the script's tw-run lines against the Makefile's (decides_on (2)) -------------------------
# script_lines <file>: the lines that, leading blanks stripped, start with 'scripts/tw-run core -- '.
script_lines() { awk -v p='scripts/tw-run core -- ' '{ sub(/^[ \t]+/, "") } index($0, p) == 1 { print }' "$1"; }
# make_lines <file>: the TAB + 'scripts/tw-run core -- ' lines in the recipe blocks (TAB lines right after a
# header line) of check-core:, check-whisper:, check-shell-windows: (TAB stripped); the cargo test line gets
# ' --no-run'.
make_lines() {
  awk -v p='scripts/tw-run core -- ' '
    /^\t/ { if (blk && index(substr($0, 2), p) == 1) {
              l = substr($0, 2)
              if (l == "scripts/tw-run core -- cargo test -p voicen-core") l = l " --no-run"
              print l } next }
    { blk = ($0 ~ /^(check-core|check-whisper|check-shell-windows):/) }' "$1"
}
# owned_equal <script> <makefile>: same lines in the same order and count, and there are some.
owned_equal() {
  [ -n "$(make_lines "$2")" ] && cmp -s <(script_lines "$1") <(make_lines "$2")
}
expect "Makefile: the three recipe blocks hold exactly 4 'scripts/tw-run core -- ' lines" \
  test "$(make_lines "$mk" | wc -l | tr -d ' ')" = 4
expect "Makefile: the cargo test line of check-core is the one that gets ' --no-run'" \
  test "$(make_lines "$mk" | grep -c -x -F 'scripts/tw-run core -- cargo test -p voicen-core --no-run')" = 1
need "$script" "owned lines: the tw-run lines of $script equal the Makefile's recipe lines of check-core, check-whisper, check-shell-windows (cargo test line + ' --no-run'), in order and count" \
  owned_equal "$script" "$mk"
need "$script" "$script is executable" test -x "$script"

# A fixture only counts when the real pair is equal first (else a missing script would make every "red" vacuous).
fx_differs() { owned_equal "$script" "$mk" && ! owned_equal "$1" "$2"; }
fx_same() { owned_equal "$script" "$mk" && owned_equal "$1" "$2"; }
# mk_fixture <name> <awk program>: a Makefile copy through the awk program; FAIL when it did not change.
mk_fixture() {
  local n="$1"
  mkdir -p "$tmp/mk-$n"
  awk "$2" "$mk" > "$tmp/mk-$n/Makefile"
  if cmp -s "$mk" "$tmp/mk-$n/Makefile"; then
    fail "Makefile fixture $n did not apply (the mutation changed nothing)"
    return 1
  fi
}
if mk_fixture changed-lint '/^\t/ && /voicen-whisper/ && /-D warnings/ { sub(/-D warnings/, "-D warning") } { print }'; then
  need "$script" "owned lines: a Makefile copy with a changed check-whisper tw-run line is red" \
    fx_differs "$script" "$tmp/mk-changed-lint/Makefile"
fi
if mk_fixture changed-test '$0 == "\tscripts/tw-run core -- cargo test -p voicen-core" { print $0 " --lib"; next } { print }'; then
  need "$script" "owned lines: a Makefile copy with a changed cargo test line is red" \
    fx_differs "$script" "$tmp/mk-changed-test/Makefile"
fi
if mk_fixture added-line '{ print } $0 == "check-shell-windows:" { f = 1; next } f && /area-image.sh --present core/ { print "\tscripts/tw-run core -- '"'"'cargo build -p voicen-core'"'"'"; f = 0 }'; then
  need "$script" "owned lines: a Makefile copy with an added tw-run line in check-shell-windows is red" \
    fx_differs "$script" "$tmp/mk-added-line/Makefile"
fi
if mk_fixture other-target '{ print } $0 == "check-contour-busy:" { print "\tscripts/tw-run core -- true" }'; then
  need "$script" "owned lines: an added tw-run line in a recipe of another target is not owned (stays equal)" \
    fx_same "$script" "$tmp/mk-other-target/Makefile"
fi
# Script copies: a changed, a dropped and an added tw-run line against the real Makefile are red.
sc_fixture() { # <name> <awk program>
  mkdir -p "$tmp/sc-$1"
  [ -f "$script" ] && awk "$2" "$script" > "$tmp/sc-$1/s.sh"
  if [ ! -f "$script" ] || cmp -s "$script" "$tmp/sc-$1/s.sh"; then
    fail "script fixture $1 did not apply ($script missing or the mutation changed nothing)"
    return 1
  fi
}
if sc_fixture changed '/^[ \t]*scripts\/tw-run core -- / && !d { $0 = $0 " #x"; d = 1 } { print }'; then
  expect "owned lines: a script copy with a changed tw-run line is red" fx_differs "$tmp/sc-changed/s.sh" "$mk"
fi
if sc_fixture dropped '/^[ \t]*scripts\/tw-run core -- / && !d { d = 1; next } { print }'; then
  expect "owned lines: a script copy with a dropped tw-run line is red" fx_differs "$tmp/sc-dropped/s.sh" "$mk"
fi
if sc_fixture added '{ print } END { print "scripts/tw-run core -- true" }'; then
  expect "owned lines: a script copy with an added tw-run line is red" fx_differs "$tmp/sc-added/s.sh" "$mk"
fi

# ---- the script against a stub docker (TW_DOCKER) ----------------------------------------------------------------
# A fixture tree with the real tw-run, its config reader and the config, and the script under test.
fxt="$tmp/tree"
mkdir -p "$fxt/scripts/hooks" "$fxt/scripts/ci" "$fxt/.teamwright"
cp scripts/tw-run "$fxt/scripts/tw-run"
cp scripts/hooks/_config.py "$fxt/scripts/hooks/_config.py"
cp .teamwright/config.yml "$fxt/.teamwright/config.yml"
[ -f "$script" ] && cp "$script" "$fxt/$script"
stub="$tmp/docker-stub"
cat > "$stub" <<'EOF'
#!/usr/bin/env bash
# Records one line of argv per call; STUB_MODE: ok (exit 0), fail (exit 1, also for rm), sleep (sleeps; a kill ends it),
# container (T-268: models real docker's --rm client: `run ... --name <n> ...` waits on a `sleep 30` whose pid is in
# $STUB_LOG.<n>.pid, a TERM to the run ends both; `rm -f <n>` kills that sleeper, so the run returns, and exits 0).
printf '%s\n' "$*" >> "$STUB_LOG"
if [ "${STUB_MODE:-ok}" = container ]; then
  n="" prev=""
  for a in "$@"; do [ "$prev" = --name ] && n="$a"; [ "$prev" = -f ] && [ "${1:-}" = rm ] && n="$a"; prev="$a"; done
  pf="$STUB_LOG.$n.pid"
  case "${1:-}" in
    run)
      sleep 30 &
      sp=$!
      echo "$sp" > "$pf"
      trap 'kill "$sp" 2>/dev/null; rm -f "$pf"; exit 143' TERM
      wait "$sp"
      r=$?
      rm -f "$pf"
      exit "$r" ;;
    rm)
      sp="$(cat "$pf" 2>/dev/null)"
      [[ "$sp" =~ ^[0-9]+$ ]] && kill "$sp" 2>/dev/null
      exit 0 ;;
  esac
  exit 0
fi
[ "${1:-}" = rm ] && [ "${STUB_MODE:-ok}" != fail ] && exit 0
case "${STUB_MODE:-ok}" in
  fail) exit 1 ;;
  sleep) exec sleep 30 ;;
esac
exit 0
EOF
chmod +x "$stub"
# pb_run <name> <mode> <docker> [extra env...]: runs the script in the fixture tree; sets $pb_exit, $pb_rt (RUNNER_TEMP), $pb_log.
pb_run() {
  local n="$1" mode="$2" dk="$3" t0
  shift 3
  pb_rt="$tmp/rt-$n"
  pb_log="$tmp/docker-$n.log"
  mkdir -p "$pb_rt"
  : > "$pb_log"
  t0=$SECONDS
  (cd "$fxt" && env RUNNER_TEMP="$pb_rt" GITHUB_RUN_ID=4242 GITHUB_RUN_ATTEMPT=1 TW_DOCKER="$dk" \
    STUB_LOG="$pb_log" STUB_MODE="$mode" "$@" timeout 60 bash "$script" > "$tmp/pb-$n.out" 2>&1)
  pb_exit=$?
  pb_secs=$((SECONDS - t0))
}
rc_of() { cat "$pb_rt/prebuild.rc" 2>/dev/null; }
runs() { grep -c '^run ' "$pb_log"; }

ok_checks() { # the stub exits 0
  [ "$pb_exit" = 0 ] && [ "$(rc_of)" = 0 ] && [ -f "$pb_rt/prebuild.log" ]
}
if [ -f "$script" ]; then
  pb_run ok ok "$stub"
else
  pb_exit=127 pb_rt="$tmp/rt-ok" pb_log="$tmp/docker-ok.log"; mkdir -p "$pb_rt"; : > "$pb_log"
fi
need "$script" "stub docker exit 0: the script exits 0, prebuild.rc is 0 and prebuild.log exists" ok_checks
four_calls() { [ "$(runs)" = 4 ]; }
need "$script" "stub docker exit 0: exactly four docker run calls (one per owned tw-run line)" four_calls
named() { [ "$(runs)" = 4 ] && [ "$(grep '^run ' "$pb_log" | grep -c -F -e '--name tw-prebuild-4242-1 ')" = 4 ]; }
need "$script" "every call is named --name tw-prebuild-<GITHUB_RUN_ID>-<GITHUB_RUN_ATTEMPT> (4242-1)" named
jobs2() { [ "$(runs)" = 4 ] && [ "$(grep '^run ' "$pb_log" | grep -c -F -e '-e CARGO_BUILD_JOBS=2 ')" = 4 ]; }
need "$script" "every call carries -e CARGO_BUILD_JOBS=2" jobs2
order() {
  local i=0 l
  [ "$(runs)" = 4 ] || return 1
  while IFS= read -r l; do
    i=$((i + 1))
    case "$i" in
      1) grep -q -F 'cargo clippy -p voicen-core --all-targets' <<<"$l" || return 1 ;;
      2) grep -q -F 'test -p voicen-core --no-run' <<<"$l" || return 1 ;;
      3) grep -q -F 'voicen-whisper' <<<"$l" || return 1 ;;
      4) grep -q -F 'x86_64-pc-windows-gnu' <<<"$l" || return 1 ;;
    esac
  done < <(grep '^run ' "$pb_log")
}
need "$script" "the calls run in order: check-core lint, check-core test --no-run, check-whisper, check-shell-windows" order
# tw-run runs sh -c '<$1> "$@"' sh <rest>: for the unquoted cargo test line argv holds `cargo "$@" sh test -p voicen-core --no-run`.
norun_once() {
  [ "$(grep '^run ' "$pb_log" | grep -c -F -e '--no-run')" = 1 ] && grep -q -F 'test -p voicen-core --no-run' <<<"$(grep '^run ' "$pb_log" | grep -F -e '--no-run')"
}
need "$script" "exactly one call carries --no-run and it is the cargo test of voicen-core (without it the tests would run)" norun_once

if [ -f "$script" ]; then pb_run fail fail "$stub"; fi
fail_checks() {
  local rc
  rc="$(rc_of)"
  [ "$pb_exit" = 0 ] && [[ "$rc" =~ ^[0-9]+$ ]] && [ "$rc" != 0 ]
}
need "$script" "stub docker exit 1: the script still exits 0 and prebuild.rc is a non-zero number" fail_checks

if [ -f "$script" ]; then pb_run nodocker ok "$tmp/no-such-docker"; fi
nodocker_checks() {
  local rc
  rc="$(rc_of)"
  [ "$pb_exit" = 0 ] && [[ "$rc" =~ ^[0-9]+$ ]] && [ "$rc" != 0 ]
}
need "$script" "no docker binary: the script exits 0 and prebuild.rc is a non-zero number" nodocker_checks

if [ -f "$script" ]; then pb_run timeout sleep "$stub" TW_PREBUILD_TIMEOUT=2; fi
timeout_checks() { [ "$pb_exit" = 0 ] && [ "$(rc_of)" = 124 ]; }
need "$script" "stub docker sleeping past TW_PREBUILD_TIMEOUT=2: the script exits 0 and prebuild.rc is 124" timeout_checks
rm_called() { grep -q -x -F 'rm -f tw-prebuild-4242-1' "$pb_log"; }
need "$script" "on the timeout the script removes the named container: a call 'rm -f tw-prebuild-4242-1'" rm_called
bounded() { [ "$pb_secs" -lt 25 ]; }
need "$script" "the timeout bounds the whole sequence (it returned in under 25 s, four sleeps would take 120 s)" bounded

# ---- T-285 (docs/tasks/T-285.md; checker: true, analysis.decides_on): CARGO_INCREMENTAL=0 in the contour ----------
# One source: the agent job's env of teamwright-agent.yml carries TW_DOCKER_ARGS "-e CARGO_INCREMENTAL=0"; scripts/tw-run
# passes it into every docker run, and the prebuild above PREPENDS the inherited value to its own name/jobs flags
# (it must not overwrite it), so prebuild and session share one profile fingerprint. Without the variable (a local
# run) the prebuild's docker calls carry no CARGO_INCREMENTAL.
wf=.github/workflows/teamwright-agent.yml
incr_line='      TW_DOCKER_ARGS: "-e CARGO_INCREMENTAL=0"'
# wf_env_lines <file>: the lines of the agent job's first '    env:' block, up to its '    steps:'.
wf_env_lines() { awk '/^    env:$/ { e = 1; next } /^    steps:$/ { if (e) exit } e { print }' "$1"; }
# wf_ok <file>: the env block holds exactly one TW_DOCKER_ARGS line, equal to $incr_line, and the file names
# TW_DOCKER_ARGS nowhere else.
wf_ok() {
  [ "$(wf_env_lines "$1" | grep -c -x -F -e "$incr_line")" = 1 ] &&
    [ "$(grep -c -F 'TW_DOCKER_ARGS' "$1")" = 1 ]
}
need "$wf" "T-285 W: $wf holds, in the agent job's env block, exactly the line TW_DOCKER_ARGS: \"-e CARGO_INCREMENTAL=0\", and TW_DOCKER_ARGS nowhere else" wf_ok "$wf"

# P: the script run with the job's value inherited keeps it and its own flags, on all four calls.
if [ -f "$script" ]; then pb_run inherit ok "$stub" 'TW_DOCKER_ARGS=-e CARGO_INCREMENTAL=0'; fi
inherit_checks() {
  [ "$(runs)" = 4 ] &&
    [ "$(grep '^run ' "$pb_log" | grep -c -F -e '-e CARGO_INCREMENTAL=0 ')" = 4 ] &&
    [ "$(grep '^run ' "$pb_log" | grep -c -F -e '--name tw-prebuild-4242-1 ')" = 4 ] &&
    [ "$(grep '^run ' "$pb_log" | grep -c -F -e '-e CARGO_BUILD_JOBS=2 ')" = 4 ]
}
need "$script" "T-285 P: with TW_DOCKER_ARGS='-e CARGO_INCREMENTAL=0' inherited, all four docker run calls carry it plus --name tw-prebuild-4242-1 and -e CARGO_BUILD_JOBS=2 (the script prepends, never overwrites)" inherit_checks

# Characterization (green today): no inherited TW_DOCKER_ARGS, no CARGO_INCREMENTAL in the prebuild's calls.
unset TW_DOCKER_ARGS
if [ -f "$script" ]; then pb_run plain ok "$stub"; fi
plain_checks() {
  [ "$(runs)" = 4 ] &&
    [ "$(grep '^run ' "$pb_log" | grep -c -F -e 'CARGO_INCREMENTAL')" = 0 ] &&
    [ "$(grep '^run ' "$pb_log" | grep -c -F -e '--name tw-prebuild-4242-1 ')" = 4 ]
}
need "$script" "T-285 characterization: without TW_DOCKER_ARGS in the environment the four docker run calls carry no CARGO_INCREMENTAL (local default untouched)" plain_checks

# ---- the report step's run: block (from the owned copy) -------------------------------------------------------------
rep_body() { awk '/^        run: \|[-+]?$/ { r = 1; next } r { if ($0 ~ /^          /) print substr($0, 11); else if ($0 ~ /^ *$/) print ""; else exit }' "$1" 2>/dev/null; }

# ---- the token decision on each copy (T-284; docs/tasks/T-284.md; decisions #417 Q1 (b) and Q2 (a), #443 Q1 (a); P-020) ----
# Each decision is a function of one file (rc 0 = accepted): the need on the real copy calls it, and the
# self-checks below call it on mutated copies. Both are T-281's copy_clean (scripts/ci/contour-cost.test.sh): a raw,
# fail-closed absence check over the whole copy, not a reading of the step's keys (P-020), so no key, expression or
# comment of the step lies outside the decision. With the byte pin (release-guard.test.sh pb_check: each workflow
# step equals its copy) it holds for the workflow step too.
# rep_clean <file>: the token decision on the report copy (decisions #417 Q1 (b), Q2 (a)): T-281's copy_clean, its
# body verbatim, six texts. True only when grep read the file and found none of '${{', secrets, token, scripts/,
# env:, shell: (rc 1); a missing or unreadable file (rc 2) or a match (rc 0) refuses. Raw text, any case, comments
# included; no YAML reader (P-020).
rep_clean() {
  local rc
  [ -f "$1" ] || return 1
  grep -q -i -F -e '${{' -e secrets -e token -e scripts/ -e env: -e shell: -- "$1"
  rc=$?
  [ "$rc" = 1 ]
}
# pb_clean <file>: the token decision on the prebuild copy (decisions #443 Q1 (a)): the same predicate with five
# texts, no scripts/. The step starts scripts/ci/contour-prebuild.sh by design, so scripts/ is the one text of
# T-281's set this copy holds on purpose (a six-text set here would refuse the real copy). True only when grep
# read the file and found none of '${{', secrets, token, env:, shell: (rc 1); a missing or unreadable file (rc 2)
# or a match (rc 0) refuses. Raw text, any case, comments included; no YAML reader (P-020).
pb_clean() {
  local rc
  [ -f "$1" ] || return 1
  grep -q -i -F -e '${{' -e secrets -e token -e env: -e shell: -- "$1"
  rc=$?
  [ "$rc" = 1 ]
}

need "$pbyml" "$pbyml: line 1 is the step title '      - name: Prebuild before the stage'" \
  test "$(head -n 1 "$pbyml" 2>/dev/null)" = '      - name: Prebuild before the stage'
need "$pbyml" "$pbyml: the step has id: prebuild" grep -q -x -F '        id: prebuild' "$pbyml"
need "$pbyml" "$pbyml: the step starts the script with nohup, in the background (a line with nohup and contour-prebuild.sh, a line ending in ' &')" \
  bash -c 'grep -q -F nohup "$1" && grep -q -F scripts/ci/contour-prebuild.sh "$1" && grep -q -E " &$" "$1"' _ "$pbyml"
need "$pbyml" "$pbyml: T-284: no \${{, secrets, token, env:, shell: anywhere (any case; the whole file, comments included; scripts/ is allowed by design: the step starts scripts/ci/contour-prebuild.sh)" \
  pb_clean "$pbyml"
need "$repyml" "$repyml: line 1 is the step title '      - name: Prebuild report'" \
  test "$(head -n 1 "$repyml" 2>/dev/null)" = '      - name: Prebuild report'
need "$repyml" "$repyml: if: always() && steps.prebuild.outcome == 'success'" \
  grep -q -x -F "        if: always() && steps.prebuild.outcome == 'success'" "$repyml"
need "$repyml" "$repyml: the run: body is not empty" test -n "$(rep_body "$repyml")"
need "$repyml" "$repyml: T-284: no \${{, secrets, token, scripts/, env:, shell: anywhere (any case; the whole file, comments included)" \
  rep_clean "$repyml"

# ---- T-284 self-checks: each token decision refuses the failure branch, each text, and a missing or unreadable file --
# Every fixture is a copy under $t284 (never the real file); the workflow is mutated in a copy too. A mutation
# that changed nothing is its own FAIL. The self-checks of a copy run only once its real copy passes its token
# need and the byte pin holds for it (pin_ok: release-guard.test.sh pb_frag_ok, verbatim), else they would be
# vacuous. pin_ok on the failure-branch pair shows that the pin alone accepts a copy and a workflow changed
# together: the decision on the copy is what protects the step.
t284="$tmp/t284"
mkdir -p "$t284/empty"
pb_title='      - name: Prebuild before the stage'
rep_title='      - name: Prebuild report'
pb_anchor='        id: prebuild'
rep_anchor="        if: always() && steps.prebuild.outcome == 'success'"
# pin_ok <agent file> <title> <fragment>: once, byte for byte over the fragment's length, then an empty line.
pin_ok() {
  local f="$1" t="$2" frag="$3" s len
  [ -f "$frag" ] || return 1
  [ "$(grep -c -x -F -- "$t" "$f")" = 1 ] || return 1
  s="$(grep -n -x -F -- "$t" "$f" | cut -d: -f1)"
  len="$(wc -l < "$frag" | tr -d ' ')"
  [ "$len" -gt 1 ] || return 1
  cmp -s <(sed -n "${s},$((s + len - 1))p" "$f") "$frag" || return 1
  awk -v n="$((s + len))" 'NR == n && $0 == "" { ok = 1 } END { exit !ok }' "$f"
}
# mut_after <in> <out> <title> <anchor line> <text>: <text> (may hold newlines) after the first exact <anchor line>
# that follows <title>. mut_sub <in> <out> <old line> <new line>: the first exact <old line> replaced.
mut_after() {
  MA_T="$3" MA_A="$4" MA_INS="$5" awk '$0 == ENVIRON["MA_T"] { s = 1 } s && !d && $0 == ENVIRON["MA_A"] { print; print ENVIRON["MA_INS"]; d = 1; next } { print }' "$1" > "$2"
}
mut_sub() {
  MS_O="$3" MS_N="$4" awk '!d && $0 == ENVIRON["MS_O"] { print ENVIRON["MS_N"]; d = 1; next } { print }' "$1" > "$2"
}
FB_ENV=$'        env:\n          T: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}'
# token_checks <pre|rep>: the self-checks of one copy (its real copy is clean and pinned: the caller checked).
token_checks() {
  local k="$1" real title anchor dec copy acc
  if [ "$k" = pre ]; then
    real="$pbyml" title="$pb_title" anchor="$pb_anchor" dec=pb_clean copy="prebuild copy" acc="Acceptance 3"
  else
    real="$repyml" title="$rep_title" anchor="$rep_anchor" dec=rep_clean copy="report copy" acc="Acceptance 2"
  fi
  # The Acceptance failure branch: an env: with a secret added to the step and its copy together.
  mut_after "$real" "$t284/$k-fb.yml" "$title" "$anchor" "$FB_ENV"
  mut_after "$wf" "$t284/wf-$k-fb.yml" "$title" "$anchor" "$FB_ENV"
  if cmp -s "$real" "$t284/$k-fb.yml" || cmp -s "$wf" "$t284/wf-$k-fb.yml"; then
    fail "T-284 $copy fixture env-secret-both did not apply (the mutation changed nothing)"
  else
    expect "T-284 $copy fixture env-secret-both: the byte pin alone accepts it (copy and workflow changed together)" \
      pin_ok "$t284/wf-$k-fb.yml" "$title" "$t284/$k-fb.yml"
    if "$dec" "$t284/$k-fb.yml"; then
      fail "T-284 $copy fixture env-secret-both accepted by $dec (the whole-copy token check is missing or toothless; $acc failure branch)"
    else
      pass "T-284 $copy fixture env-secret-both refused by $dec ($acc failure branch)"
    fi
  fi
  tmut() { # <name> after|sub <arg> [<arg>]
    local name="$1" how="$2"
    shift 2
    if [ "$how" = after ]; then mut_after "$real" "$t284/$k-$name.yml" "$title" "$1" "$2"; else mut_sub "$real" "$t284/$k-$name.yml" "$1" "$2"; fi
    if cmp -s "$real" "$t284/$k-$name.yml"; then fail "T-284 $copy fixture $name did not apply (the mutation changed nothing)"; return; fi
    if "$dec" "$t284/$k-$name.yml"; then fail "T-284 $copy fixture $name accepted by $dec (the whole-copy token check is missing or toothless)"; else pass "T-284 $copy fixture $name refused by $dec"; fi
  }
  tmut shell-key after "$anchor" '        shell: bash'
  tmut env-key after "$anchor" $'        env:\n          A: b'
  tmut env-github-index after "$anchor" $'        env:\n          G: ${{ github[\'token\'] }}'
  if [ "$k" = pre ]; then
    tmut if-expr after "$anchor" '        if: ${{ always() }}'
  else
    tmut if-expr sub "$rep_anchor" '        if: ${{ always() }}'
  fi
  tmut secrets-upper after '        run: |' '          # SECRETS.X'
  tmut gh-token-var after '        run: |' '          echo "${GH_TOKEN:-}" > /dev/null'
  # scripts/ in the run: body: the report step runs nothing of the tree (refused); the prebuild step starts
  # scripts/ci/contour-prebuild.sh by design (accepted, decisions #443 Q1 (a); a six-text set there would be wrong).
  if [ "$k" = pre ]; then
    mut_after "$real" "$t284/$k-scripts-in-run.yml" "$title" '        run: |' '          bash scripts/x.sh'
    if cmp -s "$real" "$t284/$k-scripts-in-run.yml"; then
      fail "T-284 $copy fixture scripts-in-run did not apply (the mutation changed nothing)"
    elif "$dec" "$t284/$k-scripts-in-run.yml"; then
      pass "T-284 $copy fixture scripts-in-run (characterization: scripts/ is this step's design, decisions #443 Q1 (a)) accepted by $dec"
    else
      fail "T-284 $copy fixture scripts-in-run refused by $dec (scripts/ is allowed on this copy by design)"
    fi
  else
    mut_after "$real" "$t284/$k-scripts-in-run.yml" "$title" '        run: |' '          bash scripts/x || true'
    if cmp -s "$real" "$t284/$k-scripts-in-run.yml"; then
      fail "T-284 $copy fixture scripts-in-run did not apply (the mutation changed nothing)"
    elif "$dec" "$t284/$k-scripts-in-run.yml"; then
      fail "T-284 $copy fixture scripts-in-run (characterization: the run: body names no scripts/) accepted by $dec"
    else
      pass "T-284 $copy fixture scripts-in-run (characterization: the run: body names no scripts/) refused by $dec"
    fi
  fi
  # Fail-closed: a missing file and a directory in its place refuse.
  if "$dec" "$t284/no-such-copy.yml"; then fail "T-284 $dec accepts a missing file (not fail-closed)"; else pass "T-284 $dec refuses a missing file"; fi
  if "$dec" "$t284/empty"; then fail "T-284 $dec accepts a directory (not fail-closed)"; else pass "T-284 $dec refuses a directory"; fi
  # A file that is no regular file refuses by the [ -f ] guard alone: grep reads a character device as empty and
  # answers 1 (clean), so a decision that dropped that guard would accept it (the missing-file and directory
  # fixtures cannot tell: grep exits 2 on both, and the rc check refuses them again; T-284 failure-branch bite).
  if "$dec" /dev/null; then fail "T-284 $dec accepts a non-regular file (not fail-closed)"; else pass "T-284 $dec refuses a non-regular file"; fi
}
if rep_clean "$repyml" && pin_ok "$wf" "$rep_title" "$repyml"; then
  token_checks rep
else
  fail "T-284 report copy token self-checks need the real copy to pass rep_clean and the byte pin (pin_ok) first"
fi
if pb_clean "$pbyml" && pin_ok "$wf" "$pb_title" "$pbyml"; then
  token_checks pre
else
  fail "T-284 prebuild copy token self-checks need the real copy to pass pb_clean and the byte pin (pin_ok) first"
fi

stubbin="$tmp/stubbin"
mkdir -p "$stubbin" "$tmp/empty"
cp "$stub" "$stubbin/docker"
printf '%s\n' "$(rep_body "$repyml")" > "$tmp/report.sh"
# rep_run <name> <rc content | "-" for a missing file> [docker mode]: runs the body as bash -e.
rep_run() {
  local n="$1" rcv="$2" mode="${3:-ok}"
  rp_rt="$tmp/rrt-$n"
  rp_log="$tmp/rdocker-$n.log"
  mkdir -p "$rp_rt"
  : > "$rp_log"
  [ "$rcv" = "-" ] || printf '%s' "$rcv" > "$rp_rt/prebuild.rc"
  (cd "$tmp/empty" && env PATH="$stubbin:$PATH" RUNNER_TEMP="$rp_rt" GITHUB_RUN_ID=4242 GITHUB_RUN_ATTEMPT=1 \
    STUB_LOG="$rp_log" STUB_MODE="$mode" bash -e "$tmp/report.sh" > "$tmp/rep-$n.out" 2>&1)
  rp_exit=$?
}
warns() { grep -c '^::warning::' "$tmp/rep-$1.out"; }
rep_case() { # <name> <rc content> <want warnings> <docker mode> <what>
  local n="$1" want="$3"
  if [ ! -f "$repyml" ] || [ -z "$(rep_body "$repyml")" ]; then
    fail "report step, $5: missing or empty run: body in $repyml (the developer creates it)"
    return
  fi
  rep_run "$n" "$2" "$4"
  if [ "$rp_exit" = 0 ] && [ "$(warns "$n")" = "$want" ] && grep -q -x -F 'rm -f tw-prebuild-4242-1' "$rp_log"; then
    pass "report step, $5: exit 0, $want ::warning:: line(s), docker rm -f tw-prebuild-4242-1 called"
  else
    fail "report step, $5: want exit 0, $want ::warning:: line(s), the rm call; got exit $rp_exit, $(warns "$n") warning(s), docker log: $(tr '\n' '|' < "$rp_log")" "$(cat "$tmp/rep-$n.out")"
  fi
}
rep_case missing - 1 ok "prebuild.rc missing"
rep_case empty "" 1 ok "prebuild.rc empty"
rep_case one 1 1 ok "prebuild.rc is 1"
rep_case t124 124 1 ok "prebuild.rc is 124 (timeout)"
rep_case t124-rmfail 124 1 fail "prebuild.rc is 124 and docker rm -f itself fails"
rep_case zero 0 0 ok "prebuild.rc is 0 (no warning)"
rep_case zero-nl $'0\n' 0 ok "prebuild.rc is 0 with a trailing newline (as echo writes it)"

# ---- T-268 (docs/tasks/T-268.md; checker: true, analysis.decides_on): the report step with the prebuild still running --
# The real script runs in the fixture tree in the background against the stub docker in `container` mode (its
# `rm -f <name>` ends that name's running `run`, as real docker ends the --rm client; with the plain `sleep` mode a
# body without the kill block leaves no `run` after the rm, so the log-order check could not bite); once
# prebuild.pid exists and the first `run` and its sleeper are recorded, the report body runs. Decides on: body exit 0, exactly one ::warning::, the line
# 'rm -f tw-prebuild-4242-1' in the stub log and no line starting with 'run ' after its first occurrence, and
# `kill -0 -- -<pid from prebuild.pid>` failing right after the body returns. Every poll is bounded; a poll timeout is
# a FAIL with the stub log. The background script and its process group are always ended (also from the EXIT trap).
lp_bg="" lp_pgid="" lp_log="" lp_mode=""
lp_cleanup() {
  local f p
  [[ "$lp_pgid" =~ ^[0-9]+$ ]] && kill -TERM -- "-$lp_pgid" 2>/dev/null
  [[ "$lp_bg" =~ ^[0-9]+$ ]] && { kill -TERM "$lp_bg" 2>/dev/null; wait "$lp_bg" 2>/dev/null; }
  # A `container` stub sleeper whose pid file is still there (its run did not clean up) is ended too.
  for f in "${lp_log:-/nonexistent}".*.pid; do
    [ -f "$f" ] || continue
    p="$(cat "$f" 2>/dev/null)"
    [[ "$p" =~ ^[0-9]+$ ]] && kill -TERM "$p" 2>/dev/null
    rm -f "$f"
  done
  lp_bg="" lp_pgid=""
  return 0
}
trap 'lp_cleanup; rm -rf "$tmp"' EXIT
# lp_poll <tenths> <command...>: true as soon as the command is, false after <tenths> x 0.1 s.
lp_poll() {
  local n="$1" i=0
  shift
  while ! "$@"; do
    i=$((i + 1))
    [ "$i" -lt "$n" ] || return 1
    sleep 0.1
  done
}
# In `container` mode the first run's sleeper must be recorded too (else the report's rm could come before it and
# end nothing).
lp_started() {
  [ -s "$lp_rt/prebuild.pid" ] && [ "$(grep -c '^run ' "$lp_log")" -ge 1 ] &&
    { [ "$lp_mode" != container ] || [ -s "$lp_log.tw-prebuild-4242-1.pid" ]; }
}
# lp_no_run_after_rm: the rm line is there and no 'run ' line follows its first occurrence.
lp_no_run_after_rm() {
  awk '!s && $0 == "rm -f tw-prebuild-4242-1" { s = 1; next } s && /^run / { n++ } END { exit !(s && !n) }' "$lp_log"
}
lp_run_after_rm() { grep -q -x -F 'rm -f tw-prebuild-4242-1' "$lp_log" && ! lp_no_run_after_rm; }
lp_settled() { [ -f "$lp_rt/prebuild.rc" ] || lp_run_after_rm; }
# live_case <name> <body file> <stub mode>: true when every assertion holds; $lp_why says which did not.
live_case() {
  local n="$1" body="$2" mode="$3" bexit w
  lp_rt="$tmp/lrt-$n"
  lp_log="$tmp/ldocker-$n.log"
  lp_mode="$mode"
  lp_why=""
  mkdir -p "$lp_rt"
  : > "$lp_log"
  (cd "$fxt" && exec env RUNNER_TEMP="$lp_rt" GITHUB_RUN_ID=4242 GITHUB_RUN_ATTEMPT=1 TW_DOCKER="$stub" \
    STUB_LOG="$lp_log" STUB_MODE="$mode" TW_PREBUILD_TIMEOUT=20 bash "$script") > "$tmp/lpb-$n.out" 2>&1 &
  lp_bg=$!
  if ! lp_poll 100 lp_started; then
    lp_why="poll timeout (10 s): no prebuild.pid or no 'run' in the stub log; stub log: $(tr '\n' '|' < "$lp_log")"
    lp_cleanup
    return 1
  fi
  lp_pgid="$(cat "$lp_rt/prebuild.pid" 2>/dev/null)"
  (cd "$tmp/empty" && env PATH="$stubbin:$PATH" RUNNER_TEMP="$lp_rt" GITHUB_RUN_ID=4242 GITHUB_RUN_ATTEMPT=1 \
    STUB_LOG="$lp_log" STUB_MODE="$mode" bash -e "$body" > "$tmp/lrep-$n.out" 2>&1)
  bexit=$?
  if [[ "$lp_pgid" =~ ^[0-9]+$ ]] && kill -0 -- "-$lp_pgid" 2>/dev/null; then
    lp_why+="process group $lp_pgid (prebuild.pid) still alive after the body returned; "
  fi
  if ! lp_poll 250 lp_settled; then
    lp_why+="poll timeout (25 s): the script did not exit and no 'run' followed the rm; "
  fi
  [ "$bexit" = 0 ] || lp_why+="body exit $bexit; "
  w="$(grep -c '^::warning::' "$tmp/lrep-$n.out")"
  [ "$w" = 1 ] || lp_why+="$w ::warning:: line(s), want 1; "
  if ! grep -q -x -F 'rm -f tw-prebuild-4242-1' "$lp_log"; then
    lp_why+="no line 'rm -f tw-prebuild-4242-1' in the stub log; "
  elif ! lp_no_run_after_rm; then
    lp_why+="a 'run ' line follows 'rm -f tw-prebuild-4242-1' in the stub log; "
  fi
  lp_cleanup
  [ -z "$lp_why" ] || { lp_why+="stub log: $(tr '\n' '|' < "$lp_log")"; return 1; }
}
live_name="report step with the prebuild still running (live prebuild.pid): exit 0, one ::warning::, no 'run' after 'rm -f tw-prebuild-4242-1', the process group in prebuild.pid gone"
if [ ! -f "$script" ] || [ -z "$(rep_body "$repyml")" ]; then
  fail "$live_name: missing $script or an empty run: body in $repyml"
else
  if live_case real "$tmp/report.sh" container; then
    pass "$live_name"
  else
    fail "$live_name" "$lp_why"$'\n'"$(cat "$tmp/lrep-real.out" 2>/dev/null)"
  fi
  # Failure branch (Acceptance 2): the body without its kill block must make the same case red.
  awk '!d && index($0, "if [[ \"$pid\" =~") == 1 { d = 1; next } d == 1 { if ($0 == "fi") d = 2; next } { print }' \
    "$tmp/report.sh" > "$tmp/report-nokill.sh"
  if cmp -s "$tmp/report.sh" "$tmp/report-nokill.sh"; then
    fail "$live_name: report fixture no-kill did not apply (the mutation changed nothing)"
  elif live_case nokill "$tmp/report-nokill.sh" container; then
    fail "$live_name: the body without its kill block passes the case (toothless)" "$(cat "$tmp/lrep-nokill.out" 2>/dev/null)"
  else
    pass "$live_name: the body without its kill block is red ($lp_why)"
  fi
fi

# ---- summary --------------------------------------------------------------------------------------------------------
if [ "$failed" -gt 0 ]; then
  echo "contour-prebuild.test: FAIL: $failed case(s) differ, $passed as expected (T-261)" >&2
  exit 1
fi
echo "contour-prebuild.test: ok: $passed cases as expected"
