#!/bin/bash
# Builds the app for the kind of computer this runs on, and puts it in release/ the way the
# installers want it. GitHub runs this on each of them when there's a new version.
#
#   scripts/release.sh            build, then pack
#   scripts/release.sh --pack     only pack what was built last
#
# The version itself is in Cargo.toml. On Windows it runs in Git Bash.
set -euo pipefail
cd "$(dirname "$0")/.."
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=macos-arm64 ;;
  Linux-x86_64) platform=linux-x64 ;;
  Linux-aarch64) platform=linux-arm64 ;;
  MINGW*-x86_64|MSYS*-x86_64) platform=windows-x64 ;;
  *) echo "There's no release for $(uname -s) on $(uname -m)." >&2; exit 1 ;;
esac
home=$HOME; here=$PWD; exe=""; cargo="$HOME/.cargo"
if [ $platform = windows-x64 ]; then
  home=$(cygpath -w "$HOME"); here=$(cygpath -w "$PWD"); cargo="$home\\.cargo"; exe=.exe
  # Microsoft's compiler notes it as well, in the parts that are written in C. It reads this by
  # itself. Git Bash would take it for a path and change it.
  export CL="-d1trimfile:$home\\" MSYS2_ENV_CONV_EXCL=CL
fi
# The compiler notes where every file was, which would put this computer's folders and user name in
# the app. The last match counts. It's separated this way because a folder can have a space in it.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$home=home${sep}--remap-path-prefix=$cargo=cargo${sep}--remap-path-prefix=$here=orson"
# So it doesn't need Microsoft's runtime, which not every PC has.
[ $platform != windows-x64 ] || export CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS${sep}-Ctarget-feature=+crt-static"
if [ "${1:-}" != --pack ]; then
  # Each system needs some libraries of its own, and their licenses have to come along. This also
  # stops if one of them could restrict Orson's own code.
  PYTHONUTF8=1 "$(command -v python3 || command -v python)" scripts/notices.py
  cargo build --release --locked -p orson-cli
  if [ $platform = macos-arm64 ]; then
    # The `orson` command goes inside the app. Tauri wants the kind of computer in the file's name.
    # So do its hands. Neither is in tauri.conf.json, because then nothing would build without them.
    mkdir -p target/command
    cp target/release/orson "target/command/orson-$(rustc -vV | sed -n 's/^host: //p')"
    scripts/hands.sh release
    CI=true npx tauri build --bundles app --config '{"bundle":{"externalBin":["../target/command/orson"],"macOS":{"files":{"Helpers/Orson Hands.app":"../target/hands/Orson Hands.app"}}}}'
  else CI=true npx tauri build --no-bundle; fi
fi

wanted=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf release; mkdir -p release
file="orson-code-$wanted-$platform.tar.gz"
if [ $platform = macos-arm64 ]; then
  app="target/release/bundle/macos/Orson Code.app"; orson="$app/Contents/MacOS/orson"
  version=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")
  [ "$version" = "$wanted" ] || { echo "The app is $version, but Cargo.toml says $wanted. Build it again." >&2; exit 1; }
  codesign --verify --deep --strict "$app"
else
  app="target/pack/orson-code"; [ $platform != windows-x64 ] || app="target/pack/Orson Code"
  rm -rf target/pack; mkdir -p "$app"
  cp "target/release/orson-code$exe" "target/release/orson$exe" THIRD-PARTY.txt "$app/"
  echo "$wanted" > "$app/VERSION"
  orson="$app/orson$exe"
  if [ $platform != windows-x64 ]; then
    mkdir "$app/icons"; cp app/icons/32x32.png app/icons/128x128.png "$app/icons/"; cp app/icons/128x128@2x.png "$app/icons/256x256.png"
  fi
fi
[ "$("$orson" --version | tr -d '\r')" = "$wanted" ] || { echo "The orson command is missing or from another version. Build it again." >&2; exit 1; }
if LC_ALL=C grep -rlaF "$home" "$app"; then
  echo "These have this computer's folders in them. Build the app with this script. For example:" >&2
  LC_ALL=C grep -rhaoF -m 5 "$home" "$app" | sort | uniq -c >&2 || true
  LC_ALL=C tr -c '[:print:]' '\n' < "$orson" | grep -F "$home" | cut -c1-300 | sort -u | head -12 >&2 || true
  exit 1
fi
# Nor who packed it.
case $platform in
  # Without the extra files macOS would put in for things only it understands.
  macos-arm64) COPYFILE_DISABLE=1 tar --no-xattrs --uid 0 --gid 0 --uname root --gname wheel -czf "release/$file" -C "${app%/*}" "${app##*/}" ;;
  windows-x64) file="${file%.tar.gz}.zip"; (cd target/pack && "$SYSTEMROOT/System32/tar.exe" -a -c -f "$here\\release\\$file" "Orson Code") ;;
  *) tar --owner=root:0 --group=root:0 -czf "release/$file" -C target/pack orson-code ;;
esac
if command -v sha256sum >/dev/null; then sum=$(sha256sum "release/$file"); else sum=$(shasum -a 256 "release/$file"); fi
# What the installers read. GitHub puts the lines of all of them together.
sum=${sum#\\}
printf 'version=%s\n%s=%s %s %s\n' "$wanted" "$platform" "$file" "$(wc -c < "release/$file" | tr -d ' ')" "${sum%% *}" > release/latest.txt
cat release/latest.txt
