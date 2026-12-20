//! Text und Vorschläge für YouTube: gesprochener Text als Markdown, Titel, Beschreibungen und Fragen
//! für Vorschaubilder von der lokalen KI (Ollama) oder als fertige Anfrage für Claude/ChatGPT,
//! dazu Vorschaubilder (1280×720) aus einem Bild des Videos mit Neon-Rahmen.
use crate::model::{Kind, Project};
use crate::sprache;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const OLLAMA: &str = "http://127.0.0.1:11434";
/// bevorzugte Modelle (gutes Deutsch), in dieser Reihenfolge
const PREFER: &[&str] = &["gemma3", "qwen3", "qwen2.5", "llama3.1", "llama3.2", "mistral"];
pub const MODEL_HINT: &str = "gemma3:12b";

/// Neongrün und Neonblau aus den Designs von WS.Video
pub const GREEN: (f64, f64, f64) = (0.0, 0.902, 0.463);
pub const BLUE: (f64, f64, f64) = (0.0, 0.722, 1.0);

/// Name des Projekts (Ordnername) für Dateinamen und Überschriften
pub fn project_name(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Video".into())
}

pub fn text_dir(dir: &Path) -> PathBuf { dir.join("text") }

pub fn stamp(t: f64) -> String {
    let s = t.max(0.0).floor() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

fn sentence_end(s: &str) -> bool { s.trim_end().ends_with(['.', '!', '?', ':']) }

/// Absätze aus den Untertiteln: neuer Absatz nach einer Pause von 1,5 s am Satzende
/// oder wenn ein Absatz lang wird. Liefert (Beginn, Text).
pub fn paragraphs(lines: &[(f64, f64, String)]) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    let mut prev_end = f64::NEG_INFINITY;
    for (a, b, text) in lines {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let new = match out.last() {
            None => true,
            Some((_, p)) => sentence_end(p) && (a - prev_end > 1.5 || p.len() > 600),
        };
        if new { out.push((*a, text)); } else if let Some((_, p)) = out.last_mut() { p.push(' '); p.push_str(&text); }
        prev_end = *b;
    }
    out
}

/// Der ganze gesprochene Text als Markdown, mit Zeitmarke je Absatz
pub fn transcript_md(p: &Project, dir: &Path) -> Option<String> {
    let lines = sprache::subtitle_lines(p);
    if lines.is_empty() { return None; }
    let paras = paragraphs(&lines);
    let words: usize = paras.iter().map(|(_, t)| t.split_whitespace().count()).sum();
    let end = lines.last().map(|l| l.1).unwrap_or(0.0);
    let mut s = format!("# {}: gesprochener Text\n\n", project_name(dir));
    s.push_str(&format!("{} Wörter, Länge {}. Erstellt mit WS.Video aus den Untertiteln (mit deinen Korrekturen).\n\n", words, stamp(end)));
    for (t, text) in &paras { s.push_str(&format!("**[{}]** {}\n\n", stamp(*t), text)); }
    Some(s)
}

pub fn write_transcript(p: &Project, dir: &Path) -> Result<PathBuf, String> {
    let md = transcript_md(p, dir).ok_or("Noch keine Untertitel. Zuerst „Text erkennen“.")?;
    let td = text_dir(dir);
    std::fs::create_dir_all(&td).map_err(|e| e.to_string())?;
    let path = td.join(format!("{}-text.md", project_name(dir)));
    std::fs::write(&path, md).map_err(|e| e.to_string())?;
    Ok(path)
}

// ---------- Suchbegriffe ----------

const STOP: &[&str] = &[
    "aber", "alle", "allem", "allen", "aller", "alles", "also", "andere", "anderen", "auch", "auf", "bitte", "dabei", "dafür", "damit",
    "dann", "darauf", "darin", "darum", "dass", "dein", "deine", "denn", "diese", "diesem", "diesen", "dieser", "dieses", "doch", "dort",
    "eben", "eigentlich", "einem", "einen", "einer", "eines", "einfach", "einmal", "etwas", "euch", "eure", "gerade", "gibt", "gleich",
    "habe", "haben", "hallo", "hast", "hier", "heute", "ihnen", "ihre", "immer", "jetzt", "kann", "kannst", "keine", "können", "machen",
    "mache", "macht", "mehr", "meine", "meinem", "meinen", "mich", "mit", "muss", "musst", "nach", "natürlich", "nicht", "noch", "nämlich",
    "oder", "ohne", "schon", "sehr", "sein", "seine", "sich", "sind", "sowie", "über", "unter", "unsere", "viel", "vielleicht", "von",
    "weil", "wenn", "werden", "wieder", "will", "willkommen", "wird", "wirklich", "wollen", "würde", "zeige", "zeigen", "zwar", "zwischen",
    "video", "videos", "danach", "genau", "okay", "beispiel", "beispielsweise", "erstmal", "sozusagen", "quasi", "irgendwie", "dieses",
];

fn clean_word(w: &str) -> String { w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '-').trim_end_matches('.').to_string() }

