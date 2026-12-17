//! Whiteboard während der Aufnahme: eine durchsichtige Zeichenebene über dem aufgenommenen Monitor und eine
//! schmale, senkrechte Werkzeugleiste, die sich links oder rechts andocken und verschieben lässt.
//!
//! Läuft als eigener Prozess (`ws-video --whiteboard-ebene …`), weil die Ebene das Wayland-Protokoll Layer Shell
//! braucht: Die Bibliothek gtk4-layer-shell muss vor libwayland geladen werden, deshalb startet WS.Video den
//! Prozess mit `LD_PRELOAD`. Ohne die Bibliothek fehlt nur das Whiteboard, das übrige Programm hängt nicht davon ab.
//!
//! Beide Flächen tragen den Namen `ws-video-whiteboard`. Unter Hyprland setzt WS.Video dafür die Regel
//! `no_screen_share`: Die Zeichnungen werden nicht mitgefilmt, sondern als Objekte aufgezeichnet und liegen
//! später im Editor als eigene, bearbeitbare Spuren über dem Video.
//!
//! Verbindung zum Rekorder: Jede Änderung geht als JSON-Zeile (Format whiteboard.v1, ohne Zeit) auf die
//! Standardausgabe; der Rekorder setzt die Aufnahmezeit ein. Befehle kommen zeilenweise über die Standardeingabe:
//! `zeichnen` (umschalten), `zeichnen an`, `zeichnen aus`, `ende`.
use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use serde_json::{json, Map, Value};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;

pub const NAMESPACE: &str = "ws-video-whiteboard";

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
        unsafe { libc::dlsym(libc::RTLD_DEFAULT, n.as_ptr()) }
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

/// Eigenes Fenster für Eingaben (Text, Projektkarte) auf derselben Ebene wie
/// die Zeichenebene. Popover auf einer Ebene ohne Tastatur bekommen unter
/// Hyprland keine Tastenanschläge; ein eigenes Ebenenfenster mit fester
/// Tastatur-Zuteilung schon. Bekommt dieselbe Ebenenregel (nicht mitgefilmt).
fn input_window(parent: &gtk::Window) -> gtk::Window {
    let w = gtk::Window::new();
    w.set_decorated(false);
    w.set_resizable(false);
    w.add_css_class("wb-panel");
    if ls::available() {
        let p = wptr(&w);
        ls::init(p);
        ls::namespace(p, NAMESPACE);
        ls::layer(p, ls::LAYER_OVERLAY);
        let mon = parent.surface().and_then(|sf| gdk::Display::default().and_then(|d| d.monitor_at_surface(&sf)));
        if let Some(m) = mon {
            use glib::translate::ToGlibPtr;
            let mp: *mut gdk::ffi::GdkMonitor = m.to_glib_none().0;
            ls::monitor(p, mp as *mut std::ffi::c_void);
        }
        ls::keyboard(p, ls::KB_EXCLUSIVE);
    } else {
        w.set_transient_for(Some(parent));
    }
    w
}

/// Eingabefenster an eine Stelle setzen (Pixel ab oben links des Monitors)
fn place_input(w: &gtk::Window, left: Option<i32>, right: Option<i32>, top: i32) {
    if !ls::available() { return; }
    let p = wptr(w);
    ls::anchor(p, ls::EDGE_TOP, true);
    ls::anchor(p, ls::EDGE_LEFT, left.is_some());
    ls::anchor(p, ls::EDGE_RIGHT, right.is_some());
    ls::margin(p, ls::EDGE_TOP, top.max(0));
    if let Some(l) = left { ls::margin(p, ls::EDGE_LEFT, l.max(0)); }
    if let Some(r) = right { ls::margin(p, ls::EDGE_RIGHT, r.max(0)); }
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

/// Unter Hyprland: die Flächen des Whiteboards vom Bildschirm-Teilen ausnehmen. Liefert, ob es geklappt hat.
pub fn hide_from_screencast() -> bool {
    if !crate::recorder::hypr::available() { return false; }
    let lua = format!("eval hl.layer_rule({{ name = \"ws-video-whiteboard\", match = {{ namespace = \"^{NAMESPACE}$\" }}, no_screen_share = true }})");
    if crate::recorder::hypr::request(&lua).map(|r| r.trim() == "ok").unwrap_or(false) { return true; }
    // ältere Einstellungen ohne Lua
    crate::recorder::hypr::request(&format!("keyword layerrule noscreenshare, {NAMESPACE}")).map(|r| r.trim() == "ok").unwrap_or(false)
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
        (Tool::Arrow, "arrow", "Pfeil", "P"),
        (Tool::Rect, "rect", "Einrahmen", "R"),
        (Tool::Ellipse, "ellipse", "Einkreisen", "K"),
        (Tool::Number, "number", "Nummer (1, 2, 3 …)", "N"),
        (Tool::Symbol, "symbol", "SOP-Symbol (Warnung, Tipp, Klick …)", "S"),
        (Tool::Text, "text", "Text", "T"),
        (Tool::Pen, "pen", "Freihand", "F"),
        (Tool::Marker, "highlighter", "Textmarker (Gelb, Rot, Grün, Blau, Grau)", "M"),
        (Tool::Fill, "bucket", "Füllen: Kreis oder Rahmen anklicken (Umschalt+Klick = Umrandung in Farbe und Stärke)", "E"),
    ];
}

