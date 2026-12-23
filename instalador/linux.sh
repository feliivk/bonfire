#!/usr/bin/env bash
# Envuelve el programa de Linux en un paquete .deb y en un .tar.gz para lo demás.
#
#   instalador/linux.sh target/release/bonfire 0.3.7 salida
set -euo pipefail
program=$(realpath "$1") version=$2 out=$(realpath -m "$3")
here=$(cd "$(dirname "$0")" && pwd) work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

# El número de estas cambia entre distribuciones, y donde no esté el suyo no llegaría a abrir.
if readelf -d "$program" | grep -E 'NEEDED.*lib(ssl|crypto|xdo)\.'; then
  echo 'El programa pide bibliotecas que no hay en todas partes.' >&2
  exit 1
fi

files() {
  install -Dm755 "$program" "$1/bin/bonfire"
  install -Dm644 "$here/bonfire.desktop" "$1/share/applications/bonfire.desktop"
  install -Dm644 "$here/../app/assets/bonfire.png" "$1/share/icons/hicolor/64x64/apps/bonfire.png"
}

name=bonfire-$version-linux-x64
files "$work/$name"
install -Dm644 "$here/../LICENSE" "$work/$name/LICENSE"
tar -C "$work" --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" "$name"

root=$work/deb
files "$root/usr"
install -Dm644 "$here/../LICENSE" "$root/usr/share/doc/bonfire/copyright"
# Las bibliotecas que usa las dice el propio programa.
mkdir -p "$work/debian" "$root/DEBIAN"
printf 'Source: bonfire\n\nPackage: bonfire\nArchitecture: amd64\n' > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O "$root/usr/bin/bonfire" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
cat > "$root/DEBIAN/control" <<CONTROL
Package: bonfire
Version: $version
Architecture: amd64
Maintainer: feliivk <55937617+feliivk@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $needs, libayatana-appindicator3-1
Section: games
Priority: optional
Homepage: https://github.com/feliivk/bonfire
Description: Game servers for you and your friends, without opening ports
 Set up a Minecraft server on your PC, turn it on and send each friend a code.
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/bonfire_${version}_amd64.deb"
