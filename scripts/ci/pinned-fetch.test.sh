#!/usr/bin/env bash
# T-283 (rca, F-030): host test of scripts/ci/pinned-fetch.sh and scripts/ci/pinned-downloads.txt.
# A pinned third-party tool artifact that CI takes from GitHub Releases (sccache, nsis-3.11.zip,
# nsis_tauri_utils.dll) comes only through one fetcher that reads name, URL and sha256 from one
# manifest. Offline: the "network" is file:// fixtures in a mktemp dir.
#
# CLI contract the fetcher must implement (decisions #407):
#   scripts/ci/pinned-fetch.sh <manifest> <name> <dest-dir>
#   manifest  text, one row per line: `<name> <url> <sha256> [extra fields...]`, fields split on
#             blanks; blank lines and lines starting with `#` are ignored. <name> is the lookup
#             key. The file kept in <dest-dir> is named after the last path segment of <url>
#             (<file> below), so the key `sccache` can map to the tarball's own name.
#   exit 0    <dest-dir>/<file> exists and its sha256 equals the pin. A copy already there whose
#             sha256 matches is used as it is: no network, the file untouched. Otherwise the file
#             is downloaded to <dest-dir>/<file>.part, verified, then renamed. <dest-dir> is
#             created when missing.
#   exit != 0 (stderr; stdout may be anything):
#             - a body or cached copy whose sha256 differs: a line
#               `<file>: expected sha256 <pin>, got <actual>`;
#             - a download that fails after the retries: a line naming <file> and
#               `expected sha256 <pin>`;
#             - a <name> not in the manifest (or a missing manifest): a line naming <name>;
#             - wrong number of arguments.
#             In every failure <dest-dir> holds neither <file> nor <file>.part that is not
#             verified: a bad file is removed, so nothing downstream sees an unchecked file.
#   download  with `curl` taken from PATH, its output argument the `.part` path (this test puts a
#             recording wrapper first on PATH for one case).
#   env       PINNED_FETCH_RETRIES (attempts of a download, default 4) and
#             PINNED_FETCH_RETRY_DELAY (seconds between attempts, default a few) override the
#             retry policy; this test sets 1 and 0 so the failing download is fast.
# Real manifest: scripts/ci/pinned-downloads.txt holds exactly three rows (sccache,
# nsis-3.11.zip, nsis_tauri_utils.dll), each with an https GitHub Releases URL and a 64-hex
# sha256; the sccache row carries the sha256 docker/rust.Dockerfile pinned before T-283; no
# Dockerfile downloads such an artifact by itself (invariant of the task).
# Usage: scripts/ci/pinned-fetch.test.sh   (host bash, curl and sha256sum)
# Exit 0: every case holds. Exit 1: a case fails (listed). Exit 3: cannot run.
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root" || exit 3
fetch="$root/scripts/ci/pinned-fetch.sh"
real_manifest="$root/scripts/ci/pinned-downloads.txt"
dockerfile="$root/docker/rust.Dockerfile"
for t in curl sha256sum; do
  command -v "$t" > /dev/null || { echo "pinned-fetch.test: cannot run: $t not found" >&2; exit 3; }
done
tmp="$(mktemp -d)" || { echo "pinned-fetch.test: cannot run: mktemp failed" >&2; exit 3; }
trap 'rm -rf "$tmp"' EXIT

failed=0
passed=0
check() { # check <label> <0 = holds> <why>
  if [ "$2" = 0 ]; then echo "ok   $1"; passed=$((passed + 1)); else echo "FAIL $1: $3" >&2; failed=$((failed + 1)); fi
}

export PINNED_FETCH_RETRIES=1 PINNED_FETCH_RETRY_DELAY=0
srv="$tmp/srv"
mkdir -p "$srv"
printf 'fixture body of a pinned tool, example.com\n' > "$srv/tool.zip"
good="$(sha256sum "$srv/tool.zip" | cut -d' ' -f1)"
wrong="$(printf 'something else\n' | sha256sum | cut -d' ' -f1)"
manifest="$tmp/manifest.txt"
{
  echo '# fixture manifest'
  echo
  echo "tool file://$srv/tool.zip $good extra-field 1.2.3"
  echo "bad file://$srv/bad.zip $wrong"
  echo "gone file://$srv/gone.zip $good"
} > "$manifest"
cp "$srv/tool.zip" "$srv/bad.zip" # the body differs from the pin in `bad`

# run_fetch <dest> <name> [manifest]: stdout+stderr in $tmp/out, the exit code in $rc.
rc=0
run_fetch() {
  rc=0
  if [ -x "$fetch" ]; then
    "$fetch" "${3:-$manifest}" "$2" "$1" > "$tmp/out" 2>&1 || rc=$?
  else
    echo "no executable $fetch" > "$tmp/out"
    rc=127
  fi
}
no_leftovers() { # no_leftovers <dest> <file>: neither the file nor its .part is there
  [ ! -e "$1/$2" ] && [ ! -e "$1/$2.part" ]
}

