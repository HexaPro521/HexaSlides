#!/bin/sh
# Usage: packaging/macos.sh VERSION PROGRAM... Joins the programs into HexaSlides.app and
# writes it as a .zip to dist/.
set -eu
here=$(dirname "$0")
version=$1
shift
rm -rf dist
app=dist/HexaSlides.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist/icon.iconset
lipo -create "$@" -output "$app/Contents/MacOS/hexaslides"
for s in 16 32 128 256; do
  sips -z $s $s "$here/../assets/icon.png" --out "dist/icon.iconset/icon_${s}x$s.png" > /dev/null
done
sips -z 256 256 "$here/../assets/icon.png" --out dist/icon.iconset/icon_128x128@2x.png > /dev/null
iconutil -c icns dist/icon.iconset -o "$app/Contents/Resources/icon.icns"
rm -r dist/icon.iconset
cp "$here/../assets/Phosphor-LICENSE.txt" "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>HexaSlides</string>
<key>CFBundleDisplayName</key><string>HexaSlides</string>
<key>CFBundleIdentifier</key><string>io.github.hexapro521.hexaslides</string>
<key>CFBundleExecutable</key><string>hexaslides</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>${MACOSX_DEPLOYMENT_TARGET:-12.0}</string>
<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
# Signed without a certificate, which Macs with Apple chips need to run it at all.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "dist/HexaSlides-$version-macos-universal.zip"
