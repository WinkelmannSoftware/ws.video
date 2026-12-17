//! Aufzeichnungsformat `wsrec` (WS Remote, Schulungsmodus und später der eigene Rekorder).
//!
//! Ein Paket ist ein Ordner mit `manifest.json`, dem Bildschirmvideo, optional Ton, `events.jsonl` und
//! `whiteboard.v1.jsonl`. WS.Video bildet ein Paket auf sein normales Projekt ab: Das Video wird ein Clip, jedes
//! Whiteboard-Objekt ein Anmerkungs-Clip, die Klicks werden Zeigerdaten. Die Dateien des Pakets werden nie
//! verändert. Bearbeitungen des Whiteboards landen als neue Version unter `edits/`.
//!
//! Die Feldnamen folgen den Annahmen in `docs/wsrec-annahmen.md`, solange die verbindliche Formatbeschreibung
//! (AUFZEICHNUNGSFORMAT.md) noch nicht vorliegt. Der Leser ist bewusst nachsichtig: unbekannte Felder werden
//! übergangen, unbekannte Objektarten unverändert durchgereicht.
use crate::cursordata::{CursorData, Monitor};
use crate::model::{Clip, Kind, MediaItem, Project, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "manifest.json";
pub const EDITS_DIR: &str = "edits";
pub const EDITS_MANIFEST: &str = "manifest.json";
/// Unterordner des Pakets für die Projektdatei von WS.Video und abgeleitete Daten
pub const PROJECT_DIR: &str = "ws-video";
/// Name der Spuren mit dem Whiteboard
pub const WB_TRACK: &str = "Whiteboard";

// ---------------------------------------------------------------------------------------------
// Manifest

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Segment {
    #[serde(alias = "start")]
    pub start_ms: f64,
    #[serde(alias = "end")]
    pub end_ms: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct WsMonitor {
    #[serde(alias = "name")]
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Screen {
    pub file: String,
    pub monitor: String,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Manifest {
    pub format: String,
    #[serde(alias = "version")]
    pub format_version: u32,
    pub title: String,
    pub created: String,
    pub producer: String,
    pub duration_ms: f64,
    /// Aufgenommene Abschnitte (Pausen liegen dazwischen). Leer = ohne Pause.
    pub segments: Vec<Segment>,
    pub monitors: Vec<WsMonitor>,
    pub files: Map<String, Value>,
    pub screens: Vec<Screen>,
    pub whiteboard: Value,
}

impl Manifest {
    fn file(&self, key: &str) -> Option<String> {
        match self.files.get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) => o.get("file").and_then(|v| v.as_str()).map(|s| s.to_string()),
            _ => None,
        }
    }
    /// Bildschirmaufnahmen: `screens` oder `files.screen`
    pub fn screen_list(&self) -> Vec<Screen> {
        if !self.screens.is_empty() { return self.screens.clone(); }
        let monitor = self.files.get("screen").and_then(|v| v.get("monitor")).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        self.file("screen").map(|f| vec![Screen { file: f, monitor }]).unwrap_or_default()
    }
    pub fn audio_file(&self) -> Option<String> { self.file("audio") }
    pub fn events_file(&self) -> Option<String> { self.file("events") }
    pub fn whiteboard_file(&self) -> Option<String> {
        self.whiteboard.get("file").and_then(|v| v.as_str()).map(|s| s.to_string()).or_else(|| self.file("whiteboard"))
    }
    pub fn whiteboard_version(&self) -> u32 { self.whiteboard.get("version").and_then(|v| v.as_u64()).unwrap_or(1) as u32 }
}

/// Ordner eines Pakets zu einem Pfad (Ordner, `manifest.json` selbst oder eine Datei darin), falls es eins ist.
pub fn package_dir(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() { path.to_path_buf() } else if path.file_name().map(|n| n == MANIFEST).unwrap_or(false) { path.parent()?.to_path_buf() } else { return None };
    let s = std::fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    let fmt = v.get("format").and_then(|f| f.as_str()).unwrap_or_default();
    if fmt.eq_ignore_ascii_case("wsrec") { Some(std::fs::canonicalize(&dir).unwrap_or(dir)) } else { None }
}

// ---------------------------------------------------------------------------------------------
// Zeit: Millisekunden seit Aufnahmebeginn (mit Pausen) <-> Sekunden im Video (ohne Pausen)

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimeMap {
    pub segments: Vec<Segment>,
}

impl TimeMap {
    /// Zeitpunkt der Aufnahme -> Sekunde im Video. In einer Pause gilt der Beginn des nächsten Abschnitts.
    pub fn to_video(&self, ms: f64) -> f64 {
        if self.segments.is_empty() { return ms.max(0.0) / 1000.0; }
        let mut acc = 0.0;
        for s in &self.segments {
            if ms < s.start_ms { return acc / 1000.0; }
            if ms <= s.end_ms { return (acc + ms - s.start_ms) / 1000.0; }
            acc += s.end_ms - s.start_ms;
        }
        acc / 1000.0
    }
    /// Sekunde im Video -> Zeitpunkt der Aufnahme (ms)
    pub fn to_rec(&self, secs: f64) -> f64 {
        let ms = secs.max(0.0) * 1000.0;
        if self.segments.is_empty() { return ms; }
        let mut acc = 0.0;
        for s in &self.segments {
            let len = s.end_ms - s.start_ms;
            if ms <= acc + len + 1e-6 { return s.start_ms + (ms - acc); }
            acc += len;
        }
        self.segments.last().map(|s| s.end_ms + (ms - acc)).unwrap_or(ms)
    }
}

// ---------------------------------------------------------------------------------------------
// Verbindung Projekt <-> Paket (wird in der Projektdatei gespeichert)

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Link {
    /// Ordner des Pakets
    pub package: String,
    /// Whiteboard-Version, auf der das Projekt steht
    pub version: u32,
    /// Monitor, auf den sich die Koordinaten beziehen
    pub monitor: String,
    pub time: TimeMap,
    /// Bildschirmvideo (Pfad wie in den Clips): rechnet Projektzeit nach einem Schnitt in Aufnahmezeit zurück
    pub screen: String,
    /// Zeilen, die WS.Video nicht darstellt (andere Monitore, unbekannte Objektarten): unverändert weitergeben
    pub passthrough: Vec<Value>,
}

// ---------------------------------------------------------------------------------------------
// Whiteboard-Zeilen

fn num(v: &Value, k: &str) -> Option<f64> { v.get(k).and_then(|x| x.as_f64()) }
fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string()) }
fn pt(v: &Value, k: &str) -> Option<(f64, f64)> {
    let a = v.get(k)?.as_array()?;
    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
}
fn quad(v: &Value, k: &str) -> Option<[f64; 4]> {
    let a = v.get(k)?.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?])
}
fn op_of(v: &Value) -> String { s(v, "op").or_else(|| s(v, "action")).unwrap_or_default().to_lowercase() }
fn kind_of(v: &Value) -> String { s(v, "type").or_else(|| s(v, "kind")).unwrap_or_default().to_lowercase() }
fn id_of(v: &Value) -> String {
    match v.get("id") { Some(Value::String(x)) => x.clone(), Some(Value::Number(n)) => n.to_string(), _ => String::new() }
}

/// Objektarten, die WS.Video darstellen und bearbeiten kann
pub fn known_kind(k: &str) -> bool { matches!(k, "arrow" | "line" | "rect" | "rectangle" | "ellipse" | "circle" | "text" | "pen" | "freehand" | "stroke" | "marker" | "icon" | "symbol" | "pointer") }

/// Kennung eines Laserpunkts (Zeiger-Werkzeug) im Feld `wb_icon` des Clips
pub const POINTER: &str = "@zeiger";
/// Namensschild, das einem Zeiger folgt (wird aus `author` erzeugt und nicht als eigenes Objekt gespeichert)
pub const NAME_TAG: &str = "@name";

pub fn read_jsonl(path: &Path) -> anyhow::Result<Vec<Value>> {
    let s = std::fs::read_to_string(path)?;
    let mut out = Vec::new();
    for (i, l) in s.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() { continue; }
        match serde_json::from_str::<Value>(l) {
            Ok(v) => out.push(v),
            Err(e) => anyhow::bail!("{}: Zeile {} ist kein gültiges JSON ({e})", path.display(), i + 1),
        }
    }
    Ok(out)
}

/// Zustand eines Objekts zu einem Zeitpunkt (alle Felder der letzten add/update-Zeilen zusammengeführt)
fn merge(state: &mut Map<String, Value>, line: &Value) {
    if let Some(o) = line.as_object() {
        for (k, v) in o {
            if matches!(k.as_str(), "t" | "op" | "action") { continue; }
            state.insert(k.clone(), v.clone());
        }
    }
}

/// Ein Zustand eines Objekts über eine Zeitspanne (ms der Aufnahme)
#[derive(Clone, Debug)]
pub struct Span {
    pub id: String,
    pub from: f64,
    pub to: f64,
    pub state: Value,
}

