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

### Jeder Abschnitt eine eigene Ebene ab 0.21.0

- **Eine Spur je Abschnitt.** Jeder Whiteboard-Abschnitt einer Aufnahme bekommt seine eigene Spur „Abschnitt n · Whiteboard“ mit allen seinen Elementen. So lässt sich jeder Abschnitt für sich aus- und einblenden, sperren, verschieben oder löschen.
- **Alle Werkzeuge kommen mit:** Projektkarte, Text, Pfeil, Linie, Rahmen, Kreis, Nummer, Symbol, Stift, Neonstift, Füllungen und jetzt auch der **Zeiger**. Der Zeiger läuft seinen Weg so ab, wie du ihn bei der Aufnahme bewegt hast.
- **Gelöschtes bleibt bis zu seiner Zeit.** Was du während der Aufnahme löschst (oder was automatisch ausgeblendet wird), erscheint im Editor zu seiner Zeit und verschwindet in dem Moment, in dem du es gelöscht hast. Rechts steht dann „von–bis“ in der Liste, in der Zeitleiste eine dünne Linie bis zum Ende.
- **Ende ändern:** Für das gewählte Element rechts „Hier ausblenden“ (verschwindet am Abspielkopf) oder „Bis zum Ende“ (bleibt bis zum Ende des Abschnitts).
- Projekte, die mit 0.19.0 oder 0.20.0 angelegt wurden, behalten ihre gemeinsame Spur; neue Aufnahmen bekommen die neue Aufteilung.

### Whiteboard-Elemente einzeln in der Zeitleiste ab 0.22.0

- **Jedes Element ein eigener Balken.** In der Spur eines Abschnitts liegt jedes Element (Text, Pfeil, Rahmen, Projektkarte, Zeiger …) als eigener Balken vom Erscheinen bis zum Verschwinden. Elemente, die gleichzeitig zu sehen sind, stehen in Zeilen untereinander. Ein Element ist kein Video: Es bleibt als Text, Pfeil oder Karte gespeichert und ist jederzeit bearbeitbar.
- **In der Zeitleiste:** Klick wählt ein Element, Ziehen verschiebt es in der Zeit, an den Kanten ändern sich Beginn und Ende (ganz nach rechts = bis zum Ende des Abschnitts), die Punkte oben am gewählten Balken stellen Ein- und Ausblenden ein. Doppelklick öffnet die Werkzeuge der Aufnahme mit diesem Element. Das Dreieck im Spurkopf klappt den Abschnitt auf eine Zeile zusammen.
- **Rechts:** Ein- und Ausblenden in Sekunden, Farbe, Text, Ende. **Strg+C / Strg+V** kopiert ein Element und fügt es am Abspielkopf ein (leicht versetzt), **Entf** löscht es.
- Projekte aus 0.19.0 bis 0.21.0 werden beim Öffnen umgestellt: Jeder Abschnitt bekommt seine eigene Spur.

### Ton: weniger Rauschen, Ton als Datei und Audacity ab 0.24.0

