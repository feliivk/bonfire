#!/usr/bin/env bash
# Installs the Linux package, opens bonfire on a screen that is not seen and removes it. Only used
# on GitHub: it really installs.
#
# installer/test.sh out
set -euo pipefail
[ -n "${GITHUB_ACTIONS:-}" ] || { echo 'This really installs bonfire: it is only for GitHub.' >&2; exit 1; }
out=$(realpath "$1") ; deb=$(ls "$out"/*.deb) ; tar=$(ls "$out"/*.tar.gz)
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
tar -tzf "$tar"
sudo apt-get install -y --no-install-recommends "$deb"

mkdir -p ~/bonfire && echo 'this is not touched' > ~/bonfire/world.txt
export DISPLAY=:99 GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_COMPOSITING_MODE=1
Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 & screen=$!
trap 'kill $screen 2>/dev/null || true' EXIT
sleep 2
bonfire > "$RUNNER_TEMP/bonfire.log" 2>&1 & app=$!
for _ in $(seq 40); do
  window=$(xdotool search --onlyvisible --name '^bonfire$' 2>/dev/null | head -1 || true)
  [ -n "$window" ] && break
  sleep 1
done
sleep 8
cat "$RUNNER_TEMP/bonfire.log"
[ -n "${window:-}" ] || { echo 'The window did not show up.' >&2; exit 1; }
kill -0 $app || { echo 'It closed by itself.' >&2; exit 1; }
# A plain window is a page that did not load, and a narrow one goes off the screen.
import -window "$window" "$RUNNER_TEMP/window.png"
read -r colours wide < <(identify -format '%k %w\n' "$RUNNER_TEMP/window.png")
echo "the window has $colours colors and is $wide wide"
[ "$colours" -gt 100 ] || { echo 'The window came up empty.' >&2; exit 1; }
[ "$wide" -gt 1000 ] || { echo 'Part of the window is out of sight.' >&2; exit 1; }
kill $app; wait $app || true

sudo apt-get remove -y bonfire
[ ! -e /usr/bin/bonfire ] && [ -e ~/bonfire/world.txt ]
echo 'good: it installs, opens, gets removed and does not touch the servers'
