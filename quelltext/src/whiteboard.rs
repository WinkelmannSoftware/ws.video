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
pub enum Tool { Pointer, Arrow, Rect, Ellipse, Pen, Marker, Number, Symbol, Text, Fill }

impl Tool {
    /// Werkzeug, Symbol der Leiste, Bezeichnung, Taste
    pub const ALL: [(Tool, &'static str, &'static str, &'static str); 10] = [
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
}

impl Opts {
    pub fn to_args(&self) -> Vec<String> {
        vec![
            format!("monitor={}", self.monitor), format!("seite={}", if self.right { "rechts" } else { "links" }),
            format!("oben={}", self.top), format!("farbe={}", self.color), format!("staerke={}", self.width),
            format!("ausblenden={}", self.fade), format!("zeichnen={}", if self.draw { 1 } else { 0 }),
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
}

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn now_ms() -> i64 { glib::monotonic_time() / 1000 }

impl Board {
    fn size(&self) -> (f64, f64) { (self.area.width().max(1) as f64, self.area.height().max(1) as f64) }
    fn new_id(&self) -> String { let n = self.next.get(); self.next.set(n + 1); format!("w{n}") }
    fn width(&self) -> f64 { WIDTHS[self.opts.borrow().width.min(WIDTHS.len() - 1)].0 }
    fn color(&self) -> String { self.opts.borrow().color.clone() }
    fn monitor(&self) -> String { self.opts.borrow().monitor.clone() }

    fn add(self: &Rc<Self>, mut st: Map<String, Value>) -> String {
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
        let mut objs = self.objects.borrow_mut();
        let Some(i) = objs.iter().position(|o| o.0 == id) else { return };
        objs.remove(i);
        drop(objs);
        emit(&json!({"op": "remove", "id": id}));
        self.area.queue_draw();
    }
    fn undo(&self) {
        let last = self.objects.borrow().iter().rev().find(|o| o.1.get("type").and_then(|t| t.as_str()) != Some("pointer")).map(|o| o.0.clone());
        if let Some(id) = last {
            if self.objects.borrow().iter().find(|o| o.0 == id).and_then(|o| o.1.get("type").and_then(|t| t.as_str()).map(|t| t == "marker")).unwrap_or(false) {
                self.number.set(self.number.get().saturating_sub(1).max(1));
            }
            self.remove(&id);
        }
    }
    fn clear(&self) {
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
            ls::keyboard(p, ls::KB_NONE);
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
    card_btn.set_tooltip_text(Some("Projektkarte (Überschrift, Notiz, Aufgaben)"));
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
    bar.set_child(Some(&col));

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
    // Projektkarte: Überschrift, Kennzeichnung, Aufgaben zum Abhaken, Abschnitte und Notizen
    {
        #[derive(Default)]
        struct CardEdit { id: Option<String>, title: String, private: bool, lines: Vec<String> }
        let ce = Rc::new(RefCell::new(CardEdit { title: "Überschrift".into(), ..Default::default() }));
        let pop = input_window(&bar);
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 6);
        bx.set_margin_top(10); bx.set_margin_bottom(10); bx.set_margin_start(10); bx.set_margin_end(10);
        bx.set_size_request(300, -1);
        let head = gtk::Label::new(Some("Projektkarte"));
        head.add_css_class("wb-head");
        head.set_halign(gtk::Align::Start);
        bx.append(&head);
        let e_title = gtk::Entry::new();
        e_title.set_placeholder_text(Some("Überschrift"));
        bx.append(&e_title);
        let cb_priv = gtk::CheckButton::with_label("Privat (nur für den Schnitt, nicht im fertigen Video)");
        bx.append(&cb_priv);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        bx.append(&list);
        let e_new = gtk::Entry::new();
        e_new.set_placeholder_text(Some("Neuer Eintrag, Enter = Aufgabe"));
        bx.append(&e_new);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let b_task = gtk::Button::with_label("To-do");
        let b_sec = gtk::Button::with_label("Überschrift");
        let b_note = gtk::Button::with_label("Notiz");
        row.append(&b_task); row.append(&b_sec); row.append(&b_note);
        bx.append(&row);
        // weitere Bausteine: der Eintrag ist Pfad, Adresse, Farben oder die Überschrift der Zielkarte
        let row_b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let b_img = gtk::Button::with_label("Bild");
        let b_vid = gtk::Button::with_label("Video");
        let b_link = gtk::Button::with_label("Link");
        let b_file = gtk::Button::with_label("Datei");
        let b_col = gtk::Button::with_label("Farben");
        let b_con = gtk::Button::with_label("→ Karte");
        b_img.set_tooltip_text(Some("Eintrag = Pfad zu einem Bild"));
        b_vid.set_tooltip_text(Some("Eintrag = Pfad zu einem Video"));
        b_link.set_tooltip_text(Some("Eintrag = Adresse, optional „Titel | https://…“"));
        b_file.set_tooltip_text(Some("Eintrag = Pfad zu einer Datei (PDF, Dokument …)"));
        b_col.set_tooltip_text(Some("Eintrag = Farben, z. B. #00c853 #041318"));
        b_con.set_tooltip_text(Some("Eintrag = Überschrift der Karte, zu der eine Linie gezogen wird"));
        for b in [&b_img, &b_vid, &b_link, &b_file, &b_col, &b_con] { row_b.append(b); }
        bx.append(&row_b);
        let row2 = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let b_new = gtk::Button::with_label("+ Neue Projektkarte");
        b_new.add_css_class("wb-primary");
        let b_hide = gtk::Button::with_label("Ausblenden");
        let b_close = gtk::Button::with_label("Fertig");
        b_close.set_tooltip_text(Some("Feld schließen, die Karte bleibt stehen (Esc)"));
        row2.append(&b_new); row2.append(&b_hide); row2.append(&b_close);
        bx.append(&row2);
        pop.set_child(Some(&bx));
        {
            // Knopf in der Leiste öffnet und schließt das Kartenfeld neben der Leiste
            let (pw, bd) = (pop.clone(), Rc::downgrade(&board));
            card_btn.connect_toggled(move |btn| {
                let pop = &pw;
                if btn.is_active() {
                    if let Some(b) = bd.upgrade() {
                        let o = b.opts.borrow();
                        let off = 10 + b.bar.width().max(40) + 8;
                        if o.right { place_input(pop, None, Some(off), o.top); } else { place_input(pop, Some(off), None, o.top); }
                    }
                    pop.present();
                } else {
                    pop.set_visible(false);
                }
            });
            let cb = card_btn.clone();
            b_close.connect_clicked(move |_| cb.set_active(false));
            let keys = gtk::EventControllerKey::new();
            let cb = card_btn.clone();
            keys.connect_key_pressed(move |_, k, _, _| {
                if k == gdk::Key::Escape { cb.set_active(false); glib::Propagation::Stop } else { glib::Propagation::Proceed }
            });
            pop.add_controller(keys);
            let cb = card_btn.clone();
            pop.connect_close_request(move |_| { cb.set_active(false); glib::Propagation::Stop });
        }

        // Text der Karte im Kartenformat und an die Zeichenebene geben
        let publish: Rc<dyn Fn()> = {
            let (bd, ce) = (Rc::downgrade(&board), ce.clone());
            Rc::new(move || {
                let Some(b) = bd.upgrade() else { return };
                let mut c = ce.borrow_mut();
                let mut text = String::new();
                if c.private { text.push_str("@Privat\n"); }
                if !c.title.trim().is_empty() { text.push_str(&format!("# {}\n", c.title.trim())); }
                for l in &c.lines { text.push_str(l); text.push('\n'); }
                let (sw, sh) = b.size();
                let (wf, size) = (0.24, 0.02);
                let hpx = crate::annot::card_height(&text, wf * sw, size * sh);
                // gegenüber der Leiste, damit das Kartenfeld die Karte nicht verdeckt
                let x = if b.opts.borrow().right { 0.05 } else { 1.0 - wf - 0.05 };
                let n_cards = b.objects.borrow().iter().filter(|o| fs(&o.1, "type") == "card").count();
                let y0 = 0.1 + 0.04 * (n_cards % 8) as f64;
                let r5 = |v: f64| (v * 100000.0).round() / 100000.0;
                match c.id.clone() {
                    Some(id) => {
                        let mut m = Map::new();
                        m.insert("text".into(), json!(text));
                        let old = b.objects.borrow().iter().find(|o| o.0 == id).and_then(|o| f4(&o.1, "rect"));
                        if let Some(r) = old { m.insert("rect".into(), json!([r[0], r[1], r[2], r5(hpx / sh)])); }
                        b.update(&id, m);
                    }
                    None => {
                        let mut m = Map::new();
                        m.insert("type".into(), json!("card"));
                        m.insert("rect".into(), json!([r5(x), r5(y0), wf, r5(hpx / sh)]));
                        m.insert("text".into(), json!(text));
                        m.insert("size".into(), json!(size));
                        m.insert("color".into(), json!("#00c853"));
                        c.id = Some(b.add(m));
                    }
                }
            })
        };
        // Liste der Einträge neu aufbauen
        let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        {
            let (list, ce, publish, rb) = (list.clone(), ce.clone(), publish.clone(), rebuild.clone());
            let f: Rc<dyn Fn()> = Rc::new(move || {
                while let Some(ch) = list.first_child() { list.remove(&ch); }
                let lines = ce.borrow().lines.clone();
                for (i, l) in lines.iter().enumerate() {
                    let r = gtk::Box::new(gtk::Orientation::Horizontal, 4);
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
                            let lab = gtk::Label::new(Some(l.trim_start_matches("## ")));
                            lab.set_xalign(0.0);
                            lab.set_hexpand(true);
                            lab.set_wrap(true);
                            if l.starts_with("## ") { lab.add_css_class("wb-head"); } else { lab.add_css_class("wb-dim"); }
                            r.append(&lab);
                        }
                    }
                    let del = gtk::Button::with_label("✕");
                    del.add_css_class("flat");
                    del.set_tooltip_text(Some("Eintrag entfernen"));
                    let (ce, publish, rb) = (ce.clone(), publish.clone(), rb.clone());
                    del.connect_clicked(move |_| {
                        { let mut c = ce.borrow_mut(); if i < c.lines.len() { c.lines.remove(i); } }
                        publish();
                        let f = rb.borrow().clone();
                        if let Some(f) = f { glib::idle_add_local_once(move || f()); }
                    });
                    r.append(&del);
                    list.append(&r);
                }
            });
            *rebuild.borrow_mut() = Some(f);
        }
        let add_line = {
            let (ce, publish, rebuild, e_new) = (ce.clone(), publish.clone(), rebuild.clone(), e_new.clone());
            Rc::new(move |kind: &str| {
                let t = e_new.text().trim().to_string();
                if t.is_empty() { return; }
                ce.borrow_mut().lines.push(match kind {
                    "sec" => format!("## {t}"), "note" => t, "img" => format!("Bild: {t}"), "vid" => format!("Video: {t}"),
                    "link" => format!("Link: {t}"), "file" => format!("Datei: {t}"), "col" => format!("Farben: {t}"), "con" => format!("-> {t}"),
                    _ => format!("[ ] {t}"),
                });
                e_new.set_text("");
                publish();
                if let Some(f) = rebuild.borrow().clone() { f(); }
            })
        };
        { let a = add_line.clone(); e_new.connect_activate(move |_| a("task")); }
        { let a = add_line.clone(); b_task.connect_clicked(move |_| a("task")); }
        { let a = add_line.clone(); b_sec.connect_clicked(move |_| a("sec")); }
        { let a = add_line.clone(); b_note.connect_clicked(move |_| a("note")); }
        for (b, k) in [(&b_img, "img"), (&b_vid, "vid"), (&b_link, "link"), (&b_file, "file"), (&b_col, "col"), (&b_con, "con")] {
            let a = add_line.clone();
            b.connect_clicked(move |_| a(k));
        }
        { let (ce, publish) = (ce.clone(), publish.clone()); e_title.connect_activate(move |e| { ce.borrow_mut().title = e.text().to_string(); publish(); }); }
        { let (ce, publish) = (ce.clone(), publish.clone()); cb_priv.connect_toggled(move |cb| { ce.borrow_mut().private = cb.is_active(); publish(); }); }
        {
            // neue Karte: die bisherige bleibt stehen
            let (ce, rebuild, e_title, cb_priv) = (ce.clone(), rebuild.clone(), e_title.clone(), cb_priv.clone());
            b_new.connect_clicked(move |_| {
                *ce.borrow_mut() = CardEdit { title: "Überschrift".into(), ..Default::default() };
                e_title.set_text("");
                cb_priv.set_active(false);
                if let Some(f) = rebuild.borrow().clone() { f(); }
                e_title.grab_focus();
            });
        }
        {
            let (ce, bd) = (ce.clone(), Rc::downgrade(&board));
            b_hide.connect_clicked(move |_| { let id = ce.borrow_mut().id.take(); if let (Some(id), Some(b)) = (id, bd.upgrade()) { b.remove(&id); } });
        }
        {
            // beim Öffnen: Tastatur für die Eingabefelder, Karte erscheint sofort
            let (bd, ce2, publish2, e_title2) = (Rc::downgrade(&board), ce.clone(), publish.clone(), e_title.clone());
            let _ = &bd;
            pop.connect_show(move |_| {
                let (ce, publish, e_title) = (&ce2, &publish2, &e_title2);
                let t = e_title.text().to_string();
                if !t.trim().is_empty() { ce.borrow_mut().title = t; }
                if ce.borrow().id.is_none() { publish(); }
            });
            let (bd, ce, publish, e_title) = (Rc::downgrade(&board), ce.clone(), publish.clone(), e_title.clone());
            let _ = &bd;
            pop.connect_hide(move |_| {
                // Überschrift auch ohne Enter übernehmen
                let t = e_title.text().to_string();
                if !t.trim().is_empty() && t != ce.borrow().title { ce.borrow_mut().title = t; publish(); }
            });
        }
    }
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
        side_btn.connect_clicked(move |_| {
            if let Some(b) = bd.upgrade() {
                let r = !b.opts.borrow().right;
                b.opts.borrow_mut().right = r;
                sp.set_position(if r { gtk::PositionType::Left } else { gtk::PositionType::Right });
                mp.set_position(if r { gtk::PositionType::Left } else { gtk::PositionType::Right });
                let dir = if r { gtk::ArrowType::Left } else { gtk::ArrowType::Right };
                cb2.set_direction(dir);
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
            for (_, st) in b.objects.borrow().iter() { draw_object(cr, st, w, h); }
            if let Some(p) = b.preview.borrow().as_ref() { draw_object(cr, p, w, h); }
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
                                // Notizzettel in Handschrift; weiße Schrift wäre auf Gelb unlesbar
                                let c = b.color();
                                m.insert("size".into(), json!(0.04));
                                m.insert("font".into(), json!("hand"));
                                m.insert("color".into(), json!(if c.eq_ignore_ascii_case("#ffffff") { "#d6223b".to_string() } else { c }));
                                m.insert("fill".into(), json!("#fff3b0"));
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
        drag.connect_drag_update(move |_, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            let (w, h) = b.size();
            let s = ds.get();
            let p = (s.0 + dx / w, s.1 + dy / h);
            let t = b.tool.get();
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
        drag.connect_drag_end(move |_, dx, dy| {
            let Some(b) = bd.upgrade() else { return };
            let (w, h) = b.size();
            let s = ds.get();
            let p = (s.0 + dx / w, s.1 + dy / h);
            let t = b.tool.get();
            *b.preview.borrow_mut() = None;
            if t == Tool::Pointer {
                if let Some(id) = pid.borrow_mut().take() {
                    let bd = Rc::downgrade(&b);
                    glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || { if let Some(b) = bd.upgrade() { b.remove(&id); } });
                }
                return;
            }
            dp.borrow_mut().push(p);
            if let Some(m) = b.shape_from_drag(t, s, p, &dp.borrow()) { b.add(m); }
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
            if key == gdk::Key::Escape { b.set_drawing(false); return glib::Propagation::Stop; }
            if state.contains(gdk::ModifierType::CONTROL_MASK) && (key == gdk::Key::z || key == gdk::Key::Z) { b.undo(); return glib::Propagation::Stop; }
            if key == gdk::Key::Delete { b.clear(); return glib::Propagation::Stop; }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optionen_hin_und_zurueck() {
        let o = Opts { monitor: "DP-1".into(), right: true, top: 222, color: "#00e676".into(), width: 2, fade: 5.0, draw: true };
        let b = Opts::from_args(&o.to_args());
        assert_eq!((b.monitor.as_str(), b.right, b.top, b.color.as_str(), b.width, b.fade, b.draw), ("DP-1", true, 222, "#00e676", 2, 5.0, true));
    }
}
