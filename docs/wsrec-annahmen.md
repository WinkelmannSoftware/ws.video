# wsrec – wie WS.Video das Format liest (Annahmen, Stand 17.12.2026)

Die verbindliche Beschreibung ist `AUFZEICHNUNGSFORMAT.md` aus dem Entwicklungsplan. Sie lag beim Bau von WS.Video 0.10.0 noch nicht vor. Diese Datei hält fest, was WS.Video bis dahin annimmt. Sobald die Beschreibung da ist, wird der Leser (`quelltext/src/wsrec.rs`) daran angepasst. Er ist absichtlich nachsichtig: Unbekannte Felder werden übergangen, unbekannte Objekte unverändert weitergegeben.

Ein Beispielpaket erzeugt `python3 quelltext/werkzeug/wsrec_beispiel.py ZIELORDNER`.

## Paket

Ein Ordner (gern mit Endung `.wsrec`) mit:

| Datei | Inhalt |
|---|---|
| `manifest.json` | Beschreibung, siehe unten |
| Bildschirmvideo | Name steht im Manifest, z. B. `screen.mkv` |
| Ton (optional) | Name im Manifest |
| `events.jsonl` | Zeigerweg, Klicks, Marker |
| `whiteboard.v1.jsonl` | Whiteboard-Objekte (Original, wird nie verändert) |
| `edits/` | neue Whiteboard-Versionen, von WS.Video angelegt |
| `ws-video/` | Projektdatei und abgeleitete Daten von WS.Video (Zeigerdaten, Symbolbilder) |

## manifest.json

```json
{
  "format": "wsrec",
  "format_version": 1,
  "title": "Schulung Beispiel",
  "duration_ms": 12000,
  "segments": [{"start_ms": 0, "end_ms": 6000}, {"start_ms": 10000, "end_ms": 16000}],
  "monitors": [{"id": "DP-1", "x": 0, "y": 0, "width": 1280, "height": 720, "scale": 1.0}],
  "files": {
    "screen": {"file": "screen.mkv", "monitor": "DP-1"},
    "audio": "audio.ogg",
    "events": "events.jsonl",
    "whiteboard": "whiteboard.v1.jsonl"
  },
  "whiteboard": {"version": 1, "file": "whiteboard.v1.jsonl"}
}
```

- `format` muss `wsrec` sein; `format_version` größer als 1 wird abgelehnt.
- Mehrere Bildschirme: `"screens": [{"file": …, "monitor": …}]`. WS.Video 0.10.0 zeigt den ersten; Objekte anderer Monitore bleiben beim Speichern erhalten.

## Zeit

Alle Zeiten `t` sind Millisekunden seit Aufnahmebeginn, **Pausen mitgezählt**. `segments` sind die aufgenommenen Abschnitte; das Video enthält nur diese, also ohne Pausen. Fehlt `segments`, gilt Aufnahmezeit = Videozeit. Ein Ereignis in einer Pause rückt an den Beginn des nächsten Abschnitts.

## events.jsonl

Eine Zeile je Ereignis, Koordinaten 0 bis 1 relativ zum Monitor:

```json
{"t": 2000, "type": "move", "x": 0.28, "y": 0.34, "monitor": "DP-1"}
{"t": 2000, "type": "click", "button": "left", "x": 0.28, "y": 0.34}
{"t": 12000, "type": "marker", "label": "Einstellungen geöffnet"}
```

`move` und `click` werden zur Zeigerspur von WS.Video (Zeiger, Glättung, Klick-Ringe). `marker` (auch `mark`, `note`) wird ab 0.12.0 zur Marke auf der Zeitleiste; mit `"cut": true` oder `"kind": "cut"` ist es ein Hinweis für den Schnitt (erscheint nicht als Kapitel). Andere Arten werden übergangen.

## whiteboard.v1.jsonl

Eine Zeile je Änderung. `op` ist `add`, `update` (nur die geänderten Felder), `remove` oder `clear` (optional mit `monitor`). Koordinaten 0 bis 1 relativ zum Monitor, Strichstärke `width` und Größen `size` als Anteil der Monitorhöhe, Farben als `#rrggbb` oder `#rrggbbaa`.

