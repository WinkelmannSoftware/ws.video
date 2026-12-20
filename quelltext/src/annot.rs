//! Anmerkungen (Text, Formen, Pfeile) und Schatten werden mit Cairo/Pango als PNG gezeichnet
//! und in der Zeitleiste wie Bilder behandelt.
use crate::model::{parse_color, Clip, Kind, Shape};
use gtk::cairo;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

/// Zähler für neu installierte Schriften: Danach müssen Texte neu gezeichnet werden.
static FONT_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn clear_cache() { FONT_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }

pub fn cache_dir() -> PathBuf {
    let d = gtk::glib::user_cache_dir().join("ws-video").join("bilder");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub fn shape_path(cr: &cairo::Context, shape: Shape, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    match shape {
        Shape::Rect => cr.rectangle(x, y, w, h),
        Shape::Rounded => {
            let r = (radius.clamp(0.0, 1.0) * w.min(h) / 2.0).max(0.0);
            let pi = std::f64::consts::PI;
            cr.new_sub_path();
            cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
            cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
            cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
            cr.arc(x + r, y + r, r, pi, 1.5 * pi);
            cr.close_path();
        }
        Shape::Ellipse => {
            cr.save().ok();
            cr.translate(x + w / 2.0, y + h / 2.0);
            cr.scale(w / 2.0, h / 2.0);
            cr.new_sub_path();
            cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * std::f64::consts::PI);
            cr.restore().ok();
            cr.close_path();
        }
    }
}

/// Dreifacher Box-Weichzeichner auf dem Alphakanal einer ARGB32-Fläche (ergibt einen weichen Schatten).
fn blur_alpha(data: &mut [u8], w: usize, h: usize, stride: usize, r: usize) {
    if r == 0 { return; }
    let mut a: Vec<u32> = vec![0; w * h];
    for y in 0..h { for x in 0..w { a[y * w + x] = data[y * stride + x * 4 + 3] as u32; } }
    let mut tmp = vec![0u32; w * h];
    for _ in 0..3 {
        // horizontal
        for y in 0..h {
            let row = &a[y * w..(y + 1) * w];
            let mut sum: u32 = 0;
            let win = (2 * r + 1) as u32;
            for i in 0..=r.min(w - 1) { sum += row[i]; }
            for x in 0..w {
                tmp[y * w + x] = sum / win;
                if x + r + 1 < w { sum += row[x + r + 1]; }
                if x >= r { sum -= row[x - r]; }
            }
        }
        // vertikal
        for x in 0..w {
            let mut sum: u32 = 0;
            let win = (2 * r + 1) as u32;
            for i in 0..=r.min(h - 1) { sum += tmp[i * w + x]; }
            for y in 0..h {
                a[y * w + x] = sum / win;
                if y + r + 1 < h { sum += tmp[(y + r + 1) * w + x]; }
                if y >= r { sum -= tmp[(y - r) * w + x]; }
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * stride + x * 4;
            let v = a[y * w + x].min(255) as u8;
            data[i] = 0;
            data[i + 1] = 0;
            data[i + 2] = 0;
            data[i + 3] = v;
        }
    }
}

/// Erzeugt eine Schattenfläche für die im Callback gezeichnete Form.
fn shadow_surface(w: i32, h: i32, blur: usize, strength: f64, draw: &dyn Fn(&cairo::Context)) -> Option<cairo::ImageSurface> {
    let mut surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let cr = cairo::Context::new(&surf).ok()?;
        cr.set_source_rgba(0.0, 0.0, 0.0, strength);
        draw(&cr);
    }
    surf.flush();
    let stride = surf.stride() as usize;
    {
        let mut data = surf.data().ok()?;
        blur_alpha(&mut data, w as usize, h as usize, stride, blur);
    }
    surf.mark_dirty();
    Some(surf)
}

pub struct Rendered {
    pub path: String,
    /// Rand um das eigentliche Rechteck (Projektpixel)
    pub pad: f64,
}

fn arrow_points(c: &Clip, pad: f64) -> ((f64, f64), (f64, f64)) {
    let (x0, y0, x1, y1) = (pad, pad, pad + c.w, pad + c.h);
    match c.arrow_dir {
        1 => ((x0, y1), (x1, y0)),
        2 => ((x1, y1), (x0, y0)),
        3 => ((x1, y0), (x0, y1)),
        _ => ((x0, y0), (x1, y1)),
    }
}

/// Gebogener oder handgezeichneter Pfeil von `a` nach `b` mit der aktuellen Farbe.
/// `curve` biegt ihn seitlich (Anteil der Länge), `hand` zeichnet eine offene Spitze wie mit dem Stift.
pub fn curved_arrow(cr: &cairo::Context, a: (f64, f64), b: (f64, f64), lw: f64, curve: f64, head: bool, hand: bool) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1.0);
    let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let (nx, ny) = (-uy, ux);
    // Kontrollpunkt der quadratischen Kurve
    let k = (a.0 + (b.0 - a.0) / 2.0 + nx * curve * len, a.1 + (b.1 - a.1) / 2.0 + ny * curve * len);
    let tl = ((b.0 - k.0).powi(2) + (b.1 - k.1).powi(2)).sqrt().max(1.0);
    let (tx, ty) = ((b.0 - k.0) / tl, (b.1 - k.1) / tl);
    let hl = if head { (lw * if hand { 4.2 } else { 3.6 }).min(len * 0.5) } else { 0.0 };
    // Schaft endet bei gefüllter Spitze etwas vor dem Ziel
    let e = if head && !hand { (b.0 - tx * hl * 0.7, b.1 - ty * hl * 0.7) } else { b };
    cr.new_path();
    cr.set_line_width(lw);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.move_to(a.0, a.1);
    // quadratisch -> kubisch
    let c1 = (a.0 + 2.0 / 3.0 * (k.0 - a.0), a.1 + 2.0 / 3.0 * (k.1 - a.1));
    let c2 = (e.0 + 2.0 / 3.0 * (k.0 - e.0), e.1 + 2.0 / 3.0 * (k.1 - e.1));
    cr.curve_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
    let _ = cr.stroke();
    if !head { return; }
    let (px, py) = (-ty, tx);
    let w = if hand { 0.62 } else { 0.5 };
    let l = (b.0 - tx * hl + px * hl * w, b.1 - ty * hl + py * hl * w);
    let r = (b.0 - tx * hl - px * hl * w, b.1 - ty * hl - py * hl * w);
    if hand {
        cr.move_to(l.0, l.1);
        cr.line_to(b.0, b.1);
        cr.line_to(r.0, r.1);
        let _ = cr.stroke();
    } else {
        // schlanke Spitze mit leicht eingezogenem Ende
        let m = (b.0 - tx * hl * 0.72, b.1 - ty * hl * 0.72);
        cr.move_to(b.0, b.1);
        cr.line_to(l.0, l.1);
        cr.line_to(m.0, m.1);
        cr.line_to(r.0, r.1);
        cr.close_path();
        let _ = cr.fill();
    }
}

/// Handgezeichneter Kreis bzw. Rahmen: leicht schwankend, das Ende läuft über den Anfang hinaus.
pub fn hand_shape(cr: &cairo::Context, ellipse: bool, x: f64, y: f64, w: f64, h: f64, lw: f64) {
    let pi = std::f64::consts::PI;
    cr.new_path();
    cr.set_line_width(lw);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    if ellipse {
        let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let n = 64;
        let (a0, a1) = (-0.55 * pi, 1.62 * pi);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let ang = a0 + (a1 - a0) * t;
            // Radius wächst zum Ende hin etwas, wie ein schneller Strich
            let k = 1.0 + 0.06 * (t - 0.5) + 0.015 * (ang * 3.0).sin();
            let (px, py) = (cx + rx * k * ang.cos(), cy + ry * k * ang.sin());
            if i == 0 { cr.move_to(px, py); } else { cr.line_to(px, py); }
        }
    } else {
        let j = (w.min(h) * 0.02).min(lw);
        cr.move_to(x - j, y + j * 0.5);
        cr.line_to(x + w + j, y - j * 0.3);
        cr.line_to(x + w - j * 0.4, y + h + j);
        cr.line_to(x + j * 0.3, y + h - j * 0.2);
        cr.line_to(x + j * 0.2, y - j * 1.6);
    }
    let _ = cr.stroke();
}

