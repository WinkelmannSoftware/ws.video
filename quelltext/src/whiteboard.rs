//! Whiteboard während der Aufnahme: eine durchsichtige Zeichenebene über dem aufgenommenen Monitor und eine
//! schmale, senkrechte Werkzeugleiste, die sich links oder rechts andocken und verschieben lässt.
//!
//! Läuft als eigener Prozess (`ws-video --whiteboard-ebene …`), weil die Ebene das Wayland-Protokoll Layer Shell
//! braucht: Die Bibliothek gtk4-layer-shell muss vor libwayland geladen werden, deshalb startet WS.Video den
//! Prozess mit `LD_PRELOAD`. Ohne die Bibliothek fehlt nur das Whiteboard, das übrige Programm hängt nicht davon ab.
//!
//! Bei einer Monitor-Aufnahme werden die Zeichnungen mitgefilmt: Hyprland kann eine Ebene dort nur vom Teilen
//! ausnehmen, indem es sie im Bild schwarz übermalt (`no_screen_share`), und die Zeichenebene bedeckt den ganzen
//! Monitor. Bei einer Arbeitsbereich-Aufnahme (Hyprland ab 0.57) lässt es Ebenen mit dieser Regel ganz weg; dann
//! heißt die Ebene `NAMESPACE_HIDDEN` und die Zeichnungen sind nicht im Video. Zusätzlich gehen alle
//! Änderungen als Objekte in `whiteboard.v1.jsonl` (für Abschnitte, Karten-Export und Auswertung).
//!
//! Verbindung zum Rekorder: Jede Änderung geht als JSON-Zeile (Format whiteboard.v1, ohne Zeit) auf die
//! Standardausgabe; der Rekorder setzt die Aufnahmezeit ein. Befehle kommen zeilenweise über die Standardeingabe:
//! `zeichnen` (umschalten), `zeichnen an`, `zeichnen aus`, `ende`.
use gtk::prelude::*;
use gtk::{cairo, gdk, gio, glib};
use serde_json::{json, Map, Value};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;

/// Name der Ebenen (bis 0.17.0 „ws-video-whiteboard“ – für den galt eine Regel, die das Bild schwärzte)
pub const NAMESPACE: &str = "ws-video-tafel";
/// Name der Ebenen, wenn ein Arbeitsbereich aufgenommen wird (Hyprland ab 0.57): Für diesen Namen gilt zur Laufzeit
/// die Regel `no_screen_share`. Hyprland lässt solche Ebenen bei einer Arbeitsbereich-Aufnahme ganz weg
/// (bei einer Monitor-Aufnahme würde es sie schwarz übermalen, deshalb gilt die Regel nur für diesen Namen).
pub const NAMESPACE_HIDDEN: &str = "ws-video-tafel-unsichtbar";

/// Höhe eines Monitors in logischen Punkten (nach Skalierung), gesucht über den Anschlussnamen
fn monitor_height(name: &str) -> Option<i32> {
    let d = gdk::Display::default()?;
    let list = d.monitors();
    let mons: Vec<gdk::Monitor> = (0..list.n_items()).filter_map(|i| list.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok())).collect();
    let m = if name.is_empty() && mons.len() == 1 { mons.first() } else { mons.iter().find(|m| m.connector().map(|c| c == name).unwrap_or(false)) }?;
    Some(m.geometry().height())
}

/// Unter Hyprland: Regel `no_screen_share` für `NAMESPACE_HIDDEN` setzen (nur zur Laufzeit, die Einstellungsdateien
/// bleiben unberührt). Liefert, ob Hyprland sie angenommen hat.
pub fn hide_from_workspace_capture() -> bool {
    if !crate::recorder::hypr::available() { return false; }
    let lua = format!("eval hl.layer_rule({{ name = \"{NAMESPACE_HIDDEN}\", match = {{ namespace = \"^{NAMESPACE_HIDDEN}$\" }}, no_screen_share = true }})");
    if crate::recorder::hypr::request(&lua).map(|r| r.trim() == "ok").unwrap_or(false) { return true; }
    // Einstellungen ohne Lua
    crate::recorder::hypr::request(&format!("keyword layerrule noscreenshare, {NAMESPACE_HIDDEN}")).map(|r| r.trim() == "ok").unwrap_or(false)
}

// ---------------------------------------------------------------------------------------------
// gtk4-layer-shell über dlsym (die Bibliothek ist per LD_PRELOAD geladen)

mod ls {
    use std::ffi::{c_char, c_int, c_void, CString};
    type W = *mut c_void;
    pub const LAYER_OVERLAY: c_int = 3;
    pub const EDGE_LEFT: c_int = 0;
    pub const EDGE_RIGHT: c_int = 1;
    pub const EDGE_TOP: c_int = 2;
    pub const EDGE_BOTTOM: c_int = 3;
    pub const KB_NONE: c_int = 0;
    pub const KB_EXCLUSIVE: c_int = 1;
    pub const KB_ON_DEMAND: c_int = 2;

    fn sym(name: &str) -> *mut c_void {
        let n = CString::new(name).unwrap();
        // Die Bibliothek gibt es nur unter Linux (Wayland)
        #[cfg(target_os = "linux")]
        { unsafe { libc::dlsym(libc::RTLD_DEFAULT, n.as_ptr()) } }
        #[cfg(not(target_os = "linux"))]
        { let _ = n; std::ptr::null_mut() }
    }
    pub fn available() -> bool { !sym("gtk_layer_init_for_window").is_null() }
    pub fn supported() -> bool {
        let f = sym("gtk_layer_is_supported");
        if f.is_null() { return false; }
        let f: extern "C" fn() -> c_int = unsafe { std::mem::transmute(f) };
        f() != 0
    }
    pub fn init(w: W) { let f: extern "C" fn(W) = unsafe { std::mem::transmute(sym("gtk_layer_init_for_window")) }; f(w) }
    pub fn namespace(w: W, ns: &str) {
        let s = CString::new(ns).unwrap();
        let f: extern "C" fn(W, *const c_char) = unsafe { std::mem::transmute(sym("gtk_layer_set_namespace")) };
        f(w, s.as_ptr())
    }
    pub fn layer(w: W, l: c_int) { let f: extern "C" fn(W, c_int) = unsafe { std::mem::transmute(sym("gtk_layer_set_layer")) }; f(w, l) }
    pub fn anchor(w: W, e: c_int, on: bool) { let f: extern "C" fn(W, c_int, c_int) = unsafe { std::mem::transmute(sym("gtk_layer_set_anchor")) }; f(w, e, on as c_int) }
    pub fn margin(w: W, e: c_int, m: c_int) { let f: extern "C" fn(W, c_int, c_int) = unsafe { std::mem::transmute(sym("gtk_layer_set_margin")) }; f(w, e, m) }
    pub fn exclusive(w: W, z: c_int) { let f: extern "C" fn(W, c_int) = unsafe { std::mem::transmute(sym("gtk_layer_set_exclusive_zone")) }; f(w, z) }
    pub fn keyboard(w: W, m: c_int) { let f: extern "C" fn(W, c_int) = unsafe { std::mem::transmute(sym("gtk_layer_set_keyboard_mode")) }; f(w, m) }
    pub fn monitor(w: W, m: *mut c_void) { let f: extern "C" fn(W, *mut c_void) = unsafe { std::mem::transmute(sym("gtk_layer_set_monitor")) }; f(w, m) }
}

fn wptr(w: &gtk::Window) -> *mut std::ffi::c_void {
    use glib::translate::ToGlibPtr;
    let p: *mut gtk::ffi::GtkWindow = w.to_glib_none().0;
    p as *mut std::ffi::c_void
}

/// Pfad der Bibliothek gtk4-layer-shell, falls installiert (auch im AppImage)
pub fn library() -> Option<std::path::PathBuf> {
    let mut cands: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(d) = std::env::var("APPDIR") { cands.push(std::path::Path::new(&d).join("usr/lib/libgtk4-layer-shell.so.0")); }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() { cands.push(d.join("../lib/libgtk4-layer-shell.so.0")); }
    }
    for d in ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/local/lib", "/usr/local/lib/x86_64-linux-gnu", "/usr/local/lib64"] {
        cands.push(std::path::Path::new(d).join("libgtk4-layer-shell.so.0"));
    }
    if let Some(p) = cands.into_iter().find(|p| p.exists()) { return Some(p); }
    // sonst den Zwischenspeicher des Laders fragen
    let out = std::process::Command::new("ldconfig").arg("-p").output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find(|l| l.contains("libgtk4-layer-shell.so.0")).and_then(|l| l.split("=>").nth(1)).map(|s| std::path::PathBuf::from(s.trim()))
}

// ---------------------------------------------------------------------------------------------
// Einstellungen und Werkzeuge

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool { Pointer, Arrow, Rect, Ellipse, Pen, Marker, Number, Symbol, Text, Fill, Move }

impl Tool {
    /// Werkzeug, Symbol der Leiste, Bezeichnung, Taste
    pub const ALL: [(Tool, &'static str, &'static str, &'static str); 11] = [
        (Tool::Move, "select", "Auswählen und verschieben: Klick wählt, Umschalt+Klick mehrere, Rahmen aufziehen wählt alles darin; beim Ziehen rasten Kanten an Hilfslinien ein, Griffe ändern die Größe; eine Karte auf eine andere ziehen fügt sie als Baustein ein (Umschalt = nur ablegen); Entf, Strg+D, Strg+Z/Y, Pfeiltasten", "V"),
        (Tool::Pointer, "laser", "Zeiger (Laserpunkt, verschwindet von selbst)", "Z"),
        (Tool::Arrow, "arrow", "Pfeil. Klick auf ein vorhandenes Element nimmt dieses: ziehen verschiebt es (Umschalt = trotzdem neuer Pfeil)", "P"),
        (Tool::Rect, "rect", "Einrahmen. Klick auf ein vorhandenes Element nimmt dieses: ziehen verschiebt es, Griffe ändern die Größe (Umschalt = trotzdem neu)", "R"),
        (Tool::Ellipse, "ellipse", "Einkreisen. Klick auf ein vorhandenes Element nimmt dieses: ziehen verschiebt es (Umschalt = trotzdem neu)", "K"),
        (Tool::Number, "number", "Nummer (1, 2, 3 …). Klick auf eine vorhandene Nummer nimmt diese: ziehen verschiebt sie (Umschalt = trotzdem neu)", "N"),
        (Tool::Symbol, "symbol", "SOP-Symbol: aus dem Feld auf die Fläche ziehen oder wählen und klicken. Klick auf ein vorhandenes Element nimmt dieses (Umschalt = trotzdem neu)", "S"),
        (Tool::Text, "text", "Text: klicken und tippen, Enter = fertig, Umschalt+Enter = neue Zeile, Esc = abbrechen. Klick in einen vorhandenen Text oder eine Karte korrigiert ihn; Klick auf ein anderes Element nimmt es (Umschalt = trotzdem neuer Text)", "T"),
        (Tool::Pen, "pen", "Freihand", "F"),
        (Tool::Marker, "highlighter", "Neonstift zum Markieren (Grün, Gelb, Rot, Blau, Grau)", "M"),
        (Tool::Fill, "bucket", "Füllen: Kreis oder Rahmen anklicken (Umschalt+Klick = Umrandung in Farbe und Stärke)", "E"),
    ];
}

pub const COLORS: [(&str, &str); 16] = [
    ("#39ff14", "Neongrün"), ("#ff6a00", "Neonorange"), ("#f2ff00", "Neongelb"), ("#00e5ff", "Neonblau"),
    ("#ff3131", "Neonrot"), ("#ff2bd6", "Neonpink"), ("#00e676", "Grün (WS.Video)"), ("#ff9f1a", "Orange"),
    ("#ffd23d", "Gelb"), ("#3db8ff", "Blau"), ("#1e40af", "Dunkelblau"), ("#b388ff", "Violett"),
    ("#9aa0a6", "Grau"), ("#ffffff", "Weiß"), ("#101418", "Schwarz"), ("#8d5524", "Braun"),
];
/// Farben des Neonstifts (Textmarker)
pub const MARKERS: [(&str, &str); 5] = [("#39ff14", "Neongrün"), ("#f2ff00", "Neongelb"), ("#ff3131", "Neonrot"), ("#00e5ff", "Neonblau"), ("#c8ccd0", "Neongrau")];
/// Farbe der Klick-Ringe auf der Zeichenebene
pub const CLICK_COLOR: &str = "#f2ff00";
/// Strichstärken (Anteil der Monitorhöhe)
pub const WIDTHS: [(f64, &str); 5] = [(0.002, "sehr dünn"), (0.003, "dünn"), (0.005, "mittel"), (0.008, "dick"), (0.013, "sehr dick")];

#[derive(Clone, Debug)]
pub struct Opts {
    pub monitor: String,
    pub right: bool,
    pub top: i32,
    pub color: String,
    pub width: usize,
    pub fade: f64,
    pub draw: bool,
    /// Vorsatz der Kennungen, damit mehrere Zeichenebenen (je Monitor) sich nicht überschneiden
    pub prefix: String,
    /// Ebenen nicht mitfilmen (Arbeitsbereich-Aufnahme, Regel für `NAMESPACE_HIDDEN` ist gesetzt)
    pub hidden: bool,
}

impl Opts {
    pub fn to_args(&self) -> Vec<String> {
        vec![
            format!("monitor={}", self.monitor), format!("seite={}", if self.right { "rechts" } else { "links" }),
            format!("oben={}", self.top), format!("farbe={}", self.color), format!("staerke={}", self.width),
            format!("ausblenden={}", self.fade), format!("zeichnen={}", if self.draw { 1 } else { 0 }),
            format!("praefix={}", self.prefix), format!("verbergen={}", if self.hidden { 1 } else { 0 }),
        ]
    }
    pub fn from_args(args: &[String]) -> Opts {
        let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(&format!("{k}="))).unwrap_or("").to_string();
        Opts {
            monitor: get("monitor"),
            right: get("seite") == "rechts",
            top: get("oben").parse().unwrap_or(160),
            color: { let c = get("farbe"); if c.is_empty() { COLORS[0].0.to_string() } else { c } },
            width: get("staerke").parse().unwrap_or(2).min(WIDTHS.len() - 1),
            fade: get("ausblenden").parse().unwrap_or(0.0),
            draw: get("zeichnen") == "1",
            prefix: get("praefix").chars().filter(|c| c.is_ascii_alphanumeric()).collect(),
            hidden: get("verbergen") == "1",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Zeichnen der Objekte (normalisierte Koordinaten -> Fläche w × h)

fn col(s: &str) -> (f64, f64, f64, f64) { crate::model::parse_color(s) }
fn f2(v: &Value, k: &str) -> Option<(f64, f64)> { let a = v.get(k)?.as_array()?; Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)) }
fn f4(v: &Value, k: &str) -> Option<[f64; 4]> { let a = v.get(k)?.as_array()?; Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?]) }
fn fs(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string() }
fn fnum(v: &Value, k: &str, d: f64) -> f64 { v.get(k).and_then(|x| x.as_f64()).unwrap_or(d) }
fn r5(v: f64) -> f64 { (v * 100000.0).round() / 100000.0 }


/// Umriss eines Objekts (x, y, b, h als Anteil), für Treffer und Magnete
thread_local! {
    /// Größe der Fläche in Pixeln (für die genaue Lage von Texten); gesetzt beim Zeichnen
    static AREA_PX: Cell<(f64, f64)> = const { Cell::new((1920.0, 1080.0)) };
}

/// Lage eines Textes (0..1), mit Pango gemessen wie beim Zeichnen, auch mehrzeilig
fn text_bbox(st: &Value) -> Option<[f64; 4]> {
    let (w, h) = AREA_PX.with(|a| a.get());
    let p = f4(st, "rect").map(|r| (r[0], r[1])).or_else(|| f2(st, "pos"))?;
    let size = fnum(st, "size", 0.03) * h;
    let hand = fs(st, "font") == "hand";
    let ctx = pangocairo::FontMap::default().create_context();
    let layout = gtk::pango::Layout::new(&ctx);
    let mut fd = gtk::pango::FontDescription::from_string(if hand { "Caveat Bold" } else { "Sans Bold" });
    fd.set_absolute_size(size.max(1.0) * gtk::pango::SCALE as f64);
    layout.set_font_description(Some(&fd));
    let text = fs(st, "text");
    layout.set_text(if text.is_empty() { " " } else { &text });
    let (tw, th) = layout.pixel_size();
    let (tw, th) = (tw.max(1) as f64, th.max(1) as f64);
    // mit Hintergrund: der Zettel zählt mit
    let (px, py) = if fs(st, "fill").is_empty() { (0.0, 0.0) } else if hand { (size * 0.6, size * 0.36) } else { (size * 0.3, size * 0.15) };
    let (ox, oy) = text_origin(st, p, tw, th, w, h);
    Some([ox / w - px / w, oy / h - py / h, (tw + px * 2.0) / w, (th + py * 2.0) / h])
}

/// Umriss eines Textes in Pixeln für eine Fläche `w`×`h` (für das schnelle Zeichnen einzelner Elemente)
pub fn text_bbox_px(st: &Value, w: f64, h: f64) -> Option<[f64; 4]> {
    if fs(st, "type") != "text" { return None; }
    let old = AREA_PX.with(|a| a.replace((w, h)));
    let b = text_bbox(st);
    AREA_PX.with(|a| a.set(old));
    b.map(|b| [b[0] * w, b[1] * h, b[2] * w, b[3] * h])
}

/// Linke obere Ecke eines Textes in Pixeln. `pos` ist sonst die linke obere Ecke; mit `"anchor": "bc"`
/// (Untertitel) die Mitte der Unterkante, damit der Text beim Korrigieren mittig bleibt.
fn text_origin(st: &Value, p: (f64, f64), tw: f64, th: f64, w: f64, h: f64) -> (f64, f64) {
    if fs(st, "anchor") == "bc" { (p.0 * w - tw / 2.0, p.1 * h - th) } else { (p.0 * w, p.1 * h) }
}

fn obj_bbox(st: &Value) -> Option<[f64; 4]> {
    let ty = fs(st, "type");
    match ty.as_str() {
        "rect" | "ellipse" | "card" | "blur" => f4(st, "rect"),
        "text" => text_bbox(st),
        "marker" | "icon" | "pointer" => {
            let p = f2(st, "pos")?;
            let r = fnum(st, "size", 0.05) / 2.0;
            Some([p.0 - r * 9.0 / 16.0, p.1 - r, r * 2.0 * 9.0 / 16.0, r * 2.0])
        }
        "arrow" | "line" => {
            let (a, b) = (f2(st, "from")?, f2(st, "to")?);
            let curve = fnum(st, "curve", 0.0);
            if curve == 0.0 { return Some([a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()]); }
            // gebogen: Kurve wie beim Zeichnen (quadratisch, Kontrollpunkt neben der Mitte) abtasten
            let (w, h) = AREA_PX.with(|x| x.get());
            let (ax, ay, bx, by) = (a.0 * w, a.1 * h, b.0 * w, b.1 * h);
            let len = (bx - ax).hypot(by - ay).max(1.0);
            let (nx, ny) = (-(by - ay) / len, (bx - ax) / len);
            let (kx, ky) = ((ax + bx) / 2.0 + nx * curve * len, (ay + by) / 2.0 + ny * curve * len);
            let (mut x0, mut y0, mut x1, mut y1) = (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by));
            for i in 1..16 {
                let t = i as f64 / 16.0;
                let (u, v) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t));
                let (x, y) = (u * ax + v * kx + t * t * bx, u * ay + v * ky + t * t * by);
                x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
            }
            Some([x0 / w, y0 / h, (x1 - x0) / w, (y1 - y0) / h])
        }
        "pen" => {
            let pts = st.get("points")?.as_array()?;
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in pts { let (x, y) = (p.get(0)?.as_f64()?, p.get(1)?.as_f64()?); x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
            if x0 > x1 { return None; }
            Some([x0, y0, x1 - x0, y1 - y0])
        }
        _ => None,
    }
}

/// Objekt verschieben; liefert die geänderten Felder für die Zeichenebene
fn shift_obj(st: &mut Value, dx: f64, dy: f64) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(m) = st.as_object_mut() else { return out };
    for k in ["rect", "pos", "from", "to"] {
        if let Some(a) = m.get_mut(k).and_then(|v| v.as_array_mut()) {
            if a.len() >= 2 {
                let (x, y) = (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0));
                a[0] = json!(r5(x + dx));
                a[1] = json!(r5(y + dy));
                out.insert(k.into(), Value::Array(a.clone()));
            }
        }
    }
    if let Some(a) = m.get_mut("points").and_then(|v| v.as_array_mut()) {
        for p in a.iter_mut() {
            if let Some(q) = p.as_array_mut() {
                if q.len() >= 2 { let (x, y) = (q[0].as_f64().unwrap_or(0.0), q[1].as_f64().unwrap_or(0.0)); q[0] = json!(r5(x + dx)); q[1] = json!(r5(y + dy)); }
            }
        }
        out.insert("points".into(), Value::Array(a.clone()));
    }
    // Weg des Zeigers im Editor: [Sekunden, x, y]
    if let Some(a) = m.get_mut("path").and_then(|v| v.as_array_mut()) {
        for p in a.iter_mut() {
            if let Some(q) = p.as_array_mut() {
                if q.len() >= 3 { let (x, y) = (q[1].as_f64().unwrap_or(0.0), q[2].as_f64().unwrap_or(0.0)); q[1] = json!(r5(x + dx)); q[2] = json!(r5(y + dy)); }
            }
        }
        out.insert("path".into(), Value::Array(a.clone()));
    }
    out
}

/// Objekt um (dx, dy) verschieben (Anteile der Tafel); für den Editor
pub fn shift_state(st: &mut Value, dx: f64, dy: f64) { let _ = shift_obj(st, dx, dy); }

/// Punkt auf dem Rand einer Form, auf dem Weg von `from` zur Mitte
fn border_point(st: &Value, from: (f64, f64)) -> Option<(f64, f64)> {
    let r = obj_bbox(st)?;
    let (cx, cy) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    let (dx, dy) = (from.0 - cx, from.1 - cy);
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 { return None; }
    let (rx, ry) = (r[2] / 2.0, r[3] / 2.0);
    let t = if fs(st, "type") == "ellipse" {
        1.0 / ((dx / rx.max(1e-6)).powi(2) + (dy / ry.max(1e-6)).powi(2)).sqrt()
    } else {
        (rx / dx.abs().max(1e-9)).min(ry / dy.abs().max(1e-9))
    };
    // ein kleines Stück vor dem Rand, damit die Spitze den Rand berührt
    let t = (t * 1.02).min(1.0);
    Some((cx + dx * t, cy + dy * t))
}

thread_local! {
    static ICONS: RefCell<std::collections::HashMap<String, cairo::ImageSurface>> = RefCell::new(Default::default());
}
fn icon_surface(id: &str) -> Option<cairo::ImageSurface> {
    ICONS.with(|m| {
        if let Some(s) = m.borrow().get(id) { return Some(s.clone()); }
        let data = crate::sop::bytes(id)?;
        let s = cairo::ImageSurface::create_from_png(&mut std::io::Cursor::new(data)).ok()?;
        m.borrow_mut().insert(id.to_string(), s.clone());
        Some(s)
    })
}

/// Ein Whiteboard-Objekt zeichnen (wird auch für Vorschaubilder der Schritt-Anleitung benutzt)
pub fn draw_object(cr: &cairo::Context, st: &Value, w: f64, h: f64) {
    // ohne offenen Pfad beginnen: sonst zieht das nächste Objekt eine Linie vom letzten Punkt her
    // (z. B. vom letzten Kästchen einer Karte zur Zahl einer Nummer)
    cr.new_path();
    let _ = cr.save();
    draw_object_inner(cr, st, w, h);
    let _ = cr.restore();
    cr.new_path();
}

