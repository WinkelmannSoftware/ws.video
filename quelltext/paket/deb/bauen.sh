#!/usr/bin/env bash
# Baut das Debian-Paket ws-video_<Version>_amd64.deb (Debian 13, Ubuntu ab 24.04, Linux Mint 22).
# Aufruf aus quelltext/: bash paket/deb/bauen.sh [Zielordner]
# Vorher: cargo build --release (am besten auf Ubuntu 24.04, dann passt das Paket auf alle drei Systeme)
set -euo pipefail
Q="$(cd "$(dirname "$0")/../.." && pwd)"     # quelltext/
R="$(cd "$Q/.." && pwd)"                      # Wurzel des Repos
ZIEL="${1:-$Q/target}"
BIN="$Q/target/release/ws-video"
VERSION="$(grep -m1 '^version' "$Q/Cargo.toml" | cut -d'"' -f2)"
ARCH="$(dpkg --print-architecture)"
"$BIN" --version | grep -q "$VERSION" || { echo "Programm meldet nicht Version $VERSION – erst neu bauen"; exit 1; }

W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
P="$W/ws-video_${VERSION}_${ARCH}"
mkdir -p "$P/DEBIAN" "$P/usr/bin" "$P/usr/share/applications" "$P/usr/share/icons/hicolor/scalable/apps" \
         "$P/usr/share/mime/packages" "$P/usr/share/doc/ws-video" "$P/usr/share/ws-video"
install -m755 "$BIN" "$P/usr/bin/ws-video"
install -m644 "$Q/paket/ws-video.svg" "$P/usr/share/icons/hicolor/scalable/apps/ws-video.svg"
cp -r "$Q/paket/themen" "$Q/paket/vorlagen" "$P/usr/share/ws-video/"
install -m644 "$Q/paket/LIESMICH.md" "$P/usr/share/doc/ws-video/LIESMICH.md"
{ echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
  echo "Upstream-Name: WS.Video"; echo "Source: https://github.com/WinkelmannSoftware/ws.video"; echo
  echo "Files: *"; echo "Copyright: Winkelmann.Software"; echo "License: GPL-3.0-or-later"
  echo " Name und Logo „WS.Video“ / „Winkelmann.Software“ sind von der Lizenz ausgenommen."
  echo " Den vollen Lizenztext enthält /usr/share/common-licenses/GPL-3."; } > "$P/usr/share/doc/ws-video/copyright"

cat > "$P/usr/share/applications/app.wsvideo.WSVideo.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=WS.Video
Comment=Bildschirm aufnehmen und Videos bearbeiten
Exec=/usr/bin/ws-video %F
Icon=ws-video
Terminal=false
Categories=AudioVideo;Video;Recorder;
MimeType=application/x-wsvideo;
StartupWMClass=app.wsvideo.WSVideo
DESKTOP
cat > "$P/usr/share/mime/packages/app.wsvideo.WSVideo.xml" <<MIMEXML
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-wsvideo">
    <comment>WS.Video-Projekt</comment>
    <glob pattern="*.wsvideo"/>
    <icon name="ws-video"/>
  </mime-type>
</mime-info>
MIMEXML

# Bibliotheken, die das Programm direkt braucht, ermittelt dpkg-shlibdeps aus dem Programm selbst
mkdir -p "$W/debian"; echo "Source: ws-video" > "$W/debian/control"
LIBS="$(cd "$W" && dpkg-shlibdeps -O "$P/usr/bin/ws-video" 2>/dev/null | sed 's/^shlibs:Depends=//')"
# GStreamer-Bausteine werden zur Laufzeit geladen und tauchen dort nicht auf
PLUGINS="gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-ugly, gstreamer1.0-libav, gstreamer1.0-pipewire, gstreamer1.0-pulseaudio | pipewire-pulse"
GROESSE="$(du -sk "$P/usr" | cut -f1)"
cat > "$P/DEBIAN/control" <<CONTROL
Package: ws-video
Version: $VERSION
Architecture: $ARCH
Maintainer: Winkelmann.Software <https://winkelmann.software>
Installed-Size: $GROESSE
Depends: $LIBS, $PLUGINS
Recommends: xdg-desktop-portal, xdg-desktop-portal-gnome | xdg-desktop-portal-kde | xdg-desktop-portal-wlr | xdg-desktop-portal-hyprland, fonts-inter, gstreamer1.0-vaapi, curl
Suggests: libgtk4-layer-shell0, audacity
Section: video
Priority: optional
Homepage: https://winkelmann.software
Description: Bildschirmrekorder und Videoeditor
 WS.Video nimmt Bildschirm, Kamera, Mikrofon und Systemton auf und schneidet
 daraus fertige Anleitungsvideos: Zoom auf den Mauszeiger, Markierungen,
 Whiteboard, Untertitel per Spracherkennung, Tonbearbeitung und Export.
CONTROL
cat > "$P/DEBIAN/postinst" <<'POST'
#!/bin/sh
set -e
command -v update-mime-database >/dev/null && update-mime-database /usr/share/mime || true
command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
exit 0
POST
cp "$P/DEBIAN/postinst" "$P/DEBIAN/postrm"; chmod 755 "$P/DEBIAN/postinst" "$P/DEBIAN/postrm"
mkdir -p "$ZIEL"
dpkg-deb --root-owner-group -Zxz --build "$P" "$ZIEL/ws-video_${VERSION}_${ARCH}.deb"
echo "Fertig: $ZIEL/ws-video_${VERSION}_${ARCH}.deb"