/// Stichwörter für die Suche: Begriffe aus dem Wörterbuch, die vorkommen, und die häufigsten Hauptwörter
pub fn keywords(text: &str, dict: &[String], max: usize) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut out: Vec<String> = dict.iter().filter(|d| d.len() > 2 && lower.contains(&d.to_lowercase())).cloned().collect();
    let mut count: Vec<(String, usize, usize)> = Vec::new();
    for (i, raw) in text.split_whitespace().enumerate() {
        let w = clean_word(raw);
        if w.chars().count() < 5 || !w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) { continue; }
        if STOP.contains(&w.to_lowercase().as_str()) { continue; }
        if let Some(e) = count.iter_mut().find(|e| e.0.eq_ignore_ascii_case(&w)) { e.1 += 1; } else { count.push((w, 1, i)); }
    }
    count.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    for (w, _, _) in count {
        if out.len() >= max { break; }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&w)) { out.push(w); }
    }
    out.truncate(max);
    out
}

fn url_enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Was Leute bei YouTube zu einem Stichwort wirklich eintippen (YouTube-Suchvorschläge)
pub fn youtube_suggestions(term: &str) -> Result<Vec<String>, String> {
    let url = format!("https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&hl=de&gl=DE&q={}", url_enc(term));
    let out = std::process::Command::new("curl").args(["-sS", "-m", "15", "--fail", &url]).output().map_err(|e| format!("curl fehlt: {e}"))?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()); }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    Ok(v.get(1).and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default())
}

pub fn search_terms(seeds: &[String]) -> Vec<(String, Vec<String>)> {
    seeds.iter().filter_map(|s| youtube_suggestions(s).ok().map(|v| (s.clone(), v.into_iter().take(8).collect()))).filter(|(_, v): &(String, Vec<String>)| !v.is_empty()).collect()
}

// ---------- Anfrage an die KI ----------

pub fn prompt(name: &str, paras: &[(f64, String)], dict: &[String], search: &[(String, Vec<String>)]) -> String {
    let mut text = String::new();
    for (t, p) in paras {
        if text.len() > 14000 { text.push_str("[… gekürzt]\n"); break; }
        text.push_str(&format!("[{}] {}\n", stamp(*t), p));
    }
    let mut s = String::from("Du bist Experte für YouTube-Titel, -Beschreibungen und -Vorschaubilder. Schreibe auf Deutsch.\n\n");
    s.push_str(&format!("Video: „{name}“. Unten steht der gesprochene Text mit Zeitmarken.\n\n"));
    s.push_str("Aufgabe:\n");
    s.push_str("1. Drei Titel, jeder höchstens 70 Zeichen, das wichtigste Suchwort weit vorne. Drei verschiedene Ansätze: (a) Nutzen/Ergebnis, (b) Neugier/Frage, (c) Problem und Lösung. Ehrlich, nichts versprechen, was das Video nicht zeigt.\n");
    s.push_str("2. Drei Beschreibungen (je 600 bis 1200 Zeichen). Die ersten zwei Sätze müssen neugierig machen und das Suchwort enthalten (nur sie sind vor „mehr“ sichtbar). Danach eine kurze Zusammenfassung, dann Kapitel im YouTube-Format (eine Zeile je Kapitel: „00:00 Name“, erstes Kapitel 00:00, mindestens drei, jedes mindestens 10 Sekunden lang, Zeiten aus dem Text), am Ende 3 bis 5 Hashtags.\n");
    s.push_str("3. Drei Fragen für Vorschaubilder, je höchstens 6 Wörter, groß lesbar, machen neugierig. Dazu je die Zeitmarke (Sekunden) einer Stelle im Video, deren Bild gut dazu passt.\n");
    s.push_str("4. Fünf bis zehn Suchbegriffe (Tags), nach denen Leute wirklich suchen würden.\n\n");
    if !dict.is_empty() { s.push_str(&format!("Eigennamen genau so schreiben: {}.\n\n", dict.join(", "))); }
    if !search.is_empty() {
        s.push_str("So suchen Leute auf YouTube wirklich (YouTube-Suchvorschläge), nutze passende davon:\n");
        for (k, v) in search { s.push_str(&format!("- {k}: {}\n", v.join(" · "))); }
        s.push('\n');
    }
    s.push_str("Antworte nur mit JSON in dieser Form:\n{\"titel\": [\"…\", \"…\", \"…\"], \"beschreibungen\": [\"…\", \"…\", \"…\"], \"vorschaubilder\": [{\"frage\": \"…\", \"sekunde\": 12}, …], \"suchbegriffe\": [\"…\"]}\n\n");
    s.push_str("Gesprochener Text:\n");
    s.push_str(&text);
    s
}

