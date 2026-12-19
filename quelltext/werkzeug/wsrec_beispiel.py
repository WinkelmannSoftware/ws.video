#!/usr/bin/env python3
"""Beispielpaket im Format wsrec erzeugen (zum Testen von WS.Video ohne WS Remote).

Aufruf: python3 wsrec_beispiel.py ZIELORDNER [breite höhe]
Braucht gst-launch-1.0 mit videotestsrc, x264enc und matroskamux.
Feldnamen nach docs/wsrec-annahmen.md (Annahmen, bis AUFZEICHNUNGSFORMAT.md vorliegt).
"""
import json, os, subprocess, sys

ziel = sys.argv[1]
w, h = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (1280, 720)
os.makedirs(ziel, exist_ok=True)

# 12 s Aufnahme mit einer Pause von 4 s (Aufnahmezeit 0–6 s und 10–16 s): das Video ist 12 s lang
segmente = [{"start_ms": 0, "end_ms": 6000}, {"start_ms": 10000, "end_ms": 16000}]
manifest = {
    "format": "wsrec",
    "format_version": 1,
    "title": "Schulung Beispiel",
    "created": "2026-12-19T09:00:00Z",
    "producer": "wsrec_beispiel.py",
    "duration_ms": 12000,
    "segments": segmente,
    "monitors": [{"id": "DP-1", "x": 0, "y": 0, "width": w, "height": h, "scale": 1.0}],
    "files": {
        "screen": {"file": "screen.mkv", "monitor": "DP-1"},
        "events": "events.jsonl",
        "whiteboard": "whiteboard.v1.jsonl",
    },
    "whiteboard": {"version": 1, "file": "whiteboard.v1.jsonl"},
}
with open(os.path.join(ziel, "manifest.json"), "w") as f:
    json.dump(manifest, f, indent=2)

ereignisse = []
for i in range(0, 60):
    t = i * 250
    if 6000 < t < 10000:
        continue
    ereignisse.append({"t": t, "type": "move", "x": round(0.2 + 0.01 * i, 4), "y": round(0.3 + 0.005 * i, 4), "monitor": "DP-1"})
ereignisse += [
    {"t": 2000, "type": "click", "button": "left", "x": 0.28, "y": 0.34, "monitor": "DP-1"},
    {"t": 11500, "type": "click", "button": "left", "x": 0.66, "y": 0.52, "monitor": "DP-1"},
    {"t": 12000, "type": "marker", "label": "Einstellungen geöffnet"},
]
ereignisse.sort(key=lambda e: e["t"])
with open(os.path.join(ziel, "events.jsonl"), "w") as f:
    for e in ereignisse:
        f.write(json.dumps(e) + "\n")

wb = [
    {"t": 1000, "op": "add", "id": "p1", "type": "arrow", "monitor": "DP-1", "from": [0.10, 0.15], "to": [0.27, 0.32], "color": "#ff3d3d", "width": 0.008},
    {"t": 1500, "op": "add", "id": "r1", "type": "rect", "monitor": "DP-1", "rect": [0.24, 0.30, 0.10, 0.08], "color": "#ffd23d", "width": 0.005},
    {"t": 2500, "op": "add", "id": "m1", "type": "marker", "monitor": "DP-1", "pos": [0.36, 0.28], "label": "1", "color": "#00e676"},
    {"t": 3000, "op": "add", "id": "t1", "type": "text", "monitor": "DP-1", "rect": [0.40, 0.12, 0.40, 0.08], "text": "Hier auf Einstellungen klicken", "size": 0.04, "color": "#ffffff", "fill": "#000000aa"},
    {"t": 4000, "op": "add", "id": "f1", "type": "pen", "monitor": "DP-1", "points": [[0.55, 0.60], [0.58, 0.57], [0.62, 0.56], [0.67, 0.57], [0.70, 0.60], [0.68, 0.64], [0.62, 0.66], [0.56, 0.64], [0.55, 0.60]], "color": "#3db8ff", "width": 0.006},
    {"t": 3500, "op": "add", "id": "i1", "type": "icon", "monitor": "DP-1", "icon": "ws-warning", "pos": [0.86, 0.22], "size": 0.12},
    {"t": 5500, "op": "remove", "id": "t1"},
    {"t": 10500, "op": "update", "id": "p1", "from": [0.45, 0.80], "to": [0.64, 0.54]},
    {"t": 11000, "op": "add", "id": "s1", "type": "spotlight", "monitor": "DP-1", "pos": [0.66, 0.52], "radius": 0.1},
    {"t": 14000, "op": "clear", "monitor": "DP-1"},
]
with open(os.path.join(ziel, "whiteboard.v1.jsonl"), "w") as f:
    for l in wb:
        f.write(json.dumps(l) + "\n")

subprocess.run([
    "gst-launch-1.0", "-q", "videotestsrc", "num-buffers=360", "pattern=ball", "!",
    f"video/x-raw,width={w},height={h},framerate=30/1", "!", "videoconvert", "!",
    "x264enc", "speed-preset=ultrafast", "tune=zerolatency", "bitrate=600", "!", "h264parse", "!",
    "matroskamux", "!", "filesink", f"location={os.path.join(ziel, 'screen.mkv')}",
], check=True)
print(ziel)
