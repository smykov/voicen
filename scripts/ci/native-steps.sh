#!/usr/bin/env bash
# T-180 (I-3; T-099 v3#N1, decisions #142, #197): the make check tripwire on the ci.yml wiring of the
# windows job's native checks. The checkers' own host tests prove the scripts; only this file proves
# that ci.yml still runs them, on this run's build, and that a red one cannot be silenced.
#
# P-020 (decides_on: literal plus position; no YAML reader). Raw lines of .github/workflows/ci.yml
# (split on LF, no trimming) against the owned step fragments in scripts/ci/native-steps/:
#   fetch-tiny-model.yml     the tiny-model fetch and its GITHUB_ENV export (S-Y07)
#   workspace-test.yml       the workspace test step: voicen-whisper is not excluded (S-Y06)
#   whisper-cmake-cache.yml  checker step, if: !cancelled() (S-Y02, S-Y04)
#   opus-cmake-cache.yml     checker step, if: !cancelled() (T-117, S-Y04)
#   crt-imports.yml          checker step, if: !cancelled() (S-Y03, S-Y04)
# Rules (every violation listed, one line each, naming the fragment file or the build line):
#   - each fragment (its lines, one trailing LF of the file dropped) occurs in ci.yml exactly once,
#     as consecutive lines, byte for byte;
#   - the first line after a fragment that is neither blank nor a comment (first non-blank
#     character #) has at most 6 leading spaces, so no key is appended to the step, not even below
#     a comment;
#   - the build line BUILD below occurs exactly once (none or two is a violation), and the three
#     checker fragments start after it, so they read this run's build, not a restored cache;
#   - workspace-test.yml starts after fetch-tiny-model.yml.
# The comment lines above each step are not pinned. A deliberate edit of a pinned step edits its
# fragment in the same commit (CLAUDE.md, docs/decisions/ci-toolchain.md guard table).
# Not caught: a pinned fragment copied into a new job between windows and gate-wip (loud: no target/,
# every checker says none found); a step made inert from outside it (a job-level env, a wrapper
# script edit); the bundle step switched off by its own if: while its build line stays.
#
# Usage: scripts/ci/native-steps.sh [<root>]   (<root>: the repository, default two levels up)
# Exit 0: ok. Exit 1: violation(s) listed. Exit 3: cannot run (no ci.yml, no fragment dir or file,
# no python3); never a pass.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
root="${1:-$here}"
root="${root%/}"
cannot_run() { echo "native-steps: cannot run: $1" >&2; exit 3; }

ci="$root/.github/workflows/ci.yml"
frag="$root/scripts/ci/native-steps"
[ -f "$ci" ] && [ -r "$ci" ] || cannot_run "$ci not found or not readable"
[ -d "$frag" ] || cannot_run "fragment dir $frag not found"
command -v python3 >/dev/null 2>&1 || cannot_run "python3 not found"

python3 -I - "$ci" "$frag" <<'PY'
import os, sys

ci, frag = sys.argv[1:3]
BUILD = '          pnpm tauri build --config src-tauri/tauri.bundle-vad.json 2>&1 | tee "$log"'
NAMES = ["fetch-tiny-model", "workspace-test", "whisper-cmake-cache", "opus-cmake-cache", "crt-imports"]
CHECKERS = ["whisper-cmake-cache", "opus-cmake-cache", "crt-imports"]


def cannot_run(msg):
    print("native-steps: cannot run: " + msg, file=sys.stderr)
    sys.exit(3)


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read().decode("utf-8")
    except (OSError, UnicodeDecodeError) as e:
        cannot_run("%s: %s" % (path, e))


lines = read(ci).split("\n")
bad = []
start = {}
for name in NAMES:
    path = os.path.join(frag, name + ".yml")
    if not os.path.isfile(path):
        cannot_run("fragment %s not found" % path)
    text = read(path)
    if text.endswith("\n"):
        text = text[:-1]
    want = text.split("\n")
    if text == "":
        cannot_run("fragment %s is empty" % path)
    n = len(want)
    hits = [i for i in range(len(lines) - n + 1) if lines[i:i + n] == want]
    if len(hits) != 1:
        bad.append("%s.yml: occurs %d time(s) in ci.yml, want exactly 1, byte for byte (edit the step and its fragment together)" % (name, len(hits)))
        continue
    start[name] = hits[0]
    j = hits[0] + n
    while j < len(lines) and (lines[j].strip() == "" or lines[j].lstrip().startswith("#")):
        j += 1
    if j < len(lines):
        indent = len(lines[j]) - len(lines[j].lstrip(" "))
        if indent > 6:
            bad.append("%s.yml: ci.yml line %d after the step is %d spaces deep (more than 6): a key appended to the step" % (name, j + 1, indent))

builds = [i for i, l in enumerate(lines) if l == BUILD]
if len(builds) != 1:
    bad.append("tauri build: the build line '%s' occurs %d time(s) in ci.yml, want exactly 1" % (BUILD.strip(), len(builds)))
else:
    for name in CHECKERS:
        if name in start and start[name] < builds[0]:
            bad.append("%s.yml: starts at ci.yml line %d, before the tauri build line %d (it would read a restored cache, not this run's build)" % (name, start[name] + 1, builds[0] + 1))
if "workspace-test" in start and "fetch-tiny-model" in start and start["workspace-test"] < start["fetch-tiny-model"]:
    bad.append("workspace-test.yml: starts at ci.yml line %d, before fetch-tiny-model.yml (line %d)" % (start["workspace-test"] + 1, start["fetch-tiny-model"] + 1))

if bad:
    for b in bad:
        print("native-steps: " + b)
    sys.exit(1)
print("native-steps: ok: %d fragments of scripts/ci/native-steps occur once each in ci.yml, ended by the next step, the checkers after the tauri build line, the test after the fetch" % len(NAMES))
PY
rc=$?
case "$rc" in
  0 | 1 | 3) exit "$rc" ;;
  *) cannot_run "python3 exited $rc" ;;
esac
