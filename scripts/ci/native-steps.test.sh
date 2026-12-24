#!/usr/bin/env bash
# T-180 (I-3, T-099 v3#N1): host test of scripts/ci/native-steps.sh, the make check tripwire on the
# ci.yml wiring of the windows job's native checks. Contract of the script under test:
#   scripts/ci/native-steps.sh [<root>]   <root> defaults to the repository root and holds
#   .github/workflows/ci.yml and scripts/ci/native-steps/*.yml, the owned byte-exact step fragments
#   fetch-tiny-model, workspace-test, whisper-cmake-cache, opus-cmake-cache, crt-imports.
#   Exit 0 ok; exit 1 a violation, the output names the fragment file (or the build line); exit 3
#   cannot run (no ci.yml, no fragment dir).
# Cases are the real ci.yml, then copies of it with one mutation each (a mutation that did not
# apply is itself a FAIL, as in the T-228 cases of release-guard.test.sh). The mutations are the
# five survivors of T-099.validation/3.md and the cases the T-180 analysis lists:
#   S-Y02 whisper step removed, opus step removed, S-Y03 CRT step removed, S-Y04 the step-level
#   `if: ${{ !cancelled() }}` dropped from each checker step, S-Y06 `--exclude voicen-whisper`
#   added to the workspace test, S-Y07 the GITHUB_ENV echo removed, fetch step removed, a key
#   appended right after a run: line, the same key below a comment line, a checker step moved above
#   the build line, the build line removed or doubled, a fragment twice, the test step before the
#   fetch step. Missing ci.yml or fragment dir: exit 3.
# Usage: scripts/ci/native-steps.test.sh   (host bash, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/native-steps.sh"
real="$root/.github/workflows/ci.yml"
[ -f "$real" ] || { echo "native-steps.test: cannot run: $real not found" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "native-steps.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

failed=0
passed=0
if [ ! -x "$script" ]; then
  echo "FAIL: $script not found or not executable (missing behaviour: the tripwire does not exist)" >&2
  failed=$((failed + 1))
fi

# tree <case> <mutation or ->: <tmp>/<case> with the real fragments and ci.yml mutated by name.
tree() {
  local d="$tmp/$1"
  mkdir -p "$d/.github/workflows" "$d/scripts/ci"
  [ ! -d "$root/scripts/ci/native-steps" ] || cp -r "$root/scripts/ci/native-steps" "$d/scripts/ci/native-steps"
  if [ "$2" = - ]; then
    cp "$real" "$d/.github/workflows/ci.yml"
  else
    python3 -I - "$real" "$d/.github/workflows/ci.yml" "$2" <<'PY' || { echo "FAIL $1: the mutation $2 did not apply" >&2; failed=$((failed + 1)); return 1; }
import sys
src, dst, mut = sys.argv[1:4]
lines = open(src, encoding="utf-8").read().split("\n")
N = {
    "fetch": "Fetch the tiny whisper model (T-099)",
    "test": "Test the workspace except the shell",
    "whisper": "whisper.cpp build configuration in every whisper-rs-sys CMakeCache.txt (T-099)",
    "opus": "libopus C runtime in every opusic-sys CMakeCache.txt and opus.lib (T-117)",
    "crt": "C runtime of every exe linking whisper.cpp (dumpbin dependents, T-099)",
}
BUILD = '          pnpm tauri build --config src-tauri/tauri.bundle-vad.json 2>&1 | tee "$log"'
BUNDLE = "      - name: Bundle the installer, with no NSIS download by the bundler (T-102, T-283)"

def span(key):
    """(start, end) of the step: its '      - name:' line to the last line before the next line at
    most 6 spaces deep that is not blank (a comment or the next step)."""
    hits = [i for i, l in enumerate(lines) if l == "      - name: " + N[key]]
    assert len(hits) == 1, key
    s = hits[0]
    e = s + 1
    while e < len(lines) and (lines[e].strip() == "" or len(lines[e]) - len(lines[e].lstrip(" ")) > 6):
        e += 1
    while lines[e - 1].strip() == "":
        e -= 1
    return s, e

def remove(key):
    s, e = span(key)
    del lines[s:e]

def drop_line(key, text):
    s, e = span(key)
    idx = [i for i in range(s, e) if lines[i] == text]
    assert len(idx) == 1, (key, text)
    del lines[idx[0]]

def replace_in(key, old, new):
    s, e = span(key)
    idx = [i for i in range(s, e) if old in lines[i]]
    assert len(idx) == 1, (key, old)
    lines[idx[0]] = lines[idx[0]].replace(old, new)

def move_above_build(key):
    s, e = span(key)
    block = lines[s:e]
    del lines[s:e]
    b = lines.index(BUNDLE)
    lines[b:b] = block

IF = "        if: ${{ !cancelled() }}"
KEY = "        continue-on-error: true"
if mut == "whisper-removed": remove("whisper")
elif mut == "opus-removed": remove("opus")
elif mut == "crt-removed": remove("crt")
elif mut == "fetch-removed": remove("fetch")
elif mut == "test-removed": remove("test")
elif mut == "whisper-uncancelled": drop_line("whisper", IF)
elif mut == "opus-uncancelled": drop_line("opus", IF)
elif mut == "crt-uncancelled": drop_line("crt", IF)
elif mut == "exclude-whisper": replace_in("test", "--exclude voicen ", "--exclude voicen --exclude voicen-whisper ")
elif mut == "test-timeout": drop_line("test", "        timeout-minutes: 30")
elif mut == "env-not-exported": drop_line("fetch", '          echo "VOICEN_WHISPER_TEST_MODELS_DIR=$MODELS_DIR" >> "$GITHUB_ENV"')
elif mut == "key-after-run":
    s, e = span("whisper")
    run = [i for i in range(s, e) if lines[i].startswith("        run:")][0]
    lines.insert(run + 1, KEY)
elif mut == "key-below-comment":
    s, e = span("whisper")
    j = e
    while lines[j].strip() == "" or lines[j].lstrip().startswith("#"):
        j += 1
    assert j > e and lines[j].startswith("      - name:"), "no comment after the whisper step"
    lines.insert(j, KEY)
elif mut == "whisper-above-build": move_above_build("whisper")
elif mut == "opus-above-build": move_above_build("opus")
elif mut == "crt-above-build": move_above_build("crt")
elif mut == "build-removed":
    assert lines.count(BUILD) == 1
    lines.remove(BUILD)
elif mut == "build-doubled":
    assert lines.count(BUILD) == 1
    lines.insert(lines.index(BUILD), BUILD)
elif mut == "whisper-twice":
    s, e = span("whisper")
    lines[e:e] = lines[s:e]
elif mut == "test-before-fetch":
    s, e = span("test")
    block = lines[s:e]
    del lines[s:e]
    f, _ = span("fetch")
    lines[f:f] = block
else:
    raise SystemExit("unknown mutation " + mut)
assert "\n".join(lines) != open(src, encoding="utf-8").read(), "no change"
open(dst, "w", encoding="utf-8").write("\n".join(lines))
PY
  fi
}

# check <case> <want exit> <needle>...: runs the script on the case's root.
check() {
  local c="$1" want="$2" out rc n miss=""
  shift 2
  [ -d "$tmp/$c" ] || return 0
  out="$("$script" "$tmp/$c" 2>&1)"
  rc=$?
  for n in "$@"; do grep -qF -- "$n" <<<"$out" || miss="$miss '$n'"; done
  if [ "$rc" -ne "$want" ] || [ -n "$miss" ]; then
    echo "FAIL $c: exit $rc (want $want)${miss:+, output lacks$miss}" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  else
    echo "ok   $c: exit $rc"
    passed=$((passed + 1))
  fi
}
# bad <case> <mutation> <needle>...: a mutated copy must be exit 1 naming each needle.
bad() {
  local c="$1" m="$2"
  shift 2
  tree "$c" "$m" && check "$c" 1 "$@"
}

# ---- the real ci.yml passes ---------------------------------------------------------------------
tree real -
check real 0 "ok"

# ---- the five survivors of T-099.validation/3.md ------------------------------------------------
bad s-y02-whisper-removed whisper-removed whisper-cmake-cache.yml
bad s-y03-crt-removed crt-removed crt-imports.yml
bad s-y04-whisper-uncancelled whisper-uncancelled whisper-cmake-cache.yml
bad s-y04-opus-uncancelled opus-uncancelled opus-cmake-cache.yml
bad s-y04-crt-uncancelled crt-uncancelled crt-imports.yml
bad s-y06-exclude-whisper exclude-whisper workspace-test.yml
bad s-y07-env-not-exported env-not-exported fetch-tiny-model.yml
# ---- the other owned steps ------------------------------------------------------------------------
bad opus-removed opus-removed opus-cmake-cache.yml
bad fetch-removed fetch-removed fetch-tiny-model.yml
bad test-removed test-removed workspace-test.yml
bad test-timeout-dropped test-timeout workspace-test.yml
bad whisper-twice whisper-twice whisper-cmake-cache.yml
# ---- a key appended to a step ----------------------------------------------------------------------
bad key-after-run key-after-run whisper-cmake-cache.yml
bad key-below-comment key-below-comment whisper-cmake-cache.yml
# ---- the order: checkers after this run's build, the test after the fetch ---------------------------
bad whisper-above-build whisper-above-build whisper-cmake-cache.yml "tauri build"
bad opus-above-build opus-above-build opus-cmake-cache.yml "tauri build"
bad crt-above-build crt-above-build crt-imports.yml "tauri build"
bad build-removed build-removed "tauri build"
bad build-doubled build-doubled "tauri build"
bad test-before-fetch test-before-fetch workspace-test.yml

# ---- cannot run -------------------------------------------------------------------------------------
tree no-ci -
rm "$tmp/no-ci/.github/workflows/ci.yml"
check no-ci 3 "cannot run"
tree no-fragments -
rm -r "$tmp/no-fragments/scripts/ci/native-steps" 2>/dev/null
check no-fragments 3 "cannot run"

if [ "$failed" != 0 ]; then
  echo "native-steps.test: $failed case(s) failed, $passed ok" >&2
  exit 1
fi
echo "native-steps.test: ok: $passed cases as expected"
