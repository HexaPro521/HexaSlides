#!/bin/sh
# Usage: packaging/linux.sh PROGRAM VERSION. Writes a .tar.gz and a .deb to dist/.
set -eu
here=$(dirname "$0")
exe=$1
version=$2
arch=$(uname -m)
deb=$(dpkg --print-architecture)
rm -rf dist
name=HexaSlides-$version-linux-$arch
mkdir -p "dist/$name"
install -m755 "$exe" "dist/$name/hexaslides"
install -m644 "$here/hexaslides.desktop" "$here/../assets/icon.png" "$here/../assets/Phosphor-LICENSE.txt" "dist/$name/"
tar -C dist --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"

root=dist/root
install -Dm755 "$exe" "$root/usr/bin/hexaslides"
install -Dm644 "$here/hexaslides.desktop" "$root/usr/share/applications/hexaslides.desktop"
install -Dm644 "$here/../assets/icon.png" "$root/usr/share/icons/hicolor/256x256/apps/hexaslides.png"
install -Dm644 "$here/../assets/Phosphor-LICENSE.txt" "$root/usr/share/doc/hexaslides/Phosphor-LICENSE.txt"
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<C
Package: hexaslides
Version: $version
Architecture: $deb
Maintainer: HexaSlides <noreply@github.com>
Section: editors
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libstdc++6, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libwayland-client0, libwayland-egl1, libegl1
Recommends: mesa-vulkan-drivers, xdg-desktop-portal, fonts-crosextra-carlito, fonts-crosextra-caladea, fonts-liberation, fonts-noto-core
Suggests: fonts-noto-cjk, fonts-noto-color-emoji
Description: Presentation editor
 Edits slides with text, shapes, pictures, tables and charts, gives slide shows,
 opens and saves PowerPoint files, and exports PDF and PNG.
C
dpkg-deb --root-owner-group --build "$root" "dist/$name.deb"
rm -rf "$root" "dist/$name"