/// Whiteboard-Zeilen in Zeitspannen je Objekt zerlegen. `end_ms` = Ende der Aufnahme.
/// Liefert außerdem die Zeilen, die nicht dargestellt werden (anderer Monitor, unbekannte Art).
pub fn spans(lines: &[Value], monitor: &str, end_ms: f64) -> (Vec<Span>, Vec<Value>) {
    let mut lines: Vec<&Value> = lines.iter().collect();
    lines.sort_by(|a, b| num(a, "t").unwrap_or(0.0).partial_cmp(&num(b, "t").unwrap_or(0.0)).unwrap());
    let mut open: Vec<(String, f64, Map<String, Value>)> = Vec::new();
    let mut out = Vec::new();
    let mut pass = Vec::new();
    let mut foreign: std::collections::HashSet<String> = Default::default();
    let close = |open: &mut Vec<(String, f64, Map<String, Value>)>, out: &mut Vec<Span>, idx: usize, t: f64| {
        let (id, from, st) = open.remove(idx);
        if t > from { out.push(Span { id, from, to: t, state: Value::Object(st) }); }
    };
    for l in lines {
        let t = num(l, "t").unwrap_or(0.0);
        let op = op_of(l);
        let id = id_of(l);
        if op == "clear" {
            let m = s(l, "monitor").unwrap_or_default();
            if !m.is_empty() && !monitor.is_empty() && m != monitor { pass.push(l.clone()); continue; }
            while !open.is_empty() { close(&mut open, &mut out, 0, t); }
            if !m.is_empty() || monitor.is_empty() { continue; }
            // „clear“ ohne Monitor gilt für alle: auch für die durchgereichten Objekte
            pass.push(l.clone());
            continue;
        }
        if foreign.contains(&id) { pass.push(l.clone()); continue; }
        match op.as_str() {
            "add" | "create" => {
                let m = s(l, "monitor").unwrap_or_default();
                let k = kind_of(l);
                if (!m.is_empty() && !monitor.is_empty() && m != monitor) || !known_kind(&k) || id.is_empty() {
                    foreign.insert(id);
                    pass.push(l.clone());
                    continue;
                }
                if let Some(i) = open.iter().position(|o| o.0 == id) { close(&mut open, &mut out, i, t); }
                let mut st = Map::new();
                merge(&mut st, l);
                open.push((id, t, st));
            }
            "update" | "change" | "modify" => {
                if let Some(i) = open.iter().position(|o| o.0 == id) {
                    let mut st = open[i].2.clone();
                    close(&mut open, &mut out, i, t);
                    merge(&mut st, l);
                    open.push((id, t, st));
                }
            }
            "remove" | "delete" => {
                if let Some(i) = open.iter().position(|o| o.0 == id) { close(&mut open, &mut out, i, t); }
            }
            _ => pass.push(l.clone()),
        }
    }
    while !open.is_empty() { let t = end_ms.max(open[0].1 + 1.0); close(&mut open, &mut out, 0, t); }
    (out, pass)
}

/// Strichstärke: Anteil der Monitorhöhe
fn width_px(st: &Value, h: f64) -> f64 { (num(st, "width").unwrap_or(0.004) * h).max(2.0).round() }

/// Ein Whiteboard-Zustand als Clip (Rechteck in Projektpixeln). Zeit wird vom Aufrufer gesetzt.
/// `sym_dir` = Ordner, in den die Bilder der SOP-Symbole gelegt werden.
pub fn clip_from_state(st: &Value, w: f64, h: f64, sym_dir: &Path) -> Option<Clip> {
    let k = kind_of(st);
    let color = s(st, "color").unwrap_or_else(|| "#ff3d3d".into());
    let mut c = Clip { wb_id: id_of(st), radius: 0.0, ..Default::default() };
    match k.as_str() {
        "arrow" | "line" => {
            let (a, b) = (pt(st, "from")?, pt(st, "to")?);
            let (ax, ay, bx, by) = (a.0 * w, a.1 * h, b.0 * w, b.1 * h);
            c.kind = Kind::Arrow;
            c.name = if k == "line" { "Whiteboard: Linie".into() } else { "Whiteboard: Pfeil".into() };
            c.x = ax.min(bx);
            c.y = ay.min(by);
            c.w = (bx - ax).abs().max(1.0);
            c.h = (by - ay).abs().max(1.0);
            c.arrow_dir = match (bx >= ax, by >= ay) { (true, true) => 0, (true, false) => 1, (false, false) => 2, (false, true) => 3 };
            c.arrow_head = k == "arrow" && st.get("head").and_then(|v| v.as_bool()).unwrap_or(true);
            c.fill = color;
            c.stroke_w = width_px(st, h);
            c.curve = num(st, "curve").unwrap_or(0.0).clamp(-1.0, 1.0);
            c.hand = s(st, "style").as_deref() == Some("hand");
        }
        "rect" | "rectangle" | "ellipse" | "circle" => {
            let r = quad(st, "rect")?;
            c.kind = Kind::Shape;
            let radius = num(st, "radius").unwrap_or(0.0);
            c.shape = if k == "ellipse" || k == "circle" { Shape::Ellipse } else if radius > 0.0 { Shape::Rounded } else { Shape::Rect };
            c.radius = radius;
            c.name = if c.shape == Shape::Ellipse { "Whiteboard: Ellipse".into() } else { "Whiteboard: Rahmen".into() };
            c.x = r[0] * w;
            c.y = r[1] * h;
            c.w = (r[2] * w).max(1.0);
            c.h = (r[3] * h).max(1.0);
            c.stroke = color;
            c.fill = s(st, "fill").unwrap_or_else(|| "#00000000".into());
            c.stroke_w = width_px(st, h);
            c.hand = s(st, "style").as_deref() == Some("hand");
        }
        "card" => {
            // Projektkarte (Baustein): Inhalt im Kartenformat, Rechteck, Grundschrift als Anteil der Höhe
            let r = quad(st, "rect").or_else(|| pt(st, "pos").map(|p| [p.0, p.1, 0.24, 0.3]))?;
            c.kind = Kind::Text;
            c.wb_card = true;
            c.text = s(st, "text").unwrap_or_default();
            let title = crate::annot::card_parse(&c.text).title;
            c.name = if title.is_empty() { "Projektkarte".into() } else { format!("Projektkarte: {title}") };
            c.font_size = (num(st, "size").unwrap_or(0.02) * h).max(8.0).round();
            c.stroke = s(st, "color").unwrap_or_else(|| "#00c853".into());
            c.fill = "#00000000".into();
            c.shape = Shape::Rounded;
            c.shadow = true;
            c.x = r[0] * w;
            c.y = r[1] * h;
            c.w = (r[2] * w).max(120.0);
            c.h = (r[3] * h).max(40.0);
            crate::annot::fit_text_height(&mut c);
        }
        "text" => {
            c.kind = Kind::Text;
            c.name = "Whiteboard: Text".into();
            c.text = s(st, "text").unwrap_or_default();
            if s(st, "font").as_deref() == Some("hand") { c.font = crate::fonts::HAND.into(); c.name = "Whiteboard: Notiz".into(); }
            c.font_size = (num(st, "size").unwrap_or(0.03) * h).max(8.0).round();
            c.color = color;
            c.fill = s(st, "fill").unwrap_or_else(|| "#00000000".into());
            c.shape = Shape::Rounded;
            c.radius = 0.2;
            c.align = 0;
            if let Some(r) = quad(st, "rect") {
                c.x = r[0] * w;
                c.y = r[1] * h;
                c.w = (r[2] * w).max(10.0);
                c.h = (r[3] * h).max(10.0);
            } else {
                let p = pt(st, "pos").unwrap_or((0.1, 0.1));
                c.x = p.0 * w;
                c.y = p.1 * h;
                c.w = (w * 0.3).round();
                c.h = (c.font_size * 1.6).round();
            }
        }
        "pen" | "freehand" | "stroke" => {
            let pts: Vec<(f64, f64)> = st.get("points")?.as_array()?.iter().filter_map(|p| Some((p.get(0)?.as_f64()? * w, p.get(1)?.as_f64()? * h))).collect();
            if pts.is_empty() { return None; }
            c.kind = Kind::Stroke;
            c.name = "Whiteboard: Freihand".into();
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in &pts { x0 = x0.min(p.0); y0 = y0.min(p.1); x1 = x1.max(p.0); y1 = y1.max(p.1); }
            c.x = x0;
            c.y = y0;
            c.w = (x1 - x0).max(1.0);
            c.h = (y1 - y0).max(1.0);
            c.points = pts.iter().map(|p| [round5((p.0 - x0) / c.w), round5((p.1 - y0) / c.h)]).collect();
            c.stroke = color;
            c.stroke_w = width_px(st, h);
        }
        "marker" => {
            // Nummer oder kurzer Text in einem Kreis (Schritt-Marke)
            let p = pt(st, "pos")?;
            let d = (num(st, "size").unwrap_or(0.045) * h).max(16.0).round();
            c.kind = Kind::Text;
            c.name = "Whiteboard: Marke".into();
            c.text = s(st, "label").or_else(|| s(st, "text")).unwrap_or_default();
            c.shape = Shape::Ellipse;
            c.fill = color;
            c.color = s(st, "text_color").unwrap_or_else(|| "#ffffff".into());
            c.font_size = (d * 0.55).round();
            c.x = p.0 * w - d / 2.0;
            c.y = p.1 * h - d / 2.0;
            c.w = d;
            c.h = d;
            c.wb_marker = true;
        }
        "pointer" => {
            // Laserpunkt: kleiner leuchtender Kreis; seine Bewegung wird beim Einlesen zu Animationen
            let p = pt(st, "pos")?;
            let d = (num(st, "size").unwrap_or(0.012) * h * 2.2).max(10.0);
            c.kind = Kind::Shape;
            c.shape = Shape::Ellipse;
            c.name = "Whiteboard: Zeiger".into();
            let k = crate::model::parse_color(&color);
            c.fill = crate::model::color_hex(k.0, k.1, k.2, 0.85);
            c.stroke = "#ffffffcc".into();
            c.stroke_w = (d * 0.08).max(1.5);
            c.x = p.0 * w - d / 2.0;
            c.y = p.1 * h - d / 2.0;
            c.w = d;
            c.h = d;
            c.wb_icon = POINTER.into();
        }
        "icon" | "symbol" => {
            // SOP-Symbol: Mittelpunkt und Größe (Anteil der Monitorhöhe)
            let id = s(st, "icon")?;
            let f = crate::sop::file_in(sym_dir, &id)?;
            let p = pt(st, "pos")?;
            let d = (num(st, "size").unwrap_or(0.07) * h).max(16.0);
            c.kind = Kind::Image;
            c.name = format!("Symbol: {}", crate::sop::label(&id).unwrap_or(&id));
            c.path = f.to_string_lossy().to_string();
            c.has_video = true;
            c.src_w = crate::sop::SIZE;
            c.src_h = crate::sop::SIZE;
            c.x = p.0 * w - d / 2.0;
            c.y = p.1 * h - d / 2.0;
            c.w = d;
            c.h = d;
            c.wb_icon = id;
        }
        _ => return None,
    }
    c.shadow = false;
    c.bold = true;
    if let Some(a) = s(st, "author").filter(|a| !a.trim().is_empty()) {
        c.name = format!("{} ({a})", c.name);
        c.wb_author = a;
    }
    Some(c)
}

