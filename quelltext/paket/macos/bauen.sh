#!/usr/bin/env bash
# Schnürt WS.Video.app für macOS (Homebrew-Bibliotheken werden mit dylibbundler ins Paket geholt).
# Nach `cargo build --release`. Aufruf aus quelltext/: bash paket/macos/bauen.sh <Zielordner>
set -euo pipefail
Q="$(cd "$(dirname "$0")/../.." && pwd)"
ZIEL="${1:-$Q/target/macos}"
VERSION="$(grep -m1 '^version' "$Q/Cargo.toml" | cut -d'"' -f2)"
B="$(brew --prefix)"
A="$ZIEL/WS.Video.app/Contents"
rm -rf "$ZIEL/WS.Video.app"; mkdir -p "$A/MacOS" "$A/Resources/lib/gstreamer-1.0" "$A/Resources/libexec/gstreamer-1.0" "$A/Resources/share"
cp "$Q/target/release/ws-video" "$A/MacOS/ws-video"

# GStreamer-Bausteine aus allen Homebrew-Paketen
for d in "$B"/lib/gstreamer-1.0 "$(brew --prefix gstreamer)"/lib/gstreamer-1.0 "$(brew --prefix gst-editing-services 2>/dev/null || echo /nix)"/lib/gstreamer-1.0; do
  [ -d "$d" ] && cp -n "$d"/*.dylib "$A/Resources/lib/gstreamer-1.0/" 2>/dev/null || true
done
rm -f "$A"/Resources/lib/gstreamer-1.0/libgstpython*.dylib
SCAN="$(find -L "$(brew --prefix gstreamer)/" "$B/libexec" -name gst-plugin-scanner 2>/dev/null | head -1)"
if [ -n "$SCAN" ]; then cp -L "$SCAN" "$A/Resources/libexec/gstreamer-1.0/"; else echo "Hinweis: gst-plugin-scanner nicht gefunden"; fi
mkdir -p "$A/Resources/share/glib-2.0"; cp -r "$B/share/glib-2.0/schemas" "$A/Resources/share/glib-2.0/"
glib-compile-schemas "$A/Resources/share/glib-2.0/schemas"
mkdir -p "$A/Resources/share/icons"; cp -r "$B/share/icons/hicolor" "$A/Resources/share/icons/" 2>/dev/null || true
[ -d "$B/share/icons/Adwaita" ] && cp -r "$B/share/icons/Adwaita" "$A/Resources/share/icons/"
mkdir -p "$A/Resources/share/ws-video/schriften"
cp "$Q"/paket/appimage/schrift/*.ttf "$A/Resources/share/ws-video/schriften/"
cp -r "$Q/paket/themen" "$Q/paket/vorlagen" "$A/Resources/share/ws-video/"

# Bibliotheken einsammeln und Verweise auf @executable_path umstellen
chmod -R u+w "$A/Resources/lib"
X=(-x "$A/MacOS/ws-video")
shopt -s nullglob
for f in "$A"/Resources/lib/gstreamer-1.0/*.dylib "$A"/Resources/libexec/gstreamer-1.0/*; do X+=(-x "$f"); done
shopt -u nullglob
dylibbundler -of -b "${X[@]}" -d "$A/Resources/lib" -p @executable_path/../Resources/lib/ -s "$B/lib" >/dev/null
# Ohne Signatur startet nichts auf Apple Silicon: einfache Ad-hoc-Signatur (kein Apple-Konto nötig)
codesign --force --deep -s - "$ZIEL/WS.Video.app" || true

# Programmsymbol
if command -v rsvg-convert >/dev/null; then
  I="$ZIEL/ws-video.iconset"; mkdir -p "$I"
  for s in 16 32 128 256 512; do
    rsvg-convert -w $s -h $s "$Q/paket/ws-video.svg" -o "$I/icon_${s}x${s}.png"
    rsvg-convert -w $((s*2)) -h $((s*2)) "$Q/paket/ws-video.svg" -o "$I/icon_${s}x${s}@2x.png"
  done
  iconutil -c icns "$I" -o "$A/Resources/ws-video.icns" && rm -rf "$I"
fi
# Die Homebrew-Bibliotheken bestimmen, ab welcher macOS-Version das Paket läuft
MINOS="$(otool -l "$(brew --prefix gtk4)/lib/libgtk-4.1.dylib" | awk '/minos/ {print $2; exit}')"; MINOS="${MINOS:-12.0}"
echo "Läuft ab macOS $MINOS"
cat > "$A/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>WS.Video</string>
  <key>CFBundleDisplayName</key><string>WS.Video</string>
  <key>CFBundleIdentifier</key><string>app.wsvideo.WSVideo</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleExecutable</key><string>ws-video</string>
  <key>CFBundleIconFile</key><string>ws-video</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>$MINOS</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCameraUsageDescription</key><string>WS.Video nimmt das Bild der Kamera auf.</string>
  <key>NSMicrophoneUsageDescription</key><string>WS.Video nimmt den Ton des Mikrofons auf.</string>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>WS.Video-Projekt</string>
    <key>CFBundleTypeExtensions</key><array><string>wsvideo</string></array>
    <key>CFBundleTypeRole</key><string>Editor</string>
  </dict></array>
</dict></plist>
PLIST
codesign --force --deep -s - "$ZIEL/WS.Video.app" || true
# Abbild zum Herunterladen
hdiutil create -volname "WS.Video" -srcfolder "$ZIEL/WS.Video.app" -ov -format UDZO "$ZIEL/WS.Video-$VERSION-macOS.dmg"
echo "Fertig: $ZIEL/WS.Video-$VERSION-macOS.dmg"
