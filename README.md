<p align="center"><img src="ws-video.svg" width="96" alt="WS.Video"></p>

# WS.Video

Kostenloser, quelloffener Bildschirmrekorder und Videoeditor für Linux mit Wayland, von [Winkelmann.Software](https://winkelmann.software).
Bildschirm, Kamera, Mikrofon und Systemton werden getrennt aufgenommen und landen direkt im Editor:
Schnitt, Übergänge, Animationen, Zoom auf den Mauszeiger, Klick-Ringe, Tonverbesserung per Klick und
Export bis 4K (H.264, HEVC, AV1, auch auf der Grafikkarte).

**Download:** [Releases](../../releases/latest) · **Installationsanleitung:** [ANLEITUNG.md](ANLEITUNG.md) · **Webseite und Service:** [winkelmann.software](https://winkelmann.software)

![Editor](bilder/editor-animation.png)

## Installieren

**AppImage** (Ubuntu ab 24.04, Linux Mint 22, Debian 13, Fedora ab 43, Rocky Linux 10, Arch):
`WS.Video-0.9.1-x86_64.AppImage` aus den [Releases](../../releases/latest) laden, ausführbar machen, starten.

```bash
chmod +x WS.Video-0.9.1-x86_64.AppImage
./WS.Video-0.9.1-x86_64.AppImage
```

**Arch / Omarchy** klassisch: `ws-video-0.9.1.tar.gz` entpacken und `./install.sh` ausführen. Aus diesem
Repository heraus baut `./install.sh` das Programm aus dem Quelltext (Rust, braucht `cargo`).
Das AppImage baut `quelltext/paket/appimage/bauen.py`.

Schritt für Schritt für jedes System: [ANLEITUNG.md](ANLEITUNG.md). Alle Funktionen und Änderungen: [LIESMICH.md](LIESMICH.md).

## Aufnahmen aus WS Remote (wsrec)

Ab 0.10.0 öffnet WS.Video Schulungsaufnahmen aus WS Remote: den Paket-Ordner bzw. dessen `manifest.json` öffnen oder `ws-video pfad/zum/paket` aufrufen. Das Video, die Klicks und das Whiteboard (Pfeile, Rahmen, Text, Freihand, SOP-Symbole) liegen dann als normale Spuren im Projekt und lassen sich schneiden und korrigieren. „Whiteboard-Version“ speichert die Markierungen als neue Version unter `edits/`; die Aufnahme selbst bleibt unverändert. Format und Annahmen: [docs/wsrec-annahmen.md](docs/wsrec-annahmen.md).

## Whiteboard und Schritt-Anleitung bei der Aufnahme

Ab 0.11.0 hat das Aufnahme-Fenster zwei Haken. **Whiteboard** blendet während der Aufnahme eine schmale, senkrechte Werkzeugleiste ein (links oder rechts andockbar, am Griff verschiebbar) mit Laserzeiger, Pfeil, Rahmen, Ellipse, Nummer, SOP-Symbolen, Text, Stift und Textmarker, Farbe, Strichstärke, Rückgängig und Leeren. Gezeichnet wird auf einer eigenen Ebene, die unter Hyprland nicht mitgefilmt wird; die Markierungen landen als `whiteboard.v1.jsonl` in der Aufnahme und sind im Editor wie bei WS-Remote-Aufnahmen bearbeitbar. Zeichnen ein/aus: Stift-Knopf oder `ws-video --whiteboard`. **Schritt-Anleitung** schreibt nach der Aufnahme `anleitung/anleitung.md` mit einem Bild je Klick. Benötigt das Paket `gtk4-layer-shell` (installiert `install.sh`, im AppImage enthalten).

## Schneiden mit Marken und Kapiteln

Ab 0.12.0 zeigt das Zeitlineal Marken: gelb für Kapitel, rot für Hinweise zum Schnitt. Marker aus WS Remote (`events.jsonl`) kommen automatisch mit. `M` setzt oder entfernt eine Kapitelmarke am Abspielkopf, `Umschalt + M` einen Hinweis für den Schnitt, `,` und `.` springen zur vorigen bzw. nächsten Marke. Rechtsklick auf eine Marke: umbenennen, Art wechseln, löschen oder **bis zur nächsten Marke herausschneiden**. Markierungen, die über eine Schnittstelle reichen, werden gekürzt statt zerteilt. Beim Export entstehen auf Wunsch `.kapitel.txt` (für YouTube) und `.kapitel.vtt`; Schulungsaufnahmen landen standardmäßig im Paket unter `exports/`. Eine Whiteboard-Version nach dem Schnitt hält die behaltenen Abschnitte (`keep_ms`) und die Marken fest.

## Markierungen im Schulungsstil

Ab 0.13.0 gibt es unter Anmerkungen → Schulung fertige Bausteine: Notizzettel in Handschrift, gebogener Pfeil, handgezeichneter Kreis, Schrittnummer, Hinweis-Banner und eine **Lupe** (Stelle in der Vorschau anklicken, der Ausschnitt erscheint vergrößert im Kreis mit Ring und Linie). Pfeile haben einen Regler „Bogen“, Pfeile und Formen den Schalter „Wie von Hand gezeichnet“. Auf der Zeichenebene bei der Aufnahme sind Pfeile leicht gebogen, Ellipsen handgezeichnet und Text wird zum Notizzettel. Zeiger aus WS Remote mit `author` bekommen ein Namensschild. Die Handschrift Caveat (SIL Open Font License, `paket/schriften/`) liegt im Programm.

### Zeichenebene ab 0.15.1

- Text und Projektkarte haben eigene Eingabefelder, die die Tastatur bekommen (Esc schließt).
- Strichstärke: Klick öffnet eine Auswahl mit fünf Stärken.
- 16 Farben, darunter Neongrün, Neonorange, Neongelb, Neonblau und Neonpink.
- Eimer (Taste E): Kreis oder Rahmen anklicken füllt ihn halb durchsichtig mit der aktuellen Farbe, nochmal anklicken nimmt die Füllung weg. Umschalt+Klick setzt die Umrandung auf aktuelle Farbe und Stärke.
- Textmarker in Gelb, Rot, Grün, Blau und Grau (Auswahl beim Klick auf das Werkzeug).
- Mausklicks erscheinen als neongelber Ring auf der Zeichenebene; im Editor ist Neongelb jetzt die Grundfarbe der Klick-Anzeige.

### Bausteine und Module ab 0.16.0

- **Verschieben** (Hand, Taste V): jedes Teil lässt sich ziehen und rastet magnetisch an Kanten anderer Teile ein. Was aneinander andockt, wird ein Modul und bewegt sich gemeinsam. Umschalt+Ziehen löst ein Teil aus dem Modul.
- Text hat keinen Hintergrund mehr (dunkler Rand für Lesbarkeit). Text, Nummern und Symbole in einem Kreis oder Rahmen gehören zu dessen Modul; gefüllte Kreise und Rahmen liegen immer im Hintergrund.
- Eine Pfeilspitze, die auf einer Form endet, rastet an deren Rand ein und gehört zu ihrem Modul.
- Projektkarte aus Bausteinen: Überschrift, Notiz, To-do-Liste, Bild, Video, Link, Datei, Farben, Verbindung, in jeder Reihenfolge und beliebig oft. Jeder neue Baustein dockt unter dem aktuellen an; „Neues Modul“ beginnt ein eigenes. Das Feld öffnet sich direkt neben der Leiste.

## Projektkarten (Bausteine)

Ab 0.14.0 gibt es Projektkarten mit Überschrift, Kennzeichnung (z. B. „Privat“), Notizen, Abschnitten und Aufgaben zum Abhaken. Bei der Aufnahme öffnet der Karten-Knopf in der Werkzeugleiste ein Feld zum Anlegen und Abhaken; im Editor steht die Karte unter Anmerkungen → Schulung, ihr Inhalt wird im Textfeld bearbeitet:

```
@Schulung
# Seitenzahlen einfügen
Fußzeile beim Schnitt vergrößern.
## Aufgaben
[x] Position prüfen
[ ] Pfeile ausrichten
```

Ab 0.15.0 nimmt eine Karte auch Bilder, Videos, Links, Dateien und Farbmuster auf, und Karten lassen sich zu einem Board verbinden:

```
# WS.Shop
Bild: medien/startseite.png
Video: medien/ablauf.mp4
Link: Handbuch | https://example.org/handbuch
Datei: medien/plan.pdf
Farben: #00c853 #041318 #1e88e5
-> WS.CRM
```

`-> Titel` zieht eine gebogene Verbindungslinie zur Karte mit diesem Titel (eigene Spur „Verbindungen“, wird automatisch nachgeführt). Im Editor fügt der Knopf „Bild, Video oder Datei zur Karte …“ eine Datei ein und übernimmt sie in den Projektordner; bei der Aufnahme gibt es dafür eigene Knöpfe im Kartenfeld. Bilder und Videos erscheinen als Vorschau in der Karte.

Karten mit `@Privat` sind nur für den Schnitt und fehlen im fertigen Video. Beim Export entstehen auf Wunsch `.board.json` und `.board.md` mit allen Karten und Aufgaben (für WS Productivity).

## Aufbau

| Ordner | Inhalt |
| --- | --- |
| `quelltext/` | Rust-Quelltext (GTK 4, GStreamer, GStreamer Editing Services) |
| `themen/` | Beispiel für ein eigenes Design |
| `vorlagen/` | Bildvorlagen |
| `bilder/` | Bildschirmfotos |
| `install.sh`, `uninstall.sh` | Installieren und Entfernen |

## Fehler melden

`ws-video --fehlerbericht` ausführen und die Datei `~/Downloads/ws-video-fehlerbericht.txt` an ein
[Issue](../../issues) anhängen.

## Lizenz

GNU General Public License Version 3 oder später, siehe [LIZENZ.txt](LIZENZ.txt) und [LICENSE](LICENSE).
Die Namen „WS.Video“ und „Winkelmann.Software“ sowie das Logo sind davon ausgenommen.
