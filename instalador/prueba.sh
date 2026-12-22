#!/usr/bin/env bash
# Instala el paquete de Linux, abre bonfire en una pantalla que no se ve y lo quita. Solo
# se usa en GitHub: instala de verdad.
#
#   instalador/prueba.sh out
set -euo pipefail
[ -n "${GITHUB_ACTIONS:-}" ] || { echo 'Esto instala bonfire de verdad: solo es para GitHub.' >&2; exit 1; }
out=$(realpath "$1") ; deb=$(ls "$out"/*.deb) ; tar=$(ls "$out"/*.tar.gz)
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
tar -tzf "$tar"
sudo apt-get install -y --no-install-recommends "$deb"

mkdir -p ~/bonfire && echo 'esto no se toca' > ~/bonfire/mundo.txt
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
[ -n "${window:-}" ] || { echo 'No salió la ventana.' >&2; exit 1; }
kill -0 $app || { echo 'Se cerró sola.' >&2; exit 1; }
# Una ventana lisa es una página que no cargó, y una estrecha se sale de la pantalla.
import -window "$window" "$RUNNER_TEMP/ventana.png"
read -r colours wide < <(identify -format '%k %w\n' "$RUNNER_TEMP/ventana.png")
echo "la ventana tiene $colours colores y mide $wide de ancho"
[ "$colours" -gt 100 ] || { echo 'La ventana salió vacía.' >&2; exit 1; }
[ "$wide" -gt 1000 ] || { echo 'La ventana no se ve entera.' >&2; exit 1; }
kill $app; wait $app || true

sudo apt-get remove -y bonfire
[ ! -e /usr/bin/bonfire ] && [ -e ~/bonfire/mundo.txt ]
echo 'bien: se instala, se abre, se quita y no toca los servidores'
