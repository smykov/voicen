#!/usr/bin/env bash
# T-241 (docs/tasks/T-241.md; T-217 follow-up r2#4, decisions #334): self-test of scripts/ci/sccache-gate.sh,
# the fast subset of the shared-sccache probe (docs/tasks/T-217.probes/sccache-probe.sh) that make check
# runs as check-sccache: the working tree's docker/voicen-core-entry.sh on a private mount, every
# container through scripts/tw-run core. `make check-sccache` = this file, then the gate's real run (the
# switch on the opt-in dir). Before this task nothing inside make check ran any part of the entry.
#
# THE CONTRACT THE DEVELOPER IMPLEMENTS (every line below is pinned by a case):
#
#   Interface: scripts/ci/sccache-gate.sh [--entry <file>] [--case-bound <s>] [--step-bound <s>]
#   <root> is the repo root of the gate script itself (two levels above it): <root>/scripts/tw-run and
#   <root>/docker/voicen-core-entry.sh are what runs, so a copy of the tree tests the copy.
#   Switch (no --entry): the opt-in dir is <main checkout>/.teamwright/cache/core/shared/_tw-sccache, where
#   <main checkout> = dirname of `git -C "${TW_CACHE_ROOT:-$root}" rev-parse --path-format=absolute
#   --git-common-dir` (scripts/tw-run's own rule). Absent: stderr is exactly one line, and it is whole
#     sccache-gate: cannot run: shared cache dir <path> absent (opt-in, docs/decisions/ci-toolchain.md); real run not performed, not PASS
#   stdout is empty, exit 0, no container started. Present: the cases run on <root>/docker/voicen-core-entry.sh.
#   --entry <file>: the cases run on that file and the switch is not consulted (this test's driver: the
#   tree's own entry, a mutated copy, a shortened bound).
#   Cases (labels S1, S2, S3 as analysis.approach names them; one line per verdict, `sccache-gate: ` on
#   stderr): S1 mount absent (exactly one stderr line starting `tw-sccache: `, holding `plain rustc`;
#   `RUSTC_WRAPPER` empty; the command's exit 5 kept). S2 writer A holds the lock while reader B runs: A has
#   the whole lines `tw-sccache: mode=READ_WRITE` and `m=READ_WRITE`, B `tw-sccache: mode=READ_ONLY` and
#   `m=READ_ONLY`; on the host <mount>/.rw.lock exists and <mount>/cache/.rw.lock does not. S3 a container
#   started after A's end is READ_WRITE.
#   Container start: every container goes through `<root>/scripts/tw-run core` with stdin from /dev/null,
#   TW_RUN_PRINT and TW_RUN_COPY unset and TW_DOCKER_ARGS REPLACED by the probe args (never appended:
#   scripts/tw-run appends its value and the last -e wins). TW_DOCKER, TEAMWRIGHT_ROOT, TEAMWRIGHT_CONFIG and
#   TW_CACHE_ROOT stay the caller's. Per container, the words after `run` hold: `--name <name>` once, every
#   name of a run distinct; `-e TW_SCCACHE_MOUNT=/tw-probe` exactly once and `TW_SCCACHE_STATS=1`; the entry
#   bind mount `-v <file under test, absolute>:/usr/local/bin/voicen-core-entry.sh:ro` exactly once; a
#   mounted case adds exactly one `-v <host dir>:/tw-probe` (a private dir, never the opt-in dir) and
#   `-e SCCACHE_DIR=/tw-probe/cache`; no -e word other than those and tw-run's own HOME=/tw-home; never -it,
#   never a word holding CARGO_INCREMENTAL or /tw-copy-cache.
#   Bounds: --case-bound <s> (default 30) per tw-run call, --step-bound <s> (default 120) from the gate's
#   start, integers >= 1; each case bound is at most the time left. A client still running at the case
#   bound: a `sccache-gate: FAIL` line naming the case (S1, S2 or S3) and holding the word `bound` (the
#   client is never judged on the files it did not write: the line says the bound fired), cleanup, exit 1,
#   and the gate is back within 20 s with no client of that call left running. The step bound reached: one line, whole,
#     sccache-gate: FAIL: step bound <s> s reached after <n> of <m> containers (last: <case>, <t> s); slow Docker daemon or host
#   exit 1, the same 20 s and cleanup. Every docker call of the gate is bounded, so a stub whose `run`
#   never returns cannot hang it.
#   Verdict: 0 = ran and passed (exactly one stdout line starting `sccache-gate: PASS`); 1 = violation (a
#   `sccache-gate: FAIL` line naming the case); 3 = cannot run, a broken premise (tw-run's 127 for a missing
#   docker binary, docker's 125): a stderr line starting `sccache-gate: cannot run`, no PASS. The gate
#   writes nothing into the opt-in dir and never creates it.
#   Makefile: check-sccache is a prerequisite of check: and in .PHONY, has prerequisite core-image-present,
#   and its recipe runs this self-test and then the gate.
#
# Fixtures: copies of the tree's entry made with cp -p (mode kept: the bind mount keeps the host mode) and
# one sed edit each, every one checked to have changed. Three mutants are analysis.approach's (the lock
# dropped, the reader made a writer, the mode variable dropped from the export); four more pin the rest of
# the invariant (the lock moved inside SCCACHE_DIR, the fallback's exit code dropped, the lock kept as text
# with its verdict discarded, the mode line made a constant); one is benign (a comment line) and must still pass. The stubs for TW_DOCKER: a
# recorder (logs its argv, execs docker), one whose `run` never returns (the bounds), one whose `run` exits
# 125.
# Verdicts are read from captured files, never from a pipe into an early-exit reader (F-035). No explicit
# tmp path: every dir is a mktemp -d under TMPDIR, a path the daemon shares.
#
# Usage: scripts/ci/sccache-gate.test.sh   (host bash, git, setsid, timeout, docker, the core image)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
name="sccache-gate.test"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
gate="$root/scripts/ci/sccache-gate.sh"
entry="$root/docker/voicen-core-entry.sh"
unset TEAMWRIGHT_ROOT TEAMWRIGHT_CONFIG TW_DOCKER TW_DOCKER_ARGS TW_RUN_PRINT TW_RUN_COPY TW_CACHE_ROOT

