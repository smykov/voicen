#!/usr/bin/env bash
# T-025 (decisions #76): the NSIS installer template is a fork of the template embedded in the
# pinned tauri-cli. The fork can follow a tauri-cli bump only by hand, so the gate refuses a tree
# where the fork, the CLI version package.json asks for and the CLI version pnpm installs can
# drift apart: a `pnpm install` that moves @tauri-apps/cli to another 2.x would otherwise build
# installers from a template written for a different bundler (docs/decisions/installer.md).
#
# Contract:
#   - <root>/src-tauri/windows/installer.nsi exists and, within its first 20 lines, has exactly
#     one header line (CR line ends tolerated)
#       ; upstream: tauri-cli X.Y.Z crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi
#     X.Y.Z decimal. A missing file, a missing, late or repeated header is a violation.
#   - <root>/src-tauri/tauri.conf.json bundle.windows.nsis.template is "windows/installer.nsi"
#     (resolved against src-tauri, so the fork is the template the bundler uses).
#   - <root>/package.json devDependencies "@tauri-apps/cli" is an exact X.Y.Z (no range, no
#     ^, ~, x, tag or pre-release).
#   - <root>/node_modules/@tauri-apps/cli/package.json (the manifest pnpm installed from the
#     lockfile it read) has "name" "@tauri-apps/cli" and "version" an exact X.Y.Z (compared as
#     is: no trimming, no pre-release or build suffix).
#   - Every JSON string read here is compared exactly as the file holds it (T-180 I-2): a string
#     holding a control character (Unicode Cc: NUL, LF, CR, DEL, C1) is refused inside python3 and
#     is a violation naming the JSON-escaped value, so no shell capture can strip or drop it.
#   - The header version, the package.json version and the installed version are equal.
#   pnpm-lock.yaml is not read (T-093, P-020): an own reading of YAML decides on a model of it;
#   the lockfile specifier equals package.json by pnpm's own --frozen-lockfile refusal.
#   - rmdir lines (T-156, FR-041, decisions #197): every line of the fork and of
#     <root>/src-tauri/windows/installer-hooks.nsh that contains the case-insensitive raw token
#     'rmdir', comments included, must, CR stripped and prefixed with '<repo-relative file>:', be
#     byte-identical to a line of the owned list <root>/scripts/ci/nsis-rmdir-lines.txt (CR in the
#     list tolerated). A list line holding /r as a whole token (case-insensitive; bounded by
#     whitespace, the '<file>:' colon or the line end, so /REBOOTOK is not /r) is a violation
#     (T-289), so no listed line is a recursive delete, which follows a junction (NSIS 3.11 util.c
#     myDelete). Any other rmdir line is a violation (fail-closed); a listed line absent from its
#     file is not. No reading of other NSIS flags or argument order. A missing hooks file is a
#     violation, as for the fork; a fork or hooks file that exists but cannot be read is exit 3,
#     never zero rmdir lines.
#     Not caught: a deletion through a header included from outside these two files, through
#     ExecWait cmd /c rd, or through a token split with !define; a walker that is wrong but keeps
#     the listed lines (the Windows CI uninstall steps W4 to W6 prove that).
#   Every violation is listed (one line each, naming the file and the values), not only the first.
#
# Usage: scripts/ci/nsis-fork.sh [root]   (root: the repository)
# Exit 0: ok. Exit 1: violation(s) listed. Exit 3: cannot run (package.json, tauri.conf.json,
# scripts/ci/nsis-rmdir-lines.txt or the installed node_modules/@tauri-apps/cli/package.json
# missing, unreadable or not valid JSON, the fork or the hooks file present but unreadable,
# python3 missing); never reported as a pass.
# Host bash, python3 (stdlib json only).
set -uo pipefail
root="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
cannot_run() { echo "nsis-fork: cannot run: $1" >&2; exit 3; }
[ -d "$root" ] || cannot_run "root $root is not a directory"
fork="src-tauri/windows/installer.nsi"
conf="src-tauri/tauri.conf.json"
pkg="package.json"
hooks="src-tauri/windows/installer-hooks.nsh"
rmlist="scripts/ci/nsis-rmdir-lines.txt"
for f in "$pkg" "$conf" "$rmlist"; do
  [ -f "$root/$f" ] && [ -r "$root/$f" ] || cannot_run "$root/$f not found or not readable"
