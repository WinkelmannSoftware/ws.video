//! Schritt-Anleitung ohne KI: Aus den Klicks und den Nummern des Whiteboards entsteht eine bebilderte Anleitung
//! in Markdown. Jeder Schritt bekommt ein Standbild aus dem Bildschirmvideo mit Klickstelle und den Markierungen,
//! die in dem Moment zu sehen waren, dazu Zeitpunkt, Fenster und Hinweise (SOP-Symbole, Texte).
//!
//! Vorhandene Anleitungen werden nie überschrieben: Eine neue Fassung landet in `anleitung-2/`, `anleitung-3/` …
use crate::cursordata::CursorData;
use crate::recorder::session::RecResult;
use crate::wsrec::{read_jsonl, spans, TimeMap};
use gtk::cairo;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// Zeit im Video (Sekunden)
    pub t: f64,
    /// Klick: Taste (0 links, 1 rechts, 2 Mitte), Position in Layout-Koordinaten, Doppelklick
    pub click: Option<(u8, f64, f64, bool)>,
    pub window: String,
    /// Nummer aus dem Whiteboard
    pub label: String,
}

/// Schritte aus Klicks und Nummern bilden. `markers` = (Zeit, Beschriftung) der Nummern.
pub fn steps(cursor: Option<&CursorData>, markers: &[(f64, String)]) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    if let Some(cd) = cursor {
        for c in &cd.clicks {
            let (t, b, x, y) = (c[0], c[1] as u8, c[2], c[3]);
            // Doppelklick: zweiter Klick derselben Taste kurz danach an fast derselben Stelle
            if let Some(last) = out.last_mut() {
                if let Some((lb, lx, ly, _)) = last.click {
                    if lb == b && t - last.t < 0.45 && (x - lx).abs() + (y - ly).abs() < 12.0 { last.click = Some((lb, lx, ly, true)); continue; }
                }
            }
            let window = cd.windows.iter().filter(|w| w.0 <= t + 0.05).last().map(|w| w.1.clone()).unwrap_or_default();
            out.push(Step { t, click: Some((b, x, y, false)), window, label: String::new() });
        }
    }
    for (t, label) in markers {
        // Nummer kurz vor oder nach einem Klick gehört zu diesem Schritt
        if let Some(s) = out.iter_mut().filter(|s| s.click.is_some() && s.label.is_empty() && (s.t - t).abs() <= 1.5).min_by(|a, b| (a.t - t).abs().partial_cmp(&(b.t - t).abs()).unwrap()) {
            s.label = label.clone();
            continue;
        }
        out.push(Step { t: *t, click: None, window: String::new(), label: label.clone() });
    }
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
    out
}

fn fmt_t(t: f64) -> String { let s = t.max(0.0).round() as u64; format!("{}:{:02}", s / 60, s % 60) }

fn button_name(b: u8, double: bool) -> &'static str {
    match (b, double) { (1, _) => "Rechtsklick", (2, _) => "Klick mit der mittleren Taste", (_, true) => "Doppelklick", _ => "Klick" }
}

/// Ordner für eine neue Fassung (nie überschreiben)
fn next_dir(base: &Path) -> PathBuf {
    let first = base.join("anleitung");
    if !first.exists() { return first; }
    let mut n = 2;
    loop {
        let d = base.join(format!("anleitung-{n}"));
        if !d.exists() { return d; }
        n += 1;
    }
}