// ---------------------------------------------------------------------------------------------
// Projektkarte (Baustein)

/// Inhalt einer Projektkarte. Textformat, Zeile für Zeile:
/// `# Überschrift`, `@Kennzeichnung` (z. B. `@Privat`), freie Zeilen = Unterzeile bzw. Notiz,
/// `## Abschnitt`, `[ ] Aufgabe`, `[x] erledigte Aufgabe`, `- Punkt`.
#[derive(Debug, Default, PartialEq)]
pub struct Card {
    pub title: String,
    pub tags: Vec<String>,
    pub lines: Vec<CardLine>,
    /// Nummer des Eintrags (nicht leere Zeile ohne `@`) je Zeile in `lines`, für Klicks in die Karte
    pub src: Vec<usize>,
    /// Nummer des Eintrags der Überschrift
    pub title_src: Option<usize>,
}

/// Lage einer Zeile in der gezeichneten Karte (Pixel ab oben links der Karte)
#[derive(Debug, Clone, PartialEq)]
pub struct CardRow {
    /// Eintrag (siehe `Card::src`)
    pub item: usize,
    pub y0: f64,
    pub y1: f64,
    /// Kästchen einer Aufgabe: x, y, Seitenlänge
    pub check: Option<[f64; 3]>,
}

#[derive(Debug, PartialEq)]
pub enum CardLine {
    Note(String), Section(String), Task(bool, String), Bullet(String),
    /// Bild (Pfad), Video (Pfad), Link (Adresse, Titel), Datei (Pfad), Farbmuster (#rrggbb …), Verbindung zu einer Karte (Überschrift)
    Image(String), Video(String), Link(String, String), File(String), Colors(Vec<String>), Connect(String),
}

/// Präfix einer Kartenzeile (ohne Groß-/Kleinschreibung), z. B. „Bild:“
fn prefixed<'a>(l: &'a str, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if l.len() >= k.len() && l.is_char_boundary(k.len()) && l[..k.len()].eq_ignore_ascii_case(k) { return Some(l[k.len()..].trim()); }
    }
    None
}

pub fn card_parse(text: &str) -> Card {
    let mut c = Card::default();
    let mut item = 0usize;
    for raw in text.lines() {
        let l = raw.trim();
        if l.is_empty() { continue; }
        if let Some(t) = l.strip_prefix('@') { c.tags.extend(t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty())); continue; }
        let n0 = c.lines.len();
        let had_title = !c.title.is_empty();
        if let Some(t) = l.strip_prefix("## ") { c.lines.push(CardLine::Section(t.trim().into())); }
        else if let Some(t) = l.strip_prefix("# ") { if c.title.is_empty() { c.title = t.trim().into(); } else { c.lines.push(CardLine::Section(t.trim().into())); } }
        else if let Some(t) = l.strip_prefix("[x]").or_else(|| l.strip_prefix("[X]")) { c.lines.push(CardLine::Task(true, t.trim().into())); }
        else if let Some(t) = l.strip_prefix("[ ]").or_else(|| l.strip_prefix("[]")) { c.lines.push(CardLine::Task(false, t.trim().into())); }
        else if let Some(t) = l.strip_prefix("- ") { c.lines.push(CardLine::Bullet(t.trim().into())); }
        else if let Some(t) = prefixed(l, &["Bild:", "Image:"]) { c.lines.push(CardLine::Image(t.into())); }
        else if let Some(t) = prefixed(l, &["Video:"]) { c.lines.push(CardLine::Video(t.into())); }
        else if let Some(t) = prefixed(l, &["Datei:", "File:"]) { c.lines.push(CardLine::File(t.into())); }
        else if let Some(t) = prefixed(l, &["Farben:", "Farbe:", "Colors:"]) {
            c.lines.push(CardLine::Colors(t.split(|ch: char| ch == ',' || ch.is_whitespace()).filter(|x| x.starts_with('#') && x.len() >= 4).map(|x| x.to_string()).collect()));
        }
        else if let Some(t) = prefixed(l, &["Link:"]) {
            // „Link: Titel | https://…“ oder nur die Adresse
            let (title, url) = match t.split_once('|') { Some((a, b)) => (a.trim().to_string(), b.trim().to_string()), None => (String::new(), t.to_string()) };
            c.lines.push(CardLine::Link(url, title));
        }
        else if let Some(t) = l.strip_prefix("->").or_else(|| l.strip_prefix("→")) { c.lines.push(CardLine::Connect(t.trim().into())); }
        else { c.lines.push(CardLine::Note(l.into())); }
        if c.lines.len() > n0 { c.src.push(item); } else if !had_title && !c.title.is_empty() { c.title_src = Some(item); }
        item += 1;
    }
    c
}

impl Card {
    pub fn private(&self) -> bool { self.tags.iter().any(|t| t.eq_ignore_ascii_case("privat") || t.eq_ignore_ascii_case("private")) }
}

/// Karte zeichnen: links oben (x, y), Breite w, Grundschrift `base` (Pixel). `time` erscheint als Uhr-Chip.
/// Liefert die Höhe. Mit `draw = false` wird nur gemessen.
pub fn draw_card(cr: &cairo::Context, text: &str, x: f64, y: f64, w: f64, base: f64, time: &str, accent: (f64, f64, f64), draw: bool) -> f64 {
    draw_card_rows(cr, text, x, y, w, base, time, accent, draw, None)
}

/// Zeilen einer Karte ausmessen (für Klicks: Aufgabe abhaken, Zeile bearbeiten, Einfügestelle)
pub fn card_rows(text: &str, w: f64, base: f64) -> (Vec<CardRow>, f64) {
    let mut rows = Vec::new();
    let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, 4, 4) else { return (rows, base * 6.0) };
    let Ok(cr) = cairo::Context::new(&surf) else { return (rows, base * 6.0) };
    let h = draw_card_rows(&cr, text, 0.0, 0.0, w, base, "", (0.0, 0.0, 0.0), false, Some(&mut rows));
    (rows, h)
}

