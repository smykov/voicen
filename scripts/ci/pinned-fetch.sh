#!/usr/bin/env bash
# T-283 (rca, F-030; decisions #406, #407): the one fetcher of a pinned third-party tool artifact
# that a build takes from GitHub Releases. Name, URL and sha256 come from one manifest
# (scripts/ci/pinned-downloads.txt); nothing else downloads such an artifact.
#
# Usage: scripts/ci/pinned-fetch.sh <manifest> <name> <dest-dir>
#   manifest  one row per line: `<name> <url> <sha256> [extra fields...]`, fields split on blanks;
#             blank lines and lines starting with `#` are skipped. The kept file is
#             <dest-dir>/<file>, <file> the last path segment of <url>.
#   A copy already in <dest-dir> whose sha256 equals the pin is used as it is (no network, the file
#   untouched). Otherwise a copy that differs is removed and the file is downloaded with `curl`
#   (from PATH) to <file>.part, its sha256 checked, then renamed to <file>. A failed download or a
#   body that differs from the pin is tried again, PINNED_FETCH_RETRIES attempts in all (default
#   4), PINNED_FETCH_RETRY_DELAY seconds apart (default 5).
# Exit 0: <dest-dir>/<file> holds the pinned bytes (its path on stdout).
# Exit 1: refused, one stderr line naming <file> and `expected sha256 <pin>`
#   (`<file>: expected sha256 <pin>, got <actual>` for a body that differs); a name not in the
#   manifest or a missing or malformed manifest names what is wrong. Nothing unchecked is left:
#   neither <file> nor <file>.part stays in <dest-dir>.
# Exit 2: wrong number of arguments.
# Host test: scripts/ci/pinned-fetch.test.sh (make check-pinned-fetch).
set -uo pipefail

me="pinned-fetch"
if [ "$#" -ne 3 ]; then
  echo "usage: $me.sh <manifest> <name> <dest-dir>" >&2
  exit 2
fi
manifest="$1"
name="$2"
dest="$3"
retries="${PINNED_FETCH_RETRIES:-4}"
delay="${PINNED_FETCH_RETRY_DELAY:-5}"
[[ "$retries" =~ ^[1-9][0-9]*$ ]] || { echo "$me: PINNED_FETCH_RETRIES is not a positive integer: '$retries'" >&2; exit 1; }
[[ "$delay" =~ ^[0-9]+$ ]] || { echo "$me: PINNED_FETCH_RETRY_DELAY is not a whole number of seconds: '$delay'" >&2; exit 1; }

[ -f "$manifest" ] && [ -r "$manifest" ] || { echo "$me: $name: manifest $manifest not found or not readable" >&2; exit 1; }
row="$(awk -v n="$name" '$0 !~ /^[[:space:]]*(#|$)/ && $1 == n { print $2, $3; exit }' "$manifest")"
[ -n "$row" ] || { echo "$me: $name: no row named $name in $manifest" >&2; exit 1; }
url="${row%% *}"
pin="${row#* }"
[[ "$pin" =~ ^[0-9a-f]{64}$ ]] || { echo "$me: $name: the sha256 in $manifest is not 64 lowercase hex digits: '$pin'" >&2; exit 1; }
file="${url##*/}"
[[ "$file" =~ ^[A-Za-z0-9._-]+$ ]] && [ "$file" != . ] && [ "$file" != .. ] ||
  { echo "$me: $name: the URL in $manifest does not end in a plain file name: '$url'" >&2; exit 1; }

mkdir -p "$dest" || { echo "$me: $file: cannot create $dest; expected sha256 $pin" >&2; exit 1; }
target="$dest/$file"
part="$target.part"
sha_of() { sha256sum "$1" 2> /dev/null | cut -d' ' -f1; }
rm -f "$part"

if [ -e "$target" ]; then
  have="$(sha_of "$target")"
  if [ "$have" = "$pin" ]; then
    echo "$me: $file: kept copy matches the pinned sha256, no download" >&2
    echo "$target"
    exit 0
  fi
  echo "$me: $file: kept copy differs (expected sha256 $pin, got ${have:-unreadable}); removed, downloading again" >&2
  rm -f "$target"
  if [ -e "$target" ]; then
    echo "$me: $file: cannot remove the differing copy $target; expected sha256 $pin" >&2
    exit 1
  fi
fi

last=""
attempt=1
while :; do
  if curl -fsSL --connect-timeout 30 --max-time 600 -o "$part" "$url"; then
    got="$(sha_of "$part")"
    if [ "$got" = "$pin" ]; then
      mv -f "$part" "$target" || { rm -f "$part" "$target"; echo "$me: $file: cannot rename $part; expected sha256 $pin" >&2; exit 1; }
      echo "$me: $file: downloaded, sha256 matches the pin" >&2
      echo "$target"
      exit 0
    fi
    last="$file: expected sha256 $pin, got ${got:-unreadable}"
  else
    last="$file: download from $url failed; expected sha256 $pin"
  fi
  rm -f "$part"
  echo "$me: attempt $attempt of $retries: $last" >&2
  [ "$attempt" -lt "$retries" ] || break
  attempt=$((attempt + 1))
  sleep "$delay"
done
echo "$me: refused after $retries attempt(s): $last" >&2
exit 1