#[derive(Deserialize, Default, Debug, Clone)]
pub struct Thumb {
    #[serde(default, alias = "text", alias = "titel")]
    pub frage: String,
    #[serde(default, alias = "zeit", alias = "sekunden")]
    pub sekunde: f64,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub struct Suggestions {
    #[serde(default, alias = "titles")]
    pub titel: Vec<String>,
    #[serde(default, alias = "descriptions", alias = "beschreibung")]
    pub beschreibungen: Vec<String>,
    #[serde(default)]
    pub vorschaubilder: Vec<Thumb>,
    #[serde(default, alias = "tags")]
    pub suchbegriffe: Vec<String>,
}

/// Antwort der KI lesen: das erste JSON-Objekt im Text (manche Modelle schreiben etwas davor)
pub fn parse(answer: &str) -> Option<Suggestions> {
    let a = answer.find('{')?;
    let b = answer.rfind('}')?;
    if b <= a { return None; }
    let s: Suggestions = serde_json::from_str(&answer[a..=b]).ok()?;
    if s.titel.is_empty() && s.beschreibungen.is_empty() { return None; }
    Some(s)
}

pub fn suggestions_md(name: &str, s: &Suggestions, model: &str, search: &[(String, Vec<String>)]) -> String {
    let mut m = format!("# {name}: Vorschläge für YouTube\n\nVon {model}. Nur Vorschläge: übernimm, was passt, und ändere frei.\n\n");
    m.push_str("## Titel\n\nYouTube Studio › Video › „Testen und vergleichen“ testet bis zu drei Titel (und/oder Vorschaubilder) gegeneinander und wertet nach Wiedergabezeit aus.\n\n");
    for (i, t) in s.titel.iter().enumerate() { m.push_str(&format!("{}. {}  ({} Zeichen)\n", i + 1, t.trim(), t.trim().chars().count())); }
    m.push_str("\n## Beschreibungen\n\nBeschreibungen kann YouTube nicht automatisch testen. Nimm eine und wechsle nach ein, zwei Wochen, dann zeigt YouTube Studio den Unterschied.\n\n");
    for (i, d) in s.beschreibungen.iter().enumerate() { m.push_str(&format!("### Beschreibung {}\n\n```\n{}\n```\n\n", i + 1, d.trim())); }
    if !s.vorschaubilder.is_empty() {
        m.push_str("## Vorschaubilder\n\nDie Bilder liegen daneben als `vorschaubild-1.png` usw. (grün und blau).\n\n");
        for (i, v) in s.vorschaubilder.iter().enumerate() { m.push_str(&format!("{}. „{}“ (Bild bei {})\n", i + 1, v.frage.trim(), stamp(v.sekunde))); }
        m.push('\n');
    }
    if !s.suchbegriffe.is_empty() { m.push_str(&format!("## Suchbegriffe (Tags)\n\n{}\n\n", s.suchbegriffe.join(", "))); }
    if !search.is_empty() {
        m.push_str("## So suchen Leute auf YouTube\n\nAus den YouTube-Suchvorschlägen zu den Stichwörtern des Videos:\n\n");
        for (k, v) in search { m.push_str(&format!("- **{k}:** {}\n", v.join(" · "))); }
        m.push('\n');
    }
    m
}

// ---------- Ollama ----------

/// Installierte Modelle der lokalen KI (leer = Ollama läuft nicht oder hat keine)
pub fn ollama_models() -> Result<Vec<String>, String> {
    let out = std::process::Command::new("curl").args(["-sS", "-m", "4", "--fail", &format!("{OLLAMA}/api/tags")]).output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err("Ollama läuft nicht".into()); }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    Ok(v["models"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str().map(|s| s.to_string())).collect()).unwrap_or_default())
}

/// Modell wählen: das eingestellte, sonst das erste aus der Vorzugsliste, sonst irgendeins (keine Einbettungsmodelle)
pub fn pick_model(models: &[String], wanted: &str) -> Option<String> {
    if !wanted.is_empty() && models.iter().any(|m| m == wanted) { return Some(wanted.to_string()); }
    let usable: Vec<&String> = models.iter().filter(|m| !m.contains("embed")).collect();
    for p in PREFER { if let Some(m) = usable.iter().find(|m| m.starts_with(p)) { return Some((*m).clone()); } }
    usable.first().map(|m| (*m).clone())
}

pub fn ollama_generate(model: &str, prompt: &str) -> Result<String, String> {
    let body = serde_json::json!({ "model": model, "prompt": prompt, "stream": false, "format": "json",
        "options": { "temperature": 0.7, "num_ctx": 16384, "num_predict": 6000 } });
    let tmp = std::env::temp_dir().join(format!("ws-video-ki-{}.json", std::process::id()));
    std::fs::write(&tmp, body.to_string()).map_err(|e| e.to_string())?;
    let out = std::process::Command::new("curl")
        .args(["-sS", "-m", "1800", "--fail-with-body", "-H", "Content-Type: application/json", "-d", &format!("@{}", tmp.display()), &format!("{OLLAMA}/api/generate")])
        .output().map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&tmp);
    let out = out?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| String::from_utf8_lossy(&out.stderr).trim().to_string())?;
    if let Some(e) = v["error"].as_str() { return Err(e.to_string()); }
    v["response"].as_str().map(|s| s.to_string()).ok_or_else(|| "Keine Antwort von Ollama".into())
}

// ---------- Vorschaubilder ----------

/// Videobild an einer Stelle der Zeitleiste: das oberste sichtbare Video dort (Quelle und Zeit darin)
pub fn video_at(p: &Project, t: f64) -> Option<(String, f64)> {
    let order: Vec<u64> = p.tracks.iter().map(|t| t.id).collect();
    let mut best: Option<(usize, String, f64)> = None;
    for c in p.clips.iter().filter(|c| c.kind == Kind::Video && c.has_video) {
        if t < c.start || t >= c.start + c.duration { continue; }
        if p.track(c.track).map(|t| t.hidden).unwrap_or(false) { continue; }
        let layer = order.iter().position(|&id| id == c.track).unwrap_or(0);
        if best.as_ref().map(|b| layer > b.0).unwrap_or(true) { best = Some((layer, c.path.clone(), c.inpoint + (t - c.start))); }
    }
    best.map(|(_, p, s)| (p, s)).or_else(|| {
        // nichts genau dort: das erste Video im Projekt
        p.clips.iter().find(|c| c.kind == Kind::Video && c.has_video).map(|c| (c.path.clone(), c.inpoint + c.duration.min(2.0)))
    })
}