- **Rauschen in den Pausen:** „Rauschen entfernen“ senkt jetzt die Pausen zwischen den Sätzen von selbst mit ab. Dort blieb bisher ein Restrauschen, das man ohne Sprache deutlich hörte. Der Regler „Pausen“ verstärkt das noch. Die Rauschminderung reicht jetzt bis 38 dB statt 30 dB.
- **Angleichen hebt Pausen nicht mehr an.** Die Anhebung von „Angleichen“ gilt nur noch für Sprache. Vorher wurde das Restrauschen zwischen den Sätzen mit lauter.
- **Ton exportieren:** Pfeil neben „Exportieren“ › „Ton exportieren …“ oder Rechtsklick auf eine Spur (links im Spurkopf) oder einen Clip mit Ton. Wählbar: gesamter Ton, eine Spur oder ein Clip; „wie zu hören“ (mit Lautstärke und Tonbearbeitung) oder „Original“; WAV mit 24 Bit oder FLAC. Eine Spur beginnt in der Datei bei 0:00, ein Clip bei seinem Anfang.
- **In Audacity bearbeiten** (Rechtsklick): WS.Video legt den Ton unter `ton/` im Projektordner ab und öffnet ihn in Audacity. Zurück geht es in Audacity mit „Datei › Exportieren › Als WAV exportieren“, Ordner `ton`, gleicher Name, überschreiben. WS.Video übernimmt den bearbeiteten Ton dann von selbst an dieselbe Stelle.
- **Ton ersetzen …** (Rechtsklick): setzt eine beliebige Tondatei an die Stelle des Clips oder der Spur. Der neue Ton gilt so, wie er in der Datei ist (Lautstärke 100 %, ohne weitere Tonbearbeitung). Videos behalten ihr Bild und werden stumm, ihr neuer Ton liegt auf einer eigenen Spur darüber. Strg+Z macht alles rückgängig.
- Ohne Oberfläche: `ws-video --ton-export projekt.wsvideo ziel.wav [alles|spur:NAME|clip:ID] [original]`.

### Pfeile, Nummern und Texte nachbearbeiten ab 0.23.0

- **Pfeil:** Anklicken (mit dem Pfeil- oder dem Auswählen-Werkzeug) zeigt drei Griffe. Anfang und Spitze (orange) lassen sich in jede Richtung ziehen: länger, kürzer, gedreht. Der Griff in der Mitte biegt den Pfeil, ganz gerade gezogen wird er wieder gerade. Landet ein Ende in einem Rahmen, einer Karte oder einem Text, rastet es an deren Rand ein und folgt ihr danach; außerhalb löst es sich.
- **Nummer:** Anklicken und eine Ziffer tippen ändert die Zahl (mehrstellig: Ziffern kurz nacheinander). Gibt es die neue Zahl schon, bekommt diese Nummer die alte Zahl: Aus 1, 2, 3 wird mit „2 → 3“ also 1, 3, 2. Mit dem Feld „Nummer“ geht es auch: Nummer anklicken, dann die Zahl im Feld wählen.
- **Größe:** Text, Nummer und Symbol haben unten rechts einen Griff für die Größe.
- Das gilt bei der Aufnahme und im Editor („Whiteboard bearbeiten“), Rückgängig nimmt jede Änderung zurück.

### Vorhandene Elemente korrigieren ab 0.22.6

- Klick mit einem Werkzeug auf ein **vorhandenes** Element nimmt dieses Element, statt ein neues darüber anzulegen. Das gilt für Pfeil, Rahmen, Kreis, Nummer, Symbol und Text, bei der Aufnahme und im Editor. Ziehen verschiebt das Element, bei Rahmen und Kreisen ändern die Griffe die Größe, Entf löscht es.
- **Text:** Klick mit dem Text-Werkzeug in einen vorhandenen Text öffnet ihn zur Korrektur, auch in der zweiten oder dritten Zeile. Die Lage eines Textes wird jetzt genau gemessen (vorher nur geschätzt, daneben entstand ein neuer Text).
- Pfeile und Linien zählen nur auf dem Strich, leere Rahmen und Kreise nur auf dem Rand: Innerhalb eines Rahmens lässt sich weiter ein neuer Rahmen oder Pfeil zeichnen. Gefüllte Formen, Texte, Nummern, Symbole und Karten zählen auf ihrer ganzen Fläche.
- Neu entsteht ein Element auf freier Fläche. Mit **Umschalt** entsteht es auch über einem vorhandenen.

### Monitor wählen und aktivem Bildschirm folgen ab 0.22.5