#[allow(clippy::too_many_arguments)]
fn draw_card_rows(cr: &cairo::Context, text: &str, x: f64, y: f64, w: f64, base: f64, time: &str, accent: (f64, f64, f64), draw: bool, mut rows: Option<&mut Vec<CardRow>>) -> f64 {
    let card = card_parse(text);
    let pad = base * 1.1;
    let inner = (w - pad * 2.0).max(10.0);
    let layout = |s: &str, size: f64, bold: bool, width: f64| {
        let l = pangocairo::functions::create_layout(cr);
        let mut fd = gtk::pango::FontDescription::from_string("Inter, Sans");
        fd.set_absolute_size(size * gtk::pango::SCALE as f64);
        if bold { fd.set_weight(gtk::pango::Weight::Bold); }
        l.set_font_description(Some(&fd));
        l.set_width((width * gtk::pango::SCALE as f64) as i32);
        l.set_wrap(gtk::pango::WrapMode::WordChar);
        l.set_text(s);
        l
    };
    // erst messen, dann zeichnen (Hintergrund braucht die Höhe)
    let mut ops: Vec<(f64, f64, gtk::pango::Layout, (f64, f64, f64), Option<bool>)> = Vec::new();
    // Bilder, Videos, Farbmuster, Symbole von Link und Datei: (x, y, w, h, Art)
    let mut extras: Vec<(f64, f64, f64, f64, Extra)> = Vec::new();
    let mut cy = pad;
    // Farben aus dem Winkelmann.Software-Design: dunkles Blaugrün, helle Schrift, Grün als Akzent
    let dark = (0.961, 0.973, 0.98);
    let dim = (0.70, 0.76, 0.79);
    let green = (0.0, 0.902, 0.463);
    let link_col = (0.0, 0.72, 1.0);
    // Chips: Uhrzeit und Kennzeichnungen
    let mut chips: Vec<(f64, f64, gtk::pango::Layout, bool)> = Vec::new();
    let mut cx = 0.0;
    let chip_h = base * 1.5;
    if !time.is_empty() { let l = layout(&format!("◷ {time}"), base * 0.8, true, 1e6); let tw = l.pixel_size().0 as f64; chips.push((cx, tw, l, false)); cx += tw + base * 1.4; }
    for t in &card.tags { let l = layout(t, base * 0.75, true, 1e6); let tw = l.pixel_size().0 as f64; chips.push((cx, tw, l, true)); cx += tw + base * 1.4; }
    if !chips.is_empty() { cy += chip_h + base * 0.7; }
    if !card.title.is_empty() {
        let l = layout(&card.title, base * 1.55, true, inner);
        let h = l.pixel_size().1 as f64;
        ops.push((pad, cy, l, dark, None));
        if let (Some(r), Some(i)) = (rows.as_deref_mut(), card.title_src) { r.push(CardRow { item: i, y0: cy, y1: cy + h, check: None }); }
        cy += h + base * 0.35;
    }
    let mut first_section = true;
    let icon_w = base * 1.6;
    for (li, line) in card.lines.iter().enumerate() {
        let y_row = cy;
        let mut check = None;
        match line {
            CardLine::Note(t) => { let l = layout(t, base * 0.95, false, inner); let h = l.pixel_size().1 as f64; ops.push((pad, cy, l, dim, None)); cy += h + base * 0.3; }
            CardLine::Section(t) => {
                cy += if first_section { base * 0.6 } else { base * 0.9 };
                first_section = false;
                let l = layout(t, base * 1.05, true, inner);
                let h = l.pixel_size().1 as f64;
                ops.push((pad, cy, l, green, None));
                cy += h + base * 0.45;
            }
            CardLine::Task(done, t) => {
                let bx = base * 1.15;
                let l = layout(t, base * 0.95, false, inner - bx - base * 0.6);
                let h = (l.pixel_size().1 as f64).max(bx);
                check = Some([pad, cy + (h - bx) / 2.0, bx]);
                ops.push((pad + bx + base * 0.6, cy + (h - l.pixel_size().1 as f64) / 2.0, l, dark, Some(*done)));
                cy += h + base * 0.45;
            }
            CardLine::Bullet(t) => {
                let l = layout(&format!("•  {t}"), base * 0.95, false, inner);
                let h = l.pixel_size().1 as f64;
                ops.push((pad, cy, l, dark, None));
                cy += h + base * 0.3;
            }
            CardLine::Image(path) | CardLine::Video(path) => {
                let video = matches!(line, CardLine::Video(_));
                let max_h = base * 9.0;
                let surf = media_preview(path, video, inner, max_h);
                let (w0, h0) = surf.as_ref().map(|s| (s.width() as f64, s.height() as f64)).unwrap_or((inner, base * 5.0));
                let k = (inner / w0).min(max_h / h0).min(1.0);
                let (iw, ih) = if surf.is_some() { (w0 * k, h0 * k) } else { (inner, base * 5.0) };
                cy += base * 0.2;
                extras.push((pad, cy, iw, ih, Extra::Media(surf, video, path.clone())));
                cy += ih + base * 0.5;
            }
            CardLine::Link(..) | CardLine::File(_) => {
                let (file, label) = match line {
                    CardLine::File(p) => (true, std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.clone())),
                    CardLine::Link(u, t) => (false, if t.is_empty() { u.trim_start_matches("https://").trim_start_matches("http://").to_string() } else { t.clone() }),
                    _ => unreachable!(),
                };
                let l = layout(&label, base * 0.95, !file, inner - icon_w - base * 0.5);
                let h = (l.pixel_size().1 as f64).max(icon_w);
                extras.push((pad, cy + (h - icon_w) / 2.0, icon_w, icon_w, if file { Extra::FileIcon(file_ext(&label)) } else { Extra::LinkIcon }));
                ops.push((pad + icon_w + base * 0.5, cy + (h - l.pixel_size().1 as f64) / 2.0, l, if file { dark } else { link_col }, None));
                cy += h + base * 0.45;
            }
            CardLine::Colors(cols) => {
                if cols.is_empty() { continue; }
                let sw = base * 2.2;
                let labels: Vec<_> = cols.iter().map(|c| layout(c, base * 0.6, false, 1e6)).collect();
                let lw = labels.iter().map(|l| l.pixel_size().0 as f64).fold(0.0, f64::max);
                let step = sw.max(lw) + base * 0.6;
                let per_row = ((inner + base * 0.6) / step).floor().max(1.0) as usize;
                for (i, (c, l)) in cols.iter().zip(labels).enumerate() {
                    let (r, k) = (i / per_row, i % per_row);
                    extras.push((pad + k as f64 * step, cy + r as f64 * (sw + base * 1.4), sw, sw, Extra::Swatch(c.clone())));
                    ops.push((pad + k as f64 * step, cy + r as f64 * (sw + base * 1.4) + sw + base * 0.15, l, dim, None));
                }
                let nrows = (cols.len() + per_row - 1) / per_row;
                cy += nrows as f64 * (sw + base * 1.4) + base * 0.2;
            }
            _ => {}
        }
        if let (Some(r), Some(i)) = (rows.as_deref_mut(), card.src.get(li)) { r.push(CardRow { item: *i, y0: y_row, y1: cy, check }); }
    }
    let total = cy + pad * 0.8;
    if !draw { return total; }
    // Karte mit weichem Schatten
    crate::ui::rounded_rect(cr, x + 2.0, y + base * 0.35, w, total, base * 0.6);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.28);
    let _ = cr.fill();
    crate::ui::rounded_rect(cr, x, y, w, total, base * 0.6);
    cr.set_source_rgba(0.024, 0.082, 0.114, 0.97);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
    cr.set_line_width((base * 0.06).max(1.0));
    let _ = cr.stroke();
    // farbiger Streifen oben
    let _ = cr.save();
    crate::ui::rounded_rect(cr, x, y, w, total, base * 0.6);
    cr.clip();
    cr.rectangle(x, y, w, base * 0.3);
    cr.set_source_rgb(accent.0, accent.1, accent.2);
    let _ = cr.fill();
    let _ = cr.restore();
    for (chx, tw, l, tag) in &chips {
        crate::ui::rounded_rect(cr, x + pad + chx, y + pad, tw + base * 0.9, chip_h, chip_h / 2.0);
        if *tag { cr.set_source_rgba(0.0, 0.902, 0.463, 0.16); } else { cr.set_source_rgba(1.0, 1.0, 1.0, 0.08); }
        let _ = cr.fill();
        if *tag { cr.set_source_rgb(green.0, green.1, green.2); } else { cr.set_source_rgb(dark.0, dark.1, dark.2); }
        cr.move_to(x + pad + chx + base * 0.45, y + pad + (chip_h - l.pixel_size().1 as f64) / 2.0);
        pangocairo::functions::show_layout(cr, l);
    }
    for (ex, ey, ew, eh, kind) in &extras {
        let (ex, ey) = (x + ex, y + ey);
        match kind {
            Extra::Media(surf, video, path) => {
                crate::ui::rounded_rect(cr, ex, ey, *ew, *eh, base * 0.35);
                let _ = cr.save();
                cr.clip_preserve();
                match surf {
                    Some(sf) => {
                        cr.new_path();
                        cr.translate(ex, ey);
                        cr.scale(ew / sf.width() as f64, eh / sf.height() as f64);
                        let _ = cr.set_source_surface(sf, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                    None => {
                        cr.set_source_rgb(0.10, 0.18, 0.22);
                        let _ = cr.fill();
                        let l = layout(&std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), base * 0.75, false, ew - base);
                        cr.set_source_rgb(dim.0, dim.1, dim.2);
                        cr.move_to(ex + base * 0.5, ey + eh - base * 1.4);
                        pangocairo::functions::show_layout(cr, &l);
                    }
                }
                let _ = cr.restore();
                if *video {
                    // Abspielknopf in der Mitte
                    let (mx, my, r) = (ex + ew / 2.0, ey + eh / 2.0, base * 1.4);
                    cr.arc(mx, my, r, 0.0, 2.0 * std::f64::consts::PI);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
                    let _ = cr.fill();
                    cr.move_to(mx - r * 0.35, my - r * 0.5);
                    cr.line_to(mx + r * 0.55, my);
                    cr.line_to(mx - r * 0.35, my + r * 0.5);
                    cr.close_path();
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    let _ = cr.fill();
                }
            }
            Extra::Swatch(c) => {
                let k = parse_color(c);
                crate::ui::rounded_rect(cr, ex, ey, *ew, *eh, base * 0.35);
                cr.set_source_rgba(k.0, k.1, k.2, 1.0);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.15);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
            Extra::LinkIcon => {
                cr.arc(ex + ew / 2.0, ey + eh / 2.0, ew / 2.0 - 1.0, 0.0, 2.0 * std::f64::consts::PI);
                cr.set_source_rgb(link_col.0, link_col.1, link_col.2);
                cr.set_line_width((base * 0.1).max(1.2));
                let _ = cr.stroke();
                cr.move_to(ex + ew * 0.35, ey + eh * 0.65);
                cr.line_to(ex + ew * 0.66, ey + eh * 0.34);
                cr.move_to(ex + ew * 0.42, ey + eh * 0.34);
                cr.line_to(ex + ew * 0.66, ey + eh * 0.34);
                cr.line_to(ex + ew * 0.66, ey + eh * 0.58);
                let _ = cr.stroke();
            }
            Extra::FileIcon(ext) => {
                // Blatt mit Eselsohr und Endung
                let (fw, fh) = (ew * 0.78, eh);
                let fx = ex + (ew - fw) / 2.0;
                let fold = fw * 0.3;
                cr.move_to(fx, ey);
                cr.line_to(fx + fw - fold, ey);
                cr.line_to(fx + fw, ey + fold);
                cr.line_to(fx + fw, ey + fh);
                cr.line_to(fx, ey + fh);
                cr.close_path();
                cr.set_source_rgb(0.10, 0.18, 0.22);
                let _ = cr.fill_preserve();
                cr.set_source_rgb(dark.0, dark.1, dark.2);
                cr.set_line_width((base * 0.09).max(1.0));
                let _ = cr.stroke();
                if !ext.is_empty() {
                    let l = layout(&ext.to_uppercase(), base * 0.42, true, 1e6);
                    let (tw, th) = l.pixel_size();
                    cr.move_to(fx + (fw - tw as f64) / 2.0, ey + fh * 0.62 - th as f64 / 2.0);
                    pangocairo::functions::show_layout(cr, &l);
                }
            }
        }
    }
    for (lx, ly, l, col, task) in &ops {
        if let Some(done) = task {
            let bx = base * 1.15;
            let (bxx, byy) = (x + pad, y + ly + (l.pixel_size().1 as f64 - bx) / 2.0);
            crate::ui::rounded_rect(cr, bxx, byy, bx, bx, bx * 0.22);
            if *done {
                cr.set_source_rgb(green.0, green.1, green.2);
                let _ = cr.fill();
                cr.set_source_rgb(0.016, 0.075, 0.094);
                cr.set_line_width((bx * 0.14).max(1.5));
                cr.set_line_cap(cairo::LineCap::Round);
                cr.move_to(bxx + bx * 0.24, byy + bx * 0.52);
                cr.line_to(bxx + bx * 0.43, byy + bx * 0.72);
                cr.line_to(bxx + bx * 0.78, byy + bx * 0.3);
                let _ = cr.stroke();
            } else {
                cr.set_source_rgb(green.0, green.1, green.2);
                cr.set_line_width((bx * 0.09).max(1.2));
                let _ = cr.stroke();
            }
        }
        cr.set_source_rgb(col.0, col.1, col.2);
        cr.move_to(x + lx, y + ly);
        pangocairo::functions::show_layout(cr, l);
    }
    total
}