done
command -v python3 > /dev/null || cannot_run "python3 not found"

found=""
add() { found="$found  $1"$'\n'; }
exact() { [[ "$1" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; }

# ---- the fork's header ------------------------------------------------------------------------
header=""
if [ ! -f "$root/$fork" ]; then
  add "$fork: missing (the fork of the tauri-cli NSIS template, decisions #76)"
else
  hits="$(head -n 20 "$root/$fork" | tr -d '\r' |
    grep -cE '^; upstream: tauri-cli [0-9]+\.[0-9]+\.[0-9]+ crates/tauri-bundler/src/bundle/windows/nsis/installer\.nsi$')"
  if [ "$hits" = 1 ]; then
    header="$(head -n 20 "$root/$fork" | tr -d '\r' |
      sed -nE 's#^; upstream: tauri-cli ([0-9]+\.[0-9]+\.[0-9]+) crates/tauri-bundler/src/bundle/windows/nsis/installer\.nsi$#\1#p')"
  else
    add "$fork: $hits upstream header line(s) in the first 20 lines, want exactly 1: '; upstream: tauri-cli X.Y.Z crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi'"
  fi
fi

# ---- tauri.conf.json template and package.json specifier (stdlib json) -------------------------
json_get() {
  python3 -I -c '
import json, sys, unicodedata
try:
    with open(sys.argv[1], encoding="utf-8") as f:
        node = json.load(f)
except Exception as e:
    print("ERROR %s" % e); sys.exit(0)
for key in sys.argv[2:]:
    if not isinstance(node, dict) or key not in node:
        print("ABSENT"); sys.exit(0)
    node = node[key]
if isinstance(node, str) and any(unicodedata.category(ch) == "Cc" for ch in node):
    print("CONTROL %s" % json.dumps(node)); sys.exit(0)
print("VALUE %s" % (node if isinstance(node, str) else json.dumps(node)))
' "$@"
}
tpl="$(json_get "$root/$conf" bundle windows nsis template)" || cannot_run "python3 failed on $conf"
case "$tpl" in
  "VALUE windows/installer.nsi") ;;
  ERROR*) cannot_run "$conf is not valid JSON (${tpl#ERROR })" ;;
  CONTROL*) add "$conf: bundle.windows.nsis.template is ${tpl#CONTROL } (JSON-escaped), a control character in the value, want \"windows/installer.nsi\"" ;;
  ABSENT) add "$conf: bundle.windows.nsis.template is not set, want \"windows/installer.nsi\" (the bundler would use its own template, not the fork)" ;;
  *) add "$conf: bundle.windows.nsis.template is \"${tpl#VALUE }\", want \"windows/installer.nsi\"" ;;
esac
spec="$(json_get "$root/$pkg" devDependencies @tauri-apps/cli)" || cannot_run "python3 failed on $pkg"
case "$spec" in
  ERROR*) cannot_run "$pkg is not valid JSON (${spec#ERROR })" ;;
  ABSENT) spec=""; add "$pkg: devDependencies has no \"@tauri-apps/cli\"" ;;
  CONTROL*) add "$pkg: devDependencies \"@tauri-apps/cli\" is ${spec#CONTROL } (JSON-escaped), a control character in the value, not an exact X.Y.Z version"; spec="" ;;
  *)
    spec="${spec#VALUE }"
    exact "$spec" || add "$pkg: devDependencies \"@tauri-apps/cli\" is \"$spec\", not an exact X.Y.Z version (the fork follows one tauri-cli version)"
    ;;
esac

# ---- the installed @tauri-apps/cli (T-093, P-020) -------------------------------------------------
# The manifest pnpm wrote into node_modules from the lockfile it read: its version is the CLI that
# builds the installer. pnpm-lock.yaml is not read (the specifier equality is pnpm's own
# --frozen-lockfile refusal); no YAML is modelled here.
im="node_modules/@tauri-apps/cli/package.json"
[ -f "$root/$im" ] && [ -r "$root/$im" ] ||
  cannot_run "$root/$im not found or not readable (run pnpm install --frozen-lockfile)"
