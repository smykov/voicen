#!/usr/bin/env bash
# sccache-gate: the fast subset of the shared-sccache probe that make check runs as check-sccache
# (T-241; T-217 follow-up r2#4, decisions #334; docs/decisions/ci-toolchain.md "One shared sccache
# cache ..."). The full probe, docs/tasks/T-217.probes/sccache-probe.sh [--full], stays the manual proof.
#
# Usage: scripts/ci/sccache-gate.sh [--entry <file>] [--case-bound <s>] [--step-bound <s>]
#   <root> is the directory two levels above this script; <root>/scripts/tw-run starts every container.
#   Without --entry (the real run, decides_on: switch): the opt-in dir is
#   <main checkout>/.teamwright/cache/core/shared/_tw-sccache, <main checkout> = dirname of
#   `git -C "${TW_CACHE_ROOT:-<root>}" rev-parse --path-format=absolute --git-common-dir` (scripts/tw-run's
#   own rule). Absent: one stderr line, the owned text
#     sccache-gate: cannot run: shared cache dir <path> absent (opt-in, docs/decisions/ci-toolchain.md); real run not performed, not PASS
#   and exit 0, no container. Present: the cases run on <root>/docker/voicen-core-entry.sh.
#   --entry <file>: the cases run on that file, the switch is not consulted (the self-test's driver).
#   --case-bound <s> (default 30): per container, at most the time left of the step bound.
#   --step-bound <s> (default 120): from the gate's start.
#
# Cases (the working tree's entry, bind-mounted read-only over the image's baked copy, on a private
# mktemp -d mount at /tw-probe; never the opt-in dir):
#   S1  mount absent: exactly one stderr line starting `tw-sccache: `, holding `plain rustc`;
#       RUSTC_WRAPPER empty (`w=`); the command's exit 5 kept.
#   S2  writer A holds until a host signal file appears in the mount while reader B runs: A has the whole
#       lines `tw-sccache: mode=READ_WRITE` and `m=READ_WRITE`, B `tw-sccache: mode=READ_ONLY` and
#       `m=READ_ONLY`; on the host <mount>/.rw.lock exists and <mount>/cache/.rw.lock does not.
#   S3  a container started after A's end is READ_WRITE (the writer role is free again).
#
# Every container: env -u TW_RUN_PRINT -u TW_RUN_COPY TW_DOCKER_ARGS='<probe args> --name <name>'
# <root>/scripts/tw-run core -- '<cmd>' </dev/null, in its own session (setsid), stdout and stderr
# captured to files. TW_DOCKER_ARGS is replaced, never appended: tw-run appends it and the last -e wins,
# so an inherited value could move the mount (F-046). TW_DOCKER, TEAMWRIGHT_ROOT, TEAMWRIGHT_CONFIG and
# TW_CACHE_ROOT stay the caller's. Verdicts are read from the captured files (grep on a file, never a pipe
# into an early-exit reader: F-035). Every docker call of the gate itself runs under `timeout 10`.
# A container's work is over when its client returns (the client's exit code) or when its command's
# last stdout line, the end marker, is captured and docker inspect gives its ExitCode (exited, dead or
# removing); the client, which also waits for the daemon's --rm removal, is then stopped. So no case's
# verdict or bound counts a removal wait. Not over at its bound: docker inspect by name decides (an
# ExitCode: it and the files; still running: FAIL; no answer: a short grace for the client, else FAIL);
# then the client's process group is TERMed and the container removed best-effort. A bound that ends
# the run prints the failures already collected too. The step bound reached prints
#   sccache-gate: FAIL: step bound <s> s reached after <n> of <m> containers (last: <case>, <t> s); slow Docker daemon or host
#
# Exit 0: ran and passed (one stdout line `sccache-gate: PASS ...`). Exit 1: violation (`sccache-gate:
# FAIL` lines on stderr, each naming S1, S2 or S3, or the step-bound line). Exit 3: cannot run, a broken
# premise (usage, a missing tool, tw-run's 127, docker's 125, a private mount the container cannot use).
# The one documented exception: the absent opt-in dir of the real run prints `cannot run` and exits 0,
# never PASS (CI and a machine that never ran the mkdir are its normal state, ci-toolchain.md).
set -uo pipefail
set +m

