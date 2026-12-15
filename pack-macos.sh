#!/bin/sh
# NoralWeb GUI'yi macOS .app paketine sarar, ad-hoc imzalar, tar.gz yapar.
# Kullanim: pack-macos.sh <arm64|x64> <derlenmis-binary-yolu> [surum]
# Ornek: ./pack-macos.sh arm64 target/release/noral-web 0.37.0
set -e
ARCH="$1"
BIN="$2"
if [ -n "${3:-}" ]; then
  VERSION="$3"
elif [ -n "${VERSION:-}" ]; then
  VERSION="$VERSION"
elif [ -f Cargo.toml ]; then
  VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
else
  echo "HATA: surum belirtilmedi (3. arguman, VERSION degiskeni veya Cargo.toml gerekli)." >&2
  exit 1
fi
VERSION="${VERSION#v}"
APP="NoralWeb.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp "$BIN" "$APP/Contents/MacOS/NoralWeb"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>NoralWeb</string>
  <key>CFBundleIdentifier</key><string>com.noralweb.app</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleExecutable</key><string>NoralWeb</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
codesign --force --deep -s - "$APP"
tar -czf "NoralWeb-macos-$ARCH.tar.gz" "$APP"
rm -rf "$APP"
echo "hazir: NoralWeb-macos-$ARCH.tar.gz (v$VERSION)"
