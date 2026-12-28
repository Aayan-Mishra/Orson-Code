#!/bin/sh
# Runs the engine's tests on Linux from a Mac, in one of Apple's container VMs.
# Containers hide parts of /proc, which a normal Linux machine doesn't and which
# bubblewrap needs, so that is turned off.
# The VM is kept between runs and holds on to 3 GB of memory while it's up.
# Pause it with: container stop orson-linux. Remove it with: container rm --force orson-linux
cd "$(dirname "$0")/.." || exit 1
container start orson-linux >/dev/null 2>&1
if ! container exec orson-linux bwrap --version >/dev/null 2>&1; then
  container rm --force orson-linux >/dev/null 2>&1
  container run -d --name orson-linux --cap-add ALL --masked-path NONE --read-only-path NONE --memory 3G --cpus 4 --volume "$PWD:/src" --progress plain docker.io/library/rust:slim sleep infinity || exit 1
  container exec orson-linux sh -c 'apt-get update -qq && apt-get install -yqq git gcc libc6-dev bubblewrap procps && useradd -m dev' || exit 1
fi
exec container exec orson-linux sh -c '
  mkdir -p /home/dev/orson && cd /home/dev/orson
  # Without the app: its window needs desktop libraries, and nothing here opens one.
  cp -r /src/Cargo.toml /src/Cargo.lock /src/engine /src/cli . && sed -i "s/, *\"app\"//" Cargo.toml && chown -R dev:dev /home/dev
  exec setpriv --reuid=dev --regid=dev --clear-groups env HOME=/home/dev PATH="$PATH" CARGO_HOME=/home/dev/.cargo RUSTUP_TOOLCHAIN="$(rustup show active-toolchain | cut -d" " -f1)" "$@"' sh "$@"
