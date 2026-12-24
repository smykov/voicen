#!/usr/bin/env bash
# T-025 (decisions #76): host test of scripts/ci/nsis-fork.sh, the gate check that the NSIS
# template fork (src-tauri/windows/installer.nsi), the exact @tauri-apps/cli pin in package.json
# and the @tauri-apps/cli version pnpm installed agree, and that tauri.conf.json uses the fork.
# Contract: the header of nsis-fork.sh. Cases are fixture trees built in a temp dir:
#   ok-*  exit 0 and "ok:";  v-*  exit 1, every listed needle in the output;  c-*  exit 3 and
#   "cannot run". Then the real repository must pass (exit 0): that case is red until T-025's fork
#   and pin land.
#
# Contract change (T-156, decisions #197): every rmdir line of the fork and of installer-hooks.nsh
# must be on the owned list scripts/ci/nsis-rmdir-lines.txt (see the header of nsis-fork.sh); the
# mk helper writes the hooks file and a copy of the list into every tree. real-repo is red until
# T-083 removes the hooks' RMDir /r (installer-hooks.nsh).
#
# Contract change (T-093, P-020, as T-092/T-038 did for their guards): the installed version is
# the "version" of <root>/node_modules/@tauri-apps/cli/package.json (the manifest pnpm wrote from
# the lockfile it read; its "name" must be "@tauri-apps/cli", its version an exact X.Y.Z), read
# with python3 stdlib json. pnpm-lock.yaml is no longer read at all: the awk reading of it decided
# on a model of YAML (v-lock-quote-split, v-lock-quote-split-2 passed the old guard with a lockfile
# pnpm reads as 2.13.0), and the lockfile specifier equality is pnpm's own --frozen-lockfile
# refusal. So the old cases that exercised only the awk reader went: v-lock-stale-specifier,
# v-lock-no-entry, v-lock-wrong-block (lockfile shape, not read any more), and c-no-lock became
# ok-no-lock (a missing lockfile is not the guard's concern). A missing installed manifest is
# c-not-installed (exit 3: run pnpm install --frozen-lockfile), never a pass. Every tree carries a
# decoy node_modules/@tauri-apps/cli-linux-x64-gnu/package.json at 2.99.0.
# Usage: scripts/ci/nsis-fork.test.sh   (host bash, python3)
# Exit 0: every case as expected. Exit 1: a case differs (listed), or the script is missing.
# Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
script="$root/scripts/ci/nsis-fork.sh"
if [ ! -x "$script" ]; then
  echo "nsis-fork.test: FAIL: $script not found or not executable" >&2
  exit 1