pub const COLORS: [(&str, &str); 16] = [
    ("#39ff14", "Neongrün"), ("#ff6a00", "Neonorange"), ("#f2ff00", "Neongelb"), ("#00e5ff", "Neonblau"),
    ("#ff2bd6", "Neonpink"), ("#00e676", "Grün (WS.Video)"), ("#ff3d3d", "Rot"), ("#ff9f1a", "Orange"),
    ("#ffd23d", "Gelb"), ("#3db8ff", "Blau"), ("#1e40af", "Dunkelblau"), ("#b388ff", "Violett"),
    ("#9aa0a6", "Grau"), ("#ffffff", "Weiß"), ("#101418", "Schwarz"), ("#8d5524", "Braun"),
];
/// Farben der Textmarker
pub const MARKERS: [(&str, &str); 5] = [("#f2ff00", "Gelb"), ("#ff3d3d", "Rot"), ("#39ff14", "Grün"), ("#00b8ff", "Blau"), ("#9aa0a6", "Grau")];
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
}

impl Opts {
    pub fn to_args(&self) -> Vec<String> {
        vec![
            format!("monitor={}", self.monitor), format!("seite={}", if self.right { "rechts" } else { "links" }),
            format!("oben={}", self.top), format!("farbe={}", self.color), format!("staerke={}", self.width),
            format!("ausblenden={}", self.fade), format!("zeichnen={}", if self.draw { 1 } else { 0 }),
            format!("praefix={}", self.prefix),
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


fn kind_name(k: &str) -> &'static str {
    match k { "head" => "Überschrift", "note" => "Notiz", "task" => "To-do-Liste", "img" => "Bild", "vid" => "Video", "link" => "Link", "file" => "Datei", "col" => "Farben", "con" => "Verbindung", _ => "Baustein" }
}
fn kind_color(k: &str) -> &'static str {
    match k { "head" => "#00e676", "task" => "#39ff14", "note" => "#ffd23d", "img" | "vid" => "#00b8ff", "link" | "file" => "#b388ff", "col" => "#ff6a00", _ => "#00c853" }
}

/// Umriss eines Objekts (x, y, b, h als Anteil), für Treffer und Magnete
fn obj_bbox(st: &Value) -> Option<[f64; 4]> {
    let ty = fs(st, "type");
    match ty.as_str() {
        "rect" | "ellipse" | "card" | "blur" => f4(st, "rect"),
        "text" => {
            let p = f2(st, "pos")?;
            let size = fnum(st, "size", 0.03);
            let n = fs(st, "text").chars().count().max(1) as f64;
            // grob geschätzt: Bildschirme sind breiter als hoch (16:9)
            Some([p.0, p.1, size * 0.62 * n * 9.0 / 16.0, size * 1.3])
        }
        "marker" | "icon" | "pointer" => {
            let p = f2(st, "pos")?;
            let r = fnum(st, "size", 0.05) / 2.0;
            Some([p.0 - r * 9.0 / 16.0, p.1 - r, r * 2.0 * 9.0 / 16.0, r * 2.0])
        }
        "arrow" | "line" => {
            let (a, b) = (f2(st, "from")?, f2(st, "to")?);
            Some([a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()])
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
    out
}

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
            text_at(cr, &fs(st, "label"), p.0 * w, p.1 * h, d * 0.55, (1.0, 1.0, 1.0, 1.0), true);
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
            let (tw, th) = layout.pixel_size();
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
    canvas: gtk::Window,
    area: gtk::DrawingArea,
    bar: gtk::Window,
    draw_btn: gtk::ToggleButton,
    tool_btns: RefCell<Vec<(Tool, gtk::ToggleButton)>>,
    color_area: gtk::DrawingArea,
    width_btn: gtk::MenuButton,
    last_pointer: Cell<i64>,
    marker_color: RefCell<String>,
    /// Klicks für die Ringe: x, y (0..1), Zeitpunkt in ms
    clicks: RefCell<Vec<(f64, f64, i64)>>,
    show_clicks: Cell<bool>,
    /// offenes Texteingabefeld (höchstens eins)
    text_win: RefCell<Option<gtk::Window>>,
    /// Auswahl-Werkzeug
    sel: RefCell<Vec<String>>,
    gesture: RefCell<Gesture>,
    guides: RefCell<Vec<[f64; 4]>>,
    rubber: RefCell<Option<[f64; 4]>>,
    merge_hint: RefCell<Option<(String, f64)>>,
    undo_stack: RefCell<Vec<Vec<(String, Value)>>>,
    redo_stack: RefCell<Vec<Vec<(String, Value)>>>,
    /// bei Sammeländerungen keine eigenen Rückgängig-Schritte
    quiet: Cell<bool>,
    grid: Cell<bool>,
    /// Kartenfeld mit dieser Karte füllen (vom Kartenfeld gesetzt)
    card_load: RefCell<Option<Rc<dyn Fn(String)>>>,
}

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn now_ms() -> i64 { glib::monotonic_time() / 1000 }

impl Board {
    fn size(&self) -> (f64, f64) { (self.area.width().max(1) as f64, self.area.height().max(1) as f64) }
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
        self.number.set(1);
        let mut line = json!({"op": "clear"});
        if !self.monitor().is_empty() { line["monitor"] = json!(self.monitor()); }
        emit(&line);
        self.area.queue_draw();
    }

    fn set_drawing(&self, on: bool) {
        self.drawing.set(on);
        if self.draw_btn.is_active() != on { self.draw_btn.set_active(on); }
        // Durchklicken: ohne Zeichenmodus nimmt die Ebene keine Maus an
        if let Some(s) = self.canvas.surface() {
            if on {
                s.set_input_region(None);
            } else {
                s.set_input_region(Some(&cairo::Region::create()));
            }
        }
        if ls::available() { ls::keyboard(wptr(&self.canvas), if on { ls::KB_ON_DEMAND } else { ls::KB_NONE }); }
        self.area.queue_draw();
    }

    fn select_tool(&self, t: Tool) {
        self.tool.set(t);
        for (k, b) in self.tool_btns.borrow().iter() { if (*k == t) != b.is_active() { b.set_active(*k == t); } }
        if !self.drawing.get() { self.set_drawing(true); }
    }

    fn place_bar(&self) {
        if !ls::available() { return; }
        let w = wptr(&self.bar);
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
    let css = gtk::CssProvider::new();
    css.load_from_data(".wb-canvas, .wb-canvas > * { background: transparent; }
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
        .wb-panelbox button.flat { background: transparent; border: none; color: #f5f8fa; min-width: 22px; padding: 0 4px; }
        .wb-panelbox button.flat:disabled { color: rgba(245,248,250,0.18); }
        .wb-panelbox checkbutton { color: #f5f8fa; }
        .wb-panelbox button.wb-mode { background: rgba(255,255,255,0.06); color: #f5f8fa; border-radius: 8px; }
        .wb-panelbox button.wb-mode:checked { background: #00e676; color: #041318; font-weight: 700; }
        .wb-panelbox entry { background: #041318; color: #f5f8fa; border: 1px solid rgba(0,230,118,0.45); border-radius: 8px; }
        .wb-panelbox .wb-primary { background: #00c853; color: #041318; font-weight: 700; }
        window.wb-panel { background: #06151d; color: #f5f8fa; border: 1px solid rgba(255,255,255,0.14); border-radius: 10px; }
        .wb-panel .wb-head { font-weight: 700; color: #f5f8fa; }
        .wb-panel .wb-dim { color: rgba(245,248,250,0.65); }
        .wb-panel .wb-primary { background: #00c853; color: #041318; font-weight: 700; }");
    if let Some(d) = gdk::Display::default() { gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION); }

    let canvas = gtk::Window::new();
    canvas.add_css_class("wb-canvas");
    canvas.set_decorated(false);
    let area = gtk::DrawingArea::new();
    area.set_hexpand(true);
    area.set_vexpand(true);
    canvas.set_child(Some(&area));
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
        ls::namespace(p, NAMESPACE);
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
            // Leiste: Tastatur nur nach Klick hinein (für das Kartenfeld)
            ls::keyboard(p, ls::KB_ON_DEMAND);
        }
    }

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
    let color_btn = gtk::MenuButton::new();
    let color_area = gtk::DrawingArea::new();
    color_area.set_content_width(18);
    color_area.set_content_height(18);
    color_btn.set_child(Some(&color_area));
    color_btn.set_tooltip_text(Some("Farbe"));
    col.append(&color_btn);
    let width_btn = gtk::MenuButton::new();
    width_btn.set_tooltip_text(Some("Strichstärke wählen"));
    col.append(&width_btn);
    col.append(&sep());
    let card_btn = gtk::ToggleButton::new();
    card_btn.set_child(Some(&crate::ui::icons::widget("card", 18)));
    card_btn.set_tooltip_text(Some("Projektkarte: Überschrift, Notiz, To-do, Bild, Link … einzeln hinzufügen"));
    col.append(&card_btn);
    let undo_btn = gtk::Button::new();
    undo_btn.set_child(Some(&crate::ui::icons::widget("undo", 18)));
    undo_btn.set_tooltip_text(Some("Letzte Markierung entfernen (Strg+Z)"));
    col.append(&undo_btn);
    let clear_btn = gtk::Button::new();
    clear_btn.set_child(Some(&crate::ui::icons::widget("delete", 18)));
    clear_btn.set_tooltip_text(Some("Alle Markierungen entfernen (Entf)"));
    col.append(&clear_btn);
    let side_btn = gtk::Button::new();
    side_btn.set_child(Some(&crate::ui::icons::widget("side", 18)));
    side_btn.set_tooltip_text(Some("Leiste auf die andere Seite"));
    col.append(&side_btn);
    let bar_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar_row.set_valign(gtk::Align::Start);
    bar_row.append(&col);
    bar.set_child(Some(&bar_row));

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
        draw_btn: draw_btn.clone(),
        tool_btns: RefCell::new(tool_btns.clone()),
        color_area: color_area.clone(),
        width_btn: width_btn.clone(),
        last_pointer: Cell::new(0),
        marker_color: RefCell::new(MARKERS[0].0.to_string()),
        clicks: RefCell::new(Vec::new()),
        show_clicks: Cell::new(true),
        text_win: RefCell::new(None),
        sel: RefCell::new(Vec::new()),
        gesture: RefCell::new(Gesture::None),
        guides: RefCell::new(Vec::new()),
        rubber: RefCell::new(None),
        merge_hint: RefCell::new(None),
        undo_stack: RefCell::new(Vec::new()),
        redo_stack: RefCell::new(Vec::new()),
        quiet: Cell::new(false),
        grid: Cell::new(true),
        card_load: RefCell::new(None),
    });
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
    // Farbauswahl
    {
        let pop = gtk::Popover::new();
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        for (i, (c, name)) in COLORS.iter().enumerate() {
            let b = gtk::Button::new();
            b.set_tooltip_text(Some(name));
            let da = gtk::DrawingArea::new();
            da.set_content_width(20);
            da.set_content_height(20);
            let cc = c.to_string();
            da.set_draw_func(move |_, cr, w, h| { let k = col_of(&cc); cr.arc(w as f64 / 2.0, h as f64 / 2.0, 9.0, 0.0, 6.3); cr.set_source_rgba(k.0, k.1, k.2, 1.0); let _ = cr.fill(); });
            b.set_child(Some(&da));
            let bd = Rc::downgrade(&board);
            let p = pop.clone();
            let cc = c.to_string();
            b.connect_clicked(move |_| { if let Some(bd) = bd.upgrade() { bd.opts.borrow_mut().color = cc.clone(); bd.color_area.queue_draw(); emit(&json!({"op": "einstellung", "farbe": cc})); } p.popdown(); });
            grid.attach(&b, (i % 4) as i32, (i / 4) as i32, 1, 1);
        }
        pop.set_child(Some(&grid));
        color_btn.set_popover(Some(&pop));
        let dir = if opts.right { gtk::ArrowType::Left } else { gtk::ArrowType::Right };
        color_btn.set_direction(dir);
        width_btn.set_direction(dir);
    }
    {
        let bd = Rc::downgrade(&board);
        let swl = set_width_label.clone();
        // Auswahl zum Anklicken: jede Stärke als Linie mit Namen
        let pop = gtk::Popover::new();
        let lst = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for (i, (_, name)) in WIDTHS.iter().enumerate() {
            let b = gtk::Button::new();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let da = gtk::DrawingArea::new();
            da.set_content_width(44);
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
            row.append(&gtk::Label::new(Some(name)));
            b.set_child(Some(&row));
            let (bd, swl, p) = (bd.clone(), swl.clone(), pop.clone());
            b.connect_clicked(move |_| {
                if let Some(b) = bd.upgrade() { b.opts.borrow_mut().width = i; emit(&json!({"op": "einstellung", "staerke": i})); }
                swl();
                p.popdown();
            });
            lst.append(&b);
        }
        pop.set_child(Some(&lst));
        width_btn.set_popover(Some(&pop));
    }
    // Symbol-Auswahl: Klick auf das Symbol-Werkzeug öffnet die Liste
    let sym_pop = gtk::Popover::new();
    {
        let flow = gtk::FlowBox::new();
        flow.set_max_children_per_line(7);
        flow.set_min_children_per_line(7);
        flow.set_selection_mode(gtk::SelectionMode::None);
        for (id, name, data) in crate::sop::SYMBOLS {
            let b = gtk::Button::new();
            b.set_tooltip_text(Some(name));
            if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_static(data)) {
                let pic = gtk::Picture::for_paintable(&tex);
                pic.set_size_request(28, 28);
                b.set_child(Some(&pic));
            }
            let bd = Rc::downgrade(&board);
            let p = sym_pop.clone();
            b.connect_clicked(move |_| { if let Some(bd) = bd.upgrade() { *bd.icon.borrow_mut() = id.to_string(); bd.select_tool(Tool::Symbol); } p.popdown(); });
            flow.insert(&b, -1);
        }
        sym_pop.set_child(Some(&flow));
        sym_pop.set_position(if opts.right { gtk::PositionType::Left } else { gtk::PositionType::Right });
    }
    // Projektkarte (wie im Visionboard): eine Karte, in die Elemente einzeln
    // hinzugefügt werden – Überschrift, Notiz, To-do, Bild, Link … in beliebiger
    // Reihenfolge und beliebig oft. Eine gewählte Karte (Auswählen-Werkzeug) wird
    // hier bearbeitet; eine Karte lässt sich mit dem Auswählen-Werkzeug auf eine
    // andere ziehen und wird dort an der grünen Linie eingefügt.
    let card_rev = gtk::Revealer::new();
    card_rev.set_transition_type(gtk::RevealerTransitionType::None);
    card_rev.set_valign(gtk::Align::Start);
    {
        #[derive(Default)]
        struct CardEdit { id: Option<String>, kind: String, tags: Vec<String>, lines: Vec<String> }
        let ce = Rc::new(RefCell::new(CardEdit { kind: "note".into(), ..Default::default() }));
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 6);
        bx.add_css_class("wb-panelbox");
        bx.set_size_request(320, -1);
        let head = gtk::Label::new(Some("Projektkarte"));
        head.add_css_class("wb-head");
        head.set_halign(gtk::Align::Start);
        bx.append(&head);
        let hint = gtk::Label::new(Some("Element wählen, Text eingeben, Enter. Jedes Element kommt unten in die Karte. Mit dem Auswählen-Werkzeug (V) Karten verschieben, an der Kante breiter ziehen oder auf eine andere Karte ziehen, um sie einzufügen."));
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        hint.set_max_width_chars(40);
        hint.add_css_class("wb-dim");
        bx.append(&hint);
        let grid = gtk::Grid::new();
        grid.set_row_spacing(4);
        grid.set_column_spacing(4);
        let kinds: [(&str, &str, &str); 9] = [
            ("head", "Überschrift", "Überschrift (die erste wird zum Kartentitel)"), ("note", "Notiz", "Freier Text"), ("task", "To-do", "Aufgabe zum Abhaken"),
            ("img", "Bild", "Pfad zu einem Bild"), ("vid", "Video", "Pfad zu einem Video"), ("link", "Link", "Adresse, optional „Titel | https://…“"),
            ("file", "Datei", "Pfad zu einer Datei"), ("col", "Farben", "Farben, z. B. #39ff14 #ff6a00"), ("con", "→ Verbindung", "Titel der Karte, zu der eine Linie führt"),
        ];
        let mut kind_btns: Vec<(String, gtk::ToggleButton)> = Vec::new();
        let mut kfirst: Option<gtk::ToggleButton> = None;
        for (i, (k, label, tip)) in kinds.iter().enumerate() {
            let b = gtk::ToggleButton::with_label(label);
            b.add_css_class("wb-mode");
            b.set_tooltip_text(Some(tip));
            if let Some(f) = &kfirst { b.set_group(Some(f)); } else { kfirst = Some(b.clone()); }
            if *k == "note" { b.set_active(true); }
            grid.attach(&b, (i % 3) as i32, (i / 3) as i32, 1, 1);
            kind_btns.push((k.to_string(), b));
        }
        bx.append(&grid);
        let e_new = gtk::Entry::new();
        e_new.set_placeholder_text(Some("Notiz eingeben, Enter = hinzufügen"));
        bx.append(&e_new);
        let cur = gtk::Label::new(None);
        cur.set_xalign(0.0);
        cur.add_css_class("wb-head");
        bx.append(&cur);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        bx.append(&list);
        let cb_priv = gtk::CheckButton::with_label("Privat (nur für den Schnitt, nicht im fertigen Video)");
        bx.append(&cb_priv);
        let row2 = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let b_new = gtk::Button::with_label("Neue Karte");
        b_new.set_tooltip_text(Some("Das nächste Element beginnt eine neue Karte an einer freien Stelle"));
        let b_hide = gtk::Button::with_label("Karte löschen");
        let b_close = gtk::Button::with_label("Fertig");
        b_close.add_css_class("wb-primary");
        b_close.set_tooltip_text(Some("Feld schließen, die Karte bleibt stehen (Esc)"));
        row2.append(&b_new); row2.append(&b_hide); row2.append(&b_close);
        bx.append(&row2);
        card_rev.set_child(Some(&bx));

        // Karte auf der Zeichenebene an den Inhalt des Feldes angleichen
        let publish: Rc<dyn Fn()> = {
            let (bd, ce) = (Rc::downgrade(&board), ce.clone());
            Rc::new(move || {
                let Some(b) = bd.upgrade() else { return };
                let (id, text) = {
                    let c = ce.borrow();
                    let Some(id) = c.id.clone() else { return };
                    let mut text = String::new();
                    for t in &c.tags { text.push_str(t); text.push('\n'); }
                    for l in &c.lines { text.push_str(l); text.push('\n'); }
                    (id, text)
                };
                if b.get(&id).is_none() { ce.borrow_mut().id = None; return; }
                b.push_undo();
                b.quiet.set(true);
                b.set_card_text(&id, &text);
                b.quiet.set(false);
                b.follow_arrows(&[id], true);
                b.area.queue_draw();
            })
        };
        // Einträge der aktuellen Karte anzeigen: abhaken, nach oben/unten, entfernen
        let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        {
            let (list, ce, publish, rb, cur, cb_priv) = (list.clone(), ce.clone(), publish.clone(), rebuild.clone(), cur.clone(), cb_priv.clone());
            let f: Rc<dyn Fn()> = Rc::new(move || {
                while let Some(ch) = list.first_child() { list.remove(&ch); }
                let (lines, has, private) = { let c = ce.borrow(); (c.lines.clone(), c.id.is_some(), c.tags.iter().any(|t| t.eq_ignore_ascii_case("@privat"))) };
                cb_priv.set_active(private);
                cur.set_text(if has { "Elemente der Karte" } else { "Neue Karte: erstes Element eingeben" });
                let n = lines.len();
                let again = |rb: &Rc<RefCell<Option<Rc<dyn Fn()>>>>| { let f = rb.borrow().clone(); if let Some(f) = f { glib::idle_add_local_once(move || f()); } };
                for (i, l) in lines.iter().enumerate() {
                    let r = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                    let task = l.strip_prefix("[x] ").map(|t| (true, t)).or_else(|| l.strip_prefix("[ ] ").map(|t| (false, t)));
                    match task {
                        Some((done, t)) => {
                            let cb = gtk::CheckButton::with_label(t);
                            cb.set_active(done);
                            cb.set_hexpand(true);
                            let (ce, publish) = (ce.clone(), publish.clone());
                            let t = t.to_string();
                            cb.connect_toggled(move |cb| {
                                if let Some(x) = ce.borrow_mut().lines.get_mut(i) { *x = format!("{} {t}", if cb.is_active() { "[x]" } else { "[ ]" }); }
                                publish();
                            });
                            r.append(&cb);
                        }
                        None => {
                            let (txt, bold) = if let Some(x) = l.strip_prefix("# ") { (x, true) } else if let Some(x) = l.strip_prefix("## ") { (x, true) } else { (l.as_str(), false) };
                            let lab = gtk::Label::new(Some(txt));
                            lab.set_xalign(0.0);
                            lab.set_hexpand(true);
                            lab.set_wrap(true);
                            lab.set_max_width_chars(28);
                            lab.add_css_class(if bold { "wb-head" } else { "wb-dim" });
                            r.append(&lab);
                        }
                    }
                    for (sym, tip, d) in [("▲", "nach oben", -1i32), ("▼", "nach unten", 1)] {
                        let j = i as i32 + d;
                        let btn = gtk::Button::with_label(sym);
                        btn.add_css_class("flat");
                        btn.set_tooltip_text(Some(tip));
                        btn.set_sensitive(j >= 0 && (j as usize) < n);
                        let (ce, publish, rb) = (ce.clone(), publish.clone(), rb.clone());
                        btn.connect_clicked(move |_| {
                            { let mut c = ce.borrow_mut(); if (j as usize) < c.lines.len() { c.lines.swap(i, j as usize); } }
                            publish();
                            again(&rb);
                        });
                        r.append(&btn);
                    }
                    let del = gtk::Button::with_label("✕");
                    del.add_css_class("flat");
                    del.set_tooltip_text(Some("Element entfernen"));
                    let (ce, publish, rb) = (ce.clone(), publish.clone(), rb.clone());
                    del.connect_clicked(move |_| {
                        { let mut c = ce.borrow_mut(); if i < c.lines.len() { c.lines.remove(i); } }
                        publish();
                        again(&rb);
                    });
                    r.append(&del);
                    list.append(&r);
                }
            });
            *rebuild.borrow_mut() = Some(f);
        }
        // Element-Art wählen: Platzhalter im Eingabefeld passt sich an
        for (k, btn) in &kind_btns {
            let (ce, k, e_new) = (ce.clone(), k.clone(), e_new.clone());
            btn.connect_toggled(move |b| {
                if !b.is_active() { return; }
                ce.borrow_mut().kind = k.clone();
                e_new.set_placeholder_text(Some(&format!("{} eingeben, Enter = hinzufügen", if k == "task" { "Aufgabe" } else { kind_name(&k) })));
                e_new.grab_focus();
            });
        }
        let add_line = {
            let (bd, ce, publish, rebuild, e_new, cb_priv) = (Rc::downgrade(&board), ce.clone(), publish.clone(), rebuild.clone(), e_new.clone(), cb_priv.clone());
            Rc::new(move || {
                let Some(b) = bd.upgrade() else { return };
                let t = e_new.text().trim().to_string();
                if t.is_empty() { return; }
                let gone = ce.borrow().id.as_ref().map(|i| b.get(i).is_none()).unwrap_or(true);
                if gone { let mut c = ce.borrow_mut(); c.id = None; c.lines.clear(); }
                {
                    let mut c = ce.borrow_mut();
                    let line = match c.kind.as_str() {
                        "head" => if c.lines.iter().any(|l| l.starts_with("# ")) { format!("## {t}") } else { format!("# {t}") },
                        "note" => t, "img" => format!("Bild: {t}"), "vid" => format!("Video: {t}"),
                        "link" => format!("Link: {t}"), "file" => format!("Datei: {t}"), "col" => format!("Farben: {t}"), "con" => format!("-> {t}"),
                        _ => format!("[ ] {t}"),
                    };
                    c.lines.push(line);
                }
                e_new.set_text("");
                if ce.borrow().id.is_none() {
                    // neue Karte an einer freien Stelle, gegenüber der Leiste
                    let (sw, sh) = b.size();
                    let (wf, size) = (0.22, 0.02);
                    let mut text = String::new();
                    if cb_priv.is_active() { text.push_str("@Privat\n"); }
                    for l in &ce.borrow().lines { text.push_str(l); text.push('\n'); }
                    let hf = crate::annot::card_height_plain(&text, wf * sw, size * sh) / sh;
                    let pref = if b.opts.borrow().right { (0.04, 0.08) } else { (1.0 - wf - 0.04, 0.08) };
                    let (x, y) = b.free_spot(pref, (wf, hf));
                    let mut m = Map::new();
                    m.insert("type".into(), json!("card"));
                    m.insert("text".into(), json!(text));
                    m.insert("size".into(), json!(size));
                    m.insert("color".into(), json!(kind_color("head")));
                    m.insert("rect".into(), json!([r5(x), r5(y), wf, r5(hf)]));
                    let id = b.add(m);
                    let mut c = ce.borrow_mut();
                    c.id = Some(id.clone());
                    c.tags = if cb_priv.is_active() { vec!["@Privat".into()] } else { Vec::new() };
                    drop(c);
                    *b.sel.borrow_mut() = vec![id];
                    b.area.queue_draw();
                } else {
                    publish();
                }
                if let Some(f) = rebuild.borrow().clone() { f(); }
            })
        };
        { let a = add_line.clone(); e_new.connect_activate(move |_| a()); }
        {
            let (ce, publish) = (ce.clone(), publish.clone());
            cb_priv.connect_toggled(move |cb| {
                let changed = {
                    let mut c = ce.borrow_mut();
                    let had = c.tags.iter().any(|t| t.eq_ignore_ascii_case("@privat"));
                    if had == cb.is_active() { false } else {
                        c.tags.retain(|t| !t.eq_ignore_ascii_case("@privat"));
                        if cb.is_active() { c.tags.insert(0, "@Privat".into()); }
                        true
                    }
                };
                if changed { publish(); }
            });
        }
        // eine mit dem Auswählen-Werkzeug gewählte Karte ins Feld laden
        {
            let (ce, rebuild, bd) = (ce.clone(), rebuild.clone(), Rc::downgrade(&board));
            let f: Rc<dyn Fn(String)> = Rc::new(move |id: String| {
                let Some(b) = bd.upgrade() else { return };
                let Some(st) = b.get(&id) else { return };
                let (tags, lines) = card_lines(&fs(&st, "text"));
                { let mut c = ce.borrow_mut(); c.id = Some(id); c.tags = tags; c.lines = lines; }
                if let Some(f) = rebuild.borrow().clone() { glib::idle_add_local_once(move || f()); }
            });
            *board.card_load.borrow_mut() = Some(f);
        }
        {
            let (ce, rebuild, bd) = (ce.clone(), rebuild.clone(), Rc::downgrade(&board));
            b_new.connect_clicked(move |_| {
                { let mut c = ce.borrow_mut(); c.id = None; c.lines.clear(); c.tags.clear(); }
                if let Some(b) = bd.upgrade() { b.sel.borrow_mut().clear(); b.area.queue_draw(); }
                if let Some(f) = rebuild.borrow().clone() { f(); }
            });
        }
        {
            let (ce, bd, rebuild) = (ce.clone(), Rc::downgrade(&board), rebuild.clone());
            b_hide.connect_clicked(move |_| {
                let id = ce.borrow_mut().id.take();
                if let (Some(id), Some(b)) = (id, bd.upgrade()) { b.remove(&id); b.sel.borrow_mut().retain(|s| s != &id); b.area.queue_draw(); }
                { let mut c = ce.borrow_mut(); c.lines.clear(); c.tags.clear(); }
                if let Some(f) = rebuild.borrow().clone() { f(); }
            });
        }
        {
            // Knopf in der Leiste öffnet das Feld direkt neben den Werkzeugen (gleiches
            // Fenster wie die Leiste, damit Klicks und Tastatur sicher ankommen)
            let (rev, bd, rebuild, e_new) = (card_rev.clone(), Rc::downgrade(&board), rebuild.clone(), e_new.clone());
            card_btn.connect_toggled(move |btn| {
                rev.set_reveal_child(btn.is_active());
                if btn.is_active() {
                    // die Zeichenfläche lässt Klicks durch, solange das Feld offen ist
                    if let Some(b) = bd.upgrade() { b.set_drawing(false); }
                    if let Some(f) = rebuild.borrow().clone() { f(); }
                    e_new.grab_focus();
                }
            });
            let cb = card_btn.clone();
            b_close.connect_clicked(move |_| cb.set_active(false));
            let keys = gtk::EventControllerKey::new();
            let cb = card_btn.clone();
            keys.connect_key_pressed(move |_, k, _, _| {
                if k == gdk::Key::Escape && cb.is_active() { cb.set_active(false); glib::Propagation::Stop } else { glib::Propagation::Proceed }
            });
            bx.add_controller(keys);
        }
    }
    if opts.right { bar_row.prepend(&card_rev); } else { bar_row.append(&card_rev); }
    // Textmarker-Farben: Klick auf das Textmarker-Werkzeug öffnet die Auswahl
    let mk_pop = gtk::Popover::new();
    {
        let rowb = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for (c, name) in MARKERS {
            let b = gtk::Button::new();
            b.set_tooltip_text(Some(name));
            let da = gtk::DrawingArea::new();
            da.set_content_width(26);
            da.set_content_height(14);
            let cc = c.to_string();
            da.set_draw_func(move |_, cr, w, h| { let k = col_of(&cc); cr.rectangle(0.0, 0.0, w as f64, h as f64); cr.set_source_rgba(k.0, k.1, k.2, 0.75); let _ = cr.fill(); });
            b.set_child(Some(&da));
            let (bd, p, cc) = (Rc::downgrade(&board), mk_pop.clone(), c.to_string());
            b.connect_clicked(move |_| { if let Some(bd) = bd.upgrade() { *bd.marker_color.borrow_mut() = cc.clone(); } p.popdown(); });
            rowb.append(&b);
        }
        mk_pop.set_child(Some(&rowb));
        mk_pop.set_position(if opts.right { gtk::PositionType::Left } else { gtk::PositionType::Right });
    }
    for (t, b) in &tool_btns {
        let bd = Rc::downgrade(&board);
        let t = *t;
        let sp = sym_pop.clone();
        let mp = mk_pop.clone();
        b.connect_toggled(move |b| {
            if !b.is_active() { return; }
            if let Some(bd) = bd.upgrade() { bd.select_tool(t); }
            if t == Tool::Symbol { if sp.parent().is_some() { sp.unparent(); } sp.set_parent(b); sp.popup(); }
            if t == Tool::Marker { if mp.parent().is_some() { mp.unparent(); } mp.set_parent(b); mp.popup(); }
        });
        // erneuter Klick auf das aktive Werkzeug schaltet das Zeichnen wieder ein
        let bd = Rc::downgrade(&board);
        b.connect_clicked(move |btn| { if btn.is_active() { if let Some(bd) = bd.upgrade() { if !bd.drawing.get() { bd.set_drawing(true); } } } });
    }
    {
        let bd = Rc::downgrade(&board);
        draw_btn.connect_toggled(move |b| { if let Some(bd) = bd.upgrade() { if bd.drawing.get() != b.is_active() { bd.set_drawing(b.is_active()); } } });
    }
    { let bd = Rc::downgrade(&board); undo_btn.connect_clicked(move |_| { if let Some(b) = bd.upgrade() { b.undo(); } }); }
    { let bd = Rc::downgrade(&board); clear_btn.connect_clicked(move |_| { if let Some(b) = bd.upgrade() { b.clear(); } }); }
    {
        let bd = Rc::downgrade(&board);
        let sp = sym_pop.clone();
        let mp = mk_pop.clone();
        let cb2 = color_btn.clone();
        let (row_s, rev_s, col_s) = (bar_row.clone(), card_rev.clone(), col.clone());
        side_btn.connect_clicked(move |_| {
            if let Some(b) = bd.upgrade() {
                let r = !b.opts.borrow().right;
                b.opts.borrow_mut().right = r;
                sp.set_position(if r { gtk::PositionType::Left } else { gtk::PositionType::Right });
                mp.set_position(if r { gtk::PositionType::Left } else { gtk::PositionType::Right });
                let dir = if r { gtk::ArrowType::Left } else { gtk::ArrowType::Right };
                cb2.set_direction(dir);
                if r { row_s.reorder_child_after(&col_s, Some(&rev_s)); } else { row_s.reorder_child_after(&rev_s, Some(&col_s)); }
                b.width_btn.set_direction(dir);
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
        area.set_draw_func(move |_, cr, w, h| {
            let Some(b) = bd.upgrade() else { return };
            let (w, h) = (w as f64, h as f64);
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
            let filled = |st: &Value| matches!(fs(st, "type").as_str(), "rect" | "ellipse") && col_of(&fs(st, "fill")).3 > 0.0;
            for (_, st) in b.objects.borrow().iter().filter(|o| filled(&o.1)) { draw_object(cr, st, w, h); }
            for (_, st) in b.objects.borrow().iter().filter(|o| !filled(&o.1)) { draw_object(cr, st, w, h); }
            if let Some(p) = b.preview.borrow().as_ref() { draw_object(cr, p, w, h); }
            b.draw_ui(cr, w, h);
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
            if b.drawing.get() {
                // dezenter Rahmen: Zeichenmodus ist an (wird nicht mitgefilmt)
                cr.set_source_rgba(1.0, 0.24, 0.24, 0.55);
                cr.set_line_width(4.0);
                cr.rectangle(2.0, 2.0, w - 4.0, h - 4.0);
                let _ = cr.stroke();
            }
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
            let (w, h) = b.size();
            let p = (x / w, y / h);
            ds.set(p);
            dp.borrow_mut().clear();
            dp.borrow_mut().push(p);
            let r5 = |v: f64| (v * 100000.0).round() / 100000.0;
            match b.tool.get() {
                Tool::Fill => {
                    // oberste Form unter dem Klick füllen oder (Umschalt) umranden
                    b.fill_at(p, shift);
                }
                Tool::Move => {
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
                    b.number.set(n + 1);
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
                    // kleines Eingabefenster an der Stelle, mit eigener Tastatur;
                    // ein zweiter Klick schließt ein offenes Feld nur
                    let open = b.text_win.borrow_mut().take();
                    if let Some(w) = open { w.destroy(); return; }
                    let win = input_window(&b.canvas);
                    *b.text_win.borrow_mut() = Some(win.clone());
                    {
                        let bd = Rc::downgrade(&b);
                        win.connect_destroy(move |_| { if let Some(b) = bd.upgrade() { b.text_win.borrow_mut().take(); } });
                    }
                    let entry = gtk::Entry::new();
                    entry.set_placeholder_text(Some("Text, dann Eingabe (Esc = abbrechen)"));
                    entry.set_width_chars(28);
                    entry.set_margin_top(6); entry.set_margin_bottom(6); entry.set_margin_start(6); entry.set_margin_end(6);
                    win.set_child(Some(&entry));
                    let maxx = (b.area.width() - 320).max(0);
                    place_input(&win, Some((x as i32).min(maxx)), None, y as i32 - 20);
                    let bd2 = Rc::downgrade(&b);
                    let ww = win.clone();
                    entry.connect_activate(move |e| {
                        let t = e.text().to_string();
                        if let Some(b) = bd2.upgrade() {
                            if !t.trim().is_empty() {
                                let mut m = Map::new();
                                m.insert("type".into(), json!("text"));
                                m.insert("pos".into(), json!([r5(p.0), r5(p.1)]));
                                m.insert("text".into(), json!(t));
                                // freier Text ohne Hintergrund, dunkler Rand macht ihn lesbar
                                m.insert("size".into(), json!(0.04));
                                m.insert("color".into(), json!(b.color()));
                                b.add(m);
                            }
                        }
                        ww.destroy();
                    });
                    let keys = gtk::EventControllerKey::new();
                    let ww = win.clone();
                    keys.connect_key_pressed(move |_, k, _, _| {
                        if k == gdk::Key::Escape { ww.destroy(); glib::Propagation::Stop } else { glib::Propagation::Proceed }
                    });
                    win.add_controller(keys);
                    win.present();
                    entry.grab_focus();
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
            if t == Tool::Move {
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
            if t == Tool::Move {
                let sh = g.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                b.sel_update(s, p, sh, true);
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
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            let stop = |b: &Rc<Board>| { b.area.queue_draw(); glib::Propagation::Stop };
            if key == gdk::Key::Escape {
                if !b.sel.borrow().is_empty() { b.sel.borrow_mut().clear(); return stop(&b); }
                b.set_drawing(false); return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::z || key == gdk::Key::Z) { if shift { b.redo() } else { b.undo() }; return stop(&b); }
            if ctrl && (key == gdk::Key::y || key == gdk::Key::Y) { b.redo(); return stop(&b); }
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
            if let Some(c) = key.to_unicode() {
                let c = c.to_ascii_uppercase().to_string();
                if let Some((t, ..)) = Tool::ALL.iter().find(|x| x.3 == c) { b.select_tool(*t); return glib::Propagation::Stop; }
            }
            glib::Propagation::Proceed
        });
        canvas.add_controller(keys);
    }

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
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || { if let Some(b) = bd.upgrade() { b.set_drawing(draw); } });
    }
    emit(&json!({"op": "bereit"}));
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
    Rubber { a: (f64, f64) },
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
    let (mut tags, mut lines) = (Vec::new(), Vec::new());
    for l in text.lines() {
        let t = l.trim_end();
        if t.is_empty() { continue; }
        if t.starts_with('@') && !t.contains(' ') { tags.push(t.to_string()); } else { lines.push(t.to_string()); }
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

    fn sel_begin(&self, p: (f64, f64), shift: bool) {
        let (w, h) = self.size();
        // Griff der einzelnen Auswahl?
        let single = { let s = self.sel.borrow(); if s.len() == 1 { Some(s[0].clone()) } else { None } };
        if let Some(id) = single {
            if let Some(st) = self.get(&id) {
                let ty = fs(&st, "type");
                if let (true, Some(r)) = (matches!(ty.as_str(), "rect" | "ellipse" | "card"), f4(&st, "rect")) {
                    for (i, hp) in handle_points(&r).iter().enumerate() {
                        if ty == "card" && i != 3 && i != 7 { continue; }
                        if ((hp.0 - p.0) * w).abs() <= HANDLE_PX + 2.0 && ((hp.1 - p.1) * h).abs() <= HANDLE_PX + 2.0 {
                            self.push_undo();
                            *self.gesture.borrow_mut() = Gesture::Resize { id, handle: i, orig: r };
                            return;
                        }
                    }
                }
            }
        }
        match self.hit(p) {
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
    fn sel_changed(&self) {
        let s = self.sel.borrow().clone();
        if s.len() == 1 && self.get(&s[0]).map(|v| fs(&v, "type") == "card").unwrap_or(false) {
            let f = self.card_load.borrow().clone();
            if let Some(f) = f { f(s[0].clone()); }
        }
    }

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
            cr.set_source_rgba(green.0, green.1, green.2, 0.95);
            cr.set_dash(&[6.0, 4.0], 0.0);
            cr.rectangle(x, y, rw, rh);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
            if sel.len() == 1 {
                let ty = fs(&st, "type");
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optionen_hin_und_zurueck() {
        let o = Opts { monitor: "DP-1".into(), right: true, top: 222, color: "#00e676".into(), width: 2, fade: 5.0, draw: true, prefix: "b".into() };
        let b = Opts::from_args(&o.to_args());
        assert_eq!((b.monitor.as_str(), b.right, b.top, b.color.as_str(), b.width, b.fade, b.draw), ("DP-1", true, 222, "#00e676", 2, 5.0, true));
    }
}