enum Extra { Media(Option<cairo::ImageSurface>, bool, String), Swatch(String), LinkIcon, FileIcon(String) }

pub fn file_ext(name: &str) -> String { std::path::Path::new(name).extension().map(|e| e.to_string_lossy().chars().take(4).collect()).unwrap_or_default() }

/// Vorschaubild für Bild oder Video in einer Karte (zwischengespeichert). Video nur, wenn GStreamer läuft.
fn media_preview(path: &str, video: bool, w: f64, h: f64) -> Option<cairo::ImageSurface> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<std::collections::HashMap<String, (i32, i32, i32, Vec<u8>)>>> = Mutex::new(None);
    let key = format!("{video}|{path}|{:.0}x{:.0}", w, h);
    let mk = |(sw, sh, stride, data): (i32, i32, i32, Vec<u8>)| cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, sw, sh, stride).ok();
    if let Some(v) = CACHE.lock().ok()?.as_ref().and_then(|m| m.get(&key)).cloned() { return mk(v); }
    let pb = card_path(path);
    let p = pb.as_path();
    if !p.is_file() { return None; }
    let surf = if video {
        if !gst::INITIALIZED.load(std::sync::atomic::Ordering::SeqCst) { return None; }
        let f = crate::engine::frame_at(&p.to_string_lossy(), 1.0, (h * 2.0).round() as i32)?;
        let src = crate::ui::frame_surface(&f)?;
        let out = cairo::ImageSurface::create(cairo::Format::ARgb32, f.w, f.h).ok()?;
        { let cr = cairo::Context::new(&out).ok()?; cr.set_source_surface(&src, 0.0, 0.0).ok()?; cr.paint().ok()?; }
        out
    } else {
        let pb = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(p, (w * 2.0).round() as i32, (h * 2.0).round() as i32, true).ok()?;
        let out = cairo::ImageSurface::create(cairo::Format::ARgb32, pb.width(), pb.height()).ok()?;
        { let cr = cairo::Context::new(&out).ok()?; gtk::gdk::prelude::GdkCairoContextExt::set_source_pixbuf(&cr, &pb, 0.0, 0.0); cr.paint().ok()?; }
        out
    };
    let (sw, sh, stride) = (surf.width(), surf.height(), surf.stride());
    surf.flush();
    let data = surf.take_data().ok()?.to_vec();
    if let Ok(mut g) = CACHE.lock() { g.get_or_insert_with(Default::default).insert(key, (sw, sh, stride, data.clone())); }
    mk((sw, sh, stride, data))
}

/// Ordner, gegen den relative Pfade in Karten aufgelöst werden (Projekt- oder Paketordner)
static CARD_BASE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);
pub fn set_card_base(dir: &std::path::Path) { if let Ok(mut g) = CARD_BASE.write() { *g = Some(dir.to_path_buf()); } }
fn card_path(p: &str) -> PathBuf {
    let pb = PathBuf::from(p);
    if pb.is_absolute() { return pb; }
    let base = CARD_BASE.read().ok().and_then(|g| g.clone());
    // im Projektordner, sonst eine Ebene darüber (Paket, wenn das Projekt in ws-video/ liegt)
    if let Some(b) = base {
        if b.join(&pb).exists() { return b.join(&pb); }
        if let Some(up) = b.parent() { if up.join(&pb).exists() { return up.join(&pb); } }
    }
    pb
}

