#!/bin/sh
# Builds the disk image in target/installer. Needs the Xcode command line tools.
set -eu
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=15.0
cargo build --release --locked
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=target/installer/macos
app=$work/image/Shellgate.app
rm -rf "$work"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/icon.iconset"

for size in 16 32 128 256 512; do
    sips -s format png -z $size $size assets/icon.svg --out "$work/icon.iconset/icon_${size}x$size.png" >/dev/null
    sips -s format png -z $((size * 2)) $((size * 2)) assets/icon.svg --out "$work/icon.iconset/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Contents/Resources/icon.icns"

cp target/release/shellgate target/release/shellgate-app "$app/Contents/MacOS"
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>io.github.maicol07.shellgate</string>
    <key>CFBundleName</key><string>Shellgate</string>
    <key>CFBundleExecutable</key><string>shellgate-app</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>it</string></array>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

# Signed only for this content: there is no Apple Developer account.
codesign --force --sign - "$app/Contents/MacOS/shellgate"
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"

ln -s /Applications "$work/image/Applications"
image=target/installer/shellgate-$version-$(uname -m).dmg
hdiutil create -quiet -ov -volname Shellgate -srcfolder "$work/image" -format UDZO "$image"
rm -rf "$work"
ls -l "$image"