fn draw_object_inner(cr: &cairo::Context, st: &Value, w: f64, h: f64) {
    let ty = fs(st, "type");
    let c = col(&{ let c = fs(st, "color"); if c.is_empty() { "#ff3d3d".into() } else { c } });
    let lw = (fnum(st, "width", 0.005) * h).max(1.5);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    match ty.as_str() {
        "arrow" | "line" => {
            let (Some(a), Some(b)) = (f2(st, "from"), f2(st, "to")) else { return };
            let (ax, ay, bx, by) = (a.0 * w, a.1 * h, b.0 * w, b.1 * h);
            let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt().max(1.0);
            let (ux, uy) = ((bx - ax) / len, (by - ay) / len);
            let head = if ty == "arrow" { (lw * 3.2).min(len * 0.6) } else { 0.0 };
            cr.set_source_rgba(c.0, c.1, c.2, c.3);
            let (curve, hand) = (fnum(st, "curve", 0.0), fs(st, "style") == "hand");
            if curve != 0.0 || hand {
                crate::annot::curved_arrow(cr, (ax, ay), (bx, by), lw, curve, ty == "arrow", hand);
                return;
            }
            cr.set_line_width(lw);
            cr.move_to(ax, ay);
            cr.line_to(bx - ux * head * 0.8, by - uy * head * 0.8);
            let _ = cr.stroke();
            if head > 0.0 {
                let (nx, ny) = (-uy, ux);
                cr.move_to(bx, by);
                cr.line_to(bx - ux * head + nx * head * 0.55, by - uy * head + ny * head * 0.55);
                cr.line_to(bx - ux * head - nx * head * 0.55, by - uy * head - ny * head * 0.55);
                cr.close_path();
                let _ = cr.fill();
            }
        }
        "rect" | "ellipse" => {
            let Some(r) = f4(st, "rect") else { return };
            let (x, y, rw, rh) = (r[0] * w, r[1] * h, r[2] * w, r[3] * h);
            if fs(st, "style") == "hand" {
                let fill = fs(st, "fill");
                if !fill.is_empty() {
                    crate::annot::shape_path(cr, if ty == "ellipse" { crate::model::Shape::Ellipse } else { crate::model::Shape::Rect }, x, y, rw, rh, 0.0);
                    let f = col(&fill); cr.set_source_rgba(f.0, f.1, f.2, f.3); let _ = cr.fill();
                }
                cr.set_source_rgba(c.0, c.1, c.2, c.3);
                crate::annot::hand_shape(cr, ty == "ellipse", x, y, rw, rh, lw);
                return;
            }
            crate::annot::shape_path(cr, if ty == "ellipse" { crate::model::Shape::Ellipse } else { crate::model::Shape::Rect }, x, y, rw, rh, 0.0);
            let fill = fs(st, "fill");
            if !fill.is_empty() { let f = col(&fill); cr.set_source_rgba(f.0, f.1, f.2, f.3); let _ = cr.fill_preserve(); }
            cr.set_source_rgba(c.0, c.1, c.2, c.3);
            cr.set_line_width(lw);
            let _ = cr.stroke();
        }
        "pen" => {
            let Some(pts) = st.get("points").and_then(|p| p.as_array()) else { return };
            cr.new_path();
            for (i, p) in pts.iter().enumerate() {
                let (x, y) = (p.get(0).and_then(|v| v.as_f64()).unwrap_or(0.0) * w, p.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) * h);
                if i == 0 { cr.move_to(x, y); } else { cr.line_to(x, y); }
            }
            if pts.len() == 1 { cr.rel_line_to(0.1, 0.0); }
            cr.set_source_rgba(c.0, c.1, c.2, c.3);
            cr.set_line_width(lw);
            let _ = cr.stroke();
        }
        "marker" => {
            let Some(p) = f2(st, "pos") else { return };
            let d = fnum(st, "size", 0.045) * h;
            cr.arc(p.0 * w, p.1 * h, d / 2.0, 0.0, 2.0 * std::f64::consts::PI);
            cr.set_source_rgba(c.0, c.1, c.2, c.3);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            cr.set_line_width((d * 0.06).max(1.5));
            let _ = cr.stroke();
            // zwei- und dreistellige Nummern etwas kleiner, damit sie im Kreis bleiben
            let label = fs(st, "label");
            let k = match label.chars().count() { 0 | 1 => 0.55, 2 => 0.47, _ => 0.36 };
            text_at(cr, &label, p.0 * w, p.1 * h, d * k, (1.0, 1.0, 1.0, 1.0), true);
        }
        "card" => {
            let Some(r) = f4(st, "rect") else { return };
            let a = col(&{ let c = fs(st, "color"); if c.is_empty() { "#00c853".into() } else { c } });
            crate::annot::draw_card(cr, &fs(st, "text"), r[0] * w, r[1] * h, r[2] * w, fnum(st, "size", 0.02) * h, "", (a.0, a.1, a.2), true);
        }
        "text" => {
            let p = f4(st, "rect").map(|r| (r[0], r[1])).or_else(|| f2(st, "pos")).unwrap_or((0.1, 0.1));
            let size = fnum(st, "size", 0.03) * h;
            let hand = fs(st, "font") == "hand";
            let layout = pangocairo::functions::create_layout(cr);
            let mut fd = gtk::pango::FontDescription::from_string(if hand { "Caveat Bold" } else { "Sans Bold" });
            fd.set_absolute_size(size * gtk::pango::SCALE as f64);
            layout.set_font_description(Some(&fd));
            layout.set_text(&fs(st, "text"));
            if fs(st, "anchor") == "bc" { layout.set_alignment(gtk::pango::Alignment::Center); }
            let (tw, th) = layout.pixel_size();
            let (ox, oy) = text_origin(st, p, tw as f64, th as f64, w, h);
            let p = (ox / w, oy / h);
            let fill = fs(st, "fill");
            if !fill.is_empty() {
                let f = col(&fill);
                let pad = if hand { size * 0.6 } else { size * 0.3 };
                if hand {
                    // Notizzettel: weicher Schatten darunter
                    crate::ui::rounded_rect(cr, p.0 * w - pad + 3.0, p.1 * h - pad * 0.6 + 5.0, tw as f64 + pad * 2.0, th as f64 + pad * 1.2, size * 0.2);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.25);
                    let _ = cr.fill();
                }
                crate::ui::rounded_rect(cr, p.0 * w - pad, p.1 * h - pad * if hand { 0.6 } else { 0.5 }, tw as f64 + pad * 2.0, th as f64 + pad * if hand { 1.2 } else { 1.0 }, size * if hand { 0.2 } else { 0.25 });
                cr.set_source_rgba(f.0, f.1, f.2, f.3);
                let _ = cr.fill();
            }
            if hand {
                cr.move_to(p.0 * w, p.1 * h);
                cr.set_source_rgba(c.0, c.1, c.2, c.3);
                pangocairo::functions::show_layout(cr, &layout);
                return;
            }
            cr.move_to(p.0 * w, p.1 * h);
            pangocairo::functions::layout_path(cr, &layout);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
            cr.set_line_width((size * 0.12).max(2.0));
            let _ = cr.stroke();
            cr.move_to(p.0 * w, p.1 * h);
            cr.set_source_rgba(c.0, c.1, c.2, c.3);
            pangocairo::functions::show_layout(cr, &layout);
        }
        "icon" => {
            let (Some(p), Some(s)) = (f2(st, "pos"), icon_surface(&fs(st, "icon"))) else { return };
            let d = fnum(st, "size", 0.07) * h;
            let _ = cr.save();
            cr.translate(p.0 * w - d / 2.0, p.1 * h - d / 2.0);
            cr.scale(d / s.width() as f64, d / s.height() as f64);
            let _ = cr.set_source_surface(&s, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        "pointer" => {
            let Some(p) = f2(st, "pos") else { return };
            let r = fnum(st, "size", 0.012) * h;
            let g = cairo::RadialGradient::new(p.0 * w, p.1 * h, 0.0, p.0 * w, p.1 * h, r * 2.6);
            g.add_color_stop_rgba(0.0, c.0, c.1, c.2, 0.95);
            g.add_color_stop_rgba(0.35, c.0, c.1, c.2, 0.75);
            g.add_color_stop_rgba(1.0, c.0, c.1, c.2, 0.0);
            let _ = cr.set_source(&g);
            cr.arc(p.0 * w, p.1 * h, r * 2.6, 0.0, 2.0 * std::f64::consts::PI);
            let _ = cr.fill();
        }
        _ => {}
    }
}

fn text_at(cr: &cairo::Context, t: &str, cx: f64, cy: f64, size: f64, c: (f64, f64, f64, f64), bold: bool) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = gtk::pango::FontDescription::from_string(if bold { "Sans Bold" } else { "Sans" });
    fd.set_absolute_size(size.max(4.0) * gtk::pango::SCALE as f64);
    layout.set_font_description(Some(&fd));
    layout.set_text(t);
    let (tw, th) = layout.pixel_size();
    cr.move_to(cx - tw as f64 / 2.0, cy - th as f64 / 2.0);
    cr.set_source_rgba(c.0, c.1, c.2, c.3);
    pangocairo::functions::show_layout(cr, &layout);
}

// ---------------------------------------------------------------------------------------------
// Zustand der Ebene

struct Board {
    opts: RefCell<Opts>,
    tool: Cell<Tool>,
    icon: RefCell<String>,
    objects: RefCell<Vec<(String, Value)>>,
    preview: RefCell<Option<Value>>,
    next: Cell<u32>,
    number: Cell<u32>,
    drawing: Cell<bool>,
    /// Fenster der Zeichenebene (Aufnahme) oder die Fläche selbst (Editor)
    canvas: gtk::Widget,
    area: gtk::DrawingArea,
    /// Fenster der Leiste (Aufnahme) oder die Leiste selbst (Editor)
    bar: gtk::Widget,
    /// im Editor eingebettet statt als eigene Ebene über dem Bildschirm
    embedded: bool,
    /// Editor: wo der Monitor (0..1) auf der Fläche liegt und was sichtbar ist (x, y, b, h in Pixeln)
    view_fn: RefCell<Option<Box<dyn Fn() -> ([f64; 4], [f64; 4])>>>,
    /// Editor: Bearbeiten beenden
    on_exit: RefCell<Option<Rc<dyn Fn()>>>,
    /// Editor: Rückgängig/Wiederholen übernimmt der Editor
    host_undo: RefCell<Option<Rc<dyn Fn(bool)>>>,
    draw_btn: gtk::ToggleButton,
    tool_btns: RefCell<Vec<(Tool, gtk::ToggleButton)>>,
    color_area: gtk::DrawingArea,
    width_btn: gtk::Button,
    last_pointer: Cell<i64>,
    marker_color: RefCell<String>,
    /// Klicks für die Ringe: x, y (0..1), Zeitpunkt in ms
    clicks: RefCell<Vec<(f64, f64, i64)>>,
    show_clicks: Cell<bool>,
    /// Text, der gerade direkt auf der Fläche getippt wird
    edit: RefCell<Option<Edit>>,
    /// Baustein oder Symbol, das gerade aus der Leiste gezogen wird: Art und Stelle (0..1)
    drop_hint: RefCell<Option<(String, (f64, f64))>>,
    /// letzter Klick (Zeit in ms, x, y) für Doppelklicks
    last_click: Cell<(i64, f64, f64)>,
    /// Nummer des laufenden Abschnitts
    section: Cell<u32>,
    /// nächste Nummer selbst gewählt (dann zählt sie von dort weiter, ohne dass der Editor sie neu bestimmt)
    number_manual: Cell<bool>,
    /// Knöpfe 1 bis 20 im Feld „Nummer“
    num_btns: RefCell<Vec<(u32, gtk::Button)>>,
    /// Verweis auf sich selbst (für Aufrufe, die ein Rc brauchen)
    me: RefCell<std::rc::Weak<Board>>,
    /// Auswahl-Werkzeug
    sel: RefCell<Vec<String>>,
    /// mit einem Zeichenwerkzeug ein vorhandenes Element gegriffen (Ziehen verschiebt es)
    grab: Cell<bool>,
    /// Zahl einer gewählten Nummer wird gerade getippt
    relabel: RefCell<Option<Relabel>>,
    gesture: RefCell<Gesture>,
    guides: RefCell<Vec<[f64; 4]>>,
    rubber: RefCell<Option<[f64; 4]>>,
    merge_hint: RefCell<Option<(String, f64)>>,
    undo_stack: RefCell<Vec<Vec<(String, Value)>>>,
    redo_stack: RefCell<Vec<Vec<(String, Value)>>>,
    /// bei Sammeländerungen keine eigenen Rückgängig-Schritte
    quiet: Cell<bool>,
    grid: Cell<bool>,
}

/// Was gerade bearbeitet wird
#[derive(Clone, Debug)]
#[allow(dead_code)]
enum EditTarget {
    /// neuer Text an dieser Stelle (oben links, 0..1)
    NewText((f64, f64)),
    /// vorhandener Text
    Text(String),
    /// Zeile einer Projektkarte: Karte, Eintrag, Vorsatz („# “, „[ ] “ …), Art, neu eingefügt
    Card { id: String, item: usize, prefix: String, kind: String, new: bool },
}

#[derive(Clone, Debug)]
struct Edit {
    target: EditTarget,
    text: String,
    /// Schreibmarke (Byte, immer auf einer Zeichengrenze)
    caret: usize,
    /// Karte vor der Bearbeitung (Text, Rahmen), zum Abbrechen und für Rückgängig
    orig: Option<(String, Value)>,
    /// Strg+A: alles markiert, Tippen ersetzt den ganzen Text
    all: bool,
}

/// Kartenzeile zerlegen: Vorsatz, Inhalt, Art
fn split_line(l: &str) -> (String, String, &'static str) {
    for (p, k) in [("## ", "head"), ("# ", "head"), ("[ ] ", "task"), ("[x] ", "task"), ("[X] ", "task"), ("- ", "note"), ("-> ", "con")] {
        if let Some(r) = l.strip_prefix(p) { return (p.to_string(), r.to_string(), k); }
    }
    if l == "[ ]" || l == "[x]" { return (format!("{l} "), String::new(), "task"); }
    for (p, k) in [("Bild:", "img"), ("Video:", "vid"), ("Datei:", "file"), ("Link:", "link"), ("Farben:", "col"), ("Farbe:", "col")] {
        if l.len() >= p.len() && l.is_char_boundary(p.len()) && l[..p.len()].eq_ignore_ascii_case(p) {
            return (format!("{} ", &l[..p.len()]), l[p.len()..].trim_start().to_string(), k);
        }
    }
    (String::new(), l.to_string(), "note")
}

/// Platzhalter, solange eine neue Zeile noch leer ist (damit die Karte Platz für sie hat)
fn placeholder(kind: &str) -> &'static str {
    match kind { "head" => "Überschrift", "task" => "Aufgabe", "link" => "https://", "col" => "#39ff14", "con" => "Kartentitel", "card" => "Projektkarte", _ => "Notiz" }
}
/// Vorsatz einer neuen Zeile dieser Art
fn prefix_of(kind: &str, has_title: bool) -> &'static str {
    match kind { "head" => if has_title { "## " } else { "# " }, "task" => "[ ] ", "img" => "Bild: ", "vid" => "Video: ", "file" => "Datei: ", "link" => "Link: ", "col" => "Farben: ", "con" => "-> ", _ => "" }
}

thread_local! {
    /// Im Editor: Empfänger der Änderungen statt der Standardausgabe
    static SINK: RefCell<Option<Rc<dyn Fn(&Value)>>> = RefCell::new(None);
    /// Zähler der Zeichenflächen im Editor (eine beendete löst nicht den Empfänger der nächsten)
    static SINK_GEN: Cell<u64> = const { Cell::new(0) };
}

fn emit(v: &Value) {
    if let Some(s) = SINK.with(|s| s.borrow().clone()) { s(v); return; }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn now_ms() -> i64 { glib::monotonic_time() / 1000 }

impl Board {
    fn size(&self) -> (f64, f64) { let v = self.view().0; (v[2].max(1.0), v[3].max(1.0)) }
    /// Lage des Monitors auf der Fläche und sichtbarer Bereich (Pixel der Fläche)
    fn view(&self) -> ([f64; 4], [f64; 4]) {
        if let Some(f) = self.view_fn.borrow().as_ref() { return f(); }
        let r = [0.0, 0.0, self.area.width().max(1) as f64, self.area.height().max(1) as f64];
        (r, r)
    }
    /// Rückgängig: im Editor über dessen Verlauf, sonst der eigene
    fn do_undo(&self, redo: bool) {
        let h = self.host_undo.borrow().clone();
        match h { Some(h) => h(redo), None => if redo { self.redo() } else { self.undo() } }
    }
    fn new_id(&self) -> String { let n = self.next.get(); self.next.set(n + 1); format!("{}w{n}", self.opts.borrow().prefix) }
    fn width(&self) -> f64 { WIDTHS[self.opts.borrow().width.min(WIDTHS.len() - 1)].0 }
    fn color(&self) -> String { self.opts.borrow().color.clone() }
    fn monitor(&self) -> String { self.opts.borrow().monitor.clone() }

    fn add(self: &Rc<Self>, mut st: Map<String, Value>) -> String {
        if !self.quiet.get() && st.get("type").and_then(|t| t.as_str()) != Some("pointer") { self.push_undo(); }
        let id = self.new_id();
        st.insert("id".into(), json!(id));
        if !self.monitor().is_empty() { st.insert("monitor".into(), json!(self.monitor())); }
        let mut line = Map::new();
        line.insert("op".into(), json!("add"));
        for (k, v) in &st { line.insert(k.clone(), v.clone()); }
        emit(&Value::Object(line));
        let is_pointer = matches!(st.get("type").and_then(|t| t.as_str()), Some("pointer") | Some("card"));
        self.objects.borrow_mut().push((id.clone(), Value::Object(st)));
        self.area.queue_draw();
        // automatisch ausblenden (nicht für den Zeiger, der verschwindet ohnehin)
        let fade = self.opts.borrow().fade;
        if fade > 0.0 && !is_pointer {
            let b = Rc::downgrade(self);
            let i = id.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis((fade * 1000.0) as u64), move || { if let Some(b) = b.upgrade() { b.remove(&i); } });
        }
        id
    }
    /// Objekt verschieben und der Zeichenebene melden
    fn shift_and_emit(&self, id: &str, dx: f64, dy: f64) {
        let fields = {
            let mut objs = self.objects.borrow_mut();
            let Some(o) = objs.iter_mut().find(|o| o.0 == id) else { return };
            shift_obj(&mut o.1, dx, dy)
        };
        if !fields.is_empty() { self.update(id, fields); }
    }
    /// oberstes Objekt unter dem Punkt (für Verschieben)
    fn hit(&self, p: (f64, f64)) -> Option<String> {
        let objs = self.objects.borrow();
        objs.iter().rev().find(|(_, st)| {
            let Some(r) = obj_bbox(st) else { return false };
            let m = 0.008;
            p.0 >= r[0] - m && p.0 <= r[0] + r[2] + m && p.1 >= r[1] - m && p.1 <= r[1] + r[3] + m
        }).map(|o| o.0.clone())
    }
    /// Element genau unter dem Punkt (oberstes zuerst): Linien, Pfeile und leere Rahmen nur auf dem Strich,
    /// Texte, Nummern, Symbole, Karten und gefüllte Formen auf ihrer Fläche. Für Klicks mit Zeichenwerkzeugen.
    fn grab_hit(&self, p: (f64, f64)) -> Option<String> {
        let (w, h) = self.size();
        AREA_PX.with(|a| a.set((w, h)));
        let (px, py) = (p.0 * w, p.1 * h);
        let tol = 9.0;
        let objs = self.objects.borrow();
        objs.iter().rev().filter(|o| fs(&o.1, "type") != "pointer").find(|(_, st)| {
            let ty = fs(st, "type");
            let fill = fs(st, "fill");
            let filled = matches!(ty.as_str(), "rect" | "ellipse") && !fill.is_empty() && col(&fill).3 > 0.0;
            if matches!(ty.as_str(), "text" | "marker" | "icon" | "card" | "blur") || filled {
                let Some(r) = obj_bbox(st) else { return false };
                let m = if ty == "text" { 6.0 } else { 3.0 };
                if ty == "ellipse" {
                    let (cx, cy, rx, ry) = ((r[0] + r[2] / 2.0) * w, (r[1] + r[3] / 2.0) * h, (r[2] * w / 2.0).max(1.0), (r[3] * h / 2.0).max(1.0));
                    return ((px - cx) / rx).powi(2) + ((py - cy) / ry).powi(2) <= 1.0;
                }
                return px >= r[0] * w - m && px <= (r[0] + r[2]) * w + m && py >= r[1] * h - m && py <= (r[1] + r[3]) * h + m;
            }
            // sonst: das Element in ein kleines Bild um den Punkt zeichnen und nachsehen, ob dort etwas ist
            let Some(r) = obj_bbox(st) else { return false };
            // gebogene Pfeile wölben sich aus ihrem Rahmen heraus
            let bulge = match (f2(st, "from"), f2(st, "to")) { (Some(a), Some(b)) => fnum(st, "curve", 0.0).abs() * ((b.0 - a.0) * w).hypot((b.1 - a.1) * h) * 0.1, _ => 0.0 };
            let pad = tol + (fnum(st, "width", 0.005) * h).max(1.5) * 3.5 + bulge + if fs(st, "style") == "hand" { 8.0 } else { 0.0 };
            if px < r[0] * w - pad || px > (r[0] + r[2]) * w + pad || py < r[1] * h - pad || py > (r[1] + r[3]) * h + pad { return false; }
            let n = (tol * 2.0) as i32 + 1;
            let Ok(mut img) = cairo::ImageSurface::create(cairo::Format::A8, n, n) else { return false };
            {
                let Ok(cr) = cairo::Context::new(&img) else { return false };
                cr.translate(tol - px, tol - py);
                draw_object(&cr, st, w, h);
            }
            img.flush();
            let stride = img.stride() as usize;
            let Ok(data) = img.data() else { return false };
            (0..n as usize).any(|y| (0..n as usize).any(|x| {
                let (dx, dy) = (x as f64 - tol, y as f64 - tol);
                dx * dx + dy * dy <= tol * tol && data[y * stride + x] > 40
            }))
        }).map(|o| o.0.clone())
    }
    /// Eimer: Kreis oder Rahmen unter dem Punkt mit der aktuellen Farbe füllen
    /// (nochmal = Füllung weg); `border` setzt stattdessen Umrandung und Stärke
    fn fill_at(&self, p: (f64, f64), border: bool) {
        let hit = {
            let objs = self.objects.borrow();
            objs.iter().rev().find(|(_, st)| {
                let ty = fs(st, "type");
                let Some(r) = f4(st, "rect") else { return false };
                if ty == "rect" || ty == "card" {
                    ty == "rect" && p.0 >= r[0] && p.0 <= r[0] + r[2] && p.1 >= r[1] && p.1 <= r[1] + r[3]
                } else if ty == "ellipse" {
                    let (cx, cy, rx, ry) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, (r[2] / 2.0).max(1e-4), (r[3] / 2.0).max(1e-4));
                    ((p.0 - cx) / rx).powi(2) + ((p.1 - cy) / ry).powi(2) <= 1.0
                } else { false }
            }).map(|(id, st)| (id.clone(), fs(st, "fill")))
        };
        let Some((id, old)) = hit else { return };
        self.push_undo();
        let mut m = Map::new();
        let c = self.color();
        if border {
            m.insert("color".into(), json!(c));
            m.insert("width".into(), json!(self.width()));
        } else {
            let k = crate::model::parse_color(&c);
            let fill = crate::model::color_hex(k.0, k.1, k.2, 0.45);
            m.insert("fill".into(), json!(if old.eq_ignore_ascii_case(&fill) { "#00000000".to_string() } else { fill }));
        }
        self.update(&id, m);
    }

    fn update(&self, id: &str, fields: Map<String, Value>) {
        let mut objs = self.objects.borrow_mut();
        let Some(o) = objs.iter_mut().find(|o| o.0 == id) else { return };
        if let Some(m) = o.1.as_object_mut() { for (k, v) in &fields { m.insert(k.clone(), v.clone()); } }
        let mut line = Map::new();
        line.insert("op".into(), json!("update"));
        line.insert("id".into(), json!(id));
        for (k, v) in fields { line.insert(k, v); }
        emit(&Value::Object(line));
        drop(objs);
        self.area.queue_draw();
    }
    fn remove(&self, id: &str) {
        if !self.quiet.get() && self.objects.borrow().iter().any(|o| o.0 == id && fs(&o.1, "type") != "pointer") { self.push_undo(); }
        self.sel.borrow_mut().retain(|x| x != id);
        let mut objs = self.objects.borrow_mut();
        let Some(i) = objs.iter().position(|o| o.0 == id) else { return };
        objs.remove(i);
        drop(objs);
        emit(&json!({"op": "remove", "id": id}));
        self.area.queue_draw();
    }
    fn clear(&self) {
        self.push_undo();
        self.sel.borrow_mut().clear();
        self.objects.borrow_mut().clear();
        self.number_manual.set(false);
        self.set_number(1, false);
        let mut line = json!({"op": "clear"});
        if !self.monitor().is_empty() { line["monitor"] = json!(self.monitor()); }
        emit(&line);
        self.area.queue_draw();
    }

    fn set_drawing(&self, on: bool) {
        self.drawing.set(on);
        if self.draw_btn.is_active() != on { self.draw_btn.set_active(on); }
        if let Some(win) = self.canvas.downcast_ref::<gtk::Window>() {
            // Durchklicken: ohne Zeichenmodus nimmt die Ebene keine Maus an
            if let Some(s) = win.surface() {
                if on {
                    s.set_input_region(None);
                } else {
                    s.set_input_region(Some(&cairo::Region::create()));
                }
            }
            // im Zeichenmodus bekommt die Fläche alle Tasten (Esc, Strg+Z, Text tippen)
            if ls::available() { ls::keyboard(wptr(win), if on { ls::KB_EXCLUSIVE } else { ls::KB_NONE }); }
        } else if on {
            self.area.grab_focus();
        }
        if !on && self.edit.borrow().is_some() {
            let me = self.me.borrow().upgrade();
            match me { Some(b) => b.commit_edit(false), None => self.cancel_edit() }
        }
        // im Editor heißt „Zeichnen aus“: Bearbeiten beenden
        if !on && self.embedded {
            if let Some(f) = self.on_exit.borrow().clone() { glib::idle_add_local_once(move || f()); }
        }
        self.area.queue_draw();
    }

    /// Nächste Nummer setzen; `manual` = vom Benutzer gewählt (Feld „Nummer“ oder Zifferntaste)
    fn set_number(&self, n: u32, manual: bool) {
        let n = n.clamp(1, 999);
        self.number.set(n);
        if manual { self.number_manual.set(true); }
        for (k, b) in self.num_btns.borrow().iter() {
            if *k == n { b.add_css_class("wb-cur"); } else { b.remove_css_class("wb-cur"); }
        }
        if let Some((_, b)) = self.tool_btns.borrow().iter().find(|x| x.0 == Tool::Number) {
            b.set_tooltip_text(Some(&format!("Nummer, als Nächstes {n} (N; Ziffern 1–9, 0 = 10 wählen die nächste)")));
        }
    }

    /// Gewählte Nummer: Ziffer tippen ändert ihre Zahl (mehrere Ziffern kurz nacheinander = mehrstellig)
    fn relabel_digit(self: &Rc<Self>, id: &str, d: u32) {
        let now = now_ms();
        let cont = matches!(self.relabel.borrow().as_ref(), Some(x) if x.id == id && now - x.t < 1200 && x.buf.len() < 3);
        if !cont {
            self.relabel_finish();
            let orig = self.get(id).map(|v| fs(&v, "label")).unwrap_or_default();
            self.push_undo();
            *self.relabel.borrow_mut() = Some(Relabel { id: id.to_string(), buf: String::new(), orig, t: now });
        }
        let label = {
            let mut r = self.relabel.borrow_mut();
            let Some(x) = r.as_mut() else { return };
            if let Some(c) = char::from_digit(d, 10) { x.buf.push(c); }
            x.t = now;
            label_of(&x.buf)
        };
        let mut m = Map::new();
        m.insert("label".into(), json!(label));
        self.update(id, m);
        // nach einer kurzen Pause abschließen (dann tauscht eine gleiche Nummer ihre Zahl)
        let w = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(1250), move || {
            let Some(b) = w.upgrade() else { return };
            let due = b.relabel.borrow().as_ref().map(|x| now_ms() - x.t >= 1200).unwrap_or(false);
            if due { b.relabel_finish(); }
        });
    }
    /// Getippte Zahl übernehmen: Gibt es die neue Zahl schon, bekommt diese Nummer die alte Zahl (Tausch)
    fn relabel_finish(&self) {
        let Some(x) = self.relabel.borrow_mut().take() else { return };
        let label = label_of(&x.buf);
        if label == x.orig { return; }
        self.swap_number(&x.id, &label, &x.orig);
    }
    /// Zahl einer Nummer direkt setzen (Feld „Nummer“ bei gewählter Nummer)
    fn relabel_to(&self, id: &str, label: &str) {
        let orig = self.get(id).map(|v| fs(&v, "label")).unwrap_or_default();
        if orig == label { return; }
        self.push_undo();
        let mut m = Map::new();
        m.insert("label".into(), json!(label));
        self.update(id, m);
        self.swap_number(id, label, &orig);
    }
    fn swap_number(&self, id: &str, label: &str, orig: &str) {
        let other = self.objects.borrow().iter().find(|o| o.0 != id && fs(&o.1, "type") == "marker" && fs(&o.1, "label") == label).map(|o| o.0.clone());
        if let (Some(o), false) = (other, orig.is_empty()) {
            let mut m = Map::new();
            m.insert("label".into(), json!(orig));
            self.update(&o, m);
        }
        // nächste Nummer: nach der höchsten (wenn nicht selbst gewählt)
        if !self.number_manual.get() {
            let max = self.objects.borrow().iter().filter(|o| fs(&o.1, "type") == "marker").filter_map(|o| fs(&o.1, "label").parse::<u32>().ok()).max().unwrap_or(0);
            self.set_number(max + 1, false);
        }
    }
    /// einzelne gewählte Nummer
    fn selected_marker(&self) -> Option<String> {
        let s = self.sel.borrow();
        if s.len() != 1 { return None; }
        self.get(&s[0]).filter(|v| fs(v, "type") == "marker").map(|_| s[0].clone())
    }

    fn select_tool(&self, t: Tool) {
        if self.edit.borrow().is_some() { if let Some(b) = self.me.borrow().upgrade() { b.commit_edit(false); } }
        self.tool.set(t);
        for (k, b) in self.tool_btns.borrow().iter() { if (*k == t) != b.is_active() { b.set_active(*k == t); } }
        if !self.drawing.get() { self.set_drawing(true); }
    }

    fn place_bar(&self) {
        if self.embedded {
            let o = self.opts.borrow();
            self.bar.set_halign(if o.right { gtk::Align::End } else { gtk::Align::Start });
            self.bar.set_valign(gtk::Align::Start);
            self.bar.set_margin_top(o.top.max(0));
            self.bar.set_margin_start(10);
            self.bar.set_margin_end(10);
            return;
        }
        if !ls::available() { return; }
        let Some(win) = self.bar.downcast_ref::<gtk::Window>() else { return };
        let w = wptr(win);
        // Die gemerkte Höhe stammt evtl. von einem größeren Monitor: Leiste immer ganz in den Bildschirm holen
        // (ein 4K-Monitor mit Skalierung 2 ist nur 1080 Punkte hoch, die Leiste etwa 670)
        let screen_h = { let h = self.canvas.height(); if h > 100 { h } else { monitor_height(&self.opts.borrow().monitor).unwrap_or(0) } };
        if screen_h > 0 {
            let (_, bar_h, _, _) = self.bar.measure(gtk::Orientation::Vertical, -1);
            let max_top = (screen_h - bar_h.max(self.bar.height()) - 10).max(0);
            let mut o = self.opts.borrow_mut();
            o.top = o.top.clamp(0, max_top);
        }
        let o = self.opts.borrow();
        ls::anchor(w, ls::EDGE_LEFT, !o.right);
        ls::anchor(w, ls::EDGE_RIGHT, o.right);
        ls::anchor(w, ls::EDGE_TOP, true);
        ls::margin(w, ls::EDGE_TOP, o.top.max(0));
        ls::margin(w, if o.right { ls::EDGE_RIGHT } else { ls::EDGE_LEFT }, 10);
    }

    /// Zeiger, Pfeil, Rahmen … aus einer Ziehbewegung (normalisierte Koordinaten)
    fn shape_from_drag(&self, t: Tool, a: (f64, f64), b: (f64, f64), pts: &[(f64, f64)]) -> Option<Map<String, Value>> {
        let r5 = |v: f64| (v * 100000.0).round() / 100000.0;
        let mut m = Map::new();
        let col = self.color();
        match t {
            Tool::Arrow => {
                if ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt() < 0.01 { return None; }
                m.insert("type".into(), json!("arrow"));
                m.insert("from".into(), json!([r5(a.0), r5(a.1)]));
                m.insert("to".into(), json!([r5(b.0), r5(b.1)]));
                // leicht gebogen, Bogen nach oben
                m.insert("curve".into(), json!(if b.0 >= a.0 { -0.18 } else { 0.18 }));
            }
            Tool::Rect | Tool::Ellipse => {
                let (x, y, w, h) = (a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs());
                if w < 0.005 && h < 0.005 { return None; }
                m.insert("type".into(), json!(if t == Tool::Rect { "rect" } else { "ellipse" }));
                m.insert("rect".into(), json!([r5(x), r5(y), r5(w), r5(h)]));
                if t == Tool::Ellipse { m.insert("style".into(), json!("hand")); } else { m.insert("radius".into(), json!(0.08)); }
            }
            Tool::Pen | Tool::Marker => {
                if pts.is_empty() { return None; }
                m.insert("type".into(), json!("pen"));
                m.insert("points".into(), Value::Array(pts.iter().map(|p| json!([r5(p.0), r5(p.1)])).collect()));
                if t == Tool::Marker {
                    // Textmarker: breit und durchscheinend
                    let c = crate::model::parse_color(&self.marker_color.borrow());
                    m.insert("color".into(), json!(crate::model::color_hex(c.0, c.1, c.2, 0.4)));
                    m.insert("width".into(), json!(r5(self.width() * 4.0)));
                    return Some(m);
                }
            }
            _ => return None,
        }
        m.insert("color".into(), json!(col));
        m.insert("width".into(), json!(r5(self.width())));
        Some(m)
    }
}