name="sccache-gate"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
twrun="$root/scripts/tw-run"
docker_bin="${TW_DOCKER:-docker}"

say() { printf '%s: %s\n' "$name" "$*" >&2; }
cannot() { say "cannot run: $*"; exit 3; }
usage() { cannot "usage: scripts/ci/sccache-gate.sh [--entry <file>] [--case-bound <s>] [--step-bound <s>]"; }
posint() { case "$1" in '' | *[!0-9]*) return 1 ;; esac; [ $((10#$1)) -ge 1 ]; }

entry=""
case_bound=30
step_bound=120
while [ $# -gt 0 ]; do
  case "$1" in
    --entry) [ $# -ge 2 ] || usage; entry="$2"; shift 2 ;;
    --case-bound) [ $# -ge 2 ] && posint "$2" || usage; case_bound=$((10#$2)); shift 2 ;;
    --step-bound) [ $# -ge 2 ] && posint "$2" || usage; step_bound=$((10#$2)); shift 2 ;;
    *) usage ;;
  esac
done

# The switch (decides_on): only the real run consults it; nothing is printed before it.
if [ -z "$entry" ]; then
  croot="${TW_CACHE_ROOT:-$root}"
  gcd="$(git -C "$croot" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)"
  optin="$(dirname "${gcd:-$croot/.git}")/.teamwright/cache/core/shared/_tw-sccache"
  if [ ! -d "$optin" ]; then
    say "cannot run: shared cache dir $optin absent (opt-in, docs/decisions/ci-toolchain.md); real run not performed, not PASS"
    exit 0
  fi
  entry="$root/docker/voicen-core-entry.sh"
fi

for t in setsid timeout flock grep; do
  command -v "$t" >/dev/null 2>&1 || cannot "$t not found"
done
[ -x "$twrun" ] || cannot "$twrun not found"
[ -f "$entry" ] || cannot "entry $entry not found"
entry="$(cd "$(dirname "$entry")" && pwd)/$(basename "$entry")"
[ -x "$entry" ] || cannot "entry $entry is not executable (the bind mount keeps the host mode)"
work="$(mktemp -d)" || cannot "mktemp -d failed"
# tw-run word-splits TW_DOCKER_ARGS: a path with a blank would split the -v words.
case "$entry$work" in *[[:space:]]*) rm -rf "$work"; cannot "a path holds a blank: $entry, $work" ;; esac
mnt="$work/mount"
mkdir "$mnt" || cannot "cannot make $mnt"

tag="tw-sccache-gate-$$-$RANDOM"
total=4 # S1, S2 writer A, S2 reader B, S3
started=0
last_case=""
declare -A pid=() dl=() t0=() rc=() ended=() cases=() step_limited=()
failures=()

now_ms() { local t="${EPOCHREALTIME//[!0-9]/}"; NOW=$((10#$t / 1000)); }
now_ms
gate_t0=$NOW
step_dl=$((gate_t0 + step_bound * 1000))

# kill_client <role> [norm]: TERM the client's process group (tw-run and its docker child together:
# killing tw-run alone leaves the client), KILL what is left after 2 s, then a best-effort docker rm -f,
# which the daemon may refuse while it is removing. `norm`: the container has ended (docker inspect gave
# its ExitCode), so --rm's own removal is left to the daemon and no rm -f waits on it.
kill_client() {
  local r="$1" p="${pid[$1]}" i
  [ -n "${ended[$r]:-}" ] && return 0
  kill -TERM -- "-$p" >/dev/null 2>&1 || kill -TERM "$p" >/dev/null 2>&1
  for ((i = 0; i < 20; i++)); do kill -0 "$p" >/dev/null 2>&1 || break; sleep 0.1; done
  kill -KILL -- "-$p" >/dev/null 2>&1
  kill -KILL "$p" >/dev/null 2>&1
  wait "$p" >/dev/null 2>&1
  ended[$r]=killed
  [ "${2:-}" = norm ] || timeout 10 "$docker_bin" rm -f "$tag-$r" >/dev/null 2>&1
}
cleanup() {
  local r
  for r in "${!pid[@]}"; do kill_client "$r"; done
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

# bail: a bound ended the run; the failures already collected are printed too, then exit 1.
bail() {
  local f
  for f in ${failures[@]+"${failures[@]}"}; do say "FAIL: $f"; done
  exit 1
}

# step_line <role> [<finished>]: the owned step-bound line; <finished> defaults to the containers
# started before <role>'s (the one that hit the bound did not finish).
step_line() {
  local t=$(((NOW - ${t0[$1]}) / 1000))
  say "FAIL: step bound $step_bound s reached after ${2:-$((started - 1))} of $total containers (last: ${cases[$1]}, $t s); slow Docker daemon or host"
  bail
}

# set_dl <role>: its bound starts now, at most the time left of the step bound.
set_dl() {
  dl[$1]=$((NOW + case_bound * 1000))
  step_limited[$1]=""
  [ "${dl[$1]}" -ge "$step_dl" ] && { dl[$1]=$step_dl; step_limited[$1]=1; }
  return 0
}

# start <role> <case> <mounted 0|1> <cmd>: one container through tw-run, in its own session. The command
# ends in a simple command: tw-run appends ` "$@"` to it.
start() {
  local r="$1" args
  now_ms
  if [ "$NOW" -ge "$step_dl" ]; then
    say "FAIL: step bound $step_bound s reached after $started of $total containers (last: ${last_case:-none}, 0 s); slow Docker daemon or host"
    bail
  fi
  args="-e TW_SCCACHE_MOUNT=/tw-probe -e TW_SCCACHE_STATS=1 -v $entry:/usr/local/bin/voicen-core-entry.sh:ro"
  [ "$3" = 1 ] && args="$args -v $mnt:/tw-probe -e SCCACHE_DIR=/tw-probe/cache"
  args="$args --name $tag-$r"
  : >"$work/$r.out" && : >"$work/$r.err" || cannot "cannot write into $work"
  setsid env -u TW_RUN_PRINT -u TW_RUN_COPY TW_DOCKER_ARGS="$args" "$twrun" core -- "$4" \
    >"$work/$r.out" 2>"$work/$r.err" </dev/null &
  pid[$r]=$!
  cases[$r]="$2"
  t0[$r]=$NOW
  set_dl "$r"
  started=$((started + 1))
  last_case="$2"
}

# reaped <role>: 0 once the client has returned; its exit code is then in rc[role].
reaped() {
  [ -n "${ended[$1]:-}" ] && return 0
  kill -0 "${pid[$1]}" >/dev/null 2>&1 && return 1
  wait "${pid[$1]}"
  rc[$1]=$?
  ended[$1]=returned
}

# exit_code <role>: 0 with rc[role] set when docker inspect reports the container ended: exited, dead
# and removing all hold its ExitCode, also while the daemon is still removing it. insp = the raw answer
# ("" when docker gave none: no such container, or no answer within 10 s).
exit_code() {
  insp="$(timeout 10 "$docker_bin" inspect -f '{{.State.Status}} {{.State.ExitCode}}' "$tag-$1" 2>/dev/null)"
  case "$insp" in
    exited\ * | dead\ * | removing\ *) rc[$1]="${insp##* }"; return 0 ;;
  esac
  return 1
}

# ended_now <role>: 0 once the container's own work is over: its client returned (rc = the client's), or
# its command printed the end marker as its last stdout line and docker inspect gives its ExitCode. The
# second way never waits for the daemon's --rm removal, which the client does wait for (measured under
# load: a 0.6 s container removed 130 s after its end), so no case's verdict or bound ever counts the
# removal of its own or of another container (analysis H6). The client is then stopped (kill_client norm).
endmark="sccache-gate-end"
ended_now() {
  reaped "$1" && return 0
  grep -q -x -F -- "$endmark" "$work/$1.out" || return 1
  exit_code "$1" || return 1
  kill_client "$1" norm
}

# at_bound <role>: its bound passed before ended_now. Returns 0 with rc[role] set when docker inspect
# still gives the ExitCode (the files decide as on the other paths); otherwise exits 1 through bail.
at_bound() {
  local r="$1" i
  [ -n "${step_limited[$r]}" ] && { kill_client "$r"; step_line "$r"; }
  if exit_code "$r"; then kill_client "$r" norm; return 0; fi
  case "$insp" in
    '')
      # Gone, or docker gave no answer: only the client can still hand over the code; a short grace.
      for ((i = 0; i < 30; i++)); do reaped "$r" && return 0; sleep 0.1; done
      kill_client "$r"
      say "FAIL: ${cases[$r]}: no ExitCode for container $r from docker inspect and its client still waiting 3 s after the case bound of $case_bound s; slow Docker daemon or host"
      bail ;;
    *)
      kill_client "$r"
      say "FAIL: ${cases[$r]}: container $r still ${insp%% *} at the case bound of $case_bound s"
      bail ;;
  esac
}

# await <role>: wait until the container's work is over, up to its bound.
await() {
  until ended_now "$1"; do
    now_ms
    [ "$NOW" -lt "${dl[$1]}" ] || { at_bound "$1"; return 0; }
    sleep 0.2
  done
}

# premise <role>: a broken premise is cannot run (3), never a verdict on the entry.
premise() {
  local r="$1"
  case "${rc[$r]}" in
    127) cannot "${cases[$r]}: tw-run exited 127 (docker or the image's shell missing): $(grep -m1 . "$work/$r.err")" ;;
    125) cannot "${cases[$r]}: docker exited 125 (daemon error, name in use or no space): $(grep -m1 . "$work/$r.err")" ;;
    2) grep -q '^tw-run: ' "$work/$r.err" && cannot "${cases[$r]}: $(grep -m1 '^tw-run: ' "$work/$r.err")" ;;
  esac
  if grep -q -E '^tw-sccache: (no shared cache directory|shared cache directory .* is not writable|cannot create cache directory)' "$work/$r.err" \
    && [ "$3" = 1 ]; then
    cannot "${cases[$r]}: the private mount $mnt is not usable by container $r: $(grep -m1 '^tw-sccache: ' "$work/$r.err")"
  fi
  return 0
}