/// Anleitung erzeugen. `wb` = Whiteboard-Zeilen (Zeit in ms der Aufnahme), `tm` rechnet in Videozeit um.
pub fn create_from(base: &Path, title: &str, screen: &str, cursor: Option<&CursorData>, wb: &[Value], tm: &TimeMap, note: &str, speech: Option<&[crate::sprache::Word]>, into: Option<&Path>) -> anyhow::Result<PathBuf> {
    let end_ms = f64::MAX / 4.0;
    let (sp, _) = spans(wb, "", end_ms);
    // Zustände in Videozeit
    let spans_v: Vec<(f64, f64, Value)> = sp.iter().map(|s| (tm.to_video(s.from), if s.to >= end_ms { f64::MAX } else { tm.to_video(s.to) }, s.state.clone())).collect();
    let markers: Vec<(f64, String)> = wb.iter().filter(|l| l.get("op").and_then(|o| o.as_str()) == Some("add") && l.get("type").and_then(|t| t.as_str()) == Some("marker"))
        .map(|l| (tm.to_video(l.get("t").and_then(|t| t.as_f64()).unwrap_or(0.0)), l.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string())).collect();
    let list = steps(cursor, &markers);
    if list.is_empty() { anyhow::bail!("Keine Klicks und keine Nummern in der Aufnahme: Für eine Schritt-Anleitung gibt es nichts zu zeigen."); }
    // `into`: eine eigene Fassung mit Text neu schreiben (nach Korrekturen), sonst immer eine neue Fassung
    let dir = match into {
        Some(d) if d.starts_with(base) && d.join("anleitung.md").exists() => { let _ = std::fs::remove_dir_all(d.join("bilder")); d.to_path_buf() }
        _ => next_dir(base),
    };
    let img_dir = dir.join("bilder");
    std::fs::create_dir_all(&img_dir)?;
    let mut md = format!("# Schritt-Anleitung: {title}\n\n_Automatisch aus der Aufnahme erstellt ({}){}. Texte bitte prüfen und ergänzen._\n\n", crate::wsrec::now_iso().replace('T', " ").trim_end_matches('Z'), note);
    // Gesprochenes je Schritt: was seit dem vorigen Schritt gesagt wurde, bis kurz nach diesem (man sagt meist,
    // was man gleich anklickt). Was nach dem letzten Schritt kommt, steht am Ende.
    const AFTER: f64 = 1.0;
    // ganze Sätze, jeder bei dem Schritt, in dessen Zeit er beginnt
    let sentences = speech.map(crate::sprache::sentences).unwrap_or_default();
    let said_between = |from: f64, to: f64| -> String {
        sentences.iter().filter(|s| s.0 >= from && s.0 < to).map(|s| s.1.as_str()).collect::<Vec<_>>().join(" ")
    };
    let said = |i: usize| -> String {
        let from = if i == 0 { f64::NEG_INFINITY } else { list[i - 1].t + AFTER };
        said_between(from, list[i].t + AFTER)
    };
    for (i, s) in list.iter().enumerate() {
        let n = i + 1;
        // Bild: beim Klick kurz davor (das, worauf geklickt wird), bei einer Nummer kurz danach (die Nummer ist schon da)
        let at = if s.click.is_some() { (s.t - 0.05).max(0.0) } else { s.t + 0.3 };
        let active: Vec<&Value> = spans_v.iter().filter(|(a, b, _)| *a <= at + 0.35 && *b > at).map(|x| &x.2).collect();
        let img = img_dir.join(format!("schritt-{n:02}.png"));
        let drawn = render_step(screen, at, cursor, s, &active, &img).is_ok();
        md.push_str(&format!("## Schritt {n}{}\n\n", if s.label.is_empty() { String::new() } else { format!(" (Markierung {})", s.label) }));
        if drawn { md.push_str(&format!("![Schritt {n}](bilder/schritt-{n:02}.png)\n\n")); }
        let mut line = match s.click { Some((b, _, _, dbl)) => format!("**{}**", button_name(b, dbl)), None => "**Hinweis**".to_string() };
        if !s.window.is_empty() { line.push_str(&format!(" in „{}“", s.window)); }
        line.push_str(&format!(" bei {}.", fmt_t(s.t)));
        md.push_str(&line);
        md.push_str("\n\n");
        let text = said(i);
        if !text.is_empty() { md.push_str(&format!("{text}\n\n")); }
        let mut hints: Vec<String> = Vec::new();
        for st in &active {
            match st.get("type").and_then(|t| t.as_str()) {
                Some("icon") => if let Some(l) = st.get("icon").and_then(|i| i.as_str()).and_then(crate::sop::label) { if !l.starts_with("Schritt") { hints.push(l.to_string()); } },
                Some("text") => if let Some(t) = st.get("text").and_then(|t| t.as_str()) { if !t.trim().is_empty() { hints.push(format!("„{}“", t.trim())); } },
                _ => {}
            }
        }
        hints.dedup();
        if !hints.is_empty() { md.push_str(&format!("Hinweise: {}\n\n", hints.join(" · "))); }
    }
    if let Some(last) = list.last() {
        let rest = said_between(last.t + AFTER, f64::INFINITY);
        if !rest.is_empty() { md.push_str(&format!("## Zum Schluss\n\n{rest}\n\n")); }
    }
    let f = dir.join("anleitung.md");
    std::fs::write(&f, md)?;
    Ok(f)
}

/// Standbild mit Klick-Ring und Markierungen schreiben
fn render_step(screen: &str, at: f64, cursor: Option<&CursorData>, s: &Step, active: &[&Value], out: &Path) -> anyhow::Result<()> {
    let f = crate::engine::frame_at(screen, at, 0).ok_or_else(|| anyhow::anyhow!("kein Bild"))?;
    // höchstens 1600 Pixel breit
    let src = crate::ui::frame_surface(&f).ok_or_else(|| anyhow::anyhow!("Bild nicht lesbar"))?;
    let k = (1600.0 / f.w as f64).min(1.0);
    let (w, h) = ((f.w as f64 * k).round() as i32, (f.h as f64 * k).round() as i32);
    let surf = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h)?;
    {
        let cr = cairo::Context::new(&surf)?;
        cr.scale(k, k);
        cr.set_source_surface(&src, 0.0, 0.0)?;
        cr.paint()?;
        let (fw, fh) = (f.w as f64, f.h as f64);
        for st in active { crate::whiteboard::draw_object(&cr, st, fw, fh); }
        if let (Some((_, x, y, _)), Some(cd)) = (s.click, cursor) {
            if let Some(m) = cd.pick_monitor(-1, f.w as u32, f.h as u32) {
                let (px, py) = ((x - m.x) / m.w.max(1.0) * fw, (y - m.y) / m.h.max(1.0) * fh);
                let r = fh * 0.028;
                cr.set_source_rgba(1.0, 0.54, 0.24, 0.95);
                cr.set_line_width((fh * 0.005).max(3.0));
                cr.arc(px, py, r, 0.0, 2.0 * std::f64::consts::PI);
                cr.stroke()?;
                cr.set_source_rgba(1.0, 0.54, 0.24, 0.35);
                cr.arc(px, py, r * 0.55, 0.0, 2.0 * std::f64::consts::PI);
                cr.fill()?;
            }
        }
    }
    let mut file = std::fs::File::create(out)?;
    surf.write_to_png(&mut file)?;
    Ok(())
}