- Unter Hyprland reicht das Feld **Monitor** im Aufnahmefenster: WS.Video öffnet den gewählten Monitor selbst, ohne Auswahlfenster, und zeigt ihn gleich in der Vorschau. „Quelle wählen …“ braucht es nur noch für ein einzelnes Fenster oder einen Bereich; wählst du dort einen Monitor, stellt sich das Feld von selbst darauf ein.
- **Aktivem Bildschirm folgen:** Haken setzen, unter **Zweiter Monitor** schlägt WS.Video einen vor (nicht den ersten und möglichst nicht den, auf dem WS.Video läuft). Im Video ist dann immer der Monitor zu sehen, auf dem der Mauszeiger steht; steht er auf einem dritten Monitor, bleibt das Bild beim letzten.
- Derselbe Monitor als erster und zweiter wird abgelehnt, mit Hinweis. Bisher konnte das passieren, wenn das Auswahlfenster für beide Quellen dieselbe Wahl wiederhergestellt hat; dann hat das Folgen nie umgeschaltet.
- Prüfen ohne Aufnahme: `ws-video --test-monitor DVI-I-2` öffnet den Monitor beim Portal und schließt ihn wieder.

### Nummern frei wählen ab 0.22.4

- Das Werkzeug **Nummer** (N) öffnet neben der Leiste ein Feld mit den Nummern 1 bis 20. Die gewählte Nummer kommt als Nächstes, danach zählt sie bei jedem Klick eins weiter, ohne Obergrenze. Mit den Ziffertasten geht es auch (1–9, 0 = 10).
- Im Editor zählen neue Nummern im ganzen Abschnitt weiter, auch wenn am Abspielkopf noch keine Nummer zu sehen ist (bisher fing es dann wieder bei 1 an).
- Wie viele Elemente in einen Abschnitt passen: Es gibt keine feste Grenze. Gemessen: Der Export einer Minute mit 300 Elementen in einem Abschnitt dauert nur etwa 5 Sekunden länger als ohne. In der Zeitleiste bekommt jedes gleichzeitig sichtbare Element eine eigene Zeile; die Spur lässt sich mit dem Dreieck zuklappen. Übersichtlich bleibt es bis etwa 20 bis 30 gleichzeitig sichtbare Elemente, danach lohnt „Neuer Abschnitt“.

### Desktop aufnehmen ohne die Zeichnungen ab 0.22.1

- Ab 0.22.2 macht WS.Video das selbst: Ist „Whiteboard“ angehakt, nimmt es den Desktop des gewählten Monitors als Arbeitsbereich auf, ohne Auswahlfenster (Hyprland ab 0.57, xdg-desktop-portal-hyprland ab 1.5). Gefilmt wird der ganze Desktop mit Fenstern und Leiste, die Zeichenebene und die Werkzeugleiste lässt Hyprland dabei ganz weg. Wie das unter Windows gehen soll: [docs/zeichenebene-getrennt.md](docs/zeichenebene-getrennt.md).
- Von Hand geht es auch: im Auswahlfenster des Systems den Reiter **„Workspaces“** wählen.
- Ab 0.22.3: Die Werkzeugleiste und die Zeichenfläche bleiben auf dem Bildschirm immer sichtbar, nur im Video fehlen sie. Sie liegen auf dem gefilmten Monitor; welcher das ist, steht in der Aufnahmeleiste („Whiteboard-Leiste auf …“). WS.Video erkennt den Monitor am Namen, den das Auswahlfenster meldet, und holt die Leiste immer ganz in den Bildschirm, auch wenn ihre gemerkte Höhe von einem größeren Monitor stammt.
- WS.Video erkennt diese Aufnahmeart (das Portal meldet eine „virtuelle“ Quelle in der Größe eines Monitors) und setzt nur zur Laufzeit eine Ebenenregel `no_screen_share` für die Ebene `ws-video-tafel-unsichtbar`; die Hyprland-Einstellungsdateien bleiben unberührt. Die Whiteboard-Spuren sind dann im Editor sichtbar und kommen erst beim Export ins Video.
- Beim Reiter „Monitors“ bleibt es wie bisher: Die Zeichnungen sind im Video, die Whiteboard-Spur ist ausgeblendet („schon im Video“).

### Whiteboard im Editor nachbearbeiten ab 0.20.0