fn round5(v: f64) -> f64 { (v * 100000.0).round() / 100000.0 }
fn n5(v: f64) -> Value { json!(round5(v)) }

/// Clip -> Felder einer add/update-Zeile (normalisierte Koordinaten)
pub fn state_from_clip(c: &Clip, w: f64, h: f64, monitor: &str) -> Option<Map<String, Value>> {
    let mut m = Map::new();
    let (x, y, cw, ch) = (c.x / w, c.y / h, c.w / w, c.h / h);
    let width = n5(c.stroke_w / h);
    match c.kind {
        Kind::Arrow => {
            let (a, b) = match c.arrow_dir { 1 => ((x, y + ch), (x + cw, y)), 2 => ((x + cw, y + ch), (x, y)), 3 => ((x + cw, y), (x, y + ch)), _ => ((x, y), (x + cw, y + ch)) };
            m.insert("type".into(), json!(if c.arrow_head { "arrow" } else { "line" }));
            m.insert("from".into(), json!([round5(a.0), round5(a.1)]));
            m.insert("to".into(), json!([round5(b.0), round5(b.1)]));
            m.insert("color".into(), json!(c.fill));
            m.insert("width".into(), width);
            if c.curve != 0.0 { m.insert("curve".into(), json!(round5(c.curve))); }
            if c.hand { m.insert("style".into(), json!("hand")); }
        }
        Kind::Shape if c.wb_icon == POINTER => {
            m.insert("type".into(), json!("pointer"));
            m.insert("pos".into(), json!([round5(x + cw / 2.0), round5(y + ch / 2.0)]));
            m.insert("color".into(), json!(c.fill.get(..7).unwrap_or("#ff3d3d")));
        }
        Kind::Shape => {
            m.insert("type".into(), json!(if c.shape == Shape::Ellipse { "ellipse" } else { "rect" }));
            m.insert("rect".into(), json!([round5(x), round5(y), round5(cw), round5(ch)]));
            m.insert("color".into(), json!(c.stroke));
            if crate::model::parse_color(&c.fill).3 > 0.0 { m.insert("fill".into(), json!(c.fill)); }
            if c.shape == Shape::Rounded { m.insert("radius".into(), json!(round5(c.radius))); }
            m.insert("width".into(), width);
            if c.hand { m.insert("style".into(), json!("hand")); }
        }
        Kind::Text if c.wb_card => {
            m.insert("type".into(), json!("card"));
            m.insert("rect".into(), json!([round5(x), round5(y), round5(cw), round5(ch)]));
            m.insert("text".into(), json!(c.text));
            m.insert("size".into(), n5(c.font_size / h));
            m.insert("color".into(), json!(c.stroke));
        }
        Kind::Text if c.wb_marker => {
            m.insert("type".into(), json!("marker"));
            m.insert("pos".into(), json!([round5(x + cw / 2.0), round5(y + ch / 2.0)]));
            m.insert("label".into(), json!(c.text));
            m.insert("color".into(), json!(c.fill));
            m.insert("size".into(), n5(c.h / h));
        }
        Kind::Text => {
            m.insert("type".into(), json!("text"));
            m.insert("rect".into(), json!([round5(x), round5(y), round5(cw), round5(ch)]));
            m.insert("text".into(), json!(c.text));
            m.insert("size".into(), n5(c.font_size / h));
            m.insert("color".into(), json!(c.color));
            if crate::model::parse_color(&c.fill).3 > 0.0 { m.insert("fill".into(), json!(c.fill)); }
            if c.font.starts_with(crate::fonts::HAND) { m.insert("font".into(), json!("hand")); }
        }
        Kind::Image if !c.wb_icon.is_empty() => {
            m.insert("type".into(), json!("icon"));
            m.insert("icon".into(), json!(c.wb_icon));
            m.insert("pos".into(), json!([round5(x + cw / 2.0), round5(y + ch / 2.0)]));
            m.insert("size".into(), n5(c.h / h));
        }
        Kind::Stroke => {
            let pts: Vec<Value> = c.points.iter().map(|p| json!([round5(x + p[0] * cw), round5(y + p[1] * ch)])).collect();
            m.insert("type".into(), json!("pen"));
            m.insert("points".into(), Value::Array(pts));
            m.insert("color".into(), json!(c.stroke));
            m.insert("width".into(), width);
        }
        _ => return None,
    }
    if !monitor.is_empty() { m.insert("monitor".into(), json!(monitor)); }
    if !c.wb_author.is_empty() { m.insert("author".into(), json!(c.wb_author)); }
    Some(m)
}

// ---------------------------------------------------------------------------------------------
// Ereignisse -> Zeigerdaten

fn button(v: &Value) -> f64 {
    match v.get("button") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(b)) => match b.to_lowercase().as_str() { "right" | "rechts" => 1.0, "middle" | "mitte" => 2.0, _ => 0.0 },
        _ => 0.0,
    }
}

/// `events.jsonl` in das Zeigerformat von WS.Video umrechnen (Zeit in Sekunden des Videos, Pixel des Videos).
pub fn cursor_from_events(events: &[Value], tm: &TimeMap, monitor: &str, w: u32, h: u32) -> CursorData {
    let mut cd = CursorData {
        version: 1,
        monitors: vec![Monitor { name: monitor.to_string(), x: 0.0, y: 0.0, w: w as f64, h: h as f64, pw: w, ph: h, scale: 1.0 }],
        monitor: 0,
        stream_w: w,
        stream_h: h,
        ..Default::default()
    };
    let (fw, fh) = (w as f64, h as f64);
    for e in events {
        let m = s(e, "monitor").unwrap_or_default();
        if !m.is_empty() && !monitor.is_empty() && m != monitor { continue; }
        let (Some(t), Some(x), Some(y)) = (num(e, "t"), num(e, "x"), num(e, "y")) else { continue };
        let vt = tm.to_video(t);
        match kind_of(e).as_str() {
            "move" | "pointer" | "mouse" => cd.samples.push([vt, x * fw, y * fh]),
            "click" | "down" | "mousedown" => {
                cd.samples.push([vt, x * fw, y * fh]);
                cd.clicks.push([vt, button(e), x * fw, y * fh]);
            }
            _ => {}
        }
    }
    cd.samples.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    cd.clicks.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    cd
}

/// Ereignisse der Art `marker` (bzw. `mark`, `note`) als Marken. `cut: true` oder `kind: "cut"` = Hinweis für den Schnitt.
pub fn marks_from_events(events: &[Value], tm: &TimeMap, shift: f64) -> Vec<crate::model::Mark> {
    let mut v = Vec::new();
    for e in events {
        if !matches!(kind_of(e).as_str(), "marker" | "mark" | "note") { continue; }
        let Some(t) = num(e, "t") else { continue };
        let label = s(e, "label").or_else(|| s(e, "text")).unwrap_or_default();
        let cut = e.get("cut").and_then(|x| x.as_bool()).unwrap_or(false) || s(e, "kind").as_deref() == Some("cut");
        v.push(crate::model::Mark { t: crate::ops::snap_frame(tm.to_video(t) + shift, 1000), label: if label.is_empty() { "Marke".into() } else { label }, cut });
    }
    v.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
    v
}