fi
tmp="$(mktemp -d)" || { echo "nsis-fork.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

up='crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi'

# mk <case> <header line or -> <package.json spec> <lock specifier> <lock version> [template or -]
#    [installed version or -]
# A tree shaped like the repository, with decoys: @tauri-apps/api (^2) before the CLI in both
# package.json and the lockfile, the platform packages of the CLI in the packages section and in
# node_modules at another version (2.99.0), and a "; upstream:" decoy comment far below the
# header. The installed manifest node_modules/@tauri-apps/cli/package.json gets the installed
# version (default: the lock version without a peer suffix or quotes, as pnpm would install it);
# "-" leaves it out.
mk() {
  local i d="$tmp/$1" hdr="$2" spec="$3" lspec="$4" lver="$5" tpl="${6:-windows/installer.nsi}"
  local inst
  if [ $# -ge 7 ]; then inst="$7"; else inst="${lver%%(*}"; inst="${inst#\'}"; inst="${inst%\'}"; fi
  mkdir -p "$d/src-tauri/windows"
  if [ "$hdr" != - ]; then
    {
      [ -z "$hdr" ] || printf '%s\n' "$hdr"
      printf '; Voicen fork. Edits: PageLeaveReinstall passes /UPDATE /P; data checkbox removed.\n'
      printf 'Unicode true\nManifestDPIAware true\n'
      for i in $(seq 1 30); do printf '; filler %s\n' "$i"; done
      printf '; upstream: tauri-cli 9.9.9 %s\n' "$up"
      printf 'Function PageLeaveReinstall\nFunctionEnd\n'
      printf '%s\n' '  RMDir /REBOOTOK "$INSTDIR\\{{this}}"' '  RMDir "$INSTDIR"' '      RMDir "$SMPROGRAMS\$AppStartMenuFolder"'
    } > "$d/src-tauri/windows/installer.nsi"
  fi
  # The hooks file and the owned rmdir list (T-156): the list is the repository's own, the hooks
  # file holds the two lines the list owns for it.
  printf '%s\n' 'Function un.VoicenRemoveEntry' '    RMDir "$R0"' 'FunctionEnd' \
    'Function un.VoicenPostUninstall' '      RMDir "$LOCALAPPDATA\Voicen"' 'FunctionEnd' \
    > "$d/src-tauri/windows/installer-hooks.nsh"
  mkdir -p "$d/scripts/ci"
  cp "$root/scripts/ci/nsis-rmdir-lines.txt" "$d/scripts/ci/nsis-rmdir-lines.txt"
  local tline=""
  [ "$tpl" = - ] || tline="\"template\": \"$tpl\","
  cat > "$d/src-tauri/tauri.conf.json" <<EOF
{
  "productName": "Voicen",
  "version": "0.1.0",
  "bundle": {
    "targets": ["nsis"],
    "windows": {
      "wix": { "template": "decoy.wxs" },
      "nsis": {
        $tline
        "installMode": "currentUser",
        "compression": "zlib"
      }
    }
  }
}
EOF
  cat > "$d/package.json" <<EOF
{
  "name": "voicen",
  "version": "0.1.0",
  "dependencies": {
    "@tauri-apps/api": "^2"
  },
  "devDependencies": {
    "@playwright/test": "^1.63.0",
    "@tauri-apps/cli": "$spec",
    "vite": "^8.0.16"
  }
}
EOF
  cat > "$d/pnpm-lock.yaml" <<EOF
lockfileVersion: '6.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

dependencies:
  '@tauri-apps/api':
    specifier: ^2
    version: 2.12.1

devDependencies:
  '@playwright/test':
    specifier: ^1.63.0
    version: 1.63.0
  '@tauri-apps/cli':
    specifier: $lspec
    version: $lver
  vite:
    specifier: ^8.0.16
    version: 8.3.2

packages:

  /@tauri-apps/cli-linux-x64-gnu@2.99.0:
    resolution: {integrity: sha512-decoy}
    engines: {node: '>= 10'}
    dev: true

  /@tauri-apps/cli@$lver:
    resolution: {integrity: sha512-decoy}
    engines: {node: '>= 10'}
    hasBin: true
    dev: true
EOF
  installed "$1" @tauri-apps/cli-linux-x64-gnu 2.99.0 cli-linux-x64-gnu
  [ "$inst" = - ] || installed "$1" @tauri-apps/cli "$inst"
}

# installed <case> <name> <version> [dir under node_modules/@tauri-apps, default cli]: writes the
# package manifest pnpm leaves in node_modules.
installed() {
  local m="$tmp/$1/node_modules/@tauri-apps/${4:-cli}"
  mkdir -p "$m"
  cat > "$m/package.json" <<EOF
{
  "name": "$2",
  "version": "$3",
  "description": "Command line interface for building Tauri apps",
  "bin": { "tauri": "tauri.js" },
  "optionalDependencies": {
    "@tauri-apps/cli-linux-x64-gnu": "2.99.0"
  }
}
EOF
}

# lock_entry <case> <line>...: replaces the two body lines of the root devDependencies
# '@tauri-apps/cli' entry in the case's pnpm-lock.yaml with the given lines (written as is).
lock_entry() {
  local f="$tmp/$1/pnpm-lock.yaml" body
  shift
  body="$(printf '%s\n' "$@")"
  BODY="$body" python3 -I -c '
import os, sys
p = sys.argv[1]
lines = open(p).read().split("\n")
i = lines.index("devDependencies:")
k = lines.index("  \x27@tauri-apps/cli\x27:", i)
lines[k + 1:k + 3] = os.environ["BODY"].rstrip("\n").split("\n")
open(p, "w").write("\n".join(lines))
' "$f"
}

failed=0
passed=0
# check <case> <want exit> <needle>...: runs the script on the case's tree.
check() {
  local c="$1" want="$2" out rc n miss=""
  shift 2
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
H="; upstream: tauri-cli 2.12.1 $up"

# ---- good trees ---------------------------------------------------------------------------------
mk ok-match "$H" 2.12.1 2.12.1 2.12.1
check ok-match 0 "ok:" "2.12.1"
mk ok-other-version "; upstream: tauri-cli 2.13.0 $up" 2.13.0 2.13.0 2.13.0
check ok-other-version 0 "ok:" "2.13.0"
mk ok-crlf "$H" 2.12.1 2.12.1 2.12.1
sed -i 's/$/\r/' "$tmp/ok-crlf/src-tauri/windows/installer.nsi" "$tmp/ok-crlf/pnpm-lock.yaml" \
  "$tmp/ok-crlf/src-tauri/windows/installer-hooks.nsh" "$tmp/ok-crlf/scripts/ci/nsis-rmdir-lines.txt" \
  "$tmp/ok-crlf/node_modules/@tauri-apps/cli/package.json"
check ok-crlf 0 "ok:"
mk ok-lock-quoted "$H" 2.12.1 "'2.12.1'" "2.12.1(decoy@1.0.0)"
check ok-lock-quoted 0 "ok:"

# ---- header ---------------------------------------------------------------------------------------
mk v-header-lock-mismatch "; upstream: tauri-cli 2.12.0 $up" 2.12.1 2.12.1 2.12.1
check v-header-lock-mismatch 1 "versions differ" "2.12.0" "2.12.1"
mk v-header-missing "" 2.12.1 2.12.1 2.12.1
check v-header-missing 1 "installer.nsi" "upstream header"
mk v-fork-missing - 2.12.1 2.12.1 2.12.1
check v-fork-missing 1 "src-tauri/windows/installer.nsi: missing"
mk v-header-twice "$H"$'\n'"$H" 2.12.1 2.12.1 2.12.1
check v-header-twice 1 "2 upstream header"
mk v-header-other-path "; upstream: tauri-cli 2.12.1 crates/tauri-bundler/src/bundle/windows/nsis/utils.nsh" 2.12.1 2.12.1 2.12.1
check v-header-other-path 1 "upstream header"
mk v-header-not-semver "; upstream: tauri-cli 2.12 $up" 2.12.1 2.12.1 2.12.1
check v-header-not-semver 1 "upstream header"

# ---- package.json specifier -------------------------------------------------------------------------
i=0
for s in '^2' '~2.12.1' '^2.12.1' '>=2.12.1' '2.12.x' '2' 'latest' '2.12.1-rc.1' '02.12.1'; do
  i=$((i + 1))
  c="v-spec-$i"
  mk "$c" "$H" "$s" "$s" 2.12.1
  check "$c" 1 "package.json" "\"$s\", not an exact"
done
# Today's repository shape: no fork, caret specifier. Both are listed.
mk v-today - '^2' '^2' 2.12.1 -
check v-today 1 "installer.nsi: missing" "\"^2\", not an exact" "template is not set"

# ---- installed @tauri-apps/cli (node_modules manifest; the lockfile is not read, T-093) ------------
I="node_modules/@tauri-apps/cli/package.json"
# pnpm installed 2.13.0 from a lockfile that moved: the fork and the pin stay at 2.12.1.
mk v-lock-version-differs "$H" 2.12.1 2.12.1 2.13.0
check v-lock-version-differs 1 "versions differ" "2.13.0" "$I"
# The T-086 reviewer's lockfile (T-086.reviews/1.md finding 1): a quoted scalar spanning lines.
# YAML (and pnpm) read version 2.13.0, the old awk reader read 2.12.1 and passed (exit 0).
mk v-lock-quote-split "$H" 2.12.1 2.12.1 2.12.1 "" 2.13.0
lock_entry v-lock-quote-split "    version: 2.13.0" "    specifier: '2.12.1" "    version: 2.12.1'"
check v-lock-quote-split 1 "versions differ" "2.13.0" "$I"
# probe2 (T-093 investigation): passes pnpm's frozen specifier check, pnpm installs 2.13.0; the
# old guard passed it (exit 0).
mk v-lock-quote-split-2 "$H" 2.12.1 2.12.1 2.12.1 "" 2.13.0
lock_entry v-lock-quote-split-2 "    specifier: 2.12.1" "    version: 2.13.0" "    x: '" "    version: 2.12.1'"
check v-lock-quote-split-2 1 "versions differ" "2.13.0" "$I"
# The lockfile says 2.12.1, but node_modules holds 2.13.0: the installed one decides.
mk v-installed-differs "$H" 2.12.1 2.12.1 2.12.1 "" 2.13.0
check v-installed-differs 1 "versions differ" "2.13.0" "$I"
# The pin moved alone: fork and installed CLI at 2.12.1, package.json at 2.13.0.
mk v-spec-differs "$H" 2.13.0 2.13.0 2.13.0 "" 2.12.1
check v-spec-differs 1 "versions differ" "2.13.0" "package.json"
# The installed version is compared as an exact X.Y.Z, not normalised.
i=0
for s in '2.12.1-rc.1' '2.12.1+build.1' '^2.12.1' '2.12' '02.12.1' ' 2.12.1' '2.12.1 ' 'v2.12.1' ''; do
  i=$((i + 1))
  c="v-installed-not-exact-$i"
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1 "" "$s"
  check "$c" 1 "$I"
done
# T-180 (I-2): a control character in a JSON string is refused as is, never stripped by $(...) or
# dropped by bash. The JSON escapes are written literally (backslash n, backslash u0000).
for e in '\n' '\u0000' '\r' '\u007f' '\u0085'; do
  c="v-installed-version-ctl-$e"; c="${c//\\/}"
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1 "" "2.12.1$e"
  case "$e" in '\n'|'\u0000') check "$c" 1 "$I" "$e" ;; *) check "$c" 1 "$I" ;; esac
done
for e in '\n' '\u0000'; do
  c="v-installed-name-ctl-$e"; c="${c//\\/}"
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1 "" -
  installed "$c" "@tauri-apps/cli$e" 2.12.1
  check "$c" 1 "$I" "$e"
  c="v-tpl-ctl-$e"; c="${c//\\/}"
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1 "windows/installer.nsi$e"
  check "$c" 1 "template" "$e"
done
# A version that is not a string (JSON number) is not X.Y.Z either.
mk v-installed-not-exact-number "$H" 2.12.1 2.12.1 2.12.1
sed -i 's/"version": "2.12.1"/"version": 2.12/' "$tmp/v-installed-not-exact-number/$I"
check v-installed-not-exact-number 1 "$I"
# No "version" key at all.
mk v-installed-no-version "$H" 2.12.1 2.12.1 2.12.1
sed -i '/"version":/d' "$tmp/v-installed-no-version/$I"
check v-installed-no-version 1 "$I"
# The manifest at the CLI's path is another package's (a platform package, a fork, a stub).
mk v-installed-wrong-name "$H" 2.12.1 2.12.1 2.12.1 "" -
installed v-installed-wrong-name @tauri-apps/cli-linux-x64-gnu 2.12.1
check v-installed-wrong-name 1 "$I" "@tauri-apps/cli-linux-x64-gnu"
mk v-installed-no-name "$H" 2.12.1 2.12.1 2.12.1
sed -i '/"name":/d' "$tmp/v-installed-no-name/$I"
check v-installed-no-name 1 "$I"
# The lockfile is not read: none, or one the awk reader could not parse, decides nothing.
mk ok-no-lock "$H" 2.12.1 2.12.1 2.12.1
rm "$tmp/ok-no-lock/pnpm-lock.yaml"
check ok-no-lock 0 "ok:" "2.12.1"
mk ok-lock-stale-not-read "$H" 2.12.1 '^2' 2.99.0 "" 2.12.1
check ok-lock-stale-not-read 0 "ok:" "2.12.1"

# ---- tauri.conf.json --------------------------------------------------------------------------------
mk v-template-unset "$H" 2.12.1 2.12.1 2.12.1 -
check v-template-unset 1 "bundle.windows.nsis.template is not set"
mk v-template-other "$H" 2.12.1 2.12.1 2.12.1 installer.nsi
check v-template-other 1 "template is \"installer.nsi\""

# ---- rmdir lines (T-156, decisions #197): the owned list scripts/ci/nsis-rmdir-lines.txt ---------
F=src-tauri/windows/installer.nsi
K=src-tauri/windows/installer-hooks.nsh
# rmdir_case <case> <file> <line> <needle>...: a good tree plus <line> appended to <file>; exit 1.
rmdir_case() {
  local c="$1" f="$2" line="$3"
  shift 3
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1
  printf '%s\n' "$line" >> "$tmp/$c/$f"
  check "$c" 1 "rmdir line not on the owned list" "$@"
}
mk ok-hooks-without-rmdir "$H" 2.12.1 2.12.1 2.12.1
printf 'Function un.X\nFunctionEnd\n' > "$tmp/ok-hooks-without-rmdir/$K"
check ok-hooks-without-rmdir 0 "ok:"
rmdir_case v-rmdir-fork-recursive "$F" '  RMDir /r "$INSTDIR"' "$F:" '/r "$INSTDIR"'
rmdir_case v-rmdir-fork-lowercase "$F" '  rmdir /r "$INSTDIR"' "$F:"
rmdir_case v-rmdir-fork-mixed-case "$F" '  RmDir /R "$INSTDIR"' "$F:"
rmdir_case v-rmdir-fork-reboot-r "$F" '  RMDir /REBOOTOK /r "$INSTDIR"' "$F:" '/REBOOTOK /r'
rmdir_case v-rmdir-fork-other-indent "$F" 'RMDir "$INSTDIR"' "$F:"
rmdir_case v-rmdir-fork-trailing-blank "$F" '  RMDir "$INSTDIR" ' "$F:"
# A prefix of a listed line is not the line (whole-line match): '  RMDir' alone, then its target on a continuation.
rmdir_case v-rmdir-fork-prefix-of-listed "$F" '  RMDir' "$F:"
rmdir_case v-rmdir-fork-prefix-of-listed-2 "$F" '  RMDir "$INSTDIR' "$F:"
rmdir_case v-rmdir-fork-comment "$F" '; never RMDir /r $INSTDIR' "$F:" 'never RMDir'
rmdir_case v-rmdir-hooks-recursive "$K" '      RMDir /r "$LOCALAPPDATA\Voicen"' "$K:" '/r "$LOCALAPPDATA'
rmdir_case v-rmdir-hooks-comment "$K" '; RMDir is not used here' "$K:"
rmdir_case v-rmdir-hooks-other-root "$K" '    RMDir "$INSTDIR"' "$K:"
# The prefix bites: a line owned for the hooks is not owned for the fork, and the other way round.
rmdir_case v-rmdir-hooks-line-in-fork "$F" '    RMDir "$R0"' "$F:"
rmdir_case v-rmdir-fork-line-in-hooks "$K" '  RMDir "$INSTDIR"' "$K:"
# Both files at once: both are listed.
mk v-rmdir-both "$H" 2.12.1 2.12.1 2.12.1
printf '%s\n' '  RMDir /r "$INSTDIR"' >> "$tmp/v-rmdir-both/$F"
printf '%s\n' '      RMDir /r "$LOCALAPPDATA\Voicen"' >> "$tmp/v-rmdir-both/$K"
check v-rmdir-both 1 "$F:" "$K:"
# The hooks file is missing: a listed violation, as for the fork.
mk v-hooks-missing "$H" 2.12.1 2.12.1 2.12.1
rm "$tmp/v-hooks-missing/$K"
check v-hooks-missing 1 "$K: missing"
# The list is missing or empty: cannot run (missing) / every rmdir line refused (empty).
mk c-rmdir-list-missing "$H" 2.12.1 2.12.1 2.12.1
rm "$tmp/c-rmdir-list-missing/scripts/ci/nsis-rmdir-lines.txt"
check c-rmdir-list-missing 3 "cannot run" "nsis-rmdir-lines.txt"
mk v-rmdir-list-empty "$H" 2.12.1 2.12.1 2.12.1
: > "$tmp/v-rmdir-list-empty/scripts/ci/nsis-rmdir-lines.txt"
check v-rmdir-list-empty 1 "rmdir line not on the owned list"

# ---- a /r line in the owned list (T-289, T-156 r1#4) ----------------------------------------------------
# list_case <case> <file> <line> <needle>...: the line is added to the case's copy of the owned list
# as '<file>:<line>' AND appended to <file>, so the per-file rmdir check accepts it and only the
# list check can refuse; exit 1, output names the list.
list_case() {
  local c="$1" f="$2" line="$3"
  shift 3
  mk "$c" "$H" 2.12.1 2.12.1 2.12.1
  printf '%s\n' "$f:$line" >> "$tmp/$c/scripts/ci/nsis-rmdir-lines.txt"
  printf '%s\n' "$line" >> "$tmp/$c/$f"
  check "$c" 1 "nsis-rmdir-lines.txt" "$@"
}
list_case v-list-recursive-fork "$F" '  RMDir /r "$INSTDIR"' '/r'
list_case v-list-recursive-upper "$F" '  RMDir /R "$INSTDIR"' '/R'
list_case v-list-recursive-hooks "$K" '      RMDir /r "$LOCALAPPDATA\Voicen"' '/r'
list_case v-list-recursive-after-reboot "$F" '  RMDir /REBOOTOK /r "$INSTDIR"' '/r'
# /REBOOTOK (the real list has one) is not /r, in any case: not a violation.
mk ok-list-rebootok-lower "$H" 2.12.1 2.12.1 2.12.1
printf '%s\n' "$F:  RMDir /rebootok \"\$INSTDIR\\x\"" >> "$tmp/ok-list-rebootok-lower/scripts/ci/nsis-rmdir-lines.txt"
printf '%s\n' '  RMDir /rebootok "$INSTDIR\x"' >> "$tmp/ok-list-rebootok-lower/$F"
check ok-list-rebootok-lower 0 "ok:"

# ---- a scanned file that cannot be read is exit 3 (T-289, T-156 r1#5) -----------------------------------
# Running as root, chmod 000 does not stop a read, so the failed read is injected: a per-case stub of
# tr (first on PATH, which the script inherits) reads its stdin and exits 1 when it holds the
# sentinel line, else runs the real tr. The script reads each file through tr, so the case's file
# carries the sentinel; the other reads (list, other file) do not.
real_tr="$(command -v tr)" || { echo "nsis-fork.test: cannot run: tr not found" >&2; exit 3; }
sentinel='; TW-READ-FAIL'
mk_tr_stub() {
  local d="$tmp/stub-$1"
  mkdir -p "$d"
  cat > "$d/tr" <<EOF
#!/usr/bin/env bash
t="\$(mktemp)" || exit 2
cat > "\$t"
if grep -qxF -- '$sentinel' "\$t"; then rm -f "\$t"; exit 1; fi
'$real_tr' "\$@" < "\$t"
rc=\$?
rm -f "\$t"
exit \$rc
EOF
  chmod +x "$d/tr"
}
mk c-hooks-unreadable "$H" 2.12.1 2.12.1 2.12.1
printf '%s\n' "$sentinel" >> "$tmp/c-hooks-unreadable/$K"
mk_tr_stub c-hooks-unreadable
PATH="$tmp/stub-c-hooks-unreadable:$PATH" check c-hooks-unreadable 3 "cannot run" "$K"
# The fork: the sentinel goes first, so the header read fails too (today: exit 1, "0 upstream header
# line(s)", a mislabelled violation); the contract is exit 3.
mk c-fork-unreadable "$H" 2.12.1 2.12.1 2.12.1
{ printf '%s\n' "$sentinel"; cat "$tmp/c-fork-unreadable/$F"; } > "$tmp/c-fork-unreadable/$F.new"
mv "$tmp/c-fork-unreadable/$F.new" "$tmp/c-fork-unreadable/$F"
mk_tr_stub c-fork-unreadable
PATH="$tmp/stub-c-fork-unreadable:$PATH" check c-fork-unreadable 3 "cannot run" "$F"
# The stub alone is harmless: a sentinel-free tree under the same stub passes (the injection is the
# only difference).
mk ok-tr-stub-no-sentinel "$H" 2.12.1 2.12.1 2.12.1
mk_tr_stub ok-tr-stub-no-sentinel
PATH="$tmp/stub-ok-tr-stub-no-sentinel:$PATH" check ok-tr-stub-no-sentinel 0 "ok:"

# ---- cannot run ---------------------------------------------------------------------------------------
# No installed CLI (pnpm install not run): the guard cannot tell what builds the installer.
mk c-not-installed "$H" 2.12.1 2.12.1 2.12.1 "" -
check c-not-installed 3 "cannot run" "$I" "pnpm install"
mk c-installed-bad-json "$H" 2.12.1 2.12.1 2.12.1
printf '{ "name": "@tauri-apps/cli", "version": ' > "$tmp/c-installed-bad-json/$I"
check c-installed-bad-json 3 "cannot run" "$I"
mk c-bad-json "$H" 2.12.1 2.12.1 2.12.1
printf '{ "devDependencies": ' > "$tmp/c-bad-json/package.json"
check c-bad-json 3 "cannot run" "package.json"

# ---- the real repository -------------------------------------------------------------------------------
label=real-repo
out="$("$script" "$root" 2>&1)"
rc=$?
if [ "$rc" -ne 0 ] || ! grep -qF "ok:" <<<"$out"; then
  echo "FAIL $label: exit $rc (want 0)" >&2
  sed 's/^/       | /' <<<"$out" >&2
  failed=$((failed + 1))
else
  echo "ok   $label: $out"
  passed=$((passed + 1))
fi

if [ "$failed" != 0 ]; then
  echo "nsis-fork.test: $failed case(s) failed, $passed ok" >&2
  exit 1
fi
echo "nsis-fork.test: ok: $passed cases as expected"