- **Dieselben Werkzeuge wie bei der Aufnahme.** Doppelklick auf einen Whiteboard-Abschnitt in der Vorschau (oder rechts „Whiteboard bearbeiten“) legt die Zeichenfläche mit der senkrechten Leiste über die Vorschau. Gezeigt wird, was am Abspielkopf zu sehen ist.
- **Alles wie beim Zeichnen:** Elemente wählen (auch mehrere), verschieben, an den Griffen größer oder kleiner ziehen, Text per Doppelklick ändern (Strg+A markiert alles), Kartenzeilen bearbeiten, Bausteine in Karten ziehen, füllen, Farbe und Strichstärke, duplizieren, löschen. Neu gezeichnete Elemente erscheinen am Abspielkopf.
- **Rückgängig** (Strg+Z/Y) läuft über den Verlauf des Editors. **Esc** hebt erst die Auswahl auf und beendet dann; ebenso der rote Knopf oben in der Leiste. Abspielen beendet die Bearbeitung ebenfalls.
- Behoben: Auf der Zeichenfläche zog ein Element manchmal eine dünne Linie vom vorherigen her (z. B. von einer Projektkarte zu einer Nummer).

### Whiteboard als eigene Ebene ab 0.19.0

- **Im Editor eigene Spur „Whiteboard“.** Je Abschnitt ein Clip „Whiteboard: Abschnitt n“. Jedes Element erscheint zu dem Zeitpunkt, an dem du es gezeichnet hast, und bleibt bis zum Ende des Abschnitts stehen. Erst beim Export wird alles zu einem Video zusammengesetzt.
- **Jedes Element einzeln korrigieren:** Klick in der Vorschau wählt ein Element, Ziehen verschiebt es, Doppelklick ändert den Text, Entf löscht es. Rechts steht die Liste aller Elemente mit Zeitpunkt (Klick springt hin), Auge (ausblenden, bleibt in der Liste) und Papierkorb; darunter Farbe und Text des gewählten Elements. Striche in der Zeitleiste zeigen, wann ein Element erscheint.
- **Wichtig für die Aufnahme unter Hyprland 0.56:** Getrennt bleibt das Whiteboard nur, wenn du ein **Fenster** aufnimmst (im Auswahlfenster beim Start den Reiter „Windows“). Bei einer Aufnahme des **ganzen Bildschirms** filmt Hyprland die Zeichenebene mit, denn es kann sie dort nur schwarz übermalen. Dann liegt die Spur „Whiteboard (schon im Video)“ ausgeblendet im Projekt, zum Nachlesen und Dokumentieren.
- Der Rekorder merkt sich in `whiteboard.v1.jsonl` (erste Zeile `"op":"aufnahme"`), ob ein Fenster oder der Bildschirm aufgenommen wurde und wo das Fenster lag. Die Lage wird beim Start gemessen; das Fenster während der Aufnahme nicht verschieben.

### Editor-Aufteilung ab 0.18.1

Linke Leiste, Vorschau, rechte Leiste und Zeitleiste sind durch Teiler getrennt, die man mit der Maus zieht. Ohne Ziehen passt sich die Aufteilung dem Fenster an: Auf großen Bildschirmen werden die Leisten breiter und die Zeitleiste höher. Gezogene Größen merkt sich WS.Video für das nächste Mal (`ed_left`, `ed_right`, `ed_bottom` in `~/.config/ws-video/einstellungen.json`, 0 = automatisch). Die Liste „Anmerkungen“ rollt jetzt; vorher machte sie das Fenster höher als den Bildschirm und schob die Zeitleiste hinaus.

### Whiteboard ab 0.18.0

