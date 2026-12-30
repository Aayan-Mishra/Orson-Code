#!/bin/bash
# Installs a release from a folder the way a person would, and sees if it works. For GitHub's
# machines: it really installs things. A picture of the app ends up in seen/, or in $SEEN.
#
#   scripts/try-release.sh release
set -euo pipefail
cd "$(dirname "$0")/.."
from=$(cd "$1" && pwd); version=$(sed -n 's/^version=//p' "$from/latest.txt"); orson="$HOME/.local/bin/orson"
step() { printf '\n== %s\n' "$*"; }
step "Handing over in Git Bash on Windows, with stand-ins"
pretend=$(mktemp -d); mkdir "$pretend/bin"
printf '#!/bin/sh\necho MINGW64_NT-10.0\n' > "$pretend/bin/uname"; printf '#!/bin/sh\necho "$2"\n' > "$pretend/bin/cygpath"
printf '#!/bin/sh\necho "$TMP|$TEMP|$OS|$USERPROFILE|$LOCALAPPDATA|$APPDATA"; echo "$*"\n' > "$pretend/bin/powershell.exe"; chmod +x "$pretend"/bin/*
handed=$(TMP=a TEMP=b OS=c USERPROFILE=d LOCALAPPDATA=e APPDATA=f PATH="$pretend/bin:$PATH" bash install.sh --check </dev/null); echo "$handed"
[ "$(head -1 <<<"$handed")" = "a|b|c|d|e|f" ]; grep -q 'install.ps1.* -check$' <<<"$handed"
step "Only looking"
bash install.sh --check --from "$from"; [ ! -e "$orson" ]
step "In a terminal, saying yes to what it needs"
python3 -B scripts/try-installer.py "$from"
[ "$("$orson" --version)" = "$version" ]
step "Again, with nothing to do"
bash install.sh --yes --from "$from" | tee /tmp/again.txt; grep -q 'already the newest' /tmp/again.txt
step "Over an older version"
if [ "$(uname -s)" = Linux ]; then
  app="$HOME/.local/share/orson-code"; echo 0.0.1 > "$app/VERSION"
  bash install.sh --yes --from "$from" | tee /tmp/newer.txt; grep -q '0.0.1' /tmp/newer.txt; [ "$(cat "$app/VERSION")" = "$version" ]
  grep -q "^Exec=\"$app/orson-code\"" "$HOME/.local/share/applications/orson-code.desktop"
  ! ldd "$app/orson-code" | grep 'not found'
  # What the installer promised about keeping agents in.
  bwrap --ro-bind / / --dev /dev --proc /proc --unshare-pid true && echo "bubblewrap works"
  open=("$app/orson-code")
else open=("/Applications/Orson Code.app/Contents/MacOS/orson-code"); fi
step "A wrong download"
bad=$(mktemp -d); cp "$from"/* "$bad/"; for f in "$bad"/*.tar.gz; do printf x >> "$f"; done
if bash install.sh --yes --force --from "$bad" > /tmp/bad.txt; then echo "It installed something it shouldn't have"; exit 1; fi; tail -4 /tmp/bad.txt; [ "$("$orson" --version)" = "$version" ]
step "Opening it"
seen=${SEEN:-seen}; mkdir -p "$seen"; export ORSON_DATA; ORSON_DATA=$(mktemp -d)
if [ "$(uname -s)" = Linux ]; then
  if ! { command -v xvfb-run && command -v import && command -v dbus-run-session; } >/dev/null; then
    [ -n "${GITHUB_ACTIONS:-}" ] || { echo "No desktop here to open it on"; exit 0; }
    sudo apt-get install -yqq xvfb imagemagick dbus-x11 >/dev/null
  fi
  scripts/look.sh "$seen/app.png" "${open[@]}"
else
  "${open[@]}" & p=$!; sleep 10; screencapture -x "$seen/app.png" || true; kill -0 $p && echo "it is still open"; kill $p
fi