fail() { failures+=("$1: $2"); }
has() { grep -q -x -F -- "$2" "$work/$1"; }
# mode_is <role> <mode>: the entry's mode line and the command's echo of SCCACHE_LOCAL_RW_MODE.
mode_is() {
  local r="$1" m="$2" c="$3"
  has "$r.err" "tw-sccache: mode=$m" || fail "$c" "container $r has no whole stderr line 'tw-sccache: mode=$m'"
  has "$r.out" "m=$m" || fail "$c" "container $r has no stdout line 'm=$m' (SCCACHE_LOCAL_RW_MODE)"
  [ "${rc[$r]}" = 0 ] || fail "$c" "container $r exited ${rc[$r]}, want 0"
}

# --- S1: mount absent: the fallback line, no wrapper, the exit code kept ---------------------------------
start S1 S1 0 "echo w=\$RUSTC_WRAPPER; echo $endmark; exit 5"
await S1
premise S1 S1 0
[ "${rc[S1]}" = 5 ] || fail S1 "the mount-absent container exited ${rc[S1]}, want the command's 5"
has S1.out "w=" || fail S1 "no stdout line 'w=' (RUSTC_WRAPPER must be empty without a mount)"
n_say="$(grep -c '^tw-sccache: ' "$work/S1.err")"
n_plain="$(grep -c '^tw-sccache: .*plain rustc' "$work/S1.err")"
[ "$n_say" = 1 ] && [ "$n_plain" = 1 ] \
  || fail S1 "want exactly one stderr line starting 'tw-sccache: ' holding 'plain rustc', got $n_say such lines ($n_plain with 'plain rustc')"