| `type` | Felder | in WS.Video |
|---|---|---|
| `arrow`, `line` | `from`, `to`, `color`, `width` | Pfeil bzw. Linie |
| `rect`, `ellipse` | `rect` [x, y, b, h], `color`, `fill`, `width`, `radius` | Form |
| `text` | `rect` oder `pos`, `text`, `size`, `color`, `fill` | Text |
| `pen` | `points` [[x, y], …], `color`, `width` | Freihand (neue Clip-Art) |
| `marker` | `pos` (Mitte), `label`, `color`, `size` | Text im Kreis |
| `icon` | `pos` (Mitte), `icon` (SOP-Symbol-ID wie `ws-warning`), `size` | Bild des Symbols |

Jede andere Art (z. B. `spotlight`) wird nicht dargestellt, aber unverändert in neue Versionen übernommen.

## Neue Versionen (edits/)

„Whiteboard-Version“ im Editor schreibt `edits/whiteboard.vN.jsonl` (N = höchste vorhandene Version + 1) und trägt sie in `edits/manifest.json` ein:

```json
{
  "format": "wsrec-edits",
  "whiteboard": [
    {"version": 2, "file": "edits/whiteboard.v2.jsonl", "sha256": "…", "parent": 1,
     "parent_sha256": "…", "created": "2026-12-19T10:15:00Z", "producer": "WS.Video 0.10.0"}
  ]
}
```

- Vorhandene Dateien werden nie überschrieben; `manifest.json` des Pakets bleibt unverändert. Soll die Version laut Formatbeschreibung im Haupt-Manifest stehen, wird das hier umgestellt.
- Die neue Datei enthält den vollständigen Stand (je Objekt `add`, bei Änderungen `update` mit allen Feldern, `remove`), nicht nur die Unterschiede. Objekt-IDs bleiben erhalten, neue Objekte bekommen `wv<Nummer>`.
- Wurde im Editor geschnitten, rechnet WS.Video die Zeiten über den Bildschirm-Clip zurück in Aufnahmezeit.
- Beim Öffnen eines Pakets ohne Projektdatei nimmt WS.Video die neueste Version.

### Schnitt und Marken in `edits/manifest.json` (ab 0.12.0)

Jeder Eintrag einer Whiteboard-Version kann zusätzlich enthalten:

- `keep_ms`: behaltene Abschnitte der Aufnahme in Aufnahmezeit, in Abspielreihenfolge, z. B. `[[0, 3000], [5000, 24000]]`. Fehlt das Feld, ist die Aufnahme ungeschnitten.
- `marks`: Marken in Aufnahmezeit, z. B. `[{"t": 14000, "label": "Dialog offen"}, {"t": 9000, "label": "Hier kürzen", "cut": true}]`.

### Stil und Personen (ab 0.13.0)

Zusätzliche, freiwillige Felder in `whiteboard.v1.jsonl`, die WS.Video liest und beim Speichern erhält:

- `curve` (Pfeil, Linie): Bogen als Anteil der Länge, -1 bis 1, 0 = gerade.
- `style: "hand"` (Pfeil, Rechteck, Ellipse): wie von Hand gezeichnet.
- `font: "hand"` (Text): Handschrift (Notizzettel).
- `author` (alle Objekte): wer die Markierung gesetzt hat. Ein Zeiger (`type: "pointer"`) mit `author` bekommt in WS.Video ein Namensschild.

### Projektkarte (ab 0.14.0)

`{"op":"add","id":"w8","type":"card","rect":[0.05,0.1,0.24,0.3],"size":0.02,"color":"#00c853","text":"@Schulung\n# Titel\nNotiz\n## Aufgaben\n[x] erledigt\n[ ] offen"}`

`text` im Kartenformat: `# Überschrift`, `@Kennzeichnung` (`@Privat` = nicht im fertigen Video), freie Zeile = Notiz, `## Abschnitt`, `[ ]`/`[x]` Aufgabe, `- Punkt`. Abhaken während der Aufnahme schreibt `update` mit neuem `text`. `size` ist die Grundschrift als Anteil der Monitorhöhe, `color` der Streifen oben.

Ab 0.15.0 zusätzlich: `Bild: pfad`, `Video: pfad`, `Datei: pfad` (Pfad relativ zum Ordner `ws-video/` des Pakets, sonst zum Paket selbst, oder absolut), `Link: Titel | https://…`, `Farben: #rrggbb #rrggbb …`, `-> Titel einer anderen Karte` (Verbindungslinie). Dieselben Einträge stehen in `.board.json` (Felder `images`, `videos`, `files`, `links`, `colors`, `connects`) und `.board.md`.