// ---------------------------------------------------------------------------------------------
// Prozess

/// Aussehen der Leiste und der Felder (einmal je Anzeige); `overlay`: eigene Ebene über dem Bildschirm
fn install_css(overlay: bool) {
    thread_local! { static DONE: Cell<bool> = const { Cell::new(false) }; }
    if DONE.with(|d| d.replace(true)) { return; }
    let css = gtk::CssProvider::new();
    let text = String::from(".wb-canvas, .wb-canvas > * { background: transparent; }
        .wb-bar { background: rgba(6,21,29,0.94); border-radius: 12px; border: 1px solid rgba(0,230,118,0.35); padding: 6px 4px; }
        .wb-bar button { min-width: 28px; min-height: 26px; padding: 2px; border-radius: 8px; background: transparent; color: #f5f8fa; border: none; box-shadow: none; }
        .wb-bar button:hover { background: rgba(255,255,255,0.08); }
        .wb-bar button:checked { background: #00e676; color: #041318; }
        .wb-bar .wb-on:checked { background: #ff3d3d; color: #ffffff; }
        popover .wb-head { font-weight: 700; color: #f5f8fa; }
        popover .wb-dim { color: rgba(245,248,250,0.65); }
        popover .wb-primary { background: #00c853; color: #041318; font-weight: 700; }
        .wb-grip { color: rgba(245,248,250,0.5); }
        .wb-sep { background: rgba(255,255,255,0.12); min-height: 1px; margin: 4px 6px; }
        popover contents { background: #06151d; color: #f5f8fa; }
        .wb-panelbox { background: #06151d; color: #f5f8fa; border: 1px solid rgba(255,255,255,0.14); border-radius: 10px; padding: 10px; }
        .wb-panelbox .wb-head { font-weight: 700; color: #f5f8fa; }
        .wb-panelbox .wb-dim { color: rgba(245,248,250,0.65); }
        .wb-panelbox button { background: rgba(255,255,255,0.06); color: #f5f8fa; border: 1px solid rgba(255,255,255,0.14); border-radius: 8px; box-shadow: none; }
        .wb-panelbox button:hover { background: rgba(0,230,118,0.16); }
        .wb-panelbox button.wb-cur { background: #00e676; color: #041318; font-weight: 700; border-color: #00e676; }
        .wb-panelbox button.flat { background: transparent; border: none; color: #f5f8fa; min-width: 22px; padding: 0 4px; }
        .wb-panelbox button.flat:disabled { color: rgba(245,248,250,0.18); }
        .wb-panelbox checkbutton { color: #f5f8fa; }
        .wb-panelbox button.wb-mode { background: rgba(255,255,255,0.06); color: #f5f8fa; border-radius: 8px; }
        .wb-panelbox button.wb-mode:checked { background: #00e676; color: #041318; font-weight: 700; }
        .wb-panelbox entry { background: #041318; color: #f5f8fa; border: 1px solid rgba(0,230,118,0.45); border-radius: 8px; }
        .wb-panelbox .wb-tile { background: rgba(255,255,255,0.06); border: 1px solid rgba(255,255,255,0.12); border-radius: 8px; padding: 5px 8px; }
        .wb-panelbox .wb-tile:hover { background: rgba(0,230,118,0.18); border-color: rgba(0,230,118,0.6); }
        .wb-panelbox .wb-primary { background: #00c853; color: #041318; font-weight: 700; }
        window.wb-panel { background: #06151d; color: #f5f8fa; border: 1px solid rgba(255,255,255,0.14); border-radius: 10px; }
        .wb-panel .wb-head { font-weight: 700; color: #f5f8fa; }
        .wb-panel .wb-dim { color: rgba(245,248,250,0.65); }
        .wb-panel .wb-primary { background: #00c853; color: #041318; font-weight: 700; }");
    // im Editor nicht alle Aufklapp-Menüs umfärben
    let text = if overlay { text } else { text.replace("popover contents { background: #06151d; color: #f5f8fa; }", "") };
    css.load_from_data(&text);
    if let Some(d) = gdk::Display::default() { gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION); }
}

/// Fläche, Leiste und Felder bauen. `host`: Fenster der Ebene und der Leiste (Aufnahme);
/// None: eingebettet im Editor (Fläche und Leiste kommen in dessen Vorschau)
fn build(opts: Opts, host: Option<(gtk::Window, gtk::Window)>) -> Rc<Board> {
    let embedded = host.is_none();
    let area = gtk::DrawingArea::new();
    area.set_hexpand(true);
    area.set_vexpand(true);
    let canvas: gtk::Widget = match &host {
        Some((c, _)) => { c.set_child(Some(&area)); c.clone().upcast() }
        None => { area.set_focusable(true); area.clone().upcast() }
    };
    // ---- Werkzeugleiste (senkrecht)
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.add_css_class("wb-bar");
    let grip = gtk::DrawingArea::new();
    grip.set_content_width(30);
    grip.set_content_height(14);
    grip.add_css_class("wb-grip");
    grip.set_tooltip_text(Some("Ziehen: Leiste nach oben oder unten schieben, weit zur Seite ziehen: an die andere Seite andocken"));
    grip.set_cursor_from_name(Some("grab"));
    grip.set_draw_func(|w, cr, width, _| {
        let c = w.color();
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
        for i in 0..3 { for j in 0..2 { cr.arc(width as f64 / 2.0 - 4.0 + j as f64 * 8.0, 3.0 + i as f64 * 4.0, 1.3, 0.0, 6.3); let _ = cr.fill(); } }
    });
    col.append(&grip);
    let draw_btn = gtk::ToggleButton::new();
    draw_btn.add_css_class("wb-on");
    draw_btn.set_child(Some(&crate::ui::icons::widget("pen", 18)));
    draw_btn.set_tooltip_text(Some("Zeichnen an/aus (Esc schaltet aus, dann klickt die Maus wieder durch)"));
    col.append(&draw_btn);
    let sep = || { let s = gtk::Box::new(gtk::Orientation::Horizontal, 0); s.add_css_class("wb-sep"); s };
    col.append(&sep());
    let mut tool_btns = Vec::new();
    let group: Option<gtk::ToggleButton> = None;
    let mut first: Option<gtk::ToggleButton> = group;
    for (t, icon, name, key) in Tool::ALL {
        let b = gtk::ToggleButton::new();
        b.set_child(Some(&crate::ui::icons::widget(icon, 18)));
        b.set_tooltip_text(Some(&format!("{name} ({key})")));
        if let Some(f) = &first { b.set_group(Some(f)); } else { first = Some(b.clone()); }
        col.append(&b);
        tool_btns.push((t, b));
    }
    col.append(&sep());
    // Farbe
    let color_btn = gtk::Button::new();
    let color_area = gtk::DrawingArea::new();
    color_area.set_content_width(18);
    color_area.set_content_height(18);
    color_btn.set_child(Some(&color_area));
    color_btn.set_tooltip_text(Some("Farbe"));
    col.append(&color_btn);
    let width_btn = gtk::Button::new();
    width_btn.set_tooltip_text(Some("Strichstärke wählen"));
    col.append(&width_btn);
    col.append(&sep());
    let card_btn = gtk::Button::new();
    card_btn.set_child(Some(&crate::ui::icons::widget("card", 18)));
    card_btn.set_tooltip_text(Some("Bausteine: Projektkarte, Überschrift, Notiz, To-do, Bild, Link … in eine Karte ziehen"));
    col.append(&card_btn);
    let section_btn = gtk::Button::new();
    section_btn.set_child(Some(&crate::ui::icons::widget("next", 18)));
    section_btn.set_tooltip_text(Some("Neuer Abschnitt: Tafel leeren und neu anfangen (im Editor eine Kapitelmarke)"));
    col.append(&section_btn);
    let undo_btn = gtk::Button::new();
    undo_btn.set_child(Some(&crate::ui::icons::widget("undo", 18)));
    undo_btn.set_tooltip_text(Some("Rückgängig (Strg+Z, wiederholen: Strg+Y)"));
    col.append(&undo_btn);
    let clear_btn = gtk::Button::new();
    clear_btn.set_child(Some(&crate::ui::icons::widget("delete", 18)));
    clear_btn.set_tooltip_text(Some("Alles entfernen (Entf löscht nur die Auswahl)"));
    col.append(&clear_btn);
    let side_btn = gtk::Button::new();
    side_btn.set_child(Some(&crate::ui::icons::widget("side", 18)));
    side_btn.set_tooltip_text(Some("Leiste auf die andere Seite"));
    col.append(&side_btn);
    let bar_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar_row.set_valign(gtk::Align::Start);
    bar_row.append(&col);
    let bar: gtk::Widget = match &host {
        Some((_, b)) => { b.set_child(Some(&bar_row)); b.clone().upcast() }
        None => bar_row.clone().upcast(),
    };

    let board = Rc::new(Board {
        opts: RefCell::new(opts.clone()),
        tool: Cell::new(Tool::Arrow),
        icon: RefCell::new("ws-warning".into()),
        objects: RefCell::new(Vec::new()),
        preview: RefCell::new(None),
        next: Cell::new(1),
        number: Cell::new(1),
        drawing: Cell::new(false),
        canvas: canvas.clone(),
        area: area.clone(),
        bar: bar.clone(),
        embedded,
        view_fn: RefCell::new(None),
        on_exit: RefCell::new(None),
        host_undo: RefCell::new(None),
        draw_btn: draw_btn.clone(),
        tool_btns: RefCell::new(tool_btns.clone()),
        color_area: color_area.clone(),
        width_btn: width_btn.clone(),
        last_pointer: Cell::new(0),
        marker_color: RefCell::new(MARKERS[0].0.to_string()),
        clicks: RefCell::new(Vec::new()),
        show_clicks: Cell::new(true),
        edit: RefCell::new(None),
        drop_hint: RefCell::new(None),
        last_click: Cell::new((0, 0.0, 0.0)),
        section: Cell::new(1),
        number_manual: Cell::new(false),
        num_btns: RefCell::new(Vec::new()),
        me: RefCell::new(std::rc::Weak::new()),
        sel: RefCell::new(Vec::new()),
        grab: Cell::new(false),
        relabel: RefCell::new(None),
        gesture: RefCell::new(Gesture::None),
        guides: RefCell::new(Vec::new()),
        rubber: RefCell::new(None),
        merge_hint: RefCell::new(None),
        undo_stack: RefCell::new(Vec::new()),
        redo_stack: RefCell::new(Vec::new()),
        quiet: Cell::new(false),
        grid: Cell::new(true),
    });
    *board.me.borrow_mut() = Rc::downgrade(&board);
    for (t, b) in &tool_btns { if *t == Tool::Arrow { b.set_active(true); } }
    let set_width_label = {
        let bd = Rc::downgrade(&board);
        move || {
            if let Some(b) = bd.upgrade() {
                let i = b.opts.borrow().width.min(WIDTHS.len() - 1);
                let da = gtk::DrawingArea::new();
                da.set_content_width(18);
                da.set_content_height(18);
                let lw = [1.0, 2.0, 3.0, 4.5, 6.5][i];
                da.set_draw_func(move |w, cr, s, _| {
                    let c = w.color();
                    cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0);
                    cr.set_line_width(lw);
                    cr.set_line_cap(cairo::LineCap::Round);
                    cr.move_to(3.0, s as f64 / 2.0);
                    cr.line_to(s as f64 - 3.0, s as f64 / 2.0);
                    let _ = cr.stroke();
                });
                b.width_btn.set_child(Some(&da));
            }
        }
    };
    set_width_label();
    {
        let bd = Rc::downgrade(&board);
        color_area.set_draw_func(move |_, cr, w, h| {
            let Some(b) = bd.upgrade() else { return };
            let c = col_of(&b.color());
            cr.arc(w as f64 / 2.0, h as f64 / 2.0, 7.5, 0.0, 6.3);
            cr.set_source_rgba(c.0, c.1, c.2, 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.8);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
        });
    }
    fn col_of(s: &str) -> (f64, f64, f64, f64) { crate::model::parse_color(s) }
    // ---- Felder neben der Leiste: Farbe, Stärke, Neonstift, Symbole, Bausteine. Eigene Kästen im
    // Fenster der Leiste statt Aufklapp-Menüs (die bekamen unter Hyprland keine Klicks).
    let fly_rev = gtk::Revealer::new();
    fly_rev.set_transition_type(gtk::RevealerTransitionType::None);
    fly_rev.set_valign(gtk::Align::Start);
    let fly_stack = gtk::Stack::new();
    fly_stack.set_vhomogeneous(false);
    fly_stack.set_hhomogeneous(false);
    let fly_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    fly_box.add_css_class("wb-panelbox");
    fly_box.append(&fly_stack);
    fly_rev.set_child(Some(&fly_box));
    if opts.right { bar_row.prepend(&fly_rev); } else { bar_row.append(&fly_rev); }
    let open_fly: Rc<dyn Fn(&str, bool)> = {
        let (rev, st) = (fly_rev.clone(), fly_stack.clone());
        Rc::new(move |name: &str, toggle: bool| {
            if name.is_empty() { rev.set_reveal_child(false); return; }
            let same = rev.reveals_child() && st.visible_child_name().map(|n| n == name).unwrap_or(false);
            if same && toggle { rev.set_reveal_child(false); return; }
            st.set_visible_child_name(name);
            rev.set_reveal_child(true);
        })
    };
    let page = |title: &str, hint: &str| -> gtk::Box {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let l = gtk::Label::new(Some(title));
        l.add_css_class("wb-head");
        l.set_halign(gtk::Align::Start);
        b.append(&l);
        if !hint.is_empty() {
            let x = gtk::Label::new(Some(hint));
            x.add_css_class("wb-dim");
            x.set_wrap(true);
            x.set_xalign(0.0);
            x.set_max_width_chars(28);
            b.append(&x);
        }
        b
    };
    // Farbe
    {
        let pg = page("Farbe", "");
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        for (i, (c, name)) in COLORS.iter().enumerate() {
            let b = gtk::Button::new();
            b.add_css_class("flat");
            b.set_tooltip_text(Some(name));
            let da = gtk::DrawingArea::new();
            da.set_content_width(24);
            da.set_content_height(24);
            let cc = c.to_string();
            da.set_draw_func(move |_, cr, w, h| { let k = col_of(&cc); cr.arc(w as f64 / 2.0, h as f64 / 2.0, 10.5, 0.0, 6.3); cr.set_source_rgba(k.0, k.1, k.2, 1.0); let _ = cr.fill_preserve(); cr.set_source_rgba(1.0, 1.0, 1.0, 0.25); cr.set_line_width(1.0); let _ = cr.stroke(); });
            b.set_child(Some(&da));
            let (bd, of, cc) = (Rc::downgrade(&board), open_fly.clone(), c.to_string());
            b.connect_clicked(move |_| {
                if let Some(bd) = bd.upgrade() { bd.opts.borrow_mut().color = cc.clone(); bd.color_area.queue_draw(); emit(&json!({"op": "einstellung", "farbe": cc})); }
                of("", false);
            });
            grid.attach(&b, (i % 4) as i32, (i / 4) as i32, 1, 1);
        }
        pg.append(&grid);
        fly_stack.add_named(&pg, Some("farbe"));
        let of = open_fly.clone();
        color_btn.connect_clicked(move |_| of("farbe", true));
    }
    // Strichstärke
    {
        let pg = page("Strichstärke", "");
        for (i, (_, name)) in WIDTHS.iter().enumerate() {
            let b = gtk::Button::new();
            b.add_css_class("flat");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let da = gtk::DrawingArea::new();
            da.set_content_width(48);
            da.set_content_height(18);
            let lw = [1.0, 2.0, 3.0, 4.5, 6.5][i];
            da.set_draw_func(move |_, cr, w, h| {
                cr.set_source_rgba(0.96, 0.97, 0.98, 1.0);
                cr.set_line_width(lw);
                cr.set_line_cap(cairo::LineCap::Round);
                cr.move_to(4.0, h as f64 / 2.0);
                cr.line_to(w as f64 - 4.0, h as f64 / 2.0);
                let _ = cr.stroke();
            });
            row.append(&da);
            let l = gtk::Label::new(Some(name));
            l.set_xalign(0.0);
            row.append(&l);
            b.set_child(Some(&row));
            let (bd, swl, of) = (Rc::downgrade(&board), set_width_label.clone(), open_fly.clone());
            b.connect_clicked(move |_| {
                if let Some(b) = bd.upgrade() { b.opts.borrow_mut().width = i; emit(&json!({"op": "einstellung", "staerke": i})); }
                swl();
                of("", false);
            });
            pg.append(&b);
        }
        fly_stack.add_named(&pg, Some("breite"));
        let of = open_fly.clone();
        width_btn.connect_clicked(move |_| of("breite", true));
    }
    // Neonstift
    {
        let pg = page("Neonstift", "Farbe wählen, dann über Text oder Stellen ziehen.");
        for (c, name) in MARKERS {
            let b = gtk::Button::new();
            b.add_css_class("flat");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let da = gtk::DrawingArea::new();
            da.set_content_width(44);
            da.set_content_height(16);
            let cc = c.to_string();
            da.set_draw_func(move |_, cr, w, h| { let k = col_of(&cc); crate::ui::rounded_rect(cr, 0.0, 0.0, w as f64, h as f64, 4.0); cr.set_source_rgba(k.0, k.1, k.2, 0.8); let _ = cr.fill(); });
            row.append(&da);
            let l = gtk::Label::new(Some(name));
            l.set_xalign(0.0);
            row.append(&l);
            b.set_child(Some(&row));
            let (bd, of, cc) = (Rc::downgrade(&board), open_fly.clone(), c.to_string());
            b.connect_clicked(move |_| {
                if let Some(bd) = bd.upgrade() { *bd.marker_color.borrow_mut() = cc.clone(); bd.select_tool(Tool::Marker); }
                of("", false);
            });
            pg.append(&b);
        }
        fly_stack.add_named(&pg, Some("stift"));
    }
    // Symbole: auf die Fläche ziehen oder wählen und klicken
    {
        let pg = page("Symbole", "Auf die Fläche ziehen, oder anklicken und dann auf die Fläche klicken.");
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        for (i, (id, name, data)) in crate::sop::SYMBOLS.iter().enumerate() {
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 0);
            tile.add_css_class("wb-tile");
            tile.set_tooltip_text(Some(name));
            if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_static(data)) {
                let pic = gtk::Image::from_paintable(Some(&tex));
                pic.set_pixel_size(30);
                pic.set_can_target(false);
                tile.append(&pic);
            }
            let (bd, of, id2) = (Rc::downgrade(&board), open_fly.clone(), id.to_string());
            let click: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(bd) = bd.upgrade() { *bd.icon.borrow_mut() = id2.clone(); bd.select_tool(Tool::Symbol); }
                of("", false);
            });
            attach_drag(&board, tile.upcast_ref(), format!("sym:{id}"), click);
            grid.attach(&tile, (i % 6) as i32, (i / 6) as i32, 1, 1);
        }
        pg.append(&grid);
        fly_stack.add_named(&pg, Some("symbole"));
    }
    // Nummer: nächste Nummer frei wählen (1 bis 20 als Knöpfe, mit Ziffern bis 10, danach zählt sie weiter)
    {
        let pg = page("Nummer", "Nächste Nummer wählen. Danach zählt sie bei jedem Klick eins weiter, ohne Obergrenze. Tasten 1–9, 0 = 10. Ist eine Nummer gewählt (anklicken), bekommt sie die Zahl; hat eine andere schon diese Zahl, tauschen beide.");
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        let mut btns = Vec::new();
        for n in 1..=20u32 {
            let b = gtk::Button::with_label(&n.to_string());
            b.set_tooltip_text(Some(&format!("Als Nächstes {n}")));
            let bd = Rc::downgrade(&board);
            b.connect_clicked(move |_| {
                let Some(bd) = bd.upgrade() else { return };
                // gewählte Nummer: ihre Zahl ändern
                if let Some(id) = bd.selected_marker() { bd.relabel_finish(); bd.relabel_to(&id, &n.to_string()); bd.area.queue_draw(); return; }
                bd.set_number(n, true); if bd.tool.get() != Tool::Number { bd.select_tool(Tool::Number); } else if !bd.drawing.get() { bd.set_drawing(true); }
            });
            grid.attach(&b, ((n - 1) % 5) as i32, ((n - 1) / 5) as i32, 1, 1);
            btns.push((n, b));
        }
        *board.num_btns.borrow_mut() = btns;
        pg.append(&grid);
        fly_stack.add_named(&pg, Some("nummer"));
        board.set_number(board.number.get(), false);
    }
    // Bausteine der Projektkarte
    {
        let pg = page("Bausteine", "In eine Karte ziehen (die grüne Linie zeigt die Stelle) oder auf die freie Fläche. Klick: in die gewählte Karte. In der Karte: Doppelklick bearbeitet eine Zeile, Klick aufs Kästchen hakt ab.");
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        let kinds: [(&str, &'static str); 10] = [("card", "card"), ("head", "text"), ("note", "note"), ("task", "rect"), ("img", "image"), ("vid", "film"), ("link", "export"), ("file", "folder"), ("col", "palette"), ("con", "arrow")];
        for (i, (k, icon)) in kinds.iter().enumerate() {
            let tile = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            tile.add_css_class("wb-tile");
            let ic = crate::ui::icons::widget(icon, 16);
            ic.set_can_target(false);
            tile.append(&ic);
            let l = gtk::Label::new(Some(element_label(k)));
            l.set_xalign(0.0);
            l.set_can_target(false);
            tile.append(&l);
            let (bd, k2) = (Rc::downgrade(&board), k.to_string());
            let click: Rc<dyn Fn()> = Rc::new(move || { if let Some(b) = bd.upgrade() { b.click_element(&k2); } });
            attach_drag(&board, tile.upcast_ref(), k.to_string(), click);
            grid.attach(&tile, (i % 2) as i32, (i / 2) as i32, 1, 1);
        }
        pg.append(&grid);
        fly_stack.add_named(&pg, Some("bausteine"));
        let of = open_fly.clone();
        card_btn.connect_clicked(move |_| of("bausteine", true));
    }
    for (t, b) in &tool_btns {
        let bd = Rc::downgrade(&board);
        let t = *t;
        let (of, st, rev) = (open_fly.clone(), fly_stack.clone(), fly_rev.clone());
        b.connect_toggled(move |b| {
            if !b.is_active() { return; }
            if let Some(bd) = bd.upgrade() { bd.select_tool(t); }
            match t {
                Tool::Symbol => of("symbole", false),
                Tool::Marker => of("stift", false),
                Tool::Number => of("nummer", false),
                _ => {
                    let page = st.visible_child_name().map(|n| n.to_string()).unwrap_or_default();
                    if rev.reveals_child() && (page == "symbole" || page == "stift" || page == "nummer") { of("", false); }
                }
            }
        });
        // erneuter Klick auf das aktive Werkzeug schaltet das Zeichnen wieder ein
        let bd = Rc::downgrade(&board);
        b.connect_clicked(move |btn| { if btn.is_active() { if let Some(bd) = bd.upgrade() { if !bd.drawing.get() { bd.set_drawing(true); } } } });
    }
    {
        let bd = Rc::downgrade(&board);
        draw_btn.connect_toggled(move |b| { if let Some(bd) = bd.upgrade() { if bd.drawing.get() != b.is_active() { bd.set_drawing(b.is_active()); } } });
    }
    { let bd = Rc::downgrade(&board); undo_btn.connect_clicked(move |_| { if let Some(b) = bd.upgrade() { b.commit_edit(false); b.do_undo(false); } }); }
    { let bd = Rc::downgrade(&board); clear_btn.connect_clicked(move |_| { if let Some(b) = bd.upgrade() { b.commit_edit(false); b.clear(); } }); }
    { let bd = Rc::downgrade(&board); section_btn.connect_clicked(move |_| { if let Some(b) = bd.upgrade() { b.new_section(); } }); }
    {
        let bd = Rc::downgrade(&board);
        let (row_s, rev_s, col_s) = (bar_row.clone(), fly_rev.clone(), col.clone());
        side_btn.connect_clicked(move |_| {
            if let Some(b) = bd.upgrade() {
                let r = !b.opts.borrow().right;
                b.opts.borrow_mut().right = r;
                if r { row_s.reorder_child_after(&col_s, Some(&rev_s)); } else { row_s.reorder_child_after(&rev_s, Some(&col_s)); }
                b.place_bar();
                emit(&json!({"op": "einstellung", "seite": if r { "rechts" } else { "links" }}));
            }
        });
    }
    // Leiste verschieben
    {
        let drag = gtk::GestureDrag::new();
        let start_top = Rc::new(Cell::new(0));
        let bd = Rc::downgrade(&board);
        let st = start_top.clone();
        drag.connect_drag_begin(move |_, _, _| { if let Some(b) = bd.upgrade() { st.set(b.opts.borrow().top); } });
        let bd = Rc::downgrade(&board);
        let st = start_top.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            let maxh = b.canvas.height().max(400) - b.bar.height() - 10;
            b.opts.borrow_mut().top = (st.get() + dy as i32).clamp(0, maxh.max(0));
            let right = b.opts.borrow().right;
            if (right && dx < -160.0) || (!right && dx > 160.0) {
                b.opts.borrow_mut().right = !right;
                g.reset();
            }
            b.place_bar();
        });
        let bd = Rc::downgrade(&board);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(b) = bd.upgrade() { let o = b.opts.borrow(); emit(&json!({"op": "einstellung", "oben": o.top, "seite": if o.right { "rechts" } else { "links" }})); }
        });
        grip.add_controller(drag);
    }

    // ---- Zeichenfläche
    {
        let bd = Rc::downgrade(&board);
        area.set_draw_func(move |_, cr, _, _| {
            let Some(b) = bd.upgrade() else { return };
            // Monitor auf der Fläche (im Editor: dort, wo der Abschnitt in der Vorschau liegt)
            let (v, vis) = b.view();
            let (w, h) = (v[2].max(1.0), v[3].max(1.0));
            AREA_PX.with(|a| a.set((w, h)));
            let _ = cr.save();
            cr.rectangle(vis[0], vis[1], vis[2], vis[3]);
            cr.clip();
            cr.translate(v[0], v[1]);
            // Verbindungen zwischen Karten zuerst, damit sie hinter den Karten liegen
            {
                let objs = b.objects.borrow();
                let cards: Vec<(String, [f64; 4], String)> = objs.iter().filter(|o| fs(&o.1, "type") == "card").filter_map(|o| f4(&o.1, "rect").map(|r| (crate::annot::card_parse(&fs(&o.1, "text")).title.to_lowercase(), r, fs(&o.1, "text")))).collect();
                for (_, r, text) in &cards {
                    for l in crate::annot::card_parse(text).lines {
                        let crate::annot::CardLine::Connect(t) = l else { continue };
                        let Some((_, r2, _)) = cards.iter().find(|c| c.0 == t.to_lowercase()) else { continue };
                        let (a, bb) = crate::annot::connector((r[0] * w, r[1] * h, r[2] * w, r[3] * h), (r2[0] * w, r2[1] * h, r2[2] * w, r2[3] * h));
                        crate::annot::draw_connector(cr, a, bb, (h * 0.0028).max(2.0));
                    }
                }
            }
            // gefüllte Kreise und Rahmen sind Hintergrund: zuerst, dann der Rest
            let filled = |st: &Value| matches!(fs(st, "type").as_str(), "rect" | "ellipse") && !fs(st, "fill").is_empty() && col_of(&fs(st, "fill")).3 > 0.0;
            let editing = match b.edit.borrow().as_ref().map(|e| &e.target) { Some(EditTarget::Text(id)) => id.clone(), _ => String::new() };
            for (_, st) in b.objects.borrow().iter().filter(|o| filled(&o.1)) { draw_object(cr, st, w, h); }
            for (_, st) in b.objects.borrow().iter().filter(|o| !filled(&o.1) && o.0 != editing) { draw_object(cr, st, w, h); }
            if let Some(p) = b.preview.borrow().as_ref() { draw_object(cr, p, w, h); }
            // Auswahl, Griffe und Eingabe auch außerhalb des sichtbaren Bereichs
            let _ = cr.restore();
            let _ = cr.save();
            cr.translate(v[0], v[1]);
            b.draw_ui(cr, w, h);
            b.draw_edit(cr, w, h);
            // Klick-Ringe: wachsen und verblassen in 0,7 s
            {
                let now = now_ms();
                let k = col_of(CLICK_COLOR);
                for (x, y, t) in b.clicks.borrow().iter() {
                    let a = ((now - t) as f64 / 700.0).clamp(0.0, 1.0);
                    let r = h * (0.012 + 0.03 * a);
                    cr.arc(x * w, y * h, r, 0.0, std::f64::consts::TAU);
                    cr.set_source_rgba(k.0, k.1, k.2, 0.35 * (1.0 - a));
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(k.0, k.1, k.2, 0.95 * (1.0 - a));
                    cr.set_line_width((h * 0.004).max(2.5));
                    let _ = cr.stroke();
                }
            }
            let _ = cr.restore();
        });
    }
    let drag_start = Rc::new(Cell::new((0.0, 0.0)));
    let drag_pts: Rc<RefCell<Vec<(f64, f64)>>> = Rc::new(RefCell::new(Vec::new()));
    let pointer_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    {
        let drag = gtk::GestureDrag::new();
        let bd = Rc::downgrade(&board);
        let (ds, dp, pid) = (drag_start.clone(), drag_pts.clone(), pointer_id.clone());
        drag.connect_drag_begin(move |g, x, y| {
            let shift = g.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
            let Some(b) = bd.upgrade() else { return };
            if b.embedded { b.area.grab_focus(); }
            let (v, _) = b.view();
            let (w, h) = (v[2].max(1.0), v[3].max(1.0));
            let p = ((x - v[0]) / w, (y - v[1]) / h);
            b.relabel_finish();
            ds.set(p);
            dp.borrow_mut().clear();
            dp.borrow_mut().push(p);
            let r5 = |v: f64| (v * 100000.0).round() / 100000.0;
            // laufende Eingabe abschließen; ein Klick mit dem Text-Werkzeug beendet sie nur
            if b.edit.borrow().is_some() {
                b.commit_edit(false);
                if b.tool.get() == Tool::Text { return; }
            }
            // Kästchen einer Aufgabe in einer Karte: abhaken (mit jedem Werkzeug außer Stift und Zeiger)
            if !matches!(b.tool.get(), Tool::Pen | Tool::Marker | Tool::Pointer) && b.toggle_check_at(p) { return; }
            // Klick mit einem Zeichenwerkzeug auf ein vorhandenes Element: dieses nehmen statt ein neues darüber
            // anzulegen (Ziehen verschiebt, Griffe ändern die Größe). Umschalt = trotzdem neu.
            b.grab.set(false);
            let t = b.tool.get();
            if matches!(t, Tool::Arrow | Tool::Rect | Tool::Ellipse | Tool::Number | Tool::Symbol | Tool::Text) {
                let on_handle = b.handle_at(p);
                let target = if shift { None } else if on_handle { b.sel.borrow().first().cloned() } else { b.grab_hit(p) };
                if let Some(id) = target {
                    let ty = b.get(&id).map(|v| fs(&v, "type")).unwrap_or_default();
                    // Text-Werkzeug auf Text oder Karte: korrigieren (weiter unten)
                    if !(t == Tool::Text && !on_handle && matches!(ty.as_str(), "text" | "card")) {
                        b.grab.set(true);
                        b.sel_begin_on(p, false, Some(id));
                        b.area.queue_draw();
                        return;
                    }
                } else if !b.sel.borrow().is_empty() {
                    // neues Element: Auswahl aufheben
                    b.sel.borrow_mut().clear();
                    b.sel_changed();
                }
            }
            match b.tool.get() {
                Tool::Fill => {
                    // oberste Form unter dem Klick füllen oder (Umschalt) umranden
                    b.fill_at(p, shift);
                }
                Tool::Move => {
                    // Doppelklick: Zeile einer Karte oder Text bearbeiten
                    let now = now_ms();
                    let (lt, lx, ly) = b.last_click.get();
                    b.last_click.set((now, p.0, p.1));
                    if now - lt < 450 && ((p.0 - lx) * w).hypot((p.1 - ly) * h) < 8.0 {
                        if let Some(id) = b.hit(p) { if b.start_edit_at(&id, p) { return; } }
                    }
                    b.sel_begin(p, shift);
                    b.area.queue_draw();
                }
                Tool::Pointer => {
                    let mut m = Map::new();
                    m.insert("type".into(), json!("pointer"));
                    m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
                    m.insert("color".into(), json!(b.color()));
                    *pid.borrow_mut() = Some(b.add(m));
                    b.last_pointer.set(now_ms());
                }
                Tool::Number => {
                    let n = b.number.get();
                    b.set_number(n + 1, false);
                    let mut m = Map::new();
                    m.insert("type".into(), json!("marker"));
                    m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
                    m.insert("label".into(), json!(n.to_string()));
                    m.insert("color".into(), json!(b.color()));
                    m.insert("size".into(), json!(0.05));
                    b.add(m);
                }
                Tool::Symbol => {
                    let mut m = Map::new();
                    m.insert("type".into(), json!("icon"));
                    m.insert("icon".into(), json!(b.icon.borrow().clone()));
                    m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
                    m.insert("size".into(), json!(0.07));
                    b.add(m);
                }
                Tool::Text => {
                    // in einer Karte die Zeile bearbeiten, auf einem Text diesen, sonst neuer Text
                    if let Some(id) = b.card_at(p) { if b.start_edit_at(&id, p) { return; } }
                    let txt = if shift { None } else { b.grab_hit(p).filter(|id| b.get(id).map(|v| fs(&v, "type") == "text").unwrap_or(false)) };
                    if let Some(id) = txt { b.start_edit_at(&id, p); return; }
                    b.start_text(p);
                }
                _ => {}
            }
        });
        let bd = Rc::downgrade(&board);
        let (ds, dp, pid) = (drag_start.clone(), drag_pts.clone(), pointer_id.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            let (w, h) = b.size();
            let s = ds.get();
            let p = (s.0 + dx / w, s.1 + dy / h);
            let t = b.tool.get();
            if t == Tool::Move || b.grab.get() {
                let sh = g.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                b.sel_update(s, p, sh, false);
                b.area.queue_draw();
                return;
            }
            if t == Tool::Pointer {
                if let Some(id) = pid.borrow().clone() {
                    if now_ms() - b.last_pointer.get() >= 40 {
                        b.last_pointer.set(now_ms());
                        let mut m = Map::new();
                        m.insert("pos".into(), json!([(p.0 * 100000.0).round() / 100000.0, (p.1 * 100000.0).round() / 100000.0]));
                        b.update(&id, m);
                    }
                }
                return;
            }
            {
                let mut v = dp.borrow_mut();
                let last = *v.last().unwrap_or(&s);
                // Punkte ausdünnen: höchstens alle 3 Pixel einer
                if ((p.0 - last.0) * w).abs() + ((p.1 - last.1) * h).abs() >= 3.0 { v.push(p); }
            }
            *b.preview.borrow_mut() = b.shape_from_drag(t, s, p, &dp.borrow()).map(Value::Object);
            b.area.queue_draw();
        });
        let bd = Rc::downgrade(&board);
        let (ds, dp, pid) = (drag_start, drag_pts, pointer_id);
        drag.connect_drag_end(move |g, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            let (w, h) = b.size();
            let s = ds.get();
            let p = (s.0 + dx / w, s.1 + dy / h);
            let t = b.tool.get();
            *b.preview.borrow_mut() = None;
            if t == Tool::Move || b.grab.get() {
                let sh = g.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                b.sel_update(s, p, sh, true);
                b.grab.set(false);
                b.area.queue_draw();
                return;
            }
            if t == Tool::Pointer {
                if let Some(id) = pid.borrow_mut().take() {
                    let bd = Rc::downgrade(&b);
                    glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || { if let Some(b) = bd.upgrade() { b.remove(&id); } });
                }
                return;
            }
            dp.borrow_mut().push(p);
            if let Some(mut m) = b.shape_from_drag(t, s, p, &dp.borrow()) {
                // Pfeilspitze rastet am Rand der Form ein, auf die sie zeigt, und
                // gehört dann zu deren Modul
                if t == Tool::Arrow {
                    // Anfang und Spitze hängen an der Form, in der sie liegen, und
                    // folgen ihr beim Verschieben
                    let find = |q: (f64, f64)| b.objects.borrow().iter().rev()
                        .filter(|o| matches!(fs(&o.1, "type").as_str(), "rect" | "ellipse" | "card" | "text" | "marker" | "icon"))
                        .find(|o| obj_bbox(&o.1).map(|r| q.0 >= r[0] - 0.01 && q.0 <= r[0] + r[2] + 0.01 && q.1 >= r[1] - 0.015 && q.1 <= r[1] + r[3] + 0.015).unwrap_or(false))
                        .map(|o| (o.0.clone(), o.1.clone()));
                    let src = find(s);
                    let dst = find(p).filter(|d| src.as_ref().map(|x| x.0 != d.0).unwrap_or(true));
                    if let Some((sid, st)) = &src {
                        if let Some(bp) = border_point(st, p) { m.insert("from".into(), json!([r5(bp.0), r5(bp.1)])); }
                        m.insert("from_id".into(), json!(sid));
                    }
                    if let Some((tid, st)) = &dst {
                        if let Some(bp) = border_point(st, s) { m.insert("to".into(), json!([r5(bp.0), r5(bp.1)])); }
                        m.insert("to_id".into(), json!(tid));
                    }
                }
                b.add(m);
            }
            b.area.queue_draw();
        });
        area.add_controller(drag);
    }
    // Tasten im Zeichenmodus
    {
        let keys = gtk::EventControllerKey::new();
        let bd = Rc::downgrade(&board);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(b) = bd.upgrade() else { return glib::Propagation::Proceed };
            if b.edit_key(key, state) { return glib::Propagation::Stop; }
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            let stop = |b: &Rc<Board>| { b.area.queue_draw(); glib::Propagation::Stop };
            if key == gdk::Key::Escape {
                if !b.sel.borrow().is_empty() { b.sel.borrow_mut().clear(); return stop(&b); }
                b.set_drawing(false); return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::z || key == gdk::Key::Z) { b.do_undo(shift); return stop(&b); }
            if ctrl && (key == gdk::Key::y || key == gdk::Key::Y) { b.do_undo(true); return stop(&b); }
            if ctrl && (key == gdk::Key::d || key == gdk::Key::D) { b.duplicate_sel(); return stop(&b); }
            if ctrl && (key == gdk::Key::a || key == gdk::Key::A) {
                *b.sel.borrow_mut() = b.objects.borrow().iter().filter(|o| fs(&o.1, "type") != "pointer").map(|o| o.0.clone()).collect();
                return stop(&b);
            }
            if key == gdk::Key::Delete || key == gdk::Key::BackSpace { b.delete_sel(); return stop(&b); }
            let step = if shift { 1.0 } else { 10.0 };
            let nudge = match key { gdk::Key::Left => Some((-step, 0.0)), gdk::Key::Right => Some((step, 0.0)), gdk::Key::Up => Some((0.0, -step)), gdk::Key::Down => Some((0.0, step)), _ => None };
            if let Some((x, y)) = nudge { if !b.sel.borrow().is_empty() { b.nudge_sel(x, y); return stop(&b); } }
            if ctrl { return glib::Propagation::Proceed; }
            // gewählte Nummer: Ziffer ändert ihre Zahl (mit jedem Werkzeug)
            if let (Some(d), Some(id)) = (key.to_unicode().and_then(|c| c.to_digit(10)), b.selected_marker()) {
                b.relabel_digit(&id, d);
                return stop(&b);
            }
            // Nummer-Werkzeug: Ziffer wählt die nächste Nummer (0 = 10)
            if b.tool.get() == Tool::Number {
                if let Some(d) = key.to_unicode().and_then(|c| c.to_digit(10)) {
                    b.set_number(if d == 0 { 10 } else { d }, true);
                    return stop(&b);
                }
            }
            if let Some(c) = key.to_unicode() {
                let c = c.to_ascii_uppercase().to_string();
                if let Some((t, ..)) = Tool::ALL.iter().find(|x| x.3 == c) { b.select_tool(*t); return glib::Propagation::Stop; }
            }
            glib::Propagation::Proceed
        });
        canvas.add_controller(keys);
    }
    if embedded {
        section_btn.set_visible(false);
        for (t, b) in &tool_btns { if *t == Tool::Pointer { b.set_visible(false); } }
        draw_btn.set_tooltip_text(Some("Bearbeiten beenden (Esc)"));
    }
    board
}

/// Einstieg für `ws-video --whiteboard-ebene …`
pub fn run(args: &[String]) -> i32 {
    if gtk::init().is_err() { emit(&json!({"op": "fehler", "text": "Grafik konnte nicht gestartet werden"})); return 1; }
    if !ls::available() || !ls::supported() {
        emit(&json!({"op": "fehler", "text": "Die Zeichenebene braucht gtk4-layer-shell und einen Wayland-Compositor mit Layer Shell (z. B. Hyprland)."}));
        return 2;
    }
    crate::fonts::add_bundled();
    crate::fonts::add_handwriting();
    let opts = Opts::from_args(args);
    install_css(true);
    let canvas = gtk::Window::new();
    canvas.add_css_class("wb-canvas");
    canvas.set_decorated(false);
    let bar = gtk::Window::new();
    bar.set_decorated(false);
    bar.set_resizable(false);
    bar.add_css_class("wb-canvas");

    let monitor = gdk::Display::default().and_then(|d| {
        let list = d.monitors();
        (0..list.n_items()).filter_map(|i| list.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok())).find(|m| m.connector().map(|c| c == opts.monitor).unwrap_or(false))
    });
    for (w, full) in [(&canvas, true), (&bar, false)] {
        let p = wptr(w);
        ls::init(p);
        ls::namespace(p, if opts.hidden { NAMESPACE_HIDDEN } else { NAMESPACE });
        ls::layer(p, ls::LAYER_OVERLAY);
        if let Some(m) = &monitor {
            use glib::translate::ToGlibPtr;
            let mp: *mut gdk::ffi::GdkMonitor = m.to_glib_none().0;
            ls::monitor(p, mp as *mut std::ffi::c_void);
        }
        if full {
            for e in [ls::EDGE_LEFT, ls::EDGE_RIGHT, ls::EDGE_TOP, ls::EDGE_BOTTOM] { ls::anchor(p, e, true); }
            ls::exclusive(p, -1);
            ls::keyboard(p, ls::KB_NONE);
        } else {
            // Leiste: ohne Tastatur (getippt wird auf der Zeichenfläche); Ränder ab Monitorkante
            ls::keyboard(p, ls::KB_NONE);
            ls::exclusive(p, -1);
        }
    }

    let board = build(opts.clone(), Some((canvas.clone(), bar.clone())));

    // ---- Befehle vom Rekorder (Standardeingabe)
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let tx_click = tx.clone();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.read_line(&mut line) {
                Ok(0) | Err(_) => { let _ = tx.send("ende".into()); break; }
                Ok(_) => { if tx.send(line.trim().to_string()).is_err() { break; } }
            }
        }
    });
    // Mausklicks als Ringe zeigen: evdev für die Taste, Hyprland für die Stelle
    {
        let tx = tx_click;
        let mon_name = opts.monitor.clone();
        std::thread::spawn(move || {
            let mice = crate::recorder::input::open_mice();
            if mice.is_empty() || !crate::recorder::hypr::available() { return; }
            loop {
                let clicks = crate::recorder::input::poll_clicks(&mice, 500);
                if clicks.is_empty() { continue; }
                let Some((x, y)) = crate::recorder::hypr::cursor_pos() else { continue };
                let mons = crate::recorder::hypr::monitors();
                let Some(m) = mons.iter().find(|m| m.name == mon_name).or(mons.first()) else { continue };
                let (u, v) = ((x - m.x) / m.w, (y - m.y) / m.h);
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) { continue; }
                if tx.send(format!("klick {u} {v}")).is_err() { break; }
            }
        });
    }
    let main_loop = glib::MainLoop::new(None, false);
    {
        let bd = Rc::downgrade(&board);
        let ml = main_loop.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
            while let Ok(cmd) = rx.try_recv() {
                let Some(b) = bd.upgrade() else { ml.quit(); return glib::ControlFlow::Break };
                match cmd.as_str() {
                    "zeichnen" => b.set_drawing(!b.drawing.get()),
                    "zeichnen an" => b.set_drawing(true),
                    "zeichnen aus" => b.set_drawing(false),
                    "ende" => { ml.quit(); return glib::ControlFlow::Break; }
                    "klicks an" => b.show_clicks.set(true),
                    "klicks aus" => b.show_clicks.set(false),
                    c if c.starts_with("klick ") => {
                        let v: Vec<f64> = c[6..].split(' ').filter_map(|x| x.parse().ok()).collect();
                        if v.len() == 2 && b.show_clicks.get() { b.clicks.borrow_mut().push((v[0], v[1], now_ms())); }
                    }
                    // zum Prüfen ohne Maus: einige Markierungen setzen
                    "beispiel" => {
                        let m = |v: Value| v.as_object().cloned().unwrap_or_default();
                        b.add(m(json!({"type": "arrow", "from": [0.15, 0.2], "to": [0.32, 0.38], "color": b.color(), "width": b.width(), "curve": -0.18})));
                        b.add(m(json!({"type": "ellipse", "rect": [0.62, 0.62, 0.16, 0.08], "color": "#ff3d6e", "width": b.width(), "style": "hand"})));
                        b.add(m(json!({"type": "text", "pos": [0.76, 0.45], "text": "Hier klicken!", "size": 0.045, "font": "hand", "color": "#d6223b", "fill": "#fff3b0"})));
                        b.add(m(json!({"type": "rect", "rect": [0.33, 0.36, 0.18, 0.1], "color": "#ffd23d", "width": b.width()})));
                        b.add(m(json!({"type": "marker", "pos": [0.52, 0.35], "label": "1", "color": "#00e676", "size": 0.05})));
                        b.add(m(json!({"type": "icon", "icon": "ws-warning", "pos": [0.7, 0.25], "size": 0.07})));
                        b.add(m(json!({"type": "text", "pos": [0.55, 0.5], "text": "Hier klicken", "size": 0.03, "color": "#ffffff", "fill": "#000000aa"})));
                        b.add(m(json!({"type": "card", "rect": [0.05, 0.1, 0.24, 0.3], "size": 0.02, "color": "#00c853", "text": "@Schulung\n# Seitenzahlen einfügen\nFußzeile beim Schnitt vergrößern.\n## Aufgaben\n[x] Position prüfen\n[ ] Pfeile ausrichten\n[ ] Clip kürzen"})));
                        b.add(m(json!({"type": "pen", "points": [[0.2, 0.7], [0.25, 0.66], [0.3, 0.7], [0.35, 0.66]], "color": "#3db8ff", "width": b.width()})));
                    }
                    _ => {}
                }
            }
            // Klick-Ringe weiterzeichnen, bis sie verblasst sind
            if let Some(b) = bd.upgrade() {
                let now = now_ms();
                let had = !b.clicks.borrow().is_empty();
                b.clicks.borrow_mut().retain(|c| now - c.2 < 750);
                if had { b.area.queue_draw(); }
            }
            glib::ControlFlow::Continue
        });
    }
    canvas.present();
    bar.present();
    board.place_bar();
    {
        let bd = Rc::downgrade(&board);
        let draw = opts.draw;
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || { if let Some(b) = bd.upgrade() { b.set_drawing(draw); b.place_bar(); } });
    }
    emit(&json!({"op": "bereit"}));
    // Kennzeichen für den Editor: die Zeichnungen sind im Bildschirmvideo zu sehen
    emit(&json!({"op": "start", "im_bild": true, "monitor": opts.monitor, "version": crate::VERSION}));
    main_loop.run();
    0
}