/// Verbindungslinie zwischen zwei Karten (Rechtecke x, y, b, h): Anfang und Ende an den zugewandten Seiten
pub fn connector(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> ((f64, f64), (f64, f64)) {
    let (ac, bc) = ((a.0 + a.2 / 2.0, a.1 + a.3 / 2.0), (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0));
    let (dx, dy) = (bc.0 - ac.0, bc.1 - ac.1);
    if dy.abs() * 1.4 >= dx.abs() {
        if dy >= 0.0 { ((ac.0, a.1 + a.3), (bc.0, b.1)) } else { ((ac.0, a.1), (bc.0, b.1 + b.3)) }
    } else if dx >= 0.0 { ((a.0 + a.2, ac.1), (b.0, bc.1)) } else { ((a.0, ac.1), (b.0 + b.2, bc.1)) }
}

/// Verbindung zeichnen: gebogene Linie mit Pfeil, Ringe an beiden Enden (wie im Board)
pub fn draw_connector(cr: &cairo::Context, a: (f64, f64), b: (f64, f64), lw: f64) {
    let curve = if (b.0 - a.0).abs() > (b.1 - a.1).abs() { 0.12 } else { -0.12 };
    // Ringe an den Karten, darüber die Linie mit Spitze
    for p in [a, b] {
        cr.arc(p.0, p.1, lw * 2.4, 0.0, 2.0 * std::f64::consts::PI);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        let _ = cr.fill_preserve();
        cr.set_source_rgb(0.0, 0.66, 0.42);
        cr.set_line_width(lw * 0.8);
        let _ = cr.stroke();
    }
    cr.set_source_rgb(0.09, 0.2, 0.29);
    curved_arrow(cr, a, b, lw, curve, true, false);
}

/// Höhe einer Karte für eine Breite messen
pub fn card_height(text: &str, w: f64, base: f64) -> f64 {
    let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, 4, 4) else { return base * 6.0 };
    let Ok(cr) = cairo::Context::new(&surf) else { return base * 6.0 };
    draw_card(&cr, text, 0.0, 0.0, w, base, "00:00", (0.0, 0.0, 0.0), false)
}

/// Höhe einer Karte ohne Zeitangabe (Zeichenebene bei der Aufnahme)
pub fn card_height_plain(text: &str, w: f64, base: f64) -> f64 {
    let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, 4, 4) else { return base * 6.0 };
    let Ok(cr) = cairo::Context::new(&surf) else { return base * 6.0 };
    draw_card(&cr, text, 0.0, 0.0, w, base, "", (0.0, 0.0, 0.0), false)
}

/// Zeitangabe mm:ss für die Karte
pub fn card_time(t: f64) -> String { let s = t.max(0.0).round() as u64; format!("{:02}:{:02}", s / 60, s % 60) }

fn draw_arrow(cr: &cairo::Context, c: &Clip, pad: f64, fill_only_path: bool) {
    let (a, b) = arrow_points(c, pad);
    if c.curve != 0.0 || c.hand {
        curved_arrow(cr, a, b, c.stroke_w.max(2.0), c.curve, c.arrow_head, c.hand);
        return;
    }
    let lw = c.stroke_w.max(2.0);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1.0);
    let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let head = if c.arrow_head { (lw * 3.2).min(len * 0.6) } else { 0.0 };
    let (nx, ny) = (-uy, ux);
    let bx = b.0 - ux * head;
    let by = b.1 - uy * head;
    // Schaft als Polygon, damit Füllung und Schatten gleich aussehen
    cr.new_path();
    cr.move_to(a.0 + nx * lw / 2.0, a.1 + ny * lw / 2.0);
    cr.line_to(bx + nx * lw / 2.0, by + ny * lw / 2.0);
    if c.arrow_head {
        cr.line_to(bx + nx * head * 0.55, by + ny * head * 0.55);
        cr.line_to(b.0, b.1);
        cr.line_to(bx - nx * head * 0.55, by - ny * head * 0.55);
    }
    cr.line_to(bx - nx * lw / 2.0, by - ny * lw / 2.0);
    cr.line_to(a.0 - nx * lw / 2.0, a.1 - ny * lw / 2.0);
    cr.close_path();
    if !fill_only_path { let _ = cr.fill(); }
}

fn text_layout(cr: &cairo::Context, c: &Clip, colors: bool) -> gtk::pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = gtk::pango::FontDescription::from_string(&c.font);
    fd.set_absolute_size(c.font_size.max(4.0) * gtk::pango::SCALE as f64);
    if c.bold { fd.set_weight(gtk::pango::Weight::Bold); }
    if c.italic { fd.set_style(gtk::pango::Style::Italic); }
    layout.set_font_description(Some(&fd));
    layout.set_width((c.w.max(1.0) * gtk::pango::SCALE as f64) as i32);
    layout.set_wrap(gtk::pango::WrapMode::WordChar);
    layout.set_alignment(match c.align { 0 => gtk::pango::Alignment::Left, 2 => gtk::pango::Alignment::Right, _ => gtk::pango::Alignment::Center });
    layout.set_text(&c.text);
    if colors && !c.text_colors.is_empty() {
        // Zeichenpositionen in Bytepositionen umrechnen
        let mut idx: Vec<usize> = c.text.char_indices().map(|(i, _)| i).collect();
        idx.push(c.text.len());
        let attrs = gtk::pango::AttrList::new();
        for t in &c.text_colors {
            let (a, b) = ((t.start as usize).min(idx.len() - 1), (t.end as usize).min(idx.len() - 1));
            if b <= a { continue; }
            let k = parse_color(&t.color);
            let mut at = gtk::pango::AttrColor::new_foreground((k.0 * 65535.0) as u16, (k.1 * 65535.0) as u16, (k.2 * 65535.0) as u16);
            at.set_start_index(idx[a] as u32);
            at.set_end_index(idx[b] as u32);
            attrs.insert(at);
        }
        layout.set_attributes(Some(&attrs));
    }
    layout
}

/// Textfelder wachsen in der Höhe mit, damit kein Text abgeschnitten wird.
pub fn fit_text_height(c: &mut Clip) -> bool {
    if c.kind != Kind::Text { return false; }
    if c.wb_card {
        let need = card_height(&c.text, c.w, c.font_size.max(6.0)).ceil();
        if (need - c.h).abs() > 0.5 {
            let d = need - c.h;
            c.h = need;
            for a in c.anims.iter_mut() { a.h += d; }
            return true;
        }
        return false;
    }
    let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, 4, 4) else { return false };
    let Ok(cr) = cairo::Context::new(&surf) else { return false };
    let (_, lh) = text_layout(&cr, c, false).pixel_size();
    let need = (lh as f64 + c.font_size * 0.3).ceil();
    if need > c.h + 0.5 {
        let grow = need - c.h;
        c.h = need;
        for a in c.anims.iter_mut() { a.h += grow; }
        return true;
    }
    false
}

