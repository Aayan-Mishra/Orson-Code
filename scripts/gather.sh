#!/bin/bash
# Puts what scripts/release.sh made on each system into one folder, with one list of all of it.
#
#   scripts/gather.sh parts release
set -euo pipefail
mkdir -p "$2"; : > "$2/latest.txt"
for part in "$1"/*/latest.txt; do
  dir=${part%/*}
  version=$(sed -n 's/^version=//p' "$part")
  [ -s "$2/latest.txt" ] || echo "version=$version" > "$2/latest.txt"
  grep -qx "version=$version" "$2/latest.txt" || { echo "$part is another version" >&2; exit 1; }
  grep -v '^version=' "$part" >> "$2/latest.txt"
  find "$dir" -type f ! -name latest.txt -exec cp {} "$2/" \;
done
cat "$2/latest.txt"
