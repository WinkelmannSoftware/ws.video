# WS.Video – STAND.md (Arbeitspaket V0)

> **Versionen:** V0 bis V4 sind nur die Namen der Arbeitspakete aus dem Entwicklungsplan, keine Versionsnummern. Es ist keine neue Software: WS.Video zählt von **0.9.1** weiter. Die wsrec-Erweiterung (Pakete V1 und V2) erscheint als **WS.Video 0.10.0**, Korrekturen danach als 0.10.1, 0.10.2 usw. Whiteboard und Schritt-Anleitung im eigenen Rekorder (Paket W, Januar 2027) kommt als 0.11.0, Schnitt und Export aus V3/V4 danach als 0.12.0.

Stand: 17.12.2026 · gelesen: Version **0.9.1** (Branch `claude/project-thread-ex9s3g`, PR #1, identisch mit `ws-video/aktuell/ws-video-0.9.1.tar.gz`) · am Code wurde nichts geändert.

## 0. Fortschritt (17.12., nach Andres Freigabe „mach einfach weiter“)

- **V1 und V2 umgesetzt** (WS.Video 0.10.0, Pull Request auf GitHub): Paket öffnen (Kommandozeile, Dialog über `manifest.json`, Startseite), Video mit Pausen-Umrechnung, Klicks als Zeigerspur, Whiteboard als Spuren mit Pfeil, Form, Text, Freihand (neue Clip-Art), Schritt-Marke und SOP-Symbol; Knopf „Whiteboard-Version“ schreibt `edits/whiteboard.vN.jsonl` mit SHA-256 und Vorgänger. `ws-video --render paket/` gibt ein Paket direkt als Video aus.
- **SOP-Symbole** aus Andres Paket (21 Symbole, gleiche IDs wie WS Remote) eingebaut: im Editor unter Anmerkungen → SOP-Symbole, im Whiteboard als `"type":"icon"`.
- **Schnitt** geht damit sofort mit den vorhandenen Werkzeugen; beim Speichern einer Version wird die Zeit über den Bildschirm-Clip zurückgerechnet.
- **Annahmen zum Format** stehen im Repo unter `docs/wsrec-annahmen.md`, solange AUFZEICHNUNGSFORMAT.md fehlt. Offene Frage 5 (Unterordner `ws-video/` im Paket) ist so entschieden; die Versionen stehen in `edits/manifest.json`, das Haupt-Manifest bleibt unberührt.
- **Paket W umgesetzt** (WS.Video 0.11.0, zweiter Pull Request): Haken „Whiteboard“ und „Schritt-Anleitung“ im Aufnahme-Fenster. Senkrechte, schwebende Werkzeugleiste nach Andres Wunsch (links/rechts andockbar, verschiebbar): Laserzeiger, Pfeil, Rahmen, Ellipse, Nummer, SOP-Symbole, Text, Stift, Textmarker, Farbe, Stärke, Ausblenden nach 0/3/5/10 s, Rückgängig, Leeren. Zeichenebene über gtk4-layer-shell mit Hyprland-Regel `no_screen_share` (nicht mitgefilmt). Speichert `whiteboard.v1.jsonl` im wsrec-Format; Schritt-Anleitung als `anleitung/anleitung.md` mit Bild je Klick und Fenstertitel. Geprüft unter Sway ohne Bildschirm; echte Hyprland-Prüfung nur bei Andre.
- **Schnitt/Export umgesetzt** (WS.Video 0.12.0, gleicher Pull Request): Marken im Zeitlineal (aus `events.jsonl`, Taste M, Umschalt+M für Schnitt-Hinweise, `,`/`.` springen), Rechtsklick „Bis zur nächsten Marke herausschneiden“, Markierungen über eine Schnittstelle werden gekürzt statt zerteilt, Whiteboard-Version nach dem Schnitt mit `keep_ms` und `marks`, Export mit Kapiteldateien (.kapitel.txt für YouTube, .kapitel.vtt) und Ablage im Paket unter `exports/`.
- **Paket D umgesetzt** (WS.Video 0.13.0, gleicher Pull Request): gebogene Pfeile (Regler „Bogen“), handgezeichnete Kreise und Rahmen, Handschrift Caveat für Notizzettel, Vorlagen unter Anmerkungen → Schulung (Notizzettel, gebogener Pfeil, Kreis, Schrittnummer, Hinweis-Banner, Lupe mit Ring und Linie), gleicher Stil auf der Zeichenebene bei der Aufnahme, Namensschild für Zeiger mit `author`. Bausteine und Projektkarte (Paket B) folgen als 0.14.0.
- **Paket B, erster Teil** (WS.Video 0.14.0, gleicher Pull Request): Projektkarte nach Andres Entwurf (Uhrzeit, Kennzeichnung, Überschrift, Notiz, Abschnitte, Aufgaben zum Abhaken), bei der Aufnahme über den Karten-Knopf der Leiste, im Editor unter Anmerkungen → Schulung, im Whiteboard-Format als `type: "card"`. `@Privat` = nicht im fertigen Video. Export für WS Productivity als `.board.json`/`.board.md` (eigenes Format, bis das Importformat feststeht). Noch offen aus Paket B: Teambearbeitung (gehört zu WS Remote).
- **Paket B, zweiter Teil** (WS.Video 0.15.0, gleicher Pull Request): Karten mit Bild, Video (Vorschaubild), Link, Datei und Farbmustern; Board mit gebogenen Verbindungslinien (`-> Titel`); Knöpfe dafür im Kartenfeld der Aufnahme und „Bild, Video oder Datei zur Karte …“ im Editor; alles auch in `.board.json`/`.board.md`.
- Noch offen in 0.10.0: Griffe an Pfeil-Enden, Freihand neu zeichnen im Editor (kommt mit dem Zeichenfenster aus Paket W), Anzeige der Marker aus `events.jsonl`.

## 1. Was vorhanden ist

| Bereich | Stand | Dateien |
|---|---|---|
| Sprache, Bibliotheken | Rust 2021, GTK4 0.11, gstreamer-rs 0.25, GES (Schnitt/Export), ashpd (Portal), serde_json, tract-onnx (Personenmaske) | `quelltext/Cargo.toml` |
| Umfang | rund 15 200 Zeilen Rust in 40 Dateien | `quelltext/src/` |
| Projektmodell | `Project` → `tracks`, `clips`, `media`, `audio_profiles`. Das Modell (JSON) ist die Wahrheit, `engine.rs` baut daraus die GES-Zeitleiste. | `model.rs`, `engine.rs` |
| Projektformat | `.wsvideo` (JSON, `version: 3`). Projekt = Ordner `Name/Name.wsvideo`, Pfade relativ gespeichert, beim Laden absolut; fehlende Dateien werden im Ordner gesucht. Speichern atomar (`.tmp` + rename), Autosave alle 5 s. | `model.rs` (`save`, `load`, `map_paths`) |
| Öffnen | Datei `.wsvideo` oder Projektordner (`project_file_in`), per Kommandozeile, Startseite oder Dialog | `ui/app.rs`, `main.rs` |
| Aufnahme → Projekt | eigene Aufnahme legt je Quelle eine Datei an (bildschirm.mkv, kamera.mkv, kamera2.mkv, mikrofon.mka, systemton.mka, mauszeiger.json); `ops::project_from_recording` baut daraus Spuren und Clips mit Versatz | `ops.rs`, `recorder/session.rs` |
| Mauszeiger/Klicks | eigene Datenspur `mauszeiger.json` (`CursorData`: Monitore mit Layout, Skalierung, Proben `[t,x,y]`, Klicks `[t,taste,x,y]`), wird vom Element `wscursor` ins Bild gezeichnet (Größe, Glättung, Klick-Ringe) | `cursordata.rs`, `elements/cursor.rs` |
| Anmerkungen | Clip-Arten `Text`, `Shape` (Rechteck, abgerundet, Ellipse), `Arrow`, `Blur`. Jede Anmerkung ist ein Clip mit Rechteck in Projektpixeln, Beginn, Dauer, Farben, Strichstärke, Schatten, Animationen (`anims`: Lage/Größe über die Zeit), Ein-/Ausblenden. Gezeichnet mit Cairo als PNG (Zwischenspeicher) und in GES wie ein Bild eingesetzt. | `annot.rs`, `ops::add_annotation`, `engine.rs` |
| Bearbeiten auf der Arbeitsfläche | Auswählen, Verschieben, Größe ändern mit Griffen, Fangen an Hilfslinien, Rückgängig/Wiederholen, Eigenschaften rechts | `ui/canvas.rs`, `ui/props.rs`, `ui/editor.rs` |
| Export | MP4 (H.264/HEVC/AV1, GPU oder Software), auch ohne Oberfläche: `ws-video --render` | `engine.rs`, `ui/export.rs` |
| Tests | 9 Unit-Tests (Ton, Tastenkürzel, Startmenü, pactl, Vorschau); Prüfaufrufe `--test-record`, `--test-play`, `--test-stress`, `--test-ton`; Oberfläche bisher nur mit Xvfb + `WS_FAKE=1` | verstreut |

## 2. Was für wsrec fehlt

1. **Kein Importweg für fremde Aufnahmen.** Öffnen kennt nur `.wsvideo`. Ein wsrec-Paket braucht einen eigenen Leser, der es auf `Project` abbildet (so wie `project_from_recording` es für eigene Aufnahmen tut).
2. **Keine Verbindung Clip ↔ Whiteboard-Objekt.** Clips haben nur eine Zahl als `id`. Für V2 muss jeder Whiteboard-Clip die Objekt-ID aus `whiteboard.v1.jsonl` behalten, damit Änderungen zurückgeschrieben werden können.
3. **Kein Freihand-Strich.** Es gibt Text, Rechteck/Ellipse und Pfeil, aber keine Linie aus Punkten. Kommt im Whiteboard Freihand vor, braucht WS.Video eine neue Clip-Art (z. B. `Stroke` mit Punktliste). Das berührt 8 Dateien (überall, wo `Kind::Arrow` vorkommt).
4. **Pfeile nur diagonal im Rechteck.** Ein Pfeil ist Rechteck + eine von 4 Richtungen. Beliebige Pfeile von A nach B lassen sich damit abbilden (Rechteck = Hülle, Richtung = Vorzeichen von dx/dy), waagerechte und senkrechte Pfeile haben dann ein sehr flaches Rechteck. Das reicht für V1; für sauberes Ziehen an den Pfeilenden ist in V2 ein eigener Griff je Ende sinnvoll.
5. **Ereignisse.** Klicks und Zeigerwege kennt WS.Video nur aus `mauszeiger.json`. `events.jsonl` lässt sich beim Öffnen in dieses Format umrechnen; dann funktionieren Zeiger, Glättung und Klick-Ringe ohne neuen Code im Bildteil.
6. **Kein SHA-256.** Dafür kommt eine kleine Abhängigkeit dazu (`sha2`).
7. **Keine Pausen-Segmente.** Das Modell hat eine durchgehende Zeitleiste. Pausen müssen beim Einlesen in eine Zeitumrechnung (Aufnahmezeit → Videozeit) übersetzt werden.

## 3. Wichtig vor V1

- **PR #1 (0.9.1) ist noch offen.** `main` steht auf 0.9.0. V1 sollte auf 0.9.1 aufbauen. Vorschlag: PR #1 zusammenführen; bis dahin baut dieser Thread auf dem Branch von PR #1 auf.
- **Die Vorgaben fehlen im Projektordner.** `ws-remote-video/ws-video/ENTWICKLUNG.md` und `ws-remote-video/AUFZEICHNUNGSFORMAT.md` liegen (17.12., 8 Uhr) nicht in den Projektdateien. Diese STAND.md stützt sich nur auf die Kurzbeschreibung im Entwicklungsplan. Abnahmekriterien und Formatdetails sind deshalb noch nicht abgeglichen.
- **Zielsystem.** Nach der Notiz vom 15.12. ist WS.Video nur für Andre auf Omarchy. Der Gesamttest am 31.12. läuft aber „auf frischem System“. Welche Distribution? Das AppImage 0.9.x ist der naheliegende Weg dorthin.
- **Bauumgebung hier.** In der Cloud-Umgebung fehlen GTK4/GStreamer/GES zurzeit; sie werden für V1 nachinstalliert (früher ging das, Test mit Xvfb + `WS_FAKE=1`). Echte Abnahme nur bei Andre.

## 4. Angepasster Plan

### Grundsatz (Andre, 17.12.)
Das vorhandene WS.Video wird erweitert, es entsteht kein zweites Programm und kein zweites Projektformat. Ein wsrec-Paket wird beim Öffnen auf das vorhandene `Project` abgebildet. Danach ist es ein ganz normales WS.Video-Projekt: Die Aufnahme lässt sich mit den vorhandenen Werkzeugen schneiden (Teilen, Bereich herausschneiden mit Lückenschluss, Trimmen, Übergänge, Ton verbessern, Export), und das Whiteboard aus WS Remote liegt als eigene Spur darüber und lässt sich korrigieren. Die Originaldateien des Pakets werden nie verändert.

### Arbeitspaket V1 (für 0.10.0) – wsrec öffnen, Video und Whiteboard anzeigen (fällig 20.12.)
1. `wsrec.rs` (neu): `manifest.json`, `events.jsonl`, `whiteboard.v1.jsonl` lesen (serde), Formatversion prüfen, verständliche Fehlermeldung bei unbekannter Version oder fehlender Datei.
2. Abbildung auf `Project`:
   - Projektgröße und Bildrate aus dem Bildschirmvideo,
   - Spur „Bildschirm“ (Video), Spur „Ton“ (falls Audio im Paket),
   - Zeitumrechnung ms → Sekunden, Pausen-Segmente berücksichtigen,
   - `events.jsonl` → `mauszeiger.json`-Daten (Zeigerweg, Klicks) für `wscursor`,
   - Spur „Whiteboard“: je Objekt ein Clip; Beginn = Anlegen, Ende = Entfernen bzw. Aufnahmeende; Koordinaten 0..1 × Projektgröße; Lageänderungen als `anims`, Stiländerungen als geteilter Clip.
3. Neue Felder im Clip, beide optional, damit alte `.wsvideo` lesbar bleiben: `wb_id` (Objekt-ID) und `wb_layer` (Herkunft „Whiteboard“). Freihand: neue Clip-Art `Stroke` mit Punkten (nur falls das Format Freihand hat).
4. Öffnen: Ordner mit `manifest.json` (und Endung `.wsrec`, falls das Format eine hat) über Kommandozeile, Dialog und Startseite. Die Projektdatei von WS.Video liegt in einem eigenen Unterordner des Pakets (Vorschlag `ws-video/`), nicht neben den Originaldateien. Wird das Paket erneut geöffnet, nimmt WS.Video diese Projektdatei.
5. Prüfung: Beispielpaket aus der Formatbeschreibung als Testdaten im Repo; Unit-Tests für Einlesen und Abbildung; `ws-video --test-wsrec paket/` gibt Spuren und Objekte aus; Bildschirmfoto unter Xvfb. Abnahme mit echter Aufnahme aus R2 am 20.12.

Schätzung: 1 Tag, mit Freihand 1,5 Tage.

### Arbeitspaket V2 (für 0.10.0) – Whiteboard bearbeiten, neue Version statt Überschreiben (fällig 27.12.)
1. Whiteboard-Clips mit den vorhandenen Werkzeugen bearbeiten (verschieben, Größe, Farbe, Strich, Text, löschen, neu anlegen). Pfeil bekommt Griffe an Anfang und Ende.
2. Befehl „Whiteboard als neue Version speichern“: Spur „Whiteboard“ zurück in das Format `whiteboard.v1.jsonl` schreiben (normalisierte Koordinaten, ms-Zeitbasis, Objekt-IDs bleiben, neue Objekte bekommen neue IDs).
3. Ablage unter `edits/` mit nächster Versionsnummer, SHA-256 und Vorgänger im Manifest, genau wie in AUFZEICHNUNGSFORMAT.md beschrieben. Original bleibt unverändert; schon vorhandene Versionen werden nie überschrieben. Beim Öffnen lädt WS.Video die neueste Version und zeigt, auf welcher es steht.
4. Prüfung: Rundweg-Test (einlesen → unverändert schreiben → inhaltlich gleich), Test „Original unverändert, SHA-256 stimmt“, Test „zweimal speichern ergibt v2 und v3 mit richtigem Vorgänger“.

Schätzung: 1 Tag.

### Schnitt und Export: ab V1 nutzbar, V3/V4 runden ab (Januar 2027)
Weil das Paket ein normales Projekt wird, gehen Schneiden und Export schon ab V1: Das vorhandene Herausschneiden mit Lückenschluss verschiebt alle Spuren gemeinsam, also bleiben die Whiteboard-Markierungen an ihrer Stelle im Bild. Der Export brennt die Markierungen schon heute ein, weil sie Clips sind.
V3/V4 bleiben für das, was darüber hinausgeht: Markierungen, die über eine Schnittstelle reichen, sauber kürzen; nach dem Schnitt die neue Whiteboard-Version mit umgerechneter Zeit nach `edits/` schreiben; Export-Vorlage für Schulungsvideos.

### Arbeitspaket W – Whiteboard und Schritt-Anleitung direkt im WS.Video-Rekorder (Wunsch Andre, 17.12.)
Ziel: Schulungsvideos auch ohne WS Remote aufnehmen. Im Aufnahme-Fenster gibt es einen Haken „Whiteboard“. Ist er an, kann man während der Aufnahme auf den Bildschirm zeichnen (Pfeil, Rechteck, Ellipse, Text, Freihand, Radierer), per Tastenkürzel ein- und ausschalten.
- **Gleiches Format:** Die Markierungen landen als `whiteboard.v1.jsonl` (und Klicks als `events.jsonl`) in der Aufnahme, genau wie bei WS Remote. Damit gehen Öffnen, Korrigieren, Versionen und Schnitt aus V1/V2 ohne zusätzlichen Code. Eine Aufnahme von WS.Video und eine von WS Remote verhalten sich im Editor gleich.
- **Eigene Ebene:** Die Zeichenfläche ist ein durchsichtiges Fenster über dem Bildschirm, das selbst nicht mit aufgenommen wird (Hyprland-Fensterregel `noscreenshare`; bei Andre zu prüfen). So bleibt das Bildschirmvideo sauber und die Markierungen bleiben bearbeitbar.
- **Wiederverwendung:** Zeichnen und Werkzeuge der Anmerkungen (`annot.rs`) gibt es schon. Ist WS Remote ebenfalls Rust/GTK, kann der Zeichenteil aus R3 übernommen werden.
- **Haken „Schritt-Anleitung erstellen“:** Nach der Aufnahme erzeugt WS.Video daraus eine bebilderte Anleitung in Markdown, ohne KI, wie R4 bei WS Remote: je Klick bzw. je gesetztem Marker ein Schritt mit Standbild aus dem Video (Klickstelle und Whiteboard-Markierungen eingezeichnet), Zeitpunkt und dem Namen des aktiven Fensters (über Hyprland, wird bei der Aufnahme mitgeschrieben). Ablage `anleitung/anleitung.md` mit Bildern in `anleitung/bilder/`. Wird später eine Markierung korrigiert, entsteht eine neue Fassung der Anleitung, die alte bleibt. Ziel ist dasselbe Ergebnis wie bei WS Remote; kann R4 als Bibliothek genutzt werden, entfällt ein Teil der Arbeit.
- **KI-formulierte SOP:** nicht in Paket W. Sie folgt wie im Gesamtplan ab Februar 2027 (Transkript + Schritte → SOP-Entwurf) und wird dann in WS.Video als weitere Option an denselben Haken angehängt.
- **Schätzung:** 3,5 bis 4,5 Tage: Zeichenfenster und Werkzeuge 1,5, Aufzeichnen ins Format 0,5, Schritt-Anleitung 1 bis 1,5, Tests und Feinschliff 0,5 bis 1.
- **Einordnung:** nach dem 31.12., im Januar 2027 vor V3/V4, als WS.Video 0.11.0 (Schnitt/Export dann 0.12.0). Vorher passt es nicht in den Dezemberplan, und es setzt V1/V2 voraus.


### Arbeitspaket B – Bausteine im Whiteboard (Wunsch Andre, 17.12., 10:21 Uhr)
Ziel: Während Schulungen und Entwicklungsmeetings Inhalte live ins Video legen, die später jeder nachvollziehen kann. Vorlage: Andres Bausteinleiste (Bild `bausteine-vorlage.png` im Projektordner).
- **Bausteine als andockbare Karten auf der Zeichenebene:** Überschrift, Notiz, Bild, Video, To-do-Liste (abhakbar), Link, Datei, Farbmuster; dazu Planung (Konzept/Test, Projekt, Spalte, Board) und einfache Formen (Raute, Wolke, Gruppe) mit Verbindungslinien. Eine Karte kann Unterbausteine haben (z. B. „Aufgaben“, „Entscheidungen“).
- **Andres Entwurf (17.12., `bausteine-entwurf-projektkarte.png`):** Neben der senkrechten Leiste dockt eine Tafel „Projektkarte“ an (Griff, Schloss zum Festsetzen, Schließen). Sie zeigt Zeitpunkt im Video, eine Kennzeichnung (z. B. „Privat“), Überschrift, Unterzeile, Abschnitt „Aufgaben“ mit abhakbaren Punkten und „+ Aufgabe“, darunter die Bausteinknöpfe Überschrift, Notiz, To-do und „Neue Projektkarte“. Dazu ein Hinweis-Banner („Tipp zur …“) mit Glühbirne unten im Bild, nummerierte Marken mit blauem Rahmen und gebogene Pfeile. Der Kunde sieht Karten und Banner im Video. Annahme: „Privat“ heißt, die Karte bleibt beim Export ausgeblendet (nur für den Schnitt), alle anderen sind sichtbar.
- **Im Video:** Jede Karte und jede Änderung (Text, Haken gesetzt, verschoben) wird mit Zeit ins `whiteboard.v1.jsonl` geschrieben (neuer Typ `"card"`). Im Editor erscheinen sie als Spur, bearbeitbar wie die übrigen Markierungen.
- **Hinweise zum Herausschneiden:** Baustein „Hinweis für den Schnitt“ (z. B. „hier kürzen“, „Idee: Beispiel zeigen“). Er ist im Video unsichtbar, setzt aber eine Marke in der Zeitleiste; V3 bietet dann „Bereich bis zum nächsten Hinweis herausschneiden“.
- **Export für WS Productivity:** Board-Stand am Ende als `board.json` und `board.md` (Überschriften, Notizen, offene To-dos, Entscheidungen mit Zeitstempel im Video). Das genaue Importformat von WS Productivity fehlt noch.
- **Gemeinsam im Team über WS Remote:** WS.Video schreibt dasselbe Format; die gemeinsame Bearbeitung in Echtzeit gehört in WS Remote (anderes Repo, nicht in diesem Projekt). WS.Video kann dann jede Version öffnen.
- **Schätzung:** 5 bis 7 Tage (Karten und Leiste 2–3, Format und Editor 1,5, Schnitt-Hinweise 0,5–1, Export 1). **Einordnung:** nach Schnitt/Export, als WS.Video 0.13.0 (Februar 2027).


### Arbeitspaket D – schickere Markierungen nach Andres Vorlagen (17.12., 11:55 Uhr)
Vorlagen: `stil-vorlage-1-vision-board.png`, `-2-handschrift.png`, `-3-lupe.png` im Projektordner.
- **Gebogene Pfeile** mit spitzer Pfeilspitze (Bogen per Griff in der Mitte einstellbar), Linien leicht handgezeichnet.
- **Handgezeichnete Kreise/Ellipsen** (nicht ganz geschlossen, leichter Schwung) und Rahmen mit runden Ecken, auch blau.
- **Textmarker unter Text** (halbtransparentes Gelb), **Notizzettel** (gelb oder hellblau, Handschrift, kleines Symbol), **Sprechblase**.
- **Handschrift-Schrift** für Notizen (freie Schrift, z. B. „Caveat“, SIL OFL) neben Inter.
- **Lupe:** vergrößerter Ausschnitt im Kreis mit Haken-Abzeichen und Verbindungslinie zur Stelle.
- **Schrittnummern** 1–4 als gefüllte Kreise (Farbe je Person), **Hinweis-Banner** „Tipp zur …“ unten.
- **Mehrere Personen:** jede Markierung trägt `author` und Farbe; Zeiger mit Namensschild („André“, „Jana“). Kommt aus WS Remote mit, WS.Video zeigt und filtert danach (nur meine / alle).
- **Vision-Board-Tafel** wie Vorlage 1: Steuern/Zeichnen, Werkzeuge, Farbe, Strichstärke-Regler, SOP-Symbole, Schrittnummer, Sichtbar, „Schritt für SOP markieren“. Die senkrechte Leiste aus 0.11.0 bleibt als kompakte Form, die Tafel lässt sich ausklappen.
- **Einordnung:** nach 0.12.0 als 0.12.x/0.13.0 zusammen mit den Bausteinen (Paket B), weil Notizzettel und Karten dieselbe Darstellung nutzen.

## 5. Offene Fragen an Andre

1. Bitte `AUFZEICHNUNGSFORMAT.md` und `ws-video/ENTWICKLUNG.md` in den Projektordner hochladen (Pfad `ws-remote-video/…`). Ohne sie bleiben Feldnamen, Objektarten und Abnahmekriterien Annahmen.
2. Welche Whiteboard-Objekte gibt es (Pfeil, Rechteck, Ellipse, Text, Freihand, Marker/Nummer)? Freihand kostet einen halben Tag mehr.
3. Pausen: Ist das Bildschirmvideo an den Pausen schon geschnitten, oder läuft es durch?
4. Zwei Monitore (R3): Ein Video je Monitor oder ein Video über beide? Worauf beziehen sich die Koordinaten 0..1?
5. Darf WS.Video im Paket einen Unterordner `ws-video/` für seine Projektdatei anlegen, oder soll die Projektdatei außerhalb des Pakets liegen?
6. Darf PR #1 (0.9.1) zusammengeführt werden, damit V1 darauf aufbaut?
7. Auf welchem System läuft der Gesamttest am 31.12.?
8. Paket W: In welcher Sprache ist WS Remote geschrieben? Davon hängt ab, ob der Zeichenteil aus R3 übernommen werden kann.
9. Paket B: Welches Importformat hat WS Productivity (JSON, Markdown, Schnittstelle)?
