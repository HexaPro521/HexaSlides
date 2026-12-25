#!/bin/sh
# Usage: packaging/linux.sh PROGRAM VERSION [i686|armv7]. Writes a .tar.gz and a .deb to dist/.
# Name the processor if the program is for another one than this computer's.
set -eu
here=$(dirname "$0")
exe=$1
version=$2
libc=2.35
case ${3:-} in
  # The 32-bit ones are built on Debian 12.
  i686) arch=i686 deb=i386 libc=2.36 ;;
  armv7) arch=armv7 deb=armhf libc=2.36 ;;
  *) arch=$(uname -m) deb=$(dpkg --print-architecture) ;;
esac
rm -rf dist
name=HexaSlides-$version-linux-$arch
mkdir -p "dist/$name"
install -m755 "$exe" "dist/$name/hexaslides"
install -m644 "$here/hexaslides.desktop" "$here/../assets/icon.png" "$here/../assets/Phosphor-LICENSE.txt" "dist/$name/"
tar -C dist --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"

root=dist/root
install -Dm755 "$exe" "$root/usr/bin/hexaslides"
install -Dm644 "$here/hexaslides.desktop" "$root/usr/share/applications/hexaslides.desktop"
install -Dm644 "$here/../vendor/hexa-ui/mime/hexaslides.xml" "$root/usr/share/mime/packages/hexaslides.xml"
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
Depends: libc6 (>= $libc), libstdc++6, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libwayland-client0, libwayland-egl1, libegl1
Recommends: mesa-vulkan-drivers, libgl1-mesa-dri, zenity, xdg-desktop-portal, fonts-crosextra-carlito, fonts-crosextra-caladea, fonts-liberation, fonts-noto-core
Suggests: fonts-noto-cjk, fonts-noto-color-emoji
Description: Presentation editor
 Edits slides with text, shapes, pictures, tables and charts, gives slide shows,
 opens and saves PowerPoint files, and exports PDF and PNG.
C
dpkg-deb --root-owner-group --build "$root" "dist/$name.deb"
rm -rf "$root" "dist/$name"