/// Nach einer eigenen Aufnahme von WS.Video
pub fn create(r: &RecResult) -> anyhow::Result<PathBuf> {
    let screen = r.screen.as_ref().ok_or_else(|| anyhow::anyhow!("keine Bildschirmaufnahme"))?;
    let cursor = r.cursor.as_ref().and_then(|c| CursorData::load(c));
    let wb = read_jsonl(&r.dir.join("whiteboard.v1.jsonl")).unwrap_or_default();
    let title = r.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Aufnahme".into());
    create_from(&r.dir, &title, &screen.path, cursor.as_ref(), &wb, &TimeMap::default(), "", None, None)
}

/// Neue Fassung nach einer neuen Whiteboard-Version (Paket mit vorhandener Anleitung)
pub fn new_version(p: &crate::model::Project, wb_file: &Path, version: u32) -> anyhow::Result<Option<PathBuf>> {
    let Some(link) = &p.wsrec else { return Ok(None) };
    let base = PathBuf::from(&link.package);
    if !base.join("anleitung").exists() { return Ok(None); }
    let wb = read_jsonl(wb_file)?;
    let cursor = p.clips.iter().find(|c| c.path == link.screen).and_then(|c| c.cursor.as_ref()).and_then(|k| CursorData::load(&k.data));
    let title = base.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    create_from(&base, &title, &link.screen, cursor.as_ref(), &wb, &link.time, &format!(", Whiteboard-Version {version}"), None, None).map(Some)
}

pub const SPEECH_NOTE: &str = ", mit gesprochenem Text";

/// Die zuletzt angelegte Fassung mit gesprochenem Text im Aufnahmeordner (zum Auffrischen nach Korrekturen)
pub fn speech_version(dir: &Path) -> Option<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
        .filter(|d| d.file_name().map(|n| n.to_string_lossy().starts_with("anleitung")).unwrap_or(false))
        .filter(|d| std::fs::read_to_string(d.join("anleitung.md")).map(|t| t.lines().take(4).any(|l| l.contains(SPEECH_NOTE))).unwrap_or(false))
        .filter_map(|d| Some((std::fs::metadata(d.join("anleitung.md")).ok()?.modified().ok()?, d))).collect();
    v.sort();
    v.pop().map(|x| x.1)
}

/// Neue Fassung der Anleitung einer eigenen Aufnahme, jetzt mit dem gesprochenen Text unter jedem Bild.
/// `dir` = Aufnahmeordner (mit `bildschirm.mkv` und schon vorhandener Anleitung), `words` in Zeit der Aufnahme
/// (Mikrofon und Bildschirm beginnen gleichzeitig). None, wenn es dort keine Anleitung gibt.
pub fn with_speech(dir: &Path, words: &[crate::sprache::Word], into: Option<&Path>) -> anyhow::Result<Option<PathBuf>> {
    let screen = dir.join("bildschirm.mkv");
    if !dir.join("anleitung").exists() || !screen.exists() || words.is_empty() { return Ok(None); }
    let cursor = CursorData::load(&dir.join("mauszeiger.json").to_string_lossy());
    let wb = read_jsonl(&dir.join("whiteboard.v1.jsonl")).unwrap_or_default();
    let title = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Aufnahme".into());
    create_from(dir, &title, &screen.to_string_lossy(), cursor.as_ref(), &wb, &TimeMap::default(), SPEECH_NOTE, Some(words), into).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schritte_aus_klicks_und_nummern() {
        let cd = CursorData {
            clicks: vec![[1.0, 0.0, 100.0, 100.0], [1.2, 0.0, 102.0, 101.0], [5.0, 1.0, 500.0, 300.0]],
            windows: vec![(1.0, "Firefox – Einstellungen".into()), (5.0, "Dateien".into())],
            ..Default::default()
        };
        let st = steps(Some(&cd), &[(1.6, "1".into()), (9.0, "2".into())]);
        assert_eq!(st.len(), 3);
        assert_eq!(st[0].click, Some((0, 100.0, 100.0, true)));
        assert_eq!(st[0].label, "1");
        assert_eq!(st[0].window, "Firefox – Einstellungen");
        assert_eq!(st[1].click.map(|c| c.0), Some(1));
        assert_eq!(st[2].click, None);
        assert_eq!(st[2].label, "2");
    }
}
