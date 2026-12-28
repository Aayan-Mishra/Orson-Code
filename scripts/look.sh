#!/bin/bash
# Opens a program on a screen nobody sees, says how long its window took, and takes a picture.
# Needs Xvfb, ImageMagick and D-Bus.
#
#   scripts/look.sh picture.png program
set -euo pipefail
# With a session of its own. In one that has no desktop, every app first waits for a service that can't start.
if [ -z "${LOOKING:-}" ]; then LOOKING=1 exec dbus-run-session -- xvfb-run -a -s "-screen 0 1440x900x24" "$0" "$@"; fi
picture=$1; shift
"$@" & p=$!; colors=0; begun=$SECONDS
# A window that never shows, or shows nothing, has next to no colors.
while [ $((SECONDS - begun)) -lt 40 ] && [ "$colors" -le 30 ]; do sleep 1; import -window root "$picture"; colors=$(identify -format %k "$picture"); done
echo "$colors colors after $((SECONDS - begun)) seconds"
# It fades in.
sleep 2; import -window root "$picture"
kill -0 $p && echo "it is still open"; kill $p
[ "$colors" -gt 30 ] || { echo "There's nothing to see"; exit 1; }
