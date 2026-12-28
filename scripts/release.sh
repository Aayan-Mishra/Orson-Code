#!/bin/bash
# Builds the app and puts everything the home page has to serve into release/ and site/public/.
#
#   scripts/release.sh            build, then pack
#   scripts/release.sh --pack     only pack what was built last
#
# Deploy site/ afterwards. Its latest.txt is what tells the installer about a new version. The
# version itself is in Cargo.toml.
set -euo pipefail
cd "$(dirname "$0")/.."
# The compiler notes where every file was, which would put this computer's folders and user name in
# the app. The last match counts. It's separated this way because a folder can have a space in it.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=home${sep}--remap-path-prefix=$HOME/.cargo=cargo${sep}--remap-path-prefix=$PWD=orson"
if [ "${1:-}" != --pack ]; then
  # The `orson` command goes inside the app. Tauri wants the kind of computer in the file's name.
  # It isn't in tauri.conf.json, because then nothing would build without it.
  cargo build --release --locked -p orson-cli
  mkdir -p target/command
  cp target/release/orson "target/command/orson-$(rustc -vV | sed -n 's/^host: //p')"
  CI=true npx tauri build --bundles app --config '{"bundle":{"externalBin":["../target/command/orson"]}}'
fi

app="target/release/bundle/macos/Orson Code.app"
version=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")
wanted=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ "$version" = "$wanted" ] || { echo "The app is $version, but Cargo.toml says $wanted. Build it again." >&2; exit 1; }
codesign --verify --deep --strict "$app"
[ "$("$app/Contents/MacOS/orson" --version)" = "$version" ] || { echo "The orson command in the app is missing or from another version. Build it again." >&2; exit 1; }
if LC_ALL=C grep -rlaF "$HOME" "$app"; then echo "These have this computer's folders in them. Build the app with this script." >&2; exit 1; fi
bash -n install.sh

file="releases/orson-code-$version-macos-arm64.tar.gz"
rm -rf release; mkdir -p release/releases
# Without the extra files macOS would put in for things only it understands.
# Nor who packed it.
COPYFILE_DISABLE=1 tar --no-xattrs --uid 0 --gid 0 --uname root --gname wheel -czf "release/$file" -C "${app%/*}" "${app##*/}"
cp install.sh release/install.sh
cat > release/latest.txt <<END
version=$version
file=$file
sha256=$(shasum -a 256 "release/$file" | cut -d' ' -f1)
size=$(wc -c < "release/$file" | tr -d ' ')
END
# The site only ever offers the newest one.
rm -rf site/public/releases; cp -R release/ site/public/
cat release/latest.txt