/// Behaltene Abschnitte der Aufnahme (ms Aufnahmezeit) in der Reihenfolge des Projekts.
/// Leer, wenn das Bildschirmvideo am Stück und vollständig verwendet wird.
pub fn kept_ranges(p: &Project, link: &Link) -> Vec<[f64; 2]> {
    let mut screens: Vec<&Clip> = p.clips.iter().filter(|c| c.kind == Kind::Video && !link.screen.is_empty() && c.path == link.screen).collect();
    screens.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    let whole = screens.len() == 1 && screens[0].inpoint < 0.01 && (screens[0].media_duration <= 0.0 || screens[0].duration >= screens[0].media_duration - 0.05);
    if screens.is_empty() || whole { return Vec::new(); }
    let mut v: Vec<[f64; 2]> = Vec::new();
    for c in screens {
        let a = link.time.to_rec(c.inpoint).round();
        let b = link.time.to_rec(c.inpoint + c.duration).round();
        if let Some(last) = v.last_mut() { if (last[1] - a).abs() <= 1.0 { last[1] = b; continue; } }
        v.push([a, b]);
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Versionen unter edits/

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct EditVersion {
    pub version: u32,
    pub file: String,
    pub sha256: String,
    pub parent: u32,
    pub parent_sha256: String,
    pub created: String,
    pub producer: String,
    /// Schnitt dieser Version: behaltene Abschnitte der Aufnahme in ms (Aufnahmezeit), in Abspielreihenfolge.
    /// Leer = ungeschnitten.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep_ms: Vec<[f64; 2]>,
    /// Marken (Kapitel, Schnitt-Hinweise) in Aufnahmezeit
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct EditsManifest {
    pub format: String,
    pub whiteboard: Vec<EditVersion>,
}

pub fn read_edits(pkg: &Path) -> EditsManifest {
    std::fs::read_to_string(pkg.join(EDITS_DIR).join(EDITS_MANIFEST)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    use sha2::Digest;
    let data = std::fs::read(path)?;
    Ok(format!("{:x}", sha2::Sha256::digest(&data)))
}

/// Datei einer Whiteboard-Version (1 = Original aus dem Manifest)
pub fn version_file(pkg: &Path, m: &Manifest, version: u32) -> Option<PathBuf> {
    if version <= m.whiteboard_version() { return m.whiteboard_file().map(|f| pkg.join(f)); }
    read_edits(pkg).whiteboard.iter().find(|e| e.version == version).map(|e| pkg.join(&e.file))
}

/// Neueste vorhandene Whiteboard-Version
pub fn latest_version(pkg: &Path, m: &Manifest) -> u32 {
    read_edits(pkg).whiteboard.iter().map(|e| e.version).fold(m.whiteboard_version(), u32::max)
}

/// Uhrzeit als ISO 8601 (UTC) ohne zusätzliche Bibliothek
pub fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Tage seit 1970 -> Datum (Howard Hinnant, civil_from_days)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if mo <= 2 { 1 } else { 0 };
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

// ---------------------------------------------------------------------------------------------
// Paket -> Projekt

pub struct Package {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Package {
    pub fn open(dir: &Path) -> anyhow::Result<Package> {
        let p = dir.join(MANIFEST);
        let s = std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{} fehlt oder ist nicht lesbar ({e})", p.display()))?;
        let manifest: Manifest = serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{} ist kein gültiges Manifest ({e})", p.display()))?;
        if !manifest.format.eq_ignore_ascii_case("wsrec") { anyhow::bail!("{} beschreibt kein wsrec-Paket", p.display()); }
        if manifest.format_version > 1 { anyhow::bail!("Das Paket hat die Formatversion {}. Diese Version von WS.Video kennt nur Version 1.", manifest.format_version); }
        Ok(Package { dir: dir.to_path_buf(), manifest })
    }
    pub fn path(&self, rel: &str) -> PathBuf { self.dir.join(rel) }
    pub fn name(&self) -> String {
        if !self.manifest.title.is_empty() { return self.manifest.title.clone(); }
        self.dir.file_name().map(|n| n.to_string_lossy().trim_end_matches(".wsrec").to_string()).unwrap_or_else(|| "Aufnahme".into())
    }
    pub fn time_map(&self) -> TimeMap { TimeMap { segments: self.manifest.segments.clone() } }
    /// Ende der Aufnahme in ms der Aufnahmezeit
    pub fn end_ms(&self, video_secs: f64) -> f64 {
        if let Some(s) = self.manifest.segments.last() { return s.end_ms; }
        if self.manifest.duration_ms > 0.0 { return self.manifest.duration_ms; }
        self.time_map().to_rec(video_secs)
    }
    pub fn project_file(&self) -> PathBuf { self.dir.join(PROJECT_DIR).join(format!("{}.{}", self.name(), crate::model::FILE_EXT)) }
}

/// Projekt aus einem Paket bauen. `screen`/`audio` sind die schon untersuchten Mediendateien
/// (getrennt, damit die Abbildung ohne GStreamer prüfbar ist). `cursor_file` = Ablage der Zeigerdaten.
pub fn build_project(pkg: &Package, screen: Option<MediaItem>, audio: Option<MediaItem>, version: u32, fps: u32, cursor_file: Option<&Path>) -> anyhow::Result<Project> {
    let m = &pkg.manifest;
    let mut p = Project { tracks: vec![], next_id: 1, fps, ..Default::default() };
    let monitor = m.screen_list().first().map(|s| s.monitor.clone()).filter(|s| !s.is_empty()).or_else(|| m.monitors.first().map(|x| x.id.clone())).unwrap_or_default();
    let (vw, vh, vdur) = match &screen {
        Some(s) => (s.width.max(2), s.height.max(2), s.duration),
        None => {
            let mo = m.monitors.first();
            (mo.map(|x| x.width as u32).unwrap_or(1920).max(2), mo.map(|x| x.height as u32).unwrap_or(1080).max(2), m.duration_ms / 1000.0)
        }
    };
    p.width = (vw / 2 * 2).max(320);
    p.height = (vh / 2 * 2).max(240);
    let tm = pkg.time_map();
    let end_ms = pkg.end_ms(vdur);
    let video_end = tm.to_video(end_ms).max(vdur);

    if let Some(mut a) = audio {
        a.name = "Ton".into();
        let t = p.add_track("Ton");
        crate::ops::add_media(&mut p, a.clone());
        crate::ops::clip_from_media(&mut p, &a, 0.0, Some(t));
    }
    let mut screen_path = String::new();
    if let Some(mut sc) = screen {
        sc.name = "Bildschirm".into();
        // Klicks und Zeigerweg aus events.jsonl
        if let (Some(ev), Some(cf)) = (m.events_file(), cursor_file) {
            let evp = pkg.path(&ev);
            if evp.exists() {
                let events = read_jsonl(&evp)?;
                let cd = cursor_from_events(&events, &tm, &monitor, sc.width, sc.height);
                if !cd.samples.is_empty() {
                    if let Some(d) = cf.parent() { std::fs::create_dir_all(d)?; }
                    cd.save(&cf.to_string_lossy())?;
                    sc.cursor = cf.to_string_lossy().to_string();
                }
            }
        }
        screen_path = sc.path.clone();
        let t = p.add_track("Bildschirm");
        crate::ops::add_media(&mut p, sc.clone());
        let id = crate::ops::clip_from_media(&mut p, &sc, 0.0, Some(t));
        let (pw, ph) = (p.width as f64, p.height as f64);
        if let Some(c) = p.clip_mut(id) {
            // Das Bild füllt die Arbeitsfläche (gerade Größe kann ein Pixel abweichen)
            c.x = 0.0;
            c.y = 0.0;
            c.w = pw;
            c.h = ph;
            if let Some(k) = c.cursor.as_mut() { k.monitor = 0; k.clicks = true; }
        }
    }

    // Whiteboard
    let mut passthrough = Vec::new();
    if let Some(f) = version_file(&pkg.dir, m, version) {
        if f.exists() {
            let lines = read_jsonl(&f)?;
            passthrough = add_whiteboard(&mut p, &lines, &tm, &monitor, end_ms, video_end, 0.0, &pkg.dir.join(PROJECT_DIR).join("symbole"));
        }
    }
    // Marker aus events.jsonl werden Marken auf der Zeitleiste
    if let Some(ev) = m.events_file() {
        let evp = pkg.path(&ev);
        if evp.exists() { p.marks = marks_from_events(&read_jsonl(&evp)?, &tm, 0.0); }
    }
    while p.tracks.len() < 2 {
        let n = p.tracks.len() + 1;
        p.add_track(&format!("Spur {n}"));
    }
    p.wsrec = Some(Link { package: pkg.dir.to_string_lossy().to_string(), version, monitor, time: tm, screen: screen_path, passthrough });
    Ok(p)
}

/// Whiteboard-Zeilen als Clips auf eigene Spuren „Whiteboard …“ legen. `shift` verschiebt alles auf der
/// Zeitleiste (Sekunden), `video_end` begrenzt die Dauer. Liefert die nicht dargestellten Zeilen.
pub fn add_whiteboard(p: &mut Project, lines: &[Value], tm: &TimeMap, monitor: &str, end_ms: f64, video_end: f64, shift: f64, sym_dir: &Path) -> Vec<Value> {
    let fps = p.fps.max(1);
    let (sp, pass) = spans(lines, monitor, end_ms);
    let (w, h) = (p.width as f64, p.height as f64);
    let mut wb_tracks: Vec<u64> = Vec::new();
    let mut sp = sp;
    sp.sort_by(|a, b| a.from.partial_cmp(&b.from).unwrap());
    // Laserpunkt: alle Zustände eines Zeigers werden ein Clip, die Bewegung Animationen ohne Übergang
    let mut ptr_clip: std::collections::HashMap<String, u64> = Default::default();
    for s in sp {
        if s.state.get("type").and_then(|t| t.as_str()) == Some("pointer") {
            if let Some(&cid) = ptr_clip.get(&s.id) {
                let from = tm.to_video(s.from) + shift;
                let to = crate::ops::snap_frame(tm.to_video(s.to).min(video_end) + shift, fps);
                if let (Some(n), Some(c)) = (clip_from_state(&s.state, w, h, sym_dir), p.clip_mut(cid)) {
                    c.anims.push(crate::model::Anim { t: from - c.start, dur: 0.04, x: n.x, y: n.y, w: n.w, h: n.h });
                    if to > c.end() { c.duration = to - c.start; }
                }
                continue;
            }
        }
        let Some(mut c) = clip_from_state(&s.state, w, h, sym_dir) else { continue };
        let from = tm.to_video(s.from);
        let start = crate::ops::snap_frame(from + shift, fps);
        let end = crate::ops::snap_frame(tm.to_video(s.to).min(video_end.max(from + 0.1)) + shift, fps);
        let dur = (end - start).max(1.0 / fps as f64);
        c.start = start;
        c.duration = dur;
        c.id = p.new_id();
        // erste Whiteboard-Spur ohne Überschneidung, sonst eine neue darüber
        let free = |p: &Project, tid: u64| !p.clips.iter().any(|o| o.track == tid && o.start < start + dur - 1e-6 && o.end() > start + 1e-6);
        let track = match wb_tracks.iter().copied().find(|t| free(p, *t)) {
            Some(t) => t,
            None => {
                let n = wb_tracks.len() + 1;
                let t = p.add_track(&if n == 1 { WB_TRACK.to_string() } else { format!("{WB_TRACK} {n}") });
                wb_tracks.push(t);
                t
            }
        };
        c.track = track;
        if c.wb_icon == POINTER { ptr_clip.insert(s.id.clone(), c.id); }
        p.clips.push(c);
    }
    crate::ops::sync_connections(p);
    // Namensschild unter jedem Zeiger mit Namen (z. B. „Jana“), folgt seiner Bewegung
    let ids: Vec<u64> = ptr_clip.values().copied().collect();
    for pid in ids {
        let Some(pc) = p.clip(pid).cloned() else { continue };
        if pc.wb_author.is_empty() { continue; }
        let k = h / 1080.0;
        let fs = (22.0 * k).round().max(10.0);
        let tw = (pc.wb_author.chars().count() as f64 * fs * 0.62 + fs * 1.2).round();
        let th = (fs * 1.7).round();
        let (dx, dy) = (pc.w * 0.8, pc.h * 0.9);
        let id = p.new_id();
        let fill = pc.fill.get(..7).unwrap_or("#1e6bff").to_string();
        let tag = Clip {
            id, kind: Kind::Text, name: format!("Name: {}", pc.wb_author), text: pc.wb_author.clone(), font_size: fs, bold: true,
            color: "#ffffff".into(), fill, shape: Shape::Rounded, radius: 0.35, align: 1,
            start: pc.start, duration: pc.duration, x: pc.x + dx, y: pc.y + dy, w: tw, h: th,
            anims: pc.anims.iter().map(|a| crate::model::Anim { x: a.x + dx, y: a.y + dy, w: tw, h: th, ..a.clone() }).collect(),
            wb_icon: NAME_TAG.into(), wb_author: pc.wb_author.clone(), track: 0, ..Default::default()
        };
        let free = |p: &Project, tid: u64| !p.clips.iter().any(|o| o.track == tid && o.start < tag.start + tag.duration - 1e-6 && o.end() > tag.start + 1e-6);
        let track = match wb_tracks.iter().copied().find(|t| free(p, *t)) { Some(t) => t, None => { let n = wb_tracks.len() + 1; let t = p.add_track(&format!("{WB_TRACK} {n}")); wb_tracks.push(t); t } };
        p.clips.push(Clip { track, ..tag });
    }
    pass
}

/// Eigene Aufnahme von WS.Video mit Whiteboard: Manifest schreiben, damit der Ordner auch ein wsrec-Paket ist
/// (gleiche Bearbeitung und Versionen wie bei Aufnahmen aus WS Remote).
pub fn write_own_manifest(dir: &Path) -> anyhow::Result<()> {
    let mut files = Map::new();
    if dir.join("bildschirm.mkv").exists() { files.insert("screen".into(), json!("bildschirm.mkv")); }
    if dir.join("whiteboard.v1.jsonl").exists() { files.insert("whiteboard".into(), json!("whiteboard.v1.jsonl")); }
    if dir.join("mauszeiger.json").exists() { files.insert("cursor".into(), json!("mauszeiger.json")); }
    let m = json!({
        "format": "wsrec",
        "format_version": 1,
        "title": dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "created": now_iso(),
        "producer": format!("WS.Video {}", crate::VERSION),
        "files": files,
        "whiteboard": {"version": 1, "file": "whiteboard.v1.jsonl"},
    });
    let p = dir.join(MANIFEST);
    if p.exists() { return Ok(()); }
    std::fs::write(&p, serde_json::to_string_pretty(&m)?)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Projekt -> Whiteboard-Zeilen (V2)

/// Projektzeit -> Aufnahmezeit (ms). Nach einem Schnitt gilt der Bildschirm-Clip an dieser Stelle.
fn project_to_rec(p: &Project, link: &Link, t: f64) -> f64 { project_to_rec_at(p, link, t, false) }

/// Wie `project_to_rec`; mit `end` zählt eine Zeit genau an einer Schnittstelle zum Clip davor (Ende eines Objekts).
fn project_to_rec_at(p: &Project, link: &Link, t: f64, end: bool) -> f64 {
    let screens: Vec<&Clip> = p.clips.iter().filter(|c| c.kind == Kind::Video && !link.screen.is_empty() && c.path == link.screen).collect();
    if screens.is_empty() { return link.time.to_rec(t); }
    if end {
        if let Some(c) = screens.iter().find(|c| t > c.start + 1e-6 && t <= c.end() + 1e-6) {
            return link.time.to_rec((t - c.start).clamp(0.0, c.duration) + c.inpoint);
        }
    }
    // Clip an der Stelle, sonst der nächstgelegene
    let best = screens.iter().min_by(|a, b| {
        let d = |c: &Clip| if t < c.start { c.start - t } else if t > c.end() { t - c.end() } else { 0.0 };
        d(a).partial_cmp(&d(b)).unwrap()
    }).unwrap();
    let st = (t - best.start).clamp(0.0, best.duration) + best.inpoint;
    link.time.to_rec(st)
}

/// Whiteboard-Zeilen aus dem Projekt erzeugen. Jeder Anmerkungs-Clip (Text, Form, Pfeil, Freihand) zählt dazu.
/// Clips ohne Whiteboard-ID bekommen eine neue (die Zuordnung wird in `ids` zurückgegeben).
pub fn whiteboard_lines(p: &Project, link: &Link, end_ms: f64) -> (Vec<Value>, Vec<(u64, String)>) {
    let (w, h) = (p.width as f64, p.height as f64);
    let mut new_ids = Vec::new();
    let mut items: Vec<(String, f64, f64, Map<String, Value>)> = Vec::new();
    for c in &p.clips {
        if !matches!(c.kind, Kind::Arrow | Kind::Shape | Kind::Text | Kind::Stroke) && c.wb_icon.is_empty() { continue; }
        if c.wb_icon == NAME_TAG || c.wb_icon == crate::ops::CONNECTOR { continue; }
        let Some(st) = state_from_clip(c, w, h, &link.monitor) else { continue };
        let id = if c.wb_id.is_empty() {
            let id = format!("wv{}", c.id);
            new_ids.push((c.id, id.clone()));
            id
        } else { c.wb_id.clone() };
        let a = project_to_rec(p, link, c.start).round();
        let b = project_to_rec_at(p, link, c.end(), true).round();
        if c.wb_icon == POINTER && !c.anims.is_empty() {
            // Bewegung des Zeigers: je Animation ein neuer Zustand
            let mut times: Vec<(f64, (f64, f64))> = vec![(c.start, ((c.x + c.w / 2.0) / w, (c.y + c.h / 2.0) / h))];
            let mut an = c.anims.clone();
            an.sort_by(|x, y| x.t.partial_cmp(&y.t).unwrap());
            for a in &an { times.push((c.start + a.t, ((a.x + a.w / 2.0) / w, (a.y + a.h / 2.0) / h))); }
            for (k, (t, pos)) in times.iter().enumerate() {
                let ta = project_to_rec(p, link, *t).round();
                let tb = times.get(k + 1).map(|n| project_to_rec_at(p, link, n.0, true).round()).unwrap_or(b);
                let mut s2 = st.clone();
                s2.insert("pos".into(), json!([round5(pos.0), round5(pos.1)]));
                items.push((id.clone(), ta, tb.max(ta + 1.0), s2));
            }
            continue;
        }
        items.push((id, a, b.max(a + 1.0), st));
    }
    items.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.partial_cmp(&y.1).unwrap()));
    let mut out: Vec<(f64, u32, Value)> = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let mut j = i;
        while j < items.len() && items[j].0 == items[i].0 { j += 1; }
        let mut prev_end: Option<f64> = None;
        for k in i..j {
            let (id, a, b, st) = &items[k];
            let mut line = Map::new();
            line.insert("t".into(), json!(*a));
            let mut cont = false;
            if let Some(pe) = prev_end {
                if *a <= pe + 1.0 { cont = true; } else { out.push((pe, 0, json!({"t": pe, "op": "remove", "id": id}))); }
            }
            line.insert("op".into(), json!(if cont { "update" } else { "add" }));
            line.insert("id".into(), json!(id));
            for (key, v) in st { line.insert(key.clone(), v.clone()); }
            out.push((*a, 1, Value::Object(line)));
            prev_end = Some(*b);
        }
        if let Some(pe) = prev_end {
            if pe < end_ms - 1.0 { out.push((pe, 0, json!({"t": pe, "op": "remove", "id": items[i].0}))); }
        }
        i = j;
    }
    for v in &link.passthrough { out.push((num(v, "t").unwrap_or(0.0), 2, v.clone())); }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
    (out.into_iter().map(|x| x.2).collect(), new_ids)
}

/// Whiteboard des Projekts als neue Version unter `edits/` ablegen. Vorhandene Dateien werden nie überschrieben.
/// Liefert die neue Versionsnummer und die Datei; setzt im Projekt die Version und vergebene IDs.
pub fn save_version(p: &mut Project) -> anyhow::Result<(u32, PathBuf)> {
    let link = p.wsrec.clone().ok_or_else(|| anyhow::anyhow!("Das Projekt stammt nicht aus einem wsrec-Paket"))?;
    let dir = PathBuf::from(&link.package);
    let pkg = Package::open(&dir)?;
    let vdur = p.clips.iter().filter(|c| c.path == link.screen).map(|c| c.media_duration).fold(0.0, f64::max);
    let end_ms = pkg.end_ms(vdur);
    let (lines, new_ids) = whiteboard_lines(p, &link, end_ms);
    let mut body = String::new();
    for l in &lines { body.push_str(&serde_json::to_string(l)?); body.push('\n'); }

    let edits_dir = dir.join(EDITS_DIR);
    std::fs::create_dir_all(&edits_dir)?;
    let mut em = read_edits(&dir);
    let mut version = latest_version(&dir, &pkg.manifest) + 1;
    let (rel, path) = loop {
        let rel = format!("{EDITS_DIR}/whiteboard.v{version}.jsonl");
        let path = dir.join(&rel);
        if !path.exists() { break (rel, path); }
        version += 1;
    };
    // erst vollständig schreiben, dann ohne Überschreiben an ihren Platz bringen
    let tmp = edits_dir.join(format!(".whiteboard.v{version}.jsonl.tmp"));
    std::fs::write(&tmp, &body)?;
    if std::fs::hard_link(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("{} existiert schon oder kann nicht angelegt werden", path.display());
    }
    let _ = std::fs::remove_file(&tmp);
    let sha = sha256_file(&path)?;
    let parent_sha = version_file(&dir, &pkg.manifest, link.version).and_then(|f| sha256_file(&f).ok()).unwrap_or_default();
    if em.format.is_empty() { em.format = "wsrec-edits".into(); }
    em.whiteboard.push(EditVersion {
        version,
        file: rel,
        sha256: sha,
        parent: link.version,
        parent_sha256: parent_sha,
        created: now_iso(),
        producer: format!("WS.Video {}", crate::VERSION),
        keep_ms: kept_ranges(p, &link),
        marks: p.marks.iter().map(|m| {
            let mut o = json!({"t": project_to_rec(p, &link, m.t).round(), "label": m.label});
            if m.cut { o["cut"] = json!(true); }
            o
        }).collect(),
    });
    let mf = edits_dir.join(EDITS_MANIFEST);
    let tmp = edits_dir.join(".manifest.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&em)?)?;
    std::fs::rename(&tmp, &mf)?;

    for (cid, wid) in new_ids { if let Some(c) = p.clip_mut(cid) { c.wb_id = wid; } }
    if let Some(l) = p.wsrec.as_mut() { l.version = version; }
    Ok((version, path))
}

/// Paket öffnen: vorhandene Projektdatei von WS.Video im Paket, sonst neu aus dem Paket bauen und speichern.
pub fn open_package(dir: &Path) -> anyhow::Result<(Project, PathBuf)> {
    let pkg = Package::open(dir)?;
    // eigene Aufnahme von WS.Video: Die Projektdatei liegt direkt im Ordner
    if let Some(pf) = crate::ui::project_file_in(dir) { return Ok((Project::load(&pf)?, pf)); }
    let pf = pkg.project_file();
    if pf.exists() { return Ok((Project::load(&pf)?, pf)); }
    let m = &pkg.manifest;
    let screen = match m.screen_list().first() {
        Some(s) => {
            let f = pkg.path(&s.file);
            if !f.exists() { anyhow::bail!("Das Bildschirmvideo {} fehlt im Paket", f.display()); }
            Some(crate::ops::media_item(&f.to_string_lossy())?)
        }
        None => None,
    };
    let audio = m.audio_file().map(|a| pkg.path(&a)).filter(|f| f.exists()).and_then(|f| crate::ops::media_item(&f.to_string_lossy()).ok());
    let fps = 30;
    let version = latest_version(&pkg.dir, m);
    let cursor = pkg.dir.join(PROJECT_DIR).join("mauszeiger.json");
    let p = build_project(&pkg, screen, audio, version, fps, Some(&cursor))?;
    p.save(&pf)?;
    Ok((Project::load(&pf)?, pf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tm() -> TimeMap { TimeMap { segments: vec![Segment { start_ms: 0.0, end_ms: 10000.0 }, Segment { start_ms: 15000.0, end_ms: 25000.0 }] } }

    #[test]
    fn zeit_mit_pause() {
        let t = tm();
        assert_eq!(t.to_video(5000.0), 5.0);
        assert_eq!(t.to_video(12000.0), 10.0); // in der Pause: Beginn des nächsten Abschnitts
        assert_eq!(t.to_video(16000.0), 11.0);
        assert_eq!(t.to_rec(11.0), 16000.0);
        assert_eq!(t.to_rec(5.0), 5000.0);
        assert_eq!(TimeMap::default().to_video(1500.0), 1.5);
    }

    #[test]
    fn objekte_in_spannen() {
        let lines: Vec<Value> = [
            r##"{"t":1000,"op":"add","id":"a","type":"arrow","from":[0.1,0.1],"to":[0.3,0.2],"color":"#ff0000","width":0.005}"##,
            r##"{"t":3000,"op":"update","id":"a","to":[0.4,0.3]}"##,
            r##"{"t":5000,"op":"remove","id":"a"}"##,
            r##"{"t":2000,"op":"add","id":"b","type":"rect","rect":[0.5,0.5,0.2,0.1]}"##,
            r##"{"t":2500,"op":"add","id":"c","type":"spotlight","pos":[0.5,0.5]}"##,
            r##"{"t":2600,"op":"add","id":"d","type":"rect","monitor":"HDMI-1","rect":[0,0,1,1]}"##,
        ].iter().map(|s| serde_json::from_str(s).unwrap()).collect();
        let (sp, pass) = spans(&lines, "DP-1", 9000.0);
        assert_eq!(sp.len(), 3);
        let a: Vec<&Span> = sp.iter().filter(|s| s.id == "a").collect();
        assert_eq!((a[0].from, a[0].to), (1000.0, 3000.0));
        assert_eq!((a[1].from, a[1].to), (3000.0, 5000.0));
        assert_eq!(a[1].state["to"][0].as_f64(), Some(0.4));
        assert_eq!(a[1].state["color"].as_str(), Some("#ff0000"));
        let b = sp.iter().find(|s| s.id == "b").unwrap();
        assert_eq!(b.to, 9000.0);
        assert_eq!(pass.len(), 2); // unbekannte Art und anderer Monitor bleiben erhalten
    }

    #[test]
    fn pfeil_hin_und_zurueck() {
        for (from, to) in [([0.1, 0.1], [0.3, 0.2]), ([0.3, 0.2], [0.1, 0.1]), ([0.1, 0.5], [0.4, 0.2]), ([0.6, 0.1], [0.2, 0.4])] {
            let st = json!({"id":"x","type":"arrow","from":from,"to":to,"color":"#00ff00","width":0.004});
            let c = clip_from_state(&st, 1920.0, 1080.0, &std::env::temp_dir()).unwrap();
            let back = state_from_clip(&c, 1920.0, 1080.0, "").unwrap();
            assert_eq!(back["from"], json!(from));
            assert_eq!(back["to"], json!(to));
            assert_eq!(back["color"], json!("#00ff00"));
        }
    }

    #[test]
    fn symbol_hin_und_zurueck() {
        let st = json!({"id":"i","type":"icon","icon":"ws-warning","pos":[0.5,0.25],"size":0.08});
        let c = clip_from_state(&st, 1920.0, 1080.0, &std::env::temp_dir().join("wsrec-sym")).unwrap();
        assert_eq!(c.kind, Kind::Image);
        assert!(std::path::Path::new(&c.path).exists());
        let back = state_from_clip(&c, 1920.0, 1080.0, "").unwrap();
        assert_eq!(back["icon"], json!("ws-warning"));
        assert_eq!(back["pos"], json!([0.5, 0.25]));
        assert_eq!(back["size"], json!(0.08));
    }

    #[test]
    fn freihand_hin_und_zurueck() {
        let st = json!({"id":"p","type":"pen","points":[[0.1,0.2],[0.15,0.25],[0.3,0.22]],"color":"#ffcc00","width":0.006});
        let c = clip_from_state(&st, 1920.0, 1080.0, &std::env::temp_dir()).unwrap();
        assert_eq!(c.kind, Kind::Stroke);
        let back = state_from_clip(&c, 1920.0, 1080.0, "").unwrap();
        assert_eq!(back["points"], json!([[0.1, 0.2], [0.15, 0.25], [0.3, 0.22]]));
    }

    fn anno(p: &mut Project, kind: Kind, start: f64, dur: f64) -> u64 {
        let id = crate::ops::add_annotation(p, kind, Shape::Rounded, start);
        let c = p.clip_mut(id).unwrap();
        c.start = start;
        c.duration = dur;
        id
    }

    #[test]
    fn markierung_ueber_schnitt() {
        let mut p = Project::default();
        let mid = anno(&mut p, Kind::Text, 2.0, 6.0);       // 2..8, reicht über 4..6
        let end_in = anno(&mut p, Kind::Arrow, 1.0, 4.0);   // 1..5, endet im Bereich
        let start_in = anno(&mut p, Kind::Shape, 5.0, 4.0); // 5..9, beginnt im Bereich
        let gone = anno(&mut p, Kind::Text, 4.2, 1.0);      // liegt ganz drin
        p.clip_mut(start_in).unwrap().anims.push(crate::model::Anim { t: 0.2, dur: 0.3, x: 50.0, y: 60.0, w: 70.0, h: 80.0 });
        p.clip_mut(mid).unwrap().anims.push(crate::model::Anim { t: 5.0, dur: 0.5, x: 1.0, y: 1.0, w: 1.0, h: 1.0 });
        p.marks = vec![crate::model::Mark { t: 3.0, label: "a".into(), cut: false }, crate::model::Mark { t: 5.0, label: "b".into(), cut: true }, crate::model::Mark { t: 7.0, label: "c".into(), cut: false }];
        let n = p.clips.len();
        crate::ops::cut_range(&mut p, 4.0, 6.0, &[], true);
        assert_eq!(p.clips.len(), n - 1);
        assert!(p.clip(gone).is_none());
        let c = p.clip(mid).unwrap();
        assert!((c.start - 2.0).abs() < 1e-6 && (c.duration - 4.0).abs() < 1e-6);
        assert!((c.anims[0].t - 3.0).abs() < 1e-6);
        let c = p.clip(end_in).unwrap();
        assert!((c.start - 1.0).abs() < 1e-6 && (c.duration - 3.0).abs() < 1e-6);
        let c = p.clip(start_in).unwrap();
        assert!((c.start - 4.0).abs() < 1e-6 && (c.duration - 3.0).abs() < 1e-6);
        assert_eq!((c.x, c.y), (50.0, 60.0)); // Bewegung lag im Bereich: Endstand gilt
        assert!(c.anims.is_empty());
        assert_eq!(p.marks.iter().map(|m| (m.t, m.label.as_str())).collect::<Vec<_>>(), vec![(3.0, "a"), (5.0, "c")]);
        // Kapitel: Schnitt-Hinweise nicht, Datei mit 0:00 am Anfang
        p.marks.push(crate::model::Mark { t: 4.5, label: "weg".into(), cut: true });
        let ch = crate::ops::chapters(&p);
        assert_eq!(ch.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), vec!["a", "c"]);
        let dir = std::env::temp_dir().join(format!("wsrec-kapitel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = crate::ops::write_chapters(&p, &dir.join("video.mp4")).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "0:00 Anfang\n0:03 a\n0:05 c\n");
        assert!(std::fs::read_to_string(dir.join("video.kapitel.vtt")).unwrap().starts_with("WEBVTT\n\n1\n00:00:00.000 --> 00:00:03.000\nAnfang"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn karten_mit_bausteinen_und_verbindung() {
        use crate::annot::{card_parse, CardLine};
        let k = card_parse("# A\nBild: medien/bild.png\nVideo: medien/clip.mkv\nLink: Handbuch | https://example.org/x\nDatei: medien/plan.pdf\nFarben: #00c853, #041318 #fff\n-> B");
        assert_eq!(k.lines, vec![CardLine::Image("medien/bild.png".into()), CardLine::Video("medien/clip.mkv".into()), CardLine::Link("https://example.org/x".into(), "Handbuch".into()), CardLine::File("medien/plan.pdf".into()), CardLine::Colors(vec!["#00c853".into(), "#041318".into(), "#fff".into()]), CardLine::Connect("B".into())]);
        let mut p = Project { width: 1280, height: 720, ..Default::default() };
        let a = crate::ops::add_preset(&mut p, "card", 0.0).unwrap();
        let b = crate::ops::add_preset(&mut p, "card", 0.0).unwrap();
        { let c = p.clip_mut(a).unwrap(); c.text = "@Board\n# WS.Shop\nVeröffentlichung\n## Medien\nBild: medien/bild.png\nVideo: medien/clip.mkv\nLink: Handbuch | https://example.org/x\nDatei: medien/plan.pdf\nFarben: #00c853 #041318 #1e88e5\n-> WS.CRM".into(); crate::annot::fit_text_height(c); }
        { let c = p.clip_mut(b).unwrap(); c.text = "# WS.CRM\n## Aufgaben\n[ ] Statistik\n[x] Rückmeldungen".into(); c.x = 760.0; c.y = 380.0; crate::annot::fit_text_height(c); }
        assert!(crate::ops::sync_connections(&mut p));
        assert!(!crate::ops::sync_connections(&mut p)); // zweites Mal: nichts zu tun
        let con: Vec<&Clip> = p.clips.iter().filter(|c| c.wb_icon == crate::ops::CONNECTOR).collect();
        assert_eq!(con.len(), 1);
        let link = Link::default();
        let (out, _) = whiteboard_lines(&p, &link, 10000.0);
        assert_eq!(out.iter().filter(|l| l["type"] == "card").count(), 2);
        assert!(!out.iter().any(|l| l["type"] == "arrow"));
        if let Ok(out) = std::env::var("WS_TEST_BOARD") { p.save(Path::new(&out)).unwrap(); }
    }

    #[test]
    fn karte_lesen() {
        use crate::annot::{card_parse, CardLine};
        let c = card_parse("@Privat, Schulung\n# Titel\nNotiz\n## Aufgaben\n[x] A\n[ ] B\n- Punkt");
        assert_eq!(c.title, "Titel");
        assert_eq!(c.tags, vec!["Privat", "Schulung"]);
        assert!(c.private());
        assert_eq!(c.lines, vec![CardLine::Note("Notiz".into()), CardLine::Section("Aufgaben".into()), CardLine::Task(true, "A".into()), CardLine::Task(false, "B".into()), CardLine::Bullet("Punkt".into())]);
    }

    #[test]
    fn zeiger_mit_namen() {
        let lines: Vec<Value> = [
            r##"{"t":1000,"op":"add","id":"z","type":"pointer","pos":[0.5,0.5],"color":"#00a86b","author":"Jana"}"##,
            r##"{"t":2000,"op":"update","id":"z","pos":[0.6,0.5]}"##,
            r##"{"t":3000,"op":"remove","id":"z"}"##,
            r##"{"t":1000,"op":"add","id":"r","type":"ellipse","rect":[0.1,0.1,0.2,0.1],"author":"André","style":"hand"}"##,
        ].iter().map(|s| serde_json::from_str(s).unwrap()).collect();
        let mut p = Project { width: 1920, height: 1080, tracks: vec![], ..Default::default() };
        add_whiteboard(&mut p, &lines, &TimeMap::default(), "", 10000.0, 10.0, 0.0, Path::new("/tmp"));
        let tag = p.clips.iter().find(|c| c.wb_icon == NAME_TAG).unwrap();
        assert_eq!(tag.text, "Jana");
        assert_eq!(tag.anims.len(), 1);
        let ptr = p.clips.iter().find(|c| c.wb_icon == POINTER).unwrap();
        assert!((tag.anims[0].x - ptr.anims[0].x - ptr.w * 0.8).abs() < 1e-6);
        let r = p.clips.iter().find(|c| c.kind == Kind::Shape && c.wb_icon.is_empty()).unwrap();
        assert!(r.hand && r.wb_author == "André" && r.name.contains("André"));
        let link = Link { monitor: String::new(), ..Default::default() };
        let (out, _) = whiteboard_lines(&p, &link, 10000.0);
        assert!(!out.iter().any(|l| l["text"] == "Jana"));
        assert!(out.iter().any(|l| l["type"] == "pointer" && l["author"] == "Jana"));
        assert!(out.iter().any(|l| l["type"] == "ellipse" && l["author"] == "André" && l["style"] == "hand"));
    }

    #[test]
    fn vorlagen_und_lupe() {
        let mut p = Project { width: 1280, height: 720, ..Default::default() };
        let t = p.add_track("Bildschirm");
        let vid = p.new_id();
        p.clips.push(Clip { id: vid, track: t, kind: Kind::Video, name: "Bildschirm".into(), path: std::env::var("WS_TEST_VIDEO").unwrap_or_default(), start: 0.0, duration: 12.0, media_duration: 12.0, has_video: true, src_w: 1280, src_h: 720, x: 0.0, y: 0.0, w: 1280.0, h: 720.0, ..Default::default() });
        for pre in ["card", "note", "curved", "circle", "step", "tip"] { assert!(crate::ops::add_preset(&mut p, pre, 1.0).is_some(), "{pre}"); }
        let lens = crate::ops::add_magnifier(&mut p, vid, 400.0, 300.0, 1.0).unwrap();
        let l = p.clip(lens).unwrap();
        assert_eq!(l.shape, Shape::Ellipse);
        assert!((l.w - l.h).abs() < 1e-6);
        // Ausschnitt: Quadrat von 80 px um (400, 300) in einem 1280x720-Bild
        assert!((l.crop[0] - 360.0 / 1280.0).abs() < 1e-6 && (l.crop[1] - 260.0 / 720.0).abs() < 1e-6);
        assert!(l.x + l.w <= 1280.0 && l.y >= 0.0);
        assert_eq!(p.clips.iter().filter(|c| c.wb_marker).count(), 1);
        // Stil bleibt beim Hin und Zurück über das Whiteboard-Format erhalten
        let arrow = p.clips.iter().find(|c| c.kind == Kind::Arrow && c.curve != 0.0).unwrap();
        let st = state_from_clip(arrow, 1280.0, 720.0, "").unwrap();
        assert_eq!(st["curve"], json!(-0.22));
        let back = clip_from_state(&Value::Object(st), 1280.0, 720.0, Path::new("/tmp")).unwrap();
        assert_eq!(back.curve, -0.22);
        let circ = p.clips.iter().find(|c| c.hand).unwrap();
        assert_eq!(state_from_clip(circ, 1280.0, 720.0, "").unwrap()["style"], json!("hand"));
        let note = p.clips.iter().find(|c| c.font == crate::fonts::HAND).unwrap();
        let st = state_from_clip(note, 1280.0, 720.0, "").unwrap();
        assert_eq!(st["font"], json!("hand"));
        assert_eq!(clip_from_state(&Value::Object(st), 1280.0, 720.0, Path::new("/tmp")).unwrap().font, crate::fonts::HAND);
        // Projektkarte: Höhe passt zum Inhalt, Format bleibt erhalten, „Privat“ fehlt im Export
        let card = p.clips.iter().find(|c| c.wb_card).unwrap().clone();
        assert!(card.h > 100.0);
        let st = state_from_clip(&card, 1280.0, 720.0, "").unwrap();
        assert_eq!(st["type"], json!("card"));
        let back = clip_from_state(&Value::Object(st), 1280.0, 720.0, Path::new("/tmp")).unwrap();
        assert!(back.wb_card && back.text == card.text);
        assert_eq!(crate::ops::for_export(&p).clips.len(), p.clips.len());
        let mut priv_card = card.clone();
        priv_card.id = p.new_id();
        priv_card.text = format!("@Privat\n{}", card.text);
        priv_card.start = 5.0;
        p.clips.push(priv_card);
        assert_eq!(crate::ops::for_export(&p).clips.len(), p.clips.len() - 1);
        let dir = std::env::temp_dir().join(format!("wsrec-board-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = crate::ops::write_board(&p, &dir.join("schulung.mp4"), "Schulung").unwrap().unwrap();
        let b: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(b["cards"].as_array().unwrap().len(), 2);
        assert_eq!(b["cards"][0]["items"][1], json!({"type": "task", "text": "Erste Aufgabe", "done": true, "section": "Aufgaben"}));
        assert_eq!(b["cards"][1]["private"], json!(true));
        let md = std::fs::read_to_string(dir.join("schulung.board.md")).unwrap();
        assert!(md.contains("- [x] Erste Aufgabe") && md.contains("- [ ] Zweite Aufgabe") && md.contains("### Entscheidungen"));
        let _ = std::fs::remove_dir_all(&dir);
        p.clips.pop();
        if let Ok(out) = std::env::var("WS_TEST_OUT") { p.save(Path::new(&out)).unwrap(); }
    }

    #[test]
    fn projekt_und_neue_version() {
        let dir = std::env::temp_dir().join(format!("wsrec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST), r#"{"format":"wsrec","format_version":1,"duration_ms":20000,
            "segments":[{"start_ms":0,"end_ms":8000},{"start_ms":12000,"end_ms":24000}],
            "monitors":[{"id":"DP-1","width":1920,"height":1080,"scale":1}],
            "files":{"screen":{"file":"screen.mkv","monitor":"DP-1"},"events":"events.jsonl","whiteboard":"whiteboard.v1.jsonl"},
            "whiteboard":{"version":1,"file":"whiteboard.v1.jsonl"}}"#).unwrap();
        let wb = "{\"t\":1000,\"op\":\"add\",\"id\":\"a\",\"type\":\"arrow\",\"monitor\":\"DP-1\",\"from\":[0.1,0.1],\"to\":[0.3,0.2],\"color\":\"#ff0000\",\"width\":0.005}\n\
                  {\"t\":13000,\"op\":\"update\",\"id\":\"a\",\"to\":[0.4,0.3]}\n\
                  {\"t\":20000,\"op\":\"remove\",\"id\":\"a\"}\n\
                  {\"t\":2000,\"op\":\"add\",\"id\":\"s\",\"type\":\"spotlight\",\"pos\":[0.5,0.5]}\n";
        std::fs::write(dir.join("whiteboard.v1.jsonl"), wb).unwrap();
        std::fs::write(dir.join("events.jsonl"), "{\"t\":500,\"type\":\"move\",\"x\":0.5,\"y\":0.5}\n{\"t\":13000,\"type\":\"click\",\"button\":\"left\",\"x\":0.25,\"y\":0.75}\n{\"t\":14000,\"type\":\"marker\",\"label\":\"Dialog offen\"}\n").unwrap();
        let orig_sha = sha256_file(&dir.join("whiteboard.v1.jsonl")).unwrap();
        let pkg = Package::open(&dir).unwrap();
        let screen = MediaItem { path: dir.join("screen.mkv").to_string_lossy().to_string(), name: "screen.mkv".into(), kind: Kind::Video, duration: 20.0, width: 1920, height: 1080, has_video: true, has_audio: false, cursor: String::new() };
        let cf = dir.join(PROJECT_DIR).join("mauszeiger.json");
        let mut p = build_project(&pkg, Some(screen), None, 1, 30, Some(&cf)).unwrap();
        let arrows: Vec<&Clip> = p.clips.iter().filter(|c| c.kind == Kind::Arrow).collect();
        assert_eq!(arrows.len(), 2);
        assert!((arrows[0].start - 1.0).abs() < 1e-6);
        assert!((arrows[1].start - 9.0).abs() < 1e-6); // 13 s Aufnahme = 9 s Video (4 s Pause)
        let cd = CursorData::load(&cf.to_string_lossy()).unwrap();
        assert_eq!(cd.clicks.len(), 1);
        assert!((cd.clicks[0][0] - 9.0).abs() < 1e-6);
        assert_eq!(cd.clicks[0][2], 480.0);

        // unverändert speichern: gleicher Inhalt, Original bleibt
        let (v, f) = save_version(&mut p).unwrap();
        assert_eq!(v, 2);
        let lines = read_jsonl(&f).unwrap();
        let (sp, pass) = spans(&lines, "DP-1", 24000.0);
        assert_eq!(pass.len(), 1);
        let a: Vec<&Span> = sp.iter().filter(|s| s.id == "a").collect();
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].from, a[1].from, a[1].to), (1000.0, 13000.0, 20000.0));
        assert_eq!(a[1].state["to"], json!([0.4, 0.3]));

        // Pfeil verschieben und neuen Text anlegen -> Version 3 mit Vorgänger 2
        let id = p.clips.iter().find(|c| c.kind == Kind::Arrow).unwrap().id;
        p.clip_mut(id).unwrap().x += 192.0;
        crate::ops::add_annotation(&mut p, Kind::Text, Shape::Rounded, 2.0);
        let (v3, f3) = save_version(&mut p).unwrap();
        assert_eq!(v3, 3);
        let em = read_edits(&dir);
        assert_eq!(em.whiteboard.len(), 2);
        assert_eq!(em.whiteboard[1].parent, 2);
        assert_eq!(em.whiteboard[1].parent_sha256, em.whiteboard[0].sha256);
        assert_eq!(em.whiteboard[1].sha256, sha256_file(&f3).unwrap());
        let lines = read_jsonl(&f3).unwrap();
        let first = lines.iter().find(|l| l["id"] == "a").unwrap();
        assert_eq!(first["from"], json!([0.2, 0.1]));
        assert!(lines.iter().any(|l| l["type"] == "text" && l["op"] == "add"));
        assert!(p.clips.iter().filter(|c| c.kind == Kind::Text).all(|c| !c.wb_id.is_empty()));
        assert_eq!(sha256_file(&dir.join("whiteboard.v1.jsonl")).unwrap(), orig_sha);
        assert_eq!(latest_version(&dir, &pkg.manifest), 3);
        assert_eq!(p.marks.len(), 1);
        assert!((p.marks[0].t - 10.0).abs() < 1e-6); // 14 s Aufnahme = 10 s Video
        assert!(em.whiteboard[0].keep_ms.is_empty());

        // 3 bis 5 s herausschneiden: Pfeil bleibt ein Objekt, Zeiten der neuen Version stimmen weiter
        crate::ops::cut_range(&mut p, 3.0, 5.0, &[], true);
        assert_eq!(p.clips.iter().filter(|c| c.kind == Kind::Arrow).count(), 2);
        assert!((p.marks[0].t - 8.0).abs() < 1e-6);
        let (_, f4) = save_version(&mut p).unwrap();
        let em = read_edits(&dir);
        let last = em.whiteboard.last().unwrap();
        assert_eq!(last.keep_ms, vec![[0.0, 3000.0], [5000.0, 24000.0]]);
        assert_eq!(last.marks[0]["t"], json!(14000.0));
        let lines = read_jsonl(&f4).unwrap();
        let (sp, _) = spans(&lines, "DP-1", 24000.0);
        let a: Vec<&Span> = sp.iter().filter(|s| s.id == "a").collect();
        assert_eq!((a[0].from, a[1].from, a[1].to), (1000.0, 13000.0, 20000.0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