for t in docker git setsid timeout sed grep cmp; do
  command -v "$t" >/dev/null 2>&1 || { echo "$name: cannot run: $t not found" >&2; exit 3; }
done
scripts/ci/area-image.sh --present core >/dev/null 2>&1 || { echo "$name: cannot run: core image absent (make core-image)" >&2; exit 3; }
[ -f "$entry" ] || { echo "$name: cannot run: $entry not found" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "$name: cannot run: mktemp failed" >&2; exit 3; }
rec_log="$tmp/rec.log"     # the recorder's argv log, one docker call per line
rec_pids="$tmp/rec.pids"   # the pids of the never-returning stub's `run`, this gate run only
rec_all="$tmp/rec.all"     # every pid the stub ever logged: killed at exit, also when the gate left one behind
cleanup() {
  local p f
  for f in "$rec_all" "$rec_pids"; do
    [ -f "$f" ] || continue
    while IFS= read -r p; do [ -n "$p" ] && kill "$p" >/dev/null 2>&1; done <"$f"
  done
  rm -rf "$tmp"
}
trap cleanup EXIT
start=$(date +%s)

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

# --- stubs for TW_DOCKER -------------------------------------------------------------------------------
real_docker="$(command -v docker)"
printf '#!/bin/sh\nprintf '"'"'%%s\\n'"'"' "$*" >>"%s"\nexec "%s" "$@"\n' "$rec_log" "$real_docker" >"$tmp/rec-docker"
printf '#!/bin/sh\ncase "${1:-}" in run) echo $$ >>"%s"; exec sleep 300 ;; esac\nexit 1\n' "$rec_pids" >"$tmp/hang-docker"
printf '#!/bin/sh\ncase "${1:-}" in run) exit 125 ;; esac\nexit 1\n' >"$tmp/e125-docker"
chmod 755 "$tmp/rec-docker" "$tmp/hang-docker" "$tmp/e125-docker"