# --- S2: writer A holds the lock while reader B runs -----------------------------------------------------
# A waits for the host's signal file, bounded by its own loop too, so a container left behind by a killed
# gate ends by itself. Every command prints the end marker last (ended_now).
loops=$((case_bound * 10 + 50))
start A S2 1 "echo m=\$SCCACHE_LOCAL_RW_MODE; i=0; while [ ! -e /tw-probe/.gate-go ] && [ \$i -lt $loops ]; do sleep 0.1; i=\$((i + 1)); done; echo $endmark"
# B starts only once A has decided its mode (its stdout line), so B meets A's lock, not a race.
until grep -q '^m=' "$work/A.out" || ended_now A; do
  now_ms
  [ "$NOW" -lt "${dl[A]}" ] || { at_bound A; break; }
  sleep 0.1
done
start B S2 1 "echo m=\$SCCACHE_LOCAL_RW_MODE; echo $endmark"
await B
# A is released once B's work is over (not once B's client returns), and A's bound restarts here: A's
# bound covers A's own exit, never B's run or removal.
: >"$mnt/.gate-go" || cannot "cannot write the signal file into $mnt"
now_ms
set_dl A
await A
premise A S2 1
premise B S2 1
mode_is A READ_WRITE S2
mode_is B READ_ONLY S2
[ -e "$mnt/.rw.lock" ] || fail S2 "no lock file <mount>/.rw.lock on the host"
[ ! -e "$mnt/cache/.rw.lock" ] || fail S2 "the lock file is inside SCCACHE_DIR (<mount>/cache/.rw.lock), where eviction deletes it"