// ---------------------------------------------------------------------------------------------
// Auswählen, Ziehen mit Hilfslinien, Größe ändern, Bausteine einfügen, Rückgängig
// (Bedienung nach dem Visionboard von WS.Productivity)

/// laufende Geste des Auswahl-Werkzeugs
#[derive(Default)]
enum Gesture {
    #[default]
    None,
    /// Auswahl (und was in Kreisen/Rahmen liegt) mit Zustand vor dem Ziehen
    Move { orig: Vec<(String, Value)>, sel: Vec<String> },
    /// Griff `handle` (0..8: oben links, oben, oben rechts, rechts, unten rechts, unten, unten links, links)
    Resize { id: String, handle: usize, orig: [f64; 4] },
    /// Pfeil oder Linie: Anfang (0), Spitze (1) oder Biegung (2) ziehen
    ArrowPoint { id: String, which: usize, orig: Value },
    /// Größe von Text, Nummer oder Symbol über den Griff unten rechts; Bezugspunkt und Abstand beim Greifen (Pixel)
    Scale { id: String, orig: Value, anchor: (f64, f64), d0: f64 },
    Rubber { a: (f64, f64) },
}

/// Getippte Zahl für eine gewählte Nummer: Element, Ziffern, Zahl vorher, Zeit der letzten Ziffer (ms)
struct Relabel { id: String, buf: String, orig: String, t: i64 }