fn frame_surface(path: &str, at: f64) -> Option<cairo::ImageSurface> {
    let f = crate::engine::frame_at(path, at, 720)?;
    cairo::ImageSurface::create_for_data(f.data, cairo::Format::Rgb24, f.w, f.h, f.stride).ok()
}

/// Ein Vorschaubild 1280×720: Videobild, Abdunklung, Frage groß, Neon-Rahmen, Schriftzug unten rechts
pub fn render_thumb(frame: Option<&cairo::ImageSurface>, question: &str, color: (f64, f64, f64), out: &Path) -> Result<(), String> {
    let (w, h) = (1280.0, 720.0);
    let surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&surf).map_err(|e| e.to_string())?;
        cr.set_source_rgb(0.016, 0.075, 0.094);
        let _ = cr.paint();
        if let Some(fr) = frame {
            let (fw, fh) = (fr.width() as f64, fr.height() as f64);
            let s = (w / fw).max(h / fh);
            let _ = cr.save();
            cr.translate((w - fw * s) / 2.0, (h - fh * s) / 2.0);
            cr.scale(s, s);
            let _ = cr.set_source_surface(fr, 0.0, 0.0);
            cr.source().set_filter(cairo::Filter::Good);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        // Abdunklung von links, damit der Text immer lesbar ist
        let g = cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
        g.add_color_stop_rgba(0.0, 0.0, 0.03, 0.05, 0.88);
        g.add_color_stop_rgba(0.62, 0.0, 0.03, 0.05, 0.55);
        g.add_color_stop_rgba(1.0, 0.0, 0.03, 0.05, 0.15);
        let _ = cr.set_source(&g);
        let _ = cr.paint();
        // Frage: so groß wie möglich, höchstens drei Zeilen, links
        let layout = pangocairo::functions::create_layout(&cr);
        let mut fd = gtk::pango::FontDescription::from_string("Inter Heavy");
        layout.set_width(((w * 0.74) * gtk::pango::SCALE as f64) as i32);
        layout.set_wrap(gtk::pango::WrapMode::Word);
        let q = question.trim();
        let mut size = 118.0;
        loop {
            fd.set_absolute_size(size * gtk::pango::SCALE as f64);
            layout.set_font_description(Some(&fd));
            layout.set_spacing((-size * 0.08 * gtk::pango::SCALE as f64) as i32);
            layout.set_text(q);
            let (_, th) = layout.pixel_size();
            if (layout.line_count() <= 3 && (th as f64) < h * 0.66) || size < 40.0 { break; }
            size -= 6.0;
        }
        let (_, th) = layout.pixel_size();
        let (x, y) = (64.0, (h - th as f64) / 2.0 - 10.0);
        // Akzentbalken links neben dem Text
        cr.set_source_rgb(color.0, color.1, color.2);
        cr.rectangle(x - 22.0, y + 8.0, 9.0, th as f64 - 16.0);
        let _ = cr.fill();
        // Schatten, dann Text
        cr.move_to(x + 4.0, y + 5.0);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.65);
        pangocairo::functions::show_layout(&cr, &layout);
        cr.move_to(x, y);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        pangocairo::functions::show_layout(&cr, &layout);
        // Neon-Rahmen mit Leuchten
        for (lw, a) in [(34.0, 0.10), (24.0, 0.20), (16.0, 0.45), (10.0, 1.0)] {
            cr.set_source_rgba(color.0, color.1, color.2, a);
            cr.set_line_width(lw);
            rounded(&cr, 14.0, 14.0, w - 28.0, h - 28.0, 26.0);
            let _ = cr.stroke();
        }
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.55);
        cr.set_line_width(2.0);
        rounded(&cr, 14.0, 14.0, w - 28.0, h - 28.0, 26.0);
        let _ = cr.stroke();
        // Schriftzug unten rechts
        let brand = pangocairo::functions::create_layout(&cr);
        let mut bf = gtk::pango::FontDescription::from_string("Inter Bold");
        bf.set_absolute_size(30.0 * gtk::pango::SCALE as f64);
        brand.set_font_description(Some(&bf));
        brand.set_markup(&format!("Winkelmann<span foreground=\"#{:02x}{:02x}{:02x}\">.</span>Software", (color.0 * 255.0) as u8, (color.1 * 255.0) as u8, (color.2 * 255.0) as u8));
        let (bw, bh) = brand.pixel_size();
        let (bx, by) = (w - bw as f64 - 58.0, h - bh as f64 - 50.0);
        cr.set_source_rgba(0.0, 0.03, 0.05, 0.7);
        rounded(&cr, bx - 16.0, by - 8.0, bw as f64 + 32.0, bh as f64 + 16.0, 12.0);
        let _ = cr.fill();
        cr.move_to(bx, by);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        pangocairo::functions::show_layout(&cr, &brand);
    }
    let mut f = std::fs::File::create(out).map_err(|e| e.to_string())?;
    surf.write_to_png(&mut f).map_err(|e| e.to_string())
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// Vorschaubilder zu den Fragen: je Frage eine grüne und eine blaue Fassung
pub fn render_thumbs(p: &Project, dir: &Path, thumbs: &[Thumb]) -> Vec<PathBuf> {
    let td = text_dir(dir);
    let _ = std::fs::create_dir_all(&td);
    let dur = p.duration().max(1.0);
    let mut out = Vec::new();
    for (i, th) in thumbs.iter().enumerate().take(4) {
        if th.frage.trim().is_empty() { continue; }
        let t = if th.sekunde > 0.0 && th.sekunde < dur { th.sekunde } else { dur * (i as f64 + 1.0) / (thumbs.len() as f64 + 1.0) };
        // ohne Video auf der Zeitleiste: die Bildschirmaufnahme im Projektordner
        let screen = dir.join("bildschirm.mkv");
        let src = video_at(p, t).or_else(|| screen.is_file().then(|| (screen.to_string_lossy().to_string(), t)));
        let frame = src.and_then(|(path, at)| frame_surface(&path, at));
        for (tag, col) in [("gruen", GREEN), ("blau", BLUE)] {
            let path = td.join(format!("vorschaubild-{}-{tag}.png", i + 1));
            if render_thumb(frame.as_ref(), &th.frage, col, &path).is_ok() { out.push(path); }
        }
    }
    out
}