# --- S3: the writer role is free again after A's end -----------------------------------------------------
# Why a wait here, and why this one: A's client returning (or docker inspect saying exited) is the
# Docker side's answer, not the kernel's. The writer role is the flock(2) on <mount>/.rw.lock, free
# only once no open file description of A's holds it; an earlier version that started S3 as soon as A's
# client had returned saw S3 READ_ONLY 4 times in 294 runs (T-241 Notes). So S3 starts only after the
# host itself takes and drops that same lock (`flock -n`, the call the entry makes; the private mount is
# the same inode on both sides), polled up to the case bound: a wait on the very condition S3 needs, not
# a sleep. Still held at the bound is the invariant broken (the role not free after A's end): FAIL S3.
if [ -e "$mnt/.rw.lock" ]; then
  now_ms
  free_dl=$((NOW + case_bound * 1000))
  [ "$free_dl" -lt "$step_dl" ] || free_dl=$step_dl
  until flock -n "$mnt/.rw.lock" true; do
    now_ms
    if [ "$NOW" -ge "$free_dl" ]; then
      [ "$free_dl" -lt "$step_dl" ] || step_line A "$started"
      say "FAIL: S3: the writer lock <mount>/.rw.lock still held $case_bound s (the case bound) after writer A ended"
      bail
    fi
    sleep 0.1
  done
fi
start S3 S3 1 "echo m=\$SCCACHE_LOCAL_RW_MODE; echo $endmark"
await S3
premise S3 S3 1
mode_is S3 READ_WRITE S3

# --- verdict ---------------------------------------------------------------------------------------------
now_ms
el=$(((NOW - gate_t0) / 1000))
if [ "${#failures[@]}" -gt 0 ]; then
  for f in "${failures[@]}"; do say "FAIL: $f"; done
  for r in S1 A B S3; do
    for s in out err; do
      [ -s "$work/$r.$s" ] || continue
      printf '  | %s %s:\n' "$r" "$s" >&2
      sed -n '1,40s/^/  |   /p' "$work/$r.$s" >&2
    done
  done
  say "entry under test: $entry ($started containers, $el s)"
  exit 1
fi
echo "$name: PASS: S1 S2 S3 on $entry ($started containers, $el s)"
exit 0
