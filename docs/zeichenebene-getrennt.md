# Zeichenebene getrennt vom Aufnahmebild

Stand 19.12.2026, WS.Video 0.22.2. Gilt auch für WS Remote, das WS.Video später übernimmt und das auch unter
Windows laufen soll.

## Grundsatz

Was während einer Aufnahme gezeichnet wird (Pfeile, Rahmen, Text, Projektkarten, Zeiger …), gehört **nie** ins
Bildschirmvideo. Die Zeichnungen werden als Objekte mit Zeit aufgezeichnet (`whiteboard.v1.jsonl`), liegen im
Editor als eigene Spuren mit einzeln bearbeitbaren Elementen und kommen erst beim Export ins fertige Video.

Damit der Vortragende trotzdem sieht, was er zeichnet, liegt die Zeichnung in einer eigenen, durchsichtigen
Ebene über dem Bildschirm. Diese Ebene muss das Betriebssystem beim Aufnehmen weglassen.

## Umsetzung je System

| System | Zeichenebene | Wie sie aus dem Video bleibt |
| --- | --- | --- |
| Linux, Hyprland ab 0.57 (Omarchy) | Layer-Shell-Fläche `ws-video-tafel-unsichtbar` (gtk4-layer-shell) | Ebenenregel `no_screen_share` zur Laufzeit (`hyprctl eval hl.layer_rule …`), Aufnahme als **Arbeitsbereich** statt Monitor. WS.Video fordert den Arbeitsbereich selbst bei xdg-desktop-portal-hyprland an (ab 1.5, Wiederherstellungsdaten Version 3 mit `workspace`), also ohne Auswahlfenster. Bei einer Monitor-Aufnahme würde Hyprland die Ebene nur schwarz übermalen. |
| Linux, Hyprland bis 0.56 | wie oben | Nur bei Fenster-Aufnahme möglich. Bei Monitor-Aufnahme ist die Zeichnung im Video; der Editor blendet die Whiteboard-Spur dann aus („schon im Video“). |
| Windows 10 ab 2004 / Windows 11 | randloses, durchsichtiges Fenster über dem Monitor (WS_EX_LAYERED, WS_EX_TOPMOST) | `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`: Windows.Graphics.Capture und Desktop Duplication liefern das Bild ohne dieses Fenster, der Vortragende sieht es weiter. Noch nicht gebaut. |
| macOS (nur zur Einordnung) | NSWindow über dem Bildschirm | `sharingType = .none`, ScreenCaptureKit lässt es weg. Nicht geplant. |

## Was gleich bleibt

- Das Datenformat (`whiteboard.v1.jsonl`, Koordinaten 0..1 je Monitor, Zeit in ms) ist unabhängig vom System.
- Die Aufnahmeart steht in der ersten Zeile: `{"op":"aufnahme","art":"arbeitsbereich"|"fenster"|"bildschirm", …}`.
  Bei `arbeitsbereich` und `fenster` ist die Zeichnung nicht im Video, bei `bildschirm` schon.
- Der Editor behandelt alle Systeme gleich: eine Spur je Abschnitt, jedes Element ein eigener Balken.

## Grenzen unter Hyprland

- Eine Arbeitsbereich-Aufnahme filmt genau diesen Arbeitsbereich. Wechselt man während der Aufnahme auf einen
  anderen, bleibt das Video beim aufgenommenen.
- Ältere Portale ohne Arbeitsbereiche: WS.Video fällt auf die gewählte Quelle zurück und schreibt den Grund ins
  Protokoll (`~/.local/state/ws-video/protokoll.log`).
