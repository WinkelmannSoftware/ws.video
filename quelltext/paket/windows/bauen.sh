#!/usr/bin/env bash
# Schnürt WS.Video für Windows: Ordner WS.Video/ mit Programm, GTK, GStreamer und allen Bausteinen.
# Läuft in der MSYS2-Umgebung UCRT64 nach `cargo build --release`. Aufruf aus quelltext/:
#   bash paket/windows/bauen.sh <Zielordner>
set -euo pipefail
Q="$(cd "$(dirname "$0")/../.." && pwd)"
ZIEL="${1:-$Q/target/windows}"
P="$ZIEL/WS.Video"
M="${MINGW_PREFIX:-/ucrt64}"
rm -rf "$P"; mkdir -p "$P/bin" "$P/lib" "$P/share"

cp "$Q/target/release/ws-video.exe" "$P/bin/"

# GStreamer-Bausteine (ohne die, die Linux-Geräte oder Python brauchen) und der Bausteinsucher
mkdir -p "$P/lib/gstreamer-1.0" "$P/libexec/gstreamer-1.0"
cp "$M"/lib/gstreamer-1.0/*.dll "$P/lib/gstreamer-1.0/"
rm -f "$P"/lib/gstreamer-1.0/libgstpython*.dll
cp "$M"/libexec/gstreamer-1.0/gst-plugin-scanner.exe "$P/libexec/gstreamer-1.0/" 2>/dev/null || true
# Bilder laden (GTK), Einstellungsschemata, Symbole
cp -r "$M/lib/gdk-pixbuf-2.0" "$P/lib/"
mkdir -p "$P/share/glib-2.0"; cp -r "$M/share/glib-2.0/schemas" "$P/share/glib-2.0/"
glib-compile-schemas "$P/share/glib-2.0/schemas"
mkdir -p "$P/share/icons"; cp -r "$M/share/icons/hicolor" "$M/share/icons/Adwaita" "$P/share/icons/"
# Schriften und Vorlagen von WS.Video
mkdir -p "$P/share/ws-video/schriften"
cp "$Q"/paket/appimage/schrift/*.ttf "$P/share/ws-video/schriften/"
cp -r "$Q/paket/themen" "$Q/paket/vorlagen" "$P/share/ws-video/"
cp "$Q/paket/ws-video.svg" "$P/share/ws-video/"
cp "$Q/paket/LIZENZ.txt" "$P/"
cp "$Q/../GPL-3.txt" "$P/" 2>/dev/null || true

# Alle DLLs einsammeln, die Programm und Bausteine brauchen (rekursiv, nur aus MSYS2)
sammeln() {
  ldd "$@" 2>/dev/null | awk '{print $3}' | grep -i "^$M/bin/.*\.dll$" | sort -u
}
DATEIEN=("$P/bin/ws-video.exe" "$P"/lib/gstreamer-1.0/*.dll "$P/libexec/gstreamer-1.0/"*.exe $(find "$P/lib/gdk-pixbuf-2.0" -name '*.dll'))
for runde in 1 2 3 4; do
  neu=0
  for d in $(sammeln "${DATEIEN[@]}" "$P"/bin/*.dll 2>/dev/null); do
    b="$(basename "$d")"
    if [ ! -f "$P/bin/$b" ]; then cp "$d" "$P/bin/"; neu=1; fi
  done
  [ $neu = 0 ] && break
done
# gdk-pixbuf: Zwischenspeicher der Lader neu schreiben (Pfade relativ zum Paket)
GDK_PIXBUF_MODULEDIR="$P/lib/gdk-pixbuf-2.0/2.10.0/loaders" gdk-pixbuf-query-loaders > "$P/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" || true
sed -i "s|$(cygpath -m "$P")/||g; s|$P/||g" "$P/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" || true
# ohne Debug-Informationen ist das Paket deutlich kleiner
find "$P" -name '*.dll' -o -name '*.exe' | xargs strip --strip-debug 2>/dev/null || true
du -sh "$P"
echo "Fertig: $P"