// ---------- alles zusammen ----------

pub struct Result_ {
    pub text_md: PathBuf,
    pub request: PathBuf,
    pub suggestions: Option<PathBuf>,
    pub thumbs: Vec<PathBuf>,
    pub model: Option<String>,
    pub note: String,
}

/// Text speichern, Anfrage bauen, bei laufender Ollama Vorschläge holen und Vorschaubilder zeichnen.
/// `stage` meldet den Stand (für die Oberfläche).
pub fn run(p: &Project, dir: &Path, with_search: bool, wanted_model: &str, stage: &dyn Fn(&str)) -> Result<Result_, String> {
    let name = project_name(dir);
    stage("Text als Markdown speichern …");
    let text_md = write_transcript(p, dir)?;
    let lines = sprache::subtitle_lines(p);
    let paras = paragraphs(&lines);
    let dict = sprache::load_dict();
    let all: String = paras.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ");
    let search = if with_search {
        stage("YouTube-Suchvorschläge holen …");
        search_terms(&keywords(&all, &dict, 5))
    } else { Vec::new() };
    let search_note = if with_search && search.is_empty() { "YouTube-Suchvorschläge waren nicht erreichbar, die Vorschläge kommen ohne sie. " } else { "" };
    let req = prompt(&name, &paras, &dict, &search);
    let td = text_dir(dir);
    let request = td.join(format!("{name}-ki-anfrage.md"));
    std::fs::write(&request, &req).map_err(|e| e.to_string())?;
    let mut res = Result_ { text_md, request, suggestions: None, thumbs: Vec::new(), model: None, note: search_note.to_string() };
    let models = match ollama_models() { Ok(m) => m, Err(_) => {
        res.note += &format!("Die lokale KI (Ollama) läuft nicht. Die Anfrage liegt bereit zum Einfügen in Claude oder ChatGPT. Ollama einrichten: sudo pacman -S ollama && sudo systemctl enable --now ollama && ollama pull {MODEL_HINT}");
        return Ok(res);
    } };
    let Some(model) = pick_model(&models, wanted_model) else {
        res.note += &format!("Ollama läuft, hat aber noch kein Modell. Im Terminal: ollama pull {MODEL_HINT}");
        return Ok(res);
    };
    stage(&format!("Die lokale KI ({model}) schreibt Vorschläge. Das dauert auf dem Prozessor ein paar Minuten …"));
    let answer = ollama_generate(&model, &req)?;
    let Some(s) = parse(&answer) else {
        let raw = td.join(format!("{name}-ki-antwort.txt"));
        let _ = std::fs::write(&raw, &answer);
        res.model = Some(model);
        res.note += "Die Antwort der KI war nicht im erwarteten Format. Sie liegt als ki-antwort.txt daneben; die Anfrage kannst du in Claude oder ChatGPT einfügen.".into();
        return Ok(res);
    };
    stage("Vorschaubilder zeichnen …");
    res.thumbs = render_thumbs(p, dir, &s.vorschaubilder);
    let path = td.join(format!("{name}-vorschlaege.md"));
    std::fs::write(&path, suggestions_md(&name, &s, &model, &search)).map_err(|e| e.to_string())?;
    res.suggestions = Some(path);
    res.model = Some(model);
    Ok(res)
}


// ---------- Artikel für die Webseite ----------

pub const WEB_START: &str = "# Ersetzungen für den Webseiten-Artikel: links, was du im Video sagst, rechts, was im Artikel stehen soll.
# Eine Ersetzung je Zeile, Groß-/Kleinschreibung egal. Längere zuerst.
auf meinem Kanal => auf meiner Webseite
auf meinen Kanal => auf meine Webseite
meinem YouTube-Kanal => meiner Webseite
meinen YouTube-Kanal => meine Webseite
meinem Kanal => meiner Webseite
meinen Kanal => meine Webseite
meines Kanals => meiner Webseite
mein Kanal => meine Webseite
in diesem Video => in diesem Artikel
im heutigen Video => im heutigen Artikel
im nächsten Video => im nächsten Artikel
im letzten Video => im letzten Artikel
Zuschauerinnen und Zuschauer => Leserinnen und Leser
liebe Zuschauer => liebe Leser
Zuschauer => Leser
";