iname="$(json_get "$root/$im" name)" || cannot_run "python3 failed on $im"
case "$iname" in
  "VALUE @tauri-apps/cli") ;;
  ERROR*) cannot_run "$im is not valid JSON (${iname#ERROR })" ;;
  ABSENT) add "$im: has no \"name\", want \"@tauri-apps/cli\"" ;;
  CONTROL*) add "$im: name is ${iname#CONTROL } (JSON-escaped), a control character in the value, want \"@tauri-apps/cli\"" ;;
  *) add "$im: name is \"${iname#VALUE }\", want \"@tauri-apps/cli\"" ;;
esac
iver="$(json_get "$root/$im" version)" || cannot_run "python3 failed on $im"
case "$iver" in
  ERROR*) cannot_run "$im is not valid JSON (${iver#ERROR })" ;;
  ABSENT) iver=""; add "$im: has no \"version\"" ;;
  CONTROL*) add "$im: version ${iver#CONTROL } (JSON-escaped) holds a control character, not an exact X.Y.Z"; iver="" ;;
  *)
    iver="${iver#VALUE }"
    exact "$iver" || { add "$im: version \"$iver\" is not an exact X.Y.Z"; iver=""; }
    ;;
esac

# ---- the three versions agree ---------------------------------------------------------------------
if [ -n "$header" ] && exact "$spec" && [ -n "$iver" ]; then
  if [ "$header" != "$spec" ] || [ "$header" != "$iver" ]; then
    add "versions differ: $fork header tauri-cli $header, $pkg @tauri-apps/cli $spec, installed $im $iver (re-fork the template from the new tauri-cli or pin the CLI back, then pnpm install --frozen-lockfile)"
  fi
elif [ -n "$header" ] && [ -n "$iver" ] && [ "$header" != "$iver" ]; then
  add "versions differ: $fork header tauri-cli $header, installed $im $iver"
fi

# ---- rmdir lines of the fork and the hooks (T-156) ---------------------------------------------------
owned="$(tr -d '\r' < "$root/$rmlist")" || cannot_run "$root/$rmlist could not be read"
# T-289: the list itself holds no recursive delete: no line with /r as a whole token (any case;
# bounded by whitespace, the '<file>:' colon or the line end, so /REBOOTOK is not /r).
while IFS= read -r hit; do
  [ -n "$hit" ] || continue
  add "$rmlist:${hit%%:*}: owned rmdir line holds /r (a recursive delete follows junctions, FR-041): ${hit#*:}"
done <<<"$(grep -n -i -E '(^|[[:space:]:])/r([[:space:]]|$)' <<<"$owned")"
for f in "$fork" "$hooks"; do
  if [ ! -f "$root/$f" ]; then
    [ "$f" = "$fork" ] || add "$f: missing (the hooks file whose rmdir lines the list $rmlist owns)"
    continue
  fi
  # One read per scanned file, its status checked: a failed read is exit 3, never zero hits (T-289).
  content="$(tr -d '\r' < "$root/$f")" || cannot_run "$root/$f could not be read"
  while IFS= read -r hit; do
    [ -n "$hit" ] || continue
    n="${hit%%:*}"
    text="${hit#*:}"
    grep -qxF -- "$f:$text" <<<"$owned" ||
      add "$f:$n: rmdir line not on the owned list $rmlist (a recursive delete follows junctions, FR-041): $text"
  done <<<"$(grep -n -i -F 'rmdir' <<<"$content")"
done

if [ -n "$found" ]; then
  {
    echo "nsis-fork: FAIL: the NSIS template fork must match the exactly pinned tauri-cli (decisions #76):"
    printf '%s' "$found"
  } >&2
  exit 1
fi
echo "nsis-fork: ok: $fork is the fork of tauri-cli $header, pinned exactly in $pkg and installed ($im); every rmdir line of the fork and the hooks is on $rmlist"
