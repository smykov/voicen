#!/usr/bin/env bash
# T-240 (decisions #332, amends #16 for the contour runner only; P-020 decides_on: the script's
# behaviour is proven by this host test): host test of scripts/ci/contour-serena.sh, the contour
# preflight's only way to give Serena a config. Red first: the script does not exist yet, so every
# case fails.
#
# THE CONTRACT of scripts/ci/contour-serena.sh [root]   (default root: the repository root)
#   list   = <root>/scripts/ci/serena-project.yml (tracked; the full project.yml, its
#            language_servers block pinned by serena-pin.sh L7)
#   target = <root>/.serena/project.yml (git-ignored, #16)
#   The list is a readable regular file -> mkdir -p <root>/.serena, the target becomes a byte-equal
#     copy of the list (an existing target is replaced), exit 0.
#   The list is missing, not a regular file or unreadable -> exit 1, stderr names
#     scripts/ci/serena-project.yml, and no target is written (the preflight then writes
#     $OUT/preflight.md and stops the stage; Serena never indexes a config it generated itself).
#   The script never reads the list as YAML.
#
# Usage: scripts/ci/contour-serena.test.sh   (host bash)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$root/scripts/ci/contour-serena.sh"
list_rel=scripts/ci/serena-project.yml
base="${TMPDIR:-/tmp}"
tmp="$(mktemp -d "$base/contour-serena.XXXXXX")" || { echo "contour-serena.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'chmod -R u+rwx "$tmp" 2>/dev/null; rm -rf "$tmp"' EXIT

failed=0
passed=0
fail() {
  echo "FAIL $1" >&2
  [ -z "${2:-}" ] || sed 's/^/       | /' <<<"$2" >&2
  failed=$((failed + 1))
}
pass() { echo "ok   $1"; passed=$((passed + 1)); }

# fixture <case>: an empty root with scripts/ci/ and no .serena/.
fixture() {
  local d="$tmp/$1"
  mkdir -p "$d/scripts/ci"
  echo "$d"
}
# run <root>: sets rc, out, err; runs the real script from an unrelated cwd.
run() {
  if [ ! -f "$script" ]; then
    rc=127 out="" err="no script $script"
    return
  fi
  (cd "$tmp" && bash "$script" "$1") >"$tmp/.out" 2>"$tmp/.err"
  rc=$?
  out="$(cat "$tmp/.out")" err="$(cat "$tmp/.err")"
}
# A list with bytes a text rewrite would lose: CRLF line, tab, non-ASCII, no final newline.
sample() {
  printf '# tracked list (test sample)\nlanguage_servers:\n- typescript\n- rust\n- markdown\n- svelte\r\nignored_paths: []\t\nname: "\xc3\xa9"' >"$1"
}

# ---- failure branch: the list cannot be read -> exit 1, names the file, writes nothing -----------
# refused <case> <root>: the script refuses and leaves no target behind.
refused() {
  run "$2"
  if [ "$rc" != 1 ]; then fail "$1: exit $rc, want 1" "$out$err"; return; fi
  if ! grep -q -F -- "$list_rel" <<<"$err"; then fail "$1: stderr does not name $list_rel" "$err"; return; fi
  if [ -e "$2/.serena/project.yml" ] || [ -L "$2/.serena/project.yml" ]; then
    fail "$1: .serena/project.yml was written"; return
  fi
  pass "$1"
}

d="$(fixture missing)"
refused "missing list -> exit 1, names the list, no .serena/project.yml" "$d"

# A directory in the list's place: unreadable as a file for every user, root included (this host
# test runs as root on the dev host, where chmod 000 does not stop a read).
d="$(fixture dir)"; mkdir "$d/$list_rel"
refused "list path is a directory -> exit 1, names the list, no .serena/project.yml" "$d"

# A dangling symlink: the name exists, the file does not.
d="$(fixture dangling)"; ln -s "$d/nowhere.yml" "$d/$list_rel"
refused "list is a dangling symlink -> exit 1, names the list, no .serena/project.yml" "$d"

# Unreadable by mode: only meaningful for a non-root user (root reads a 000 file).
d="$(fixture unreadable)"; sample "$d/$list_rel"; chmod 000 "$d/$list_rel"
if [ "$(id -u)" = 0 ]; then
  echo "skip list mode 000 -> exit 1: running as root, which reads a mode-000 file (the directory case covers 'unreadable')"
else
  refused "list mode 000 -> exit 1, names the list, no .serena/project.yml" "$d"
fi

# ---- pass branch: the list is copied byte for byte --------------------------------------------------
# copied <case> <root>: exit 0 and the target is cmp-equal to the list.
copied() {
  run "$2"
  if [ "$rc" != 0 ]; then fail "$1: exit $rc, want 0" "$out$err"; return; fi
  if [ ! -f "$2/.serena/project.yml" ]; then fail "$1: no .serena/project.yml"; return; fi
  if ! cmp -s "$2/$list_rel" "$2/.serena/project.yml"; then fail "$1: .serena/project.yml is not byte-equal to the list"; return; fi
  pass "$1"
}

d="$(fixture fresh)"; sample "$d/$list_rel"
copied "no .serena/ -> created, project.yml byte-equal to the list" "$d"

# A stale, self-generated config already there (rust only) is replaced, not kept.
d="$(fixture stale)"; sample "$d/$list_rel"; mkdir -p "$d/.serena"
printf 'languages:\n- rust\n' >"$d/.serena/project.yml"
copied ".serena/project.yml present -> replaced by the list" "$d"

# The real tracked list, once it exists, copies as well.
d="$(fixture real)"
if [ -f "$root/$list_rel" ]; then
  cp "$root/$list_rel" "$d/$list_rel"
  copied "real $list_rel -> byte-equal copy" "$d"
else
  fail "real $list_rel -> byte-equal copy: $root/$list_rel does not exist"
fi

echo "contour-serena.test: $passed passed, $failed failed"
[ "$failed" = 0 ] || exit 1
exit 0