/// Getippte Ziffern als Zahl (führende Nullen weg, „0“ allein = 10)
fn label_of(buf: &str) -> String {
    let t = buf.trim_start_matches('0');
    if t.is_empty() { "10".into() } else { t.to_string() }
}

/// Griff einer einzelnen Auswahl
enum HandleHit { Rect(usize), Arrow(usize), Scale }

/// Griffe eines Pfeils oder einer Linie (0..1): Anfang, Spitze, Biegung (Mitte der Kurve)
fn arrow_handles(st: &Value, w: f64, h: f64) -> Option<[(f64, f64); 3]> {
    let (a, b) = (f2(st, "from")?, f2(st, "to")?);
    let (ax, ay, bx, by) = (a.0 * w, a.1 * h, b.0 * w, b.1 * h);
    let len = (bx - ax).hypot(by - ay).max(1.0);
    let (nx, ny) = (-(by - ay) / len, (bx - ax) / len);
    let c = fnum(st, "curve", 0.0);
    // quadratische Kurve: Mitte = halber Weg zum Kontrollpunkt
    let (mx, my) = ((ax + bx) / 2.0 + nx * c * len / 2.0, (ay + by) / 2.0 + ny * c * len / 2.0);
    Some([a, b, (mx / w, my / h)])
}

/// Größen-Griff (unten rechts) und Bezugspunkt (Text: oben links, sonst Mitte), beides 0..1
fn scale_handle(st: &Value) -> Option<((f64, f64), (f64, f64))> {
    let ty = fs(st, "type");
    if !matches!(ty.as_str(), "text" | "marker" | "icon") { return None; }
    let r = obj_bbox(st)?;
    let anchor = if ty == "text" { (r[0], r[1]) } else { (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0) };
    Some(((r[0] + r[2], r[1] + r[3]), anchor))
}

/// Fangweite der Hilfslinien und Raster in Pixeln
const GUIDE_PX: f64 = 6.0;
const GRID_PX: f64 = 10.0;
const HANDLE_PX: f64 = 7.0;

fn lines3(r: &[f64; 4], x: bool) -> [f64; 3] {
    if x { [r[0], r[0] + r[2] / 2.0, r[0] + r[2]] } else { [r[1], r[1] + r[3] / 2.0, r[1] + r[3]] }
}
fn union(a: Option<[f64; 4]>, r: [f64; 4]) -> [f64; 4] {
    match a { None => r, Some(q) => { let (x0, y0) = (q[0].min(r[0]), q[1].min(r[1])); let (x1, y1) = ((q[0] + q[2]).max(r[0] + r[2]), (q[1] + q[3]).max(r[1] + r[3])); [x0, y0, x1 - x0, y1 - y0] } }
}
fn inside(r: &[f64; 4], o: &[f64; 4]) -> bool { o[0] >= r[0] && o[1] >= r[1] && o[0] + o[2] <= r[0] + r[2] && o[1] + o[3] <= r[1] + r[3] }
fn overlaps(r: &[f64; 4], o: &[f64; 4]) -> bool { o[0] < r[0] + r[2] && o[0] + o[2] > r[0] && o[1] < r[1] + r[3] && o[1] + o[3] > r[1] }