# (i) a valid cached copy is used with the URL unreachable: exit 0, the file untouched.
d="$tmp/i"; mkdir -p "$d"
cp "$srv/tool.zip" "$d/tool.zip"
touch -d '2020-01-01 00:00:00' "$d/tool.zip"
m_before="$(stat -c '%Y' "$d/tool.zip")"
rm "$srv/tool.zip"
run_fetch "$d" tool
check i-cached-copy-exit-0 "$([ "$rc" = 0 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check i-cached-copy-untouched "$([ "$(stat -c '%Y' "$d/tool.zip" 2> /dev/null)" = "$m_before" ] && [ "$(sha256sum "$d/tool.zip" 2> /dev/null | cut -d' ' -f1)" = "$good" ]; echo $?)" "the cached file changed or is gone"
check i-cached-copy-no-part "$([ ! -e "$d/tool.zip.part" ]; echo $?)" "a .part is left"
printf 'fixture body of a pinned tool, example.com\n' > "$srv/tool.zip"

# (ii) a missing copy is downloaded from file://, verified, renamed from .part.
d="$tmp/ii/nested/dest" # the dest dir is created
run_fetch "$d" tool
check ii-download-exit-0 "$([ "$rc" = 0 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check ii-download-sha-matches "$([ "$(sha256sum "$d/tool.zip" 2> /dev/null | cut -d' ' -f1)" = "$good" ]; echo $?)" "$d/tool.zip missing or its sha256 differs from the pin"
check ii-download-no-part "$([ ! -e "$d/tool.zip.part" ]; echo $?)" "a .part is left after the rename"

# (ii-b) the download goes to <file>.part (curl's output argument), never straight to <file>.
mkdir -p "$tmp/bin"
cat > "$tmp/bin/curl" <<EOF
#!/usr/bin/env bash
printf '%s\\n' "\$@" >> "$tmp/curl-args"
exec "$(command -v curl)" "\$@"
EOF
chmod +x "$tmp/bin/curl"
d="$tmp/ii-b"; : > "$tmp/curl-args"
PATH="$tmp/bin:$PATH" run_fetch "$d" tool
check ii-b-download-targets-part "$(grep -qE '\.part$' "$tmp/curl-args"; echo $?)" "no curl argument ends in .part: $(tr '\n' ' ' < "$tmp/curl-args")"

# (iii-a) a downloaded body with a wrong sha256: refused, named, nothing left in dest.
d="$tmp/iii-a"; mkdir -p "$d"
actual_bad="$(sha256sum "$srv/bad.zip" | cut -d' ' -f1)"
run_fetch "$d" bad
check iii-a-mismatch-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check iii-a-mismatch-message "$(grep -qF -- "bad.zip: expected sha256 $wrong, got $actual_bad" "$tmp/out"; echo $?)" "no line 'bad.zip: expected sha256 <pin>, got <actual>' in: $(cat "$tmp/out")"
check iii-a-mismatch-leaves-nothing "$(no_leftovers "$d" bad.zip; echo $?)" "dest holds: $(ls -A "$d" | tr '\n' ' ')"

# (iii-b) a planted wrong cached copy and an unreachable URL: refused, named, removed.
d="$tmp/iii-b"; mkdir -p "$d"
printf 'planted wrong copy\n' > "$d/gone.zip"
planted="$(sha256sum "$d/gone.zip" | cut -d' ' -f1)"
run_fetch "$d" gone
check iii-b-planted-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check iii-b-planted-names-file-and-pin "$(grep -qF -- "gone.zip" "$tmp/out" && grep -qF -- "expected sha256 $good" "$tmp/out"; echo $?)" "output names neither gone.zip nor 'expected sha256 <pin>': $(cat "$tmp/out")"
check iii-b-planted-leaves-nothing "$(no_leftovers "$d" gone.zip; echo $?)" "dest holds: $(ls -A "$d" | tr '\n' ' ')"

# (iii-c) a planted wrong cached copy with a reachable URL is replaced by the verified download.
d="$tmp/iii-c"; mkdir -p "$d"
printf 'planted wrong copy\n' > "$d/tool.zip"
run_fetch "$d" tool
check iii-c-heals-exit-0 "$([ "$rc" = 0 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check iii-c-heals-sha-matches "$([ "$(sha256sum "$d/tool.zip" 2> /dev/null | cut -d' ' -f1)" = "$good" ] && [ ! -e "$d/tool.zip.part" ]; echo $?)" "the planted copy was not replaced by the pinned bytes"

