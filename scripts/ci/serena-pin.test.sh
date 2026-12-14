#!/usr/bin/env bash
# T-237 (decisions #327, #328; P-020 decides_on: literal + token): host test of
# scripts/ci/serena-pin.sh, the tripwire over the contour's Serena grant. Red first: the script
# does not exist yet, so every case fails.
#
# Contract of serena-pin.sh [root]   (default root: the repo root)
#   Reads under root: .mcp.json, .claude/settings.json, .github/workflows/*, scripts/ci/mcp.json,
#   scripts/ci/serena-tools.txt (five names, one per line), scripts/ci/role-heads/*.
#   L1 .mcp.json is byte-equal to scripts/ci/mcp.json (cmp).
#   L2 the owned copy holds the full lines `        "--agent-interface",` and `        "tools"`
#      adjacent, and the raw token `"serena": {` (the server key) exactly once (a bare "serena"
#      occurs twice: key and command, so the analysis text is corrected to the key form).
#   L3 the five names joined by `,` occur exactly once in .github/workflows/teamwright-agent.yml.
#   L4 the five names joined by `, ` occur exactly once in every role head holding mcp__serena.
#   L5 each of the two owned preflight jq lines occurs once in teamwright-agent.yml.
#   T1 `mcp__serena` occurs exactly 5 times in all of .github/workflows/.
#   T2 `mcp__serena` occurs exactly 5 times in each head that holds it.
#   T3 `mcp__serena` absent from .claude/settings.json.
#   T4 `allowedTools` exactly once in .github/workflows/.
#   T5 `allowed-tools`, `bypassPermissions`, `dangerously-skip-permissions`, `--settings` absent
#      from .github/workflows/.
#   L6 (T-240, decisions #332) the token `scripts/ci/contour-serena.sh` (the preflight's copy of the
#      tracked list into .serena/project.yml) occurs on exactly one line of teamwright-agent.yml,
#      and that line comes before the single line holding `serena project index` (line numbers).
#   L7 (T-240) scripts/ci/serena-project.yml (read as lines, never as YAML) holds the line
#      `language_servers:` once, no line starting `languages:`, and the lines after it up to the
#      first line not starting `- ` are exactly `- typescript`, `- rust`, `- markdown`, `- svelte`
#      (docs/decisions/context-tools.md order).
#   Exit 0 "serena-pin: ok". Exit 1: one line per violation, starting with the rule id.
#   Exit 3: "serena-pin: cannot run: ..." (an owned file or a scanned path missing; since T-240
#   also scripts/ci/serena-project.yml).
# role-tools.test.sh stays unchanged (#328).
#
# Usage: scripts/ci/serena-pin.test.sh
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
pin=scripts/ci/serena-pin.sh
base="${TMPDIR:-/tmp}"
tmp="$(mktemp -d "$base/serena-pin.XXXXXX")" || { echo "serena-pin.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

failed=0
passed=0
fail() {
  echo "FAIL $1" >&2
  [ -z "${2:-}" ] || sed 's/^/       | /' <<<"$2" >&2
  failed=$((failed + 1))
}
pass() { echo "ok   $1"; passed=$((passed + 1)); }

# fresh <case>: a copy of the files the pin reads (no target/, no caches) into $tmp/<case>.
fresh() {
  local d="$tmp/$1"
  mkdir -p "$d/.claude" "$d/.github" "$d/scripts/ci"
  cp .mcp.json "$d/"
  cp .claude/settings.json "$d/.claude/"
  cp -r .github/workflows "$d/.github/"
  cp scripts/ci/mcp.json scripts/ci/serena-tools.txt "$d/scripts/ci/"
  # T-240: the tracked Serena list and the preflight's copy script (absent before T-240 lands:
  # the cases that need them then fail on their own, the older cases still run).
  for f in scripts/ci/serena-project.yml scripts/ci/contour-serena.sh; do
    [ -e "$f" ] && cp "$f" "$d/scripts/ci/"
  done
  cp -r scripts/ci/role-heads "$d/scripts/ci/"
  echo "$d"
}
wf=.github/workflows/teamwright-agent.yml
five_comma="$(paste -sd, scripts/ci/serena-tools.txt 2>/dev/null)"
five_space="$(paste -sd, scripts/ci/serena-tools.txt 2>/dev/null | sed 's/,/, /g')"

# run <dir>: sets rc and out; the script is the real one, the root the copy.
run() { out="$(bash "$root/$pin" "$1" 2>&1)"; rc=$?; }
# expect <case> <dir> <rc> [rule id] [file]: with a file, one output line names both.
expect() {
  run "$2"
  if [ "$rc" != "$3" ]; then fail "$1: exit $rc, want $3" "$out"; return; fi
  if [ -n "${4:-}" ] && ! grep -q -- "$4" <<<"$out"; then fail "$1: output lacks rule $4" "$out"; return; fi
  if [ -n "${5:-}" ] && ! grep -q -F -- "$5" <<<"$(grep -F -- "$4" <<<"$out")"; then
    fail "$1: no '$4' line names $5" "$out"; return
  fi
  pass "$1"
}
# edit <dir> <file> <old> <new>: replace every literal occurrence of old (must exist).
edit() {
  local f="$1/$2"
  # perl, not grep -F: grep splits a multi-line pattern into lines and an empty one matches anything.
  OLD="$3" perl -0777 -ne '$h = 1 if index($_, $ENV{OLD}) >= 0; END { exit($h ? 0 : 1) }' "$f" 2>/dev/null || { fail "setup: '$3' not in $2"; return 1; }
  OLD="$3" NEW="$4" perl -0pi -e 's/\Q$ENV{OLD}\E/$ENV{NEW}/g' "$f"
}

# Real tree.
expect "real tree is clean" "$root" 0

# M1: server-wide token with a comma.
d="$(fresh m1)"; edit "$d" "$wf" "mcp__serena__get_symbols_overview" "mcp__serena,mcp__serena__get_symbols_overview" && expect "M1 allowlist mcp__serena," "$d" 1 "T1"
# M2: server-wide token closing the quote.
d="$(fresh m2)"; edit "$d" "$wf" "mcp__serena__find_declaration" "mcp__serena\"" && expect "M2 allowlist mcp__serena\"" "$d" 1 "L3"
# M3: wildcard.
d="$(fresh m3)"; edit "$d" "$wf" "mcp__serena__find_symbol," "mcp__serena__*," && expect "M3 allowlist mcp__serena__*" "$d" 1 "L3"
# M4a: flag removed from .mcp.json only.
d="$(fresh m4a)"; perl -0pi -e 's/,\n        "--agent-interface",\n        "tools"//' "$d/.mcp.json"
cmp -s "$d/.mcp.json" .mcp.json && fail "setup: M4a unchanged"
expect "M4a flag dropped from .mcp.json" "$d" 1 "L1"
# M4b: flag removed from both .mcp.json and the owned copy.
d="$(fresh m4b)"
for f in .mcp.json scripts/ci/mcp.json; do perl -0pi -e 's/,\n        "--agent-interface",\n        "tools"//' "$d/$f"; done
expect "M4b flag dropped from both" "$d" 1 "L2"
# M4c: a second "serena" key appended to both (last wins in jq).
d="$(fresh m4c)"
for f in .mcp.json scripts/ci/mcp.json; do perl -0pi -e 's/("context7": \{)/"serena": {"command": "serena", "args": ["start-mcp-server"]},\n    $1/' "$d/$f"; done
expect "M4c second serena key in both" "$d" 1 "L2"
# M5: a head drops find_declaration.
d="$(fresh m5)"; edit "$d" "scripts/ci/role-heads/developer-core.md" ", mcp__serena__find_declaration" "" && expect "M5 head drops find_declaration" "$d" 1 "L4"
# M6a: second --allowedTools.
d="$(fresh m6a)"; edit "$d" "$wf" "--strict-mcp-config" "--strict-mcp-config --allowedTools mcp__serena__x" && expect "M6a second --allowedTools" "$d" 1 "T4"
# M6b: bypass mode.
d="$(fresh m6b)"; edit "$d" "$wf" "--strict-mcp-config" "--strict-mcp-config --permission-mode bypassPermissions" && expect "M6b bypassPermissions" "$d" 1 "T5"
# M6c: another permission source, in a comment (raw, fail-closed).
d="$(fresh m6c)"; printf '# --dangerously-skip-permissions\n' >>"$d/$wf"; expect "M6c dangerously-skip-permissions" "$d" 1 "T5"
# M7: grant in committed settings.
d="$(fresh m7)"; edit "$d" ".claude/settings.json" '"Bash(scripts/tw-wip-push)",' '"Bash(scripts/tw-wip-push)", "mcp__serena__find_symbol",' && expect "M7 mcp__serena in settings.json" "$d" 1 "T3"
# M8: preflight jq line changed (both lines, one at a time).
d="$(fresh m8a)"; edit "$d" "$wf" '{serena, context7})}'"'"' .mcp.json' '{serena, context7, playwright})}'"'"' .mcp.json' && expect "M8a preflight serena line changed" "$d" 1 "L5"
d="$(fresh m8b)"; edit "$d" "$wf" '{context7})}'"'"' .mcp.json' '{context7, serena})}'"'"' .mcp.json' && expect "M8b preflight context7 line changed" "$d" 1 "L5"
# Extra: owned allowlist list changed, workflow left alone.
d="$(fresh extra)"; printf 'mcp__serena__extra\n' >>"$d/scripts/ci/serena-tools.txt"; expect "owned tool list gains a name" "$d" 1 "L3"

# T-240 L6: the preflight copies the tracked list before `serena project index`.
cs_tok=scripts/ci/contour-serena.sh
idx_tok='serena project index'
list=scripts/ci/serena-project.yml
# The real call line once T-240 lands; before that a stand-in, so the guard itself is what is tested.
cs_line="$(grep -F -- "$cs_tok" "$wf" | sed -n 1p)"
# shellcheck disable=SC2016 # literal workflow text
[ -n "$cs_line" ] || cs_line='            scripts/ci/contour-serena.sh || { echo "stand-in" > "$OUT/preflight.md"; exit 1; }'
# place <dir> <after|before> <copies>: drop every call line, then put <copies> of the call line
# right after (or right before) the line holding `serena project index`.
place() {
  local f="$1/$wf"
  grep -q -F -- "$idx_tok" "$f" || { fail "setup: '$idx_tok' not in $wf"; return 1; }
  CS="$cs_tok" LINE="$cs_line" IDX="$idx_tok" WHERE="$2" N="$3" perl -i -ne '
    next if index($_, $ENV{CS}) >= 0;
    my $hit = index($_, $ENV{IDX}) >= 0;
    print "$ENV{LINE}\n" x $ENV{N} if $hit && $ENV{WHERE} eq "before";
    print;
    print "$ENV{LINE}\n" x $ENV{N} if $hit && $ENV{WHERE} eq "after";' "$f"
}
# lineno <file> <token>: first line number holding the token (0: none).
lineno() { awk -v t="$2" 'index($0, t) { print NR; f = 1; exit } END { if (!f) print 0 }' "$1"; }

# M9: the call line removed (the preflight would index with an autogenerated config).
d="$(fresh m9)"; CS="$cs_tok" perl -i -ne 'print unless index($_, $ENV{CS}) >= 0' "$d/$wf"
expect "M9 copy call removed from the preflight" "$d" 1 "L6" "$wf"
# M9b: the call line twice (still before the index line).
d="$(fresh m9b)"; place "$d" before 2 && expect "M9b copy call twice" "$d" 1 "L6" "$wf"
# M10: the call line moved after the index line.
d="$(fresh m10)"
if place "$d" after 1; then
  c="$(lineno "$d/$wf" "$cs_tok")"; i="$(lineno "$d/$wf" "$idx_tok")"
  if [ "$c" -gt "$i" ] && [ "$i" -gt 0 ]; then
    expect "M10 copy call after serena project index" "$d" 1 "L6" "$wf"
  else
    fail "setup: M10 call line $c not after index line $i"
  fi
fi

# T-240 L7: the tracked list names exactly typescript, rust, markdown, svelte, in this order.
# has_list <case> <dir>: the copy holds the tracked list (it does once T-240 lands).
has_list() { [ -f "$2/$list" ] || { fail "$1: setup: $list not in the tree"; return 1; }; }
# M11: the list loses `- markdown`.
c="M11 list loses markdown"; d="$(fresh m11)"
has_list "$c" "$d" && edit "$d" "$list" $'\n- markdown\n' $'\n' && expect "$c" "$d" 1 "L7" "$list"
# M11b: svelte before typescript (#146: the svelte server also matches .ts).
c="M11b list order svelte first"; d="$(fresh m11b)"
has_list "$c" "$d" \
  && edit "$d" "$list" $'\n- typescript\n- rust\n- markdown\n- svelte\n' $'\n- svelte\n- rust\n- markdown\n- typescript\n' \
  && expect "$c" "$d" 1 "L7" "$list"
# M11c: a fifth server after svelte.
c="M11c list gains a server"; d="$(fresh m11c)"
has_list "$c" "$d" && edit "$d" "$list" $'\n- svelte\n' $'\n- svelte\n- python\n' && expect "$c" "$d" 1 "L7" "$list"
# M11d: the old `languages:` key next to language_servers.
c="M11d list gains a languages: key"; d="$(fresh m11d)"
has_list "$c" "$d" && printf 'languages:\n- rust\n' >>"$d/$list" && expect "$c" "$d" 1 "L7" "$list"
# M11e: language_servers: twice.
c="M11e list holds language_servers: twice"; d="$(fresh m11e)"
has_list "$c" "$d" && printf 'language_servers:\n- rust\n' >>"$d/$list" && expect "$c" "$d" 1 "L7" "$list"

# Cannot run: owned files or scanned paths missing -> 3, never a pass. M12 (T-240): the list.
for p in scripts/ci/serena-tools.txt scripts/ci/mcp.json .mcp.json .claude/settings.json .github/workflows scripts/ci/role-heads "$list"; do
  d="$(fresh miss)"; rm -rf "${d:?}/$p"
  case "$p" in
    "$list") expect "M12 missing $p exits 3" "$d" 3 "cannot run" "$p" ;;
    *) expect "missing $p exits 3" "$d" 3 "cannot run" ;;
  esac
  rm -rf "$d"
done

echo "serena-pin.test: $passed passed, $failed failed"
[ "$failed" = 0 ] || exit 1
exit 0
