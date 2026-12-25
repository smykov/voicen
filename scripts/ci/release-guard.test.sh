#!/usr/bin/env bash
# T-085 (rca, class guard-model, F-003; decisions #120, P-020) after T-026 (decisions #102,
# #103): guard of the guard for scripts/ci/release-guard.sh. A GitHub Release is written only by
# the release job, and only that job's token can write repository contents; the guard decides on
# raw text and on a literal it owns, never on a model of YAML, shell or gh syntax
# (docs/tasks/T-085.md, Investigation section 6). Contract of the checker, pinned here:
#   Usage: scripts/ci/release-guard.sh <workflows-dir>
#   Every regular file directly in <workflows-dir> is read as raw text, comments included (no
#   extension filter: a .yaml file counts like a .yml one; a dotfile counts too):
#     R1 each file has the word jobs (any case, bounded by characters outside [A-Za-z0-9_]) on
#        exactly one line, and that line is exactly `jobs:`; the two lines just before it are
#        exactly `permissions:` (column 0) and `  contents: read`, and the block has no third line
#        (a `  contents: write` after it is refused; a second `jobs:` line inside a quoted scalar,
#        or the real key spelled `"jobs":`, is refused: review 1 finding 2);
#     R2 the line `  release:` occurs exactly once in the dir, and the release-job block (that
#        line up to the end of its file) is byte-identical to the guard's owned copy (a trailing
#        space or a CR is a difference); the release job is its file's last job, and any text
#        after the owned copy, a comment included, is a difference (review 1 finding 1);
#     R3 the substring `permissions` (any case) occurs only in R1's block and once inside the
#        release block;
#     R4 every occurrence of `secrets` (any case) is exactly secrets.TELEGRAM_BOT_TOKEN or
#        secrets.TELEGRAM_CHAT_ID (not a longer name, not secrets['...']);
#     R5 the word gh (any case; a word = bounded by characters outside [A-Za-z0-9_], so GH_TOKEN,
#        gh_pages and ghcr do not count, $GH, ${GH:-gh} and gh.exe do) occurs nowhere outside the
#        release block;
#     R4 also: the word vars (any case, as for gh) occurs nowhere (a PAT kept in a repository
#        variable is a token from outside permissions:; review 1 finding 3);
#     R6 no YAML escape that spells a character or joins two lines: the raw text \x plus 2 hex
#        digits, \u or \U plus 4 hex digits, and a backslash right before a line break (LF, CR,
#        NEL U+0085, LS U+2028, PS U+2029) occur nowhere, comments included (an escape in a
#        double-quoted scalar would hide secrets, vars, gh or permissions from R3-R5; review 1
#        finding 3). No scalar reader: the raw bytes decide, in any scalar style. Also the raw
#        text \0 (a NUL to a YAML reader; bash drops NUL bytes, so "g\0h" runs gh: review 2
#        finding 2);
#     R7 in every file that holds a `  release:` line, the header (line 1 up to and including the
#        first line exactly `jobs:`) is byte-identical to the guard's owned copy
#        scripts/ci/release-header.yml (decision #121, review 2 finding 1: GitHub applies a
#        workflow-level env:, defaults: or on: to the release job; a comment byte is a
#        difference too). The listed line is the first header line that differs from the copy.
#        The owned copy missing, unreadable or not ending in the line `jobs:` is exit 3; so is a
#        copy with a line `jobs:` before its last line (review 3 finding 3);
#     R8 no YAML tag: the raw texts `!!`, `!<` and `%TAG` occur nowhere, in any file, comments
#        included (decision #122, review 3 finding 1: `!!binary <base64>` as a key or a run value,
#        the verbatim `!<tag:yaml.org,2002:binary>` and a `%TAG` directive decode to permissions
#        or a gh call that R3-R5 cannot see). A raw-token rule (P-020): no tag reader, so a lone
#        `!` (`!cancelled()`, `!=`, `[ ! -f ]`) and `% TAG` pass. Listed line: the occurrence.
#     R9 (T-084, decision #119) the raw token `upload-artifact` (any case, comments included, a
#        sub-path or a fork name too) occurs exactly once in the dir, and the lines starting at
#        that line are byte-identical to the owned copy scripts/ci/release-upload.yml: the
#        installer upload step with the release job's own if: (v* tag push only) and
#        retention-days: 1, ended by the first line of the next step, so no key can be appended
#        to the step. A raw-token rule plus an owned literal (P-020): no step reader. Listed line:
#        for zero occurrences any line of the file; for two or more, the second occurrence (in
#        dir order: files sorted, then line order); for a literal difference, the first line
#        that differs from the copy. The copy missing, unreadable or not starting with the line
#        `      - uses: actions/upload-artifact@v4` is exit 3, its message naming the copy.
#     R10 (T-087, decisions #124, P-020; replaces telegram-guard.sh) the raw token
#        `secrets.TELEGRAM_` (any case, comments included) occurs in the dir (files in glob order,
#        then line order) exactly as often as in the owned copy scripts/ci/telegram-send-step.yml
#        (the Telegram send step from its name line to its run: line, ended by the next step's
#        first line `      - name: SHA-256 of the installer`, so no key can be appended), and the
#        lines aligned on the first token line (that line minus the copy's first-token offset) are
#        byte-identical to the copy; and, going up from the copy's first line and skipping lines
#        of spaces only, the first line with fewer than 6 leading spaces is exactly `    steps:`,
#        the next with fewer than 4 is exactly `  windows:` and the next with fewer than 2 is
#        exactly `jobs:` (review 1 finding 1: the literal held by a block scalar, e.g. a job's
#        `env: X: |`, cannot meet this). So the only step GitHub hands the Telegram secrets to is
#        the reviewed send step of the windows job with its reviewed if: (push && (main || v* tag)
#        && send == 'true'). A raw-token rule, an owned literal and a leading-space count: no YAML
#        or expression reader. Listed line: the token occurrence where the dir count first exceeds
#        the copy's count; the first aligned line that differs from the copy (line 1 when the
#        alignment starts before line 1); the first line met going up that is not the expected
#        one (the copy's first line when none is met); with no token, the first file's `jobs:`
#        line. The copy
#        missing, empty, holding no token or not starting with the send step's name line is
#        exit 3, its message naming the copy.
#     R7 (T-088, widened) applies to ci.yml as well as to every file holding `  release:`: ci.yml
#        starts with the owned header even when the release job sits in another file (probe W4:
#        the job moved to release.yml with the owned header, ci.yml's trigger cut to [main]).
#     R11 (T-088, P-020; replaces ci-wip.sh and setup-node-cache.sh) in every regular file of the
#        dir, comments included, every line holding the word uses (any case, bounded as for R1)
#        or one of the action-name tokens actions/cache, setup-node, rust-cache, cache/save,
#        pnpm/action-setup (any case, substrings) is either byte-identical to a line of the owned
#        list scripts/ci/action-lines.txt (the never-saving uses lines) or lies inside a
#        byte-exact copy of one of the owned step fragments, one per regular file in
#        scripts/ci/cache-steps/ (each from its `      - ` line through the next step's first line or the next job's key
#        line, so no key can be appended; that last line only pins the end: it is not inside
#        the fragment, so the step it starts needs its own owned line or fragment). Listed line:
#        every such token line outside them.
#        The guard checks its own fragments before it reads the dir: a fragment not starting with
#        `      - ` or not ending on a `      - ` line or a job key line (`  <name>:`); not one
#        step (a second `      - ` line before the last, not exactly one line with the word
#        uses, or that line not `      - uses: ` / `        uses: ` plus actions/setup-node,
#        Swatinem/rust-cache, actions/cache/save or pnpm/action-setup, `@` and a ref of
#        [A-Za-z0-9._-]); a setup-node or rust-cache fragment whose line 1 is not the uses line,
#        line 2 not `        with:`, line 3 not `          package-manager-cache: false` /
#        `          save-if: ${{ github.ref == 'refs/heads/main' }}`, line 4 blank or indented
#        more than 10, the word with on a second line, or the raw cache (save-if) on another
#        line; a cache/save fragment whose line 1 is not `      - name: ` plus [A-Za-z0-9 ()._-],
#        line 2 not starting `        if: ${{ github.ref == 'refs/heads/main' && `, not ending in
#        `}}` or not holding exactly one `${{` and one `}}`, line 3 blank or indented more than 8,
#        the word if on a second line, or holding ||; a pnpm/action-setup fragment holding cache;
#        any fragment whose body (all but its last line) holds the raw `*` (a YAML alias: `*c :
#        pnpm` with the anchor `&c cache` outside the fragment spells cache with no cache on the
#        line, so the word counts rest on no alias as on R6 and R8) or the raw `&` outside `&&`
#        (an anchor; `&&` in a cache/save if: passes; T-088 r3, decision #128, review 2 finding 1):
#        exit 3 naming the fragment (even when the workflow carries the same edit, so the copy
#        and ci.yml cannot be loosened together; review 1 finding 1, probes A-G); the list or the
#        fragment dir missing or empty is exit 3 too.
#     R12 (T-088) after a file's `jobs:` line, every line that is not empty or spaces only starts
#        with a space (probe W3: a column-0 `on:` between two jobs turns the release job into a
#        key of it; a column-0 comment counts too, there is no comment reader). Listed line:
#        the column-0 line.
#     R13 (T-088) no YAML merge key: the raw text << not followed by <, a letter, _, -, ' or "
#        (bash here-docs <<EOF, <<-EOF, <<'EOF', <<"EOF", <<_X and here-strings <<< pass;
#        `cat << EOF` and a shift `$((1 << 2))` are refused, fail-closed).
#        Probe M2: an anchored step list starting with a byte-exact setup-node fragment, merged
#        into another job's step with cache: pnpm. Listed line: the occurrence.
# T-202 (decisions #249, #253; P-020) the contour exception, pinned below (red first):
#     R14 a file whose basename is exactly teamwright-agent.yml or teamwright-next.yml (string
#        equality with the two owned literals; no glob, suffix, case folding or regex) is not
#        subject to R1's block check; instead its header, line 1 to its first `jobs:` line, is
#        byte-identical to the owned copy <guard dir>/contour-heads/<name> (listed line: the first
#        header line that differs, as for R7). For those two files only: R3 counts the `permissions`
#        word only on that header's permissions line, R4 allows only the name's owned tokens
#        (secrets.CLAUDE_CODE_OAUTH_TOKEN in teamwright-agent.yml, vars.TEAMWRIGHT_AUTH in both,
#        each ended by a character outside [A-Za-z0-9_]) and R5 (gh) is waived. R2, R6-R13 hold for
#        them as for every file. Any other name keeps R1/R3/R4/R5 (v-contour-renamed-*,
#        v-contour-third-write). A head copy missing, empty, not ending in its only `jobs:` line or
#        holding no `permissions:` line is exit 3 naming contour-heads (read only when a file with
#        one of the two names is present). ci.yml's header gains `  workflow_dispatch:` (R7's owned
#        copy, decisions #253).
# T-249 (decisions #350; P-020) the ci-read job of teamwright-agent.yml, pinned in its own section below (red first):
#     R16 for the file named exactly teamwright-agent.yml: the lines from the one after `jobs:` through the line `  agent:` are the
#        owned copy scripts/ci/contour-ci-read.yml byte for byte (the read-only job that hands the stage session its CI answer;
#        in that place only); R3 allows the copy's one `permissions` line there and no other; the lines before `Did the stage
#        commit?`, the span left out, hold none of github.token, GH_TOKEN, GITHUB_TOKEN, github[ , toJSON(github (any case).
#        The copy missing, empty, not `  ci-read:` ... `  agent:`, or with permissions other than exactly one line
#        `    permissions:` and the scope `      actions: read` is exit 3 naming contour-ci-read.
#   Exit 0: ok, one line containing "ok:".
#   Exit 1: a violation; each listed as "<workflows-dir>/<file>:<line>: R<n>: <why>". <line> is
#           the first line of the block that differs from the owned copy for R2 (for a second
#           `  release:`, that line), the line of the occurrence for R3, R4, R5, R6 and R8 (for an
#           escaped line break, the line ending in the backslash).
#   Exit 2: usage error (no argument, or more than one).
#   Exit 3: cannot run (the dir is missing or not a directory, holds no regular file, holds no
#           ci.yml (review 1 finding 2: fixture c-no-ci-file), or a file has no top-level `jobs:`
#           line; awk failed); never a pass.
# The owned copy is the release block of fixtures/release-guard/ok-release/ci.yml: ok-release
# and the real .github/workflows must both pass, so the guard's copy, the fixtures and ci.yml
# carry the same text (the fixtures are generated from one block; change them together). The
# same holds for the header: every fixture file that holds the release job starts with the real
# ci.yml header, line 1 to `jobs:` (the owned copy release-header.yml); an edit of the ci.yml
# header edits the owned copy and every such fixture together. The same holds for the upload
# step (R9): the ok-* fixtures and the real ci.yml carry scripts/ci/release-upload.yml verbatim,
# and the v-upload-* fixtures are ok-release with one edit each (each passes the guard without
# R9, so only R9 can refuse it).
# Cases: every dir scripts/ci/fixtures/release-guard/<case>/ (ok-* exit 0, v-* exit 1, each
# naming the rule that refuses it), the real .github/workflows (exit 0) and copies of it with the
# release job or the workflow-level block mutated, a gh step or a PAT secret added (exit 1 each),
# usage and cannot-run cases. Every fixture dir must appear in the table, so a case cannot be
# dropped silently.
# Usage: scripts/ci/release-guard.test.sh   (host bash, sed, grep, awk)
# Exit 0: every case as expected. Exit 1: a case differs (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
guard=scripts/ci/release-guard.sh
fx=scripts/ci/fixtures/release-guard
real=.github/workflows
owned_src="$fx/ok-release/ci.yml"
upl=scripts/ci/release-upload.yml
tgs=scripts/ci/telegram-send-step.yml
tgs_name='      - name: Send the installer to Telegram (main and v* tags only)'
[ -d "$fx" ] || { echo "release-guard.test: cannot run: $fx not found" >&2; exit 3; }
[ -f "$real/ci.yml" ] || { echo "release-guard.test: cannot run: $real/ci.yml not found" >&2; exit 3; }
[ -f "$owned_src" ] || { echo "release-guard.test: cannot run: $owned_src not found" >&2; exit 3; }
[ -f "$upl" ] || { echo "release-guard.test: cannot run: $upl not found" >&2; exit 3; }
[ -f "$tgs" ] || { echo "release-guard.test: cannot run: $tgs not found" >&2; exit 3; }
# T-088: the owned never-saving uses lines and the owned cache / setup-node step fragments (R11).
alines=scripts/ci/action-lines.txt
csd=scripts/ci/cache-steps
[ -f "$alines" ] || { echo "release-guard.test: cannot run: $alines not found" >&2; exit 3; }
[ -d "$csd" ] || { echo "release-guard.test: cannot run: $csd not found" >&2; exit 3; }
tmp="$(mktemp -d)" || { echo "release-guard.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

failed=0
passed=0
declare -A seen=()

# ere <text>: the text with ERE metacharacters escaped.
ere() { sed 's/[][\.*^$+?(){}|/]/\\&/g' <<<"$1"; }

# run <label> <expected exit> <ERE> [guard args...]: some output line must match the ERE.
run() {
  local label="$1" want="$2" re="$3" out got
  shift 3
  if [ ! -x "$guard" ]; then
    echo "FAIL $label: $guard not found or not executable (the tripwire does not exist)" >&2
    failed=$((failed + 1))
    return
  fi
  out="$("$guard" "$@" 2>&1)"
  got=$?
  if [ "$got" -ne "$want" ]; then
    echo "FAIL $label: exit $got, want $want" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  elif ! grep -qiE -- "$re" <<<"$out"; then
    echo "FAIL $label: exit $got as wanted, but no output line matches: $re" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  else
    echo "ok   $label: exit $got"
    passed=$((passed + 1))
  fi
}

# line_of <file> <fixed text>: the number of the first line containing the text (empty if none).
line_of() { grep -n -m 1 -F -- "$2" "$1" | cut -d: -f1; }

# block <file>: the release block's lines (from the line "  release:" to the end of the file),
# bytes kept (a CR stays in its line).
block() { awk '/^  release:$/ { inb = 1 } inb { print }' "$1"; }

# first_diff <file>: the file's line number of the first line of its release block that differs
# from the owned copy (empty when the blocks are equal).
first_diff() {
  local f="$1" start i n
  local -a a b
  start="$(grep -n -m 1 -x '  release:' "$f" | cut -d: -f1)"
  [ -n "$start" ] || return 0
  mapfile -t a < <(block "$owned_src")
  mapfile -t b < <(block "$f")
  n=${#a[@]}
  [ "${#b[@]}" -gt "$n" ] && n=${#b[@]}
  for ((i = 0; i < n; i++)); do
    if [ "${a[i]-<none>}" != "${b[i]-<none>}" ]; then
      echo $((start + i))
      return 0
    fi
  done
}

# head_lines <file>: the file's header, line 1 up to and including its first line exactly `jobs:`
# (bytes kept).
head_lines() { awk '{ print } $0 == "jobs:" { exit }' "$1"; }

# first_hdiff <file>: the file's line number of the first header line that differs from the
# header of ok-release (the owned header copy; empty when the headers are equal).
first_hdiff() {
  local f="$1" i n
  local -a a b
  mapfile -t a < <(head_lines "$owned_src")
  mapfile -t b < <(head_lines "$f")
  n=${#a[@]}
  [ "${#b[@]}" -gt "$n" ] && n=${#b[@]}
  for ((i = 0; i < n; i++)); do
    if [ "${a[i]-<none>}" != "${b[i]-<none>}" ]; then
      echo $((i + 1))
      return 0
    fi
  done
}

# tok_lines <file>: the numbers of the lines holding the token upload-artifact, in any case.
tok_lines() { grep -n -i -F -- 'upload-artifact' "$1" | cut -d: -f1; }

# first_udiff <file>: the file's line number of the first line, from its first token line on,
# that differs from the owned upload copy (empty when equal; with no token line, empty).
first_udiff() {
  local f="$1" start i n
  local -a a b
  start="$(tok_lines "$f" | sed -n 1p)"
  [ -n "$start" ] || return 0
  mapfile -t a < "$upl"
  mapfile -t b < <(tail -n "+$start" "$f")
  n=${#a[@]}
  for ((i = 0; i < n; i++)); do
    if [ "${a[i]}" != "${b[i]-<none>}" ]; then
      echo $((start + i))
      return 0
    fi
  done
}

# ttok_n <file>: the number of occurrences of the Telegram token secrets.telegram_ (any case) in
# the file, comments included.
ttok_n() { grep -i -o -F -- 'secrets.telegram_' "$1" | wc -l | tr -d ' '; }

# ttok_lines <file>: the numbers of the lines holding the Telegram token, in any case.
ttok_lines() { grep -n -i -F -- 'secrets.telegram_' "$1" | cut -d: -f1; }

# tgs_off: the copy's first token line minus 1 (the token line's offset inside the literal).
tgs_off() { echo $(( $(ttok_lines "$tgs" | sed -n 1p) - 1 )); }

# first_tdiff <file>: the file's line number of the first line, from (its first token line minus
# the copy's offset) on, that differs from the owned send-step copy (empty when equal or no token).
first_tdiff() {
  local f="$1" start i n
  local -a a b
  start="$(ttok_lines "$f" | sed -n 1p)"
  [ -n "$start" ] || return 0
  start=$((start - $(tgs_off)))
  mapfile -t a < "$tgs"
  if [ "$start" -lt 1 ]; then echo 1; return 0; fi
  mapfile -t b < <(tail -n "+$start" "$f")
  n=${#a[@]}
  for ((i = 0; i < n; i++)); do
    if [ "${a[i]}" != "${b[i]-<none>}" ]; then
      echo $((start + i))
      return 0
    fi
  done
}

# texcess <file>: the line of <file> where the Telegram token count of its dir (files in glob
# order, dotfiles included, then line order) first exceeds the owned copy's count (empty if it
# never does, or does in another file).
texcess() {
  local f="$1" d g k=0 max i c
  d="$(dirname "$f")"
  max="$(ttok_n "$tgs")"
  shopt -s nullglob dotglob
  for g in "$d"/*; do
    [ -f "$g" ] || continue
    i=0
    while IFS= read -r line || [ -n "$line" ]; do
      i=$((i + 1))
      c="$(grep -i -o -F -- 'secrets.telegram_' <<<"$line" | wc -l | tr -d ' ')"
      k=$((k + c))
      if [ "$k" -gt "$max" ]; then
        shopt -u nullglob dotglob
        [ "$g" = "$f" ] && echo "$i"
        return 0
      fi
    done < "$g"
  done
  shopt -u nullglob dotglob
}

# at <path> <line> <rule>: the ERE of a listing line "<path>:<line>: R<n>"; line "*" = any.
at() {
  local l="$2"
  [ "$l" = "*" ] && l='[0-9]+' || l="$(ere "$l")"
  echo "^$(ere "$1"):$l: $3([^0-9]|\$)"
}

# check <case> <exit> [<rule> <where> [<file>]]: the case dir as the workflows dir. <where> is
# "@text" (the first line of <file> containing text), "diff" (first_diff of <file>), "hdiff"
# (first_hdiff of <file>), "udiff" (first_udiff of <file>), "tok2" (the second token line of
# <file>), "tdiff" (first_tdiff of <file>), "texcess" (texcess of <file>), "jobs" (the line of
# <file> that is exactly jobs:), "*" (any line) or a number; <file> defaults to ci.yml.
check() {
  local c="$1" want="$2" rule="${3:-}" where="${4:-}" file="${5:-ci.yml}" d f l
  d="$fx/$c"
  f="$d/$file"
  seen["$c"]=1
  if [ "$want" = 0 ]; then
    run "$c" 0 'ok:' "$d"
    return
  fi
  if [ "$want" = 3 ]; then
    run "$c [$rule]" 3 "$where" "$d"
    return
  fi
  case "$where" in
    @*) l="$(line_of "$f" "${where#@}")" ;;
    diff) l="$(first_diff "$f")" ;;
    hdiff) l="$(first_hdiff "$f")" ;;
    udiff) l="$(first_udiff "$f")" ;;
    tok2) l="$(tok_lines "$f" | sed -n 2p)" ;;
    tdiff) l="$(first_tdiff "$f")" ;;
    texcess) l="$(texcess "$f")" ;;
    jobs) l="$(grep -n -m 1 -x 'jobs:' "$f" | cut -d: -f1)" ;;
    *) l="$where" ;;
  esac
  if [ -z "$l" ]; then
    echo "FAIL $c: cannot locate the expected line ($where in $f; fix the test)" >&2
    failed=$((failed + 1))
    return
  fi
  run "$c [$rule]" "$want" "$(at "$f" "$l" "$rule")" "$d"
}

# ---- allowed --------------------------------------------------------------------------------
check ok-release          0   # the target shape: workflow-level contents: read, the release job = the owned copy, Telegram secrets
check ok-lookalikes       0   # GH_TOKEN, GH_PROMPT_DISABLED, github, ghcr.io, gh_pages, high_gh, "a secret": none is the word gh or secrets

# ---- R2: the release job is the owned literal, byte for byte ---------------------------------
# T-026 job-level fixtures (old rules 1-3), now the same edit on the new block's lines.
check v-no-job-if                  1 R2 diff   # the release job runs on every ref, wip/** included
check v-no-tag-operand             1 R2 diff   # push on any ref
check v-no-event-name              1 R2 diff
check v-top-level-or               1 R2 diff
check v-tag-operand-widened        1 R2 diff   # refs/tags/ instead of refs/tags/v (one character)
check v-job-failure                1 R2 diff
check v-job-success-or             1 R2 diff
check v-job-or-success             1 R2 diff
check v-top-level-or-last          1 R2 diff
check v-job-or-in-parens           1 R2 diff
check v-job-or-after-quoted-paren  1 R2 diff
check v-job-or-two-groups          1 R2 diff
check v-job-or-quoted-paren-groups 1 R2 diff
check v-job-always                 1 R2 diff   # publishes after a red gate or windows job
check v-job-not-cancelled          1 R2 diff
check v-job-continue-on-error      1 R2 diff
check v-needs-gate-only            1 R2 diff   # publishes without the Windows build and smoke
check v-needs-windows-only         1 R2 diff
check v-no-needs                   1 R2 diff
check v-write-all                  1 R2 diff   # permissions: write-all in the release job (once inside the block, so R3 holds; R2 refuses)
# T-026 check-step fixtures (old rules 4-5, validation 1 M6, review 2, validation 2), now on the
# one release.sh step: the step's exit status swallowed, skipped or without the token.
check v-check-background           1 R2 diff   # ... &
check v-check-bang                 1 R2 diff   # ! bash ...
check v-check-block-or-true        1 R2 diff   # || continued on the next line
check v-check-continue-on-error    1 R2 diff
check v-check-dq-scalar-newline    1 R2 diff   # "...\nexit 0", shell without -e
check v-check-echo-only            1 R2 diff   # echo scripts/ci/release.sh ...
check v-check-if                   1 R2 diff   # a skipped step counts as success
check v-check-if-wrapped           1 R2 diff   # if ...; then ...; fi
check v-check-no-token             1 R2 diff   # the release-exists check would be skipped
check v-check-no-token-job-env     1 R2 diff
check v-check-or-colon             1 R2 diff
check v-check-or-exit-0            1 R2 diff
check v-check-or-true              1 R2 diff
check v-check-other-script         1 R2 diff   # release.sh.orig
check v-check-pipe-default-shell   1 R2 diff   # ... | tee, no shell: bash
check v-check-quoted-hash          1 R2 diff   # "dist then #" || true
check v-check-semicolon-true       1 R2 diff
check v-check-set-plus-e           1 R2 diff
check v-check-token-in-comment     1 R2 diff   # env: # GH_TOKEN: ...
check v-check-token-name-suffix    1 R2 diff   # NOT_GH_TOKEN
check v-check-trailing-no-errexit  1 R2 diff
check v-check-trap-exit-0          1 R2 diff
check v-publish-always             1 R2 diff   # if: always() on the step
check v-no-check                   1 R2 diff   # gh release create directly, no release.sh (gh inside the block: R2, not R5)
check v-publish-before-check       1 R2 diff   # gh release create before release.sh
check v-third-party-action         1 R2 diff   # softprops/action-gh-release appended to the job
check v-r4-d-token-in-quoted-flow-value 1 R2 diff   # review 4 probe D: env flow mapping, "x, GH_TOKEN: none", no token
# Former ok-* fixtures: the release job is no longer the owned literal.
check v-no-release-job             1 R2 '*'    # was ok-no-release: no release job at all
check v-release-reordered          1 R2 diff   # was ok-reordered-job-token-block-run
check v-release-check-block-run    1 R2 diff   # was ok-check-block-run
# Byte identity, not a reading of the block.
check v-release-one-char           1 R2 diff   # runs-on: ubuntu-24.01
check v-release-trailing-space     1 R2 diff   # "runs-on: ubuntu-24.04 "
check v-release-crlf-line          1 R2 diff   # one line ends in CR LF
check v-release-step-appended      1 R2 diff   # a step after the owned copy's last line, at EOF
check v-release-twice              1 R2 '@  release:' other.yml   # a second release block in another workflow file
# Review 1 finding 1 (probes P1, P1b, P1c): the block runs to the end of its file; a comment does
# not end it (the guard has no comment reader, P-020).
check v-release-job-after                 1 R2 diff   # was ok-release-not-last: a job after the release job
check v-release-comment-col0-then-step    1 R2 diff   # P1: "# end", then an always() step POSTing a release with the job token
check v-release-comment-indent2-then-step 1 R2 diff   # P1b: the same, the comment indented 2
check v-release-comment-then-job-env      1 R2 diff   # P1c: "#", then job-level env BASH_ENV: ./evil.sh

# ---- R5: the word gh outside the release block -----------------------------------------------
check v-unguarded-upload                   1 R5 '@gh release'
check v-unguarded-edit                     1 R5 '@gh release'
check v-unguarded-delete                   1 R5 '@gh release'
check v-unguarded-delete-asset             1 R5 '@gh release'
check v-unguarded-upload-after-cd          1 R5 '@gh release'   # cd ... && gh release upload
check v-unguarded-upload-repo-flag-first   1 R5 '@gh --repo'    # gh --repo R release upload
check v-unguarded-upload-repo-flag-between 1 R5 '@gh release'   # gh release --repo R upload
check v-gh-read-in-windows                 1 R5 '@gh release'   # was the probe step of ok-release: a read is still the word gh
check v-gh-in-comment                      1 R5 '@# gh release' # comments are raw text too
# Review 4 probes (docs/tasks/T-026.reviews/4.md), each passed by the 6e7e7a8 model.
check v-r4-a-folded-gh-in-windows          1 R5 '@gh release'   # A: run: > folds "gh release" / "upload ..."
check v-r4-b-param-expansion-gh            1 R5 '@${GH:-gh}'    # B: ${GH:-gh} release upload
check v-r4-c-plain-multiline-gh            1 R5 '@gh release'   # C: plain multi-line scalar
check v-r4-e-gh-alias-var                  1 R5 '@GH=gh'        # E: GH=gh; $GH release upload
check v-other-file-gh                      1 R5 '@gh release' publish.yaml   # another workflow file, .yaml
# Validation 1 survivors (docs/tasks/T-085.validation/1.md): R5 is matched in any case (S11), and
# every regular file is read, a dotfile included (S12; the guard's dotglob).
check v-gh-uppercase-pwsh                  1 R5 '@GH release'   # S11: pwsh resolves GH as gh (word matched in any case)
check v-dotfile-workflow                   1 R5 '@gh release' .hidden.yml        # S12: a dotfile in the workflows dir is scanned
check v-dotfile-workflow                   1 R3 '@permissions: write-all' .hidden.yml

# ---- R4: no secret but the two Telegram ones ------------------------------------------------
check v-r4-a-plus-pat          1 R4 '@secrets.RELEASE_PAT'      # Investigation section 2, A-plus-PAT: the open hole at 6e7e7a8 (a token from outside permissions:)
check v-pat-curl               1 R4 '@secrets.RELEASE_PAT'      # the PAT with curl, no gh word: only the capability rule sees it
check v-secrets-index          1 R4 "@secrets['RELEASE_PAT']"
check v-secrets-allowed-prefix 1 R4 '@secrets.TELEGRAM_CHAT_ID_2' # an allowed name as a prefix
check v-secrets-uppercase      1 R4 '@SECRETS.RELEASE_PAT'      # expressions ignore case
# Review 1 finding 3 (probe P5): a token kept in a repository variable.
check v-vars-pat               1 R4 '@vars.RELEASE_PAT'         # P5: ${{ vars.RELEASE_PAT }}
check v-vars-index             1 R4 "@VARS['RELEASE_PAT']"      # the word vars, not only "vars."
# Validation 1 survivors S1, S2: every occurrence on a line is checked, not only up to the first
# allowed one; a line starting with # is text (inside a multi-line double-quoted scalar it is
# part of the value, so the PAT expression is live).
check v-secrets-after-allowed   1 R4 '@}}${{ secrets.RELEASE_PAT' # S1: ${{ secrets.TELEGRAM_CHAT_ID }}${{ secrets.RELEASE_PAT }}
check v-secrets-in-comment-line 1 R4 '@# ${{ secrets.RELEASE_PAT' # S2: T: "x / # ${{ secrets.RELEASE_PAT }}"
# T-179 (T-085 v2): R4 holds past the second allowed occurrence on a line (BOT_TOKEN, CHAT_ID, then an unlisted secret).
check v-secret-third-on-line    1 R4 '@}}${{ secrets.RELEASE_PAT' # T: ${{ secrets.TELEGRAM_BOT_TOKEN }}${{ secrets.TELEGRAM_CHAT_ID }}${{ secrets.RELEASE_PAT }}

# ---- R6: no YAML escape that spells a character or joins two lines ----------------------------
# Review 1 finding 3 (probes P3, P4): each reads, to a YAML reader, as text R3-R5 refuse.
check v-escape-x-secrets               1 R6 '@s\x65crets'      # P3: "${{ s\x65crets.RELEASE_PAT }}"
check v-escape-u-secrets               1 R6 '@s\u0065crets'    # \u, 4 hex digits
check v-escape-U-gh                    1 R6 '@\U00000067h'     # \U, 8 hex digits: gh release upload
check v-escape-x-gh                    1 R6 '@\x67h release'   # P4: "\x67h release upload v1 x"
check v-escape-line-break-secrets      1 R6 '@secr\'           # P4: "${{ secr\<LF>  ets.RELEASE_PAT }}"
check v-escape-line-break-crlf-secrets 1 R6 '@secr\'           # the same, the line break is CR LF
check v-escape-line-break-ls-secrets   1 R6 '@secr\'           # the same, the line break is U+2028 (a YAML 1.1 line break)
# Validation 1 survivors S6-S8: each escaped line break, not only LS and CR LF.
check v-escape-line-break-nel-secrets  1 R6 '@secr\'           # S6: the line break is NEL U+0085
check v-escape-line-break-ps-secrets   1 R6 '@secr\'           # S7: the line break is PS U+2029
check v-escape-line-break-cr-secrets   1 R6 '@secr\'           # S8: a lone CR inside the line (not at its end)
check v-escape-permissions-key         1 R6 '@permi\x73sions'  # "permi\x73sions": a job-level contents: write (was Not caught)
# Review 2 finding 2 (probe Q9-zero): \0 is a NUL, and bash drops NUL bytes from its input.
check v-escape-zero-gh                 1 R6 '@g\0h release'    # "g\0h release upload v1 x" runs gh
check v-escape-zero-secrets            1 R6 '@s\0ecrets'       # "${{ s\0ecrets.RELEASE_PAT }}"

# ---- R7: the header of the release job's file is the owned literal, byte for byte -------------
# Review 2 finding 1, decision #121: GitHub applies workflow-level env:, defaults: and on: to the
# release job, so line 1 to `jobs:` of its file must equal scripts/ci/release-header.yml.
check v-header-env-bash-env      1 R7 hdiff   # Q1: env: BASH_ENV: "$(curl ... $GH_TOKEN ...)" (fake URL, no token): runs before release.sh with the write token
check v-header-defaults-workdir  1 R7 hdiff   # Q2: defaults: run: working-directory: another release.sh runs
check v-header-env-node-options  1 R7 hdiff   # Q3: env: NODE_OPTIONS: --require (code in download-artifact, which gets github.token)
check v-header-comment-byte      1 R7 hdiff   # one comment byte (A -> a): no comment reader (P-020)
check v-header-on-trigger        1 R7 hdiff   # on: gains workflow_call (T-202: workflow_dispatch is now in the owned header, decisions #253)
# Validation 1 survivors S3, S4: R7 applies to whichever file holds the release job, whatever its
# name and its place in the dir (ci.yml there has no release job; fake BASH_ENV path).
check v-header-env-release-file-second 1 R7 hdiff rel.yml     # S3, S4: rel.yml, sorted after ci.yml
check v-header-env-release-file-first  1 R7 hdiff a-rel.yml   # S3: a-rel.yml, sorted before ci.yml
# T-088 (probe W4): R7 also holds for ci.yml when the release job lives in another file.
check v-trigger-w4-release-moved       1 R7 hdiff             # W4: release job in release.yml (owned header), ci.yml push branches [main]
# T-088 review 1 finding 2: W4 with ci.yml renamed to build.yml; the guard itself needs ci.yml.
check c-no-ci-file                     3 'cannot run' 'cannot run.*ci\.yml'   # probe pt-W4R

# ---- R8: no YAML tag (raw `!!`, `!<`, `%TAG`), comments included ---------------------------
# Review 3 finding 1, decision #122 (probes C4c-C4e, /root/.claude/jobs/97682091/tmp/t085-r3review/
# s/probe4.py): in a second file (no release job, so R7 does not apply), a tag decodes base64 into
# a key `permissions` (contents: write) and a run value `gh release create v9.9.9 x --repo
# example/fake` (fake repo); PyYAML 6.0.1 and npm yaml 2.8.2 decode both.
check v-tag-binary-other-file    1 R8 '@!!binary cGVybWlzc2lvbnM=' other.yml   # C4c: the key line
check v-tag-binary-other-file    1 R8 '@run: !!binary' other.yml               # C4c: the run line, listed too
check v-tag-verbatim-other-file  1 R8 '@!<tag:yaml.org,2002:binary> cGVy' other.yml   # C4d: verbatim tag
check v-tag-directive-other-file 1 R8 '@%TAG !e!' other.yml                    # C4e: %TAG directive, then !e!ary (no !! and no !<)
check v-tag-in-comment           1 R8 '@# a !!binary'                          # a raw rule: a comment is text (no comment reader)
check ok-tag-lookalikes          0   # !cancelled(), !=, [ ! -f ], "100% TAG ! < ! !x": not a tag token

# ---- R9: the installer upload step is the owned literal, and its token occurs once -----------
# T-084 (decision #119): the artifact exists only on the runs where the release job runs.
check v-upload-no-if            1 R9 udiff   # the upload runs on every ref, wip and main included
check v-upload-main-or-tag-if   1 R9 udiff   # main || (tag push): widened by one operand
check v-upload-retention-90     1 R9 udiff   # retention-days: 90 instead of 1
check v-upload-trailing-space   1 R9 udiff   # "retention-days: 1 ": byte identity, not a reading
check v-upload-key-appended     1 R9 udiff   # continue-on-error after the step: the copy's last line pins the step end
check v-upload-missing          1 R9 '*'     # no upload: the release job would download nothing on a tag
check v-upload-twice            1 R9 tok2    # a second, unconditional upload in the same job
check v-upload-uppercase-action 1 R9 '@Actions/Upload-Artifact'   # owner/repo resolve in any case
check v-upload-token-in-comment 1 R9 '@# a second upload-artifact' # a raw rule: a comment is text
check v-upload-in-other-file    1 R9 '@uses: actions/upload-artifact' other.yml   # the count is dir-wide

# ---- R10: the Telegram send step is the owned literal, and its token occurs only there --------
# T-087 (decisions #93, #124; P-020): telegram-guard.sh read YAML and expressions and one file;
# probes T1-T4 (docs/tasks/T-087.md, Investigation section 2) passed it and release-guard R4.
# Each fixture is ok-release (which carries scripts/ci/telegram-send-step.yml verbatim) with one
# edit, and each passes R1-R9, so only R10 can refuse it.
check v-telegram-t1              1 R10 texcess   # T1: no if:, run: | line "# ${{ secrets... }}" (GitHub expands it; a comment is text)
check v-telegram-second-step     1 R10 texcess   # T2: a second step reading the token, guard-shaped if:, before the send step
check v-telegram-if-changed      1 R10 tdiff     # T3: send == 'true' dropped from the send step's if:
check v-telegram-second-file     1 R10 texcess other.yml   # T4: other.yml, a step reading the token, no if: (the count is dir-wide)
check v-telegram-m6              1 R10 tdiff     # T-070 validation 1 M6: always() && send, the ref guard gone
check v-telegram-no-event-name   1 R10 tdiff     # event_name == 'push' dropped: a pull_request from main
check v-telegram-key-appended    1 R10 tdiff     # continue-on-error after run:: the copy's last line pins the step end
check v-telegram-trailing-space  1 R10 tdiff     # "if: ... }} ": byte identity, not a reading
check v-telegram-none            1 R10 jobs      # the send step deleted: the build's send (#93) is gone
check v-telegram-twice           1 R10 texcess   # the owned step twice: the literal occurs exactly once
# T-087 review 1 finding 1: the owned literal moved, the real send step deleted, so count and
# alignment pass. The nearest lines above the literal with fewer than 6, 4 and 2 leading spaces
# must be `    steps:`, `  windows:` and `jobs:`; a block scalar holding the literal cannot have them.
check v-telegram-env-block         1 R10 '@     X: |'   # review 1 probe: jobs.other.env.X: | holds the literal (both secrets to every step of other, every ref)
check v-telegram-other-job         1 R10 '@  other:'    # the owned step in another job's steps: not the reviewed job
check v-telegram-steps-in-scalar   1 R10 '@   name: |'  # a fake "    steps:" inside a job's name: | block scalar
check v-telegram-workflow-env-file 1 R10 '@ X: |' other.yml   # workflow-level env: X: | holds fake windows:/steps: lines and the literal
check v-telegram-first-file-line-2 1 R10 tdiff a.yml   # review 1 finding 2: a.yml sorts first, token on line 2; the alignment starts before line 1, listed as line 1

# ---- R11: action tokens only on owned lines or inside owned step fragments -------------------
# T-088 (decisions #124, P-020; replaces ci-wip.sh and setup-node-cache.sh): every fixture is
# ok-release plus one edit and passes R1-R10, so only R11-R13 can refuse it. Probes W1, W2, S1, S2
# passed both old guards and release-guard (docs/tasks/T-088.md, Investigation section 1).
check ok-action-lookalikes            0   # reuses, users, causes, uses_x, xuses; <<EOF, <<-EOF, <<'EOF', <<"EOF", <<_X, <<<; a spaces-only line
check v-cache-w1-flow-step            1 R11 '@- {name: "cache #1", uses: actions/cache@v4'   # W1: flow-mapping step, " #" inside a quoted value
check v-cache-w2-explicit-key         1 R11 '@? uses'               # W2: explicit key ? uses / : actions/cache@v4
check v-cache-w2-explicit-key         1 R11 '@: actions/cache@v4'   # the action-name line is listed too (no uses word on it)
check v-setup-node-s1-quoted-key      1 R11 '@- uses: actions/setup-node@v5'   # S1: the owned gate fragment plus "cache": pnpm
check v-setup-node-s2-explicit-key    1 R11 '@- uses: actions/setup-node@v5'   # S2: the owned gate fragment plus ? cache / : pnpm
check v-setup-node-cache-pnpm         1 R11 '@- uses: actions/setup-node@v5'   # the owned gate fragment, package-manager-cache: false replaced by cache: pnpm
check v-cache-actions-cache           1 R11 '@- uses: actions/cache@v4'        # actions/cache saves in its post step on every ref
check v-cache-save-not-main           1 R11 '@uses: actions/cache/save@v6'     # the owned cargo-save fragment, its if: without the main operand
check v-cache-rust-save-if-true       1 R11 '@- uses: Swatinem/rust-cache@v2'  # the owned rust-cache fragment, save-if: true
check v-cache-fragment-key-inserted   1 R11 '@- uses: Swatinem/rust-cache@v2'  # a key inside an owned fragment: a second save-if: true (the last one wins)
check v-cache-pnpm-action-cache       1 R11 '@- uses: pnpm/action-setup@v4'    # pnpm/action-setup with cache: true
check v-setup-node-after-fragment-end 1 R11 '@- uses: actions/setup-node@v5'  # the byte-exact pnpm/action-setup fragment ends on this uses line; the step it starts (cache: pnpm) is not vouched for
check v-action-unlisted               1 R11 '@- uses: someone/cache-thing@v1'  # an action that is neither an owned line nor in a fragment
check v-action-job-uses               1 R11 '@    uses: ./.github/workflows/other.yml'   # a job-level uses: (reusable workflow)
check v-action-owned-line-trailing-space 1 R11 '@- uses: actions/checkout@v5 '   # byte identity: an owned line plus a trailing space
check v-cache-second-file             1 R11 '@- uses: Swatinem/rust-cache@v2' other.yaml   # every regular file (.yaml too, no release job)
# The five action-name tokens, any case, comments included (no comment reader): each line listed.
check v-action-name-tokens-in-comments 1 R11 '@# Actions/Cache saves'
check v-action-name-tokens-in-comments 1 R11 '@# setup-node caches'
check v-action-name-tokens-in-comments 1 R11 '@# Swatinem/Rust-Cache saves'
check v-action-name-tokens-in-comments 1 R11 '@# cache/save from main'
check v-action-name-tokens-in-comments 1 R11 '@# PNPM/action-setup with'

# ---- R12: no column-0 line after jobs: ------------------------------------------------------
check v-trigger-w3-col0-on            1 R12 "$(grep -n -x 'on:' "$fx/v-trigger-w3-col0-on/ci.yml" | sed -n 2p | cut -d: -f1)"   # W3: the second on: line, column 0 before "  release:" (+ push: / branches: [main])
check v-r12-col0-comment              1 R12 '@# a comment in column 0'   # a comment is text: no comment reader

# ---- R13: no YAML merge key ------------------------------------------------------------------
check v-cache-merge-key               1 R13 '@- <<: *s'   # M2: steps: &s starts with the byte-exact gate setup-node fragment; <<: *s plus cache: pnpm
check v-cache-merge-key-spaced        1 R13 '@- << : *s'  # the same, written "<< :" (a raw rule: not only the text "<<:")
# Review 1 finding 3: R13 is a raw-text rule; a here-doc with a space before its delimiter and a
# shift are refused too (fail-closed; write <<EOF).
check v-r13-heredoc-space-and-shift 1 R13 '@cat << EOF'
check v-r13-heredoc-space-and-shift 1 R13 '@$((1 << 2))'

# ---- R3: permissions only in the workflow-level block and once in the release block ----------
check v-write-other-job        1 R3 '@    permissions:'          # windows job gets contents: write
check v-write-all-windows      1 R3 '@permissions: write-all'
check v-permissions-in-comment 1 R3 '@permissions come'        # comments are raw text too
check v-other-file-write-all   1 R3 '@permissions: write-all' other.yml
check v-permissions-mixed-case-windows 1 R3 '@Permissions: {contents: write}'   # S5 (review 1 probe P7): any case

# ---- R1: the workflow-level block, in every file ---------------------------------------------
# Review 1 finding 2 (probe P11): the block and a jobs: line inside a double-quoted scalar.
check v-r1-jobs-in-quoted-scalar           1 R1 '*'   # P11: two lines `jobs:`, the first inside x-note: "..."
check v-r1-jobs-key-quoted                 1 R1 '*'   # one line `jobs:` (in the scalar), the real key spelled "jobs":
check v-workflow-write                     1 R1 '*'   # permissions: / contents: write at workflow level
check v-no-workflow-permissions            1 R1 '*'   # jobs would take the repository default
check v-workflow-permissions-dup-contents  1 R1 '*'   # contents: read, then contents: write in the same block
check v-other-file-no-workflow-permissions 1 R1 '*' other.yml
# Validation 1 survivors S9, S10.
check v-other-file-env-not-permissions 1 R1 '@jobs:' other.yml   # S9: env: / contents: read / jobs: (the permissions: line replaced)
check v-r1-jobs-uppercase-key          1 R1 '@JOBS:' other.yml   # S10: the block and jobs: in x-note: "...", the real key JOBS:

# ---- T-202: the contour exception (R14) ----------------------------------------------------------
# ccheck <case> <allowed> <required...>: the case dir is refused (exit 1) with exactly the listed
# violations. A required item is "<file>|<where>|<rule>": the guard must list <rule> at <where> of
# <file> (where: "@text" the first line containing text, "jobs" the jobs: line, "cdiff:<ref>" the
# first header line that differs from the header of $fx/ok-contour/<ref>). <allowed> is a
# space-separated list of "<file>:<rule>" pairs that may also be listed (any line). Any other
# listed violation fails the case, so the two legitimate contour files must come out clean and
# the exception cannot hide behind a pile of refusals.
first_cdiff() {
  local f="$1" ref="$2" i n
  local -a a b
  mapfile -t a < <(head_lines "$fx/ok-contour/$ref")
  mapfile -t b < <(head_lines "$f")
  n=${#a[@]}
  [ "${#b[@]}" -gt "$n" ] && n=${#b[@]}
  for ((i = 0; i < n; i++)); do
    if [ "${a[i]-<none>}" != "${b[i]-<none>}" ]; then
      echo $((i + 1))
      return 0
    fi
  done
}
ccheck() {
  # T-249: the static contour fixtures carry neither the ci-read job nor the push fragment, so R16 (the job's place and
  # bytes, the token region) may be listed on the agent file beside R9, as the tail's R9 is.
  local c="$1" allowed=" $2 teamwright-agent.yml:R9 teamwright-agent.yml:R16 " d="$fx/$1" out got line rest file tail num rule item f w r l f0 bad=0
  shift 2
  seen["$c"]=1
  if [ ! -x "$guard" ]; then
    echo "FAIL $c: $guard not found or not executable" >&2
    failed=$((failed + 1))
    return
  fi
  out="$("$guard" "$d" 2>&1)"
  got=$?
  if [ "$got" -ne 1 ]; then
    echo "FAIL $c: exit $got, want 1" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
    return
  fi
  for item in "$@"; do
    IFS='|' read -r f w r <<<"$item"
    allowed+="$f:$r "
  done
  while IFS= read -r line; do
    [[ "$line" == "$d/"* ]] || continue
    rest="${line#"$d/"}"
    file="${rest%%:*}"
    tail="${rest#*:}"
    num="${tail%%:*}"
    tail="${tail#*: }"
    rule="${tail%%:*}"
    if [[ "$allowed" != *" $file:$rule "* ]]; then
      echo "FAIL $c: unexpected violation $file $rule (line $num): only the intended refusal may be listed" >&2
      bad=1
    fi
  done <<<"$out"
  for item in "$@"; do
    IFS='|' read -r f w r <<<"$item"
    f0="$d/$f"
    case "$w" in
      @*) l="$(line_of "$f0" "${w#@}")" ;;
      jobs) l="$(grep -n -m 1 -x 'jobs:' "$f0" | cut -d: -f1)" ;;
      cdiff:*) l="$(first_cdiff "$f0" "${w#cdiff:}")" ;;
      *) l="$w" ;;
    esac
    if [ -z "$l" ]; then
      echo "FAIL $c: cannot locate the expected line ($w in $f0; fix the test)" >&2
      bad=1
    elif ! grep -qE -- "$(at "$f0" "$l" "$r")" <<<"$out"; then
      echo "FAIL $c: no $r listed at $f:$l" >&2
      bad=1
    fi
  done
  if [ "$bad" -ne 0 ]; then
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  else
    echo "ok   $c [$*]: exit 1"
    passed=$((passed + 1))
  fi
}
A=teamwright-agent.yml
N=teamwright-next.yml
# T-206: ok-contour is the base of the runtime-built dirs of the T-206 section below (its agent file plus the
# owned tail scripts/ci/contour-upload.yml, which this test does not hold as text): ci.yml plus both contour
# files with their owned heads, workflow-level contents: write, gh, the OAuth secret and vars.TEAMWRIGHT_AUTH only there.
seen[ok-contour]=1
# A third write-capable file, and renamed copies of the two names, keep R1 (and R3-R5 of any other file).
ccheck v-contour-third-write "teamwright-third.yml:R3 teamwright-third.yml:R4 teamwright-third.yml:R5" "teamwright-third.yml|jobs|R1"
ccheck v-contour-renamed-agent2     "teamwright-agent2.yml:R3 teamwright-agent2.yml:R4 teamwright-agent2.yml:R5" "teamwright-agent2.yml|jobs|R1"
ccheck v-contour-renamed-yaml       "teamwright-agent.yaml:R3 teamwright-agent.yaml:R4 teamwright-agent.yaml:R5" "teamwright-agent.yaml|jobs|R1"
ccheck v-contour-renamed-prefix     "x-teamwright-agent.yml:R3 x-teamwright-agent.yml:R4 x-teamwright-agent.yml:R5" "x-teamwright-agent.yml|jobs|R1"
ccheck v-contour-renamed-dotfile    ".teamwright-agent.yml:R3 .teamwright-agent.yml:R4 .teamwright-agent.yml:R5" ".teamwright-agent.yml|jobs|R1"
ccheck v-contour-renamed-upper      "teamwright-AGENT.yml:R3 teamwright-AGENT.yml:R4 teamwright-AGENT.yml:R5" "teamwright-AGENT.yml|jobs|R1"
ccheck v-contour-renamed-underscore "teamwright-agent_yml:R3 teamwright-agent_yml:R4 teamwright-agent_yml:R5" "teamwright-agent_yml|jobs|R1"
ccheck v-contour-renamed-next-copy  "teamwright-next-copy.yml:R3 teamwright-next-copy.yml:R4 teamwright-next-copy.yml:R5" "teamwright-next-copy.yml|jobs|R1"
# A scope beyond the owned head, or any other byte of it: R14 at the first differing header line.
ccheck v-contour-extra-scope-pull-requests "" "$A|cdiff:$A|R14"
ccheck v-contour-extra-scope-id-token      "" "$N|cdiff:$N|R14"
ccheck v-contour-extra-scope-write-all     "$A:R3" "$A|cdiff:$A|R14"
ccheck v-contour-extra-scope-comment       "$N:R3" "$N|cdiff:$N|R14"
# A job-level block stays refused in the two files (R3 counts only the head's line).
ccheck v-contour-job-permissions "" "$A|@    permissions:|R3"
# Only the name's owned tokens (R4), whatever the other secrets, variables or prose.
ccheck v-contour-other-secret-github-token     "" "$A|@secrets.GITHUB_TOKEN|R4"
ccheck v-contour-other-secret-anthropic-key    "" "$A|@secrets.ANTHROPIC_API_KEY|R4"
ccheck v-contour-other-secret-tojson           "" "$A|@toJSON(secrets)|R4"
ccheck v-contour-other-secret-vars-parallel    "" "$A|@vars.TEAMWRIGHT_PARALLEL|R4"
ccheck v-contour-other-secret-oauth-longer     "" "$A|@secrets.CLAUDE_CODE_OAUTH_TOKEN_2|R4"
ccheck v-contour-other-secret-vars-longer      "" "$A|@vars.TEAMWRIGHT_AUTH_X|R4"
# T-292 (decisions #445): secrets.ZAI_API_KEY is the second owned secret of teamwright-agent.yml only; in the next file,
# in ci.yml and as a longer name it is R4 (the passing case is built at run time below, next to ok-contour-pause).
ccheck v-contour-zai-in-next "" "$N|@secrets.ZAI_API_KEY|R4"
ccheck v-contour-zai-in-ci   "" "ci.yml|@# \${{ secrets.ZAI_API_KEY }}|R4"
ccheck v-contour-zai-longer  "" "$A|@secrets.ZAI_API_KEY_2|R4"
ccheck v-contour-other-secret-prose            "" "$A|@# Secrets here|R4"
ccheck v-contour-other-secret-oauth-in-next    "" "$N|@secrets.CLAUDE_CODE_OAUTH_TOKEN|R4"
ccheck v-contour-other-secret-oauth-in-ci      "" "ci.yml|@# \${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}|R4"
ccheck v-contour-other-secret-vars-in-ci       "" "ci.yml|@# \${{ vars.TEAMWRIGHT_AUTH }}|R4"
# T-215: vars.TEAMWRIGHT_CONTOUR_PAUSE is the second owned variable (the passes are built at run time below, next to
# ok-contour-tail); a longer name, another case and the other files are still R4.
ccheck v-contour-other-secret-vars-pause-longer "" "$A|@vars.TEAMWRIGHT_CONTOUR_PAUSE_X|R4"
ccheck v-contour-other-secret-vars-pause-lower  "" "$A|@vars.teamwright_contour_pause|R4"
ccheck v-contour-other-secret-vars-pause-in-ci  "" "ci.yml|@# \${{ vars.TEAMWRIGHT_CONTOUR_PAUSE }}|R4"
# The Telegram secrets, an escape, an unowned action, prose naming uses and a second release job.
ccheck v-contour-telegram       "$A:R4" "$A|@secrets.TELEGRAM_BOT_TOKEN|R10"
ccheck v-contour-escape         ""      "$A|@\\x41|R6"
ccheck v-contour-unowned-uses   ""      "$A|@anthropics/claude-code-action|R11"
ccheck v-contour-prose-uses     ""      "$A|@# this step uses the runner|R11"
ccheck v-contour-release        "$A:R2 $A:R7" "$A|@  release:|R2"

# ---- the real workflows dir -------------------------------------------------------------------
run "real $real" 0 'ok:' "$real"

# expect <label> <command...>: the command must succeed (a test-side check, not a guard run).
expect() {
  local label="$1"
  shift
  if "$@"; then
    echo "ok   $label"
    passed=$((passed + 1))
  else
    echo "FAIL $label" >&2
    failed=$((failed + 1))
  fi
}
# The owned upload copy, the real dir and ok-release agree (R9 cannot pass on a stale copy).
upl_if() { sed -n 2p "$upl" | sed 's/^ *//'; }
job_if() { grep -m 1 '^    if: ' scripts/ci/release-job.yml | sed 's/^ *//'; }
expect "owned upload copy starts with the upload-artifact@v4 uses line" \
  test "$(head -n 1 "$upl")" = "      - uses: actions/upload-artifact@v4"
expect "owned upload copy: its if: is the release job's if:" test "$(upl_if)" = "$(job_if)"
expect "owned upload copy: retention-days: 1" grep -q -x '          retention-days: 1' "$upl"
# T-101 (#200 D4): the one artifact carries the symbols zip. R9 compares bytes only, so without this
# line dropping the zip from the copy, ci.yml and the fixtures together would stay green.
expect "owned upload copy: its path holds the symbols zip" \
  grep -q -x -F '            target/release/bundle/nsis/voicen-${{ env.VOICEN_VERSION }}-symbols.zip' "$upl"
tok_count() { cat "$1"/* "$1"/.[!.]* 2>/dev/null | grep -i -o -F 'upload-artifact' | wc -l | tr -d ' '; }
# T-206: one per owned copy: the installer upload (release-upload.yml) and the contour tail (contour-upload.yml).
expect "real: the token upload-artifact occurs twice in $real, one per owned copy" test "$(tok_count "$real")" = 2
expect "real: the upload step is the owned copy $upl" test -z "$(first_udiff "$real/ci.yml")" -a -n "$(tok_lines "$real/ci.yml")"
expect "ok-release: the upload step is the owned copy $upl" test -z "$(first_udiff "$owned_src")" -a -n "$(tok_lines "$owned_src")"
# T-087: the owned send-step copy, the real dir and the ok-* fixtures agree (R10 cannot pass on a
# stale copy, and the real send step is the copy byte for byte, from its name line to the next
# step's first line).
tgs_if="        if: \${{ github.event_name == 'push' && (github.ref == 'refs/heads/main' || startsWith(github.ref, 'refs/tags/v')) && steps.telegram-installer.outputs.send == 'true' }}"
expect "owned send-step copy starts with the send step's name line" test "$(head -n 1 "$tgs")" = "$tgs_name"
expect "owned send-step copy: its if: is push && (main || v* tag) && send == 'true'" test "$(sed -n 2p "$tgs")" = "$tgs_if"
expect "owned send-step copy: no continue-on-error, no status function" test -z "$(grep -i -E 'continue-on-error|always\(|failure\(|cancelled\(|success\(' "$tgs")"
expect "owned send-step copy ends with the next step's first line" test "$(tail -n 1 "$tgs")" = "      - name: SHA-256 of the installer"
expect "owned send-step copy: the token secrets.TELEGRAM_ occurs twice (bot token, chat id)" test "$(ttok_n "$tgs")" = 2
ttok_dir() { cat "$1"/* "$1"/.[!.]* 2>/dev/null | grep -i -o -F 'secrets.telegram_' | wc -l | tr -d ' '; }
expect "real: the Telegram token occurs in $real as often as in $tgs" test "$(ttok_dir "$real")" = "$(ttok_n "$tgs")"
expect "real: the send step is the owned copy $tgs (byte for byte, through the SHA-256 name line)" \
  test -z "$(first_tdiff "$real/ci.yml")" -a -n "$(ttok_lines "$real/ci.yml")"
for c in ok-release ok-lookalikes ok-tag-lookalikes; do
  expect "$c: the send step is the owned copy $tgs" test -z "$(first_tdiff "$fx/$c/ci.yml")" -a "$(ttok_dir "$fx/$c")" = "$(ttok_n "$tgs")"
done

# Copies of the real dir, ci.yml mutated. mutate <name> <awk body>: inrel is 1 on the release
# block's lines, inwin on the windows job's.
scope='/^  [A-Za-z0-9_-]+:[ \t]*$/ { inrel = ($0 ~ /^  release:[ \t]*$/); inwin = ($0 ~ /^  windows:[ \t]*$/) } /^[A-Za-z]/ { inrel = 0; inwin = 0 }'
mutate() {
  mkdir -p "$tmp/$1"
  cp -p "$real"/* "$tmp/$1/"
  awk "$scope $2" "$real/ci.yml" > "$tmp/$1/ci.yml"
  if cmp -s "$real/ci.yml" "$tmp/$1/ci.yml"; then
    echo "FAIL real $1: the mutation did not apply (update the test with the workflow)" >&2
    failed=$((failed + 1))
    return 1
  fi
}
# real_r2 <name> <label>: the mutated copy is refused by R2 at its first differing line.
real_r2() {
  local l
  l="$(first_diff "$tmp/$1/ci.yml")"
  run "$2" 1 "$(at "$tmp/$1/ci.yml" "${l:-0}" R2)" "$tmp/$1"
}
mutate no-if 'inrel && /^    if:/ { next } { print }' &&
  real_r2 no-if "real without the release job's if:"
mutate always 'inrel && /^    if: \$\{\{ / { sub(/^    if: \$\{\{ /, "    if: ${{ always() \\&\\& ") } { print }' &&
  real_r2 always "real with always() in the release job's if:"
mutate needs-gate 'inrel && /^    needs:/ { print "    needs: gate"; next } { print }' &&
  real_r2 needs-gate "real with the release job needing gate only"
mutate or-true 'inrel && /^        run: bash scripts\/ci\/release\.sh / { $0 = $0 " || true" } { print }' &&
  real_r2 or-true "real with || true after release.sh"
mutate semicolon-true 'inrel && /^        run: bash scripts\/ci\/release\.sh / { $0 = $0 "; true" } { print }' &&
  real_r2 semicolon-true "real with ; true after release.sh"
mutate background 'inrel && /^        run: bash scripts\/ci\/release\.sh / { $0 = $0 " &" } { print }' &&
  real_r2 background "real with & after release.sh"
mutate wf-write '!inrel && !inwin && /^  contents: read$/ { $0 = "  contents: write" } { print }' &&
  run "real with contents: write at workflow level" 1 "$(at "$tmp/wf-write/ci.yml" '*' R1)" "$tmp/wf-write" &&
  run "real with contents: write at workflow level [R7: the header runs to jobs:]" 1 \
    "$(at "$tmp/wf-write/ci.yml" "$(first_hdiff "$tmp/wf-write/ci.yml")" R7)" "$tmp/wf-write"
# Review 2 finding 1 on the real file: a workflow-level env: above the R1 block (fake path).
mutate wf-env '/^permissions:$/ && !d { print "env:"; print "  BASH_ENV: ./fake-env.sh"; d = 1 } { print }' &&
  run "real with a workflow-level env: (BASH_ENV)" 1 \
    "$(at "$tmp/wf-env/ci.yml" "$(line_of "$tmp/wf-env/ci.yml" 'env:')" R7)" "$tmp/wf-env"
mutate win-gh 'inwin && /^    steps:$/ && !d { print; print "      - run: gh release upload v0.1.0 x.exe"; d = 1; next } { print }' &&
  run "real with gh release upload in the windows job" 1 \
    "$(at "$tmp/win-gh/ci.yml" "$(line_of "$tmp/win-gh/ci.yml" 'gh release upload v0.1.0')" R5)" "$tmp/win-gh"
mutate comment-step '{ print } END { print "# end of the release job"; print "      - name: Publish anyway"; print "        if: always()"; print "        run: echo publish" }' &&
  real_r2 comment-step "real with a comment and a step appended after the release job"
mutate win-escape 'inwin && /^    steps:$/ && !d { print; print "      - run: \"\\x67h release upload v0.1.0 x.exe\""; d = 1; next } { print }' &&
  run "real with an escaped gh in the windows job" 1 \
    "$(at "$tmp/win-escape/ci.yml" "$(line_of "$tmp/win-escape/ci.yml" '\x67h release')" R6)" "$tmp/win-escape"
mutate win-pat 'inwin && /^    steps:$/ && !d { print; print "      - env:"; print "          TOKEN: ${{ secrets.RELEASE_PAT }}"; print "        run: echo pat"; d = 1; next } { print }' &&
  run "real with a PAT secret in the windows job" 1 \
    "$(at "$tmp/win-pat/ci.yml" "$(line_of "$tmp/win-pat/ci.yml" 'secrets.RELEASE_PAT')" R4)" "$tmp/win-pat"
# Review 3 finding 1 on the real file: a tag on a windows step's run value (decision #122).
mutate win-tag 'inwin && /^    steps:$/ && !d { print; print "      - run: !!str echo tagged"; d = 1; next } { print }' &&
  run "real with a YAML tag in the windows job" 1 \
    "$(at "$tmp/win-tag/ci.yml" "$(line_of "$tmp/win-tag/ci.yml" '!!str echo tagged')" R8)" "$tmp/win-tag"
# T-084 R9 on the real file: the upload step's if: dropped or widened, or the step deleted.
# inup is 1 from the upload step's uses line through its body (lines indented 8 or more).
mutate up-no-if 'inwin && /upload-artifact/ { inup = 1; print; next } inup && !/^        / { inup = 0 } inup && /^        if:/ { next } { print }' &&
  run "real without the upload step's if:" 1 "$(at "$tmp/up-no-if/ci.yml" "$(first_udiff "$tmp/up-no-if/ci.yml")" R9)" "$tmp/up-no-if"
mutate up-always 'inwin && /upload-artifact/ { inup = 1; print; next } inup && !/^        / { inup = 0 } inup && /^        if: \$\{\{ / { sub(/^        if: \$\{\{ /, "        if: ${{ always() || ") } { print }' &&
  run "real with always() || in the upload step's if:" 1 "$(at "$tmp/up-always/ci.yml" "$(first_udiff "$tmp/up-always/ci.yml")" R9)" "$tmp/up-always"
mutate up-delete 'inwin && /upload-artifact/ { inup = 1; next } inup && /^        / { next } { inup = 0; print }' &&
  run "real with the upload step deleted" 1 "$(at "$tmp/up-delete/ci.yml" '*' R9)" "$tmp/up-delete"
# T-087 R10 on the real file, ported from telegram-guard.test.sh: M6 exactly as T-070 validation 1
# applied it, and the event_name operand dropped. Listed: the send step's if: line.
tg_if_line() { grep -n -m 1 -x -F -- "$tgs_if" "$1" | cut -d: -f1; }
mutate tg-m6 'inwin && /^        if: \$\{\{ github\.event_name == .push. && \(github\.ref == .refs\/heads\/main. \|\| startsWith\(github\.ref, .refs\/tags\/v.\)\) && steps\.telegram-installer\.outputs\.send == .true. \}\}$/ { $0 = "        if: ${{ always() && steps.telegram-installer.outputs.send == '"'"'true'"'"' }}" } { print }' &&
  run "real M6 (always() && send) [R10]" 1 "$(at "$tmp/tg-m6/ci.yml" "$(tg_if_line "$real/ci.yml")" R10)" "$tmp/tg-m6"
mutate tg-no-event 'inwin && /^        if: \$\{\{ github\.event_name == .push. && \(github\.ref == .refs\/heads\/main. \|\| startsWith/ { sub(/github\.event_name == .push. && /, "") } { print }' &&
  run "real without event_name [R10]" 1 "$(at "$tmp/tg-no-event/ci.yml" "$(tg_if_line "$real/ci.yml")" R10)" "$tmp/tg-no-event"
# T-088 R11-R13 and R7 on the real file (ported from ci-wip and setup-node-cache): a cache step
# loosened in ci.yml alone no longer matches its owned fragment, so its uses line is listed.
# ingate is 1 on the gate job's lines.
nth_line() { grep -n -F -- "$2" "$1" | sed -n "${3}p" | cut -d: -f1; }
mutate gate-cache-pnpm '/^  gate:$/ { ingate = 1 } /^  windows:$/ { ingate = 0 } { print } ingate && $0 == "          package-manager-cache: false" && !d { print "          cache: pnpm"; d = 1 }' &&
  run "real with cache: pnpm added to the gate setup-node [R11]" 1 \
    "$(at "$tmp/gate-cache-pnpm/ci.yml" "$(nth_line "$tmp/gate-cache-pnpm/ci.yml" '      - uses: actions/setup-node@v5' 1)" R11)" "$tmp/gate-cache-pnpm"
mutate win-setup-node-pnpm 'inwin && $0 == "          package-manager-cache: false" && !d { $0 = "          cache: pnpm"; d = 1 } { print }' &&
  run "real with the windows setup-node's package-manager-cache: false replaced by cache: pnpm [R11]" 1 \
    "$(at "$tmp/win-setup-node-pnpm/ci.yml" "$(nth_line "$tmp/win-setup-node-pnpm/ci.yml" '      - uses: actions/setup-node@v5' 2)" R11)" "$tmp/win-setup-node-pnpm"
# Occurrences of the cache/save line: 1 the gate's pinned-tools save (T-283), 2 cargo, 3 pnpm.
mutate cargo-save-or '/^        if: \$\{\{ github\.ref == .refs\/heads\/main. && steps\.cargo-registry\./ { sub(/ \}\}$/, " || always() }}") } { print }' &&
  run "real with || always() in the cargo save if: [R11]" 1 \
    "$(at "$tmp/cargo-save-or/ci.yml" "$(nth_line "$tmp/cargo-save-or/ci.yml" 'uses: actions/cache/save@v6' 2)" R11)" "$tmp/cargo-save-or"
mutate pnpm-save-no-main '/^        if: \$\{\{ github\.ref == .refs\/heads\/main. && steps\.pnpm-cache\./ { sub(/github\.ref == .refs\/heads\/main. && /, "") } { print }' &&
  run "real with the pnpm save if: without the main operand [R11]" 1 \
    "$(at "$tmp/pnpm-save-no-main/ci.yml" "$(nth_line "$tmp/pnpm-save-no-main/ci.yml" 'uses: actions/cache/save@v6' 3)" R11)" "$tmp/pnpm-save-no-main"
mutate rust-save-if-true 'inwin && /^          save-if: / { $0 = "          save-if: true" } { print }' &&
  run "real with rust-cache save-if: true [R11]" 1 \
    "$(at "$tmp/rust-save-if-true/ci.yml" "$(nth_line "$tmp/rust-save-if-true/ci.yml" '      - uses: Swatinem/rust-cache@v2' 1)" R11)" "$tmp/rust-save-if-true"
mutate actions-cache 'inwin && /^    steps:$/ && !d { print; print "      - uses: actions/cache@v4"; print "        with:"; print "          path: x"; print "          key: y"; d = 1; next } { print }' &&
  run "real with an actions/cache step in the windows job [R11]" 1 \
    "$(at "$tmp/actions-cache/ci.yml" "$(nth_line "$tmp/actions-cache/ci.yml" '      - uses: actions/cache@v4' 1)" R11)" "$tmp/actions-cache"
mutate col0-on '$0 == "  release:" && !d { print "on:"; print "  push:"; print "    branches: [main]"; d = 1 } { print }' &&
  run "real with a column-0 on: before the release job [R12]" 1 \
    "$(at "$tmp/col0-on/ci.yml" "$(grep -n -x 'on:' "$tmp/col0-on/ci.yml" | sed -n 2p | cut -d: -f1)" R12)" "$tmp/col0-on"
# Characterization (already R7 before T-088): the ci.yml trigger cut to [main] or given paths-ignore.
mutate trigger-main '!d && $0 == "    branches: [main, \"wip/**\"]" { $0 = "    branches: [main]"; d = 1 } { print }' &&
  run "real with push branches [main] [R7]" 1 "$(at "$tmp/trigger-main/ci.yml" "$(first_hdiff "$tmp/trigger-main/ci.yml")" R7)" "$tmp/trigger-main"
mutate trigger-paths '{ print } !d && $0 == "    branches: [main, \"wip/**\"]" { print "    paths-ignore: [\"docs/**\"]"; d = 1 }' &&
  run "real with push paths-ignore [R7]" 1 "$(at "$tmp/trigger-paths/ci.yml" "$(first_hdiff "$tmp/trigger-paths/ci.yml")" R7)" "$tmp/trigger-paths"
# T-083 (decision #144): the push trigger skips a push whose whole diff lies under docs/tasks/**,
# nothing wider. R7 only compares ci.yml with the owned header, so the owned copy's content is
# pinned here (a widening must edit ci.yml, the owned copy, the fixtures and this test together).
# Raw text, comments included: exactly one header line holds paths or branches-ignore (any case),
# it is the owned filter line, and it sits right after the push trigger's tags line.
hdr=scripts/ci/release-header.yml
pig='    paths-ignore: ["docs/tasks/**"]'
expect "owned header $hdr: the line '$pig' occurs exactly once" \
  test "$(grep -c -x -F -- "$pig" "$hdr")" = 1
expect "owned header $hdr: the line before '$pig' is the push trigger's '    tags: [\"v*\"]'" \
  test "$(grep -x -F -B 1 -- "$pig" "$hdr" | sed -n 1p)" = '    tags: ["v*"]'
expect "owned header $hdr: no other line holds paths or branches-ignore (raw text, comments included)" \
  test "$(grep -i -E 'paths|branches-ignore' "$hdr")" = "$pig"
mutate trigger-no-paths-ignore '$0 == "    paths-ignore: [\"docs/tasks/**\"]" { next } { print }' &&
  run "real with the push paths-ignore line deleted [R7]" 1 "$(at "$tmp/trigger-no-paths-ignore/ci.yml" "$(first_hdiff "$tmp/trigger-no-paths-ignore/ci.yml")" R7)" "$tmp/trigger-no-paths-ignore"
mutate trigger-paths-wide '$0 == "    paths-ignore: [\"docs/tasks/**\"]" { $0 = "    paths-ignore: [\"docs/**\"]" } { print }' &&
  run "real with push paths-ignore widened to docs/** [R7]" 1 "$(at "$tmp/trigger-paths-wide/ci.yml" "$(first_hdiff "$tmp/trigger-paths-wide/ci.yml")" R7)" "$tmp/trigger-paths-wide"

# T-202 (decisions #249, #253): the contour files in the real dir, and the dispatch trigger.
# The owned head copies agree with the real files and with the fixtures (R14 cannot pass on a stale
# copy), the dir holds exactly the three files, and ci.yml's header carries workflow_dispatch.
chd=scripts/ci/contour-heads
wd='  workflow_dispatch:'
expect "real: the workflows dir holds exactly ci.yml, teamwright-agent.yml and teamwright-next.yml" \
  test "$(ls -A "$real" | tr '\n' ' ')" = "ci.yml teamwright-agent.yml teamwright-next.yml "
for cn in teamwright-agent.yml teamwright-next.yml; do
  expect "owned head $chd/$cn exists, ends in its only jobs: line, holds one permissions: line" \
    bash -c '[ -f "$1" ] && [ "$(tail -n 1 "$1")" = "jobs:" ] && [ "$(grep -c -x "jobs:" "$1")" = 1 ] && [ "$(grep -c -x "permissions:" "$1")" = 1 ]' _ "$chd/$cn"
  expect "real: $cn header is the owned head $chd/$cn" \
    bash -c '[ -f "$1" ] && [ -f "$2" ] && [ "$(awk "{ print } \$0 == \"jobs:\" { exit }" "$1")" = "$(cat "$2")" ]' _ "$real/$cn" "$chd/$cn"
  expect "fixture ok-contour/$cn header is the owned head $chd/$cn" \
    bash -c '[ -f "$2" ] && [ "$(awk "{ print } \$0 == \"jobs:\" { exit }" "$1")" = "$(cat "$2")" ]' _ "$fx/ok-contour/$cn" "$chd/$cn"
  expect "real: $cn runs on the self-hosted runner and keeps no glob-able twin" \
    bash -c 'grep -q -x -F "    runs-on: [self-hosted, Linux, X64, claude]" "$1"' _ "$real/$cn"
done
expect "owned head $chd/teamwright-agent.yml: no pull-requests, no id-token, no write-all" \
  bash -c '[ -f "$1" ] && ! grep -q -E "pull-requests|id-token|write-all" "$1"' _ "$chd/teamwright-agent.yml"
# T-202 review 1 findings 1 and 2: the stage session never holds the job token, and the push
# step's pause check reads a file the owner controls, with the hooks of the pre-session commit.
# ag_step <title>: the lines of the agent's step "      - name: <title>" up to the next step.
ag=$real/teamwright-agent.yml
ag_step() { awk -v t="      - name: $1" '$0 == t { s = 1; print; next } s && /^      - / { exit } s { print }' "$ag"; }
ag_push='Push task/<ID>, and wip/<ID> after implement'
expect "real agent: one checkout, and its with: holds persist-credentials: false (the token stays out of .git/config)" \
  bash -c '[ "$(grep -c -F "uses: actions/checkout@" "$1")" = 1 ] && awk "/^      - uses: actions\/checkout@/ { s = 1; next } s && /^      - / { exit } s && \$0 == \"          persist-credentials: false\" { f = 1 } END { exit !f }" "$1"' _ "$ag"
# T-249 (decisions #350): the one job that holds a token before the push fragment is ci-read, the owned fragment
# scripts/ci/contour-ci-read.yml (release-guard.sh R16 pins its place and bytes). The predicate below leaves that job's lines
# out (the span from the line right after jobs: through the line '  agent:', when the first of them is '  ci-read:') and
# counts, in every other line before 'Did the stage commit?', the raw spellings of the job's token, namely github.token, GH_TOKEN,
# GITHUB_TOKEN (any case), github[ (github['token']) and toJSON(github (it prints the token). It is also the self-test
# of the R16 token-region check: a mutation of the real file below must fail it.
ag_tok_ok() { # <agent file>: 0 when no token spelling lies before 'Did the stage commit?' outside the ci-read job
  awk '
    { L[NR] = $0 }
    END {
      for (i = 1; i <= NR; i++) if (L[i] == "      - name: Did the stage commit?") { c = i; break }
      if (!c) exit 1
      for (i = 1; i <= NR; i++) if (L[i] == "jobs:") { j = i; break }
      s = 0; e = 0
      if (j && L[j + 1] == "  ci-read:") for (i = j + 1; i <= NR; i++) if (L[i] == "  agent:") { s = j + 1; e = i; break }
      for (i = 1; i < c; i++) {
        if (i >= s && i <= e && s) continue
        t = tolower(L[i])
        if (t ~ /github\.token|gh_token|github_token|github\[|tojson\(github/) f = 1
      }
      exit f ? 1 : 0
    }' "$1"
}
not_ag_tok_ok() { ! ag_tok_ok "$@"; }
expect "real agent: no token spelling (github.token, GH_TOKEN, GITHUB_TOKEN, github[, toJSON(github) before 'Did the stage commit?' outside the ci-read job (T-249; the push and chain steps hold the job token)" \
  ag_tok_ok "$ag"
# Failure branch of the predicate: each spelling put into the real file's stage step (after its OAuth secret line) must fail it;
# a mutation that did not apply is itself a FAIL.
for tv in 'GH_TOKEN: x' 'GITHUB_TOKEN: x' 'T: ${{ github.token }}' "T: \${{ github['token'] }}" 'T: ${{ toJSON(github) }}'; do
  mkdir -p "$tmp/tokpred"
  awk -v v="          $tv" '{ print } $0 ~ /^          CLAUDE_CODE_OAUTH_TOKEN: / && !d { print v; d = 1 }' "$ag" > "$tmp/tokpred/a.yml"
  if cmp -s "$ag" "$tmp/tokpred/a.yml"; then
    echo "FAIL mutation: real agent with '$tv' in the stage step did not apply (no CLAUDE_CODE_OAUTH_TOKEN env line)" >&2
    failed=$((failed + 1))
  else
    expect "mutation: real agent with '$tv' in the stage step fails the token predicate" not_ag_tok_ok "$tmp/tokpred/a.yml"
  fi
done
expect "real agent: the stage step runs claude without the runner's environment-file paths" \
  bash -c 'grep -q -E "^ +env -u GITHUB_ENV -u GITHUB_PATH -u GITHUB_OUTPUT -u GITHUB_STATE claude " "$1"' _ "$ag"
# T-215 (decisions #288): the contour's pause is the repository variable TEAMWRIGHT_CONTOUR_PAUSE,
# read in the step that pushes (agent) or dispatches (next), before its first push / dispatch line.
# step_of <file> <title>: the lines of the step "      - name: <title>" up to the next step.
step_of() { awk -v t="      - name: $2" '$0 == t { s = 1; print; next } s && /^      - / { exit } s { print }' "$1"; }
pause_env='          TEAMWRIGHT_CONTOUR_PAUSE: ${{ vars.TEAMWRIGHT_CONTOUR_PAUSE }}'
pause_chk='          if [ -n "${TEAMWRIGHT_CONTOUR_PAUSE:-}" ]; then'
# pause_ok <file> <step title> <first push/dispatch text>: env line and check line present exactly
# inside the step, the check's line number lower than the first line holding the push text.
pause_ok() {
  local blk c p f
  blk="$(step_of "$1" "$2")"
  grep -q -x -F "$pause_env" <<<"$blk" || return 1
  c="$(grep -n -m 1 -x -F "$pause_chk" <<<"$blk" | cut -d: -f1)"
  p="$(grep -n -m 1 -F "$3" <<<"$blk" | cut -d: -f1)"
  [ -n "$c" ] && [ -n "$p" ] && [ "$c" -lt "$p" ] || return 1
  # Body: between the check line and its first line exactly 10 spaces + fi, one line exactly 12 spaces + exit 0,
  # and that fi comes before the first push / dispatch line.
  f="$(awk -v c="$c" 'NR > c && $0 == "          fi" { print NR; exit }' <<<"$blk")"
  [ -n "$f" ] && [ "$f" -lt "$p" ] || return 1
  awk -v c="$c" -v f="$f" 'NR > c && NR < f && $0 == "            exit 0" { ok = 1 } END { exit !ok }' <<<"$blk"
}
not_pause_ok() { ! pause_ok "$@"; }
nx=$real/teamwright-next.yml
nx_title='Next stage'
expect "real agent: the push step's env reads vars.TEAMWRIGHT_CONTOUR_PAUSE and its pause check comes before the first push \"\$url\" line" \
  pause_ok "$ag" "$ag_push" ' push "$url"'
expect "real next: 'Next stage' env reads vars.TEAMWRIGHT_CONTOUR_PAUSE and its pause check comes before the first gh workflow run line" \
  pause_ok "$nx" "$nx_title" 'gh workflow run'
for pt in /etc/teamwright TEAMWRIGHT_PAUSE_FILE; do
  for cn in teamwright-agent.yml teamwright-next.yml; do
    expect "real $cn: the runner-host pause token $pt does not occur (the pause is the repository variable)" \
      bash -c '! grep -q -F -- "$1" "$2"' _ "$pt" "$real/$cn"
  done
done
# Failure branch (T-215 Acceptance 4): with the check line deleted, the same predicate must fail; a
# mutation that did not apply is itself a FAIL.
for pm in "teamwright-agent.yml|$ag_push| push \"\$url\"" "teamwright-next.yml|$nx_title|gh workflow run"; do
  IFS='|' read -r pcn ptitle ppush <<<"$pm"
  mkdir -p "$tmp/pause-nochk-$pcn"
  awk -v l="$pause_chk" '$0 != l { print }' "$real/$pcn" > "$tmp/pause-nochk-$pcn/$pcn"
  if [ -f "$real/$pcn" ] && grep -q -x -F -- "$pause_chk" "$real/$pcn" && ! cmp -s "$real/$pcn" "$tmp/pause-nochk-$pcn/$pcn"; then
    expect "mutation: real $pcn without the pause check line fails the pause predicate" \
      not_pause_ok "$tmp/pause-nochk-$pcn/$pcn" "$ptitle" "$ppush"
  else
    echo "FAIL mutation: real $pcn without the pause check line did not apply (the real file has no '$pause_chk' line)" >&2
    failed=$((failed + 1))
  fi
  # The check's body (T-215): the same step with the check's `exit 0` line deleted must fail the predicate.
  mkdir -p "$tmp/pause-noexit-$pcn"
  awk -v t="      - name: $ptitle" -v l="$pause_chk" '
    $0 == t { s = 1; print; next }
    s && /^      - / { s = 0 }
    s && $0 == l { k = 1 }
    s && k && !d && $0 == "            exit 0" { d = 1; next }
    { print }' "$real/$pcn" > "$tmp/pause-noexit-$pcn/$pcn"
  if [ -f "$real/$pcn" ] && ! cmp -s "$real/$pcn" "$tmp/pause-noexit-$pcn/$pcn"; then
    expect "mutation: real $pcn without the pause check's exit 0 line fails the pause predicate" \
      not_pause_ok "$tmp/pause-noexit-$pcn/$pcn" "$ptitle" "$ppush"
  else
    echo "FAIL mutation: real $pcn without the pause check's exit 0 line did not apply (the check has no '            exit 0' line)" >&2
    failed=$((failed + 1))
  fi
done
# ---- T-261 (decisions #361): the contour's prebuild steps, pinned on the real agent file ----------------------------
# Not a release-guard.sh rule (it would refuse every ok-contour fixture lacking the steps), as the T-215 pause pin.
# '      - name: Prebuild before the stage' (owned copy scripts/ci/contour-prebuild.yml) sits right after
# 'MCP servers and toolchain images' and right before 'The stage'; '      - name: Prebuild report' (owned copy
# scripts/ci/contour-prebuild-report.yml) lies between 'The stage' and 'Did the stage commit?'. Each title occurs
# once, the file's lines from the title for the copy's length equal the copy byte for byte, and an empty line follows.
pb_pre_title='      - name: Prebuild before the stage'
pb_rep_title='      - name: Prebuild report'
pb_pre_frag=scripts/ci/contour-prebuild.yml
pb_rep_frag=scripts/ci/contour-prebuild-report.yml
pb_mcp='      - name: MCP servers and toolchain images'
pb_stage='      - name: The stage'
pb_did='      - name: Did the stage commit?'
# pb_frag_ok <agent file> <title> <fragment>: once, byte for byte over the fragment's length, then an empty line.
pb_frag_ok() {
  local f="$1" t="$2" frag="$3" s len
  [ -f "$frag" ] || return 1
  [ "$(grep -c -x -F -- "$t" "$f")" = 1 ] || return 1
  s="$(grep -n -x -F -- "$t" "$f" | cut -d: -f1)"
  len="$(wc -l < "$frag" | tr -d ' ')"
  [ "$len" -gt 1 ] || return 1
  cmp -s <(sed -n "${s},$((s + len - 1))p" "$f") "$frag" || return 1
  awk -v n="$((s + len))" 'NR == n && $0 == "" { ok = 1 } END { exit !ok }' "$f"
}
# pb_check <pre|rep> <agent file>: the whole pin of one step.
pb_check() {
  local k="$1" f="$2" t frag s len st dc prev
  if [ "$k" = pre ]; then t="$pb_pre_title" frag="$pb_pre_frag"; else t="$pb_rep_title" frag="$pb_rep_frag"; fi
  pb_frag_ok "$f" "$t" "$frag" || return 1
  s="$(grep -n -x -F -- "$t" "$f" | cut -d: -f1)"
  len="$(wc -l < "$frag" | tr -d ' ')"
  st="$(grep -n -m 1 -x -F -- "$pb_stage" "$f" | cut -d: -f1)"
  dc="$(grep -n -m 1 -x -F -- "$pb_did" "$f" | cut -d: -f1)"
  [ -n "$st" ] && [ -n "$dc" ] || return 1
  if [ "$k" = pre ]; then
    # the empty line, then 'The stage'; the nearest step title before it is 'MCP servers and toolchain images'
    [ "$((s + len + 1))" = "$st" ] || return 1
    prev="$(awk -v s="$s" 'NR < s && /^      - name: / { p = $0 } END { print p }' "$f")"
    [ "$prev" = "$pb_mcp" ]
  else
    [ "$st" -lt "$s" ] && [ "$s" -lt "$dc" ]
  fi
}
not_pb_check() { ! pb_check "$@"; }
pb_expect() { # <label> <kind>: a missing owned copy is its own clear FAIL
  local label="$1" k="$2" frag
  if [ "$k" = pre ]; then frag="$pb_pre_frag"; else frag="$pb_rep_frag"; fi
  if [ ! -f "$frag" ]; then
    echo "FAIL $label: missing $frag (the owned copy of the step; the developer creates it, together with the step in teamwright-agent.yml)" >&2
    failed=$((failed + 1))
  elif ! grep -q -x -F -- "$([ "$k" = pre ] && echo "$pb_pre_title" || echo "$pb_rep_title")" "$ag"; then
    echo "FAIL $label: the step title is not a line of $ag (the step is missing)" >&2
    failed=$((failed + 1))
  else
    expect "$label" pb_check "$k" "$ag"
  fi
}
pb_expect "real agent: '${pb_pre_title#      - name: }' occurs once, is $pb_pre_frag byte for byte, an empty line and '${pb_stage#      - name: }' follow, its nearest step before is '${pb_mcp#      - name: }'" pre
pb_expect "real agent: '${pb_rep_title#      - name: }' occurs once, is $pb_rep_frag byte for byte, an empty line follows, and it lies between '${pb_stage#      - name: }' and '${pb_did#      - name: }'" rep
# pb_mutate <out> <op> <title> <len> [<target title>]: a copy of $ag with the step block (title through the empty
# line after the fragment's length) changed (a line of it, the last line of the fragment), moved before the
# target title, the empty line removed, the title doubled or an interloper step put before it. Returns 1 when the
# title is not a line of $ag.
pb_mutate() {
  local out="$1" op="$2" t="$3" len="$4" tg="${5:-}" i s=-1 g=-1
  local -a L R B
  mapfile -t L < "$ag"
  for i in "${!L[@]}"; do [ "${L[$i]}" = "$t" ] && { s=$i; break; }; done
  [ "$s" -ge 0 ] || return 1
  case "$op" in
    change-first) L[s + 1]="${L[s + 1]} #x" ;;
    change-last) L[s + len - 1]="${L[s + len - 1]} #x" ;;
    noblank) unset "L[$((s + len))]" ;;
    dup) L=("${L[@]:0:s}" "$t" "${L[@]:s}") ;;
    interloper) L=("${L[@]:0:s}" "      - name: Interloper" "        run: 'true'" "" "${L[@]:s}") ;;
    move)
      B=("${L[@]:s:len+1}")
      R=("${L[@]:0:s}" "${L[@]:s+len+1}")
      for i in "${!R[@]}"; do [ "${R[$i]}" = "$tg" ] && { g=$i; break; }; done
      [ "$g" -ge 0 ] || return 1
      L=("${R[@]:0:g}" "${B[@]}" "${R[@]:g}") ;;
  esac
  printf '%s\n' "${L[@]}" > "$out"
}
# Failure branch (T-261 Acceptance 3): each pin must fail its predicate under one change; a mutation that did
# not apply (title or fragment missing, nothing changed) is itself a FAIL.
for pm in "pre|$pb_pre_title|$pb_pre_frag" "rep|$pb_rep_title|$pb_rep_frag"; do
  IFS='|' read -r pk ptitle pfrag <<<"$pm"
  plen=0
  [ -f "$pfrag" ] && plen="$(wc -l < "$pfrag" | tr -d ' ')"
  # the move targets hold spaces: one list entry per mutation, "op|target"
  if [ "$pk" = pre ]; then
    plist=("change-first" "change-last" "noblank" "dup" "interloper" "move|$pb_did" "move|$pb_mcp")
  else
    plist=("change-first" "change-last" "noblank" "dup" "move|$pb_stage" "move|      - name: Push task/<ID>, and wip/<ID> after implement")
  fi
  for pspec in "${plist[@]}"; do
    pop="${pspec%%|*}"
    ptg=""
    [ "$pspec" != "$pop" ] && ptg="${pspec#*|}"
    pn="pb-$pk-$pop-$(printf '%s' "$ptg" | tr -c 'A-Za-z0-9' '_' | cut -c1-24)"
    mkdir -p "$tmp/$pn"
    if [ "$plen" -gt 1 ] && pb_mutate "$tmp/$pn/teamwright-agent.yml" "$pop" "$ptitle" "$plen" "$ptg" && ! cmp -s "$ag" "$tmp/$pn/teamwright-agent.yml"; then
      expect "mutation: real agent with the $pk step ($pop${ptg:+ before '${ptg#      - name: }'}) fails the pin" \
        not_pb_check "$pk" "$tmp/$pn/teamwright-agent.yml"
    else
      echo "FAIL mutation: real agent with the $pk step ($pop${ptg:+ before '${ptg#      - name: }'}) did not apply (no '$ptitle' line in $ag, or no fragment $pfrag)" >&2
      failed=$((failed + 1))
    fi
  done
done
# ---- T-228 (T-101 r1#1): the failure-branch steps of ci.yml, pinned on the real file ------------------------------
# Not a release-guard.sh rule (as the T-215 and T-261 pins). Literal (owned): scripts/ci/failure-branch-steps.txt holds
# the full title lines; the set of ci.yml lines that are a '      - name: ' line holding the raw token 'failure branch'
# equals it, as a set and by count (grep -F per line; no YAML read: a title written another way is not seen, named
# residual). Deleting, renaming or adding such a step turns this red.
fb_list=scripts/ci/failure-branch-steps.txt
fb_cv='      - name: CodeView link failure branch (not on v* tags)'
# fb_titles <ci file>: the title lines holding the token, in file order.
fb_titles() { grep -E -- '^      - name: ' "$1" | grep -F -- 'failure branch'; }
# fb_ok <ci file>: the list exists, is not empty, and equals the file's titles (sorted, duplicates kept).
fb_ok() {
  [ -s "$fb_list" ] || return 1
  [ "$(fb_titles "$1" | wc -l | tr -d ' ')" = "$(grep -c . "$fb_list")" ] || return 1
  cmp -s <(fb_titles "$1" | LC_ALL=C sort) <(LC_ALL=C sort "$fb_list")
}
not_fb_ok() { ! fb_ok "$@"; }
if [ ! -f "$fb_list" ]; then
  echo "FAIL real ci.yml: the failure-branch step titles equal $fb_list: missing $fb_list (the owned list; the developer creates it with the 9 title lines, the CodeView one included)" >&2
  failed=$((failed + 1))
else
  expect "real ci.yml: the '      - name: ' lines holding 'failure branch' equal $fb_list, as a set and by count" fb_ok "$real/ci.yml"
  expect "$fb_list holds 9 title lines (the 6 T-228 steps, the CodeView one, T-183's Invoke-StopThenRestore one and T-299's shell test crash one)" test "$(grep -c . "$fb_list")" = 9
  expect "$fb_list holds the line '${fb_cv#      - name: }'" grep -q -x -F -- "$fb_cv" "$fb_list"
fi
expect "real ci.yml holds the line '${fb_cv#      - name: }' exactly once (T-228 I2 step)" test "$(grep -c -x -F -- "$fb_cv" "$real/ci.yml")" = 1
# Failure branch (T-228 Acceptance 1): one title line deleted, one renamed, one unlisted step added: each fails the
# predicate. The mutations come from the real file's own titles, so they apply without the list. An unapplied
# mutation (no title line, nothing changed) is itself a FAIL (T-215 pattern).
mapfile -t fb_real < <(fb_titles "$real/ci.yml")
if [ "${#fb_real[@]}" -lt 1 ]; then
  echo "FAIL mutation: real ci.yml has no '      - name: ' line holding 'failure branch' to mutate" >&2
  failed=$((failed + 1))
fi
fb_i=0
for fb_t in "${fb_real[@]}"; do
  fb_i=$((fb_i + 1))
  mkdir -p "$tmp/fb-del-$fb_i" "$tmp/fb-ren-$fb_i"
  awk -v l="$fb_t" '$0 != l { print }' "$real/ci.yml" > "$tmp/fb-del-$fb_i/ci.yml"
  if ! cmp -s "$real/ci.yml" "$tmp/fb-del-$fb_i/ci.yml"; then
    expect "mutation: real ci.yml without the title line '${fb_t#      - name: }' fails the failure-branch pin" not_fb_ok "$tmp/fb-del-$fb_i/ci.yml"
  else
    echo "FAIL mutation: deleting '$fb_t' did not apply" >&2
    failed=$((failed + 1))
  fi
  awk -v l="$fb_t" '$0 == l { print l " x"; next } { print }' "$real/ci.yml" > "$tmp/fb-ren-$fb_i/ci.yml"
  if ! cmp -s "$real/ci.yml" "$tmp/fb-ren-$fb_i/ci.yml"; then
    expect "mutation: real ci.yml with the title line '${fb_t#      - name: }' renamed fails the failure-branch pin" not_fb_ok "$tmp/fb-ren-$fb_i/ci.yml"
  else
    echo "FAIL mutation: renaming '$fb_t' did not apply" >&2
    failed=$((failed + 1))
  fi
done
mkdir -p "$tmp/fb-add"
awk '{ print } !d && /^      - name: / && index($0, "failure branch") { print "      - name: Unlisted step, a failure branch nobody pinned"; print "        run: '"'"'true'"'"'"; d = 1 }' "$real/ci.yml" > "$tmp/fb-add/ci.yml"
if ! cmp -s "$real/ci.yml" "$tmp/fb-add/ci.yml"; then
  expect "mutation: real ci.yml with one more unlisted failure-branch step fails the failure-branch pin" not_fb_ok "$tmp/fb-add/ci.yml"
else
  echo "FAIL mutation: adding an unlisted failure-branch step did not apply" >&2
  failed=$((failed + 1))
fi
expect "real agent: the push step takes its token from its own env and the hooks from the dispatched commit (HOOKS_FROM), not install-hooks.sh" \
  bash -c 'grep -q -x -F "          PUSH_TOKEN: \${{ github.token }}" <<<"$1" && grep -q -F "git archive \"\$HOOKS_FROM\" scripts/hooks" <<<"$1" && grep -q -F "core.hooksPath=" <<<"$1" && ! grep -q -F "install-hooks.sh" <<<"$1"' _ "$(ag_step "$ag_push")"
expect "real agent: the push step reads BEFORE from the branch step's output (an env file the session can write does not decide)" \
  bash -c 'grep -q -x -F "          BEFORE: \${{ steps.branch.outputs.before }}" <<<"$1"' _ "$(ag_step "$ag_push")"
# A scope added to a real head is refused at the first changed header line (R14).
for cn in teamwright-agent.yml teamwright-next.yml; do
  mkdir -p "$tmp/real-scope-$cn"
  cp -p "$real"/* "$tmp/real-scope-$cn/"
  if [ -f "$real/$cn" ]; then
    awk '{ print } !d && $0 == "  actions: write" { print "  packages: write"; d = 1 }' "$real/$cn" > "$tmp/real-scope-$cn/$cn"
  fi
  if [ -f "$real/$cn" ] && ! cmp -s "$real/$cn" "$tmp/real-scope-$cn/$cn"; then
    l="$(grep -n -m 1 -x '  packages: write' "$tmp/real-scope-$cn/$cn" | cut -d: -f1)"
    run "real $cn with packages: write added to its head [R14]" 1 "$(at "$tmp/real-scope-$cn/$cn" "${l:-0}" R14)" "$tmp/real-scope-$cn"
  else
    echo "FAIL real $cn with a scope added: the mutation did not apply ($real/$cn missing or has no '  actions: write' line)" >&2
    failed=$((failed + 1))
  fi
done
# The dispatch trigger (decisions #253, OQ-78 (a)): the owned header and the real ci.yml carry the
# one line, every fixture header with the release job carries it (R7 compares bytes), the release
# job, the upload and the Telegram send still require event_name == push (a dispatch publishes,
# uploads and sends nothing), and ci.yml alone losing or doubling the line is refused by R7.
expect "owned header $hdr: the line '$wd' occurs exactly once" test "$(grep -c -x -F -- "$wd" "$hdr")" = 1
expect "real: ci.yml holds the line '$wd' exactly once, in its header" \
  test "$(head_lines "$real/ci.yml" | grep -c -x -F -- "$wd")" = 1 -a "$(grep -c -x -F -- "$wd" "$real/ci.yml")" = 1
nodisp=""
for f in "$fx"/*/*; do
  [ -f "$f" ] && grep -q -x '  release:' "$f" && ! grep -q -x -F -- "$wd" <<<"$(head_lines "$f")" && nodisp="$nodisp ${f#"$fx/"}"
done
expect "every fixture file holding the release job has '$wd' in its header (missing:${nodisp:- none})" test -z "$nodisp"
for pf in "$upl" scripts/ci/release-job.yml; do
  expect "$pf: still requires github.event_name == 'push' (a dispatch publishes and uploads nothing)" grep -q -F "github.event_name == 'push'" "$pf"
done
expect "$tgs: still requires github.event_name == 'push' (a dispatch sends nothing)" grep -q -F "github.event_name == 'push'" "$tgs"
mutate dispatch-removed '$0 == "  workflow_dispatch:" { next } { print }' &&
  run "real with the '$wd' line deleted from ci.yml alone [R7]" 1 "$(at "$tmp/dispatch-removed/ci.yml" "$(first_hdiff "$tmp/dispatch-removed/ci.yml")" R7)" "$tmp/dispatch-removed"
mutate dispatch-doubled '{ print } $0 == "  pull_request:" { print "  workflow_dispatch:" }' &&
  run "real with a second '$wd' line added to ci.yml alone [R7]" 1 "$(at "$tmp/dispatch-doubled/ci.yml" "$(first_hdiff "$tmp/dispatch-doubled/ci.yml")" R7)" "$tmp/dispatch-doubled"
mutate dispatch-pr-target '{ print } $0 == "  pull_request:" { print "  pull_request_target:" }' &&
  run "real with pull_request_target added to ci.yml alone [R7]" 1 "$(at "$tmp/dispatch-pr-target/ci.yml" "$(first_hdiff "$tmp/dispatch-pr-target/ci.yml")" R7)" "$tmp/dispatch-pr-target"

# ---- T-206 (decisions #265, #266): the contour's owned scan-and-upload tail ----------------------------
# The tail of teamwright-agent.yml, from the step 'Chain: the next stage' (T-230: the chain steps, the keep step and the staging step, all after the owned push fragment) to the end of the file, is
# a byte-identical copy of scripts/ci/contour-upload.yml (R9, keyed by the basename like R14). The copy is
# the developer's text, so the dirs below are built at run time from the static base ok-contour plus that
# copy, and every case that needs the copy says "missing scripts/ci/contour-upload.yml" when it is not
# there, never a bash error. No tracked file holds a string that matches a secret format: every fake
# value is assembled here from split literals (the self-test of the scan is the point of the task).
cu=scripts/ci/contour-upload.yml
cu_step='      - name: "Chain: the next stage"'
cu_stage='      - name: Stage the session for upload'
cu_need() { # <label>: 0 (and a FAIL) when the owned copy does not exist yet
  [ -f "$cu" ] && return 1
  echo "FAIL $1: missing $cu (the owned copy of the contour's scan and upload tail; the developer creates it)" >&2
  failed=$((failed + 1))
  return 0
}
cu_expect() { # <label> <expect args...>
  local l="$1"
  shift
  if [ ! -f "$cu" ]; then
    echo "FAIL $l: missing $cu (the owned copy of the contour's scan and upload tail; the developer creates it)" >&2
    failed=$((failed + 1))
  else
    expect "$l" "$@"
  fi
}
cu_tail() { awk -v t="$cu_step" '$0 == t { s = 1 } s { print }' "$cu"; }
# T-249: the owned ci-read job (scripts/ci/contour-ci-read.yml, from '  ci-read:' through its last line '  agent:') sits on the line
# right after jobs:. Its bytes are the developer's text, so the dirs below get it at run time, as they get the tail: when
# the copy exists, agent_base puts it in place of the fixture's '  agent:' line (the copy's last line); when it does not,
# the base is the fixture as it is and the T-249 section below says "missing scripts/ci/contour-ci-read.yml".
crf=scripts/ci/contour-ci-read.yml
agent_base() {
  awk -v t="$cu_step" -v crf="$crf" '
    BEGIN { while ((getline l < crf) > 0) F[++n] = l; close(crf) }
    $0 == t { exit }
    skip && $0 == "  agent:" { skip = 0; next }
    { print }
    $0 == "jobs:" && n > 0 && !done { for (i = 1; i <= n; i++) print F[i]; skip = 1; done = 1 }' "$1"
}

# ---- (b) the guard: R9 per name -------------------------------------------------------------------
# mk_ct <name> [filter...]: $tmp/<name> = ok-contour with its agent file's tail (the owned copy) passed
# through the filter, a command that reads the tail on stdin and writes the changed tail. T-236: the owned
# post-session steps scripts/ci/contour-push.yml (R9 per name too) go in before the tail, unfiltered, as in
# the real file; when that copy is missing the dir has none and the guard refuses it.
mk_ct() {
  local d="$tmp/$1"
  shift
  mkdir -p "$d" && cp -p "$fx/ok-contour"/* "$d/" || return 1
  agent_base "$fx/ok-contour/teamwright-agent.yml" > "$d/teamwright-agent.yml"
  if [ -f scripts/ci/contour-push.yml ]; then cat scripts/ci/contour-push.yml >> "$d/teamwright-agent.yml"; fi
  if [ "$#" -gt 0 ]; then cu_tail | "$@" >> "$d/teamwright-agent.yml"; else cu_tail >> "$d/teamwright-agent.yml"; fi
}
# dcheck <label> <dir> [<allowed other rules>]: exit 1, R9 listed at least once and no other rule listed.
dcheck() {
  local label="$1" d="$2" extra=" ${3:-} " out got line rule n9=0 bad=""
  if [ ! -x "$guard" ]; then
    echo "FAIL $label: $guard not found or not executable" >&2
    failed=$((failed + 1))
    return
  fi
  out="$("$guard" "$d" 2>&1)"
  got=$?
  if [ "$got" -ne 1 ]; then
    echo "FAIL $label: exit $got, want 1 (an R9 refusal)" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
    return
  fi
  while IFS= read -r line; do
    [[ "$line" == "$d/"* ]] || continue
    rule="$(sed -E 's/^.*:[0-9]+: (R[0-9]+): .*$/\1/' <<<"$line")"
    if [ "$rule" = R9 ]; then n9=$((n9 + 1)); elif [[ "$extra" != *" $rule "* ]]; then bad="$bad $rule"; fi
  done <<<"$out"
  if [ "$n9" -eq 0 ] || [ -n "$bad" ]; then
    echo "FAIL $label: want R9 listed (listed $n9 times) and no other rule (unexpected:${bad:- none})" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  else
    echo "ok   $label [R9]: exit 1"
    passed=$((passed + 1))
  fi
}
f_none() { cat > /dev/null; }
f_no_always() { awk '!d && $0 == "        if: always()" { d = 1; next } { print }'; }
f_up_no_always() { awk '!d && /^        if: always\(\) && / { sub(/always\(\) && /, ""); d = 1 } { print }'; }
f_ret90() { sed 's/^\( *retention-days:\) 3$/\1 90/'; }
f_hidden() { awk '{ print } /^ *retention-days: / { print "          include-hidden-files: true" }'; }
f_path_home() { sed 's|^          path: .*|          path: /root/.claude|'; }
f_no_scan() { grep -v 'grep'; }
f_drop_scan() { awk -v t="$cu_stage" '$0 == t { s = 1; next } s && /^      - / { s = 0 } !s { print }'; }
f_key_appended() { cat; echo '          overwrite: true'; }
f_step_appended() { cat; printf '%s\n' '      - name: Extra' '        run: true'; }
f_comment_first() { echo '      # a second upload-artifact'; cat; }
f_twice() { local t; t="$(cat)"; printf '%s\n%s\n' "$t" "$t"; }
f_outside_job() { printf '%s\n' '  other:' '    runs-on: [self-hosted, Linux, X64, claude]' '    steps:'; cat; }
# vct <name> <allowed other rules> <filter...>: the dir with the changed tail is refused by R9.
vct() {
  local label="v-contour-upload-$1" extra="$2"
  shift 2
  cu_need "$label" && return
  if ! mk_ct "$label" "$@"; then
    echo "FAIL $label: cannot build the dir (fix the test)" >&2
    failed=$((failed + 1))
    return
  fi
  if cmp -s "$tmp/$label/teamwright-agent.yml" "$tmp/ok-contour-tail/teamwright-agent.yml"; then
    echo "FAIL $label: the mutation of the tail did not apply (fix the test or the copy)" >&2
    failed=$((failed + 1))
    return
  fi
  dcheck "$label" "$tmp/$label" "$extra"
}
if ! cu_need "ok-contour-tail"; then
  mk_ct ok-contour-tail
  run "ok-contour with the owned tail $cu (the guard's R9 per name)" 0 'ok:' "$tmp/ok-contour-tail"
  expect "ok-contour-tail: exactly two upload-artifact tokens in the dir (the installer upload and the tail)" test "$(tok_count "$tmp/ok-contour-tail")" = 2
fi
# T-215 R4: vars.TEAMWRIGHT_CONTOUR_PAUSE next to vars.TEAMWRIGHT_AUTH is accepted in the two contour files.
# mk_pause <name> <file> <after>: $tmp/<name> = ok-contour-tail with the variable's line inserted in <file>, after the
# line number <after> or (T-249: the ci-read job shifts the agent file's line numbers) after every line starting with the text <after>.
mk_pause() {
  local d="$tmp/$1" addr="$3"
  [[ "$3" =~ ^[0-9]+$ ]] || addr="/^$3/"
  mkdir -p "$d" && cp -p "$tmp/ok-contour-tail"/* "$d/" || return 1
  sed -i "${addr}a\\          TEAMWRIGHT_CONTOUR_PAUSE: \${{ vars.TEAMWRIGHT_CONTOUR_PAUSE }}" "$d/$2"
  grep -q -F 'vars.TEAMWRIGHT_CONTOUR_PAUSE }}' "$d/$2"
}
# T-292: secrets.ZAI_API_KEY in teamwright-agent.yml passes (R4 owns two secrets there); red until R4 allows it.
mk_zai() { # <name>: ok-contour-tail with the secret's line after the OAuth line of the agent file
  local d="$tmp/$1"
  mkdir -p "$d" && cp -p "$tmp/ok-contour-tail"/* "$d/" || return 1
  sed -i '/^          CLAUDE_CODE_OAUTH_TOKEN: /a\          ZAI_API_KEY: ${{ secrets.ZAI_API_KEY }}' "$d/teamwright-agent.yml"
  grep -q -F 'secrets.ZAI_API_KEY }}' "$d/teamwright-agent.yml"
}
if ! cu_need "ok-contour-zai"; then
  if mk_zai ok-contour-zai-agent; then
    run "T-292: secrets.ZAI_API_KEY in teamwright-agent.yml passes (R4 owns two secrets there)" 0 'ok:' "$tmp/ok-contour-zai-agent"
  else
    echo "FAIL ok-contour-zai-agent: cannot build the dir (fix the test)" >&2
    failed=$((failed + 1))
  fi
fi
if ! cu_need "ok-contour-pause"; then
  if mk_pause ok-contour-pause-agent teamwright-agent.yml "          TEAMWRIGHT_AUTH: "; then
    run "contour: vars.TEAMWRIGHT_CONTOUR_PAUSE in teamwright-agent.yml passes (R4 owns two variables)" 0 'ok:' "$tmp/ok-contour-pause-agent"
  else
    echo "FAIL ok-contour-pause-agent: cannot build the dir (fix the test)" >&2
    failed=$((failed + 1))
  fi
  if mk_pause ok-contour-pause-next teamwright-next.yml 50; then
    run "contour: vars.TEAMWRIGHT_CONTOUR_PAUSE in teamwright-next.yml passes (R4 owns two variables)" 0 'ok:' "$tmp/ok-contour-pause-next"
  else
    echo "FAIL ok-contour-pause-next: cannot build the dir (fix the test)" >&2
    failed=$((failed + 1))
  fi
fi
vct tail-missing "" f_none
vct no-always "" f_no_always
vct if-no-always "" f_up_no_always
vct retention-90 "" f_ret90
vct include-hidden-files "" f_hidden
vct path-home "" f_path_home
vct scan-removed "" f_no_scan
vct scan-step-removed "" f_drop_scan
vct key-appended "" f_key_appended
vct step-appended "" f_step_appended
vct token-in-comment-first "" f_comment_first
vct tail-twice "" f_twice
vct tail-outside-agent-job "" f_outside_job
# The tail in a job other than agent: (the up-walk from the copy's first line meets '  stage:').
if ! cu_need "v-contour-upload-job-renamed"; then
  mk_ct v-contour-upload-job-renamed && sed -i 's/^  agent:$/  stage:/' "$tmp/v-contour-upload-job-renamed/teamwright-agent.yml"
  if cmp -s "$tmp/v-contour-upload-job-renamed/teamwright-agent.yml" "$tmp/ok-contour-tail/teamwright-agent.yml"; then
    echo "FAIL v-contour-upload-job-renamed: the mutation did not apply (no '  agent:' line)" >&2
    failed=$((failed + 1))
  else
    dcheck v-contour-upload-job-renamed "$tmp/v-contour-upload-job-renamed"
  fi
fi
# Only the exact name carries the tail: it in teamwright-next.yml, with none in the agent file, is refused
# (R4 also lists the secret there, which the guard may report beside R9).
if ! cu_need "v-contour-upload-in-next-only"; then
  d="$tmp/v-contour-upload-in-next-only"
  mk_ct v-contour-upload-in-next-only f_none && cu_tail >> "$d/teamwright-next.yml"
  dcheck v-contour-upload-in-next-only "$d" "R4"
fi
# The owned tail correctly in teamwright-agent.yml, and a further upload-artifact token (a secret-free step,
# or a comment) in teamwright-next.yml: the token is counted there too, so R9 fires on that file's line
# (M6, validation r1: `else if (n > 0 && ck != 2)` left it uncounted and the agent file's own miss hid it).
for v in step comment; do
  if ! cu_need "v-contour-upload-in-next-$v-with-tail"; then
    l="v-contour-upload-in-next-$v-with-tail"
    d="$tmp/$l"
    mk_ct "$l"
    if [ "$v" = step ]; then
      printf '%s\n' '      - uses: actions/upload-artifact@v4' '        with:' '          path: /etc' >> "$d/teamwright-next.yml"
    else
      printf '%s\n' '      # an upload-artifact step' >> "$d/teamwright-next.yml"
    fi
    dcheck "$l" "$d"
    expect "$l: R9 is listed at a line of teamwright-next.yml" \
      bash -c 'out="$("$1" "$2" 2>&1)"; grep -q -E "teamwright-next\.yml:[0-9]+: R9: " <<<"$out"' _ "$guard" "$d"
  fi
done
# The installer upload of ci.yml is still required: the tail alone is one token, not two.
if ! cu_need "v-contour-upload-installer-upload-missing"; then
  d="$tmp/v-contour-upload-installer-upload-missing"
  mk_ct v-contour-upload-installer-upload-missing
  awk -v up="$upl" 'BEGIN { while ((getline l < up) > 0) U[++n] = l } { L[++m] = $0 }
    END { for (i = 1; i <= m; i++) { ok = 1; for (k = 1; k <= n; k++) if (L[i + k - 1] != U[k]) { ok = 0; break } if (ok) { s = i; break } }
          for (i = 1; i <= m; i++) if (!s || i < s || i > s + n - 2) print L[i] }' "$d/ci.yml" > "$d/ci.yml.new" && mv "$d/ci.yml.new" "$d/ci.yml"
  if cmp -s "$d/ci.yml" "$fx/ok-contour/ci.yml"; then
    echo "FAIL v-contour-upload-installer-upload-missing: the installer upload block was not found in ok-contour/ci.yml (fix the test)" >&2
    failed=$((failed + 1))
  else
    dcheck v-contour-upload-installer-upload-missing "$d"
  fi
fi

# ---- (b) pins of the owned copy and of the real files (c) -----------------------------------------
cu_expect "$cu starts with the step line '$cu_step'" test "$(head -n 1 "$cu")" = "$cu_step"
# T-230: the copy holds the chain and keep steps too (their if: name steps.claude, the keep step names RUNS_DIR), so
# the checks of the staging and upload steps read only the copy from the staging step to the end.
cu_expect "$cu: the scan step runs under if: always() (in the staging step itself)" \
  bash -c 'p="$(awk -v t="$2" "\$0 == t { s = 1; next } s && /^      - / { exit } s { print }" "$1")"; [ -n "$p" ] && grep -q -x -F "        if: always()" <<<"$p"' _ "$cu" "$cu_stage"
cu_expect "$cu: the owned upload action line occurs once and no other line names upload-artifact" \
  bash -c '[ "$(grep -c -x -F "      - uses: actions/upload-artifact@v4" "$1")" = 1 ] && [ "$(grep -i -o -F upload-artifact "$1" | wc -l | tr -d " ")" = 1 ]' _ "$cu"
cu_expect "$cu: the upload runs whenever the staging step passed (if: always() && steps.staged.outcome == 'success')" \
  bash -c 'grep -q -x -F "        id: staged" "$1" && grep -q -x -F "        if: always() && steps.staged.outcome == '"'"'success'"'"'" "$1"' _ "$cu"
# Acceptance 1: success or failure of The stage (id claude) -> the upload still runs; no condition names it.
cu_expect "$cu: no condition names steps.claude (a failed stage still uploads)" \
  bash -c '! grep -q -F "steps.claude" <<<"$(awk -v t="$2" "\$0 == t { s = 1 } s { print }" "$1")"' _ "$cu" "$cu_stage"
cu_expect "$cu: retention-days: 3 and if-no-files-found: error, no include-hidden-files, no overwrite" \
  bash -c 'grep -q -x -F "          retention-days: 3" "$1" && grep -q -x -F "          if-no-files-found: error" "$1" && ! grep -q -i -E "include-hidden-files|overwrite" "$1"' _ "$cu"
cu_expect "$cu: the artifact path is the staging dir session-upload, not a path under HOME" \
  bash -c 'l="$(grep -E "^          path:" "$1")"; [ "$(grep -c -E "^          path:" "$1")" = 1 ] && [[ "$l" == *session-upload* ]] && ! grep -q -E "\.claude|HOME" <<<"$l"' _ "$cu"
cu_expect "$cu: the artifact is named after the task, the run and the attempt" \
  bash -c 'l="$(grep -E "^          name:" "$1")"; [[ "$l" == *teamwright-agent-* && "$l" == *github.run_id* && "$l" == *github.run_attempt* && ( "$l" == *task_id* || "$l" == *TASK_ID* ) ]]' _ "$cu"
cu_expect "$cu: the scan step env holds the OAuth secret and the job token (the values pass 1 matches)" \
  bash -c 'grep -q -F "\${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}" "$1" && grep -q -F "\${{ github.token }}" "$1"' _ "$cu"
cu_expect "$cu: the four format patterns are written in the step text (decision 266)" \
  bash -c 'for p in "-----BEGIN [A-Z0-9 ]*PRIVATE KEY( BLOCK)?-----" "gh[pousr]_[A-Za-z0-9]{36,}" "github_pat_[A-Za-z0-9_]{20,}" "sk-ant-[A-Za-z0-9_-]{20,}"; do grep -q -F -e "$p" "$1" || exit 1; done' _ "$cu"
cu_expect "$cu: no set -x (a trace would print the values) and no RUNS_DIR" bash -c '! grep -q -E "set -[a-z]*x|RUNS_DIR" <<<"$(awk -v t="$2" "\$0 == t { s = 1 } s { print }" "$1")"' _ "$cu" "$cu_stage"
cu_expect "real agent: from the line '$cu_step' to the end of the file it is $cu, byte for byte" \
  bash -c 'cmp -s <(awk -v t="$3" "\$0 == t { s = 1 } s { print }" "$1") "$2"' _ "$ag" "$cu" "$cu_step"
expect "real agent: the token upload-artifact occurs once (the tail), the installer upload stays in ci.yml" \
  test "$(grep -i -o -F upload-artifact "$ag" | wc -l | tr -d ' ')" = 1
# Decision #267 ("keep both"): RUNS_DIR and the step 'Keep the session for analysis' stay, the runner host's copy,
# before the owned tail; the step no longer exits 0 silently (a missing RUNS_DIR or a failed copy is a ::warning).
kp_title='Keep the session for analysis'
kp_line="      - name: $kp_title"
kp_text() { ag_step "$kp_title"; }
# kp_body: the run: body of the keep step (10 spaces of indent stripped).
kp_body() { awk '/^        run: \|[-+]?$/ { r = 1; next } r { if ($0 ~ /^          /) print substr($0, 11); else if ($0 ~ /^ *$/) print ""; else exit }' <<<"$(kp_text)"; }
expect "real agent: the job env holds RUNS_DIR: /srv/gha-voicen-runs (mounted into the runner container, #267)" \
  grep -q -x -F "      RUNS_DIR: /srv/gha-voicen-runs" "$ag"
expect "real agent: the step '$kp_title' exists once, under if: always()" \
  bash -c '[ "$(grep -c -x -F "$2" "$1")" = 1 ] && grep -q -x -F "        if: always()" <<<"$3"' _ "$ag" "$kp_line" "$(kp_text)"
expect "real agent: '$kp_title' comes after 'Did the stage commit?' and before the staging step ('${cu_stage#      - name: }'; T-230: it is inside the owned tail)" \
  bash -c 'c="$(grep -n -m 1 -x -F "      - name: Did the stage commit?" "$1" | cut -d: -f1)"; k="$(grep -n -m 1 -x -F "$2" "$1" | cut -d: -f1)"; t="$(grep -n -m 1 -x -F "$3" "$1" | cut -d: -f1)"; [ -n "$c" ] && [ -n "$k" ] && [ -n "$t" ] && [ "$c" -lt "$k" ] && [ "$k" -lt "$t" ]' _ "$ag" "$kp_line" "$cu_stage"
expect "real agent: '$kp_title' is documented as the runner host's copy (a comment in the step says so)" \
  bash -c 'grep -q -i -E "^ +#.*runner host" <<<"$1"' _ "$(kp_text)"
expect "real agent: '$kp_title' has a run: body that names RUNS_DIR" \
  bash -c '[ -n "$1" ] && grep -q -F "RUNS_DIR" <<<"$1"' _ "$(kp_body)"
expect "real agent: '$kp_title' has no silent exit 0 ('|| exit 0', no last line exit 0) and no '|| true' on a copy" \
  bash -c '[ -n "$1" ] && ! grep -q -E "\|\| *(exit 0|true|:)( |$|;)" <<<"$1" && [ "$(grep -v -E "^ *(#.*)?$" <<<"$1" | tail -n 1 | sed "s/^ *//")" != "exit 0" ]' _ "$(kp_body)"
expect "real agent: '$kp_title': no copy hides its error (no 2>/dev/null, no &>/dev/null on a cp, mkdir or git line)" \
  bash -c '[ -n "$1" ] && ! grep -q -E "2> */dev/null|&> */dev/null|>& */dev/null" <<<"$(grep -E "(^|[^a-z])(cp|mkdir|git|mv|rsync|tar) " <<<"$1")"' _ "$(kp_body)"
expect "real agent: '$kp_title' emits a ::warning (what was not kept)" \
  bash -c 'grep -q -F "::warning" <<<"$1"' _ "$(kp_body)"
expect "real agent: '$kp_title' holds no token (no github.token, GH_TOKEN, GITHUB_TOKEN, secrets.)" \
  bash -c '! grep -q -E "github\.token|GH_TOKEN|GITHUB_TOKEN|secrets\." <<<"$1"' _ "$(kp_text)"
expect "real agent: the tail steps come after 'Did the stage commit?' (the job token appears only there)" \
  bash -c 'c="$(grep -n -m 1 -x -F "      - name: Did the stage commit?" "$1" | cut -d: -f1)"; s="$(grep -n -m 1 -x -F "$2" "$1" | cut -d: -f1)"; [ -n "$c" ] && [ -n "$s" ] && [ "$s" -gt "$c" ]' _ "$ag" "$cu_step"

# ---- T-236 (rca, recurrence of T-217 T-171 T-165 T-130 T-145): the contour's owned push fragment -------------
# contour: a timed-out stage still pushes its commits and keeps its uncommitted diff. The post-session steps of
# teamwright-agent.yml, from 'Did the stage commit?' through the line before 'Chain: the next stage' (the count,
# the push and the uncommitted-patch step), are a byte-identical copy of scripts/ci/contour-push.yml, and no
# condition of them names steps.claude: a stage that ends by timeout, failure or cancel still pushes task/<ID>
# and keeps its dirty tree as $OUT/uncommitted.patch. wip/<ID> stays behind the session outcome, inside the step.
cpf=scripts/ci/contour-push.yml
cpf_first='      - name: Did the stage commit?'
cpf_next='      - name: "Chain: the next stage"'
cp_expect() { # <label> <expect args...>
  local l="$1"
  shift
  if [ ! -f "$cpf" ]; then
    echo "FAIL $l: missing $cpf (the owned copy of the contour's count, push and uncommitted-patch steps; the developer creates it)" >&2
    failed=$((failed + 1))
  else
    expect "$l" "$@"
  fi
}
# cp_steps <file>: the steps of a fragment, one per block, separated by a line holding only "@@@@".
cp_steps() { awk '/^      - name: / && n++ { print "@@@@" } { print }' "$1"; }
# cp_step_of <file> <fixed text>: the one step block of the file that holds the text.
cp_step_of() { cp_steps "$1" | awk -v t="$2" 'BEGIN { RS = "@@@@\n" } index($0, t) { printf "%s", $0 }'; }
cp_ag_range() { awk -v a="$cpf_first" -v b="$cpf_next" '$0 == a { s = 1 } $0 == b { s = 0 } s { print }' "$ag"; }

cp_expect "$cpf starts with the step line '$cpf_first'" test "$(head -n 1 "$cpf")" = "$cpf_first"
cp_expect "$cpf ends before the chain step: it does not hold '$cpf_next'" bash -c '! grep -q -x -F "$2" "$1"' _ "$cpf" "$cpf_next"
cp_expect "real agent: from the line '$cpf_first' to the line before '$cpf_next' it is $cpf, byte for byte" \
  bash -c 'cmp -s <(awk -v a="$3" -v b="$4" "\$0 == a { s = 1 } \$0 == b { s = 0 } s { print }" "$1") "$2"' _ "$ag" "$cpf" "$cpf_first" "$cpf_next"
cp_expect "real agent: the owned fragment is non-empty in the workflow (a deleted range does not pass)" test -n "$(cp_ag_range)"
cp_expect "$cpf: three steps (the count, the push, the uncommitted patch), each under an if: that starts with always()" \
  bash -c 'n="$(grep -c -E "^      - name: " "$1")"; i="$(grep -c -E "^        if: always\(\)( |$)" "$1")"; [ "$n" -ge 3 ] && [ "$n" = "$i" ]' _ "$cpf"
# The token: no if: line of the fragment names the session outcome (a timed-out stage is not 'success').
cp_expect "$cpf: no if: line names steps.claude (a timed-out or failed stage still counts, pushes and keeps)" \
  bash -c '! grep -q -F "steps.claude" <<<"$(grep -E "^ *if:" "$1")"' _ "$cpf"
cp_expect "$cpf: the count step counts BEFORE..HEAD and the push step runs only when the count is not 0" \
  bash -c 'grep -q -F "git rev-list --count \"\$BEFORE..HEAD\"" "$1" && grep -q -x -F "        if: always() && steps.commits.outputs.count != '"'"'0'"'"'" "$1"' _ "$cpf"
# wip/<ID> stays behind the session outcome: the outcome reaches the push step through an env var, and the
# wip push sits in an if whose condition holds both the implement stage and that variable.
cp_expect "$cpf: the session outcome reaches the push step as an env value (steps.claude.outcome on an env: line only)" \
  bash -c '[ "$(grep -c -F "steps.claude" "$1")" = 1 ] && grep -q -E "^ +[A-Z_]*OUTCOME: \\$\{\{ steps\.claude\.outcome \}\}$" "$1"' _ "$cpf"
cp_expect "$cpf: the wip/<ID> push is inside an if on the stage implement and the session outcome being success" \
  bash -c 'v="$(grep -E "^ +[A-Z_]*OUTCOME: \\$\{\{ steps\.claude\.outcome \}\}$" "$1" | sed -E "s/^ +([A-Z_]*OUTCOME):.*/\1/")"; [ -n "$v" ] || exit 1
    awk -v v="$v" "/^ *if \\[.*then\$/ { c = \$0 } /refs\\/heads\\/wip\\// { if (c ~ /implement/ && c ~ v && c ~ /success/) ok = 1; else bad = 1 } END { exit !(ok && !bad) }" "$1"' _ "$cpf"
cp_expect "$cpf: the push of task/<ID> is not inside any if on the session outcome (it runs on every ending)" \
  bash -c 'v="$(grep -E "^ +[A-Z_]*OUTCOME: " "$1" | sed -E "s/^ +([A-Z_]*OUTCOME):.*/\1/")"; [ -n "$v" ] || exit 1
    awk -v v="$v" "/^ *if .*; then\$/ { d++; o[d] = (index(\$0, v) > 0) } /^ *fi\$/ { o[d] = 0; d-- } /refs\\/heads\\/task\\// && /push/ { f = 1; for (i = 1; i <= d; i++) if (o[i]) f = 2 } END { exit f != 1 }" "$1"' _ "$cpf"
cp_expect "$cpf: the pause and the pre-push hooks still apply (TEAMWRIGHT_CONTOUR_PAUSE exit, hooks of the dispatched commit HOOKS_FROM, one-shot token header)" \
  bash -c 'grep -q -F "TEAMWRIGHT_CONTOUR_PAUSE" "$1" && grep -q -F "core.hooksPath=\"\$hooks/scripts/hooks\"" "$1" && grep -q -F "GIT_CONFIG_KEY_0=http.https://github.com/.extraheader" "$1" && grep -q -F "git archive \"\$HOOKS_FROM\" scripts/hooks" "$1"' _ "$cpf"
# The uncommitted-patch step: in the fragment, a temp index, never the session's index, no push, no token.
cp_patch() { cp_step_of "$cpf" 'uncommitted.patch'; }
cp_expect "$cpf: one step writes uncommitted.patch into \$OUT, with a temp index (GIT_INDEX_FILE), git add -A and git diff --cached --binary HEAD" \
  bash -c '[ "$(grep -c -F "uncommitted.patch" "$1")" -ge 1 ] && p="$2" && grep -q -F "GIT_INDEX_FILE" <<<"$p" && grep -q -F "git add -A" <<<"$p" && grep -q -F "git diff --cached --binary HEAD" <<<"$p" && grep -q -F "\$OUT" <<<"$p"' _ "$cpf" "$(cp_patch)"
cp_expect "$cpf: the patch step holds no push, no token and no network (git push, PUSH_TOKEN, github.token, secrets., gh )" \
  bash -c 'p="$1"; [ -n "$p" ] && ! grep -q -E "git .*push|PUSH_TOKEN|github\.token|GH_TOKEN|secrets\.|(^|[^a-z])gh |curl|git fetch" <<<"$p"' _ "$(cp_patch)"
cp_expect "$cpf: the patch step has no silent failure ('|| true', '2>/dev/null' on git, a final exit 0)" \
  bash -c 'p="$1"; [ -n "$p" ] && ! grep -q -E "\|\| *(true|:|exit 0)|2> */dev/null|&> */dev/null" <<<"$(grep -E "(^|[^a-z])git " <<<"$p")" && [ "$(grep -v -E "^ *(#.*)?$" <<<"$p" | tail -n 1 | sed "s/^ *//")" != "exit 0" ]' _ "$(cp_patch)"
# Order in the real file: the patch step comes after the push step and before the keep step and the owned tail.
cp_expect "real agent: the uncommitted-patch step comes before '${cu_step#      - name: }' (and so before the scan that covers \$OUT)" \
  bash -c 'p="$(grep -n -m 1 -F "git diff --cached --binary HEAD" "$1" | cut -d: -f1)"; t="$(grep -n -m 1 -x -F "$2" "$1" | cut -d: -f1)"; k="$(grep -n -m 1 -x -F "      - name: Keep the session for analysis" "$1" | cut -d: -f1)"; [ -n "$p" ] && [ -n "$t" ] && [ -n "$k" ] && [ "$p" -lt "$t" ] && [ "$p" -lt "$k" ]' _ "$ag" "$cu_step"
cp_expect "the patch goes to \$OUT/uncommitted.patch, the dir the staging step of $cu reads (\$OUT is named there)" \
  bash -c 'grep -q -F "\$OUT/uncommitted.patch" "$1" && grep -q -F "OUT" "$2"' _ "$cpf" "$cu"
cp_expect "real agent: 'Chain: the next stage' stays under if: always() && steps.claude.outcome == 'success' (a timed-out stage does not chain)" \
  bash -c 'ag_s="$(awk -v t="      - name: \"Chain: the next stage\"" "\$0 == t { s = 1; print; next } s && /^      - / { exit } s { print }" "$1")"; grep -q -x -F "        if: always() && steps.claude.outcome == '"'"'success'"'"'" <<<"$ag_s"' _ "$ag"
expect "real agent: 'Chain: the stage failed' says what was kept (task/<ID> commits and uncommitted.patch)" \
  bash -c 's="$(awk -v t="      - name: \"Chain: the stage failed\"" "\$0 == t { s = 1; print; next } s && /^      - / { exit } s { print }" "$1")"; grep -q -F "uncommitted" <<<"$s" && grep -q -F "task/" <<<"$s" && grep -q -F "COMMITS" <<<"$s" && grep -q -F "PUSHED" <<<"$s"' _ "$ag"

# ---- behaviour of the patch step: its run: body executed in a throwaway repository ------------------------
# cp_run <name> <setup cmd(s) in the repo> [<out mode>] -> $tmp/<name>/{repo,out,log}; sets cp_rc. Out modes (T-295, the
# fixture must have the contour's shapes): abs (default: $OUT absolute, outside the repo), rel-open (OUT=.teamwright-agent
# with a session file in it, no ignore rule), rel-ign (the same, and the literal line '.teamwright-agent/' in
# .git/info/exclude, as the agent job's step 'Task branch, git hooks, the kit' appends it, plus an ignored target/x
# the patch must not hold). The body runs under env -i with its own list (F-046): nothing of the caller leaks in.
# $tmp/<name>/outdir holds the directory the patch is expected in.
cp_run() {
  local d="$tmp/$1" body mode="${3:-abs}"
  mkdir -p "$d/out" && rm -rf "$d/repo" && git init -q "$d/repo" 2>/dev/null || return 1
  body="$(awk '/^        run: \|[-+]?$/ { r = 1; next } r { if ($0 ~ /^          /) print substr($0, 11); else if ($0 ~ /^ *$/) print ""; else exit }' <<<"$(cp_patch)")"
  printf '%s\n' "$body" > "$d/step.sh"
  case "$mode" in
    abs) printf '%s\n' "$d/out" > "$d/outdir" ;;
    *) printf '%s\n' "$d/repo/.teamwright-agent" > "$d/outdir" ;;
  esac
  (
    cd "$d/repo" || exit 99
    git config user.email t@example.com && git config user.name t
    git config commit.gpgsign false
    printf 'one\n' > tracked.txt && printf 'two\n' > gone.txt && git add -A && git commit -q -m base
    case "$mode" in
      rel-open | rel-ign)
        mkdir -p .teamwright-agent && printf 'session\n' > .teamwright-agent/session.jsonl
        ;;
    esac
    if [ "$mode" = rel-ign ]; then
      echo ".teamwright-agent/" >> .git/info/exclude
      echo "target/" >> .git/info/exclude
      mkdir -p target && printf 'artifact\n' > target/x
    fi
    eval "$2"
    git status --porcelain > "$d/status.pre" 2>/dev/null
    mkdir -p "$d/rt"
    if [ "$mode" = abs ]; then out_env="$d/out"; else out_env=".teamwright-agent"; fi
    env -i PATH="$PATH" HOME="$d/rt" OUT="$out_env" RUNNER_TEMP="$d/rt" GITHUB_WORKSPACE="$d/repo" bash -e "$d/step.sh" > "$d/log" 2>&1
    rc=$?
    git status --porcelain > "$d/status.post" 2>/dev/null
    exit "$rc"
  )
  cp_rc=$?
}
cp_applies() { # <name>: the patch applies to the base tree in a fresh clone and reproduces the dirty tree
  local d="$tmp/$1" r="$tmp/$1/replay" o
  o="$(cat "$d/outdir")"
  rm -rf "$r" && git clone -q "$d/repo" "$r" 2>/dev/null || return 1
  (cd "$r" && git apply --binary "$o/uncommitted.patch" && cmp -s tracked.txt "$d/repo/tracked.txt" && [ ! -e gone.txt ] \
    && cmp -s new.txt "$d/repo/new.txt" && cmp -s blob.bin "$d/repo/blob.bin")
}
if [ ! -f "$cpf" ] || [ -z "$(cp_patch)" ]; then
  echo "FAIL contour patch step: no uncommitted-patch step in $cpf (the developer creates it)" >&2
  failed=$((failed + 3))
else
  cp_run cp-dirty 'printf "edited\n" >> tracked.txt; git rm -q gone.txt; printf "fresh\n" > new.txt; head -c 64 /dev/urandom > blob.bin; git add new.txt'
  if [ "$cp_rc" = 0 ] && [ -s "$tmp/cp-dirty/out/uncommitted.patch" ] && cp_applies cp-dirty; then
    echo "ok   patch step, dirty tree (staged, modified, deleted, untracked, binary): uncommitted.patch replays on the base commit"
    passed=$((passed + 1))
  else
    echo "FAIL patch step, dirty tree: exit $cp_rc, uncommitted.patch missing, empty or not a replay of the tree" >&2
    sed 's/^/       | /' "$tmp/cp-dirty/log" >&2 2>/dev/null
    failed=$((failed + 1))
  fi
  if [ -s "$tmp/cp-dirty/status.pre" ] && cmp -s "$tmp/cp-dirty/status.pre" "$tmp/cp-dirty/status.post" && grep -q -F '?? blob.bin' "$tmp/cp-dirty/status.post"; then
    echo "ok   patch step leaves the session's own index alone (git status before and after the step is identical, blob.bin still untracked)"
    passed=$((passed + 1))
  else
    echo "FAIL patch step changed the session's index (temp index not used)" >&2
    failed=$((failed + 1))
  fi
  cp_run cp-clean 'true'
  if [ "$cp_rc" = 0 ] && [ ! -s "$tmp/cp-clean/out/uncommitted.patch" ]; then
    echo "ok   patch step, a clean tree: exit 0, no non-empty uncommitted.patch"
    passed=$((passed + 1))
  else
    echo "FAIL patch step, clean tree: exit $cp_rc, or a non-empty uncommitted.patch for nothing" >&2
    failed=$((failed + 1))
  fi
  # T-295: the contour's real shapes. OUT=.teamwright-agent is relative; the agent job ignores it through
  # .git/info/exclude, so a pathspec that names it makes git add exit 1 (the step kept nothing since T-236).
  cp_dirty_setup='printf "edited\n" >> tracked.txt; git rm -q gone.txt; printf "fresh\n" > new.txt; head -c 64 /dev/urandom > blob.bin; git add new.txt'
  for cp_m in rel-ign rel-open; do
    case "$cp_m" in
      rel-ign) cp_what='relative $OUT ignored as the contour does it' ;;
      *) cp_what='relative $OUT, not ignored' ;;
    esac
    cp_run "cp-dirty-$cp_m" "$cp_dirty_setup" "$cp_m"
    cp_o="$(cat "$tmp/cp-dirty-$cp_m/outdir")"
    if [ "$cp_rc" = 0 ] && [ -s "$cp_o/uncommitted.patch" ] && cp_applies "cp-dirty-$cp_m" \
      && ! grep -q -F 'diff --git a/.teamwright-agent/' "$cp_o/uncommitted.patch" \
      && ! grep -q -F 'target/x' "$cp_o/uncommitted.patch" \
      && ! grep -q -F 'session.jsonl' "$cp_o/uncommitted.patch"; then
      echo "ok   patch step, dirty tree, $cp_what: exit 0, uncommitted.patch replays, no \$OUT and no ignored path in it"
      passed=$((passed + 1))
    else
      echo "FAIL patch step, dirty tree, $cp_what: exit $cp_rc, patch missing, empty, not a replay, or it holds \$OUT or an ignored path" >&2
      sed 's/^/       | /' "$tmp/cp-dirty-$cp_m/log" >&2 2>/dev/null
      failed=$((failed + 1))
    fi
    cp_run "cp-clean-$cp_m" 'true' "$cp_m"
    cp_o="$(cat "$tmp/cp-clean-$cp_m/outdir")"
    if [ "$cp_rc" = 0 ] && [ ! -e "$cp_o/uncommitted.patch" ] && grep -q -F 'The tree is clean' "$tmp/cp-clean-$cp_m/log" \
      && ! grep -q -F '::warning' "$tmp/cp-clean-$cp_m/log"; then
      echo "ok   patch step, clean tree, $cp_what: exit 0, no patch, the 'clean' line"
      passed=$((passed + 1))
    else
      echo "FAIL patch step, clean tree, $cp_what: exit $cp_rc, a patch for nothing, no 'clean' line, or a ::warning" >&2
      sed 's/^/       | /' "$tmp/cp-clean-$cp_m/log" >&2 2>/dev/null
      failed=$((failed + 1))
    fi
  done
  # failure branch: git cannot read the tree (HEAD is broken): the step must say so (non-zero exit or ::warning), and
  # no patch that looks complete is left behind.
  cp_run cp-broken 'printf "edited\n" >> tracked.txt; rm -f .git/HEAD'
  if { [ "$cp_rc" != 0 ] || grep -q -F '::warning' "$tmp/cp-broken/log"; } && [ ! -s "$tmp/cp-broken/out/uncommitted.patch" ]; then
    echo "ok   patch step, git failing (broken HEAD): not silent (exit $cp_rc or ::warning), no patch kept as if complete"
    passed=$((passed + 1))
  else
    echo "FAIL patch step, git failing: exit $cp_rc, no ::warning, or an empty/partial uncommitted.patch kept" >&2
    sed 's/^/       | /' "$tmp/cp-broken/log" >&2
    failed=$((failed + 1))
  fi
  # T-295 failure branch at the add call (HEAD is fine, only git add fails: core.safecrlf=true with a file that has mixed
  # line endings, exit 128): the step must still say so and keep no patch, whatever it does with the exit code of git add.
  cp_run cp-addfail 'git config core.autocrlf true; git config core.safecrlf true; printf "a\r\nb\n" > mixed.txt; printf "edited\n" >> tracked.txt'
  if { [ "$cp_rc" != 0 ] || grep -q -F '::warning' "$tmp/cp-addfail/log"; } && [ ! -s "$tmp/cp-addfail/out/uncommitted.patch" ]; then
    echo "ok   patch step, git add failing (HEAD fine): not silent (exit $cp_rc or ::warning), no partial patch kept as complete"
    passed=$((passed + 1))
  else
    echo "FAIL patch step, git add failing: exit $cp_rc, no ::warning, or a partial uncommitted.patch kept as complete" >&2
    sed 's/^/       | /' "$tmp/cp-addfail/log" >&2
    failed=$((failed + 1))
  fi
  # T-295 failure branch at the diff call (HEAD and git add fine, only git diff fails: diff.external names a failing program):
  # not silent, and no empty or partial patch kept as complete.
  cp_run cp-difffail 'git config diff.external false; printf "edited\n" >> tracked.txt'
  if { [ "$cp_rc" != 0 ] || grep -q -F '::warning' "$tmp/cp-difffail/log"; } && [ ! -s "$tmp/cp-difffail/out/uncommitted.patch" ]; then
    echo "ok   patch step, git diff failing (HEAD and add fine): not silent (exit $cp_rc or ::warning), no patch kept as complete"
    passed=$((passed + 1))
  else
    echo "FAIL patch step, git diff failing: exit $cp_rc, no ::warning, or an uncommitted.patch kept as complete" >&2
    sed 's/^/       | /' "$tmp/cp-difffail/log" >&2
    failed=$((failed + 1))
  fi
fi

# The guard (R9) holds the fragment as it holds contour-upload.yml: a changed range in the workflow is refused,
# an owned copy that is missing is "cannot run" (exit 3), not a bash error.
cpg() { # <name>: $tmp/<name> = the real workflows dir
  mkdir -p "$tmp/$1" && cp -p "$real"/* "$tmp/$1/"
}
if cpg g-cp-push-gate-restored && [ -f "$cpf" ]; then
  sed -i "s/^        if: always() \&\& steps.commits.outputs.count != '0'\$/        if: always() \&\& steps.claude.outcome == 'success' \&\& steps.commits.outputs.count != '0'/" "$tmp/g-cp-push-gate-restored/teamwright-agent.yml"
  if cmp -s "$tmp/g-cp-push-gate-restored/teamwright-agent.yml" "$ag"; then
    echo "FAIL g-cp-push-gate-restored: the mutation did not apply (no push-step if: line)" >&2
    failed=$((failed + 1))
  else
    run "real with steps.claude.outcome == 'success' back in the push step's if: [R9, owned fragment contour-push.yml]" 1 'R9.*contour-push' "$tmp/g-cp-push-gate-restored"
  fi
else
  echo "FAIL g-cp-push-gate-restored: missing $cpf (the developer creates it)" >&2
  failed=$((failed + 1))
fi

# ---- T-230: the token-holding steps after the session pin their own environment; the windows job is bounded ---
# Seam (analysis drift, T-236): the owned tail now starts at 'Chain: the next stage' (cu_step; the chain steps, the
# keep step and the staging step), the push step is in the owned fragment contour-push.yml (T-236). Pins are text
# of those two copies, held by R9 per name. A pin removed from either copy is a guard failure (R9), proven below
# with the real guard on a changed copy. first_cmd <step text>: the first command of a run: body (comments, blank
# lines, set and trap lines skipped).
first_cmd() { awk '/^        run: \|[-+]?$/ { r = 1; next } r && $0 !~ /^ *(#.*)?$/ && $0 !~ /^ *(set|trap) / { sub(/^ */, ""); print; exit }'; }
fixed_path='export PATH=/usr/local/bin:/usr/bin:/bin'
bash_env_re='^          BASH_ENV: (""|'"''"')$'
for pin_title in '"Chain: the next stage"' '"Chain: the stage failed"' 'Stage the session for upload'; do
  cu_expect "$cu: step $pin_title: BASH_ENV: '' in its env (no startup file named by the session runs in a token-holding step)" \
    bash -c 'grep -q -E "$3" <<<"$2"' _ "$cu" "$(step_of "$cu" "$pin_title")" "$bash_env_re"
  cu_expect "$cu: step $pin_title: the first command is '$fixed_path' (fixed PATH before any other command)" \
    bash -c '[[ "$(sed -E "s/ +$//" <<<"$2")" == "$3" ]]' _ "$cu" "$(step_of "$cu" "$pin_title" | first_cmd)" "$fixed_path"
done
for pin_title in '"Chain: the next stage"' '"Chain: the stage failed"'; do
  cu_expect "$cu: step $pin_title: GH_CONFIG_DIR is a fresh mktemp -d dir, set before the first gh call (no gh config of the session's \$HOME)" \
    bash -c 'b="$2"; c="$(grep -n -m 1 -E "GH_CONFIG_DIR=.*mktemp -d" <<<"$b" | cut -d: -f1)"; g="$(grep -n -m 1 -E "(^|[^A-Za-z_])gh (issue|workflow|run|api)" <<<"$b" | cut -d: -f1)"; [ -n "$c" ] && { [ -z "$g" ] || [ "$c" -lt "$g" ]; }' _ "$cu" "$(step_of "$cu" "$pin_title")"
done
# The push step (owned fragment contour-push.yml): no user or system git config, no user site, an empty template,
# and the hooks of the dispatched main commit, never those of the pre-session commit (the previous stage's head).
cp_push() { step_of "$cpf" "Push task/<ID>, and wip/<ID> after implement"; }
cp_expect "$cpf: push step env: GIT_CONFIG_GLOBAL is /dev/null" grep -q -x -F '          GIT_CONFIG_GLOBAL: /dev/null' "$cpf"
cp_expect "$cpf: push step env: GIT_CONFIG_NOSYSTEM is 1" grep -q -E '^          GIT_CONFIG_NOSYSTEM: ("1"|1|'"'1'"')$' "$cpf"
cp_expect "$cpf: push step env: PYTHONNOUSERSITE is set (pre-push runs python3)" grep -q -E '^          PYTHONNOUSERSITE: ("1"|1|'"'1'"')$' "$cpf"
cp_expect "$cpf: push step: git init uses an empty template (--template=)" \
  bash -c 'grep -q -E "git init .*--template=( |$)" <<<"$1"' _ "$(cp_push)"
cp_expect "$cpf: push step: the hooks come from HOOKS_FROM, an env value of \${{ github.sha }} (the dispatched main commit)" \
  bash -c 'grep -q -x -F "          HOOKS_FROM: \${{ github.sha }}" <<<"$1" && grep -q -F "git archive \"\$HOOKS_FROM\" scripts/hooks" <<<"$1" && grep -q -E "git fetch .*\"\\\$HOOKS_FROM\"" <<<"$1"' _ "$(cp_push)"
cp_expect "$cpf: push step: the hooks are not the pre-session commit's (no git archive of \$BEFORE) and github.sha is not in the run: body" \
  bash -c '! grep -q -F "git archive \"\$BEFORE\"" <<<"$1" && [ "$(grep -c -F "github.sha" <<<"$1")" = 1 ]' _ "$(cp_push)"
cp_expect "$cpf: push step: the session's own pre-push of BEFORE is no longer the hook source (the 'pre-session commit hooks' comment is gone)" \
  bash -c '! grep -q -i -E "hooks are the pre-session commit" <<<"$1"' _ "$(cp_push)"

# Guard: removing a pin from an owned copy is refused (R9). Each case changes one pin of the real copy and is
# red until the pin exists (the mutation then does not apply: a FAIL), and, once it exists, until R9 holds the copy.
mk_cpm() { # <name> <filter...>: base + the filtered push fragment + the unchanged tail
  local d="$tmp/$1"
  shift
  mkdir -p "$d" && cp -p "$fx/ok-contour"/* "$d/" || return 1
  agent_base "$fx/ok-contour/teamwright-agent.yml" > "$d/teamwright-agent.yml"
  "$@" < "$cpf" >> "$d/teamwright-agent.yml"
  cu_tail >> "$d/teamwright-agent.yml"
}
vcp() { # <name> <filter...>: the changed push fragment is refused by R9
  local label="v-contour-push-$1"
  shift
  if [ ! -f "$cpf" ] || [ ! -f "$cu" ]; then
    echo "FAIL $label: missing $cpf or $cu" >&2
    failed=$((failed + 1))
    return
  fi
  mk_cpm "$label" "$@"
  if cmp -s "$tmp/$label/teamwright-agent.yml" "$tmp/ok-contour-tail/teamwright-agent.yml"; then
    echo "FAIL $label: the mutation of the push fragment did not apply (the pin is not in $cpf yet)" >&2
    failed=$((failed + 1))
    return
  fi
  dcheck "$label" "$tmp/$label"
}
f_del() { grep -v -E "$1"; }
vcp git-config-global-removed f_del '^ +GIT_CONFIG_GLOBAL:'
vcp git-config-nosystem-removed f_del '^ +GIT_CONFIG_NOSYSTEM:'
vcp pythonnousersite-removed f_del '^ +PYTHONNOUSERSITE:'
vcp template-removed sed -E 's/ --template=( |$)/\1/'
vcp hooks-from-before f_del '^ +HOOKS_FROM:'
# T-230 I2 (adjacency): the two owned copies cover the range from 'Did the stage commit?' to the end with no gap.
# A step between the end of the push copy and the chain step (the tail's first line) passes each copy's own check
# (the fragment wants a next line starting '      - ', the tail is anchored at EOF), so R9 must refuse the pair.
# Red today (the guard accepts it, the case wants exit 1 and R9); once the adjacency check exists it is refused.
if [ -f "$cpf" ] && [ -f "$cu" ]; then
  mk_cpm v-contour-push-gap-before-tail cat
  printf '%s\n' '      - name: Gap between the owned copies' '        run: true' > "$tmp/gap-step.txt"
  {
    agent_base "$fx/ok-contour/teamwright-agent.yml"
    cat "$cpf" "$tmp/gap-step.txt"
    cu_tail
  } > "$tmp/v-contour-push-gap-before-tail/teamwright-agent.yml"
  dcheck v-contour-push-gap-before-tail "$tmp/v-contour-push-gap-before-tail"
else
  echo "FAIL v-contour-push-gap-before-tail: missing $cpf or $cu" >&2
  failed=$((failed + 1))
fi
# The tail: the same, per step (one pin of one step at a time; the other steps keep theirs).
f_del_in() { awk -v t="$1" -v re="$2" '/^      - / { s = ($0 == t) } s && $0 ~ re { next } { print }'; }
for st in "$cu_stage" "$cu_step" '      - name: "Chain: the stage failed"'; do
  tag="$(sed -E 's/^      - name: //; s/[^A-Za-z]+/-/g' <<<"$st")"
  vct "pin-bash-env-removed-$tag" "" f_del_in "$st" '^ +BASH_ENV:'
  vct "pin-path-removed-$tag" "" f_del_in "$st" '^ +export PATH=/usr/local/bin:/usr/bin:/bin'
done
for st in "$cu_step" '      - name: "Chain: the stage failed"'; do
  tag="$(sed -E 's/^      - name: //; s/[^A-Za-z]+/-/g' <<<"$st")"
  vct "pin-gh-config-dir-removed-$tag" "" f_del_in "$st" 'GH_CONFIG_DIR'
done
cu_expect "real agent: the chain steps, the keep step and the staging step are all inside the owned tail (from '${cu_step#      - name: }')" \
  bash -c 'for n in "$@"; do grep -q -x -F "      - name: $n" "$0" || exit 1; done' "$cu" '"Chain: the next stage"' '"Chain: the stage failed"' 'Keep the session for analysis' 'Stage the session for upload'

# ---- T-230 R15: the windows job head is an owned literal, with its bound ---------------------------------------
wh=scripts/ci/windows-head.yml
wh_first='  windows:'
wh_end='    steps:'
wh_expect() { # <label> <expect args...>
  local l="$1"
  shift
  if [ ! -f "$wh" ]; then
    echo "FAIL $l: missing $wh (the owned copy of the windows job head, from '$wh_first' to its first '$wh_end'; the developer creates it)" >&2
    failed=$((failed + 1))
  else
    expect "$l" "$@"
  fi
}
wh_range() { awk -v a="$wh_first" -v b="$wh_end" '$0 == a { s = 1 } s { print } s && $0 == b { exit }' "$1"; }
wh_expect "$wh starts with '$wh_first' and its last line is '$wh_end' (the only steps: line)" \
  bash -c '[ "$(head -n 1 "$1")" = "$2" ] && [ "$(tail -n 1 "$1")" = "$3" ] && [ "$(grep -c -x -F "$3" "$1")" = 1 ]' _ "$wh" "$wh_first" "$wh_end"
wh_expect "$wh holds the job-level bound '    timeout-minutes: 120' (4x the longest windows job seen in 40 green runs)" grep -q -x -F '    timeout-minutes: 120' "$wh"
wh_expect "real ci.yml: from '$wh_first' to its first '$wh_end' it is $wh, byte for byte (R15)" \
  bash -c 'cmp -s <(awk -v a="$3" -v b="$4" "\$0 == a { s = 1 } s { print } s && \$0 == b { exit }" "$1") "$2"' _ "$real/ci.yml" "$wh" "$wh_first" "$wh_end"
for c in ok-release ok-contour; do
  wh_expect "fixture $c/ci.yml: the windows head is the owned copy $wh (R15 holds on the ok fixtures)" \
    bash -c 'cmp -s <(awk -v a="$3" -v b="$4" "\$0 == a { s = 1 } s { print } s && \$0 == b { exit }" "$1") "$2"' _ "$fx/$c/ci.yml" "$wh" "$wh_first" "$wh_end"
done
# AC 1: every step that runs cargo test has its own timeout-minutes of at most 30 (a hang is bounded by the step).
cargo_bounded() { # <ci.yml>: at least two cargo test steps, each with its own timeout-minutes of 1 to 30
  awk '
    function chk(   m) {
      if (blk ~ /cargo test/) {
        n++
        if (match(blk, /\n        timeout-minutes: [0-9]+(\n|$)/)) {
          m = substr(blk, RSTART, RLENGTH); gsub(/[^0-9]/, "", m)
          if (m + 0 < 1 || m + 0 > 30) bad++
        } else bad++
      }
    }
    /^      - / { chk(); blk = "" }
    { blk = blk "\n" $0 }
    END { chk(); exit !(n >= 2 && bad == 0) }' "$1"
}
expect "real ci.yml: at least two cargo test steps, each with its own timeout-minutes of 1 to 30 (a hang turns the run red within the bound)" cargo_bounded "$real/ci.yml"
cpw() { # <name>: $tmp/<name> = the real workflows dir
  mkdir -p "$tmp/$1" && cp -p "$real"/* "$tmp/$1/"
}
r15() { # <name> <label> <awk body over the windows job (inwin)>: the mutated ci.yml is refused by R15
  if mutate "$1" "$3"; then
    run "$2 [R15]" 1 'ci\.yml:[0-9]+: R15' "$tmp/$1"
  fi
}
r15 win-bound-removed "real with the windows job's timeout-minutes removed" 'inwin && /^    timeout-minutes: / { next } { print }'
r15 win-bound-360 "real with the windows job's timeout-minutes raised to 360" 'inwin && /^    timeout-minutes: / { $0 = "    timeout-minutes: 360" } { print }'
r15 win-bound-comment "real with a comment added in the windows job head" 'inwin && /^    runs-on: / { print "    # head byte"; } { print }'
r15 win-job-renamed "real with the windows job renamed (no line '  windows:': R15)" '/^  windows:[ \t]*$/ { $0 = "  winbuild:" } { print }'
r15 win-job-twice "real with a second line '  windows:' (R15)" '/^jobs:$/ { print; print "  windows:"; print "    runs-on: x"; print "    steps: []"; next } { print }'

# ---- T-262 R15: on wip/** the windows job starts with the gate; the gate head, the gate-wip job and the windows head are owned literals ----
# Exactly one job runs make check on each ref: gate off wip/** (complementary if: literals), gate-wip on wip/**; both carry
# the same steps (an anchor on gate, an alias on gate-wip). windows keeps `needs: gate` and runs after a green gate, or after
# a gate that was skipped on a wip ref. GitHub-side behaviour (job states, start times) is verification, not this test.
gdh=scripts/ci/gate-head.yml
gwj=scripts/ci/gate-wip-job.yml
gdh_first='  gate:'
gdh_end='    steps: &gate_steps'
gwj_first='  gate-wip:'
gate_if="    if: \${{ !startsWith(github.ref, 'refs/heads/wip/') }}"
gwip_if="    if: \${{ startsWith(github.ref, 'refs/heads/wip/') }}"
win_if="    if: \${{ !cancelled() && (needs.gate.result == 'success' || (needs.gate.result == 'skipped' && startsWith(github.ref, 'refs/heads/wip/'))) }}"
# gd_range <ci.yml>: from '  gate:' to its first line starting '    steps:' (included).
gd_range() { awk '$0 == "  gate:" { s = 1 } s { print } s && /^    steps:/ { exit }' "$1"; }
# gw_range <ci.yml>: from '  gate-wip:' through the first line '  release:' after it (included), no byte trimmed. The
# range ends on an owned line, not on the shape of a line the test reads (T-298): a comment, a key or a job in between
# is part of the range. gw_owned <copy>: the owned copy as it is.
gw_range() { awk '$0 == "  gate-wip:" { s = 1 } s { print } s && $0 == "  release:" { exit }' "$1"; }
gw_owned() { cat "$1"; }
export -f gw_range gw_owned
t262_expect() { # <file> <label> <expect args...>: the owned copy must exist, else the case fails (the developer creates it)
  local f="$1" l="$2"
  shift 2
  if [ ! -f "$f" ]; then
    echo "FAIL $l: missing $f (an owned copy of ci.yml's job head, T-262; the developer creates it)" >&2
    failed=$((failed + 1))
  else
    expect "$l" "$@"
  fi
}
# The owned literals themselves.
t262_expect "$gdh" "$gdh starts with '$gdh_first' and ends with its only steps: line '$gdh_end'" \
  bash -c '[ "$(head -n 1 "$1")" = "$2" ] && [ "$(tail -n 1 "$1")" = "$3" ] && [ "$(grep -c "^    steps:" "$1")" = 1 ]' _ "$gdh" "$gdh_first" "$gdh_end"
t262_expect "$gdh" "$gdh holds the gate's if: (off wip/** only)" grep -q -x -F -- "$gate_if" "$gdh"
t262_expect "$gwj" "$gwj starts with '$gwj_first' and its name is 'Gate (make check, wip)'" \
  bash -c '[ "$(head -n 1 "$1")" = "$2" ] && grep -q -x -F "    name: Gate (make check, wip)" "$1"' _ "$gwj" "$gwj_first"
t262_expect "$gwj" "$gwj holds the wip if:, runs-on ubuntu-24.04 and 'steps: *gate_steps'" \
  bash -c 'grep -q -x -F -- "$2" "$1" && grep -q -x -F "    runs-on: ubuntu-24.04" "$1" && grep -q -x -F "    steps: *gate_steps" "$1" && [ "$(grep -c "^    if:" "$1")" = 1 ]' _ "$gwj" "$gwip_if"
t262_expect "$gwj" "$gwj has no needs and no second steps list (a job with no needs is skipped at run start on a false if:)" \
  bash -c '! grep -q "^    needs:" "$1" && [ "$(grep -c "^    steps:" "$1")" = 1 ]' _ "$gwj"
wh_expect "$wh holds the windows if: (after a green gate, or a skipped gate on wip/**) and keeps 'needs: gate'" \
  bash -c 'grep -q -x -F -- "$2" "$1" && grep -q -x -F "    needs: gate" "$1" && [ "$(grep -c "^    if:" "$1")" = 1 ]' _ "$wh" "$win_if"
t262_expect "$gwj" "$gwj ends with the line '  release:', once (R15's range ends on it, where R2's block starts)" \
  bash -c '[ "$(tail -n 1 "$1")" = "  release:" ] && [ "$(grep -c -x -F "  release:" "$1")" = 1 ]' _ "$gwj"
# AC 2: a byte pin holds a copy and ci.yml loosened together, so the one key that keeps a red gate from turning the run
# red is refused in the owned copies themselves.
for f in "$gdh" "$gwj"; do
  t262_expect "$f" "$f holds no continue-on-error (a red gate would not turn the run red)" \
    bash -c '! grep -q -i -F "continue-on-error" "$1"' _ "$f"
done
# The real ci.yml: literals asserted directly (red on today's tree for the missing behaviour), then equal to the owned copies.
expect "real ci.yml: the gate head holds the if: that skips it on wip/** and its steps: line is '$gdh_end'" \
  bash -c 'h="$(awk "\$0 == \"  gate:\" { s = 1 } s { print } s && /^    steps:/ { exit }" "$1")"; grep -q -x -F -- "$2" <<<"$h" && [ "$(tail -n 1 <<<"$h")" = "$3" ]' _ "$real/ci.yml" "$gate_if" "$gdh_end"
expect "real ci.yml: the job gate-wip holds the wip if:, 'runs-on: ubuntu-24.04', 'steps: *gate_steps' and the name 'Gate (make check, wip)'" \
  bash -c 'j="$(awk "\$0 == \"  gate-wip:\" { s = 1; print; next } s && /^  [A-Za-z0-9_-]+:[ \t]*\$/ { exit } s { print }" "$1")"; [ -n "$j" ] && grep -q -x -F -- "$2" <<<"$j" && grep -q -x -F "    runs-on: ubuntu-24.04" <<<"$j" && grep -q -x -F "    steps: *gate_steps" <<<"$j" && grep -q -x -F "    name: Gate (make check, wip)" <<<"$j"' _ "$real/ci.yml" "$gwip_if"
expect "real ci.yml: the windows head holds the wip-aware if: and 'needs: gate' (main and v* tags keep the serial order)" \
  bash -c 'h="$(awk -v a="$3" -v b="$4" "\$0 == a { s = 1 } s { print } s && \$0 == b { exit }" "$1")"; grep -q -x -F -- "$2" <<<"$h" && grep -q -x -F "    needs: gate" <<<"$h"' _ "$real/ci.yml" "$win_if" "$wh_first" "$wh_end"
expect "real ci.yml: the job order is windows, gate-wip, release (the alias follows its anchor; gate-wip after windows' last step, before the release block)" \
  bash -c 'o="$(awk "/^  [A-Za-z0-9_-]+:[ \t]*\$/ { printf \"%s \", \$1 }" "$1")"; grep -q -F "windows: gate-wip: release: " <<<"$o"' _ "$real/ci.yml"
expect "real ci.yml: each of '  gate:', '  gate-wip:' and '  windows:' occurs exactly once" \
  bash -c 'for k in "  gate:" "  gate-wip:" "  windows:"; do [ "$(grep -c -x -F "$k" "$1")" = 1 ] || exit 1; done' _ "$real/ci.yml"
t262_expect "$gdh" "real ci.yml: from '$gdh_first' to its first steps: line it is $gdh, byte for byte (R15)" \
  bash -c 'cmp -s <(awk "\$0 == \"  gate:\" { s = 1 } s { print } s && /^    steps:/ { exit }" "$1") "$2"' _ "$real/ci.yml" "$gdh"
t262_expect "$gwj" "real ci.yml: the whole job gate-wip is $gwj, byte for byte (R15)" \
  bash -c 'cmp -s <(gw_range "$1") <(gw_owned "$2")' _ "$real/ci.yml" "$gwj"
for c in ok-release ok-contour; do
  t262_expect "$gdh" "fixture $c/ci.yml: the gate head is the owned copy $gdh (R15 holds on the ok fixtures)" \
    bash -c 'cmp -s <(awk "\$0 == \"  gate:\" { s = 1 } s { print } s && /^    steps:/ { exit }" "$1") "$2"' _ "$fx/$c/ci.yml" "$gdh"
  t262_expect "$gwj" "fixture $c/ci.yml: the gate-wip job is the owned copy $gwj (R15 holds on the ok fixtures)" \
    bash -c 'cmp -s <(gw_range "$1") <(gw_owned "$2")' _ "$fx/$c/ci.yml" "$gwj"
done
# R15 mutations on the real ci.yml: each is refused, the rule named R15.
scope262='/^  [A-Za-z0-9_-]+:[ \t]*$/ { ing = ($0 ~ /^  gate:[ \t]*$/); ingw = ($0 ~ /^  gate-wip:[ \t]*$/) } /^[A-Za-z]/ { ing = 0; ingw = 0 }'
r15g() { # <name> <label> <awk body over the gate (ing), the gate-wip job (ingw) and the windows job (inwin)>
  if mutate "$1" "$scope262 $3"; then
    run "$2 [R15]" 1 'ci\.yml:[0-9]+: R15' "$tmp/$1"
  fi
}
r15g gate-if-deleted "real with the gate job's if: deleted (gate would run on wip/** next to gate-wip)" 'ing && /^    if: / { next } { print }'
r15g gate-if-always "real with the gate job's if: replaced by always()" 'ing && /^    if: / { $0 = "    if: ${{ always() }}" } { print }'
r15g gate-if-wip-widened "real with the gate job's if: no longer tested against refs/heads/wip/" 'ing && /^    if: / { $0 = "    if: ${{ !startsWith(github.ref, '"'"'refs/heads/'"'"') }}" } { print }'
r15g gatewip-if-widened "real with gate-wip's if: widened to every refs/heads/ ref (it would run on main next to gate)" 'ingw && /^    if: / { $0 = "    if: ${{ startsWith(github.ref, '"'"'refs/heads/'"'"') }}" } { print }'
r15g gatewip-if-deleted "real with gate-wip's if: deleted (it would run on every ref)" 'ingw && /^    if: / { next } { print }'
r15g gatewip-steps-replaced "real with gate-wip's 'steps: *gate_steps' replaced by an empty list" 'ingw && /^    steps: / { $0 = "    steps: []" } { print }'
r15g gatewip-runs-on "real with gate-wip's runner changed" 'ingw && /^    runs-on: / { $0 = "    runs-on: ubuntu-latest" } { print }'
r15g gatewip-needs-added "real with 'needs: gate' added to gate-wip (it would wait for the skipped gate)" 'ingw && /^    runs-on: / { print "    needs: gate" } { print }'
r15g gate-anchor-removed "real with the anchor removed from the gate's steps: line" 'ing && /^    steps: &gate_steps$/ { $0 = "    steps:" } { print }'
r15g win-wip-operand-dropped "real with the windows if: reduced to a green gate (no skipped-gate-on-wip branch)" 'inwin && /^    if: / { $0 = "    if: ${{ !cancelled() && needs.gate.result == '"'"'success'"'"' }}" } { print }'
r15g win-if-deleted "real with the windows job's if: deleted (windows would not run after a skipped gate: wip would stay serial-skipped)" 'inwin && /^    if: / { next } { print }'
r15g win-needs-removed "real with the windows job's 'needs: gate' removed (main would start windows with the gate)" 'inwin && /^    needs: gate$/ { next } { print }'
r15g gatewip-twice "real with a second line '  gate-wip:' (R15)" '/^jobs:$/ { print; print "  gate-wip:"; print "    runs-on: x"; print "    steps: []"; next } { print }'
r15g gate-twice "real with a second line '  gate:' (R15)" '/^jobs:$/ { print; print "  gate:"; print "    runs-on: x"; print "    steps: []"; next } { print }'
r15g gatewip-renamed "real with the job gate-wip renamed (no line '  gate-wip:': R15)" '/^  gate-wip:[ \t]*$/ { $0 = "  gate-wip2:" } { print }'
r15g gate-head-comment "real with a comment added in the gate head" 'ing && /^    runs-on: / { print "    # head byte" } { print }'
# The whole gate-wip job is pinned, not only its first lines: a key appended after its steps: line (with or without a
# blank line before it) is still a key of that job. continue-on-error there would keep a red wip gate from turning the
# run red (AC 2). T-298: YAML does not end a job at a comment, so the same key behind a two-space comment, or anywhere
# before the line '  release:', is still gate-wip's; a job put between the two is unowned text too.
r15g gatewip-key-appended "real with 'continue-on-error: true' appended after gate-wip's steps: line (a red wip gate would not turn the run red)" 'ingw && /^    steps: / { print; print "    continue-on-error: true"; next } { print }'
r15g gatewip-key-after-blank "real with a key appended to gate-wip after a blank line" 'ingw && /^    steps: / { print; print ""; print "    continue-on-error: true"; next } { print }'
r15g gate-renamed "real with the job gate renamed (no line '  gate:': R15)" '/^  gate:[ \t]*$/ { $0 = "  gate0:" } { print }'
r15g gatewip-key-after-comment "real with a two-space comment and then 'continue-on-error: true' after gate-wip's steps: line (YAML gives the key to gate-wip)" 'ingw && /^    steps: / { print; print "  # x"; print "    continue-on-error: true"; next } { print }'
r15g gatewip-key-before-release "real with 'continue-on-error: true' on the line right before '  release:' (still a key of gate-wip)" '$0 == "  release:" { print "    continue-on-error: true" } { print }'
r15g gatewip-job-before-release "real with a job 'extra' between gate-wip and release (text no owned copy holds)" '$0 == "  release:" { print "  extra:"; print "    runs-on: x"; print "    steps: []" } { print }'
# ---- (a) the scan step, run: its run: body extracted from the owned copy and executed ---------------
# sc_prep reads the step 'Stage the session for upload' of the copy: its run: body, its env: (name: value
# lines) and its shell:. The env values are the fakes below: the expression of secrets.CLAUDE_CODE_OAUTH_TOKEN
# becomes C_OAUTH, that of github.token becomes C_JOB (both obvious fakes that match none of the four format
# patterns, so that only pass 1 can refuse them), any other expression a plain word. Without a shell: line the
# body runs as GitHub runs it by default, bash -e.
sc_state=""
sc_err=""
sc_prep() {
  if [ -z "$sc_state" ]; then
    sc_state=bad
    if [ ! -f "$cu" ]; then
      sc_err="missing $cu (the owned copy of the contour's scan and upload tail; the developer creates it)"
    else
      mkdir -p "$tmp/sc/shim"
      awk -v t="$cu_stage" '
        $0 == t { s = 1; next }
        s && /^      - / { exit }
        s && !r { if ($0 ~ /^        run: \|[-+]?$/) r = 1; next }
        s && r { if ($0 ~ /^          /) print substr($0, 11); else if ($0 ~ /^ *$/) print ""; else exit }' "$cu" > "$tmp/sc/body.sh"
      awk -v t="$cu_stage" '
        $0 == t { s = 1; next }
        s && /^      - / { exit }
        s && $0 == "        env:" { e = 1; next }
        s && e { if ($0 ~ /^          [A-Za-z_][A-Za-z0-9_]*:/) { sub(/^          /, ""); print } else if ($0 ~ /^ *#/ || $0 ~ /^ *$/) next; else e = 0 }' "$cu" > "$tmp/sc/env.txt"
      awk -v t="$cu_stage" '
        $0 == t { s = 1; next }
        s && /^      - / { exit }
        s && /^        shell: / { sub(/^        shell: /, ""); print; exit }' "$cu" > "$tmp/sc/shell.txt"
      if [ ! -s "$tmp/sc/body.sh" ]; then
        sc_err="$cu: no step '${cu_stage#      - name: }' with a 'run: |' body"
      elif ! grep -q -F 'secrets.CLAUDE_CODE_OAUTH_TOKEN' "$tmp/sc/env.txt"; then
        sc_err="$cu: the scan step's env: holds no \${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }} value"
      elif ! grep -q -F 'github.token' "$tmp/sc/env.txt"; then
        sc_err="$cu: the scan step's env: holds no \${{ github.token }} value"
      elif grep -q -F '${{' "$tmp/sc/body.sh"; then
        sc_err="$cu: the run: body holds a \${{ }} expression (values reach the scan only through the step env:)"
      else
        sc_state=ok
      fi
      cat > "$tmp/sc/shim/grep" <<'SHIM'
#!/usr/bin/env bash
# The scan with one pass removed: a grep that finds nothing when it is that pass (value pass: fixed strings
# read from a file; format pass: a pattern naming one of the four secret formats), the real grep otherwise.
a=""; hasF=0; hasf=0; hasc=0; pk=0
for a in "$@"; do
  case "$a" in
    --fixed-strings) hasF=1 ;;
    --file=*) hasf=1 ;;
    --count) hasc=1 ;;
    --*) ;;
    -[A-Za-z]*) f="${a#-}"; [[ "$f" == *F* ]] && hasF=1; [[ "$f" == *f* ]] && hasf=1; [[ "$f" == *c* ]] && hasc=1 ;;
  esac
  case "$a" in *"PRIVATE KEY"* | *"gh[pousr]"* | *github_pat_* | *sk-ant-*) pk=1 ;; esac
done
if [ "${SC_MUT:-}" = value ] && [ "$hasF" = 1 ] && [ "$hasf" = 1 ]; then [ "$hasc" = 1 ] && echo 0; exit 1; fi
if [ "${SC_MUT:-}" = format ] && [ "$pk" = 1 ]; then [ "$hasc" = 1 ] && echo 0; exit 1; fi
exec "$GREP_REAL" "$@"
SHIM
      chmod +x "$tmp/sc/shim/grep"
    fi
  fi
  [ "$sc_state" = ok ]
}
rep() { head -c "$2" /dev/zero | tr '\0' "$1"; }
C_WHY=""
SC_MUT=""
# sc_new <name> [<slug length>]: a workspace (a git repo with origin/main), a HOME, a RUNNER_TEMP and the three
# sources with a marker each, plus the things that must never be staged. With a length, GITHUB_WORKSPACE is a
# path whose slug (every char outside [A-Za-z0-9] becomes '-') has that many chars.
sc_new() {
  C="$tmp/sc-$1"
  rm -rf "$C"
  C_H="$C/home"
  C_RT="$C/rt"
  C_OUTSIDE="$C/outside"
  C_WS="$C/ws"
  [ -n "${2:-}" ] && C_WS="$C/ws/$(rep x $(($2 - ${#C} - 4)))"
  C_SLUG="$(printf '%s' "$C_WS" | tr -c 'A-Za-z0-9' '-')"
  C_ID=0a1b2c3d-1111-4222-8333-444455556666
  C_OTHER=9f8e7d6c-5555-4444-8333-222211110000
  C_PD="$C_H/.claude/projects/$C_SLUG"
  C_OAUTH="zzcanary-oauth-$RANDOM$RANDOM$RANDOM"
  C_JOB="zzcanary-job-$RANDOM$RANDOM$RANDOM"
  C_ZAI="zzcanary-zai-$RANDOM$RANDOM$RANDOM"
  mkdir -p "$C_WS/.teamwright-agent" "$C_WS/.teamwright/logs" "$C_PD/$C_ID/subagents" "$C_PD/$C_OTHER/subagents" \
    "$C_PD-other" "$C_H/.claude/projects/-tmp-x" "$C_RT" "$C_OUTSIDE/dir" "$C/tmpdir"
  (cd "$C_WS" && env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git init -q . &&
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -q --allow-empty -m x &&
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git update-ref refs/remotes/origin/main HEAD) > /dev/null 2>&1
  sc_init "$C_ID" "$C_WS"
  echo MARK-session >> "$C_WS/.teamwright-agent/session.jsonl"
  echo MARK-preflight > "$C_WS/.teamwright-agent/preflight.md"
  echo MARK-tools > "$C_WS/.teamwright/logs/tools.jsonl"
  echo MARK-pj-main > "$C_PD/$C_ID.jsonl"
  echo MARK-pj-sub > "$C_PD/$C_ID/subagents/agent-a1.jsonl"
  echo MARK-pj-other > "$C_PD/$C_OTHER.jsonl"
  echo MARK-pj-other-sub > "$C_PD/$C_OTHER/subagents/agent-b1.jsonl"
  echo MARK-pj-sibling > "$C_PD-other/$C_ID.jsonl"
  echo MARK-pj-unrelated > "$C_H/.claude/projects/-tmp-x/$C_ID.jsonl"
  echo MARK-home-cred > "$C_H/.claude/.credentials.json"
  echo MARK-home-settings > "$C_H/.claude/settings.json"
  echo MARK-outside > "$C_OUTSIDE/file.txt"
  echo MARK-outside-dir > "$C_OUTSIDE/dir/inner.txt"
  ln -s "$C_OUTSIDE/file.txt" "$C_PD/link-pj.jsonl"
  ln -s "$C_OUTSIDE/file.txt" "$C_PD/$C_ID/subagents/link-sub.jsonl"
}
# sc_init <id> <cwd>: the first line of session.jsonl, the stream-json init event (session_id and cwd).
sc_init() {
  printf '{"type":"system","subtype":"init","cwd":"%s","session_id":"%s"}\n' "$2" "$1" > "$C_WS/.teamwright-agent/session.jsonl"
  echo MARK-session >> "$C_WS/.teamwright-agent/session.jsonl"
}
# sc_init_pre <variant> <id> <cwd>: session.jsonl as the real CLI writes it when SessionStart hooks run: hook_started and
# hook_response lines (session_id, no cwd) come BEFORE the init event (T-206 review 1 #1). Variants: one (one hook
# pair), two (two pairs, as .claude/settings.json has), deep (20 pairs, init on line 41), decoy-sid (a first line with a
# DIFFERENT session_id and the workspace cwd), decoy-cwd (a first line with this session_id and a foreign cwd),
# noinit (hook and other events, no init event at all), garbage (non-JSON lines and non-object JSON values first), manyinit (150 more large init events after the first).
sc_init_pre() {
  local v="$1" id="$2" cwd="$3" f="$C_WS/.teamwright-agent/session.jsonl" i n=1 pad
  case "$v" in two) n=2 ;; deep) n=20 ;; esac
  : > "$f"
  case "$v" in
    decoy-sid) printf '{"type":"system","subtype":"hook_started","hook_id":"d0","hook_event":"SessionStart","cwd":"%s","session_id":"%s"}\n' "$cwd" "$C_OTHER" >> "$f" ;;
    decoy-cwd) printf '{"type":"system","subtype":"hook_started","hook_id":"d0","hook_event":"SessionStart","cwd":"/somewhere/else","session_id":"%s"}\n' "$id" >> "$f" ;;
    garbage) printf 'this line is not json {\n[1, 2\n"a string"\n42\n' >> "$f" ;;
  esac
  for ((i = 1; i <= n; i++)); do
    printf '{"type":"system","subtype":"hook_started","hook_id":"h%s","hook_name":"SessionStart:startup","hook_event":"SessionStart","session_id":"%s"}\n' "$i" "$id" >> "$f"
    printf '{"type":"system","subtype":"hook_response","hook_id":"h%s","hook_name":"SessionStart:startup","hook_event":"SessionStart","outcome":"success","session_id":"%s"}\n' "$i" "$id" >> "$f"
  done
  if [ "$v" = noinit ]; then
    printf '{"type":"assistant","message":{"role":"assistant"},"session_id":"%s"}\n' "$id" >> "$f"
  else
    printf '{"type":"system","subtype":"init","cwd":"%s","session_id":"%s"}\n' "$cwd" "$id" >> "$f"
  fi
  if [ "$v" = manyinit ]; then # 150 more init events of ~1.3 KB: the step's output is over a pipe buffer, its second head closes the pipe early
    pad="$(head -c 1300 /dev/zero | tr '\0' x)"
    for ((i = 1; i <= 150; i++)); do
      printf '{"type":"system","subtype":"init","cwd":"%s","session_id":"%s","pad":"%s"}\n' "$cwd" "$id" "$pad" >> "$f"
    done
  fi
  echo MARK-session >> "$f"
}
# sc_plant <where> <value>: the value as contents or as a file name in one of the sources.
sc_plant() {
  case "$1" in
    session) printf '%s\n' "$2" >> "$C_WS/.teamwright-agent/session.jsonl" ;;
    out) printf '%s\n' "$2" > "$C_WS/.teamwright-agent/extra.txt" ;;
    outname) : > "$C_WS/.teamwright-agent/n-$2.txt" ;;
    logs) printf '%s\n' "$2" >> "$C_WS/.teamwright/logs/tools.jsonl" ;;
    logname) : > "$C_WS/.teamwright/logs/n-$2.log" ;;
    pj) printf '%s\n' "$2" >> "$C_PD/$C_ID.jsonl" ;;
    sub) printf '%s\n' "$2" >> "$C_PD/$C_ID/subagents/agent-a1.jsonl" ;;
    pjname) : > "$C_PD/$C_ID/subagents/n-$2.jsonl" ;;
  esac
}
# sc_exec: run the extracted body in the workspace with a clean environment; C_RC is its exit code, $C/out.txt
# its stdout and stderr, C_STAGE the staging dir ($RUNNER_TEMP/session-upload).
sc_exec() {
  local line name val flags sh
  local -a args
  C_STAGE="$C_RT/session-upload"
  if ! sc_prep; then C_WHY="$sc_err"; return 1; fi
  args=(PATH="$PATH" HOME="$C_H" GITHUB_WORKSPACE="$C_WS" RUNNER_TEMP="$C_RT" TMPDIR="$C/tmpdir" LC_ALL=C
    GITHUB_OUTPUT="$C/gh_output" GITHUB_ENV="$C/gh_env" GITHUB_STEP_SUMMARY="$C/gh_summary" GITHUB_RUN_ATTEMPT=1
    OUT=.teamwright-agent TASK_ID=T-999 STAGE=analyze RUN_ID=1 HOP=1 MAIN=main REPO=example/repo ISSUE= RUN_URL=https://example.com/run)
  while IFS= read -r line; do
    name="${line%%:*}"
    val="${line#*:}"
    val="${val# }"
    val="${val#\"}"
    val="${val%\"}"
    case "$val" in
      *secrets.CLAUDE_CODE_OAUTH_TOKEN*) val="$C_OAUTH" ;;
      *secrets.ZAI_API_KEY*) val="$C_ZAI" ;;
      *github.token*) val="$C_JOB" ;;
      *'${{'*) val="$(sed -e 's/\${{ *steps\.[^}]*}}/success/g' -e 's/\${{ *github\.workspace *}}/'"${C_WS//\//\\/}"'/g' -e 's/\${{ *github\.run_id *}}/1/g' -e 's/\${{[^}]*}}/x/g' <<<"$val")" ;;
    esac
    args+=("$name=$val")
  done < "$tmp/sc/env.txt"
  sc_body="$tmp/sc/body.sh"
  sc_badpath=0
  if [ -n "$SC_MUT" ]; then
    args=("${args[@]}" "SC_MUT=$SC_MUT" "GREP_REAL=$(command -v grep)")
    args[0]="PATH=$tmp/sc/shim:$PATH"
    # T-230: the body's one fixed-PATH line would shadow the shim: with a mutation active the line gets the shim
    # dir first (body-mut.sh), and a body without exactly one such line is a failure (sc_badpath), never a pass.
    sc_badpath=0
    if [ "$(grep -c -x -F 'export PATH=/usr/local/bin:/usr/bin:/bin' "$tmp/sc/body.sh")" = 1 ]; then
      sed "s|^export PATH=/usr/local/bin:/usr/bin:/bin\$|export PATH=$tmp/sc/shim:/usr/local/bin:/usr/bin:/bin|" "$tmp/sc/body.sh" > "$tmp/sc/body-mut.sh"
      sc_body="$tmp/sc/body-mut.sh"
    else
      sc_badpath=1
    fi
  fi
  sh="$(cat "$tmp/sc/shell.txt")"
  if [ -z "$sh" ]; then flags="-e"
  elif [ "$sh" = bash ]; then flags="--noprofile --norc -eo pipefail"
  else flags="${sh#bash}"; flags="${flags//\{0\}/}"; fi
  (cd "$C_WS" && env -i "${args[@]}" timeout 120 bash $flags "$sc_body") > "$C/out.txt" 2>&1
  C_RC=$?
  return 0
}
sc_staged_has() { grep -r -q -F -- "$1" "$C_STAGE" 2>/dev/null; }
# sc_no_leak: neither fake secret value in the step's output or in the runner's files.
sc_no_leak() {
  local f v
  for f in out.txt gh_output gh_env gh_summary; do
    [ -e "$C/$f" ] || continue
    for v in "$C_OAUTH" "$C_JOB" "$C_ZAI"; do
      [ -n "$v" ] || continue
      if grep -q -F -- "$v" "$C/$f"; then C_WHY="a secret value of the job is in $f"; return 1; fi
    done
  done
  return 0
}
sc_check() { # <label> <fn> [args...]: a test function returns 0 or sets C_WHY and returns 1
  local label="$1"
  shift
  C_WHY=""
  if "$@"; then
    echo "ok   $label"
    passed=$((passed + 1))
    return 0
  fi
  echo "FAIL $label: $C_WHY" >&2
  failed=$((failed + 1))
  return 1
}
declare -A sc_pass=()
# sc_mut_check <label> <mutation> <fn> [args...]: with one pass of the scan removed (the grep shim), the case
# that guards that pass must come out red; the case is only judged when it is green unmutated.
sc_mut_check() {
  local label="$1" mut="$2" id="$3"
  shift 2
  if [ "${sc_pass[$id]:-0}" != 1 ]; then
    echo "FAIL mutated ($mut pass removed) $label: the unmutated case is not green, so the mutation cannot be judged" >&2
    failed=$((failed + 1))
    return
  fi
  shift
  SC_MUT="$mut"
  C_WHY=""
  sc_badpath=0
  local rc=0
  "$@" || rc=1
  if [ "$sc_badpath" = 1 ]; then
    SC_MUT=""
    echo "FAIL mutated ($mut pass removed) $label: the staging body has not exactly one line 'export PATH=/usr/local/bin:/usr/bin:/bin', so the grep shim is not in force and the red cannot be judged" >&2
    failed=$((failed + 1))
  elif [ "$rc" = 0 ]; then
    SC_MUT=""
    echo "FAIL mutated ($mut pass removed) $label: the case stays green, the scan line is not pinned by it" >&2
    failed=$((failed + 1))
  else
    SC_MUT=""
    echo "ok   mutated ($mut pass removed) $label: red as wanted ($C_WHY)"
    passed=$((passed + 1))
  fi
}

t_canary() { # <oauth|job> <where>: the job's own secret value in a source: refused, nothing left, nothing printed
  local v
  sc_new "canary-$1-$2"
  case "$1" in oauth) v="$C_OAUTH" ;; zai) v="$C_ZAI" ;; *) v="$C_JOB" ;; esac
  sc_plant "$2" "$v"
  sc_exec || return 1
  [ "$C_RC" = 1 ] || { C_WHY="exit $C_RC, want 1 (a refusal)"; return 1; }
  [ ! -e "$C_STAGE" ] || { C_WHY="the staging dir is still there after a refusal"; return 1; }
  sc_no_leak
}
belt_val() { # <kind>: a fake of one secret format, assembled from split literals
  case "$1" in
    ghp | ghs | gho | ghu | ghr) printf 'gh%s_%s' "${1#gh}" "$(rep A 36)" ;;
    ghp35) printf 'gh%s_%s' p "$(rep A 35)" ;;
    ghx) printf 'gh%s_%s' x "$(rep A 40)" ;;
    pat) printf 'github_%s_%s' pat A1b2C3d4E5f6G7h8I9j0K1 ;;
    pat19) printf 'github_%s_%s' pat A1b2C3d4E5f6G7h8I9j ;;
    ant) printf 'sk%sant%s%s' - - api03_ABCDEFGH-ijklmnopqrstuv ;;
    ant19) printf 'sk%sant%s%s' - - abcdefghijklmnopqrs ;;
    key-rsa) printf '%s%s' '-----BEG' 'IN RSA PRIVATE KEY-----' ;;
    key-plain) printf '%s%s' '-----BEG' 'IN PRIVATE KEY-----' ;;
    key-ssh) printf '%s%s' '-----BEG' 'IN OPENSSH PRIVATE KEY-----' ;;
    key-block) printf '%s%s' '-----BEG' 'IN PGP PRIVATE KEY BLOCK-----' ;;
    key-four-dashes) printf '%s%s' '----BEG' 'IN PRIVATE KEY-----' ;;
    key-public) printf '%s%s' '-----BEG' 'IN PUBLIC KEY-----' ;;
  esac
}
t_belt() { # <kind> <where>: a value of a known secret format, not the job's own: refused, only a count printed
  local v
  v="$(belt_val "$1")"
  sc_new "belt-$1-$2"
  sc_plant "$2" "$v"
  sc_exec || return 1
  [ "$C_RC" = 1 ] || { C_WHY="exit $C_RC, want 1 (a refusal)"; return 1; }
  [ ! -e "$C_STAGE" ] || { C_WHY="the staging dir is still there after a refusal"; return 1; }
  ! grep -q -F -- "$v" "$C/out.txt" || { C_WHY="the matching value is in the output"; return 1; }
  ! grep -q -F -- "${v:5:20}" "$C/out.txt" || { C_WHY="a part of the matching value or file name is in the output"; return 1; }
  grep -q '[0-9]' "$C/out.txt" || { C_WHY="no count printed"; return 1; }
}
t_near() { # <kind>: a near miss of a format (one char short, another prefix): not a match, the run goes on
  sc_new "near-$1"
  sc_plant logs "$(belt_val "$1")"
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 (not a secret format)"; return 1; }
  [ -d "$C_STAGE" ] || { C_WHY="no staging dir"; return 1; }
}
t_clean() {
  local m f
  sc_new clean
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 for a clean tree"; return 1; }
  [ -d "$C_STAGE" ] || { C_WHY="no staging dir $C_STAGE"; return 1; }
  [ -f "$C_STAGE/manifest.txt" ] || { C_WHY="no manifest.txt in the staging dir"; return 1; }
  [ -f "$C_STAGE/commits.txt" ] || { C_WHY="no commits.txt in the staging dir"; return 1; }
  for m in MARK-session MARK-preflight MARK-tools MARK-pj-main MARK-pj-sub; do
    sc_staged_has "$m" || { C_WHY="$m was not staged"; return 1; }
  done
  [ -z "$(find "$C_STAGE" -mindepth 1 \( -name '.*' -o -type l \) | sed -n 1p)" ] || { C_WHY="a staged name starts with a dot (upload-artifact skips hidden files) or a symlink was staged"; return 1; }
  [ -z "$(find "$C_STAGE" -mindepth 1 ! -type f ! -type d | sed -n 1p)" ] || { C_WHY="a staged entry is not a regular file"; return 1; }
  ! grep -q -F '::warning' "$C/out.txt" || { C_WHY="a ::warning with nothing missing"; return 1; }
  sc_no_leak
}
t_symlink() {
  local m
  sc_new symlink
  ln -s "$C_OUTSIDE/file.txt" "$C_WS/.teamwright-agent/link-file.txt"
  ln -s "$C_OUTSIDE/dir" "$C_WS/.teamwright-agent/link-dir"
  ln -s "$C_OUTSIDE/file.txt" "$C_WS/.teamwright/logs/link-log.txt"
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0"; return 1; }
  for m in MARK-outside MARK-outside-dir MARK-outside-dir; do
    ! sc_staged_has "$m" || { C_WHY="the content behind a symlink ($m) was staged"; return 1; }
  done
  [ -z "$(find "$C_STAGE" -name 'link-*' | sed -n 1p)" ] || { C_WHY="a symlink was staged"; return 1; }
  sc_staged_has MARK-session && sc_staged_has MARK-tools || { C_WHY="the regular files beside the symlinks were not staged"; return 1; }
}
t_out_missing() {
  sc_new out-missing
  rm -rf "$C_WS/.teamwright-agent"
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0"; return 1; }
  grep -q -i -E 'miss|absent|not |no |none|skip|lack' <<<"$(grep -F -- '.teamwright-agent' "$C_STAGE/manifest.txt" 2>/dev/null)" || { C_WHY="manifest.txt does not name the missing .teamwright-agent"; return 1; }
  grep -q -F '::warning' "$C/out.txt" || { C_WHY="no ::warning for the missing source"; return 1; }
  sc_staged_has MARK-tools || { C_WHY="the journal was not staged"; return 1; }
  ! sc_staged_has MARK-pj-main || { C_WHY="the project dir was staged without a session id"; return 1; }
}
t_logs_missing() {
  sc_new logs-missing
  rm -rf "$C_WS/.teamwright"
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0"; return 1; }
  grep -q -i -E 'miss|absent|not |no |none|skip|lack' <<<"$(grep -F -- '.teamwright/logs' "$C_STAGE/manifest.txt" 2>/dev/null)" || { C_WHY="manifest.txt does not name the missing .teamwright/logs"; return 1; }
  grep -q -F '::warning' "$C/out.txt" || { C_WHY="no ::warning for the missing source"; return 1; }
  sc_staged_has MARK-session || { C_WHY="the session was not staged"; return 1; }
}
t_empty_oauth() { # an empty secret value is dropped, not matched against everything
  sc_new empty-oauth
  C_OAUTH=""
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 (an empty value must be dropped, not matched)"; return 1; }
  sc_staged_has MARK-session || { C_WHY="nothing staged"; return 1; }
}
t_empty_zai() { # T-292: no ZAI secret (subscription mode): an empty value is dropped, not matched against everything
  sc_new empty-zai
  C_ZAI=""
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 (an empty ZAI value must be dropped, not matched, not refused)"; return 1; }
  sc_staged_has MARK-session || { C_WHY="nothing staged"; return 1; }
}
t_empty_job() { # an empty job token: the scan cannot cover it, the step refuses
  sc_new empty-job
  C_JOB=""
  sc_exec || return 1
  [ "$C_RC" = 1 ] || { C_WHY="exit $C_RC, want 1 (an empty job token is refused)"; return 1; }
  [ ! -e "$C_STAGE" ] || { C_WHY="the staging dir is still there"; return 1; }
  # Refused up front, not by accident: an empty pattern would match every file and refuse too
  # (failure-branch bite: the empty-token 'exit 1' dropped stayed green without this line).
  ! grep -q -i 'scan pass' "$C/out.txt" || { C_WHY="the scan ran with an empty job token (refused only because an empty pattern matched everything)"; return 1; }
}
t_pd_hooks() { # <variant>: hook events before the init event in session.jsonl; the init event decides, the session is staged
  sc_new "pd-hooks-$1"
  sc_init_pre "$1" "$C_ID" "$C_WS"
  sc_pd_assert
}
t_pd_ok() { # [<slug length>]: the project dir of this checkout, this run's session only
  sc_new "pd-ok${1:-}" "${1:-}"
  sc_pd_assert
}
sc_pd_assert() {
  local m
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0"; return 1; }
  sc_staged_has MARK-pj-main || { C_WHY="<slug>/<id>.jsonl was not staged"; return 1; }
  sc_staged_has MARK-pj-sub || { C_WHY="<slug>/<id>/subagents/ was not staged"; return 1; }
  for m in MARK-pj-other MARK-pj-other-sub MARK-pj-sibling MARK-pj-unrelated MARK-home-cred MARK-home-settings MARK-outside; do
    ! sc_staged_has "$m" || { C_WHY="$m was staged (another session, a sibling or foreign dir, a symlink target or a file of ~/.claude)"; return 1; }
  done
  [ -z "$(find "$C_STAGE" -name 'link-*' | sed -n 1p)" ] || { C_WHY="a symlink inside the project dir was staged"; return 1; }
  ! grep -q -F '::warning' "$C/out.txt" || { C_WHY="a ::warning with nothing missing"; return 1; }
}
t_pd_miss() { # <variant> [<slug length>]: no project dir is staged; the miss is in manifest.txt and a ::warning
  local m
  sc_new "pd-$1" "${2:-}"
  mkdir -p "$C_H/.claude/projects"
  echo MARK-trav > "$C_H/.claude/projects/x.jsonl"
  case "$1" in
    symdir) mv "$C_PD" "$C/realpd" && ln -s "$C/realpd" "$C_PD" ;;
    nodir) rm -rf "$C_PD" ;;
    badid-word) sc_init "session-1" "$C_WS" ;;
    badid-upper) sc_init "0A1B2C3D-1111-4222-8333-444455556666" "$C_WS" ;;
    badid-trail) sc_init "${C_ID}x" "$C_WS" ;;
    badid-trav) sc_init "../x" "$C_WS" ;;
    badid-glob) sc_init "*" "$C_WS" ;;
    cwd) sc_init "$C_ID" "/somewhere/else" ;;
    noinit) sc_init_pre noinit "$C_ID" "$C_WS" ;;
    hooks-cwd) sc_init_pre one "$C_ID" "/somewhere/else" ;;
    long) ;;
  esac
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 (a miss is not a refusal)"; return 1; }
  for m in MARK-pj-main MARK-pj-sub MARK-pj-other MARK-pj-other-sub MARK-pj-sibling MARK-pj-unrelated MARK-home-cred MARK-home-settings MARK-trav; do
    ! sc_staged_has "$m" || { C_WHY="$m was staged from HOME"; return 1; }
  done
  sc_staged_has MARK-session || { C_WHY="the session dir was not staged: the miss must not stop the rest"; return 1; }
  grep -q -i -E 'miss|absent|not |no |none|skip|lack|refus|reject|invalid' <<<"$(grep -i -E 'claude|project|session' "$C_STAGE/manifest.txt" 2>/dev/null)" || { C_WHY="manifest.txt does not name the miss"; return 1; }
  grep -q -F '::warning' "$C/out.txt" || { C_WHY="no ::warning for the miss"; return 1; }
}
t_pd_symfile() { # this run's <slug>/<id>.jsonl is itself a symlink: not followed or copied, a miss (failure-branch bite)
  sc_new pd-symfile
  rm -f "$C_PD/$C_ID.jsonl"
  ln -s "$C_OUTSIDE/file.txt" "$C_PD/$C_ID.jsonl"
  sc_exec || return 1
  [ "$C_RC" = 0 ] || { C_WHY="exit $C_RC, want 0 (a miss is not a refusal)"; return 1; }
  ! sc_staged_has MARK-outside || { C_WHY="the target of the session-file symlink was staged"; return 1; }
  [ -z "$(find "$C_STAGE" -mindepth 1 ! -type f ! -type d | sed -n 1p)" ] || { C_WHY="a staged entry is not a regular file"; return 1; }
  sc_staged_has MARK-pj-sub || { C_WHY="<id>/subagents/ was not staged beside the refused session file"; return 1; }
  grep -q -i -E 'miss|absent|not |no |none|skip|lack|refus|reject|invalid' <<<"$(grep -i -E 'claude|project|session' "$C_STAGE/manifest.txt" 2>/dev/null)" || { C_WHY="manifest.txt does not name the miss"; return 1; }
  grep -q -F '::warning' "$C/out.txt" || { C_WHY="no ::warning for the miss"; return 1; }
}

sc_run() { # <label> <fn> [args...]: the case, then its result is remembered for the mutation runs
  local label="$1"
  shift
  if sc_check "scan: $label" "$@"; then sc_pass["$label"]=1; else sc_pass["$label"]=0; fi
}
# T-292: the z.ai key is a pass-1 value like the OAuth one (a glm session holds it in its environment).
canary_specs=("oauth session" "oauth outname" "oauth logs" "oauth logname" "oauth pj" "oauth sub" "oauth pjname" "job session" "job outname" "job logs" "job pj" "zai session" "zai outname" "zai logs" "zai logname" "zai pj" "zai sub" "zai pjname")
belt_kinds=(ghp ghs gho ghu ghr pat ant key-rsa key-plain key-ssh key-block)
for spec in "${canary_specs[@]}"; do
  set -- $spec
  sc_run "canary $1 in $2 refuses the upload (exit 1, no staging dir, no value in the output)" t_canary "$1" "$2"
done
for k in "${belt_kinds[@]}"; do
  for w in out outname; do
    sc_run "format $k in $w refuses the upload (exit 1, no staging dir, only a count)" t_belt "$k" "$w"
  done
done
for k in ghp ant key-rsa; do
  for w in session logs logname pj sub pjname; do
    sc_run "format $k in $w refuses the upload" t_belt "$k" "$w"
  done
done
for k in ghp35 ghx pat19 ant19 key-four-dashes key-public; do
  sc_run "near miss $k is not a secret format (exit 0)" t_near "$k"
done
sc_run "clean tree: exit 0, manifest.txt, commits.txt, the three sources staged, no dot name, no symlink, no output of a value" t_clean
sc_run "a symlink in the sources is not copied or followed" t_symlink
sc_run "missing .teamwright-agent: exit 0, named in manifest.txt, a ::warning" t_out_missing
sc_run "missing .teamwright/logs: exit 0, named in manifest.txt, a ::warning" t_logs_missing
sc_run "an empty OAuth value is dropped (an empty pattern would match every file)" t_empty_oauth
sc_run "an empty ZAI value is dropped (subscription mode holds none; an empty pattern would match every file)" t_empty_zai
sc_run "an empty job token value is refused (exit 1)" t_empty_job
sc_run "project dir: <slug>/<id>.jsonl and <id>/subagents copied; other session, sibling and foreign dirs, symlinks, ~/.claude files not" t_pd_ok
sc_run "project dir with a slug of exactly 200 chars is copied" t_pd_ok 200
sc_run "project dir: a session file <id>.jsonl that is a symlink is not followed or copied, a miss" t_pd_symfile
for v in one two deep decoy-sid decoy-cwd garbage manyinit; do
  sc_run "project dir with hook events before the init event ($v): the init event decides, <id>.jsonl and <id>/subagents copied, no ::warning" t_pd_hooks "$v"
done
for v in symdir nodir badid-word badid-upper badid-trail badid-trav badid-glob cwd noinit hooks-cwd; do
  sc_run "project dir miss ($v): exit 0, nothing from HOME staged, miss in manifest.txt and a ::warning" t_pd_miss "$v"
done
sc_run "project dir miss (slug of 201 chars): exit 0, nothing from HOME staged, miss in manifest.txt and a ::warning" t_pd_miss long 201

# The self-test of the scan: the same cases against the step with one pass removed must be red.
for spec in "${canary_specs[@]}"; do
  set -- $spec
  sc_mut_check "canary $1 in $2" value "canary $1 in $2 refuses the upload (exit 1, no staging dir, no value in the output)" t_canary "$1" "$2"
done
for k in "${belt_kinds[@]}"; do
  for w in out outname; do
    sc_mut_check "format $k in $w" format "format $k in $w refuses the upload (exit 1, no staging dir, only a count)" t_belt "$k" "$w"
  done
done
for k in ghp ant key-rsa; do
  for w in session logs logname pj sub pjname; do
    sc_mut_check "format $k in $w" format "format $k in $w refuses the upload" t_belt "$k" "$w"
  done
done

# ---- the keep step ('Keep the session for analysis'), run: its run: body extracted from the real workflow ----
# Decision #267: the copy in RUNS_DIR is the runner host's; the step stays green (exit 0) whatever the host dir
# does, but it never stays silent: a missing RUNS_DIR, a missing source or a failed copy is a ::warning naming
# what was not kept. (Exit-code semantics are pinned as warning + exit 0: the analysis names a ::warning only.)
kp_state=""
kp_err=""
kp_prep() {
  if [ -z "$kp_state" ]; then
    kp_state=bad
    mkdir -p "$tmp/kp"
    kp_body > "$tmp/kp/body.sh"
    awk '/^        shell: / { sub(/^        shell: /, ""); print; exit }' <<<"$(kp_text)" > "$tmp/kp/shell.txt"
    if [ ! -s "$tmp/kp/body.sh" ]; then
      kp_err="$ag: no step '$kp_title' with a 'run: |' body (decision #267: the keep step stays before the owned tail)"
    elif grep -q -F '${{' "$tmp/kp/body.sh"; then
      kp_err="$ag: the keep step's run: body holds a \${{ }} expression (values reach it through env:)"
    else
      kp_state=ok
    fi
  fi
  [ "$kp_state" = ok ]
}
# kp_exec <runs dir value>: run the body in the sc_new workspace; C_RC, $C/out.txt, the host dir $C/runs.
kp_exec() {
  local sh flags
  if ! kp_prep; then C_WHY="$kp_err"; return 1; fi
  sh="$(cat "$tmp/kp/shell.txt")"
  if [ -z "$sh" ]; then flags="-e"
  elif [ "$sh" = bash ]; then flags="--noprofile --norc -eo pipefail"
  else flags="${sh#bash}"; flags="${flags//\{0\}/}"; fi
  (cd "$C_WS" && env -i PATH="$PATH" HOME="$C_H" GITHUB_WORKSPACE="$C_WS" RUNNER_TEMP="$C_RT" TMPDIR="$C/tmpdir" LC_ALL=C \
    OUT=.teamwright-agent RUN_ID=424242 MAIN=main RUNS_DIR="$1" TASK_ID=T-999 STAGE=analyze HOP=1 REPO=example/repo \
    timeout 60 bash $flags "$tmp/kp/body.sh") > "$C/out.txt" 2>&1
  C_RC=$?
  return 0
}
kp_warned() { grep -q -E '^::warning' "$C/out.txt"; }
kp_warn_names() { grep -q -i -E -- "$1" <<<"$(grep -E '^::warning' "$C/out.txt")"; }
kp_kept() { grep -r -q -F -- "$1" "$C/runs" 2>/dev/null; }
kp_ok() { # exit 0 and no bash error text
  if [ "$C_RC" != 0 ]; then C_WHY="exit $C_RC, not 0 (the host copy must not turn the job red)"; return 1; fi
  if grep -q -i -E 'syntax error|command not found|unbound variable' "$C/out.txt"; then C_WHY="a bash error in the output"; return 1; fi
  return 0
}
t_kp_clean() {
  sc_new kp-clean
  mkdir -p "$C/runs"
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_kept MARK-session && kp_kept MARK-preflight && kp_kept MARK-tools && kp_kept MARK-pj-main || { C_WHY="a source was not copied under RUNS_DIR (session, preflight, logs or the CLI project)"; return 1; }
  kp_warned && { C_WHY="a ::warning although everything was kept"; return 1; }
  return 0
}
t_kp_nodir() { # <missing|empty|file>: RUNS_DIR is not a directory
  sc_new "kp-nodir-$1"
  local v="$C/nope"
  [ "$1" = empty ] && v=""
  [ "$1" = file ] && { : > "$C/runs"; v="$C/runs"; }
  kp_exec "$v" || return 1
  kp_ok || return 1
  kp_warned || { C_WHY="no ::warning: the step ended green having kept nothing, silently"; return 1; }
  kp_warn_names 'RUNS_DIR|not kept|nothing' || { C_WHY="the ::warning does not name RUNS_DIR or that nothing was kept"; return 1; }
  [ -e "$C/nope" ] && { C_WHY="the step created the missing RUNS_DIR itself"; return 1; }
  return 0
}
t_kp_src() { # <out|logs|projects>: one source is missing, the others are still kept, a ::warning names it
  sc_new "kp-src-$1"
  mkdir -p "$C/runs"
  local pat gone
  case "$1" in
    out) rm -rf "$C_WS/.teamwright-agent"; pat='agent|OUT'; gone=MARK-tools ;;
    logs) rm -rf "$C_WS/.teamwright/logs"; pat='logs'; gone=MARK-session ;;
    projects) rm -rf "$C_H/.claude/projects"; pat='projects|\.claude'; gone=MARK-session ;;
  esac
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_warned || { C_WHY="no ::warning for the missing source ($1): the step went on silently"; return 1; }
  kp_warn_names "$pat" || { C_WHY="the ::warning does not name the missing source ($1)"; return 1; }
  kp_kept "$gone" || { C_WHY="the other sources were not kept after one source was missing"; return 1; }
  return 0
}
t_kp_destfail() { # the per-run dir RUNS_DIR/<run id> is a regular file: every copy into it fails
  sc_new kp-destfail
  mkdir -p "$C/runs"
  : > "$C/runs/424242"
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_warned || { C_WHY="no ::warning: a failed copy went unreported"; return 1; }
  kp_warn_names 'RUNS_DIR|424242|not kept|failed' || { C_WHY="the ::warning does not name what was not kept"; return 1; }
  return 0
}
# Failure-branch bite of the keep step (third spawn, on 20731cc9): the per-run dir exists, so every branch below is
# reached past the mkdir; each case fails exactly one call (one source's copy, the git log) and the rest still runs.
t_kp_cpfail() { # the per-run dir exists, but RUNS_DIR/<run id>/agent is a regular file: only the copy of $OUT fails
  sc_new kp-cpfail
  mkdir -p "$C/runs/424242"
  : > "$C/runs/424242/agent"
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_warned || { C_WHY="no ::warning: the failed copy of \$OUT into an existing per-run dir went unreported"; return 1; }
  kp_warn_names 'agent|OUT' || { C_WHY="the ::warning does not name the source whose copy failed (\$OUT, agent)"; return 1; }
  kp_kept MARK-tools && kp_kept MARK-pj-main || { C_WHY="the other sources were not kept after one copy failed"; return 1; }
  return 0
}
t_kp_gitlog() { # origin/<main> is missing: git log fails, commits.txt is not kept, a ::warning names it
  sc_new kp-gitlog
  mkdir -p "$C/runs"
  (cd "$C_WS" && env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git update-ref -d refs/remotes/origin/main) > /dev/null 2>&1
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_warned || { C_WHY="no ::warning: the failed git log (commits.txt not kept) went unreported"; return 1; }
  kp_warn_names 'commits' || { C_WHY="the ::warning does not name commits.txt"; return 1; }
  kp_kept MARK-session && kp_kept MARK-tools && kp_kept MARK-pj-main || { C_WHY="the sources were not kept"; return 1; }
  return 0
}
t_kp_links() { # sc_new plants symlinks to $C_OUTSIDE in the CLI project dir: copied as links, never followed
  sc_new kp-links
  mkdir -p "$C/runs"
  kp_exec "$C/runs" || return 1
  kp_ok || return 1
  kp_kept MARK-outside && { C_WHY="a symlink was followed: the content outside the sources was copied under RUNS_DIR"; return 1; }
  [ -L "$C/runs/424242/projects/$C_SLUG/link-pj.jsonl" ] || { C_WHY="the symlink link-pj.jsonl was not kept as a symlink"; return 1; }
  return 0
}
kp_run() { sc_check "keep step: $1" "${@:2}"; }
kp_run "everything is kept under RUNS_DIR/<run id> (session, preflight, logs, CLI project), exit 0, no ::warning" t_kp_clean
for v in missing empty file; do
  kp_run "RUNS_DIR $v: exit 0 and a ::warning naming RUNS_DIR / that nothing was kept" t_kp_nodir "$v"
done
for v in out logs projects; do
  kp_run "source $v missing: exit 0, a ::warning naming it, the other sources still kept" t_kp_src "$v"
done
kp_run "a failed copy into RUNS_DIR/<run id>: exit 0 and a ::warning (not swallowed by 2>/dev/null)" t_kp_destfail
kp_run "one copy into an existing RUNS_DIR/<run id> fails (\$OUT): exit 0, a ::warning naming it, the others kept" t_kp_cpfail
kp_run "git log origin/<main>..HEAD fails: exit 0, a ::warning naming commits.txt, the sources kept" t_kp_gitlog
kp_run "symlinks in the sources are kept as symlinks, never followed (no outside content under RUNS_DIR)" t_kp_links

# T-088: the owned list and fragments (R11) agree with the real ci.yml, and say what the retired
# guards said (test-side reads of the guard's own copies; the guard checks them too, see below).
# has_block <file> <fragment>: the fragment's lines occur in the file as consecutive lines.
has_block() {
  awk -v frag="$2" 'BEGIN { while ((getline l < frag) > 0) F[++n] = l } { L[++m] = $0 }
    END { if (n == 0) exit 1; for (s = 1; s + n - 1 <= m; s++) { for (k = 1; k <= n && L[s + k - 1] == F[k]; k++); if (k > n) exit 0 } exit 1 }' "$1"
}
# frag_kind <fragment>: the action of the fragment's step (its first line holding the word uses,
# the step-ending last line excluded): setup-node, rust-cache, cache/save, pnpm/action-setup.
frag_kind() {
  sed '$d' "$1" | grep -i -E '(^|[^A-Za-z0-9_])uses([^A-Za-z0-9_]|$)' | sed -n 1p |
    grep -o -i -E 'setup-node|rust-cache|cache/save|pnpm/action-setup' | sed -n 1p | tr 'A-Z' 'a-z'
}
expect "owned list $alines is not empty" test -s "$alines"
while IFS= read -r al || [ -n "$al" ]; do
  expect "owned line '$al' occurs in the real ci.yml" grep -q -x -F -- "$al" "$real/ci.yml"
  expect "owned line '$al' holds the word uses and names no saving action" \
    bash -c 'grep -q -i -E "(^|[^a-z0-9_])uses([^a-z0-9_]|\$)" <<<"$1" && ! grep -q -i -E "actions/cache@|actions/cache/save|cache/save|rust-cache|setup-node|pnpm/action-setup" <<<"$1"' _ "$al"
done < "$alines"
nfrag=0
for fr in "$csd"/*; do
  [ -f "$fr" ] || continue
  nfrag=$((nfrag + 1))
  expect "fragment $fr starts with a step line" bash -c '[[ "$(head -n 1 "$1")" == "      - "* ]]' _ "$fr"
  expect "fragment $fr ends on a step line or a job key line" bash -c 'l="$(tail -n 1 "$1")"; [[ "$l" == "      - "* ]] || [[ "$l" =~ ^\ \ [A-Za-z0-9_-]+:$ ]]' _ "$fr"
  expect "fragment $fr occurs byte for byte in the real ci.yml" has_block "$real/ci.yml" "$fr"
  body="$(sed '$d' "$fr")"
  # Review 1 finding 1: one step (line 1 the only '      - ' line of the body, one uses line, the
  # uses line one owned action at the step's key column), and per kind the pinned lines at fixed
  # positions, so no scalar opened above can hold them and no value continues below them.
  expect "fragment $fr: one step line" test "$(grep -c '^      - ' <<<"$body")" = 1
  expect "fragment $fr: one line holds the word uses" test "$(grep -c -i -E '(^|[^A-Za-z0-9_])uses([^A-Za-z0-9_]|$)' <<<"$body")" = 1
  expect "fragment $fr: the uses line is an owned action at the step's key column" \
    bash -c 'grep -q -x -E "      (- |  )uses: (actions/setup-node|Swatinem/rust-cache|actions/cache/save|pnpm/action-setup)@[A-Za-z0-9._-]+" <<<"$(grep -i -E "(^|[^A-Za-z0-9_])uses([^A-Za-z0-9_]|\$)" <<<"$1")"' _ "$body"
  l1="$(sed -n 1p "$fr")"; l2="$(sed -n 2p "$fr")"; l3="$(sed -n 3p "$fr")"; l4="$(sed -n 4p "$fr")"
  case "$(frag_kind "$fr")" in
    setup-node)
      expect "setup-node fragment $fr: line 1 the uses line, line 2 with:, line 3 package-manager-cache: false" \
        test "${l1:0:14}|$l2|$l3" = "      - uses: |        with:|          package-manager-cache: false"
      expect "setup-node fragment $fr: line 4 not blank, at most 10 leading spaces" bash -c '[[ "$1" =~ ^\ {0,10}[^\ ] ]]' _ "$l4"
      expect "setup-node fragment $fr: one with line" test "$(grep -c -i -E '(^|[^A-Za-z0-9_])with([^A-Za-z0-9_]|$)' <<<"$body")" = 1
      expect "setup-node fragment $fr: the raw cache on no other line" test "$(grep -c -i 'cache' <<<"$body")" = 1 ;;
    rust-cache)
      expect "rust-cache fragment $fr: line 1 the uses line, line 2 with:, line 3 save-if on main" \
        test "${l1:0:14}|$l2|$l3" = "      - uses: |        with:|          save-if: \${{ github.ref == 'refs/heads/main' }}"
      expect "rust-cache fragment $fr: line 4 not blank, at most 10 leading spaces" bash -c '[[ "$1" =~ ^\ {0,10}[^\ ] ]]' _ "$l4"
      expect "rust-cache fragment $fr: one with line" test "$(grep -c -i -E '(^|[^A-Za-z0-9_])with([^A-Za-z0-9_]|$)' <<<"$body")" = 1
      expect "rust-cache fragment $fr: one save-if line" test "$(grep -c -i 'save-if' <<<"$body")" = 1 ;;
    cache/save)
      expect "cache/save fragment $fr: line 1 a plain name" grep -q -x -E '      - name: [A-Za-z0-9 ()._-]+' <<<"$l1"
      expect "cache/save fragment $fr: line 2 the main if:, one \${{ }} ending the line" \
        bash -c '[[ "$1" == "        if: \${{ github.ref == '"'"'refs/heads/main'"'"' && "*"}}" ]] && [ "$(grep -o -F "\${{" <<<"$1" | wc -l)" -eq 1 ] && [ "$(grep -o -F "}}" <<<"$1" | wc -l)" -eq 1 ]' _ "$l2"
      expect "cache/save fragment $fr: line 3 not blank, at most 8 leading spaces" bash -c '[[ "$1" =~ ^\ {0,8}[^\ ] ]]' _ "$l3"
      expect "cache/save fragment $fr: one if line" test "$(grep -c -i -E '(^|[^A-Za-z0-9_])if([^A-Za-z0-9_]|$)' <<<"$body")" = 1
      expect "cache/save fragment $fr: no ||" test -z "$(grep -F '||' <<<"$body")" ;;
    pnpm/action-setup)
      expect "pnpm/action-setup fragment $fr: no cache" test -z "$(grep -i 'cache' <<<"$body")" ;;
    *)
      expect "fragment $fr: its step uses setup-node, rust-cache, cache/save or pnpm/action-setup" false ;;
  esac
done
expect "owned fragments in $csd: at least one" test "$nfrag" -gt 0
# The real cache steps are all owned: each kind the retired guards covered has a fragment.
for kind in setup-node rust-cache cache/save pnpm/action-setup; do
  expect "owned fragments in $csd: one for $kind" bash -c 'for f in "$1"/*; do [ -f "$f" ] || continue; grep -q -i -F -- "$2" <<<"$(sed "\$d" "$f")" && exit 0; done; exit 1' _ "$csd" "$kind"
done

# ---- usage and cannot run -------------------------------------------------------------------
run "usage: no argument"           2 'usage'
run "usage: two arguments"         2 'usage' "$real" "$real"
run "cannot run: missing dir"      3 'cannot run' "$tmp/absent"
run "cannot run: a file, not a dir" 3 'cannot run' "$real/ci.yml"
mkdir -p "$tmp/empty"
run "cannot run: no workflow file" 3 'cannot run' "$tmp/empty"
# A file with no top-level jobs: is not a workflow: never a pass (validation 2 sweep).
mkdir -p "$tmp/no-jobs"
printf 'on:\n  push:\npermissions:\n  contents: read\n' > "$tmp/no-jobs/ci.yml"
run "cannot run: no jobs:"         3 'no top-level jobs' "$tmp/no-jobs"
# Validation 1 survivor S13: awk failing is exit 3, never a pass. A fake awk (exit 2) first on
# PATH, only for this one guard run; nothing else in the guard's path is replaced.
mkdir -p "$tmp/fake-awk"
printf '#!/bin/sh\nexit 2\n' > "$tmp/fake-awk/awk"
chmod +x "$tmp/fake-awk/awk"
saved_path="$PATH"
PATH="$tmp/fake-awk:$PATH"
run "cannot run: awk fails (exit 2)" 3 'cannot run: awk failed \(exit 2\)' "$real"
PATH="$saved_path"
# The owned header copy (R7) is a guard input like release-job.yml: missing, or not ending in the
# line `jobs:` (a truncated copy would compare only part of the header), is never a pass. The
# guard is copied next to its release-job.yml; the header copy is left out or truncated.
owned_guard() {
  mkdir -p "$tmp/$1"
  cp -p "$guard" scripts/ci/release-job.yml "$upl" "$tgs" "$alines" "$tmp/$1/" 2>/dev/null
  cp -pR "$csd" "$tmp/$1/" 2>/dev/null
}
real_guard="$guard"
if owned_guard g-header-missing; then
  guard="$tmp/g-header-missing/release-guard.sh"
  run "cannot run: owned header copy missing" 3 'cannot run' "$real"
fi
guard="$real_guard"
if owned_guard g-header-no-jobs; then
  head_lines "$owned_src" | sed '$d' > "$tmp/g-header-no-jobs/release-header.yml"
  guard="$tmp/g-header-no-jobs/release-guard.sh"
  run "cannot run: owned header copy does not end in jobs:" 3 'cannot run' "$real"
fi
guard="$real_guard"
# Review 3 finding 3: a copy with a `jobs:` line before its last line would let R7 stop comparing
# at that line; never a pass (characterization: the guard already refuses it).
if owned_guard g-header-jobs-mid; then
  head_lines "$owned_src" | sed '1a jobs:' > "$tmp/g-header-jobs-mid/release-header.yml"
  guard="$tmp/g-header-jobs-mid/release-guard.sh"
  run "cannot run: owned header copy has jobs: before its last line" 3 'cannot run' "$real"
fi
guard="$real_guard"
# T-084: the owned upload copy (R9) is a guard input too: missing, empty, or not starting with the
# uses line (a copy cut at the top would compare the wrong lines) is never a pass. The guard is
# copied next to its other two owned copies; the upload copy is left out or broken.
upload_guard() {
  mkdir -p "$tmp/$1"
  if ! cp -p "$guard" scripts/ci/release-job.yml scripts/ci/release-header.yml "$tgs" "$alines" "$tmp/$1/" || ! cp -pR "$csd" "$tmp/$1/"; then
    echo "FAIL $1: cannot copy the guard and its owned copies (fix the test)" >&2
    failed=$((failed + 1))
    return 1
  fi
}
if upload_guard g-upload-missing; then
  guard="$tmp/g-upload-missing/release-guard.sh"
  run "cannot run: owned upload copy missing" 3 'cannot run.*release-upload\.yml' "$real"
fi
guard="$real_guard"
if upload_guard g-upload-empty; then
  : > "$tmp/g-upload-empty/release-upload.yml"
  guard="$tmp/g-upload-empty/release-guard.sh"
  run "cannot run: owned upload copy empty" 3 'cannot run.*release-upload\.yml' "$real"
fi
guard="$real_guard"
if upload_guard g-upload-no-uses; then
  sed 1d "$upl" > "$tmp/g-upload-no-uses/release-upload.yml"
  guard="$tmp/g-upload-no-uses/release-guard.sh"
  run "cannot run: owned upload copy does not start with the uses line" 3 'cannot run.*release-upload\.yml' "$real"
fi
guard="$real_guard"
# T-087: the owned send-step copy (R10) is a guard input too: missing, empty, holding no token (a
# copy with nothing to align on) or not starting with the send step's name line (a copy cut at
# the top) is never a pass. The guard is copied next to its other three owned copies.
tgs_guard() {
  mkdir -p "$tmp/$1"
  if ! cp -p "$guard" scripts/ci/release-job.yml scripts/ci/release-header.yml "$upl" "$alines" "$tmp/$1/" || ! cp -pR "$csd" "$tmp/$1/"; then
    echo "FAIL $1: cannot copy the guard and its owned copies (fix the test)" >&2
    failed=$((failed + 1))
    return 1
  fi
}
if tgs_guard g-tgs-missing; then
  guard="$tmp/g-tgs-missing/release-guard.sh"
  run "cannot run: owned send-step copy missing" 3 'cannot run.*telegram-send-step\.yml' "$real"
fi
guard="$real_guard"
if tgs_guard g-tgs-empty; then
  : > "$tmp/g-tgs-empty/telegram-send-step.yml"
  guard="$tmp/g-tgs-empty/release-guard.sh"
  run "cannot run: owned send-step copy empty" 3 'cannot run.*telegram-send-step\.yml' "$real"
fi
guard="$real_guard"
if tgs_guard g-tgs-no-token; then
  grep -v -i -F 'secrets.telegram_' "$tgs" > "$tmp/g-tgs-no-token/telegram-send-step.yml"
  guard="$tmp/g-tgs-no-token/release-guard.sh"
  run "cannot run: owned send-step copy holds no token" 3 'cannot run.*telegram-send-step\.yml' "$real"
fi
guard="$real_guard"
if tgs_guard g-tgs-no-name; then
  sed 1d "$tgs" > "$tmp/g-tgs-no-name/telegram-send-step.yml"
  guard="$tmp/g-tgs-no-name/release-guard.sh"
  run "cannot run: owned send-step copy does not start with the name line" 3 'cannot run.*telegram-send-step\.yml' "$real"
fi
guard="$real_guard"

# T-088: the owned list scripts/ci/action-lines.txt and the owned fragments scripts/ci/cache-steps/
# (R11) are guard inputs too. r11_guard <name>: the guard and all its owned copies in
# $tmp/<name>/g, a copy of ok-release in $tmp/<name>/wf.
r11_guard() {
  mkdir -p "$tmp/$1/g" "$tmp/$1/wf"
  if ! cp -p "$real_guard" scripts/ci/release-job.yml scripts/ci/release-header.yml "$upl" "$tgs" "$alines" "$tmp/$1/g/" ||
     ! cp -pR "$csd" "$tmp/$1/g/" || ! cp -p "$owned_src" "$tmp/$1/wf/" ||
     { [ -f "$wh" ] && ! cp -p "$wh" "$tmp/$1/g/"; } ||
     { [ -f "$gdh" ] && ! cp -p "$gdh" "$tmp/$1/g/"; } ||
     { [ -f "$gwj" ] && ! cp -p "$gwj" "$tmp/$1/g/"; }; then
    echo "FAIL $1: cannot copy the guard and its owned copies (fix the test)" >&2
    failed=$((failed + 1))
    return 1
  fi
}
# r11_cannot <name> <label> <ERE>: the guard copy in $tmp/<name>/g on $tmp/<name>/wf is exit 3.
r11_cannot() {
  guard="$tmp/$1/g/release-guard.sh"
  run "$2" 3 "$3" "$tmp/$1/wf"
  guard="$real_guard"
}
if r11_guard g-alines-missing; then
  rm -f "$tmp/g-alines-missing/g/action-lines.txt"
  r11_cannot g-alines-missing "cannot run: owned action lines missing" 'cannot run.*action-lines\.txt'
fi
if r11_guard g-alines-empty; then
  : > "$tmp/g-alines-empty/g/action-lines.txt"
  r11_cannot g-alines-empty "cannot run: owned action lines empty" 'cannot run.*action-lines\.txt'
fi
if r11_guard g-steps-missing; then
  rm -rf "$tmp/g-steps-missing/g/cache-steps"
  r11_cannot g-steps-missing "cannot run: owned fragment dir missing" 'cannot run.*cache-steps'
fi
if r11_guard g-steps-empty; then
  rm -f "$tmp/g-steps-empty/g/cache-steps"/*
  r11_cannot g-steps-empty "cannot run: owned fragment dir empty" 'cannot run.*cache-steps'
fi
# frag_build <name> <fragment basename> <sed script> [<env block>]: the fragment edited by the sed
# script in the guard's copy AND inserted at the end of the gate job of the workflow copy, so the
# edited fragment occurs byte for byte and only the guard's check of its own copy can refuse it
# (the copy and ci.yml loosened together). A fragment ending on a job key line `  windows:` is
# completed by ok-release's own `  windows:` line; any other is followed by a run: line. An empty
# sed script leaves the fragment as it is. The env block (T-088 r3, decision #128), when given, is
# inserted as the env: of the `make check` step right before the fragment (T-262: the gate job's head is
# an owned copy, so no job-level env: fits there), outside every fragment: the place an anchor
# (`&c cache`) sits for an alias key inside the fragment (review 2 finding 1, N1-N4).
frag_build() {
  local n="$1" base="$2" sc="$3" envb="${4:-}" fr t e c nx
  r11_guard "$n" || return 1
  fr="$tmp/$n/g/cache-steps/$base"
  if [ ! -f "$csd/$base" ]; then
    echo "FAIL $n: $csd/$base not found (fix the test with the owned fragments)" >&2
    failed=$((failed + 1))
    return 1
  fi
  if [ -n "$sc" ]; then
    sed -e "$sc" "$csd/$base" > "$fr"
    if cmp -s "$csd/$base" "$fr"; then
      echo "FAIL $n: the edit did not apply to $base (fix the test)" >&2
      failed=$((failed + 1))
      return 1
    fi
  fi
  t="$tmp/$n/ins"
  e="$tmp/$n/env"
  if [ -n "$envb" ]; then printf '        env:\n%s\n' "$(sed 's/^/    /' <<<"$envb")" > "$e"; else : > "$e"; fi
  # A fragment whose last line is the first line of another owned fragment (pnpm/action-setup
  # ends on the windows setup-node line) is completed by that fragment, so its end line is covered
  # as in the real ci.yml and only the self-check can refuse the case.
  nx=""
  for c in "$csd"/*; do
    [ "$(basename "$c")" != "$base" ] && [ "$(head -n 1 "$c")" = "$(tail -n 1 "$fr")" ] && nx="$c"
  done
  if [ "$(tail -n 1 "$fr")" = "  windows:" ]; then sed '$d' "$fr" > "$t"
  elif [ -n "$nx" ]; then { sed '$d' "$fr"; cat "$nx"; echo "        run: echo next"; } > "$t"
  else { cat "$fr"; echo "        run: echo next"; } > "$t"; fi
  if [ "$(sed -n 31p "$owned_src")" != "    runs-on: ubuntu-24.04" ] || [ "$(sed -n 34p "$owned_src")" != "      - run: make check" ]; then
    echo "FAIL $n: ok-release gate job moved (lines 31 and 34; fix the test)" >&2
    failed=$((failed + 1))
    return 1
  fi
  awk -v t="$t" -v e="$e" '{ print }
    NR == 34 { while ((getline l < e) > 0) print l; while ((getline l < t) > 0) print l }' "$owned_src" > "$tmp/$n/wf/ci.yml"
}
# frag_case <name> <fragment basename> <label> <sed script> [<env block>]: frag_build, then exit 3
# naming the fragment.
frag_case() {
  frag_build "$1" "$2" "$4" "${5:-}" || return
  r11_cannot "$1" "$3" "cannot run.*$(ere "$2")"
}
# frag_ok <name> <fragment basename> <label> <sed script> [<env block>]: frag_build, then exit 0
# (an edit the self-check must not refuse: no over-reach).
frag_ok() {
  frag_build "$1" "$2" "$4" "${5:-}" || return
  guard="$tmp/$1/g/release-guard.sh"
  run "$3" 0 'ok:' "$tmp/$1/wf"
  guard="$real_guard"
}
# T-283: the pinned-tools cache saves (gate and windows) are owned fragments, saved from main only.
# Both files must exist (frag_build fails when one is missing), be cache/save steps, and a
# fragment whose if: lacks the main operand, holds || or a second if: is refused like any save.
for pt in gate-pinned-tools-save.yml windows-pinned-tools-save.yml; do
  expect "T-283: owned fragment $pt exists" test -f "$csd/$pt"
  expect "T-283: owned fragment $pt is a cache/save step" bash -c 'grep -q -E "^        uses: actions/cache/save@[A-Za-z0-9._-]+$" "$1"' _ "$csd/$pt"
  expect "T-283: owned fragment $pt saves from main only" bash -c 'grep -q -F "        if: \${{ github.ref == '"'"'refs/heads/main'"'"' && " "$1"' _ "$csd/$pt"
  expect "T-283: owned fragment $pt keys on the restore step primary key" bash -c 'grep -q "cache-primary-key" "$1"' _ "$csd/$pt"
done
frag_case g-frag-pinned-gate-save-no-main gate-pinned-tools-save.yml "cannot run: pinned-tools gate save fragment whose if: lacks the main operand (T-283)" \
  "s/github.ref == 'refs\/heads\/main' && //"
frag_case g-frag-pinned-win-save-no-main windows-pinned-tools-save.yml "cannot run: pinned-tools windows save fragment whose if: lacks the main operand (T-283)" \
  "s/github.ref == 'refs\/heads\/main' && //"
frag_case g-frag-pinned-gate-save-or gate-pinned-tools-save.yml "cannot run: pinned-tools gate save fragment whose if: holds || (T-283)" \
  's/^\(        if: .*\) }}$/\1 || always() }}/'
frag_case g-frag-pinned-win-save-or windows-pinned-tools-save.yml "cannot run: pinned-tools windows save fragment whose if: holds || (T-283)" \
  's/^\(        if: .*\) }}$/\1 || always() }}/'
frag_case g-frag-sn-cache-pnpm gate-setup-node.yml "cannot run: setup-node fragment with cache: pnpm instead of package-manager-cache: false" \
  's/^          package-manager-cache: false$/          cache: pnpm/'
frag_case g-frag-sn-cache-added gate-setup-node.yml "cannot run: setup-node fragment with cache: pnpm beside package-manager-cache: false" \
  '/^          package-manager-cache: false$/a\          cache: pnpm'
frag_case g-frag-rust-save-if-true windows-rust-cache.yml "cannot run: rust-cache fragment with save-if: true" \
  's/^          save-if: .*$/          save-if: true/'
frag_case g-frag-rust-two-save-if windows-rust-cache.yml "cannot run: rust-cache fragment with a second save-if: true after the main one (the last one wins)" \
  '/^          save-if: /a\          save-if: true'
frag_case g-frag-save-two-if gate-cargo-save.yml "cannot run: cache/save fragment with a second if: without the main operand (the last one wins)" \
  '2a\        if: ${{ steps.cargo-registry.outputs.cache-hit != '"'"'true'"'"' }}'
frag_case g-frag-save-no-main gate-cargo-save.yml "cannot run: cache/save fragment whose if: lacks the main operand" \
  "s/github.ref == 'refs\/heads\/main' && //"
frag_case g-frag-save-or gate-cargo-save.yml "cannot run: cache/save fragment whose if: holds ||" \
  's/^\(        if: .*\) }}$/\1 || always() }}/'
frag_case g-frag-pnpm-cache windows-pnpm-action-setup.yml "cannot run: pnpm/action-setup fragment with cache: true" \
  '1a\        with:\n          cache: true'
frag_case g-frag-short-end gate-setup-node.yml "cannot run: fragment not ending on a step-ending line (a key could be appended)" \
  '$d'
frag_case g-frag-comment-end gate-setup-node.yml "cannot run: fragment ending on a comment line (the next key joins the step)" \
  '$s/^.*$/      # end of the step/'
frag_case g-frag-no-step-start gate-cargo-save.yml "cannot run: fragment not starting with a step line (keys before it are unpinned)" \
  '1d'
# T-088 review 1 finding 1 (probes A-G, /root/.claude/jobs/97682091/tmp/t088-review/probe.py): the
# fragment and the workflow edited together; each passed the line-presence checks of round 1.
# One step per fragment: line 1 is the only `      - ` line of the body, one line holds uses.
frag_case g-frag-second-step-actions-cache windows-rust-cache.yml "cannot run: rust-cache fragment with a second step actions/cache (probe A: saves on every ref)" \
  '$i\      - uses: actions/cache@v4\n        with:\n          path: x\n          key: y'
frag_case g-frag-second-step-rust-cache windows-pnpm-save.yml "cannot run: cache/save fragment with a second step rust-cache (probe D: default save-if true)" \
  '$i\      - uses: Swatinem/rust-cache@v2'
frag_case g-frag-second-step-setup-node windows-pnpm-action-setup.yml "cannot run: pnpm/action-setup fragment with a second step setup-node without package-manager-cache (probe E: auto-cache)" \
  '$c\      - uses: actions/setup-node@v5\n        with:\n          node-version: "20.19"\n      - name: Path of the pnpm store'
frag_case g-frag-second-step-run windows-rust-cache.yml "cannot run: a second step line inside a fragment (one step per fragment)" \
  '$i\      - run: echo second'
frag_case g-frag-uses-other-action gate-setup-node.yml "cannot run: a fragment whose uses line runs an unlisted action naming setup-node in a comment" \
  '1s/^.*$/      - uses: someone\/saver@v1 # setup-node/'
# The pinned with: key right under `        with:` (probes F, G: moved to env:, the input unset).
frag_case g-frag-sn-pmc-under-env gate-setup-node.yml "cannot run: setup-node fragment with package-manager-cache: false under env:, not with: (probe F)" \
  '/^          package-manager-cache: false$/i\        env:'
frag_case g-frag-rust-save-if-under-env windows-rust-cache.yml "cannot run: rust-cache fragment with save-if under env:, not with: (probe G)" \
  's/^        with:$/        env:/'
frag_case g-frag-sn-second-with gate-setup-node.yml "cannot run: setup-node fragment with a second with: (the last one wins, package-manager-cache unset)" \
  '$i\        with:\n          node-version: "20"'
# The pinned line held by a multi-line scalar opened on the line above, or continued on the line
# below (PyYAML 6.0.1: x = "y package-manager-cache: false z"; save-if = "${{ ... }} || true").
frag_case g-frag-sn-pmc-in-quoted-scalar gate-setup-node.yml "cannot run: setup-node fragment whose package-manager-cache line is inside a double-quoted scalar" \
  '/^          package-manager-cache: false$/{
i\          x: "y
a\          z"
}'
frag_case g-frag-rust-save-if-continued windows-rust-cache.yml "cannot run: rust-cache fragment whose save-if value continues on the next line" \
  '/^          save-if: /a\            || true'
# The cache/save step-level if: (probes B, C): at the step's key column, one ${{ }} that ends the line.
frag_case g-frag-sn-name-quote gate-setup-node.yml "cannot run: setup-node fragment whose line 1 is a name opening a double-quoted scalar over with: and package-manager-cache (the uses line below)" \
  '1c\      - name: "x\n        with:\n          package-manager-cache: false\n        y"\n        uses: actions/setup-node@v5
2,4d'
frag_case g-frag-save-if-under-with windows-pnpm-save.yml "cannot run: cache/save fragment with its if: under with: (probe B: no step-level if)" \
  '/^        if: /{
h
d
}
/^        with:$/{
G
s/\n        if: /\n          if: /
}'
frag_case g-frag-save-if-string windows-pnpm-save.yml "cannot run: cache/save fragment whose if: has text outside \${{ }} (probe C: always true)" \
  's/^\(        if: .*\) }}$/\1 }} \&\& ${{ true }}/'
frag_case g-frag-save-if-continued windows-pnpm-save.yml "cannot run: cache/save fragment whose if: value continues on the next line (text outside \${{ }})" \
  '/^        if: /a\          ${{ true }}'
frag_case g-frag-save-if-indented windows-pnpm-save.yml "cannot run: cache/save fragment whose if: line is indented past the step's key column (the main prefix only as a substring)" \
  's/^        if: /          if: /'
frag_case g-frag-save-name-quote windows-pnpm-save.yml "cannot run: cache/save fragment whose name opens a double-quoted scalar holding the if: line" \
  '1s/name: /name: "/
/^        if: /a\        z"'

# T-088 r3 (decision #128, review 2 finding 1, probes N1-N4 in reviews/2.md): a YAML alias used as
# a key spells cache, with, if or save-if with none of those words on the fragment's line, so the
# self-check's word counts (premises R6, R8) do not see it; the anchor sits in ci.yml outside every
# fragment (the env: of the step before it). No alias in a fragment: the raw `*` in a fragment body is exit 3.
# No anchor in a fragment: the raw `&` outside `&&` in a fragment body is exit 3. `&&` (the real
# cache/save if: lines) stays accepted.
frag_case g-frag-alias-sn-cache-pnpm gate-setup-node.yml "cannot run: setup-node fragment with an alias key *c : pnpm, anchor &c cache outside the fragment (N1: with.cache = pnpm)" \
  '/^          node-version: "20.19"$/a\          *c : pnpm' \
  '      VOICEN_K: &c cache'
frag_case g-frag-alias-pnpm-cache windows-pnpm-action-setup.yml "cannot run: pnpm/action-setup fragment with with: and an alias key *c : true, anchor &c cache outside (N2: with.cache = true)" \
  '1a\        with:\n          *c : true' \
  '      VOICEN_K: &c cache'
frag_case g-frag-alias-rust-save-if windows-rust-cache.yml "cannot run: rust-cache fragment with an alias key *s : true after save-if, anchor &s save-if outside (N3: the last save-if wins)" \
  '/^          save-if: /a\          *s : true' \
  '      VOICEN_K: &s save-if'
frag_case g-frag-alias-save-if windows-pnpm-save.yml "cannot run: cache/save fragment with an alias key *i : \${{ always() }}, anchor &i if outside (N4: the last if wins)" \
  '/^        uses: actions\/cache\/save@/a\        *i : ${{ always() }}' \
  '      VOICEN_K: &i if'
frag_case g-frag-alias-value gate-setup-node.yml "cannot run: setup-node fragment with an alias as a value (node-version: *v, anchor &v outside; no alias in a fragment at all)" \
  's/^          node-version: "20.19"$/          node-version: *v/' \
  '      VOICEN_V: &v "20.19"'
frag_case g-frag-anchor-sn gate-setup-node.yml "cannot run: setup-node fragment holding an anchor (node-version: &v ...)" \
  's/^          node-version: "20.19"$/          node-version: \&v "20.19"/'
# T-179 (T-088 r4#1): an anchor name starting with `&` (`&&v`) is not an `&&` of an if: line; only `&& `
# (two ampersands and a space) is allowed in a fragment body.
frag_case g-frag-anchor-ampersand-name gate-setup-node.yml "cannot run: setup-node fragment holding an anchor named &v spelled &&v (node-version: &&v ...)" \
  's/^          node-version: "20.19"$/          node-version: \&\&v "20.19"/'
frag_case g-frag-anchor-save-beside-and gate-cargo-save.yml "cannot run: cache/save fragment holding an anchor (key: &k ...) beside the && of its if: line" \
  's/^          key: /          key: \&k /'
frag_ok g-frag-ok-save-if-second-and windows-pnpm-save.yml "ok: cache/save fragment whose if: holds a second && (&& is not an anchor)" \
  "2s/ }}\$/ \\&\\& github.event_name == 'push' }}/"
frag_ok g-frag-ok-anchor-alias-outside gate-setup-node.yml "ok: an anchor and an alias in ci.yml outside every fragment, fragments as owned (the rule reads fragments only)" \
  '' \
  '      VOICEN_V: &v "20.19"
      VOICEN_W: *v'

# T-202: the owned head copies (R14) are guard inputs too: missing, empty, not ending in their only
# jobs: line or holding no permissions: line is never a pass. cguard <name> builds the guard next to
# its owned copies and a contour-heads dir made from the heads of ok-contour (the real copies are the
# developer's; fixtures and copies are checked against each other above).
cguard() {
  mkdir -p "$tmp/$1/contour-heads"
  if ! cp -p "$real_guard" scripts/ci/release-job.yml scripts/ci/release-header.yml "$upl" "$tgs" "$alines" "$tmp/$1/" ||
     ! cp -pR "$csd" "$tmp/$1/" || { [ -f "$cu" ] && ! cp -p "$cu" "$tmp/$1/"; } ||
     { [ -f "$cpf" ] && ! cp -p "$cpf" "$tmp/$1/"; } ||
     { [ -f "$crf" ] && ! cp -p "$crf" "$tmp/$1/"; } ||
     { [ -f "$wh" ] && ! cp -p "$wh" "$tmp/$1/"; } ||
     { [ -f "$gdh" ] && ! cp -p "$gdh" "$tmp/$1/"; } ||
     { [ -f "$gwj" ] && ! cp -p "$gwj" "$tmp/$1/"; }; then
    echo "FAIL $1: cannot copy the guard and its owned copies (fix the test)" >&2
    failed=$((failed + 1))
    return 1
  fi
  head_lines "$fx/ok-contour/teamwright-agent.yml" > "$tmp/$1/contour-heads/teamwright-agent.yml"
  head_lines "$fx/ok-contour/teamwright-next.yml" > "$tmp/$1/contour-heads/teamwright-next.yml"
}
# ccan <name> <label> <ERE>: the guard copy of $tmp/<name> on ok-contour is exit 3 naming contour-heads.
ccan() {
  guard="$tmp/$1/release-guard.sh"
  run "$2" 3 "$3" "$fx/ok-contour"
  guard="$real_guard"
}
if cguard g-contour-ok; then
  guard="$tmp/g-contour-ok/release-guard.sh"
  if [ -d "$tmp/ok-contour-tail" ]; then
    run "contour: the guard next to well-formed owned heads and the owned tail copy accepts ok-contour with the tail" 0 'ok:' "$tmp/ok-contour-tail"
  else
    echo "FAIL contour: the guard next to well-formed owned heads accepts ok-contour with the tail: the dir is not built (missing $cu)" >&2
    failed=$((failed + 1))
  fi
  guard="$real_guard"
fi
# T-206: the owned copy contour-upload.yml is a guard input (preamble: cannot run, exit 3), like the heads.
cucan() { # <name> <label> <ERE>
  guard="$tmp/$1/release-guard.sh"
  run "$2" 3 "$3" "$fx/ok-contour"
  guard="$real_guard"
}
if [ -f "$cu" ]; then
  if cguard g-cu-missing; then
    rm -f "$tmp/g-cu-missing/contour-upload.yml"
    cucan g-cu-missing "cannot run: owned copy contour-upload.yml missing" 'cannot run.*contour-upload'
  fi
  if cguard g-cu-empty; then
    : > "$tmp/g-cu-empty/contour-upload.yml"
    cucan g-cu-empty "cannot run: owned copy contour-upload.yml empty" 'cannot run.*contour-upload'
  fi
  if cguard g-cu-bad-first; then
    sed -i '1s/.*/      - name: Something else/' "$tmp/g-cu-bad-first/contour-upload.yml"
    cucan g-cu-bad-first "cannot run: owned copy contour-upload.yml does not start with the step line" 'cannot run.*contour-upload'
  fi
  if cguard g-cu-no-token; then
    sed -i 's/upload-artifact/upload-thing/g' "$tmp/g-cu-no-token/contour-upload.yml"
    cucan g-cu-no-token "cannot run: owned copy contour-upload.yml names no upload-artifact" 'cannot run.*contour-upload'
  fi
else
  echo "FAIL cannot-run cases of contour-upload.yml: missing $cu (the developer creates it)" >&2
  failed=$((failed + 1))
fi
# T-236: the owned copy contour-push.yml is a guard input too (preamble: cannot run, exit 3).
if [ -f "$cpf" ]; then
  if cguard g-cp-missing; then
    rm -f "$tmp/g-cp-missing/contour-push.yml"
    cucan g-cp-missing "cannot run: owned copy contour-push.yml missing" 'cannot run.*contour-push'
  fi
  if cguard g-cp-empty; then
    : > "$tmp/g-cp-empty/contour-push.yml"
    cucan g-cp-empty "cannot run: owned copy contour-push.yml empty" 'cannot run.*contour-push'
  fi
  if cguard g-cp-bad-first; then
    sed -i '1s/.*/      - name: Something else/' "$tmp/g-cp-bad-first/contour-push.yml"
    cucan g-cp-bad-first "cannot run: owned copy contour-push.yml does not start with the step line" 'cannot run.*contour-push'
  fi
  if cguard g-cp-first-twice; then
    head -n 1 "$cpf" >> "$tmp/g-cp-first-twice/contour-push.yml"
    cucan g-cp-first-twice "cannot run: owned copy contour-push.yml holds its first line twice (nothing to align on)" 'cannot run.*contour-push'
  fi
else
  echo "FAIL cannot-run cases of contour-push.yml: missing $cpf (the developer creates it)" >&2
  failed=$((failed + 1))
fi
# T-230: the owned copy windows-head.yml (R15) is a guard input too (preamble: cannot run, exit 3).
wcan() { # <name> <label>: the guard next to a broken $wh is exit 3 naming windows-head
  guard="$tmp/$1/release-guard.sh"
  run "$2" 3 'cannot run.*windows-head' "$real"
  guard="$real_guard"
}
if [ -f "$wh" ]; then
  if cguard g-wh-missing; then
    rm -f "$tmp/g-wh-missing/windows-head.yml"
    wcan g-wh-missing "cannot run: owned copy windows-head.yml missing"
  fi
  if cguard g-wh-empty; then
    : > "$tmp/g-wh-empty/windows-head.yml"
    wcan g-wh-empty "cannot run: owned copy windows-head.yml empty"
  fi
  if cguard g-wh-no-steps; then
    sed -i '$d' "$tmp/g-wh-no-steps/windows-head.yml"
    wcan g-wh-no-steps "cannot run: owned copy windows-head.yml does not end in its only '    steps:' line"
  fi
else
  echo "FAIL cannot-run cases of windows-head.yml: missing $wh (the developer creates it)" >&2
  failed=$((failed + 1))
fi
# T-262: the owned copies gate-head.yml and gate-wip-job.yml (R15) are guard inputs too (preamble: cannot run, exit 3).
# The ERE names the preamble's own message: awk's generic refusal lists every owned copy by path, so a file name
# alone would stay matched with the preamble's check dropped.
gcan() { # <name> <label> <ERE>: the guard next to a broken copy is exit 3 naming it
  guard="$tmp/$1/release-guard.sh"
  run "$2" 3 "$3" "$real"
  guard="$real_guard"
}
if [ -f "$gdh" ]; then
  if cguard g-gd-missing; then
    rm -f "$tmp/g-gd-missing/gate-head.yml"
    gcan g-gd-missing "cannot run: owned copy gate-head.yml missing" 'cannot run: owned gate head copy'
  fi
  if cguard g-gd-empty; then
    : > "$tmp/g-gd-empty/gate-head.yml"
    gcan g-gd-empty "cannot run: owned copy gate-head.yml empty" 'cannot run: owned gate head copy'
  fi
  if cguard g-gd-no-steps; then
    sed -i '$d' "$tmp/g-gd-no-steps/gate-head.yml"
    gcan g-gd-no-steps "cannot run: owned copy gate-head.yml does not end in its steps: line '$gdh_end'" 'cannot run: owned gate head copy'
  fi
  if cguard g-gd-bad-first; then
    sed -i '1s/.*/  other:/' "$tmp/g-gd-bad-first/gate-head.yml"
    gcan g-gd-bad-first "cannot run: owned copy gate-head.yml does not start with '$gdh_first'" 'cannot run: owned gate head copy'
  fi
else
  echo "FAIL cannot-run cases of gate-head.yml: missing $gdh (the developer creates it)" >&2
  failed=$((failed + 1))
fi
if [ -f "$gwj" ]; then
  if cguard g-gw-missing; then
    rm -f "$tmp/g-gw-missing/gate-wip-job.yml"
    gcan g-gw-missing "cannot run: owned copy gate-wip-job.yml missing" 'cannot run: owned gate-wip job copy'
  fi
  if cguard g-gw-empty; then
    : > "$tmp/g-gw-empty/gate-wip-job.yml"
    gcan g-gw-empty "cannot run: owned copy gate-wip-job.yml empty" 'cannot run: owned gate-wip job copy'
  fi
  if cguard g-gw-bad-first; then
    sed -i '1s/.*/  other:/' "$tmp/g-gw-bad-first/gate-wip-job.yml"
    gcan g-gw-bad-first "cannot run: owned copy gate-wip-job.yml does not start with '$gwj_first'" 'cannot run: owned gate-wip job copy'
  fi
  if cguard g-gw-first-twice; then
    echo '  gate-wip:' >> "$tmp/g-gw-first-twice/gate-wip-job.yml"
    gcan g-gw-first-twice "cannot run: owned copy gate-wip-job.yml with a second '$gwj_first' appended (it no longer ends in '  release:')" 'cannot run: owned gate-wip job copy'
  fi
  # T-298: the copy ends on the line '  release:', once. gw_end_case <name> <label> <sed expression>: the guard next to
  # a copy that has that end, then broken by the expression, is exit 3 and the message names the end line. The end is put
  # on the copy here, so each case breaks it whatever the committed copy holds; a break that changes nothing fails.
  gw_end_case() {
    local d="$tmp/$1"
    cguard "$1" || return 0
    { grep -v -x -F '  release:' "$gwj"; echo '  release:'; } > "$d/gw-whole"
    sed "$3" "$d/gw-whole" > "$d/gate-wip-job.yml"
    if cmp -s "$d/gw-whole" "$d/gate-wip-job.yml"; then
      echo "FAIL $2: the break of the owned copy did not apply (update the test with the copy)" >&2
      failed=$((failed + 1))
      return 0
    fi
    gcan "$1" "$2" "cannot run: owned gate-wip job copy .*'  release:'"
  }
  gw_end_case g-gw-no-release "cannot run: owned copy gate-wip-job.yml without its last line '  release:'" '$d'
  gw_end_case g-gw-after-release "cannot run: owned copy gate-wip-job.yml with a line after '  release:'" '$a\    continue-on-error: true'
  gw_end_case g-gw-release-twice "cannot run: owned copy gate-wip-job.yml holds '  release:' twice" '1a\  release:'
else
  echo "FAIL cannot-run cases of gate-wip-job.yml: missing $gwj (the developer creates it)" >&2
  failed=$((failed + 1))
fi

if cguard g-contour-no-files; then
  rm -rf "$tmp/g-contour-no-files/contour-heads"
  guard="$tmp/g-contour-no-files/release-guard.sh"
  run "contour: no contour file in the dir, so the heads are not read (ok-release without the heads dir)" 0 'ok:' "$fx/ok-release"
  guard="$real_guard"
fi
if cguard g-contour-lookalike-no-heads; then
  rm -rf "$tmp/g-contour-lookalike-no-heads/contour-heads"
  guard="$tmp/g-contour-lookalike-no-heads/release-guard.sh"
  seen[ok-contour-lookalike-name]=1
  run "contour: a read-only teamwright-agent2.yml is not a contour file, so the heads are not read (a glob or suffix name test would exit 3)" 0 'ok:' "$fx/ok-contour-lookalike-name"
  guard="$real_guard"
fi
if cguard g-contour-dir-missing; then
  rm -rf "$tmp/g-contour-dir-missing/contour-heads"
  ccan g-contour-dir-missing "cannot run: contour-heads dir missing" 'cannot run.*contour-heads.*not found or not a directory'
fi
if cguard g-contour-agent-missing; then
  rm -f "$tmp/g-contour-agent-missing/contour-heads/teamwright-agent.yml"
  ccan g-contour-agent-missing "cannot run: head copy of teamwright-agent.yml missing" 'cannot run.*contour-heads.*teamwright-agent\.yml.*not found or not readable'
fi
if cguard g-contour-next-missing; then
  rm -f "$tmp/g-contour-next-missing/contour-heads/teamwright-next.yml"
  ccan g-contour-next-missing "cannot run: head copy of teamwright-next.yml missing" 'cannot run.*contour-heads.*teamwright-next\.yml.*not found or not readable'
fi
if cguard g-contour-agent-empty; then
  : > "$tmp/g-contour-agent-empty/contour-heads/teamwright-agent.yml"
  ccan g-contour-agent-empty "cannot run: head copy of teamwright-agent.yml empty" 'cannot run.*contour-heads.*teamwright-agent\.yml.*is empty'
fi
if cguard g-contour-agent-no-jobs; then
  sed -i '$d' "$tmp/g-contour-agent-no-jobs/contour-heads/teamwright-agent.yml"
  ccan g-contour-agent-no-jobs "cannot run: head copy of teamwright-agent.yml does not end in jobs:" 'cannot run.*contour-heads.*teamwright-agent\.yml.*does not end in'
fi
if cguard g-contour-next-jobs-mid; then
  sed -i '1a jobs:' "$tmp/g-contour-next-jobs-mid/contour-heads/teamwright-next.yml"
  ccan g-contour-next-jobs-mid "cannot run: head copy of teamwright-next.yml has jobs: before its last line" 'cannot run.*contour-heads.*teamwright-next\.yml.*more than one line'
fi
if cguard g-contour-next-no-permissions; then
  sed -i '/^permissions:$/d' "$tmp/g-contour-next-no-permissions/contour-heads/teamwright-next.yml"
  ccan g-contour-next-no-permissions "cannot run: head copy of teamwright-next.yml holds no permissions: line" 'cannot run.*contour-heads.*teamwright-next\.yml.*exactly one line'
fi

# ---- T-249 (decisions #350): the ci-read job, R16 -----------------------------------------------------------------------------
# A read-only job of its own hands the stage session its CI answer, so that no session holds a token. For that, teamwright-agent.yml
# gets the job `  ci-read:` on the line right after jobs:, ending where the line `  agent:` starts (the fragment's last
# line), byte for byte the owned copy scripts/ci/contour-ci-read.yml. Contract pinned below (release-guard.sh R16, keyed by the
# basename like R9 and R14):
#   - the lines from the one after jobs: through '  agent:' are the fragment, in that place only (not below agent, not behind
#     another job, not after a blank line); anything else is R16 (listed at the first differing line, or the jobs: line);
#   - R3 allows exactly the fragment's one `permissions` line, there; a second `permissions` word in or outside the job is
#     still R3 (the exemption is the pinned span, not a job name);
#   - the token region: the lines of the file before 'Did the stage commit?', the span left out, hold none of the raw
#     spellings github.token, GH_TOKEN, GITHUB_TOKEN (any case), github[ and toJSON(github: each such line is R16 (listed at
#     that line); a token after 'Did the stage commit?' (the push and chain steps) is not;
#   - exit 3 (cannot run) when the fragment itself is missing, empty, not starting with '  ci-read:', not ending in its only
#     '  agent:' line, or whose permissions are not exactly one line `    permissions:` with the one scope `      actions: read`
#     (one `permissions` word in its text): a fragment and a workflow loosened together stay refused, as with the other copies.
# The dirs below are built at run time from ok-contour-tail, whose agent file agent_base gives the fragment (the developer's
# text; the cases do not depend on its bytes beyond the pins on the copy itself), and every case that needs the copy says
# "missing scripts/ci/contour-ci-read.yml" when it is not there, never a bash error.
cr_missing() { # <label>
  echo "FAIL $1: missing $crf (the owned copy of the ci-read job, '  ci-read:' through '  agent:'; the developer creates it, with the job in teamwright-agent.yml)" >&2
  failed=$((failed + 1))
}
cr_expect() { # <label> <expect args...>
  local l="$1"
  shift
  if [ ! -f "$crf" ]; then cr_missing "$l"; else expect "$l" "$@"; fi
}
cr_need() { # <label>: 0 (and a FAIL) when the copy or the ok-contour-tail base does not exist
  if [ ! -f "$crf" ]; then cr_missing "$1"; return 0; fi
  if [ ! -d "$tmp/ok-contour-tail" ]; then
    echo "FAIL $1: the base dir ok-contour-tail is not built (missing $cu)" >&2
    failed=$((failed + 1))
    return 0
  fi
  return 1
}
# cr_span <agent file>: the lines from the one after jobs: through the line '  agent:'.
cr_span() { awk '$0 == "jobs:" { s = 1; next } s { print } s && $0 == "  agent:" { exit }' "$1"; }
cr_span_is() { cmp -s <(cr_span "$1") "$2"; }
# cr_perm_ok: on stdin the span (or the copy): exactly one line holds the word permissions, it is '    permissions:', the next line is
# '      actions: read' and the one after it is not indented deeper than 4 (no second scope).
cr_perm_ok() { awk '{ L[NR] = $0 } tolower($0) ~ /permissions/ { n++ } $0 == "    permissions:" { p = NR } END { exit !(n == 1 && p && L[p + 1] == "      actions: read" && L[p + 2] !~ /^     /) }'; }
# cr_block <file> <key>: the lines of the job's 4-space key '    <key>:' up to the next 4-space key.
cr_block() { awk -v k="    $2:" 'index($0, k) == 1 { s = 1; print; next } s && /^    [A-Za-z_-]+:/ { exit } s { print }' "$1"; }

# --- the owned copy itself ---
cr_perm_file() { cr_perm_ok < "$1"; }
cr_if_ok() { # <job file> <extra word>...: the job's if: block names inputs.stage, review, implement and github.actor
  local b
  b="$(cr_block "$1" if)"
  grep -q "inputs\.stage" <<<"$b" && grep -q "review" <<<"$b" && grep -q "implement" <<<"$b" && grep -q "github\.actor" <<<"$b"
}
cr_words_absent() { ! grep -q -i -w -E "uses|vars|secrets|GITHUB_TOKEN" "$1" && ! grep -q -F "KIT_SHA:" "$1"; }
cr_token_reader() {
  [ "$(grep -c -E '^ +GH_TOKEN: \$\{\{ github\.token \}\}$' "$1")" = 1 ] && grep -q -F "scripts/tw-wip-run" "$1" && grep -q -x "    outputs:" "$1" && grep -q -i base64 "$1"
}
cr_timeout_ok() { awk '/^    timeout-minutes: [0-9]+$/ { if ($2 + 0 > 90 && $2 + 0 <= 120) ok = 1 } END { exit !ok }' "$1"; }
cr_first_last() { [ "$(head -n 1 "$1")" = "  ci-read:" ] && [ "$(tail -n 1 "$1")" = "  agent:" ] && [ "$(grep -c -x "  agent:" "$1")" = 1 ]; }
cr_expect "$crf starts with '  ci-read:' and ends with its only '  agent:' line" cr_first_last "$crf"
cr_expect "$crf: one permissions word, the line '    permissions:' with the one scope '      actions: read' (R3 counts comments too)" cr_perm_file "$crf"
cr_expect "$crf: runs on '    runs-on: ubuntu-latest', a GitHub-hosted runner" grep -q -x '    runs-on: ubuntu-latest' "$crf"
cr_expect "$crf: timeout-minutes above the reader's 90-minute ceiling and at most 120" cr_timeout_ok "$crf"
cr_expect "$crf: its if: runs for the review and implement stages and checks the actor (inputs.stage, review, implement, github.actor)" cr_if_ok "$crf"
cr_expect "$crf: no word uses, vars or secrets (R11, R4), no GITHUB_TOKEN, no KIT_SHA: line (the kit pin counts one)" cr_words_absent "$crf"
cr_expect "$crf: the token is GH_TOKEN: \${{ github.token }}, once; the job runs scripts/tw-wip-run and ends its answer in a job output (outputs:, base64)" cr_token_reader "$crf"

# --- the real agent file ---
cr_real_perm() { cr_span "$1" | cr_perm_ok && [ "$(grep -c -i permissions "$1")" = 2 ]; }
cr_agent_head() { awk '$0 == "  agent:" { a = 1 } a { print } a && /^    steps:/ { exit }' "$1"; }
cr_needs_ok() { grep -q -x '    needs: ci-read' <<<"$(cr_agent_head "$1")"; }
cr_agent_if_ok() {
  local b
  b="$(cr_block <(cr_agent_head "$1") if)"
  grep -q 'cancelled()' <<<"$b" && grep -q 'github\.actor' <<<"$b" && grep -q 'github\.repository_owner' <<<"$b"
}
cr_prestep_ok() { # <agent file>: a step between the two titles writes ci-result.txt from needs.ci-read.outputs
  awk -v a="      - name: Task branch, git hooks, the kit" -v b="      - name: MCP servers and toolchain images" '
    $0 == a { s = 1; next }
    s && $0 == b { exit }
    s && /^      - name: / { m = 1 }
    m { t = t $0 "\n" }
    END { exit !(m && t ~ /ci-result\.txt/ && t ~ /needs\.ci-read\.outputs/) }' "$1"
}
cr_prompt_ok() { grep -q -F "ci-result.txt" <<<"$(ag_step "The stage")"; }
cr_stage_secrets_ok() {
  local s
  s="$(ag_step "The stage")"
  # T-292: exactly the two secrets of the engines, nothing else.
  [ -n "$s" ] && [ "$(grep -o -i "secrets\.[A-Za-z0-9_]*" <<<"$s" | grep -v -x -i -e "secrets.CLAUDE_CODE_OAUTH_TOKEN" -e "secrets.ZAI_API_KEY" | wc -l)" = 0 ] &&
    ! grep -q -i -E "github\.token|GH_TOKEN|GITHUB_TOKEN|github\[|toJSON\(github" <<<"$s"
}
cr_expect "real agent: right after jobs: comes the ci-read job, '  ci-read:' through '  agent:', $crf byte for byte (R16)" cr_span_is "$ag" "$crf"
cr_expect "real agent: the job's one permissions line grants exactly actions: read, and no other line of the file holds the word but the head's" cr_real_perm "$ag"
cr_expect "real agent: the agent job needs ci-read" cr_needs_ok "$ag"
cr_expect "real agent: the agent job still runs when ci-read failed or was skipped: its if: names cancelled() and keeps the actor check" cr_agent_if_ok "$ag"
cr_expect "real agent: a step between 'Task branch, git hooks, the kit' and 'MCP servers and toolchain images' writes \$OUT/ci-result.txt from needs.ci-read.outputs" cr_prestep_ok "$ag"
cr_expect "real agent: the stage step's SYSTEM_PROMPT tells the session where its CI answer is (.teamwright-agent/ci-result.txt)" cr_prompt_ok
# Acceptance 2 (characterization, green today): the stage step's env names no secret but CLAUDE_CODE_OAUTH_TOKEN.
expect "real agent: the stage step names no secret but secrets.CLAUDE_CODE_OAUTH_TOKEN and secrets.ZAI_API_KEY, and holds no token spelling" cr_stage_secrets_ok
# T-292 (decisions #445/#446): secrets.ZAI_API_KEY occurs only inside three steps of the real agent file, at least once in each.
# The step titles are literals; a step runs from its title to the next line that starts a step.
zai_steps=("      - name: The task fits this stage" "      - name: The stage" "      - name: Stage the session for upload")
zai_in_step() { # <file> <title>: the number of secrets.ZAI_API_KEY lines inside that step
  awk -v t="$2" '$0 == t { s = 1; next } s && /^      - / { s = 0 } s && /secrets\.ZAI_API_KEY([^A-Za-z0-9_]|$)/ { n++ } END { print n + 0 }' "$1"
}
zai_confined() { # <file>: every occurrence lies in the three steps, and each step has one
  local f="$1" total in_steps=0 t n
  total="$(grep -c 'secrets\.ZAI_API_KEY' "$f")"
  for t in "${zai_steps[@]}"; do
    n="$(zai_in_step "$f" "$t")"
    [ "$n" -ge 1 ] || return 1
    in_steps=$((in_steps + n))
  done
  [ "$total" = "$in_steps" ]
}
expect "T-292 real agent: secrets.ZAI_API_KEY occurs only in 'The task fits this stage', 'The stage' and 'Stage the session for upload', at least once in each" zai_confined "$ag"
zai_not_confined() { ! zai_confined "$1"; }
# The predicate's own self-test on a built base (the real file holds no such line before the change): the real agent file
# with one ZAI line after each of the three titles is confined; a fourth in another step, or one title without it, is not.
mk_zai_move() { # <name> <awk program>: the base ($tmp/zai-base.yml) with the program applied; a mutation that changes nothing is a FAIL
  local d="$tmp/$1"
  mkdir -p "$d" && awk "$2" "$tmp/zai-base.yml" > "$d/a.yml"
  if cmp -s "$d/a.yml" "$tmp/zai-base.yml"; then echo "FAIL $1: the mutation did not apply (fix the test)" >&2; failed=$((failed + 1)); return 1; fi
}
zai_line='          X: ${{ secrets.ZAI_API_KEY }}'
awk -v l="$zai_line" '{ print } $0 == "      - name: The task fits this stage" || $0 == "      - name: The stage" || $0 == "      - name: Stage the session for upload" { print l }' "$ag" > "$tmp/zai-base.yml"
expect "T-292 predicate self-test: the real agent file with one ZAI line after each of the three titles is confined" zai_confined "$tmp/zai-base.yml"
if mk_zai_move zai-in-chain '{ print } $0 == "      - name: \"Chain: the next stage\"" { print "'"$zai_line"'" }'; then
  expect "T-292 mutation: secrets.ZAI_API_KEY copied into 'Chain: the next stage' fails the confinement predicate" zai_not_confined "$tmp/zai-in-chain/a.yml"
fi
if mk_zai_move zai-in-cost '{ print } $0 == "      - name: Session cost" { print "'"$zai_line"'" }'; then
  expect "T-292 mutation: secrets.ZAI_API_KEY copied into 'Session cost' fails the confinement predicate" zai_not_confined "$tmp/zai-in-cost/a.yml"
fi
if mk_zai_move zai-missing-in-scan '$0 == "      - name: Stage the session for upload" { s = 1; print; next } s && /^      - / { s = 0 } s && /secrets\.ZAI_API_KEY/ { next } { print }'; then
  expect "T-292 mutation: 'Stage the session for upload' without the ZAI line fails the confinement predicate (the scan must hold it)" zai_not_confined "$tmp/zai-missing-in-scan/a.yml"
fi
# The token predicate leaves out the span and nothing else: a token line on the agent job's first line (right after '  agent:')
# is outside it.
cr_boundary_fails() { # the real file passes the predicate, and with GH_TOKEN on the agent job it fails it
  cr_span_is "$ag" "$crf" && ag_tok_ok "$ag" || return 1
  mkdir -p "$tmp/tokpred-boundary"
  awk '{ print } $0 == "  agent:" { print "    env:"; print "      GH_TOKEN: x" }' "$ag" > "$tmp/tokpred-boundary/a.yml"
  ! ag_tok_ok "$tmp/tokpred-boundary/a.yml"
}
cr_expect "mutation: real agent with GH_TOKEN on the line after '  agent:' fails the token predicate (the span ends at '  agent:')" cr_boundary_fails

# --- the guard: runtime dirs from ok-contour-tail ---
if ! cr_need "ok-contour-tail carries the ci-read job"; then
  expect "ok-contour-tail: right after jobs: is the owned ci-read job (agent_base puts $crf in place of '  agent:')" cr_span_is "$tmp/ok-contour-tail/teamwright-agent.yml" "$crf"
fi
# mk_cr <name> <awk program>: $tmp/<name> = ok-contour-tail with its agent file passed through the awk program, which sees the
# span without its last line as ENVIRON["CR_SPAN"]. A mutation that changes nothing is itself a FAIL.
mk_cr() {
  local d="$tmp/$1"
  mkdir -p "$d" && cp -p "$tmp/ok-contour-tail"/* "$d/" || return 1
  CR_SPAN="$(cr_span "$tmp/ok-contour-tail/teamwright-agent.yml" | sed '$d')" awk "$2" "$tmp/ok-contour-tail/teamwright-agent.yml" > "$d/teamwright-agent.yml"
  if cmp -s "$d/teamwright-agent.yml" "$tmp/ok-contour-tail/teamwright-agent.yml"; then
    echo "FAIL $1: the mutation did not apply (fix the test or the copy)" >&2
    failed=$((failed + 1))
    return 1
  fi
}
# rcheck <label> <dir> <allowed rules> <required item...>: exit 1; every rule listed (any file) is required or allowed; a
# required item is "R<n>" (listed at least once on the agent file) or "R<n>@<text>" (listed at the first line of the agent file holding <text>).
rcheck() {
  local label="$1" d="$2" allowed=" $3 " out got line rule item r t l f bad=0
  shift 3
  f="$d/teamwright-agent.yml"
  out="$("$guard" "$d" 2>&1)"
  got=$?
  if [ "$got" -ne 1 ]; then
    echo "FAIL $label: exit $got, want 1" >&2
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
    return
  fi
  for item in "$@"; do allowed+="${item%%@*} "; done
  while IFS= read -r line; do
    [[ "$line" == "$d/"* ]] || continue
    rule="$(sed -E 's/^.*:[0-9]+: (R[0-9]+): .*$/\1/' <<<"$line")"
    if [[ "$allowed" != *" $rule "* ]]; then
      echo "FAIL $label: unexpected violation $rule: only the intended refusal may be listed ($line)" >&2
      bad=1
    fi
  done <<<"$out"
  for item in "$@"; do
    r="${item%%@*}"
    if [[ "$item" == *@* ]]; then
      t="${item#*@}"
      l="$(line_of "$f" "$t")"
      if [ -z "$l" ]; then echo "FAIL $label: cannot locate the expected line ($t; fix the test)" >&2; bad=1; continue; fi
      grep -qE -- "$(at "$f" "$l" "$r")" <<<"$out" || { echo "FAIL $label: no $r listed at line $l ($t)" >&2; bad=1; }
    else
      grep -qE -- "^$(ere "$f"):[0-9]+: $r: " <<<"$out" || { echo "FAIL $label: no $r listed on teamwright-agent.yml" >&2; bad=1; }
    fi
  done
  if [ "$bad" -ne 0 ]; then
    sed 's/^/       | /' <<<"$out" >&2
    failed=$((failed + 1))
  else
    echo "ok   $label [$*]: exit 1"
    passed=$((passed + 1))
  fi
}
# cr_case <short name> <allowed rules> <awk program> <required item...>
cr_case() {
  local l="v-contour-ci-read-$1" al="$2" prog="$3"
  shift 3
  cr_need "$l" && return
  mk_cr "$l" "$prog" || return
  rcheck "$l" "$tmp/$l" "$al" "$@"
}
# The span, by its first and last line: j_in is 1 from '  ci-read:' on and 0 from '  agent:' on (the job's own lines in between).
jin='$0 == "  ci-read:" { j = 1 } $0 == "  agent:" { j = 0 }'
# --- the job is not the owned copy at its place (R16) ---
cr_case job-absent "" "$jin"' !j { print }' R16
cr_case drift-trailing-space "R3" "$jin"' j && /^    runs-on: / && !d { $0 = $0 " "; d = 1 } { print }' R16
cr_case drift-step-appended "R3" '$0 == "  agent:" { print "      - name: Extra"; print "        run: \"true\"" } { print }' R16
cr_case drift-checkout-step "R3" '$0 == "  agent:" { print "      - uses: actions/checkout@v5" } { print }' R16
cr_case drift-self-hosted "R3" '$0 == "    runs-on: ubuntu-latest" && !d { print "    runs-on: [self-hosted, Linux, X64, claude]"; d = 1; next } { print }' R16
cr_case drift-timeout-removed "R3" "$jin"' j && /^    timeout-minutes: / && !d { d = 1; next } { print }' R16
cr_case drift-if-removed "R3" "$jin"' j && /^    if:/ && !d { d = 1; next } { print }' R16
cr_case third-job-before "R3" '{ print } $0 == "jobs:" { print "  extra:"; print "    runs-on: ubuntu-latest"; print "    steps: []" }' R16
cr_case third-job-between "R3" '$0 == "  agent:" { print "  extra:"; print "    runs-on: ubuntu-latest"; print "    steps: []" } { print }' R16
cr_case blank-line-after-jobs "R3" '{ print } $0 == "jobs:" { print "" }' R16
cr_case moved-below-agent "R3 R9" '$0 == "  ci-read:" { cap = 1 } $0 == "  agent:" { cap = 0 } cap { B[++n] = $0; next } { print } END { for (i = 1; i <= n; i++) print B[i] }' R16
cr_case job-twice "R9" '$0 == "      - name: Dispatch the chain CI run" { n = split(ENVIRON["CR_SPAN"], B, "\n"); for (i = 1; i <= n; i++) print B[i] } { print }' R16 R3
# --- permissions: exactly actions: read, at the fragment's place ---
cr_case second-scope "R3" '{ print } $0 == "      actions: read" && !d { print "      contents: read"; d = 1 }' R16
cr_case permissions-write "R3" '$0 == "      actions: read" { $0 = "      actions: write" } { print }' R16
cr_case second-permissions-word "" '$0 == "  agent:" { print "        # permissions: write-all zz249" } { print }' R16 R3@zz249
cr_case agent-job-permissions "" '{ print } $0 == "    runs-on: [self-hosted, Linux, X64, claude]" { print "    permissions: {contents: write}" }' R3@'permissions: {contents: write}'
# --- the token region: the stage step and the agent job, before 'Did the stage commit?' ---
# cr_tok <short name> <inserted line (10 spaces and a marker added)> <allowed rules> <required item...>: the line goes right
# after the stage step's OAuth secret line and ends in the marker zz249 the required item finds it by.
cr_tok() {
  local l="v-contour-ci-read-token-$1" line="          $2 # zz249" al="$3"
  shift 3
  cr_need "$l" && return
  CR_LINE="$line" mk_cr "$l" '{ print } $0 ~ /^          CLAUDE_CODE_OAUTH_TOKEN: / && !d { print ENVIRON["CR_LINE"]; d = 1 }' || return
  rcheck "$l" "$tmp/$l" "$al" "$@"
}
cr_tok gh-token-name 'GH_TOKEN: x' "" R16@zz249
cr_tok github-token-name 'GITHUB_TOKEN: x' "" R16@zz249
cr_tok github-dot-token 'T: ${{ github.token }}' "" R16@zz249
cr_tok github-index "T: \${{ github['token'] }}" "" R16@zz249
cr_tok tojson-github 'T: ${{ toJSON(github) }}' "" R16@zz249
cr_tok secrets-github-token 'T: ${{ secrets.GITHUB_TOKEN }}' "" R16@zz249 R4@zz249
cr_tok comment-github-token '# github.token' "" R16@zz249
cr_case token-job-env "" '{ print } $0 == "    runs-on: [self-hosted, Linux, X64, claude]" { print "    env:"; print "      GH_TOKEN: x # zz249" }' R16@zz249
# Lookalikes of the token spellings are not tokens (the check is on the spellings, not on the word github): passes.
if ! cr_need "ok-contour-ci-read-lookalikes"; then
  d="$tmp/ok-contour-ci-read-lookalikes"
  mkdir -p "$d" && cp -p "$tmp/ok-contour-tail"/* "$d/"
  awk '{ print } $0 ~ /^          CLAUDE_CODE_OAUTH_TOKEN: / && !x { print "          A: ${{ github.actor }}"; print "          S: ${{ github.sha }}"; print "          B: github-actions[bot]"; print "          N: ${{ needs.ci-read.outputs.answer }}"; x = 1 }' \
    "$tmp/ok-contour-tail/teamwright-agent.yml" > "$d/teamwright-agent.yml"
  run "ok-contour-ci-read-lookalikes: github.actor, github.sha, github-actions[bot], needs.ci-read.outputs before the push fragment pass R16" 0 'ok:' "$d"
fi
# --- exit 3: the owned copy is a guard input, and its permissions are checked on the copy itself ---
cr_can() { # <name> <label> <sed script>: the guard next to a changed copy of the fragment is exit 3 naming contour-ci-read
  [ -f "$crf" ] || { cr_missing "$2"; return; }
  cguard "$1" || return
  case "$3" in
    RM) rm -f "$tmp/$1/contour-ci-read.yml" ;;
    EMPTY) : > "$tmp/$1/contour-ci-read.yml" ;;
    *) sed -i "$3" "$tmp/$1/contour-ci-read.yml" ;;
  esac
  if [ "$3" != RM ] && [ "$3" != EMPTY ] && cmp -s "$crf" "$tmp/$1/contour-ci-read.yml"; then
    echo "FAIL $2: the mutation of the copy did not apply (fix the test or the copy)" >&2
    failed=$((failed + 1))
    return
  fi
  cucan "$1" "$2" 'cannot run.*contour-ci-read'
}
cr_can g-cr-missing "cannot run: owned copy contour-ci-read.yml missing" RM
cr_can g-cr-empty "cannot run: owned copy contour-ci-read.yml empty" EMPTY
cr_can g-cr-bad-first "cannot run: owned copy contour-ci-read.yml does not start with '  ci-read:'" '1s/.*/  other:/'
cr_can g-cr-bad-last "cannot run: owned copy contour-ci-read.yml does not end in '  agent:'" '$d'
cr_can g-cr-agent-twice "cannot run: owned copy contour-ci-read.yml holds '  agent:' twice (the job would end early)" '2i\  agent:'
cr_can g-cr-no-permissions "cannot run: owned copy contour-ci-read.yml holds no permissions block" '/^    permissions:$/d;/^      actions: read$/d'
cr_can g-cr-permissions-write "cannot run: owned copy contour-ci-read.yml grants actions: write" 's/^      actions: read$/      actions: write/'
cr_can g-cr-permissions-second-scope "cannot run: owned copy contour-ci-read.yml grants a second scope (contents: read)" '/^      actions: read$/a\      contents: read'
cr_can g-cr-permissions-second-word "cannot run: owned copy contour-ci-read.yml holds a second permissions word" '2i\    # permissions: read-all'
cr_can g-cr-permissions-all "cannot run: owned copy contour-ci-read.yml grants read-all" 's/^    permissions:$/    permissions: read-all/'

# Every committed fixture dir is in the table.
for d in "$fx"/*/; do
  c="$(basename "$d")"
  if [ -z "${seen[$c]:-}" ]; then
    echo "FAIL $c: fixture dir has no expected exit code in $0" >&2
    failed=$((failed + 1))
  fi
done

if [ "$failed" -gt 0 ]; then
  echo "release-guard.test: FAIL: $failed case(s) differ, $passed as expected (T-085)" >&2
  exit 1
fi
echo "release-guard.test: ok: $passed cases as expected"