# (iv) a download that fails after the retries: non-zero, file and expected sha256 named.
d="$tmp/iv"; mkdir -p "$d"
run_fetch "$d" gone
check iv-unreachable-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check iv-unreachable-names-file-and-pin "$(grep -qF -- "gone.zip" "$tmp/out" && grep -qF -- "expected sha256 $good" "$tmp/out"; echo $?)" "output names neither gone.zip nor 'expected sha256 <pin>': $(cat "$tmp/out")"
check iv-unreachable-leaves-nothing "$(no_leftovers "$d" gone.zip; echo $?)" "dest holds: $(ls -A "$d" | tr '\n' ' ')"

# An unknown name, a missing manifest and a wrong argument count are refused.
d="$tmp/unknown"; mkdir -p "$d"
run_fetch "$d" nosuchtool
check unknown-name-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
check unknown-name-named "$(grep -qF -- nosuchtool "$tmp/out"; echo $?)" "output does not name nosuchtool: $(cat "$tmp/out")"
check unknown-name-leaves-nothing "$([ -z "$(ls -A "$d")" ]; echo $?)" "dest holds: $(ls -A "$d" | tr '\n' ' ')"
run_fetch "$d" tool "$tmp/no-such-manifest.txt"
check missing-manifest-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "exit $rc, output: $(cat "$tmp/out")"
rc=0
if [ -x "$fetch" ]; then "$fetch" "$manifest" tool > "$tmp/out" 2>&1 || rc=$?; else rc=127; fi
check wrong-arg-count-exit-nonzero "$([ "$rc" != 0 ] && [ "$rc" != 127 ]; echo $?)" "two arguments: exit $rc"

# The real manifest: exactly the three rows, 64-hex sha256, GitHub Releases https URLs.
if [ -f "$real_manifest" ]; then
  rows="$(grep -vE '^[[:space:]]*(#|$)' "$real_manifest")"
  names="$(awk '{ print $1 }' <<<"$rows" | sort | tr '\n' ' ')"
  check real-manifest-three-rows "$([ "$names" = "nsis-3.11.zip nsis_tauri_utils.dll sccache " ]; echo $?)" "row names are: $names"
  bad_rows="$(awk 'NF < 3 || $3 !~ /^[0-9a-f]{64}$/ || $2 !~ /^https:\/\/github\.com\/[^ ]+\/releases\/download\/[^ ]+$/ { print $1 }' <<<"$rows" | tr '\n' ' ')"
  check real-manifest-rows-well-formed "$([ -z "$bad_rows" ]; echo $?)" "rows with a bad URL or sha256: $bad_rows"
  sc_sha="$(awk '$1 == "sccache" { print $3 }' <<<"$rows")"
  # The value rust.Dockerfile pinned before T-283 (release's own .sha256 asset of v0.19.0 musl).
  check real-manifest-sccache-sha "$([ "$sc_sha" = aa73c7270c997894038c0d8f0d297865f57569e1687883322bc431713d4bb9dd ]; echo $?)" "sccache sha256 is '$sc_sha'"
  sc_url="$(awk '$1 == "sccache" { print $2 }' <<<"$rows")"
  check real-manifest-sccache-url "$([[ "$sc_url" == */v0.19.0/sccache-v0.19.0-x86_64-unknown-linux-musl.tar.gz ]]; echo $?)" "sccache URL is '$sc_url'"
  # A Dockerfile that still carries an SCCACHE_SHA256 must not disagree with the manifest.
  df_sha="$(sed -n 's/^ARG SCCACHE_SHA256=//p' "$dockerfile")"
  check real-manifest-agrees-with-dockerfile "$([ -z "$df_sha" ] || [ "$df_sha" = "$sc_sha" ]; echo $?)" "Dockerfile pins $df_sha, manifest $sc_sha"
else
  check real-manifest-three-rows 1 "$real_manifest does not exist"
  check real-manifest-rows-well-formed 1 "$real_manifest does not exist"
  check real-manifest-sccache-sha 1 "$real_manifest does not exist"
  check real-manifest-sccache-url 1 "$real_manifest does not exist"
  check real-manifest-agrees-with-dockerfile 1 "$real_manifest does not exist"
fi

# Invariant: no Dockerfile downloads a GitHub Releases artifact by itself.
dl="$(grep -nE 'releases/download' "$root"/docker/*Dockerfile* 2> /dev/null | grep -E 'curl|wget' | cut -c1-80)"
dl2="$(grep -nE '(curl|wget)[^#]*releases/download' "$root"/docker/*Dockerfile* 2> /dev/null | cut -c1-80)"
check dockerfiles-no-releases-download "$([ -z "$dl" ] && [ -z "$dl2" ]; echo $?)" "a Dockerfile fetches from releases/download: ${dl:-$dl2}"
check dockerfile-no-curl-of-sccache "$(! grep -qE '(curl|wget)[^#]*(github\.com|sccache)' "$dockerfile"; echo $?)" "docker/rust.Dockerfile still fetches sccache by itself"

echo "pinned-fetch.test: $passed passed, $failed failed"
[ "$failed" = 0 ]