- **Was du zeichnest, ist im Video zu sehen.** Hyprland kann eine Ebene nur vom Mitfilmen ausnehmen, indem es sie im Bild schwarz übermalt; die Zeichenebene bedeckt den ganzen Monitor, deshalb waren Aufnahmen und Bildschirmfotos bis 0.17.0 schwarz, solange Zeichnen an war. Die Ebene heißt jetzt `ws-video-tafel` und hat keine solche Regel mehr.
- **Tastatur:** Im Zeichenmodus bekommt die Zeichenfläche alle Tasten: Esc (Eingabe abbrechen, Auswahl aufheben, dann Zeichnen aus), Strg+Z/Y, Strg+D, Entf, Pfeiltasten, Buchstaben für die Werkzeuge.
- **Text** wird direkt auf der Fläche getippt, beim Tippen dunkelgrau hinterlegt. Enter = fertig, Umschalt+Enter = neue Zeile, Strg+V fügt ein.
- **Felder neben der Leiste** statt Aufklapp-Menüs: Farbe, Strichstärke, Neonstift (Neongrün, Neongelb, Neonrot, Neonblau, Neongrau), Symbole, Bausteine.
- **Bausteine** (Projektkarte, Überschrift, Notiz, To-do, Bild, Video, Link, Datei, Farben, Verbindung) aus dem Feld in eine Karte ziehen, eine grüne Linie zeigt die Einfügestelle; auf freier Fläche entsteht eine neue Karte. Klick auf einen Baustein fügt ihn in die gewählte Karte ein. Danach wird gleich in der Karte getippt; bei To-dos legt Enter die nächste Aufgabe an. Doppelklick (Auswählen) bearbeitet eine Zeile, Klick aufs Kästchen hakt ab.
- **Symbole** aus dem Feld auf die Fläche ziehen oder anklicken und dann auf die Fläche klicken.
- **Neuer Abschnitt** (Knopf unter den Bausteinen): Die Tafel wird geleert, im Editor steht an dieser Stelle eine Kapitelmarke „Abschnitt 2“, „Abschnitt 3“ …
- Die Leiste nimmt keine Tastatur mehr an; „Privat“ für Karten entfällt bei der Aufnahme, weil alles im Bild ist.

### Bedienung wie im Visionboard ab 0.17.0

- **Auswählen** (Pfeil, Taste V): Klick wählt ein Teil, Umschalt+Klick nimmt weitere dazu, ein Rahmen auf freier Fläche wählt alles, was er berührt. Gewählte Teile haben einen grün gestrichelten Rahmen und Griffe.
- **Ziehen** verschiebt die Auswahl. Orange Hilfslinien zeigen, wenn Kanten oder Mitten mit anderen Teilen fluchten (Fangbereich 6 Pixel), sonst rastet das Teil im 10-Pixel-Raster ein. Was ganz in einem gewählten Kreis oder Rahmen liegt, wandert mit.
- **Griffe:** Rahmen und Kreise an acht Griffen vergrößern, Karten nur in der Breite (die Höhe folgt dem Inhalt).
- **Karten zusammenführen:** eine Karte auf eine andere ziehen, eine grüne Linie zeigt die Einfügestelle. Mit Umschalt wird nur abgelegt.
- **Pfeile hängen an Formen:** beginnt oder endet ein Pfeil in einer Form, Karte oder einem Text, folgt er ihr beim Verschieben.
- **Tasten:** Strg+Z rückgängig, Strg+Y oder Strg+Umschalt+Z wiederholen, Strg+D verdoppeln, Strg+A alles wählen, Entf löschen, Pfeiltasten schieben um 10 Pixel (mit Umschalt 1 Pixel), Esc hebt die Auswahl auf (zweimal: Zeichnen aus).
- **Projektkarte:** Element wählen (Überschrift, Notiz, To-do, Bild, Video, Link, Datei, Farben, Verbindung), Text eingeben, Enter. Jedes Element kommt unten in dieselbe Karte, in jeder Reihenfolge und beliebig oft; im Feld lassen sich Elemente mit ▲▼ umsortieren und mit ✕ entfernen. Eine gewählte Karte wird im Feld bearbeitet. „Neue Karte“ setzt die nächste an eine freie Stelle.
- Farben im CI-Design: dunkles Blaugrün, Grün #00e676, Neongrün, Neonorange.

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