# --- the one way a case starts the gate -----------------------------------------------------------------
# gate_run [NAME=value ...] -- <gate args>: sets grc, gout, gerr, gall (stderr then stdout), gel (seconds).
# Nothing of the caller's environment that the contract names reaches the gate: env -u removes it, and a
# case adds only what it names (F-046: the verdict must not depend on whoever runs the test).
gate_run() {
  local envs=() t0
  while [ $# -gt 0 ] && [ "$1" != -- ]; do envs+=("$1"); shift; done
  [ "${1:-}" = -- ] && shift
  [ -f "$rec_pids" ] && cat "$rec_pids" >>"$rec_all"
  rm -f "$rec_log" "$rec_pids"
  gout="$tmp/g.out"; gerr="$tmp/g.err"; gall="$tmp/g.all"
  t0=$(date +%s)
  timeout --kill-after=5 "${GATE_TIMEOUT:-240}" env -u TW_RUN_PRINT -u TW_RUN_COPY -u TW_DOCKER_ARGS -u TW_CACHE_ROOT \
    -u TEAMWRIGHT_ROOT -u TEAMWRIGHT_CONFIG -u TW_DOCKER ${envs[@]+"${envs[@]}"} bash "$gate" "$@" >"$gout" 2>"$gerr" </dev/null
  grc=$?
  gel=$(( $(date +%s) - t0 ))
  cat "$gerr" "$gout" >"$gall"
}
why=""
# want_pass: exit 0 and exactly one stdout line starting `sccache-gate: PASS`.
want_pass() {
  local n
  n="$(grep -c '^sccache-gate: PASS' "$gout")"
  [ "$grc" -eq 0 ] || { why="exit $grc, want 0; the gate said: $(verdict_lines)"; return 1; }
  [ "$n" -eq 1 ] || { why="want exactly one stdout line starting 'sccache-gate: PASS', got $n; the gate said: $(verdict_lines)"; return 1; }
}
# want_fail <case label>: exit 1 and a `sccache-gate: FAIL` line naming the label.
want_fail() {
  local n
  n="$(grep -c -E "^sccache-gate: FAIL.*(^|[^A-Za-z0-9_])$1([^A-Za-z0-9_]|$)" "$gall")"
  [ "$grc" -eq 1 ] || { why="exit $grc, want 1; the gate said: $(verdict_lines)"; return 1; }
  [ "$n" -ge 1 ] || { why="no 'sccache-gate: FAIL' line names $1; the gate said: $(verdict_lines)"; return 1; }
}
# want_cannot_run: exit 3, a stderr line starting `sccache-gate: cannot run`, no PASS (a broken premise is
# never a pass and never a violation of the entry).
want_cannot_run() {
  [ "$grc" -eq 3 ] || { why="exit $grc, want 3; the gate said: $(verdict_lines)"; return 1; }
  grep -q '^sccache-gate: cannot run' "$gerr" || { why="no stderr line starting 'sccache-gate: cannot run'; the gate said: $(verdict_lines)"; return 1; }
  [ "$(grep -c 'PASS' "$gout")" -eq 0 ] || { why="stdout holds PASS for a broken premise"; return 1; }
}
verdict_lines() { grep '^sccache-gate: ' "$gall" 2>/dev/null | tr '\n' ' ' | cut -c1-300; }

# check_rec: 0 when every recorded container argv is the gate's own (the contract's Container start
# paragraph) for the entry under test: at least one container without the mount (S1) and three with it.
check_rec() {
  local line arg kv m i name e_mount e_stats e_dir v_probe v_entry n_plain=0 n_mounted=0
  declare -A seen=()
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    [[ "$line" == run\ * ]] || continue
    read -r -a w <<<"${line#run }"
    e_mount=0; e_stats=0; e_dir=0; v_probe=0; v_entry=0; name=""
    # docker's options end at the image name; the words after it are the container's command.
    for ((i = 0; i < ${#w[@]}; i++)); do
      arg="${w[i]}"
      case "$arg" in
        -e | -v | -u | -w | --name) i=$((i + 1)); kv="${w[i]:-}" ;;
        -*) kv="" ;;
        *) break ;;
      esac
      case "$arg" in
        -it | -ti) why="a container's argv holds $arg (a terminal's -it reached docker)"; return 1 ;;
        *CARGO_INCREMENTAL*) why="a container's argv holds CARGO_INCREMENTAL (the caller's TW_DOCKER_ARGS reached it)"; return 1 ;;
        */tw-copy-cache*) why="a container's argv holds /tw-copy-cache (TW_RUN_COPY reached tw-run)"; return 1 ;;
      esac
      case "$arg" in
        -e)
          case "$kv" in
            TW_SCCACHE_MOUNT=*) e_mount=$((e_mount + 1)); [ "$kv" = TW_SCCACHE_MOUNT=/tw-probe ] || { why="a container's argv holds -e $kv, want TW_SCCACHE_MOUNT=/tw-probe"; return 1; } ;;
            TW_SCCACHE_STATS=1) e_stats=1 ;;
            SCCACHE_DIR=/tw-probe/cache) e_dir=1 ;;
            HOME=/tw-home) ;;
            *) why="a container's argv holds -e $kv, which the contract does not name"; return 1 ;;
          esac ;;
        -v)
          m="$kv"
          case "$m" in
            *:/tw-probe) v_probe=$((v_probe + 1)); case "$m" in *_tw-sccache*) why="the private mount is the opt-in dir: $m"; return 1 ;; esac ;;
            *:/usr/local/bin/voicen-core-entry.sh:ro) v_entry=$((v_entry + 1)); [ "${m%:/usr/local/bin/voicen-core-entry.sh:ro}" = "$entry_under_test" ] || { why="the entry bind mount is $m, want $entry_under_test:/usr/local/bin/voicen-core-entry.sh:ro"; return 1; } ;;
            */usr/local/bin/*) why="a mount under /usr/local/bin the contract does not name: $m"; return 1 ;;
          esac ;;
        --name) name="$kv" ;;
      esac
    done
    [ -n "$name" ] || { why="a container's argv has no --name"; return 1; }
    [ -z "${seen[$name]:-}" ] || { why="the container name $name is used twice in one run"; return 1; }
    seen[$name]=1
    [ "$e_mount" -eq 1 ] || { why="container $name: $e_mount words TW_SCCACHE_MOUNT=..., want exactly one"; return 1; }
    [ "$e_stats" -eq 1 ] || { why="container $name: no TW_SCCACHE_STATS=1"; return 1; }
    [ "$v_entry" -eq 1 ] || { why="container $name: $v_entry entry bind mounts, want exactly one"; return 1; }
    if [ "$v_probe" -gt 0 ]; then
      [ "$v_probe" -eq 1 ] || { why="container $name: $v_probe mounts at /tw-probe"; return 1; }
      [ "$e_dir" -eq 1 ] || { why="container $name: mounted, but no SCCACHE_DIR=/tw-probe/cache"; return 1; }
      n_mounted=$((n_mounted + 1))
    else
      n_plain=$((n_plain + 1))
    fi
  done <"$rec_log"
  [ -s "$rec_log" ] || { why="the recorder logged no docker call"; return 1; }
  [ "$n_plain" -ge 1 ] || { why="no recorded container runs without the /tw-probe mount (the absent-mount case did not run)"; return 1; }
  [ "$n_mounted" -ge 3 ] || { why="only $n_mounted recorded containers mount /tw-probe (S2 needs two and S3 one)"; return 1; }
  return 0
}
# stub_gone: every pid the never-returning stub logged is gone (bounded wait of 5 s).
stub_gone() {
  local p alive i
  [ -f "$rec_pids" ] || { why="the never-returning stub was never asked to run anything"; return 1; }
  for ((i = 0; i < 50; i++)); do
    alive=0
    while IFS= read -r p; do [ -n "$p" ] && kill -0 "$p" >/dev/null 2>&1 && alive=$((alive + 1)); done <"$rec_pids"
    [ "$alive" -gt 0 ] || break
    sleep 0.1
  done
  [ "$alive" -eq 0 ] || { why="$alive client(s) of the gate still run after it returned"; return 1; }
}

# run_case <function> <label> [<args>]: a case function sets `why` and returns non-zero when it differs.
run_case() {
  local fn="$1" label="$2"
  shift 2
  if [ ! -f "$gate" ]; then fail "$label" "scripts/ci/sccache-gate.sh is missing (T-241 implements it)"; return; fi
  why=""
  if "$fn" "$@"; then pass "$label"; else fail "$label" "$why"; fi
}

# --- (a) characterization: the real entry passes the gate ---------------------------------------------
# The first pinned behaviour of the entry inside make check (until T-241 only the manual T-217 probe
# ran it): S1 absent mount, S2 one writer and a read-only reader, the lock outside the cache dir, S3 the
# writer role free again.
c_a() {
  entry_under_test="$entry"
  gate_run -- --entry "$entry"
  want_pass
}
# A benign copy (one comment line added) passes too: the gate decides on behaviour, never on the
# entry's text (a byte or hash comparison with a pinned copy, or a grep for the three tokens, is
# analysis Option C, rejected).
c_a_benign() {
  mutant benign '1a # T-241 self-test: a benign copy of the entry (this comment line is the only change)' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_pass
}

# --- (b) mutants of a cp -p copy: each must make the gate exit 1 naming the case --------------------------
# mutant <name> <sed script>: $tmp/mut-<name> is a copy of the entry with the script applied; sets $mut.
mutant() {
  mut="$tmp/mut-$1"
  cp -p "$entry" "$mut" && sed "$2" "$entry" >"$mut" || { why="cannot write $mut"; return 1; }
  cmp -s "$entry" "$mut" && { why="mutant $1 did not apply (the sed changed nothing)"; return 1; }
  [ -x "$mut" ] || { why="mutant $1 is not executable (cp -p keeps the mode)"; return 1; }
}
c_b_flock() {
  mutant flock 's/^flock -n 9$/true/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
# The lock kept as text, its verdict discarded: a gate that reads the entry for its three tokens and a
# gate that runs it part ways here.
c_b_flock_text() {
  mutant flock-text 's/^flock -n 9$/flock -n 9; true/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
c_b_read_only() {
  mutant read-only 's/^  1) mode=READ_ONLY ;;$/  1) mode=READ_WRITE ;;/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
c_b_export() {
  mutant no-export 's/^export SCCACHE_DIR="\$dir" SCCACHE_LOCAL_RW_MODE="\$mode"$/export SCCACHE_DIR="$dir"/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
# The mode line made a constant while the export stays right: the invariant holds the reader to
# READ_ONLY in both its mode line and its SCCACHE_LOCAL_RW_MODE (failure-branch bite: a gate that
# skipped the mode-line check passed every other case).
c_b_mode_line() {
  mutant mode-line 's/^\[ "\${TW_SCCACHE_STATS:-}" = 1 \] && say "mode=\$mode"$/[ "${TW_SCCACHE_STATS:-}" = 1 ] \&\& say "mode=READ_WRITE"/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
c_b_lock_in_cache() {
  mutant lock-in-cache 's|^lock="\$mount/\.rw\.lock"$|lock="$dir/.rw.lock"|' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S2
}
c_b_exit_code() {
  mutant exit-code 's/^  exec "\$@"$/  "$@"; exit 0/' || return 1
  entry_under_test="$mut"; gate_run -- --entry "$mut"; want_fail S1
}

# --- (c) F-046, after T-294: the caller's environment changes nothing -------------------------------------
# The contour's implement stage holds TW_DOCKER_ARGS='-e CARGO_INCREMENTAL=0'; TW_RUN_PRINT=1 makes
# tw-run print and exit 0 with no container; an inherited value naming the mount moves the entry to
# /tw-sccache (the last -e wins). The recorder proves the gate replaced and unset them.
c_c_inherited() {
  entry_under_test="$entry"
  gate_run TW_DOCKER="$tmp/rec-docker" TW_DOCKER_ARGS='-e CARGO_INCREMENTAL=0' TW_RUN_PRINT=1 -- --entry "$entry"
  want_pass
}
c_c_argv() { check_rec; }
c_c_mount_flag() {
  entry_under_test="$entry"
  gate_run TW_DOCKER_ARGS='-e TW_SCCACHE_MOUNT=/tw-sccache' -- --entry "$entry"
  want_pass
}

# --- (d) the switch through a temp git repo named by TW_CACHE_ROOT ---------------------------------------
# tw-run's own rule: the opt-in dir under the main checkout of ${TW_CACHE_ROOT:-$root}. Absent first
# (the repo is fresh), then made; the real opt-in dir is never touched.
repo="$tmp/repo"
main_expected="$(git init -q "$repo" && dirname "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)")" \
  || { echo "$name: cannot run: cannot create the temp git repo $repo" >&2; exit 3; }
dir_expected="$main_expected/.teamwright/cache/core/shared/_tw-sccache"
c_d_absent() {
  local n
  entry_under_test="$entry"
  gate_run TW_CACHE_ROOT="$repo" TW_DOCKER="$tmp/rec-docker" --
  [ "$grc" -eq 0 ] || { why="exit $grc, want 0; the gate said: $(verdict_lines)"; return 1; }
  [ ! -s "$gout" ] || { why="stdout is not empty: $(cat "$gout")"; return 1; }
  [ "$(wc -l <"$gerr")" -eq 1 ] || { why="stderr is not exactly one line: $(verdict_lines)"; return 1; }
  cmp -s "$gerr" <(printf '%s\n' "sccache-gate: cannot run: shared cache dir $dir_expected absent (opt-in, docs/decisions/ci-toolchain.md); real run not performed, not PASS") \
    || { why="the stderr line is not the owned text with $dir_expected; got: $(verdict_lines)"; return 1; }
  n="$(grep -c '^run' "$rec_log" 2>/dev/null)" || true
  [ "${n:-0}" -eq 0 ] || { why="a container was started although the opt-in dir is absent"; return 1; }
  [ ! -e "$dir_expected" ] || { why="the gate created the opt-in dir $dir_expected"; return 1; }
}
c_d_present() {
  mkdir -p "$dir_expected" || { why="cannot make $dir_expected"; return 1; }
  entry_under_test="$entry"
  gate_run TW_CACHE_ROOT="$repo" TW_DOCKER="$tmp/rec-docker" --
  want_pass || return 1
  left="$(ls -A "$dir_expected")"
  [ -z "$left" ] || { why="the gate's run left entries in the opt-in dir: $left"; return 1; }
  check_rec
}

# --- (e) a broken premise is cannot run (3): never a pass, never a violation of the entry ---------------------
c_e_no_docker() {
  gate_run TW_DOCKER="$tmp/no-such-docker" -- --entry "$entry"
  want_cannot_run
}
c_e_docker_125() {
  gate_run TW_DOCKER="$tmp/e125-docker" -- --entry "$entry"
  want_cannot_run
}

# --- the bounds: a stub whose `run` never returns --------------------------------------------------------
c_bound_case() {
  GATE_TIMEOUT=40
  gate_run TW_DOCKER="$tmp/hang-docker" -- --entry "$entry" --case-bound 2 --step-bound 60
  GATE_TIMEOUT=240
  [ "$grc" -eq 1 ] || { why="exit $grc, want 1; the gate said: $(verdict_lines)"; return 1; }
  grep -q -E '^sccache-gate: FAIL.*(^|[^A-Za-z0-9_])S[123]([^A-Za-z0-9_]|$)' "$gall" || { why="no 'sccache-gate: FAIL' line names S1, S2 or S3; the gate said: $(verdict_lines)"; return 1; }
  # The line says the bound fired: a gate that judges a hung client on the files it never wrote
  # fails S1 for its exit code instead, and that line names the case too.
  grep -q -E '^sccache-gate: FAIL.*bound' "$gall" || { why="no 'sccache-gate: FAIL' line says the bound fired (the word 'bound'); the gate said: $(verdict_lines)"; return 1; }
  [ "$(grep -c 'step bound' "$gall")" -eq 0 ] || { why="the step bound (60 s) is reported although the case bound (2 s) fired"; return 1; }
  [ "$gel" -le 20 ] || { why="the gate took ${gel} s for a case bound of 2 s"; return 1; }
  stub_gone
}
c_bound_step() {
  GATE_TIMEOUT=40
  gate_run TW_DOCKER="$tmp/hang-docker" -- --entry "$entry" --case-bound 30 --step-bound 3
  GATE_TIMEOUT=240
  [ "$grc" -eq 1 ] || { why="exit $grc, want 1; the gate said: $(verdict_lines)"; return 1; }
  grep -q -E '^sccache-gate: FAIL: step bound 3 s reached after [0-9]+ of [0-9]+ containers \(last: [^,]+, [0-9]+ s\); slow Docker daemon or host$' "$gall" \
    || { why="no whole step-bound line for --step-bound 3; the gate said: $(verdict_lines)"; return 1; }
  [ "$gel" -le 20 ] || { why="the gate took ${gel} s for a step bound of 3 s"; return 1; }
  stub_gone
}

# --- the gate runs in the gate: the Makefile wiring -------------------------------------------------------
# The Makefile's directives with their continuation lines joined, one logical line per line.
sed -e ':a' -e 'N' -e '$!ba' -e 's/\\\n/ /g' Makefile >"$tmp/mk.txt"
[ -s "$tmp/mk.txt" ] || { echo "$name: cannot run: Makefile not readable" >&2; exit 3; }
label="wiring: check-sccache is a prerequisite of make check"
if [ "$(grep -c -E '^check:.*[[:space:]]check-sccache([[:space:]]|$)' "$tmp/mk.txt")" -ge 1 ]; then pass "$label"
else fail "$label" "no check: directive of $root/Makefile lists check-sccache"; fi
label="wiring: check-sccache is in .PHONY and has prerequisite core-image-present"
why=""
[ "$(grep -c -E '^\.PHONY:.*[[:space:]]check-sccache([[:space:]]|$)' "$tmp/mk.txt")" -ge 1 ] || why="check-sccache is not in the .PHONY directive"
[ "$(grep -c -E '^check-sccache:[[:space:]]*core-image-present([[:space:]]|$)' "$tmp/mk.txt")" -ge 1 ] || why="$why${why:+; }no 'check-sccache: core-image-present' line"
if [ -z "$why" ]; then pass "$label"; else fail "$label" "$why"; fi
label="wiring: make -n check-sccache runs the self-test, then the gate"
env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL -u MAKEOVERRIDES make -n check-sccache >"$tmp/mk-n.txt" 2>"$tmp/mk-n.err"
got=$?
why=""
[ "$got" -eq 0 ] || why="make -n check-sccache failed: $(tr '\n' ' ' <"$tmp/mk-n.err" | cut -c1-200)"
if [ -z "$why" ]; then
  t_line="$(grep -n 'sccache-gate\.test\.sh' "$tmp/mk-n.txt" | cut -d: -f1 | sed -n 1p)"
  g_line="$(grep -v 'sccache-gate\.test\.sh' "$tmp/mk-n.txt" | grep -n 'sccache-gate\.sh' | cut -d: -f1 | sed -n 1p)"
  [ -n "$t_line" ] || why="no recipe line runs scripts/ci/sccache-gate.test.sh"
  [ -n "$g_line" ] || why="$why${why:+; }no recipe line runs scripts/ci/sccache-gate.sh"
  [ -n "$t_line" ] && [ -n "$g_line" ] && [ "$t_line" -le "$g_line" ] || why="$why${why:+; }the self-test is not run before the gate"
fi
if [ -z "$why" ]; then pass "$label"; else fail "$label" "$why"; fi

# --- the gate itself ---------------------------------------------------------------------------------------
run_case c_a "a (characterization): the real entry passes the gate (S1 absent mount, S2 one writer and a read-only reader, the lock outside the cache dir, S3 the writer role free again)"
run_case c_a_benign "a: a benign copy of the entry (one comment line added) passes the gate too: the gate decides on behaviour, not on the entry's text"
run_case c_b_flock "b: 'flock -n 9' replaced by 'true' (the reader becomes a writer): the gate exits 1 naming S2"
run_case c_b_flock_text "b: 'flock -n 9; true' (the lock kept as text, its verdict discarded): the gate exits 1 naming S2"
run_case c_b_read_only "b: the READ_ONLY branch replaced by READ_WRITE: the gate exits 1 naming S2"
run_case c_b_export "b: SCCACHE_LOCAL_RW_MODE dropped from the export: the gate exits 1 naming S2"
run_case c_b_mode_line "b: the mode line made a constant READ_WRITE (the export kept): the gate exits 1 naming S2"
run_case c_b_lock_in_cache "b: the lock moved inside SCCACHE_DIR: the gate exits 1 naming S2"
run_case c_b_exit_code "b: the fallback's exit code dropped: the gate exits 1 naming S1"
run_case c_c_inherited "c: the gate passes with TW_DOCKER_ARGS='-e CARGO_INCREMENTAL=0' and TW_RUN_PRINT=1 exported by the harness's own shell"
run_case c_c_argv "c: under the recorder every container's argv is the gate's own (--name unique, one TW_SCCACHE_MOUNT=/tw-probe, the entry bind mount, no CARGO_INCREMENTAL, no -it, no /tw-copy-cache)"
run_case c_c_mount_flag "c: the same verdict with TW_DOCKER_ARGS='-e TW_SCCACHE_MOUNT=/tw-sccache' exported"
run_case c_d_absent "d (Acceptance 2): opt-in dir absent in the repo named by TW_CACHE_ROOT: the owned cannot-run line as the whole stderr, exit 0, no PASS, no container, dir not created"
run_case c_d_present "d: opt-in dir present in the repo named by TW_CACHE_ROOT: the gate runs and passes, leaves the dir empty, and its containers' argv is the gate's own"
run_case c_e_no_docker "e (exit 3): a missing docker binary (tw-run's 127) -> cannot run, never a pass and never a violation"
run_case c_e_docker_125 "e (exit 3): docker exiting 125 on run -> cannot run, never a pass and never a violation"
run_case c_bound_case "bound (Acceptance 1): a client still running at the case bound -> FAIL naming the case and the bound, exit 1, back within 20 s, client gone"
run_case c_bound_step "bound (Acceptance 1): the step bound reached -> the owned step-bound line, exit 1, back within 20 s, client gone"

# The summary line carries the wall time: the step is bound (analysis: target 60 s, hard 120 s for the
# gate's own run), so the gate log shows what this self-test cost.
elapsed=$(( $(date +%s) - start ))
if [ "$failed" -gt 0 ]; then
  echo "$name: FAIL: $failed case(s) differ, $passed as expected, ${elapsed} s (T-241)" >&2
  exit 1
fi
echo "$name: ok: $passed cases as expected, ${elapsed} s"