/// Griffpunkte eines Rahmens (normalisiert)
fn handle_points(r: &[f64; 4]) -> [(f64, f64); 8] {
    let (x0, y0, x1, y1, xm, ym) = (r[0], r[1], r[0] + r[2], r[1] + r[3], r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    [(x0, y0), (xm, y0), (x1, y0), (x1, ym), (x1, y1), (xm, y1), (x0, y1), (x0, ym)]
}

/// Kartenzeilen ohne Kennzeichnungen; `# Titel` wird beim Einfügen in eine andere Karte zum Abschnitt
fn card_lines(text: &str) -> (Vec<String>, Vec<String>) {
    // gleiche Einteilung wie annot::card_parse: `@…` sind Kennzeichnungen, sonst jede nicht leere Zeile ein Eintrag
    let (mut tags, mut lines) = (Vec::new(), Vec::new());
    for l in text.lines() {
        let t = l.trim();
        if t.is_empty() { continue; }
        if t.starts_with('@') { tags.push(t.to_string()); } else { lines.push(t.to_string()); }
    }
    (tags, lines)
}

impl Board {
    fn snapshot(&self) -> Vec<(String, Value)> { self.objects.borrow().iter().filter(|o| fs(&o.1, "type") != "pointer").cloned().collect() }
    /// Zustand vor einer Änderung merken (Strg+Z)
    fn push_undo(&self) {
        let s = self.snapshot();
        let mut u = self.undo_stack.borrow_mut();
        if u.last().map(|l| *l == s).unwrap_or(false) { return; }
        u.push(s);
        if u.len() > 200 { u.remove(0); }
        self.redo_stack.borrow_mut().clear();
    }
    /// Zustand wiederherstellen und die Unterschiede an die Aufnahme melden
    fn restore(&self, snap: Vec<(String, Value)>) {
        let cur = self.snapshot();
        for (id, _) in &cur { if !snap.iter().any(|s| &s.0 == id) { self.remove(id); } }
        for (id, st) in &snap {
            match cur.iter().find(|c| &c.0 == id) {
                None => {
                    let mut line = st.as_object().cloned().unwrap_or_default();
                    line.insert("op".into(), json!("add"));
                    emit(&Value::Object(line));
                    self.objects.borrow_mut().push((id.clone(), st.clone()));
                }
                Some((_, c)) if c != st => {
                    let fields = st.as_object().cloned().unwrap_or_default();
                    let mut objs = self.objects.borrow_mut();
                    if let Some(o) = objs.iter_mut().find(|o| &o.0 == id) { o.1 = st.clone(); }
                    drop(objs);
                    let mut line = fields;
                    line.insert("op".into(), json!("update"));
                    emit(&Value::Object(line));
                }
                _ => {}
            }
        }
        // Reihenfolge wie im Schnappschuss
        let mut objs = self.objects.borrow_mut();
        objs.sort_by_key(|o| snap.iter().position(|s| s.0 == o.0).unwrap_or(usize::MAX));
        drop(objs);
        self.sel.borrow_mut().retain(|i| snap.iter().any(|s| &s.0 == i));
        self.area.queue_draw();
    }
    fn undo(&self) {
        let Some(s) = self.undo_stack.borrow_mut().pop() else { return };
        self.redo_stack.borrow_mut().push(self.snapshot());
        self.restore(s);
    }
    fn redo(&self) {
        let Some(s) = self.redo_stack.borrow_mut().pop() else { return };
        self.undo_stack.borrow_mut().push(self.snapshot());
        self.restore(s);
    }

    fn get(&self, id: &str) -> Option<Value> { self.objects.borrow().iter().find(|o| o.0 == id).map(|o| o.1.clone()) }

    /// Was beim Verschieben mitkommt: die Auswahl und alles, was ganz in einem
    /// ausgewählten Kreis oder Rahmen liegt (wie Gruppenformen im Visionboard)
    fn moving_set(&self, sel: &[String]) -> Vec<String> {
        let objs = self.objects.borrow();
        let mut out: Vec<String> = sel.to_vec();
        for id in sel {
            let Some(st) = objs.iter().find(|o| &o.0 == id).map(|o| &o.1) else { continue };
            if !matches!(fs(st, "type").as_str(), "rect" | "ellipse") { continue; }
            let Some(r) = obj_bbox(st) else { continue };
            for (oid, o) in objs.iter() {
                if out.contains(oid) || fs(o, "type") == "pointer" { continue; }
                if o.get("from_id").is_some() || o.get("to_id").is_some() { continue; }
                if let Some(q) = obj_bbox(o) { if inside(&r, &q) && q[2] * q[3] < r[2] * r[3] { out.push(oid.clone()); } }
            }
        }
        out
    }

    /// Pfeile, die an verschobenen Teilen hängen, neu ausrichten
    fn follow_arrows(&self, moved: &[String], emit_it: bool) {
        let arrows: Vec<(String, Value)> = self.objects.borrow().iter()
            .filter(|o| { let f = fs(&o.1, "from_id"); let t = fs(&o.1, "to_id"); (!f.is_empty() && moved.contains(&f)) || (!t.is_empty() && moved.contains(&t)) })
            .cloned().collect();
        for (aid, a) in arrows {
            let (fid, tid) = (fs(&a, "from_id"), fs(&a, "to_id"));
            let (fo, to) = (if fid.is_empty() { None } else { self.get(&fid) }, if tid.is_empty() { None } else { self.get(&tid) });
            let center = |o: &Value| obj_bbox(o).map(|r| (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0));
            let mut from = f2(&a, "from").unwrap_or((0.0, 0.0));
            let mut to_p = f2(&a, "to").unwrap_or((0.0, 0.0));
            let fc = fo.as_ref().and_then(center).unwrap_or(from);
            let tc = to.as_ref().and_then(center).unwrap_or(to_p);
            if let Some(o) = &fo { if let Some(p) = border_point(o, tc) { from = p; } }
            if let Some(o) = &to { if let Some(p) = border_point(o, fc) { to_p = p; } }
            let mut m = Map::new();
            m.insert("from".into(), json!([r5(from.0), r5(from.1)]));
            m.insert("to".into(), json!([r5(to_p.0), r5(to_p.1)]));
            if emit_it { self.update(&aid, m); } else {
                let mut objs = self.objects.borrow_mut();
                if let Some(o) = objs.iter_mut().find(|o| o.0 == aid) { if let Some(mm) = o.1.as_object_mut() { for (k, v) in m { mm.insert(k, v); } } }
            }
        }
    }

    /// Hilfslinien: Kanten und Mitten der bewegten Auswahl an denen anderer Teile ausrichten,
    /// sonst am 10er-Raster. Liefert die Korrektur.
    fn guides_for(&self, moving: &[String], bb: [f64; 4]) -> (f64, f64) {
        let (w, h) = self.size();
        let (tx, ty) = (GUIDE_PX / w, GUIDE_PX / h);
        let objs = self.objects.borrow();
        let others: Vec<[f64; 4]> = objs.iter().filter(|o| !moving.contains(&o.0) && !matches!(fs(&o.1, "type").as_str(), "pointer" | "pen"))
            .filter(|o| o.1.get("from_id").is_none() && o.1.get("to_id").is_none()).filter_map(|o| obj_bbox(&o.1)).collect();
        let mut guides = Vec::new();
        let best = |x: bool| -> Option<(f64, f64, [f64; 4])> {
            let mine = lines3(&bb, x);
            let tol = if x { tx } else { ty };
            let mut out: Option<(f64, f64, [f64; 4])> = None;
            for r in &others {
                for a in mine { for b in lines3(r, x) {
                    let d = b - a;
                    if d.abs() <= tol && out.map(|o| d.abs() < o.0.abs()).unwrap_or(true) { out = Some((d, b, *r)); }
                } }
            }
            out
        };
        let gx = best(true);
        let gy = best(false);
        let ax = match gx {
            Some((d, line, r)) => {
                let (y0, y1) = (bb[1].min(r[1]) - 20.0 / h, (bb[1] + bb[3]).max(r[1] + r[3]) + 20.0 / h);
                guides.push([line, y0, line, y1]);
                d
            }
            None if self.grid.get() => ((bb[0] * w / GRID_PX).round() * GRID_PX) / w - bb[0],
            None => 0.0,
        };
        let ay = match gy {
            Some((d, line, r)) => {
                let (x0, x1) = (bb[0].min(r[0]) - 20.0 / w, (bb[0] + bb[2]).max(r[0] + r[2]) + 20.0 / w);
                guides.push([x0, line, x1, line]);
                d
            }
            None if self.grid.get() => ((bb[1] * h / GRID_PX).round() * GRID_PX) / h - bb[1],
            None => 0.0,
        };
        drop(objs);
        *self.guides.borrow_mut() = guides;
        (ax, ay)
    }

    /// Einfügestelle in einer Karte unter dem Punkt: (Karte, Zeilenindex, y der Linie)
    fn merge_target_at(&self, p: (f64, f64), not: &[String]) -> Option<(String, usize, f64)> {
        let (w, h) = self.size();
        let objs = self.objects.borrow();
        let (id, st) = objs.iter().rev().filter(|o| fs(&o.1, "type") == "card" && !not.contains(&o.0))
            .find(|o| f4(&o.1, "rect").map(|r| p.0 >= r[0] && p.0 <= r[0] + r[2] && p.1 >= r[1] && p.1 <= r[1] + r[3]).unwrap_or(false))?;
        let r = f4(st, "rect")?;
        let (tags, lines) = card_lines(&fs(st, "text"));
        let base = fnum(st, "size", 0.02) * h;
        let mut best = (0usize, f64::MAX, r[1] + r[3]);
        for k in 0..=lines.len() {
            // Höhe bis zur Zeile k = Lage der Einfügelinie
            let mut t = tags.join("\n");
            if !t.is_empty() { t.push('\n'); }
            t.push_str(&lines[..k].join("\n"));
            let y = if k == 0 && tags.is_empty() { r[1] + base * 1.1 / h } else { r[1] + (crate::annot::card_height_plain(&t, r[2] * w, base) - base * 0.9) / h };
            // vor der Überschrift wird nichts eingefügt
            if k == 0 && lines.first().map(|l| l.starts_with("# ")).unwrap_or(false) { continue; }
            let d = (y - p.1).abs();
            if d < best.1 { best = (k, d, y); }
        }
        Some((id.clone(), best.0, best.2))
    }

    /// Quellkarte in die Zielkarte einfügen (an Zeile k) und auflösen
    fn merge_into(&self, src: &str, target: &str, k: usize) {
        let (Some(s), Some(t)) = (self.get(src), self.get(target)) else { return };
        let (_, sl) = card_lines(&fs(&s, "text"));
        let (tt, mut tl) = card_lines(&fs(&t, "text"));
        let ins: Vec<String> = sl.into_iter().map(|l| if let Some(x) = l.strip_prefix("# ") { format!("## {x}") } else { l }).collect();
        let k = k.min(tl.len());
        for (i, l) in ins.into_iter().enumerate() { tl.insert(k + i, l); }
        let mut text = tt.join("\n");
        if !text.is_empty() { text.push('\n'); }
        text.push_str(&tl.join("\n"));
        text.push('\n');
        self.set_card_text(target, &text);
        // Pfeile der Quellkarte gehen auf das Ziel über
        let arrows: Vec<(String, String, String)> = self.objects.borrow().iter().map(|o| (o.0.clone(), fs(&o.1, "from_id"), fs(&o.1, "to_id"))).filter(|a| a.1 == src || a.2 == src).collect();
        for (aid, f, to) in arrows {
            let mut m = Map::new();
            if f == src { m.insert("from_id".into(), json!(target)); }
            if to == src { m.insert("to_id".into(), json!(target)); }
            self.update(&aid, m);
        }
        self.quiet.set(true);
        self.remove(src);
        self.quiet.set(false);
        self.follow_arrows(&[target.to_string()], true);
        *self.sel.borrow_mut() = vec![target.to_string()];
    }

    /// Text einer Karte setzen und ihre Höhe anpassen
    fn set_card_text(&self, id: &str, text: &str) {
        let Some(st) = self.get(id) else { return };
        let Some(r) = f4(&st, "rect") else { return };
        let (w, h) = self.size();
        let hpx = crate::annot::card_height_plain(text, r[2] * w, fnum(&st, "size", 0.02) * h);
        let mut m = Map::new();
        m.insert("text".into(), json!(text));
        m.insert("rect".into(), json!([r[0], r[1], r[2], r5(hpx / h)]));
        self.update(id, m);
    }

    /// Freie Stelle für ein neues Teil (Größe in Anteilen) suchen, ausgehend von `pref`
    fn free_spot(&self, pref: (f64, f64), size: (f64, f64)) -> (f64, f64) {
        let (w, h) = self.size();
        let others: Vec<[f64; 4]> = self.objects.borrow().iter().filter(|o| fs(&o.1, "type") != "pointer").filter_map(|o| obj_bbox(&o.1)).collect();
        let fits = |x: f64, y: f64| x >= 0.0 && y >= 0.0 && x + size.0 <= 1.0 && y + size.1 <= 1.0 && !others.iter().any(|r| overlaps(&[x - 20.0 / w, y - 20.0 / h, size.0 + 40.0 / w, size.1 + 40.0 / h], r));
        if fits(pref.0, pref.1) { return pref; }
        let step = (size.0.max(size.1 * h / w) * w * 0.5).max(40.0);
        for ring in 1..14 {
            for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                let (x, y) = (pref.0 + dx * ring as f64 * step / w, pref.1 + dy * ring as f64 * step / h);
                if fits(x, y) { return (x, y); }
            }
        }
        (pref.0 + 30.0 / w, pref.1 + 30.0 / h)
    }

    // ---- Geste des Auswahl-Werkzeugs

    /// Liegt der Punkt auf einem Griff der einzelnen Auswahl?
    fn handle_at(&self, p: (f64, f64)) -> bool { self.handle_hit(p).is_some() }
    /// Griff der einzelnen Auswahl unter dem Punkt
    fn handle_hit(&self, p: (f64, f64)) -> Option<(String, HandleHit)> {
        let (w, h) = self.size();
        let id = { let s = self.sel.borrow(); if s.len() != 1 { return None; } s[0].clone() };
        let st = self.get(&id)?;
        let ty = fs(&st, "type");
        let near = |q: (f64, f64), r: f64| ((q.0 - p.0) * w).abs() <= r && ((q.1 - p.1) * h).abs() <= r;
        if matches!(ty.as_str(), "arrow" | "line") {
            let hs = arrow_handles(&st, w, h)?;
            // Enden zuerst (bei kurzen Pfeilen liegt die Mitte dicht daneben)
            for i in [1usize, 0, 2] { if near(hs[i], HANDLE_PX + 3.0) { return Some((id, HandleHit::Arrow(i))); } }
            return None;
        }
        if let Some((hp, _)) = scale_handle(&st) {
            return if near(hp, HANDLE_PX + 3.0) { Some((id, HandleHit::Scale)) } else { None };
        }
        let r = f4(&st, "rect")?;
        if !matches!(ty.as_str(), "rect" | "ellipse" | "card") { return None; }
        handle_points(&r).iter().enumerate().find(|(i, hp)| (ty != "card" || *i == 3 || *i == 7) && near(**hp, HANDLE_PX + 2.0)).map(|(i, _)| (id, HandleHit::Rect(i)))
    }
    fn sel_begin(&self, p: (f64, f64), shift: bool) { self.sel_begin_on(p, shift, None) }
    /// wie `sel_begin`, aber mit vorgegebenem Element (Klick mit einem Zeichenwerkzeug)
    fn sel_begin_on(&self, p: (f64, f64), shift: bool, forced: Option<String>) {
        let (w, h) = self.size();
        // Griff der einzelnen Auswahl?
        if let Some((id, hh)) = self.handle_hit(p) {
            if let Some(st) = self.get(&id) {
                let g = match hh {
                    HandleHit::Rect(i) => f4(&st, "rect").map(|r| Gesture::Resize { id, handle: i, orig: r }),
                    HandleHit::Arrow(i) => Some(Gesture::ArrowPoint { id, which: i, orig: st.clone() }),
                    HandleHit::Scale => scale_handle(&st).map(|(hp, a)| {
                        let anchor = (a.0 * w, a.1 * h);
                        Gesture::Scale { id, orig: st.clone(), anchor, d0: (hp.0 * w - anchor.0).hypot(hp.1 * h - anchor.1).max(4.0) }
                    }),
                };
                if let Some(g) = g {
                    self.push_undo();
                    *self.gesture.borrow_mut() = g;
                    return;
                }
            }
        }
        match forced.or_else(|| self.hit(p)) {
            Some(id) => {
                if shift {
                    let mut s = self.sel.borrow_mut();
                    if let Some(i) = s.iter().position(|x| *x == id) { s.remove(i); } else { s.push(id.clone()); }
                } else if !self.sel.borrow().contains(&id) {
                    *self.sel.borrow_mut() = vec![id.clone()];
                }
                let sel = self.sel.borrow().clone();
                if !sel.contains(&id) { *self.gesture.borrow_mut() = Gesture::None; self.area.queue_draw(); return; }
                self.push_undo();
                let ids = self.moving_set(&sel);
                let objs = self.objects.borrow();
                let orig = ids.iter().filter_map(|i| objs.iter().find(|o| &o.0 == i).cloned()).collect();
                drop(objs);
                *self.gesture.borrow_mut() = Gesture::Move { orig, sel };
            }
            None => {
                if !shift { self.sel.borrow_mut().clear(); }
                *self.gesture.borrow_mut() = Gesture::Rubber { a: p };
            }
        }
        self.area.queue_draw();
        self.sel_changed();
    }

    fn sel_update(&self, start: (f64, f64), p: (f64, f64), shift: bool, done: bool) {
        let (w, h) = self.size();
        let g = std::mem::take(&mut *self.gesture.borrow_mut());
        match &g {
            Gesture::Move { orig, sel } => {
                let (dx, dy) = (p.0 - start.0, p.1 - start.1);
                let ids: Vec<String> = orig.iter().map(|o| o.0.clone()).collect();
                // eine einzelne Karte über einer anderen: Baustein einfügen (Umschalt = nur ablegen)
                let one_card = sel.len() == 1 && orig.iter().find(|o| o.0 == sel[0]).map(|o| fs(&o.1, "type") == "card").unwrap_or(false);
                let merge = if one_card && !shift { self.merge_target_at(p, &ids) } else { None };
                let (ax, ay) = if merge.is_some() || (dx.abs() * w < 3.0 && dy.abs() * h < 3.0) {
                    self.guides.borrow_mut().clear();
                    (0.0, 0.0)
                } else {
                    let mut bb = None;
                    for (i, st) in orig { if sel.contains(i) { if let Some(r) = obj_bbox(st) { bb = Some(union(bb, r)); } } }
                    match bb { Some(b) => self.guides_for(&ids, [b[0] + dx, b[1] + dy, b[2], b[3]]), None => (0.0, 0.0) }
                };
                let mut changes = Vec::new();
                {
                    let mut objs = self.objects.borrow_mut();
                    for (id, st) in orig {
                        let mut v = st.clone();
                        let f = shift_obj(&mut v, dx + ax, dy + ay);
                        if let Some(o) = objs.iter_mut().find(|o| &o.0 == id) { o.1 = v; }
                        changes.push((id.clone(), f));
                    }
                }
                *self.merge_hint.borrow_mut() = merge.as_ref().map(|m| (m.0.clone(), m.2));
                if done {
                    self.guides.borrow_mut().clear();
                    *self.merge_hint.borrow_mut() = None;
                    if let Some((target, k, _)) = merge {
                        self.merge_into(&sel[0], &target, k);
                    } else if dx.abs() * w >= 1.0 || dy.abs() * h >= 1.0 {
                        for (id, f) in changes { if !f.is_empty() { self.update(&id, f); } }
                        self.follow_arrows(&ids, true);
                    } else {
                        // nur geklickt: Rückgängig-Schritt wieder weg
                        self.undo_stack.borrow_mut().pop();
                    }
                } else {
                    self.follow_arrows(&ids, false);
                    *self.gesture.borrow_mut() = g;
                }
            }
            Gesture::Resize { id, handle, orig } => {
                let r = *orig;
                let (mut x0, mut y0, mut x1, mut y1) = (r[0], r[1], r[0] + r[2], r[1] + r[3]);
                let (dx, dy) = (p.0 - start.0, p.1 - start.1);
                match handle { 0 | 6 | 7 => x0 += dx, 2 | 3 | 4 => x1 += dx, _ => {} }
                match handle { 0 | 1 | 2 => y0 += dy, 4 | 5 | 6 => y1 += dy, _ => {} }
                let (mw, mh) = (20.0 / w, 20.0 / h);
                if x1 - x0 < mw { if matches!(handle, 0 | 6 | 7) { x0 = x1 - mw; } else { x1 = x0 + mw; } }
                if y1 - y0 < mh { if matches!(handle, 0 | 1 | 2) { y0 = y1 - mh; } else { y1 = y0 + mh; } }
                let st = self.get(id);
                let is_card = st.as_ref().map(|s| fs(s, "type") == "card").unwrap_or(false);
                let rect = if is_card {
                    // Karten nur in der Breite; die Höhe ergibt sich aus dem Inhalt
                    let mw = 140.0 / w;
                    let (x0, x1) = if matches!(handle, 0 | 6 | 7) { (x0.min(x1 - mw), x1) } else { (x0, x1.max(x0 + mw)) };
                    let s = st.unwrap();
                    let hpx = crate::annot::card_height_plain(&fs(&s, "text"), (x1 - x0) * w, fnum(&s, "size", 0.02) * h);
                    [r5(x0), r[1], r5(x1 - x0), r5(hpx / h)]
                } else { [r5(x0), r5(y0), r5(x1 - x0), r5(y1 - y0)] };
                let mut m = Map::new();
                m.insert("rect".into(), json!(rect));
                if done {
                    self.update(id, m);
                    self.follow_arrows(&[id.clone()], true);
                } else {
                    {
                        let mut objs = self.objects.borrow_mut();
                        if let Some(o) = objs.iter_mut().find(|o| &o.0 == id) { if let Some(mm) = o.1.as_object_mut() { mm.insert("rect".into(), json!(rect)); } }
                    }
                    self.follow_arrows(&[id.clone()], false);
                    *self.gesture.borrow_mut() = g;
                }
            }
            Gesture::ArrowPoint { id, which, orig } => {
                let mut m = Map::new();
                if *which == 2 {
                    // Biegung: Abstand der Maus von der geraden Verbindung, wie beim Zeichnen gemessen
                    if let (Some(a), Some(b)) = (f2(orig, "from"), f2(orig, "to")) {
                        let (ax, ay, bx, by) = (a.0 * w, a.1 * h, b.0 * w, b.1 * h);
                        let len = (bx - ax).hypot(by - ay).max(1.0);
                        let (nx, ny) = (-(by - ay) / len, (bx - ax) / len);
                        let d = (p.0 * w - (ax + bx) / 2.0) * nx + (p.1 * h - (ay + by) / 2.0) * ny;
                        let mut c = (2.0 * d / len).clamp(-1.2, 1.2);
                        if c.abs() < 0.03 { c = 0.0; }
                        m.insert("curve".into(), json!((c * 1000.0).round() / 1000.0));
                    }
                } else {
                    let key = if *which == 0 { "from" } else { "to" };
                    let idk = if *which == 0 { "from_id" } else { "to_id" };
                    let mut q = (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0));
                    if done {
                        // Ende in einer Form: an ihrem Rand einrasten und ihr folgen, sonst lösen
                        let other = f2(orig, if *which == 0 { "to" } else { "from" }).unwrap_or(q);
                        let other_id = fs(orig, if *which == 0 { "to_id" } else { "from_id" });
                        let shape = self.objects.borrow().iter().rev()
                            .filter(|o| o.0 != *id && o.0 != other_id && matches!(fs(&o.1, "type").as_str(), "rect" | "ellipse" | "card" | "text" | "marker" | "icon"))
                            .find(|o| obj_bbox(&o.1).map(|r| q.0 >= r[0] && q.0 <= r[0] + r[2] && q.1 >= r[1] && q.1 <= r[1] + r[3]).unwrap_or(false))
                            .map(|o| (o.0.clone(), o.1.clone()));
                        match shape {
                            Some((sid, sst)) => {
                                if let Some(bp) = border_point(&sst, other) { q = bp; }
                                m.insert(idk.into(), json!(sid));
                            }
                            None => { if !fs(orig, idk).is_empty() { m.insert(idk.into(), json!("")); } }
                        }
                    }
                    m.insert(key.into(), json!([r5(q.0), r5(q.1)]));
                }
                if done {
                    self.update(id, m);
                } else {
                    {
                        let mut objs = self.objects.borrow_mut();
                        if let Some(o) = objs.iter_mut().find(|o| &o.0 == id) { if let Some(mm) = o.1.as_object_mut() { for (k, v) in m { mm.insert(k, v); } } }
                    }
                    *self.gesture.borrow_mut() = g;
                }
            }
            Gesture::Scale { id, orig, anchor, d0 } => {
                let ty = fs(orig, "type");
                let base = fnum(orig, "size", match ty.as_str() { "text" => 0.03, "icon" => 0.07, _ => 0.045 });
                let f = (p.0 * w - anchor.0).hypot(p.1 * h - anchor.1) / d0;
                let size = (base * f).clamp(0.012, 0.35);
                let mut m = Map::new();
                m.insert("size".into(), json!((size * 10000.0).round() / 10000.0));
                if done {
                    self.update(id, m);
                } else {
                    {
                        let mut objs = self.objects.borrow_mut();
                        if let Some(o) = objs.iter_mut().find(|o| &o.0 == id) { if let Some(mm) = o.1.as_object_mut() { for (k, v) in m { mm.insert(k, v); } } }
                    }
                    *self.gesture.borrow_mut() = g;
                }
            }
            Gesture::Rubber { a } => {
                let rr = [a.0.min(p.0), a.1.min(p.1), (a.0 - p.0).abs(), (a.1 - p.1).abs()];
                if done {
                    *self.rubber.borrow_mut() = None;
                    let hits: Vec<String> = self.objects.borrow().iter().filter(|o| fs(&o.1, "type") != "pointer")
                        .filter(|o| obj_bbox(&o.1).map(|q| overlaps(&rr, &q)).unwrap_or(false)).map(|o| o.0.clone()).collect();
                    let mut s = self.sel.borrow_mut();
                    for i in hits { if !s.contains(&i) { s.push(i); } }
                    drop(s);
                    self.sel_changed();
                } else {
                    *self.rubber.borrow_mut() = Some(rr);
                    *self.gesture.borrow_mut() = g;
                }
            }
            Gesture::None => {}
        }
        self.area.queue_draw();
    }

    /// Auswahl löschen (Entf)
    fn delete_sel(&self) {
        let ids = self.sel.borrow().clone();
        if ids.is_empty() { return; }
        self.push_undo();
        let all = self.moving_set(&ids);
        self.quiet.set(true);
        for i in &all { self.remove(i); }
        self.quiet.set(false);
        // Pfeile, die an Gelöschtem hingen, bleiben stehen, hängen aber nicht mehr
        self.sel.borrow_mut().clear();
        self.sel_changed();
    }
    /// Auswahl verdoppeln (Strg+D), 20 Pixel versetzt
    fn duplicate_sel(self: &Rc<Self>) {
        let ids = self.sel.borrow().clone();
        if ids.is_empty() { return; }
        self.push_undo();
        let (w, h) = self.size();
        let mut new_sel = Vec::new();
        self.quiet.set(true);
        for id in self.moving_set(&ids) {
            let Some(mut st) = self.get(&id) else { continue };
            shift_obj(&mut st, 20.0 / w, 20.0 / h);
            let Some(mut m) = st.as_object().cloned() else { continue };
            m.remove("id"); m.remove("from_id"); m.remove("to_id");
            let nid = self.add(m);
            if ids.contains(&id) { new_sel.push(nid); }
        }
        self.quiet.set(false);
        *self.sel.borrow_mut() = new_sel;
        self.sel_changed();
    }
    /// Auswahl mit den Pfeiltasten schieben
    fn nudge_sel(&self, dxp: f64, dyp: f64) {
        let ids = self.sel.borrow().clone();
        if ids.is_empty() { return; }
        self.push_undo();
        let (w, h) = self.size();
        let all = self.moving_set(&ids);
        for i in &all { self.shift_and_emit(i, dxp / w, dyp / h); }
        self.follow_arrows(&all, true);
    }
    /// Auswahl geändert: ist eine Karte gewählt, zeigt das Kartenfeld sie an
    fn sel_changed(&self) {}

    /// Auswahl, Griffe, Hilfslinien, Auswahlrahmen und Einfügelinie zeichnen (nur auf der Ebene, nie im Video)
    fn draw_ui(&self, cr: &cairo::Context, w: f64, h: f64) {
        let green = crate::model::parse_color("#00e676");
        let orange = crate::model::parse_color("#ff6a00");
        let sel = self.sel.borrow().clone();
        cr.set_line_width(1.5);
        for id in &sel {
            let Some(st) = self.get(id) else { continue };
            let Some(r) = obj_bbox(&st) else { continue };
            let (x, y, rw, rh) = (r[0] * w - 4.0, r[1] * h - 4.0, r[2] * w + 8.0, r[3] * h + 8.0);
            let ty = fs(&st, "type");
            let line = matches!(ty.as_str(), "arrow" | "line");
            if sel.len() == 1 && line {
                // Pfeil: runde Griffe an Anfang und Spitze, offener Griff in der Mitte für die Biegung
                if let Some(hs) = arrow_handles(&st, w, h) {
                    for (i, hp) in hs.iter().enumerate() {
                        let (hx, hy) = (hp.0 * w, hp.1 * h);
                        cr.arc(hx, hy, if i == 2 { HANDLE_PX / 2.0 + 1.5 } else { HANDLE_PX / 2.0 + 2.5 }, 0.0, std::f64::consts::TAU);
                        if i == 2 {
                            cr.set_source_rgba(0.016, 0.075, 0.094, 0.6);
                            let _ = cr.fill_preserve();
                            cr.set_source_rgb(green.0, green.1, green.2);
                        } else {
                            cr.set_source_rgb(0.016, 0.075, 0.094);
                            let _ = cr.fill_preserve();
                            if i == 1 { cr.set_source_rgb(orange.0, orange.1, orange.2); } else { cr.set_source_rgb(green.0, green.1, green.2); }
                        }
                        cr.set_line_width(2.0);
                        let _ = cr.stroke();
                    }
                    cr.set_line_width(1.5);
                }
                continue;
            }
            cr.set_source_rgba(green.0, green.1, green.2, 0.95);
            cr.set_dash(&[6.0, 4.0], 0.0);
            cr.rectangle(x, y, rw, rh);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
            if sel.len() == 1 {
                if let Some((hp, _)) = scale_handle(&st) {
                    let (hx, hy) = (hp.0 * w + 4.0, hp.1 * h + 4.0);
                    cr.rectangle(hx - HANDLE_PX / 2.0 - 1.0, hy - HANDLE_PX / 2.0 - 1.0, HANDLE_PX + 2.0, HANDLE_PX + 2.0);
                    cr.set_source_rgb(0.016, 0.075, 0.094);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgb(green.0, green.1, green.2);
                    let _ = cr.stroke();
                }
                if ty == "marker" {
                    // Hinweis unter der gewählten Nummer
                    let t = "Ziffer tippen = Zahl ändern";
                    let fsz = 12.0;
                    let layout = pangocairo::functions::create_layout(cr);
                    let mut fd = gtk::pango::FontDescription::from_string("Sans");
                    fd.set_absolute_size(fsz * gtk::pango::SCALE as f64);
                    layout.set_font_description(Some(&fd));
                    layout.set_text(t);
                    let (tw, th) = layout.pixel_size();
                    let (bx, by) = (x + rw / 2.0 - tw as f64 / 2.0 - 6.0, y + rh + 6.0);
                    crate::ui::rounded_rect(cr, bx, by, tw as f64 + 12.0, th as f64 + 6.0, 5.0);
                    cr.set_source_rgba(0.016, 0.075, 0.094, 0.92);
                    let _ = cr.fill();
                    cr.move_to(bx + 6.0, by + 3.0);
                    cr.set_source_rgb(green.0, green.1, green.2);
                    pangocairo::functions::show_layout(cr, &layout);
                }
                if let (true, Some(rr)) = (matches!(ty.as_str(), "rect" | "ellipse" | "card"), f4(&st, "rect")) {
                    for (i, hp) in handle_points(&rr).iter().enumerate() {
                        if ty == "card" && i != 3 && i != 7 { continue; }
                        let (hx, hy) = (hp.0 * w, hp.1 * h);
                        cr.rectangle(hx - HANDLE_PX / 2.0 - 1.0, hy - HANDLE_PX / 2.0 - 1.0, HANDLE_PX + 2.0, HANDLE_PX + 2.0);
                        cr.set_source_rgb(0.016, 0.075, 0.094);
                        let _ = cr.fill_preserve();
                        cr.set_source_rgb(green.0, green.1, green.2);
                        let _ = cr.stroke();
                    }
                }
            }
        }
        cr.set_source_rgba(orange.0, orange.1, orange.2, 0.95);
        cr.set_line_width(1.5);
        for g in self.guides.borrow().iter() {
            cr.move_to(g[0] * w, g[1] * h);
            cr.line_to(g[2] * w, g[3] * h);
            let _ = cr.stroke();
        }
        if let Some(r) = *self.rubber.borrow() {
            cr.rectangle(r[0] * w, r[1] * h, r[2] * w, r[3] * h);
            cr.set_source_rgba(green.0, green.1, green.2, 0.12);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(green.0, green.1, green.2, 0.9);
            let _ = cr.stroke();
        }
        if let Some((id, y)) = self.merge_hint.borrow().clone() {
            if let Some(r) = self.get(&id).and_then(|s| f4(&s, "rect")) {
                // Karte hervorheben und Einfügelinie
                crate::ui::rounded_rect(cr, r[0] * w - 3.0, r[1] * h - 3.0, r[2] * w + 6.0, r[3] * h + 6.0, 10.0);
                cr.set_source_rgba(green.0, green.1, green.2, 0.9);
                cr.set_line_width(2.5);
                let _ = cr.stroke();
                cr.set_line_width(3.5);
                cr.move_to(r[0] * w + 10.0, y * h);
                cr.line_to((r[0] + r[2]) * w - 10.0, y * h);
                let _ = cr.stroke();
                for xx in [r[0] * w + 10.0, (r[0] + r[2]) * w - 10.0] { cr.arc(xx, y * h, 4.0, 0.0, std::f64::consts::TAU); let _ = cr.fill(); }
            }
        }
    }
}


/// Kartentext aus Kennzeichnungen und Einträgen
fn card_text(tags: &[String], lines: &[String]) -> String {
    let mut t = String::new();
    for x in tags.iter().chain(lines.iter()) { t.push_str(x); t.push('\n'); }
    t
}

/// Bezeichnung eines Bausteins in der Leiste
fn element_label(k: &str) -> &'static str {
    match k { "card" => "Projektkarte", "head" => "Überschrift", "note" => "Notiz", "task" => "To-do", "img" => "Bild", "vid" => "Video", "link" => "Link", "file" => "Datei", "col" => "Farben", "con" => "Verbindung", _ => "Baustein" }
}