/// Zeichnet eine Anmerkung in eine PNG-Datei (mit Zwischenspeicher).
pub fn render(c: &Clip) -> Option<Rendered> {
    let bulge = if c.wb_icon == "@verbindung" { c.stroke_w * 3.0 + (c.w * c.w + c.h * c.h).sqrt() * 0.07 } else if c.kind == Kind::Arrow { c.curve.abs() * (c.w * c.w + c.h * c.h).sqrt() / 2.0 + c.stroke_w * 2.0 } else if c.hand { c.stroke_w * 2.0 + c.w.min(c.h) * 0.06 } else { 0.0 };
    let pad = (c.stroke_w / 2.0).ceil() + c.outline.max(0.0).ceil() + if c.shadow { 28.0 } else { 2.0 } + bulge.ceil();
    let key = format!(
        "v11|{}|{}|{}|{:.3}|{}|{:?}|{:.1}x{:.1}|{:?}|{:.3}|{}|{}|{}|{:.1}|{}|{}|{}|{}|{}|{:.1}|{}|{}|{}|{:.1}|{}|{:?}|{}|{:?}",
        c.wb_icon, c.wb_card, if c.wb_card { card_time(c.start) } else { String::new() }, c.curve, c.hand, c.kind, c.w, c.h, c.shape, c.radius, c.fill, c.stroke, c.color, c.stroke_w, c.text, c.font, c.bold, c.italic, c.align, c.font_size, c.shadow, c.arrow_dir, c.arrow_head, c.outline, c.outline_color, c.text_colors, FONT_GEN.load(std::sync::atomic::Ordering::Relaxed), c.points
    );
    let path = cache_dir().join(format!("a{:016x}.png", hash_str(&key)));
    let rendered = Rendered { path: path.to_string_lossy().to_string(), pad };
    if path.exists() { return Some(rendered); }
    let (sw, sh) = ((c.w + 2.0 * pad).ceil().max(4.0) as i32, (c.h + 2.0 * pad).ceil().max(4.0) as i32);
    let surf = cairo::ImageSurface::create(cairo::Format::ARgb32, sw, sh).ok()?;
    {
        let cr = cairo::Context::new(&surf).ok()?;
        let fill = parse_color(&c.fill);
        let stroke = parse_color(&c.stroke);
        let col = parse_color(&c.color);
        match c.kind {
            Kind::Text if c.wb_card => {
                let a = parse_color(if c.stroke.is_empty() { "#00c853" } else { &c.stroke });
                draw_card(&cr, &c.text, pad, pad, c.w, c.font_size.max(6.0), &card_time(c.start), (a.0, a.1, a.2), true);
            }
            Kind::Shape if c.hand => {
                let ell = c.shape == Shape::Ellipse;
                if c.shadow {
                    if let Some(s) = shadow_surface(sw, sh, 6, 0.55, &|k| { k.translate(0.0, 5.0); hand_shape(k, ell, pad, pad, c.w, c.h, c.stroke_w.max(2.0)); }) {
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                }
                if fill.3 > 0.0 {
                    shape_path(&cr, c.shape, pad, pad, c.w, c.h, c.radius);
                    cr.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
                    let _ = cr.fill();
                }
                cr.set_source_rgba(stroke.0, stroke.1, stroke.2, stroke.3);
                hand_shape(&cr, ell, pad, pad, c.w, c.h, c.stroke_w.max(2.0));
            }
            Kind::Shape => {
                if c.shadow {
                    if let Some(s) = shadow_surface(sw, sh, 8, 0.55, &|k| { shape_path(k, c.shape, pad, pad + 6.0, c.w, c.h, c.radius); let _ = k.fill(); }) {
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                }
                shape_path(&cr, c.shape, pad, pad, c.w, c.h, c.radius);
                cr.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
                let _ = cr.fill_preserve();
                if c.stroke_w > 0.0 {
                    cr.set_line_width(c.stroke_w);
                    cr.set_source_rgba(stroke.0, stroke.1, stroke.2, stroke.3);
                    let _ = cr.stroke();
                } else {
                    cr.new_path();
                }
            }
            Kind::Stroke => {
                let path = |k: &cairo::Context, dy: f64| {
                    k.new_path();
                    for (i, p) in c.points.iter().enumerate() {
                        let (x, y) = (pad + p[0] * c.w, pad + dy + p[1] * c.h);
                        if i == 0 { k.move_to(x, y); } else { k.line_to(x, y); }
                    }
                    if c.points.len() == 1 { k.rel_line_to(0.1, 0.0); }
                    k.set_line_width(c.stroke_w.max(1.0));
                    k.set_line_cap(cairo::LineCap::Round);
                    k.set_line_join(cairo::LineJoin::Round);
                };
                if c.shadow {
                    if let Some(s) = shadow_surface(sw, sh, 6, 0.55, &|k| { path(k, 5.0); let _ = k.stroke(); }) {
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                }
                cr.set_source_rgba(stroke.0, stroke.1, stroke.2, stroke.3);
                path(&cr, 0.0);
                let _ = cr.stroke();
            }
            Kind::Arrow if c.wb_icon == "@verbindung" => {
                let (a, b) = arrow_points(c, pad);
                draw_connector(&cr, a, b, c.stroke_w.max(2.0));
            }
            Kind::Arrow => {
                if c.shadow {
                    if let Some(s) = shadow_surface(sw, sh, 6, 0.55, &|k| { k.translate(0.0, 5.0); draw_arrow(k, c, pad, false); }) {
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                }
                cr.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
                draw_arrow(&cr, c, pad, false);
            }
            _ => {
                // Text: optionales Feld im Hintergrund, dann der Text mittig
                if fill.3 > 0.0 {
                    if c.shadow {
                        if let Some(s) = shadow_surface(sw, sh, 8, 0.5, &|k| { shape_path(k, c.shape, pad, pad + 6.0, c.w, c.h, c.radius); let _ = k.fill(); }) {
                            let _ = cr.set_source_surface(&s, 0.0, 0.0);
                            let _ = cr.paint();
                        }
                    }
                    shape_path(&cr, c.shape, pad, pad, c.w, c.h, c.radius);
                    cr.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
                    let _ = cr.fill_preserve();
                    if c.stroke_w > 0.0 {
                        cr.set_line_width(c.stroke_w);
                        cr.set_source_rgba(stroke.0, stroke.1, stroke.2, stroke.3);
                        let _ = cr.stroke();
                    } else {
                        cr.new_path();
                    }
                }
                let layout = text_layout(&cr, c, true);
                let (_, lh) = layout.pixel_size();
                let ty = pad + ((c.h - lh as f64) / 2.0).max(0.0);
                if c.shadow && fill.3 <= 0.0 {
                    if let Some(s) = shadow_surface(sw, sh, 4, 0.8, &|k| {
                        let l = text_layout(k, c, false);
                        k.move_to(pad, ty + 4.0);
                        pangocairo::functions::show_layout(k, &l);
                    }) {
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                }
                if c.outline > 0.0 {
                    // Kontur: Umriss der Buchstaben in doppelter Breite, der Text liegt darüber
                    let oc = parse_color(&c.outline_color);
                    cr.move_to(pad, ty);
                    pangocairo::functions::layout_path(&cr, &layout);
                    cr.set_line_width(c.outline * 2.0);
                    cr.set_line_join(cairo::LineJoin::Round);
                    cr.set_source_rgba(oc.0, oc.1, oc.2, oc.3);
                    let _ = cr.stroke();
                }
                cr.set_source_rgba(col.0, col.1, col.2, col.3);
                cr.move_to(pad, ty);
                pangocairo::functions::show_layout(&cr, &layout);
            }
        }
    }
    let mut f = std::fs::File::create(&path).ok()?;
    surf.write_to_png(&mut f).ok()?;
    Some(rendered)
}

/// Schattenbild für einen Medien-Clip (Form des Clips, weich, leicht nach unten versetzt).
pub fn render_shadow(c: &Clip) -> Option<Rendered> {
    // Auflösung des Schattens begrenzen: er ist ohnehin weich
    let k = (480.0 / c.w.max(c.h).max(1.0)).min(1.0);
    let (w, h) = (c.w * k, c.h * k);
    let pad_px = 40.0 * k.max(0.25);
    let key = format!("s2|{:.0}x{:.0}|{:?}|{:.3}", w, h, c.shape, c.radius);
    let path = cache_dir().join(format!("s{:016x}.png", hash_str(&key)));
    let rendered = Rendered { path: path.to_string_lossy().to_string(), pad: pad_px / k };
    if path.exists() { return Some(rendered); }
    let (sw, sh) = ((w + 2.0 * pad_px).ceil() as i32, (h + 2.0 * pad_px).ceil() as i32);
    let blur = (pad_px / 3.5).round().max(2.0) as usize;
    let s = shadow_surface(sw, sh, blur, 0.6, &|cr| { shape_path(cr, c.shape, pad_px, pad_px + pad_px * 0.2, w, h, c.radius); let _ = cr.fill(); })?;
    let mut f = std::fs::File::create(&path).ok()?;
    s.write_to_png(&mut f).ok()?;
    Some(rendered)
}

// ---- Whiteboard-Abschnitt (Kind::Board)

thread_local! {
    /// Schlüssel -> (PNG, Rechteck in Tafelpixeln); None = Element zeichnet nichts
    static BOARD_ITEMS: std::cell::RefCell<std::collections::HashMap<u64, Option<(String, [f64; 4])>>> = Default::default();
}

/// Ein Whiteboard-Element auf eine Tafel der Größe `bw` × `bh` zeichnen (genau wie die Zeichenebene),
/// auf den sichtbaren Teil zuschneiden und als PNG ablegen. Liefert Pfad und Rechteck in Tafelpixeln.
pub fn board_item(st: &serde_json::Value, bw: f64, bh: f64) -> Option<(String, [f64; 4])> {
    let key = format!("b2|{st}|{bw:.0}x{bh:.0}|{}", FONT_GEN.load(std::sync::atomic::Ordering::Relaxed));
    let hk = hash_str(&key);
    if let Some(v) = BOARD_ITEMS.with(|m| m.borrow().get(&hk).cloned()) { return v; }
    let path = cache_dir().join(format!("b{hk:016x}.png"));
    let meta = cache_dir().join(format!("b{hk:016x}.txt"));
    let res = (|| {
        if path.exists() {
            if let Ok(s) = std::fs::read_to_string(&meta) {
                let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if v.len() == 4 { return Some((path.to_string_lossy().to_string(), [v[0], v[1], v[2], v[3]])); }
            }
        }
        // Text (vor allem viele Untertitel): nur den Bereich um den Text zeichnen statt der ganzen Fläche
        let (ox, oy, w, h) = match crate::whiteboard::text_bbox_px(st, bw, bh) {
            Some(b) => {
                let m = (bh * 0.02).max(8.0);
                let x0 = (b[0] - m).floor().max(0.0);
                let y0 = (b[1] - m).floor().max(0.0);
                let x1 = (b[0] + b[2] + m).ceil().min(bw.ceil());
                let y1 = (b[1] + b[3] + m).ceil().min(bh.ceil());
                (x0 as i32, y0 as i32, ((x1 - x0) as i32).max(1), ((y1 - y0) as i32).max(1))
            }
            None => (0, 0, bw.ceil().max(1.0) as i32, bh.ceil().max(1.0) as i32),
        };
        let mut surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
        {
            let cr = cairo::Context::new(&surf).ok()?;
            cr.translate(-ox as f64, -oy as f64);
            crate::whiteboard::draw_object(&cr, st, bw, bh);
        }
        surf.flush();
        let stride = surf.stride() as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1i32, -1i32);
        {
            let data = surf.data().ok()?;
            for y in 0..h {
                let row = &data[y as usize * stride..y as usize * stride + w as usize * 4];
                let first = row.chunks_exact(4).position(|p| p[3] != 0);
                if let Some(f) = first {
                    let last = row.chunks_exact(4).rposition(|p| p[3] != 0).unwrap_or(f);
                    x0 = x0.min(f as i32);
                    x1 = x1.max(last as i32);
                    y0 = y0.min(y);
                    y1 = y;
                }
            }
        }
        if x1 < 0 { return None; }
        let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
        let out = cairo::ImageSurface::create(cairo::Format::ARgb32, cw, ch).ok()?;
        {
            let cr = cairo::Context::new(&out).ok()?;
            cr.set_source_surface(&surf, -x0 as f64, -y0 as f64).ok()?;
            cr.set_operator(cairo::Operator::Source);
            cr.paint().ok()?;
        }
        let mut f = std::fs::File::create(&path).ok()?;
        out.write_to_png(&mut f).ok()?;
        let (x0, y0) = (x0 + ox, y0 + oy);
        let _ = std::fs::write(&meta, format!("{x0} {y0} {cw} {ch}"));
        Some((path.to_string_lossy().to_string(), [x0 as f64, y0 as f64, cw as f64, ch as f64]))
    })();
    BOARD_ITEMS.with(|m| m.borrow_mut().insert(hk, res.clone()));
    res
}

/// Zeit im Clip (wie sie `wsimage` sieht), ab der ein Element zu sehen ist
pub fn board_item_time(c: &Clip, it: &crate::model::BoardItem) -> f64 { (it.t - c.inpoint).max(0.0) }

/// Zeit im Clip, ab der ein Element wieder verschwindet (unendlich = bleibt bis zum Ende des Abschnitts)
pub fn board_item_until(c: &Clip, it: &crate::model::BoardItem) -> f64 { it.until.map(|u| u - c.inpoint).unwrap_or(f64::INFINITY) }

/// Ende eines Elements im Clip: wann es verschwindet, höchstens das Ende des Abschnitts
pub fn board_item_end(c: &Clip, it: &crate::model::BoardItem) -> f64 { board_item_until(c, it).min(c.duration) }

/// Zeilen der Elemente eines Abschnitts in der Zeitleiste: je Element (Index in `c.board`) die Zeile, dazu
/// die Zahl der Zeilen. Gleichzeitig sichtbare Elemente liegen untereinander, ein Element nimmt die oberste
/// Zeile, die zu seinem Beginn frei ist.
pub fn board_lanes(c: &Clip) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..c.board.len()).collect();
    order.sort_by(|&a, &b| board_item_time(c, &c.board[a]).total_cmp(&board_item_time(c, &c.board[b])).then(c.board[a].t.total_cmp(&c.board[b].t)));
    let mut lane_of = vec![0usize; c.board.len()];
    let mut ends: Vec<f64> = Vec::new();
    for i in order {
        let it = &c.board[i];
        let (a, b) = (board_item_time(c, it), board_item_end(c, it).max(board_item_time(c, it) + 1e-3));
        let k = match ends.iter().position(|e| *e <= a + 1e-6) { Some(k) => k, None => { ends.push(0.0); ends.len() - 1 } };
        ends[k] = b;
        lane_of[i] = k;
    }
    (lane_of, ends.len())
}

/// Ist das Element zur Zeit `t_local` (Sekunden ab Clipbeginn) zu sehen?
pub fn board_item_shown(c: &Clip, it: &crate::model::BoardItem, t_local: f64) -> bool {
    !it.off && board_item_time(c, it) <= t_local + 1e-4 && t_local + 1e-4 < board_item_until(c, it)
}

/// Weg des Zeigers: (Sekunden nach dem Erscheinen, x, y), der erste Punkt ist `pos`
fn board_path(st: &serde_json::Value) -> Option<Vec<(f64, f64, f64)>> {
    let pos = st.get("pos").and_then(|v| v.as_array())?;
    let (x0, y0) = (pos.first()?.as_f64()?, pos.get(1)?.as_f64()?);
    let mut out = vec![(0.0, x0, y0)];
    for q in st.get("path").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        let Some(a) = q.as_array() else { continue };
        if let (Some(t), Some(x), Some(y)) = (a.first().and_then(|v| v.as_f64()), a.get(1).and_then(|v| v.as_f64()), a.get(2).and_then(|v| v.as_f64())) {
            if t >= out.last().map(|l| l.0).unwrap_or(0.0) { out.push((t, x, y)); }
        }
    }
    Some(out)
}

/// Zustand eines Elements `dt` Sekunden nach seinem Erscheinen: Der Zeiger steht an der Stelle,
/// die er bis dahin erreicht hat. Andere Elemente bleiben, wie sie sind.
pub fn board_state_at(st: &serde_json::Value, dt: f64) -> serde_json::Value {
    if st.get("path").is_none() { return st.clone(); }
    let mut s = st.clone();
    if let Some(path) = board_path(st) {
        let p = path.iter().take_while(|q| q.0 <= dt + 1e-4).last().copied().unwrap_or(path[0]);
        if let Some(o) = s.as_object_mut() { o.insert("pos".into(), serde_json::json!([p.1, p.2])); }
    }
    if let Some(o) = s.as_object_mut() { o.remove("path"); }
    s
}

/// Bild und Rechteck (Pixel der Tafel) eines Zustands. Den Zeiger nur einmal zeichnen (in der Mitte)
/// und an seine Stelle schieben, sonst entstünde für jede Stelle seines Wegs ein eigenes Bild.
fn board_item_placed(st: &serde_json::Value, bw: f64, bh: f64) -> Option<(String, [f64; 4])> {
    if st.get("type").and_then(|t| t.as_str()) == Some("pointer") {
        let pos = st.get("pos").and_then(|v| v.as_array())?;
        let (x, y) = (pos.first()?.as_f64()?, pos.get(1)?.as_f64()?);
        let mut n = st.clone();
        if let Some(o) = n.as_object_mut() { o.remove("path"); o.insert("pos".into(), serde_json::json!([0.5, 0.5])); }
        let (p, r) = board_item(&n, bw, bh)?;
        return Some((p, [r[0] + (x - 0.5) * bw, r[1] + (y - 0.5) * bh, r[2], r[3]]));
    }
    board_item(st, bw, bh)
}

thread_local! {
    /// Whiteboard-Abschnitt, der gerade im Editor bearbeitet wird (0 = keiner)
    static BOARD_EDITING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
pub fn set_board_editing(id: Option<u64>) { BOARD_EDITING.with(|b| b.set(id.unwrap_or(0))); }
pub fn board_editing() -> Option<u64> { let v = BOARD_EDITING.with(|b| b.get()); (v != 0).then_some(v) }

/// Elemente, die zur Zeit `t_local` (Sekunden ab Clipbeginn) zu sehen sind, in Zeichenreihenfolge,
/// jeweils im Zustand dieses Augenblicks (der Zeiger an seiner Stelle)
pub fn board_visible(c: &Clip, t_local: f64) -> Vec<(String, serde_json::Value)> {
    let mut items: Vec<&crate::model::BoardItem> = c.board.iter().filter(|i| board_item_shown(c, i, t_local)).collect();
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    items.into_iter().map(|i| (i.id.clone(), board_state_at(&i.state, t_local + c.inpoint - i.t))).collect()
}

/// Beschreibung für `wsimage`: "board:" und je Bild "von,bis,anfang,ende,ein,aus,x,y,b,h,pfad" (Zeiten ab
/// Clipbeginn; von/bis = wann dieses Bild zu sehen ist, anfang/ende/ein/aus = Zeitraum des Elements und
/// Dauer des Ein- und Ausblendens; x..h als Anteil des Clip-Rechtecks), in Zeichenreihenfolge. Der Zeiger
/// bekommt ein Bild je Stelle seines Wegs.
pub fn board_desc(c: &Clip) -> String {
    let (bw, bh) = (c.w.max(1.0), c.h.max(1.0));
    let mut items: Vec<&crate::model::BoardItem> = c.board.iter().filter(|i| !i.off).collect();
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut parts: Vec<String> = Vec::new();
    for it in items {
        let (from, end) = (board_item_time(c, it), board_item_end(c, it));
        if end <= from + 1e-4 { continue; }
        let span = format!("{:.4},{:.4},{:.4},{:.4}", from, end, it.fade_in.max(0.0), it.fade_out.max(0.0));
        let path = if it.state.get("type").and_then(|t| t.as_str()) == Some("pointer") { board_path(&it.state) } else { None };
        match path {
            Some(path) => {
                // Stellen des Zeigers: jede gilt bis zur nächsten
                let base = it.t - c.inpoint;
                for (k, q) in path.iter().enumerate() {
                    let a = (base + q.0).max(from);
                    let b = path.get(k + 1).map(|n| base + n.0).unwrap_or(end).min(end);
                    if b <= a + 1e-4 { continue; }
                    let mut st = it.state.clone();
                    if let Some(o) = st.as_object_mut() { o.insert("pos".into(), serde_json::json!([q.1, q.2])); }
                    let Some((p, r)) = board_item_placed(&st, bw, bh) else { continue };
                    parts.push(format!("{:.4},{:.4},{},{:.6},{:.6},{:.6},{:.6},{}", a, b, span, r[0] / bw, r[1] / bh, r[2] / bw, r[3] / bh, p));
                }
            }
            None => {
                let Some((p, r)) = board_item_placed(&it.state, bw, bh) else { continue };
                parts.push(format!("{:.4},{:.4},{},{:.6},{:.6},{:.6},{:.6},{}", from, end, span, r[0] / bw, r[1] / bh, r[2] / bw, r[3] / bh, p));
            }
        }
    }
    format!("board:{}", parts.join(";"))
}

/// Rechteck eines Elements zur Zeit `t_local` (Sekunden ab Clipbeginn; der Zeiger an seiner Stelle)
pub fn board_item_rect_at(c: &Clip, it: &crate::model::BoardItem, t_local: f64) -> Option<(f64, f64, f64, f64)> {
    let (_, r) = board_item_placed(&board_state_at(&it.state, t_local + c.inpoint - it.t), c.w.max(1.0), c.h.max(1.0))?;
    Some((c.x + r[0], c.y + r[1], r[2], r[3]))
}

/// Oberstes sichtbares Element eines Whiteboard-Clips unter dem Punkt (Projektpixel) zur Zeit `t` (Zeitleiste)
pub fn board_item_at(c: &Clip, t: f64, x: f64, y: f64) -> Option<String> {
    let local = t - c.start;
    let mut items: Vec<&crate::model::BoardItem> = c.board.iter().filter(|i| board_item_shown(c, i, local)).collect();
    items.sort_by(|a, b| a.t.total_cmp(&b.t));
    for it in items.iter().rev() {
        let Some(r) = board_item_rect_at(c, it, local) else { continue };
        let m = 6.0;
        if x >= r.0 - m && x <= r.0 + r.2 + m && y >= r.1 - m && y <= r.1 + r.3 + m { return Some(it.id.clone()); }
    }
    None
}

/// Kurzer Name eines Elements für Listen („Pfeil“, „Text: Hallo“, „Projektkarte: Ideen“ …)
pub fn board_item_label(st: &serde_json::Value) -> String {
    let s = |k: &str| st.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let first = |t: &str| t.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("").chars().take(40).collect::<String>();
    match s("type").as_str() {
        "arrow" => "Pfeil".into(),
        "line" => "Linie".into(),
        "rect" => "Rahmen".into(),
        "ellipse" | "circle" => "Kreis".into(),
        "pen" => if parse_color(&s("color")).3 < 0.95 { "Neonstift".into() } else { "Stift".into() },
        "marker" => format!("Nummer {}", s("label")).trim().to_string(),
        "icon" => format!("Symbol: {}", crate::sop::label(&s("icon")).unwrap_or("?")),
        // Untertitel: nur der Text, damit man in der Zeitleiste mitlesen kann
        "text" if st.get("sub").and_then(|v| v.as_bool()).unwrap_or(false) => { let t = first(&s("text")); if t.is_empty() { "Untertitel".into() } else { t } }
        "text" => { let t = first(&s("text")); if t.is_empty() { "Text".into() } else { format!("Text: {t}") } }
        "card" => { let t = crate::annot::card_parse(&s("text")).title; if t.is_empty() { "Projektkarte".into() } else { format!("Projektkarte: {t}") } }
        "blur" => "Weichzeichner".into(),
        "pointer" => "Zeiger".into(),
        other => other.to_string(),
    }
}
