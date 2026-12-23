#!/usr/bin/env bash
# Wraps the Linux program in a .deb package and in a .tar.gz for everything else.
#
# installer/linux.sh target/release/bonfire 0.3.7 out
set -euo pipefail
program=$(realpath "$1") version=$2 out=$(realpath -m "$3")
here=$(cd "$(dirname "$0")" && pwd) work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

# The number of these changes between distributions, and where theirs is not present it would not
# get to open.
if readelf -d "$program" | grep -E 'NEEDED.*lib(ssl|crypto|xdo)\.'; then
  echo 'The program asks for libraries that are not everywhere.' >&2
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
# The libraries it uses are stated by the program itself.
mkdir -p "$work/debian" "$root/DEBIAN"
printf 'Source: bonfire\n\nPackage: bonfire\nArchitecture: amd64\n' > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O "$root/usr/bin/bonfire" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
cat > "$root/DEBIAN/control" <<CONTROL
Package: bonfire
Version: $version
Architecture: amd64
Maintainer: feliivk <55937617+feliivk@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $needs
Section: games
Priority: optional
Homepage: https://github.com/feliivk/bonfire
Description: Game servers for you and your friends, without opening ports
 Set up a Minecraft server on your PC, turn it on and send each friend a code.
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/bonfire_${version}_amd64.deb"