/// Bausteine und Symbole aus der Leiste ziehen: Solange die Maustaste gedrückt ist, gehen alle
/// Bewegungen an die Leiste (auch außerhalb), daraus ergibt sich die Stelle auf der Zeichenfläche.
/// Ein kurzer Klick ohne Ziehen ruft `on_click` auf.
fn attach_drag(board: &Rc<Board>, w: &gtk::Widget, kind: String, on_click: Rc<dyn Fn()>) {
    let g = gtk::GestureDrag::new();
    g.set_button(gdk::BUTTON_PRIMARY);
    let start = Rc::new(Cell::new((0.0, 0.0)));
    { let st = start.clone(); g.connect_drag_begin(move |_, x, y| st.set((x, y))); }
    {
        let (bd, st, ww, k) = (Rc::downgrade(board), start.clone(), w.clone(), kind.clone());
        g.connect_drag_update(move |_, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            if dx.hypot(dy) < 6.0 { return; }
            let s = st.get();
            let p = b.bar_to_canvas(&ww, (s.0 + dx, s.1 + dy));
            *b.drop_hint.borrow_mut() = p.map(|p| (k.clone(), p));
            b.area.queue_draw();
        });
    }
    {
        let (bd, st, ww) = (Rc::downgrade(board), start, w.clone());
        g.connect_drag_end(move |_, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            b.drop_hint.borrow_mut().take();
            b.area.queue_draw();
            if dx.hypot(dy) < 6.0 { on_click(); return; }
            let s = st.get();
            if let Some(p) = b.bar_to_canvas(&ww, (s.0 + dx, s.1 + dy)) { b.drop_element(&kind, p); }
        });
    }
    w.add_controller(g);
}

