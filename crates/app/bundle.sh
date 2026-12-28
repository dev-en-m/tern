#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."

cargo build --release -p app
version=$(cargo pkgid -p app | sed 's/.*[#@]//')
app=target/release/Tern.app/Contents
icons=target/release/Tern.iconset
mkdir -p "$app/MacOS" "$app/Resources" "$icons"
cp target/release/app "$app/MacOS/Tern"

for size in 16 32 128 256; do
  double=$((size * 2))
  sips -z $size $size crates/app/assets/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -z $double $double crates/app/assets/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
cp crates/app/assets/icon.png "$icons/icon_512x512.png"
iconutil -c icns "$icons" -o "$app/Resources/Tern.icns"

cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tern</string>
  <key>CFBundleExecutable</key><string>Tern</string>
  <key>CFBundleIdentifier</key><string>io.github.dev-en-m.tern</string>
  <key>CFBundleIconFile</key><string>Tern</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Tern sends your requests to servers in your local network.</string>
</dict>
</plist>
PLIST

plutil -lint "$app/Info.plist"
codesign --force --sign - target/release/Tern.app
codesign --verify --strict target/release/Tern.app
du -sh target/release/Tern.app