pub fn web_rules_path() -> PathBuf { sprache::dict_path().with_file_name("webseite-ersetzen.txt") }

pub fn load_web_rules() -> Vec<(String, String)> {
    let path = web_rules_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => { if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(&path, WEB_START); WEB_START.to_string() }
    };
    parse_web_rules(&text)
}

pub fn parse_web_rules(text: &str) -> Vec<(String, String)> {
    text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once("=>").map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))).filter(|(a, _)| !a.is_empty()).collect()
}

/// Ersetzungen ohne Rücksicht auf Groß-/Kleinschreibung; steht der Fund am Satzanfang groß, bleibt er groß
pub fn web_wording(text: &str, rules: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (from, to) in rules {
        let lower = out.to_lowercase();
        let needle = from.to_lowercase();
        if lower.len() != out.len() { out = out.replace(from.as_str(), to); continue; }
        let mut res = String::with_capacity(out.len());
        let mut i = 0;
        while let Some(pos) = lower[i..].find(&needle) {
            let a = i + pos;
            let b = a + needle.len();
            // nur ganze Wörter am Anfang
            let before_ok = out[..a].chars().next_back().map(|c| !c.is_alphanumeric()).unwrap_or(true);
            if !before_ok { res.push_str(&out[i..b]); i = b; continue; }
            res.push_str(&out[i..a]);
            let upper = out[a..].chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
            if upper { let mut c = to.chars(); if let Some(f) = c.next() { res.extend(f.to_uppercase()); res.push_str(c.as_str()); } } else { res.push_str(to); }
            i = b;
        }
        res.push_str(&out[i..]);
        out = res;
    }
    out
}

pub fn article_prompt(name: &str, paras: &[(f64, String)], dict: &[String]) -> String {
    let mut text = String::new();
    for (t, p) in paras {
        if text.len() > 16000 { text.push_str("[… gekürzt]\n"); break; }
        text.push_str(&format!("[{}] {}\n", stamp(*t), p));
    }
    let mut s = String::from("Du schreibst für mich einen Artikel für meine Webseite winkelmann.software. Grundlage ist mein gesprochener Text aus einer Bildschirmaufnahme (unten, mit Zeitmarken). Schreibe auf Deutsch.\n\n");
    s.push_str(&format!("Thema/Arbeitstitel: „{name}“.\n\n"));
    s.push_str("So soll der Artikel sein:\n");
    s.push_str("- Ich-Form, persönlich und ehrlich: Ich erzähle, welches Problem ich hatte und wie ich es gelöst habe. Der Leser soll sich darin wiederfinden.\n");
    s.push_str("- Aufbau: Einleitung mit dem Problem (was hat mich gestört, warum betrifft das auch den Leser), dann die Lösung Schritt für Schritt in Abschnitten mit Zwischenüberschriften, nummerierte Schritte, Befehle und Eingaben in Markdown-Codeblöcken, dann das Ergebnis, am Ende ein kurzes Fazit mit einer freundlichen Einladung, sich bei Fragen zu melden.\n");
    s.push_str("- Es ist ein Artikel, kein Video: keine Wörter wie Video, Kanal, abonnieren, Like, Glocke, „unten in den Kommentaren“, „wie ihr seht“. Statt „auf meinem Kanal“ heißt es „auf meiner Webseite“. Leser statt Zuschauer.\n");
    s.push_str("- Mündliche Füllwörter, Wiederholungen und Versprecher weglassen, sauber formulieren. Nichts erfinden, was nicht im Text steht.\n");
    s.push_str("- 800 bis 1500 Wörter. Zwischenüberschriften als Fragen oder klare Schritte, gut für Suchmaschinen.\n");
    s.push_str("- Zu jedem Abschnitt die Zeitmarke (Sekunden) einer Stelle der Aufnahme, deren Bild gut dazu passt.\n\n");
    if !dict.is_empty() { s.push_str(&format!("Eigennamen genau so schreiben: {}.\n\n", dict.join(", "))); }
    s.push_str("Antworte nur mit JSON in dieser Form:\n{\"titel\": \"…\", \"beschreibung\": \"höchstens 155 Zeichen für Suchmaschinen\", \"slug\": \"kurz-mit-bindestrichen\", \"einleitung\": \"Markdown\", \"abschnitte\": [{\"ueberschrift\": \"…\", \"text\": \"Markdown\", \"sekunde\": 12}], \"fazit\": \"Markdown\"}\n\n");
    s.push_str("Gesprochener Text:\n");
    s.push_str(&text);
    s
}

#[derive(Deserialize, Default, Debug, Clone)]
pub struct Section {
    #[serde(default, alias = "titel", alias = "heading")]
    pub ueberschrift: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, alias = "zeit", alias = "sekunden")]
    pub sekunde: f64,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub struct Article {
    #[serde(default, alias = "title")]
    pub titel: String,
    #[serde(default, alias = "description")]
    pub beschreibung: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub einleitung: String,
    #[serde(default, alias = "sections")]
    pub abschnitte: Vec<Section>,
    #[serde(default)]
    pub fazit: String,
}