impl Board {
    /// Punkt in einem Element der Leiste -> Stelle auf der Zeichenfläche (0..1); None über der Leiste selbst
    fn bar_to_canvas(&self, w: &gtk::Widget, pt: (f64, f64)) -> Option<(f64, f64)> {
        let q = w.compute_point(&self.bar, &gtk::graphene::Point::new(pt.0 as f32, pt.1 as f32))?;
        let (bx, by) = (q.x() as f64, q.y() as f64);
        let (bw, bh) = (self.bar.width() as f64, self.bar.height() as f64);
        if bx >= 0.0 && by >= 0.0 && bx <= bw && by <= bh { return None; }
        if self.embedded {
            // Leiste und Fläche liegen im selben Fenster: direkt umrechnen
            let a = w.compute_point(&self.area, &gtk::graphene::Point::new(pt.0 as f32, pt.1 as f32))?;
            let (v, vis) = self.view();
            let (ax, ay) = (a.x() as f64, a.y() as f64);
            if ax < vis[0] || ay < vis[1] || ax > vis[0] + vis[2] || ay > vis[1] + vis[3] { return None; }
            return Some(((ax - v[0]) / v[2], (ay - v[1]) / v[3]));
        }
        let (cw, ch) = self.size();
        let o = self.opts.borrow();
        let x0 = if o.right { cw - 10.0 - bw } else { 10.0 };
        let (x, y) = ((x0 + bx) / cw, (o.top.max(0) as f64 + by) / ch);
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) { return None; }
        Some((x, y))
    }
    /// oberste Karte unter dem Punkt
    fn card_at(&self, p: (f64, f64)) -> Option<String> {
        self.objects.borrow().iter().rev().filter(|o| fs(&o.1, "type") == "card")
            .find(|o| f4(&o.1, "rect").map(|r| p.0 >= r[0] && p.0 <= r[0] + r[2] && p.1 >= r[1] && p.1 <= r[1] + r[3]).unwrap_or(false)).map(|o| o.0.clone())
    }
    /// Zeilen einer Karte in Pixeln: Rahmen (px), Grundschrift, Zeilen, Überschrift-Eintrag
    fn card_geo(&self, id: &str) -> Option<([f64; 4], f64, Vec<crate::annot::CardRow>, Option<usize>)> {
        let st = self.get(id)?;
        let r = f4(&st, "rect")?;
        let (w, h) = self.size();
        let base = fnum(&st, "size", 0.02) * h;
        let text = fs(&st, "text");
        let (rows, _) = crate::annot::card_rows(&text, r[2] * w, base);
        Some(([r[0] * w, r[1] * h, r[2] * w, r[3] * h], base, rows, crate::annot::card_parse(&text).title_src))
    }
    /// Eintrag der Karte unter dem Punkt
    fn card_row_at(&self, id: &str, p: (f64, f64)) -> Option<usize> {
        let (r, _, rows, _) = self.card_geo(id)?;
        let (w, h) = self.size();
        let ly = p.1 * h - r[1];
        rows.iter().find(|row| ly >= row.y0 - 3.0 && ly <= row.y1 + 3.0).map(|row| row.item)
    }
    /// Einfügestelle in einer Karte: Eintrag, vor dem eingefügt wird, und Höhe der Linie (px ab Kartenoberkante)
    fn card_insert_index(&self, id: &str, p: (f64, f64)) -> (usize, f64) {
        let Some((r, base, rows, title)) = self.card_geo(id) else { return (0, 0.0) };
        let (_, h) = self.size();
        let n = self.get(id).map(|st| card_lines(&fs(&st, "text")).1.len()).unwrap_or(0);
        let ly = p.1 * h - r[1];
        let mut idx = n;
        let mut y = rows.last().map(|x| x.y1).unwrap_or(base * 1.1);
        for row in &rows {
            if Some(row.item) == title { continue; }
            if ly < (row.y0 + row.y1) / 2.0 { idx = row.item; y = row.y0; break; }
        }
        if let Some(t) = title {
            if idx <= t { idx = t + 1; y = rows.iter().find(|x| x.item == t).map(|x| x.y1).unwrap_or(y); }
        }
        (idx, y)
    }
    /// Kartentext nur hier ändern (ohne Meldung), Höhe anpassen – für die laufende Eingabe
    fn card_set_local(&self, id: &str, text: &str) {
        let (w, h) = self.size();
        let mut objs = self.objects.borrow_mut();
        let Some(o) = objs.iter_mut().find(|o| o.0 == id) else { return };
        let Some(r) = f4(&o.1, "rect") else { return };
        let hpx = crate::annot::card_height_plain(text, r[2] * w, fnum(&o.1, "size", 0.02) * h);
        if let Some(m) = o.1.as_object_mut() {
            m.insert("text".into(), json!(text));
            m.insert("rect".into(), json!([r[0], r[1], r[2], r5(hpx / h)]));
        }
    }
    /// Objekt hier auf einen früheren Stand setzen (ohne Meldung)
    fn restore_local(&self, id: &str, st: Value) {
        if let Some(o) = self.objects.borrow_mut().iter_mut().find(|o| o.0 == id) { o.1 = st; }
    }
    /// neue Projektkarte, oben links bei `tl` (0..1)
    fn new_card(self: &Rc<Self>, tl: (f64, f64), text: &str) -> String {
        let (sw, sh) = self.size();
        let (wf, size) = (0.22, 0.02);
        let hf = crate::annot::card_height_plain(text, wf * sw, size * sh) / sh;
        let (x, y) = ((tl.0).clamp(0.0, 1.0 - wf), (tl.1).clamp(0.0, (1.0 - hf).max(0.0)));
        let mut m = Map::new();
        m.insert("type".into(), json!("card"));
        m.insert("text".into(), json!(text));
        m.insert("size".into(), json!(size));
        m.insert("color".into(), json!("#00e676"));
        m.insert("rect".into(), json!([r5(x), r5(y), wf, r5(hf)]));
        let id = self.add(m);
        *self.sel.borrow_mut() = vec![id.clone()];
        id
    }
    /// fertige Zeile in eine Karte einfügen (mit Rückgängig)
    fn card_insert_line(&self, id: &str, idx: usize, line: &str) {
        let Some(st) = self.get(id) else { return };
        let (tags, mut lines) = card_lines(&fs(&st, "text"));
        lines.insert(idx.min(lines.len()), line.to_string());
        self.push_undo();
        self.set_card_text(id, &card_text(&tags, &lines));
    }
    /// Baustein aus der Leiste an dieser Stelle ablegen: in die Karte darunter oder als neue Karte
    fn drop_element(self: &Rc<Self>, kind: &str, p: (f64, f64)) {
        self.commit_edit(false);
        if !self.drawing.get() { self.set_drawing(true); }
        if let Some(icon) = kind.strip_prefix("sym:") {
            let mut m = Map::new();
            m.insert("type".into(), json!("icon"));
            m.insert("icon".into(), json!(icon));
            m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
            m.insert("size".into(), json!(0.07));
            self.add(m);
            return;
        }
        if kind == "card" {
            let id = self.new_card((p.0 - 0.01, p.1 - 0.01), "# Projektkarte\n");
            self.start_new_line(&id, 0, "card");
            return;
        }
        let (id, idx) = match self.card_at(p) {
            Some(id) => { let i = self.card_insert_index(&id, p).0; (id, i) }
            None => (self.new_card((p.0 - 0.01, p.1 - 0.01), "# Projektkarte\n"), 1),
        };
        self.insert_element(&id, idx, kind);
    }
    /// Klick auf einen Baustein: in die gewählte Karte (ans Ende) oder in eine neue an freier Stelle
    fn click_element(self: &Rc<Self>, kind: &str) {
        self.commit_edit(false);
        if !self.drawing.get() { self.set_drawing(true); }
        let chosen = { let s = self.sel.borrow(); if s.len() == 1 { Some(s[0].clone()) } else { None } }
            .filter(|i| self.get(i).map(|v| fs(&v, "type") == "card").unwrap_or(false));
        let free = || {
            let (sw, sh) = self.size();
            let hf = crate::annot::card_height_plain("# Projektkarte\nNotiz\n", 0.22 * sw, 0.02 * sh) / sh;
            let pref = if self.opts.borrow().right { (0.04, 0.08) } else { (0.74, 0.08) };
            self.free_spot(pref, (0.22, hf))
        };
        if kind == "card" {
            let id = self.new_card(free(), "# Projektkarte\n");
            self.start_new_line(&id, 0, "card");
            return;
        }
        let id = match chosen { Some(id) => id, None => self.new_card(free(), "# Projektkarte\n") };
        let n = self.get(&id).map(|st| card_lines(&fs(&st, "text")).1.len()).unwrap_or(0);
        self.insert_element(&id, n, kind);
    }
    /// Baustein in eine Karte einfügen und gleich bearbeiten (Bild, Video, Datei: Datei wählen)
    fn insert_element(self: &Rc<Self>, id: &str, idx: usize, kind: &str) {
        *self.sel.borrow_mut() = vec![id.to_string()];
        if matches!(kind, "img" | "vid" | "file") { self.pick_file(id, idx, kind); return; }
        let Some(st) = self.get(id) else { return };
        let text = fs(&st, "text");
        let (tags, mut lines) = card_lines(&text);
        let has_title = lines.iter().any(|l| l.starts_with("# "));
        let pre = prefix_of(kind, has_title);
        let idx = idx.min(lines.len());
        lines.insert(idx, format!("{pre}{}", placeholder(kind)));
        self.card_set_local(id, &card_text(&tags, &lines));
        *self.edit.borrow_mut() = Some(Edit {
            target: EditTarget::Card { id: id.into(), item: idx, prefix: pre.into(), kind: kind.into(), new: true },
            text: String::new(), caret: 0, orig: Some((text, st)), all: false,
        });
        self.area.queue_draw();
    }
    /// vorhandene Zeile einer neuen Karte (Überschrift „Projektkarte“) sofort bearbeiten
    fn start_new_line(&self, id: &str, item: usize, kind: &str) {
        let Some(st) = self.get(id) else { return };
        let text = fs(&st, "text");
        let (_, lines) = card_lines(&text);
        let Some(l) = lines.get(item) else { return };
        let (prefix, _, _) = split_line(l);
        *self.edit.borrow_mut() = Some(Edit {
            target: EditTarget::Card { id: id.into(), item, prefix, kind: kind.into(), new: true },
            text: String::new(), caret: 0, orig: Some((text, st)), all: false,
        });
        self.area.queue_draw();
    }
    /// Bild, Video oder Datei wählen und als Zeile einfügen
    fn pick_file(self: &Rc<Self>, id: &str, idx: usize, kind: &str) {
        let was = self.drawing.get();
        // während der Auswahl klickt die Maus durch, damit der Dialog bedienbar ist
        self.set_drawing(false);
        let d = gtk::FileDialog::new();
        d.set_title(match kind { "img" => "Bild für die Karte", "vid" => "Video für die Karte", _ => "Datei für die Karte" });
        if kind != "file" {
            let f = gtk::FileFilter::new();
            f.set_name(Some(if kind == "img" { "Bilder" } else { "Videos" }));
            f.add_mime_type(if kind == "img" { "image/*" } else { "video/*" });
            let list = gio::ListStore::new::<gtk::FileFilter>();
            list.append(&f);
            d.set_filters(Some(&list));
        }
        let (bd, id, kind) = (Rc::downgrade(self), id.to_string(), kind.to_string());
        d.open(None::<&gtk::Window>, gio::Cancellable::NONE, move |r| {
            let Some(b) = bd.upgrade() else { return };
            if was { b.set_drawing(true); }
            let Ok(f) = r else { return };
            let Some(path) = f.path() else { return };
            b.card_insert_line(&id, idx, &format!("{}{}", prefix_of(&kind, true), path.display()));
        });
    }

    /// Doppelklick bzw. Text-Werkzeug: Zeile einer Karte oder einen Text bearbeiten
    fn start_edit_at(&self, id: &str, p: (f64, f64)) -> bool {
        let Some(st) = self.get(id) else { return false };
        match fs(&st, "type").as_str() {
            "card" => {
                let Some(item) = self.card_row_at(id, p) else { return false };
                let text = fs(&st, "text");
                let (_, lines) = card_lines(&text);
                let Some(l) = lines.get(item) else { return false };
                let (prefix, content, kind) = split_line(l);
                let caret = content.len();
                *self.edit.borrow_mut() = Some(Edit { target: EditTarget::Card { id: id.into(), item, prefix, kind: kind.into(), new: false }, text: content, caret, orig: Some((text, st)), all: false });
                *self.sel.borrow_mut() = vec![id.to_string()];
            }
            "text" => {
                let t = fs(&st, "text");
                let caret = t.len();
                *self.edit.borrow_mut() = Some(Edit { target: EditTarget::Text(id.into()), text: t, caret, orig: None, all: false });
                self.sel.borrow_mut().clear();
            }
            _ => return false,
        }
        self.area.queue_draw();
        true
    }
    fn start_text(&self, p: (f64, f64)) {
        *self.edit.borrow_mut() = Some(Edit { target: EditTarget::NewText(p), text: String::new(), caret: 0, orig: None, all: false });
        self.area.queue_draw();
    }
    /// Eingabe abschließen; `cont`: mit Enter beendet (bei Aufgaben folgt gleich die nächste)
    fn commit_edit(self: &Rc<Self>, cont: bool) {
        let Some(e) = self.edit.borrow_mut().take() else { return };
        match e.target {
            EditTarget::NewText(p) => {
                if !e.text.trim().is_empty() {
                    let mut m = Map::new();
                    m.insert("type".into(), json!("text"));
                    m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
                    m.insert("text".into(), json!(e.text.trim_end()));
                    m.insert("size".into(), json!(0.04));
                    m.insert("color".into(), json!(self.color()));
                    self.add(m);
                }
            }
            EditTarget::Text(id) => {
                let old = self.get(&id).map(|v| fs(&v, "text")).unwrap_or_default();
                if e.text.trim().is_empty() { self.remove(&id); }
                else if e.text != old {
                    self.push_undo();
                    let mut m = Map::new();
                    m.insert("text".into(), json!(e.text.trim_end()));
                    self.update(&id, m);
                }
            }
            EditTarget::Card { id, item, prefix, kind, .. } => {
                let Some((otext, ost)) = e.orig else { return };
                let cur = self.get(&id).map(|v| fs(&v, "text")).unwrap_or_default();
                // erst den alten Stand zurück, damit Rückgängig ihn kennt
                self.restore_local(&id, ost);
                let (tags, mut lines) = card_lines(&cur);
                let content = e.text.replace('\n', " ").trim().to_string();
                if item < lines.len() {
                    if content.is_empty() {
                        if kind == "card" { lines[item] = "# Projektkarte".into(); } else { lines.remove(item); }
                    } else {
                        lines[item] = format!("{prefix}{content}");
                    }
                }
                let text = card_text(&tags, &lines);
                if text != otext { self.push_undo(); self.set_card_text(&id, &text); }
                self.follow_arrows(&[id.clone()], true);
                // To-do-Liste: Enter legt gleich die nächste Aufgabe an
                if cont && kind == "task" && !content.is_empty() { self.insert_element(&id, item + 1, "task"); }
            }
        }
        self.area.queue_draw();
    }
    fn cancel_edit(&self) {
        let Some(e) = self.edit.borrow_mut().take() else { return };
        if let (EditTarget::Card { id, .. }, Some((_, ost))) = (&e.target, e.orig) { self.restore_local(id, ost); }
        self.area.queue_draw();
    }
    /// Eingabe geändert: Karte zeigt den Stand gleich an (Höhe wächst mit)
    fn edit_changed(&self) {
        let e = self.edit.borrow().clone();
        if let Some(Edit { target: EditTarget::Card { id, item, prefix, kind, .. }, text, .. }) = e {
            let Some(st) = self.get(&id) else { return };
            let (tags, mut lines) = card_lines(&fs(&st, "text"));
            if let Some(l) = lines.get_mut(item) {
                let c = text.replace('\n', " ");
                *l = format!("{prefix}{}", if c.trim().is_empty() { placeholder(&kind).to_string() } else { c });
            }
            self.card_set_local(&id, &card_text(&tags, &lines));
        }
        self.area.queue_draw();
    }
    fn edit_insert(&self, s: &str) {
        {
            let mut g = self.edit.borrow_mut();
            let Some(e) = g.as_mut() else { return };
            let card = matches!(e.target, EditTarget::Card { .. });
            let s: String = if card { s.replace(['\n', '\r'], " ") } else { s.to_string() };
            if e.all { e.text.clear(); e.caret = 0; e.all = false; }
            e.text.insert_str(e.caret, &s);
            e.caret += s.len();
        }
        self.edit_changed();
    }
    /// Taste während der Eingabe; true = verarbeitet
    fn edit_key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> bool {
        if self.edit.borrow().is_none() { return false; }
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let free_text = matches!(self.edit.borrow().as_ref().map(|e| &e.target), Some(EditTarget::NewText(_)) | Some(EditTarget::Text(_)));
        match key {
            gdk::Key::Escape => { self.cancel_edit(); return true; }
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                if shift && free_text { self.edit_insert("\n"); } else { self.commit_edit(true); }
                return true;
            }
            gdk::Key::Tab => { self.commit_edit(false); return true; }
            gdk::Key::a | gdk::Key::A if ctrl => {
                if let Some(e) = self.edit.borrow_mut().as_mut() { e.all = !e.text.is_empty(); }
                self.area.queue_draw();
                return true;
            }
            _ => {}
        }
        let moved = {
            let mut g = self.edit.borrow_mut();
            let e = g.as_mut().unwrap();
            // alles markiert: Löschen leert, Pfeiltasten heben die Markierung auf
            if e.all {
                match key {
                    gdk::Key::BackSpace | gdk::Key::Delete | gdk::Key::KP_Delete => { e.text.clear(); e.caret = 0; e.all = false; }
                    gdk::Key::Left | gdk::Key::KP_Left | gdk::Key::Home | gdk::Key::KP_Home => { e.all = false; e.caret = 0; }
                    gdk::Key::Right | gdk::Key::KP_Right | gdk::Key::End | gdk::Key::KP_End => { e.all = false; e.caret = e.text.len(); }
                    _ => {}
                }
            }
            let prev = e.text[..e.caret].chars().next_back().map(|c| e.caret - c.len_utf8());
            let next = e.text[e.caret..].chars().next().map(|c| e.caret + c.len_utf8());
            match key {
                gdk::Key::BackSpace => { if let Some(p) = prev { e.text.replace_range(p..e.caret, ""); e.caret = p; } Some(true) }
                gdk::Key::Delete | gdk::Key::KP_Delete => { if let Some(n) = next { e.text.replace_range(e.caret..n, ""); } Some(true) }
                gdk::Key::Left | gdk::Key::KP_Left => { if let Some(p) = prev { e.caret = p; } Some(false) }
                gdk::Key::Right | gdk::Key::KP_Right => { if let Some(n) = next { e.caret = n; } Some(false) }
                gdk::Key::Home | gdk::Key::KP_Home => { e.caret = 0; Some(false) }
                gdk::Key::End | gdk::Key::KP_End => { e.caret = e.text.len(); Some(false) }
                _ => None,
            }
        };
        if let Some(changed) = moved { if changed { self.edit_changed(); } else { self.area.queue_draw(); } return true; }
        if ctrl {
            if key == gdk::Key::v || key == gdk::Key::V {
                let bd = Rc::downgrade(self);
                gtk::prelude::WidgetExt::display(&self.canvas).clipboard().read_text_async(gio::Cancellable::NONE, move |r: Result<Option<glib::GString>, glib::Error>| {
                    if let (Some(b), Ok(Some(t))) = (bd.upgrade(), r) { b.edit_insert(t.as_str()); }
                });
            }
            return true;
        }
        if let Some(c) = key.to_unicode() {
            if !c.is_control() { let mut buf = [0u8; 4]; self.edit_insert(c.encode_utf8(&mut buf)); }
        }
        true
    }
    /// Kästchen einer Aufgabe unter dem Punkt abhaken (oder den Haken entfernen)
    fn toggle_check_at(&self, p: (f64, f64)) -> bool {
        let Some(id) = self.card_at(p) else { return false };
        let Some((r, _, rows, _)) = self.card_geo(&id) else { return false };
        let (w, h) = self.size();
        let (lx, ly) = (p.0 * w - r[0], p.1 * h - r[1]);
        for row in rows {
            let Some(c) = row.check else { continue };
            let m = 6.0;
            if lx < c[0] - m || lx > c[0] + c[2] + m || ly < c[1] - m || ly > c[1] + c[2] + m { continue; }
            let Some(st) = self.get(&id) else { return false };
            let (tags, mut lines) = card_lines(&fs(&st, "text"));
            let Some(l) = lines.get_mut(row.item) else { return false };
            if let Some(rest) = l.strip_prefix("[ ]") { *l = format!("[x]{rest}"); }
            else if let Some(rest) = l.strip_prefix("[x]").or_else(|| l.strip_prefix("[X]")) { *l = format!("[ ]{rest}"); }
            else { return false; }
            self.push_undo();
            self.set_card_text(&id, &card_text(&tags, &lines));
            return true;
        }
        false
    }
    /// neuer Abschnitt: Stand festhalten, Tafel leeren (im Editor eine Kapitelmarke)
    fn new_section(self: &Rc<Self>) {
        self.commit_edit(false);
        let n = self.section.get() + 1;
        self.section.set(n);
        let mut line = json!({"op": "abschnitt", "n": n});
        if !self.monitor().is_empty() { line["monitor"] = json!(self.monitor()); }
        emit(&line);
        self.clear();
        self.undo_stack.borrow_mut().clear();
        self.redo_stack.borrow_mut().clear();
    }

    /// Eingabefeld, Vorschau beim Ziehen aus der Leiste
    fn draw_edit(&self, cr: &cairo::Context, w: f64, h: f64) {
        let lay = |t: &str, size: f64, bold: bool, width: Option<f64>| {
            let l = pangocairo::functions::create_layout(cr);
            let mut fd = gtk::pango::FontDescription::from_string(if bold { "Inter, Sans Bold" } else { "Inter, Sans" });
            if bold { fd.set_weight(gtk::pango::Weight::Bold); }
            fd.set_absolute_size(size.max(4.0) * gtk::pango::SCALE as f64);
            l.set_font_description(Some(&fd));
            if let Some(wd) = width { l.set_width((wd * gtk::pango::SCALE as f64) as i32); l.set_wrap(gtk::pango::WrapMode::WordChar); }
            l.set_text(t);
            l
        };
        // dunkelgrau hinterlegt, damit der Text beim Tippen auf jedem Hintergrund lesbar ist
        let bg = |x: f64, y: f64, bw: f64, bh: f64, r: f64| {
            crate::ui::rounded_rect(cr, x, y, bw, bh, r);
            cr.set_source_rgba(0.16, 0.18, 0.20, 0.96);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.0, 0.902, 0.463, 0.9);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
        };
        let caret = |l: &gtk::pango::Layout, x: f64, y: f64, idx: usize| {
            let pos = l.index_to_pos(idx as i32);
            let s = gtk::pango::SCALE as f64;
            cr.set_source_rgb(0.0, 0.902, 0.463);
            cr.rectangle(x + pos.x() as f64 / s, y + pos.y() as f64 / s, 2.0, (pos.height() as f64 / s).max(8.0));
            let _ = cr.fill();
        };
        if let Some(e) = self.edit.borrow().as_ref() {
            match &e.target {
                EditTarget::NewText(_) | EditTarget::Text(_) => {
                    let (p, size, c, tst) = match &e.target {
                        EditTarget::NewText(p) => (*p, 0.04, self.color(), Value::Null),
                        EditTarget::Text(id) => match self.get(id) { Some(st) => (f2(&st, "pos").unwrap_or((0.1, 0.1)), fnum(&st, "size", 0.04), fs(&st, "color"), st.clone()), None => return },
                        _ => unreachable!(),
                    };
                    let size = size * h;
                    let empty = e.text.is_empty();
                    let l = lay(if empty { "Text eingeben …" } else { &e.text }, size, true, None);
                    let (tw, th) = l.pixel_size();
                    let pad = size * 0.25;
                    let (x, y) = text_origin(&tst, p, tw as f64, th as f64, w, h);
                    bg(x - pad, y - pad * 0.6, tw as f64 + pad * 2.0, th as f64 + pad * 1.2, size * 0.2);
                    let k = col(&c);
                    if e.all { cr.rectangle(x, y, tw as f64, th as f64); cr.set_source_rgba(0.0, 0.902, 0.463, 0.35); let _ = cr.fill(); }
                    if empty { cr.set_source_rgba(1.0, 1.0, 1.0, 0.45); } else { cr.set_source_rgba(k.0, k.1, k.2, 1.0); }
                    cr.move_to(x, y);
                    pangocairo::functions::show_layout(cr, &l);
                    caret(&l, x, y, if empty { 0 } else { e.caret });
                }
                EditTarget::Card { id, item, prefix, kind, .. } => {
                    let Some((r, base, rows, title)) = self.card_geo(id) else { return };
                    let Some(row) = rows.iter().find(|x| x.item == *item) else { return };
                    let pad = base * 1.1;
                    let (size, bold) = if Some(*item) == title { (base * 1.55, true) } else if prefix.starts_with('#') { (base * 1.05, true) } else { (base * 0.95, false) };
                    let off = if row.check.is_some() { base * 1.15 + base * 0.6 } else { 0.0 };
                    let x = r[0] + pad + off;
                    let wd = r[2] - pad * 2.0 - off;
                    let empty = e.text.is_empty();
                    let l = lay(if empty { placeholder(kind) } else { &e.text }, size, bold, Some(wd));
                    let th = l.pixel_size().1 as f64;
                    let y = r[1] + row.y0;
                    bg(x - base * 0.35, y - base * 0.2, wd + base * 0.7, (row.y1 - row.y0).max(th) + base * 0.4, base * 0.3);
                    if e.all { let (tw, _) = l.pixel_size(); cr.rectangle(x, y, tw as f64, th); cr.set_source_rgba(0.0, 0.902, 0.463, 0.35); let _ = cr.fill(); }
                    if empty { cr.set_source_rgba(1.0, 1.0, 1.0, 0.4); } else { cr.set_source_rgb(0.961, 0.973, 0.98); }
                    cr.move_to(x, y);
                    pangocairo::functions::show_layout(cr, &l);
                    caret(&l, x, y, if empty { 0 } else { e.caret });
                }
            }
        }
        if let Some((kind, p)) = self.drop_hint.borrow().clone() {
            // Einfügelinie in der Karte unter dem Zeiger
            if !kind.starts_with("sym:") && kind != "card" {
                if let Some(id) = self.card_at(p) {
                    if let Some((r, base, ..)) = self.card_geo(&id) {
                        let (_, y) = self.card_insert_index(&id, p);
                        let yy = r[1] + y;
                        crate::ui::rounded_rect(cr, r[0] - 3.0, r[1] - 3.0, r[2] + 6.0, r[3] + 6.0, base * 0.7);
                        cr.set_source_rgba(0.0, 0.902, 0.463, 0.9);
                        cr.set_line_width(2.0);
                        let _ = cr.stroke();
                        cr.set_line_width(3.0);
                        cr.move_to(r[0] + base * 0.8, yy);
                        cr.line_to(r[0] + r[2] - base * 0.8, yy);
                        let _ = cr.stroke();
                        for xx in [r[0] + base * 0.8, r[0] + r[2] - base * 0.8] { cr.arc(xx, yy, 4.0, 0.0, std::f64::consts::TAU); let _ = cr.fill(); }
                    }
                }
            }
            let (x, y) = (p.0 * w, p.1 * h);
            if let Some(icon) = kind.strip_prefix("sym:") {
                if let Some(s) = icon_surface(icon) {
                    let d = 0.07 * h;
                    let _ = cr.save();
                    cr.translate(x - d / 2.0, y - d / 2.0);
                    cr.scale(d / s.width() as f64, d / s.height() as f64);
                    let _ = cr.set_source_surface(&s, 0.0, 0.0);
                    let _ = cr.paint_with_alpha(0.7);
                    let _ = cr.restore();
                }
            } else {
                let l = lay(&format!("+ {}", element_label(&kind)), 14.0, true, None);
                let (tw, th) = l.pixel_size();
                crate::ui::rounded_rect(cr, x + 10.0, y + 8.0, tw as f64 + 16.0, th as f64 + 10.0, 8.0);
                cr.set_source_rgba(0.0, 0.902, 0.463, 0.95);
                let _ = cr.fill();
                cr.set_source_rgb(0.016, 0.075, 0.094);
                cr.move_to(x + 18.0, y + 13.0);
                pangocairo::functions::show_layout(cr, &l);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Im Editor: dieselbe Zeichenfläche und Leiste wie bei der Aufnahme, über der Vorschau

/// Zeichenfläche zum Nachbearbeiten eines Whiteboard-Abschnitts im Editor
pub struct Tafel {
    board: Rc<Board>,
    generation: u64,
}

impl Tafel {
    /// `objects`: sichtbare Elemente (Kennung, Zustand); `view`: Lage des Monitors und sichtbarer
    /// Bereich auf der Fläche; `sink`: bekommt jede Änderung (wie die Zeilen in whiteboard.v1.jsonl),
    /// gesammelt und erst nach dem Ereignis; `on_exit`: Esc oder Knopf beendet; `undo`: Strg+Z/Y
    pub fn new(
        opts: Opts,
        objects: Vec<(String, Value)>,
        view: Box<dyn Fn() -> ([f64; 4], [f64; 4])>,
        sink: Rc<dyn Fn(&Value)>,
        on_exit: Rc<dyn Fn()>,
        undo: Rc<dyn Fn(bool)>,
    ) -> Tafel {
        install_css(false);
        let board = build(opts, None);
        *board.view_fn.borrow_mut() = Some(view);
        *board.on_exit.borrow_mut() = Some(on_exit);
        *board.host_undo.borrow_mut() = Some(undo);
        // Änderungen sammeln und nach dem Ereignis weitergeben: der Editor darf dabei nichts an der
        // Fläche ausleihen, die gerade noch beschäftigt ist
        let queue: Rc<RefCell<Vec<Value>>> = Rc::new(RefCell::new(Vec::new()));
        let q = queue.clone();
        SINK.with(|s| {
            *s.borrow_mut() = Some(Rc::new(move |v: &Value| {
                let first = q.borrow().is_empty();
                q.borrow_mut().push(v.clone());
                if first {
                    let (q, sink) = (q.clone(), sink.clone());
                    glib::idle_add_local_once(move || {
                        let list = std::mem::take(&mut *q.borrow_mut());
                        for v in &list { sink(v); }
                    });
                }
            }));
        });
        let generation = SINK_GEN.with(|g| { g.set(g.get() + 1); g.get() });
        let t = Tafel { board, generation };
        t.set_objects(objects);
        t.board.select_tool(Tool::Move);
        t.board.place_bar();
        t
    }
    pub fn area(&self) -> gtk::Widget { self.board.area.clone().upcast() }
    pub fn bar(&self) -> gtk::Widget { self.board.bar.clone() }
    pub fn opts(&self) -> Opts { self.board.opts.borrow().clone() }
    pub fn redraw(&self) { self.board.area.queue_draw(); }
    pub fn focus(&self) { self.board.area.grab_focus(); }
    /// Gerade getippt oder eine Karte in Bearbeitung?
    pub fn editing(&self) -> bool { self.board.edit.borrow().is_some() }
    /// Nummern im ganzen Abschnitt weiterzählen (höchste vorhandene Nummer), solange keine selbst gewählt ist
    pub fn continue_numbers(&self, highest: u32) {
        let b = &self.board;
        if !b.number_manual.get() { b.set_number(b.number.get().max(highest + 1), false); }
    }
    /// Sichtbare Elemente neu setzen (anderer Zeitpunkt, Änderung von außen)
    pub fn set_objects(&self, objects: Vec<(String, Value)>) {
        let b = &self.board;
        if *b.objects.borrow() == objects { return; }
        if b.edit.borrow().is_some() { b.cancel_edit(); }
        // neue Kennungen dürfen keine vorhandenen treffen
        let pre = format!("{}w", b.opts.borrow().prefix);
        let mut next = b.next.get();
        let mut num = 1u32;
        for (id, st) in &objects {
            if let Some(n) = id.strip_prefix(&pre).and_then(|n| n.parse::<u32>().ok()) { next = next.max(n + 1); }
            if fs(st, "type") == "marker" { if let Ok(n) = fs(st, "label").parse::<u32>() { num = num.max(n + 1); } }
        }
        b.next.set(next);
        if !b.number_manual.get() { b.set_number(num, false); }
        let ids: Vec<String> = objects.iter().map(|o| o.0.clone()).collect();
        b.sel.borrow_mut().retain(|i| ids.contains(i));
        *b.objects.borrow_mut() = objects;
        b.undo_stack.borrow_mut().clear();
        b.redo_stack.borrow_mut().clear();
        b.area.queue_draw();
    }
    /// Auswahl setzen (z. B. aus der Liste rechts)
    pub fn select(&self, ids: Vec<String>) {
        let have: Vec<String> = self.board.objects.borrow().iter().map(|o| o.0.clone()).collect();
        *self.board.sel.borrow_mut() = ids.into_iter().filter(|i| have.contains(i)).collect();
        self.board.area.queue_draw();
    }
    /// Kennung der ersten Auswahl
    pub fn selected(&self) -> Option<String> { self.board.sel.borrow().first().cloned() }
    /// Beenden: laufende Eingabe übernehmen, Empfänger lösen
    pub fn finish(&self) {
        let b = self.board.clone();
        b.commit_edit(false);
        *b.on_exit.borrow_mut() = None;
        // was noch in der Warteschlange steht, geht noch raus; danach wieder Standardausgabe
        let gen = self.generation;
        glib::idle_add_local_once(move || { if SINK_GEN.with(|g| g.get()) == gen { SINK.with(|s| *s.borrow_mut() = None); } });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optionen_hin_und_zurueck() {
        let o = Opts { monitor: "DP-1".into(), right: true, top: 222, color: "#00e676".into(), width: 2, fade: 5.0, draw: true, prefix: "b".into(), hidden: true };
        let b = Opts::from_args(&o.to_args());
        assert_eq!((b.monitor.as_str(), b.right, b.top, b.color.as_str(), b.width, b.fade, b.draw), ("DP-1", true, 222, "#00e676", 2, 5.0, true));
    }
    #[test]
    fn kartenzeilen() {
        assert_eq!(split_line("[ ] Folien"), ("[ ] ".to_string(), "Folien".to_string(), "task"));
        assert_eq!(split_line("Link: https://x.de"), ("Link: ".to_string(), "https://x.de".to_string(), "link"));
        assert_eq!(split_line("# Titel").2, "head");
        assert_eq!(split_line("frei").0, "");
        let text = "@Privat\n# Titel\nNotiz\n[ ] A\n[x] B\n";
        let c = crate::annot::card_parse(text);
        assert_eq!(c.title_src, Some(0));
        assert_eq!(c.src, vec![1, 2, 3]);
        let (tags, lines) = card_lines(text);
        assert_eq!(tags, vec!["@Privat"]);
        assert_eq!(lines.len(), 4);
        let (rows, total) = crate::annot::card_rows(text, 300.0, 20.0);
        assert_eq!(rows.iter().map(|r| r.item).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        assert!(rows[2].check.is_some() && rows[1].check.is_none());
        assert!(rows.windows(2).all(|w| w[0].y1 <= w[1].y0 + 1e-6) && total > rows[3].y1);
        assert_eq!(card_text(&tags, &lines), text);
    }
    #[test]
    fn abschnitte_als_marken() {
        let lines: Vec<Value> = vec![
            json!({"op": "start", "t": 0, "im_bild": true}),
            json!({"op": "add", "t": 2000, "id": "w1", "type": "rect"}),
            json!({"op": "abschnitt", "t": 9000, "n": 2}),
            json!({"op": "clear", "t": 9000}),
        ];
        let m = crate::ops::section_marks(&lines, 1.0);
        assert_eq!(m.iter().map(|x| (x.label.as_str(), (x.t * 10.0).round() / 10.0)).collect::<Vec<_>>(), vec![("Abschnitt 1", 3.0), ("Abschnitt 2", 10.0)]);
    }

    #[test]
    fn sichtbar_am_abspielkopf() {
        use crate::model::{BoardItem, Clip, Kind};
        let mut c = Clip { kind: Kind::Board, start: 10.0, duration: 20.0, inpoint: 2.0, ..Default::default() };
        let it = |id: &str, t: f64, off: bool| BoardItem { id: id.into(), t, state: json!({"type": "rect", "rect": [0.1, 0.1, 0.2, 0.2]}), off, ..Default::default() };
        c.board = vec![it("b", 6.0, false), it("a", 3.0, false), it("x", 4.0, true)];
        // Zeit im Clip 0: Elemente bis t = inpoint (2,0) – keines
        assert!(crate::annot::board_visible(&c, 0.0).is_empty());
        // Zeit im Clip 2: bis t = 4 → „a“ (das ausgeblendete „x“ nicht)
        assert_eq!(crate::annot::board_visible(&c, 2.0).iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), vec!["a"]);
        // Zeit im Clip 5: „a“ und „b“ in Zeitfolge
        assert_eq!(crate::annot::board_visible(&c, 5.0).iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    }

    #[test]
    fn abschnitte_als_ebene() {
        // Fenster 1000 × 500 bei (100, 50) auf einem Monitor 2000 × 1000 bei (0, 0)
        let lines: Vec<Value> = vec![
            json!({"op": "start", "t": 0, "im_bild": true}),
            json!({"op": "aufnahme", "t": 0, "art": "fenster", "monitor": "DP-1", "fenster": [100, 50, 1000, 500], "monitor_rect": [0, 0, 2000, 1000]}),
            json!({"op": "add", "t": 2000, "id": "w1", "monitor": "DP-1", "type": "rect", "rect": [0.1, 0.1, 0.2, 0.2], "color": "#ff0000"}),
            json!({"op": "add", "t": 3000, "id": "w2", "monitor": "DP-1", "type": "text", "pos": [0.5, 0.5], "text": "Hallo"}),
            json!({"op": "update", "t": 3500, "id": "w2", "text": "Hallo Welt"}),
            json!({"op": "add", "t": 3600, "id": "w9", "monitor": "DP-1", "type": "pointer", "pos": [0.5, 0.5]}),
            json!({"op": "update", "t": 3640, "id": "w9", "pos": [0.6, 0.5]}),
            json!({"op": "update", "t": 3680, "id": "w9", "pos": [0.7, 0.5]}),
            json!({"op": "remove", "t": 4400, "id": "w9"}),
            json!({"op": "add", "t": 4000, "id": "w3", "monitor": "DP-1", "type": "ellipse", "rect": [0.3, 0.3, 0.1, 0.1]}),
            json!({"op": "remove", "t": 5000, "id": "w3"}),
            json!({"op": "abschnitt", "t": 9000, "n": 2, "monitor": "DP-1"}),
            json!({"op": "clear", "t": 9000, "monitor": "DP-1"}),
            json!({"op": "add", "t": 12000, "id": "w4", "monitor": "DP-1", "type": "arrow", "from": [0.1, 0.1], "to": [0.3, 0.3]}),
        ];
        let mut p = crate::model::Project { width: 1000, height: 500, fps: 30, ..Default::default() };
        let ids = crate::ops::add_board_clips(&mut p, &lines, 1.0, 21.0);
        assert_eq!(ids.len(), 2);
        let a = p.clip(ids[0]).unwrap();
        assert_eq!(a.kind, crate::model::Kind::Board);
        assert_eq!((a.start, (a.end() * 10.0).round() / 10.0), (3.0, 10.0));
        // alle Elemente des Abschnitts, auch der Zeiger und der bei der Aufnahme gelöschte Kreis
        assert_eq!(a.board.iter().map(|i| (i.id.as_str(), i.t, i.until)).collect::<Vec<_>>(),
            vec![("w1", 0.0, None), ("w2", 1.0, None), ("w9", 1.6, Some(2.4)), ("w3", 2.0, Some(3.0))]);
        let ids_at = |t: f64| crate::annot::board_visible(a, t).into_iter().map(|o| o.0).collect::<Vec<_>>();
        assert_eq!(ids_at(1.7), vec!["w1", "w2", "w9"]);
        assert_eq!(ids_at(2.5), vec!["w1", "w2", "w3"]);
        assert_eq!(ids_at(3.5), vec!["w1", "w2"]);
        // der Zeiger steht an der Stelle, die er bis dahin erreicht hat
        let ptr = crate::annot::board_visible(a, 1.7).into_iter().find(|o| o.0 == "w9").unwrap().1;
        assert_eq!(ptr.get("pos"), Some(&json!([0.7, 0.5])));
        assert!(ptr.get("path").is_none());
        // im Video: ein Bild je Stelle des Zeigers, der Kreis bis 3 s
        let desc = crate::annot::board_desc(a);
        assert_eq!(desc.split(';').count(), 2 + 3 + 1, "{desc}");
        assert!(desc.split(';').any(|e| e.starts_with("2.0000,3.0000,")), "{desc}");
        // jeder Abschnitt eine eigene Ebene
        assert_eq!(p.track(a.track).unwrap().name, "Abschnitt 1 · Whiteboard");
        assert_eq!(a.board[1].state.get("text").and_then(|t| t.as_str()), Some("Hallo Welt"));
        // Tafel = Monitor relativ zum Fenster: (-100, -50), 2000 × 1000
        assert_eq!((a.x, a.y, a.w, a.h), (-100.0, -50.0, 2000.0, 1000.0));
        assert!(!p.track(a.track).unwrap().hidden);
        let b = p.clip(ids[1]).unwrap();
        assert_eq!((b.start, b.end()), (13.0, 21.0));
        assert_ne!(a.track, b.track);
        assert_eq!(p.track(b.track).unwrap().name, "Abschnitt 2 · Whiteboard");
        // Bildschirm aufgenommen: Ebene ausgeblendet, Tafel = ganzes Bild
        let mut q = crate::model::Project { width: 2000, height: 1000, fps: 30, ..Default::default() };
        let plain: Vec<Value> = lines.iter().filter(|l| l.get("op").and_then(|o| o.as_str()) != Some("aufnahme")).cloned().collect();
        let ids = crate::ops::add_board_clips(&mut q, &plain, 0.0, 20.0);
        let c = q.clip(ids[0]).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (0.0, 0.0, 2000.0, 1000.0));
        assert!(q.track(c.track).unwrap().hidden);
        assert_eq!(q.track(c.track).unwrap().name, "Abschnitt 1 · Whiteboard (schon im Video)");
        // Zeichnen und Treffer: Der Rahmen liegt bei 10 % der Tafel
        let r = crate::annot::board_item_rect_at(a, &a.board[0], 0.5).expect("Rahmen sichtbar");
        assert!((r.0 - (-100.0 + 200.0)).abs() < 6.0 && (r.1 - (-50.0 + 100.0)).abs() < 6.0, "{r:?}");
        assert_eq!(crate::annot::board_item_at(a, 3.5, r.0 + 2.0, r.1 + 2.0).as_deref(), Some("w1"));
        assert_eq!(crate::annot::board_item_at(a, 2.9, r.0 + 2.0, r.1 + 2.0), None);
        assert!(crate::annot::board_desc(a).starts_with("board:0.0000,"));
    }

    #[test]
    fn elemente_in_zeilen() {
        use crate::model::{BoardItem, Clip, Kind};
        let it = |id: &str, t: f64, until: Option<f64>| BoardItem { id: id.into(), t, until, state: json!({"type": "rect", "rect": [0.1, 0.1, 0.2, 0.2]}), ..Default::default() };
        // Abschnitt 10 s; w1 bleibt bis zum Ende, w2 von 2 bis 4, w3 ab 5 (Zeile von w2 ist frei), w4 ab 3
        let c = Clip { kind: Kind::Board, duration: 10.0, w: 100.0, h: 100.0,
            board: vec![it("w1", 0.0, None), it("w2", 2.0, Some(4.0)), it("w3", 5.0, Some(6.0)), it("w4", 3.0, None)], ..Default::default() };
        let (lanes, n) = crate::annot::board_lanes(&c);
        assert_eq!(n, 3);
        assert_eq!(lanes, vec![0, 1, 1, 2]);
        // Ein- und Ausblenden kommt in die Beschreibung fürs Video
        let mut c2 = c.clone();
        c2.board[1].fade_in = 0.5;
        c2.board[1].fade_out = 0.25;
        let desc = crate::annot::board_desc(&c2);
        assert!(desc.split(';').any(|e| e.starts_with("2.0000,4.0000,2.0000,4.0000,0.5000,0.2500,")), "{desc}");
    }

    #[test]
    fn arbeitsbereich_als_eigene_ebene() {
        // Arbeitsbereich aufgenommen: Zeichnungen nicht im Video, also sichtbare Spur über das ganze Bild,
        // nur die Elemente des aufgenommenen Monitors
        let lines: Vec<Value> = vec![
            json!({"op": "aufnahme", "t": 0, "art": "arbeitsbereich", "monitor": "DVI-I-2"}),
            json!({"op": "add", "t": 1000, "id": "w1", "monitor": "DVI-I-2", "type": "rect", "rect": [0.1, 0.1, 0.2, 0.2]}),
            json!({"op": "add", "t": 1500, "id": "bw1", "monitor": "eDP-1", "type": "rect", "rect": [0.1, 0.1, 0.2, 0.2]}),
        ];
        let mut p = crate::model::Project { width: 2560, height: 1440, fps: 30, ..Default::default() };
        let ids = crate::ops::add_board_clips(&mut p, &lines, 0.0, 10.0);
        let c = p.clip(ids[0]).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (0.0, 0.0, 2560.0, 1440.0));
        assert_eq!(c.board.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["w1"]);
        let tr = p.track(c.track).unwrap();
        assert!(!tr.hidden);
        assert_eq!(tr.name, "Abschnitt 1 · Whiteboard");
        // Die Zeichenebene bekommt dann den Namen, für den die Regel gilt
        let o = Opts::from_args(&["monitor=DVI-I-2".into(), "verbergen=1".into()]);
        assert!(o.hidden);
        assert!(!Opts::from_args(&["monitor=DVI-I-2".into()]).hidden);
    }

    #[test]
    fn alte_gemeinsame_spur_aufteilen() {
        use crate::model::{Clip, Kind, Project};
        let mut p = Project { fps: 30, ..Default::default() };
        p.tracks.clear();
        let wb = p.add_track("Whiteboard (schon im Video)");
        p.tracks.iter_mut().find(|t| t.id == wb).unwrap().hidden = true;
        let other = p.add_track("Bildschirm");
        for (n, start) in [(2, 20.0), (1, 0.0), (3, 40.0)] {
            let id = p.new_id();
            p.clips.push(Clip { id, track: wb, kind: Kind::Board, name: format!("Whiteboard: Abschnitt {n}"), start, duration: 10.0, ..Default::default() });
        }
        let vid = p.new_id();
        p.clips.push(Clip { id: vid, track: other, kind: Kind::Video, start: 0.0, duration: 60.0, ..Default::default() });
        crate::ops::split_board_tracks(&mut p);
        let names: Vec<&str> = p.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Abschnitt 1 · Whiteboard (schon im Video)", "Abschnitt 2 · Whiteboard (schon im Video)", "Abschnitt 3 · Whiteboard (schon im Video)", "Bildschirm"]);
        assert!(p.tracks[..3].iter().all(|t| t.hidden));
        for (i, t) in p.tracks[..3].iter().enumerate() {
            let on: Vec<&Clip> = p.clips.iter().filter(|c| c.track == t.id).collect();
            assert_eq!(on.len(), 1);
            assert_eq!(on[0].name, format!("Whiteboard: Abschnitt {}", i + 1));
        }
        assert_eq!(p.clip(vid).unwrap().track, other);
        // zweites Laden ändert nichts mehr
        let before = p.tracks.clone();
        crate::ops::split_board_tracks(&mut p);
        assert_eq!(p.tracks, before);
    }
}