pub fn parse_article(answer: &str) -> Option<Article> {
    let a = answer.find('{')?;
    let b = answer.rfind('}')?;
    if b <= a { return None; }
    let art: Article = serde_json::from_str(&answer[a..=b]).ok()?;
    if art.titel.trim().is_empty() || art.abschnitte.is_empty() { return None; }
    Some(art)
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"), 'ö' => out.push_str("oe"), 'ü' => out.push_str("ue"), 'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => if !out.ends_with('-') && !out.is_empty() { out.push('-') },
        }
    }
    out.trim_end_matches('-').chars().take(70).collect::<String>().trim_end_matches('-').to_string()
}

fn today() -> String { gtk::glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d").ok()).map(|s| s.to_string()).unwrap_or_default() }

/// Artikel als Markdown mit Vorspann (Titel, Beschreibung, Adresse, Datum, Bild) für die Webseite
pub fn article_md(art: &Article, rules: &[(String, String)], images: &[Option<String>], hero: Option<&str>) -> String {
    let w = |t: &str| web_wording(t.trim(), rules);
    let slug = if art.slug.trim().is_empty() { slugify(&art.titel) } else { slugify(&art.slug) };
    let q = |t: &str| t.replace('"', "\\\"");
    let mut m = format!("---\ntitle: \"{}\"\ndescription: \"{}\"\nslug: {}\ndate: {}\n", q(&w(&art.titel)), q(&w(&art.beschreibung)), slug, today());
    if let Some(h) = hero { m.push_str(&format!("image: {h}\n")); }
    m.push_str("---\n\n");
    m.push_str(&format!("# {}\n\n", w(&art.titel)));
    if let Some(h) = hero { m.push_str(&format!("![{}]({h})\n\n", w(&art.titel))); }
    if !art.einleitung.trim().is_empty() { m.push_str(&format!("{}\n\n", w(&art.einleitung))); }
    for (i, sec) in art.abschnitte.iter().enumerate() {
        if !sec.ueberschrift.trim().is_empty() { m.push_str(&format!("## {}\n\n", w(&sec.ueberschrift))); }
        if let Some(Some(img)) = images.get(i) { m.push_str(&format!("![{}]({img})\n\n", w(&sec.ueberschrift))); }
        m.push_str(&format!("{}\n\n", w(&sec.text)));
    }
    if !art.fazit.trim().is_empty() { m.push_str(&format!("## Fazit\n\n{}\n", w(&art.fazit))); }
    m
}

pub struct ArticleResult {
    pub article: Option<PathBuf>,
    pub request: PathBuf,
    pub images: usize,
    pub model: Option<String>,
    pub note: String,
}

/// Artikel für die Webseite: Anfrage bauen und speichern, mit Ollama schreiben lassen, Bilder aus der Aufnahme holen
pub fn run_article(p: &Project, dir: &Path, wanted_model: &str, stage: &dyn Fn(&str)) -> Result<ArticleResult, String> {
    let name = project_name(dir);
    let lines = sprache::subtitle_lines(p);
    if lines.is_empty() { return Err("Noch keine Untertitel. Zuerst „Text erkennen“.".into()); }
    let rules = load_web_rules();
    let paras: Vec<(f64, String)> = paragraphs(&lines).into_iter().map(|(t, x)| (t, web_wording(&x, &rules))).collect();
    let dict = sprache::load_dict();
    let req = article_prompt(&name, &paras, &dict);
    let td = text_dir(dir);
    std::fs::create_dir_all(&td).map_err(|e| e.to_string())?;
    let request = td.join(format!("{name}-artikel-anfrage.md"));
    std::fs::write(&request, &req).map_err(|e| e.to_string())?;
    let mut res = ArticleResult { article: None, request, images: 0, model: None, note: String::new() };
    let models = match ollama_models() { Ok(m) => m, Err(_) => {
        res.note = format!("Die lokale KI (Ollama) läuft nicht. Die Anfrage liegt bereit zum Einfügen in Claude oder ChatGPT. Ollama einrichten: sudo pacman -S ollama && sudo systemctl enable --now ollama && ollama pull {MODEL_HINT}");
        return Ok(res);
    } };
    let Some(model) = pick_model(&models, wanted_model) else {
        res.note = format!("Ollama läuft, hat aber noch kein Modell. Im Terminal: ollama pull {MODEL_HINT}");
        return Ok(res);
    };
    res.model = Some(model.clone());
    stage(&format!("Die lokale KI ({model}) schreibt den Artikel. Das dauert auf dem Prozessor einige Minuten …"));
    let answer = ollama_generate(&model, &req)?;
    let Some(art) = parse_article(&answer) else {
        let _ = std::fs::write(td.join(format!("{name}-artikel-antwort.txt")), &answer);
        res.note = "Die Antwort der KI war nicht im erwarteten Format. Sie liegt als artikel-antwort.txt daneben; die Anfrage kannst du in Claude oder ChatGPT einfügen.".into();
        return Ok(res);
    };
    stage("Bilder aus der Aufnahme holen …");
    let imgdir = td.join("artikel-bilder");
    let _ = std::fs::create_dir_all(&imgdir);
    let screen = dir.join("bildschirm.mkv");
    let dur = p.duration().max(1.0);
    let mut images = Vec::new();
    for (i, sec) in art.abschnitte.iter().enumerate() {
        let t = if sec.sekunde > 0.0 && sec.sekunde < dur { sec.sekunde } else { dur * (i as f64 + 1.0) / (art.abschnitte.len() as f64 + 1.0) };
        let src = video_at(p, t).or_else(|| screen.is_file().then(|| (screen.to_string_lossy().to_string(), t)));
        let img = src.and_then(|(path, at)| frame_surface(&path, at)).and_then(|f| {
            let file = format!("bild-{}.png", i + 1);
            let mut out = std::fs::File::create(imgdir.join(&file)).ok()?;
            f.write_to_png(&mut out).ok()?;
            Some(format!("artikel-bilder/{file}"))
        });
        if img.is_some() { res.images += 1; }
        images.push(img);
    }
    // Titelbild: Frage = Titel, neongrüner Rahmen
    let first = art.abschnitte.first().map(|s| s.sekunde).unwrap_or(0.0);
    let src = video_at(p, first).or_else(|| screen.is_file().then(|| (screen.to_string_lossy().to_string(), first)));
    let frame = src.and_then(|(path, at)| frame_surface(&path, at));
    let hero = render_thumb(frame.as_ref(), &web_wording(&art.titel, &rules), GREEN, &imgdir.join("titelbild.png")).ok().map(|_| "artikel-bilder/titelbild.png");
    let path = td.join(format!("{name}-artikel.md"));
    std::fs::write(&path, article_md(&art, &rules, &images, hero)).map_err(|e| e.to_string())?;
    res.article = Some(path);
    res.note = format!("Ersetzungen anpassen: {}", web_rules_path().display());
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absaetze_und_zeiten() {
        let l = |a: f64, b: f64, t: &str| (a, b, t.to_string());
        let p = paragraphs(&[l(0.0, 2.0, "Hallo zusammen."), l(2.1, 4.0, "Heute geht es um"), l(4.1, 6.0, "Hyprland."), l(9.0, 11.0, "Neuer Teil.")]);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].1, "Hallo zusammen. Heute geht es um Hyprland.");
        assert_eq!(p[1].0, 9.0);
        assert_eq!(stamp(75.9), "01:15");
        assert_eq!(stamp(3725.0), "1:02:05");
    }

    #[test]
    fn stichwoerter() {
        let dict = vec!["Hyprland".to_string(), "Omarchy".to_string(), "GitHub".to_string()];
        let k = keywords("Heute zeige ich Omarchy. Untertitel erstellen mit Untertitel und Video in Hyprland. Die Spracherkennung", &dict, 4);
        assert_eq!(k[..2], ["Hyprland".to_string(), "Omarchy".to_string()]);
        assert!(k.contains(&"Untertitel".to_string()));
        assert!(!k.iter().any(|w| w == "Heute" || w == "Video"));
    }

    #[test]
    fn antwort_lesen() {
        let a = "Hier ist es:\n{\"titel\":[\"A\",\"B\",\"C\"],\"beschreibungen\":[\"x\"],\"vorschaubilder\":[{\"frage\":\"Warum?\",\"sekunde\":12}],\"suchbegriffe\":[\"linux\"]}";
        let s = parse(a).unwrap();
        assert_eq!(s.titel.len(), 3);
        assert_eq!(s.vorschaubilder[0].sekunde, 12.0);
        let md = suggestions_md("Demo", &s, "gemma3:12b", &[]);
        assert!(md.contains("1. A  (1 Zeichen)"));
        assert!(parse("kein json").is_none());
        assert_eq!(pick_model(&["nomic-embed-text".into(), "llama3.2:3b".into(), "gemma3:12b".into()], ""), Some("gemma3:12b".into()));
        assert_eq!(pick_model(&["llama3.2:3b".into()], "x"), Some("llama3.2:3b".into()));
    }

    #[test]
    fn url_kodierung() { assert_eq!(url_enc("Hyprland Fenster ä"), "Hyprland%20Fenster%20%C3%A4"); }

    #[test]
    fn webseite_ersetzen() {
        let r = parse_web_rules(WEB_START);
        let t = web_wording("Herzlich willkommen auf meinem Kanal. Auf meinem Kanal gibt es mehr. In diesem Video zeige ich, liebe Zuschauer, alles. Kanalwechsel bleibt.", &r);
        assert_eq!(t, "Herzlich willkommen auf meiner Webseite. Auf meiner Webseite gibt es mehr. In diesem Artikel zeige ich, liebe Leser, alles. Kanalwechsel bleibt.");
        assert_eq!(slugify("Untertitel unter Linux: offline & schnell!"), "untertitel-unter-linux-offline-schnell");
        let a = parse_article("{\"titel\":\"Mein Weg\",\"beschreibung\":\"kurz\",\"slug\":\"\",\"einleitung\":\"Auf meinem Kanal …\",\"abschnitte\":[{\"ueberschrift\":\"Schritt 1\",\"text\":\"Tu das.\",\"sekunde\":3}],\"fazit\":\"Gut.\"}").unwrap();
        let md = article_md(&a, &r, &[Some("artikel-bilder/bild-1.png".into())], Some("artikel-bilder/titelbild.png"));
        assert!(md.starts_with("---\ntitle: \"Mein Weg\""));
        assert!(md.contains("slug: mein-weg"));
        assert!(md.contains("Auf meiner Webseite …"));
        assert!(md.contains("## Schritt 1\n\n![Schritt 1](artikel-bilder/bild-1.png)"));
    }
}
