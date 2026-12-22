//! Bearbeitungsschritte auf dem Projektmodell (ohne Oberfläche).
use crate::engine;
use crate::model::*;
use crate::recorder::session::RecResult;
use std::path::Path;

pub fn snap_frame(t: f64, fps: u32) -> f64 {
    let f = fps.max(1) as f64;
    (t * f).round() / f
}

pub fn media_item(path: &str) -> anyhow::Result<MediaItem> {
    let info = engine::probe(path)?;
    let name = Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    let kind = if info.is_image { Kind::Image } else if info.has_video { Kind::Video } else { Kind::Audio };
    Ok(MediaItem { path: path.to_string(), name, kind, duration: info.duration, width: info.width, height: info.height, has_video: info.has_video, has_audio: info.has_audio, cursor: String::new() })
}

/// Medium in die Medienliste aufnehmen (falls noch nicht vorhanden) und Index liefern.
pub fn add_media(p: &mut Project, m: MediaItem) -> usize {
    if let Some(i) = p.media.iter().position(|x| x.path == m.path) { return i; }
    p.media.push(m);
    p.media.len() - 1
}

/// Rechteck, das ein Bild der Größe (w, h) in die Arbeitsfläche einpasst (kleinere Bilder bleiben in Originalgröße).
pub fn fit_rect(p: &Project, w: u32, h: u32) -> (f64, f64, f64, f64) {
    let (cw, ch) = (p.width as f64, p.height as f64);
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    let k = (cw / w).min(ch / h).min(1.0);
    let (dw, dh) = (w * k, h * k);
    ((cw - dw) / 2.0, (ch - dh) / 2.0, dw, dh)
}

/// Clip aus einem Medium anlegen. `track` = gewünschte Spur (sonst erste freie).
pub fn clip_from_media(p: &mut Project, m: &MediaItem, start: f64, track: Option<u64>) -> u64 {
    let dur = if m.kind == Kind::Image || m.duration <= 0.0 { 5.0 } else { m.duration };
    let start = snap_frame(start.max(0.0), p.fps);
    let track = p.free_track(start, dur, track);
    let id = p.new_id();
    let (x, y, w, h) = if m.has_video { fit_rect(p, m.width, m.height) } else { (0.0, 0.0, 0.0, 0.0) };
    let mut c = Clip {
        id, track, kind: m.kind, name: m.name.clone(), path: m.path.clone(), start, duration: dur, inpoint: 0.0,
        media_duration: if m.kind == Kind::Image { 0.0 } else { m.duration },
        has_video: m.has_video, has_audio: m.has_audio, src_w: m.width, src_h: m.height, x, y, w, h, ..Default::default()
    };
    if !m.cursor.is_empty() { c.cursor = Some(CursorFx { data: m.cursor.clone(), ..Default::default() }); }
    p.clips.push(c);
    id
}

/// Mehrere Medien ab `at` hintereinander legen. Eine Tondatei, die so lang ist wie ein Video derselben Auswahl,
/// gehört zu diesem Video (getrennt aufgenommener Ton) und liegt neben ihm statt dahinter.
pub fn place_all(p: &mut Project, items: &[MediaItem], mut at: f64) {
    let mut videos: Vec<(f64, f64)> = Vec::new();
    let near = |a: f64, b: f64| (a - b).abs() <= (b * 0.01).clamp(0.5, 3.0);
    let own = |m: &MediaItem| m.kind == Kind::Audio && items.iter().any(|v| v.kind == Kind::Video && near(m.duration, v.duration));
    for m in items.iter().filter(|m| !own(m)) {
        let id = clip_from_media(p, m, at, None);
        if let Some(c) = p.clip(id) {
            if m.kind == Kind::Video { videos.push((c.start, m.duration)); }
            at = c.end();
        }
    }
    for m in items.iter().filter(|m| own(m)) {
        if let Some((s, _)) = videos.iter().find(|v| near(m.duration, v.1)).copied() { clip_from_media(p, m, s, None); }
    }
}

/// Lage einer Tonspur in der Aufnahme (Beginn, Länge). Liefert ein Ausgabegerät während der Aufnahme nichts und
/// schüttet am Ende alles auf einmal aus, trägt der Ton den Zeitpunkt der Ankunft: Er begänne erst am Ende und
/// reichte weit darüber hinaus. Keine Spur kann nach der Aufnahme enden, also gehört sie entsprechend nach vorn.
fn fit_audio(off: f64, dur: f64, length: f64) -> (f64, f64) {
    if length <= 0.0 || off + dur <= length + 1.0 { return (off, dur); }
    let start = (length - dur).max(0.0);
    (start, dur.min(length - start))
}

/// Tonspuren nach der Aufnahme prüfen: Ein Systemton, in dem gar nichts zu hören ist, kommt nicht auf die Zeitleiste
/// (die Datei bleibt im Ordner), ein stummes Mikrofon wird gemeldet.
pub fn check_sound(r: &mut RecResult, heard: &dyn Fn(&str) -> bool) {
    if r.system.as_ref().is_some_and(|f| !heard(&f.path)) {
        r.system = None;
        r.notes.push("Systemton: Während der Aufnahme war nichts zu hören, deshalb gibt es dafür keine Spur. Kam doch Ton aus dem Rechner, wähle im Aufnahmefenster beim Systemton das Gerät, über das er lief.".into());
    }
    if r.mic.as_ref().is_some_and(|f| !heard(&f.path)) {
        r.notes.push("Mikrofon: Die Aufnahme ist stumm. Prüfe, ob das richtige Mikrofon gewählt und nicht stummgeschaltet ist.".into());
    }
}

/// Projekt aus einer Aufnahme: jede Quelle auf einer eigenen Spur, Kamera als Kreis unten rechts,
/// Kamera 2 als Bild-im-Bild unten links. `cam_bg`: Hintergrund je Kamera (erste, zweite).
pub fn project_from_recording(r: &RecResult, fps: u32, cam_bg: [(BgMode, String); 2]) -> Project {
    let mut p = Project { tracks: vec![], next_id: 1, fps, ..Default::default() };
    let screen = r.screen.as_ref().and_then(|f| media_item(&f.path).ok().map(|m| (m, f.offset)));
    let camera = r.camera.as_ref().and_then(|f| media_item(&f.path).ok().map(|m| (m, f.offset)));
    let camera2 = r.camera2.as_ref().and_then(|f| media_item(&f.path).ok().map(|m| (m, f.offset)));
    let mic = r.mic.as_ref().and_then(|f| media_item(&f.path).ok().map(|m| (m, f.offset)));
    let system = r.system.as_ref().and_then(|f| media_item(&f.path).ok().map(|m| (m, f.offset)));
    if let Some((m, _)) = &screen {
        // Projektgröße = Aufnahmegröße (gerade Zahlen)
        p.width = (m.width / 2 * 2).max(320);
        p.height = (m.height / 2 * 2).max(240);
    } else if let Some((m, _)) = camera.as_ref().or(camera2.as_ref()) {
        p.width = (m.width / 2 * 2).max(320);
        p.height = (m.height / 2 * 2).max(240);
    }
    // Das Projekt beginnt mit dem ersten Bild: Ton, der etwas früher einsetzt, wird vorn entsprechend gekürzt.
    let t0 = [&screen, &camera, &camera2].iter().filter_map(|s| s.as_ref().map(|x| x.1)).fold(f64::INFINITY, f64::min);
    let t0 = if t0.is_finite() { t0 } else { 0.0 };
    fn place(p: &mut Project, m: &MediaItem, off: f64, t0: f64, track: u64) -> u64 {
        let id = clip_from_media(p, m, (off - t0).max(0.0), Some(track));
        if off < t0 {
            let cut = t0 - off;
            if let Some(c) = p.clip_mut(id) {
                if c.duration > cut + 0.1 {
                    c.inpoint = cut;
                    c.duration -= cut;
                }
            }
        }
        id
    }
    if let Some((mut m, off)) = system {
        let (off, len) = fit_audio(off, m.duration, r.length);
        m.duration = len;
        m.name = "Systemton".into();
        let t = p.add_track("Systemton");
        add_media(&mut p, m.clone());
        place(&mut p, &m, off, t0, t);
    }
    if let Some((mut m, off)) = mic {
        let (off, len) = fit_audio(off, m.duration, r.length);
        m.duration = len;
        m.name = "Mikrofon".into();
        let t = p.add_track("Mikrofon");
        add_media(&mut p, m.clone());
        place(&mut p, &m, off, t0, t);
    }
    let has_screen = screen.is_some();
    if let Some((mut m, off)) = screen {
        m.name = "Bildschirm".into();
        if let Some(c) = &r.cursor { m.cursor = c.clone(); }
        let t = p.add_track("Bildschirm");
        add_media(&mut p, m.clone());
        place(&mut p, &m, off, t0, t);
    }
    // Kamera 2 (z. B. ein zweiter Laptop oder der Tisch): liegt über dem Bildschirm, unter der ersten Kamera.
    // Mit Hauptbild als großes Bild-im-Bild unten links (Seitenverhältnis bleibt), sonst bildfüllend.
    if let Some((mut m, off)) = camera2 {
        m.name = "Kamera 2".into();
        let t = p.add_track("Kamera 2");
        add_media(&mut p, m.clone());
        let id = place(&mut p, &m, off, t0, t);
        let (cw, ch) = (p.width as f64, p.height as f64);
        let main = has_screen || camera.is_some();
        if let Some(c) = p.clip_mut(id) {
            c.bg_mode = cam_bg[1].0;
            c.bg_image = cam_bg[1].1.clone();
            if main {
                let margin = (ch * 0.04).round();
                let ratio = if c.src_h > 0 { c.src_w as f64 / c.src_h as f64 } else { 16.0 / 9.0 };
                let w = (cw * 0.34).round();
                let h = (w / ratio).round();
                c.w = w;
                c.h = h;
                c.x = margin;
                c.y = ch - h - margin;
                c.border = (ch * 0.004).round().max(2.0);
                c.shadow = true;
            }
        }
    }
    if let Some((mut m, off)) = camera {
        m.name = "Kamera".into();
        let t = p.add_track("Kamera");
        add_media(&mut p, m.clone());
        let id = place(&mut p, &m, off, t0, t);
        if let Some(c) = p.clip_mut(id) {
            c.bg_mode = cam_bg[0].0;
            c.bg_image = cam_bg[0].1.clone();
        }
        if has_screen {
            let (cw, ch) = (p.width as f64, p.height as f64);
            if let Some(c) = p.clip_mut(id) {
                // mittiges Quadrat als Kreis unten rechts
                let side = (ch * 0.26).round();
                let margin = (ch * 0.04).round();
                if c.src_w > c.src_h {
                    let k = (1.0 - c.src_h as f64 / c.src_w as f64) / 2.0;
                    c.crop = [k, 0.0, k, 0.0];
                }
                c.shape = Shape::Ellipse;
                c.w = side;
                c.h = side;
                c.x = cw - side - margin;
                c.y = ch - side - margin;
                c.border = (ch * 0.005).round().max(3.0);
                c.shadow = true;
            }
        }
    }
    // Whiteboard der Aufnahme: Die Zeichnungen sind seit 0.18.0 im Bildschirmvideo zu sehen (Hyprland
    // schwärzt Ebenen, die nicht geteilt werden sollen). Aus der Aufzeichnung kommen deshalb nur die
    // Abschnitte als Kapitelmarken; ältere Aufnahmen (bis 0.17.0, Ebene nicht im Bild) bekommen wie
    // bisher eigene Spuren.
    if let Some(sc) = &r.screen {
        let f = r.dir.join("whiteboard.v1.jsonl");
        if let Ok(lines) = crate::wsrec::read_jsonl(&f) {
            let shift = (sc.offset - t0).max(0.0);
            let filmed = lines.iter().any(|l| l.get("op").and_then(|o| o.as_str()) == Some("start") && l.get("im_bild").and_then(|v| v.as_bool()) == Some(true));
            if filmed {
                p.marks.extend(section_marks(&lines, shift));
                p.marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
                // Seit 0.19.0: die Elemente zusätzlich als eigene Ebene, ein Clip je Abschnitt.
                // Fenster aufgenommen: Die Zeichenebene ist nicht im Video, die Ebene ist zu sehen.
                // Bildschirm aufgenommen: Die Zeichnungen sind schon im Bild, die Ebene ist ausgeblendet.
                let vdur = p.clips.iter().filter(|c| c.path == sc.path).map(|c| c.media_duration).fold(0.0, f64::max);
                add_board_clips(&mut p, &lines, shift, shift + vdur);
            } else {
                let vdur = p.clips.iter().filter(|c| c.path == sc.path).map(|c| c.media_duration).fold(0.0, f64::max);
                let tm = crate::wsrec::TimeMap::default();
                let pass = crate::wsrec::add_whiteboard(&mut p, &lines, &tm, "", vdur * 1000.0 + 1.0, vdur, shift, &r.dir.join("symbole"));
                if r.dir.join(crate::wsrec::MANIFEST).exists() {
                    p.wsrec = Some(crate::wsrec::Link { package: r.dir.to_string_lossy().to_string(), version: 1, monitor: String::new(), time: tm, screen: sc.path.clone(), passthrough: pass });
                }
            }
        }
    }
    // Ohne Bildschirm ist die erste Kamera das Hauptbild: Kamera 2 muss dann darüber liegen.
    if !has_screen {
        if let (Some(a), Some(b)) = (p.tracks.iter().position(|t| t.name == "Kamera 2"), p.tracks.iter().position(|t| t.name == "Kamera")) {
            if a < b { p.tracks.swap(a, b); }
        }
    }
    while p.tracks.len() < 2 {
        let n = p.tracks.len() + 1;
        p.add_track(&format!("Spur {n}"));
    }
    p
}

/// Clip an der Zeit `t` teilen; liefert die ID des rechten Teils.
pub fn split_clip(p: &mut Project, id: u64, t: f64) -> Option<u64> {
    let t = snap_frame(t, p.fps);
    let c = p.clip(id)?.clone();
    let min = 1.0 / p.fps.max(1) as f64;
    if t <= c.start + min - 1e-9 || t >= c.end() - min + 1e-9 { return None; }
    let new_id = p.new_id();
    let mut right = c.clone();
    right.id = new_id;
    right.start = t;
    right.duration = c.end() - t;
    right.inpoint = c.inpoint + (t - c.start);
    right.fade_in = 0.0;
    if let Some(l) = p.clip_mut(id) {
        l.duration = t - c.start;
        l.fade_out = 0.0;
    }
    p.clips.push(right);
    Some(new_id)
}

/// Bereich [a, b] aus allen nicht gesperrten Spuren herausschneiden und die Lücke schließen.
pub fn ripple_cut(p: &mut Project, a: f64, b: f64) { cut_range(p, a, b, &[], true); }

/// Bereich [a, b] herausnehmen. `only` nennt die Spuren (leer = alle), gesperrte bleiben immer unberührt.
/// Mit `close` rückt alles Folgende auf diesen Spuren nach, sonst bleibt die Lücke.
pub fn cut_range(p: &mut Project, a: f64, b: f64, only: &[u64], close: bool) {
    let (a, b) = (snap_frame(a.min(b), p.fps), snap_frame(a.max(b), p.fps));
    let len = b - a;
    if len <= 0.0 { return; }
    // „gesperrt“ heißt hier: wird nicht angefasst (gesperrte Spur oder nicht ausgewählt)
    let locked: Vec<u64> = p.tracks.iter().filter(|t| t.locked || (!only.is_empty() && !only.contains(&t.id))).map(|t| t.id).collect();
    // Markierungen (Text, Formen, Pfeile, Symbole), die über eine Schnittstelle reichen, werden beim Zusammenfügen
    // gekürzt statt zerteilt: sie bleiben ein Objekt und erscheinen nicht ein zweites Mal.
    if close {
        let ids: Vec<u64> = p.clips.iter().filter(|c| !locked.contains(&c.track) && is_marking(c) && c.start < b && c.end() > a && !(c.start >= a - 1e-9 && c.end() <= b + 1e-9)).map(|c| c.id).collect();
        for id in ids { if let Some(c) = p.clip_mut(id) { trim_marking(c, a, b); } }
    }
    let ids: Vec<u64> = p.clips.iter().filter(|c| !locked.contains(&c.track)).map(|c| c.id).collect();
    for id in &ids {
        if let Some(c) = p.clip(*id) { if c.start < a && c.end() > a && !(close && is_marking(c)) { split_clip(p, *id, a); } }
    }
    let ids: Vec<u64> = p.clips.iter().filter(|c| !locked.contains(&c.track)).map(|c| c.id).collect();
    for id in &ids {
        if let Some(c) = p.clip(*id) { if c.start < b && c.end() > b && !(close && is_marking(c)) { split_clip(p, *id, b); } }
    }
    p.clips.retain(|c| locked.contains(&c.track) || !(c.start >= a - 1e-9 && c.end() <= b + 1e-9));
    if !close { return; }
    for c in p.clips.iter_mut() {
        if !locked.contains(&c.track) && c.start >= b - 1e-9 { c.start = (c.start - len).max(0.0); }
    }
    // Marken gelten für das ganze Video: nur verschieben, wenn alle Spuren geschnitten werden
    if only.is_empty() {
        p.marks.retain(|m| !(m.t > a + 1e-6 && m.t < b - 1e-6));
        for m in p.marks.iter_mut() { if m.t >= b - 1e-6 { m.t = (m.t - len).max(0.0); } }
        p.marks.dedup_by(|x, y| (x.t - y.t).abs() < 1e-6 && x.label == y.label);
    }
}

/// Markierung im Sinn des Whiteboards: Anmerkung, Symbol oder Schritt-Marke
pub fn is_marking(c: &Clip) -> bool { c.kind.is_annotation() || !c.wb_icon.is_empty() || c.wb_marker }

/// Markierung, die in [a, b] hineinreicht, so kürzen, als wäre der Bereich herausgenommen (vor dem Nachrücken).
fn trim_marking(c: &mut Clip, a: f64, b: f64) {
    let len = b - a;
    let (s0, e0) = (c.start, c.end());
    let mut anims = std::mem::take(&mut c.anims);
    anims.sort_by(|x, y| x.t.partial_cmp(&y.t).unwrap());
    if s0 < a && e0 > b {
        // reicht über den ganzen Bereich: Mitte fällt weg
        for an in anims.iter_mut() {
            let at = s0 + an.t;
            if at >= b { an.t -= len; } else if at + an.dur > a { an.t = a - s0; an.dur = an.dur.min(0.04); }
        }
        c.duration -= len;
    } else if s0 < a {
        // endet im Bereich
        anims.retain(|an| s0 + an.t < a);
        c.duration = a - s0;
        c.fade_out = c.fade_out.min(c.duration / 2.0);
    } else {
        // beginnt im Bereich: startet nun an der Schnittstelle, mit dem Stand von dort
        let mut keep = Vec::new();
        for an in anims {
            let at = s0 + an.t;
            if at + an.dur <= b { c.x = an.x; c.y = an.y; c.w = an.w; c.h = an.h; } else { keep.push(crate::model::Anim { t: (at - b).max(0.0), ..an }); }
        }
        anims = keep;
        c.start = b;
        c.duration = e0 - b;
        c.fade_in = c.fade_in.min(c.duration / 2.0);
    }
    c.anims = anims;
}

/// Kapitel für den Export: Marken (ohne Schnitt-Hinweise) und Schritt-Marken des Whiteboards
pub fn chapters(p: &Project) -> Vec<(f64, String)> {
    let mut v: Vec<(f64, String)> = p.marks.iter().filter(|m| !m.cut).map(|m| (m.t, m.label.clone())).collect();
    for c in &p.clips {
        if !c.wb_marker { continue; }
        let n = c.text.trim();
        if v.iter().any(|(t, _)| (t - c.start).abs() < 0.5) { continue; }
        v.push((c.start, if n.is_empty() { "Schritt".to_string() } else { format!("Schritt {n}") }));
    }
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    v.dedup_by(|x, y| (x.0 - y.0).abs() < 0.5);
    v
}

/// Zeit als Kapitelangabe (0:00, 1:05, 1:02:03)
pub fn chapter_time(t: f64) -> String {
    let s = t.max(0.0).floor() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Kapitel als Text für YouTube (erste Zeile 0:00) und als WebVTT neben die Videodatei schreiben.
pub fn write_chapters(p: &Project, video: &std::path::Path) -> anyhow::Result<Option<std::path::PathBuf>> {
    let mut ch = chapters(p);
    if ch.is_empty() { return Ok(None); }
    let dur = p.duration();
    ch.retain(|c| c.0 < dur);
    if ch.first().map(|c| c.0 >= 1.0).unwrap_or(true) { ch.insert(0, (0.0, "Anfang".into())); } else { ch[0].0 = 0.0; }
    let mut txt = String::new();
    for (t, l) in &ch { txt.push_str(&format!("{} {}\n", chapter_time(*t), l)); }
    let txt_path = video.with_extension("kapitel.txt");
    std::fs::write(&txt_path, txt)?;
    let vt = |t: f64| { let ms = (t * 1000.0).round() as u64; format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000) };
    let mut vtt = String::from("WEBVTT\n");
    for (k, (t, l)) in ch.iter().enumerate() {
        let end = ch.get(k + 1).map(|n| n.0).unwrap_or(dur).max(t + 0.001);
        vtt.push_str(&format!("\n{}\n{} --> {}\n{}\n", k + 1, vt(*t), vt(end), l));
    }
    std::fs::write(video.with_extension("kapitel.vtt"), vtt)?;
    Ok(Some(txt_path))
}

/// Clips löschen; mit `ripple` rücken die folgenden Clips derselben Spur nach.
pub fn delete_clips(p: &mut Project, ids: &[u64], ripple: bool) {
    let mut removed: Vec<Clip> = p.clips.iter().filter(|c| ids.contains(&c.id)).cloned().collect();
    p.clips.retain(|c| !ids.contains(&c.id));
    if ripple {
        removed.sort_by(|a, b| b.start.partial_cmp(&a.start).unwrap());
        for r in removed {
            for c in p.clips.iter_mut() {
                if c.track == r.track && c.start >= r.end() - 1e-6 { c.start = (c.start - r.duration).max(0.0); }
            }
        }
    }
}

/// Ton eines Clips, einer Spur oder des ganzen Projekts durch eine Datei ersetzen (zum Beispiel nach dem
/// Bearbeiten in Audacity). Die Datei beginnt bei `at` auf der Zeitleiste und gilt so, wie sie ist:
/// Lautstärke 100 %, ohne Blenden und ohne Tonbearbeitung, denn die stecken schon darin.
/// Reine Ton-Clips im Ziel fallen weg, Videos behalten ihr Bild und werden stumm.
/// Liefert die Id des neuen Ton-Clips.
pub fn replace_audio(p: &mut Project, what: engine::AudioWhat, m: &MediaItem, at: f64) -> Option<u64> {
    use engine::AudioWhat;
    let hit = |c: &Clip| c.carries_audio() && match what { AudioWhat::All => true, AudioWhat::Track(t) => c.track == t, AudioWhat::Clip(id) => c.id == id };
    let targets: Vec<(u64, u64, bool, String)> = p.clips.iter().filter(|c| hit(c)).map(|c| (c.id, c.track, c.kind == Kind::Audio, c.name.clone())).collect();
    if targets.is_empty() || m.duration <= 0.0 || !m.has_audio { return None; }
    let only_audio = targets.iter().all(|t| t.2);
    // Zielspur: dieselbe, wenn dort nur Ton lag, sonst eine neue Spur direkt darüber
    let home = match what { AudioWhat::Track(t) => Some(t), AudioWhat::Clip(_) => Some(targets[0].1), AudioWhat::All => None };
    let gone: Vec<u64> = targets.iter().filter(|t| t.2).map(|t| t.0).collect();
    p.clips.retain(|c| !gone.contains(&c.id));
    for c in p.clips.iter_mut() { if targets.iter().any(|t| t.0 == c.id) { c.muted = true; } }
    let track = match home {
        Some(t) if only_audio && p.track(t).map(|t| !t.locked).unwrap_or(false) => t,
        _ => {
            let base = home.and_then(|t| p.track(t).map(|t| t.name.clone())).unwrap_or_else(|| "Gesamtton".to_string());
            let name = if home.is_some() { format!("{base} (Ton)") } else { base };
            let id = p.new_id();
            let at_i = home.and_then(|t| p.track_index(t)).map(|i| i + 1).unwrap_or(p.tracks.len());
            p.tracks.insert(at_i.min(p.tracks.len()), Track { id, name, ..Default::default() });
            id
        }
    };
    add_media(p, m.clone());
    let mut mi = m.clone();
    mi.kind = Kind::Audio;
    mi.has_video = false;
    let id = clip_from_media(p, &mi, at, Some(track));
    if let Some(c) = p.clip_mut(id) {
        if let AudioWhat::Clip(_) = what { if targets.len() == 1 { c.name = format!("{} (bearbeitet)", targets[0].3.trim_end_matches(" (bearbeitet)")); } }
    }
    Some(id)
}

/// Neue Anmerkung an der Zeit `t` mittig einfügen.
pub fn add_annotation(p: &mut Project, kind: Kind, shape: Shape, t: f64) -> u64 {
    let dur = 4.0;
    let t = snap_frame(t.max(0.0), p.fps);
    // Anmerkungen gehören nach oben: höchste Spur, wenn sie frei ist, sonst neue Spur
    // die oberste Spur ohne Medien, die an dieser Stelle frei ist; sonst eine neue Spur ganz oben
    let free = p.tracks.iter().rev().map(|t| t.id).find(|tid| {
        let mut on = p.clips.iter().filter(|c| c.track == *tid).peekable();
        on.peek().is_some() && p.clips.iter().filter(|c| c.track == *tid).all(|c| !c.kind.is_media() && (c.end() <= t + 1e-6 || c.start >= t + dur - 1e-6))
    });
    let track = match free {
        Some(tid) => tid,
        None => {
            let n = p.tracks.len() + 1;
            p.add_track(&format!("Spur {n}"))
        }
    };
    let id = p.new_id();
    let (cw, ch) = (p.width as f64, p.height as f64);
    let k = ch / 1080.0;
    let mut c = Clip { id, track, kind, start: t, duration: dur, shape, ..Default::default() };
    match kind {
        Kind::Text => {
            c.name = "Text".into();
            c.text = "Text".into();
            c.font_size = (72.0 * k).round();
            c.w = (cw * 0.5).round();
            c.h = (140.0 * k).round();
            c.fill = "#00000000".into();
            c.shadow = true;
        }
        Kind::Shape => {
            c.name = "Form".into();
            c.w = (cw * 0.25).round();
            c.h = (ch * 0.25).round();
            c.fill = "#ff8a3d55".into();
            c.stroke = "#ff8a3d".into();
            c.stroke_w = (6.0 * k).round();
            c.radius = 0.2;
        }
        Kind::Arrow => {
            c.name = "Pfeil".into();
            c.w = (cw * 0.2).round();
            c.h = (ch * 0.15).round();
            c.fill = "#ff3d3d".into();
            c.stroke_w = (14.0 * k).round();
            c.shadow = true;
        }
        Kind::Blur => {
            c.name = "Weichzeichner".into();
            c.w = (cw * 0.25).round();
            c.h = (ch * 0.15).round();
            c.blur = 0.6;
        }
        _ => {}
    }
    c.x = ((cw - c.w) / 2.0).round();
    c.y = ((ch - c.h) / 2.0).round();
    p.clips.push(c);
    id
}

/// Fertige Markierungen im Stil der Schulungsvorlagen: `note` (Notizzettel in Handschrift), `curved` (gebogener Pfeil),
/// `circle` (handgezeichneter Kreis), `tip` (Hinweis-Banner unten), `step` (Schrittnummer im Kreis).
pub fn add_preset(p: &mut Project, preset: &str, t: f64) -> Option<u64> {
    let (cw, ch) = (p.width as f64, p.height as f64);
    let k = ch / 1080.0;
    let (kind, shape) = match preset {
        "note" | "tip" | "step" | "card" => (Kind::Text, Shape::Rounded),
        "curved" => (Kind::Arrow, Shape::Rect),
        "circle" => (Kind::Shape, Shape::Ellipse),
        _ => return None,
    };
    let id = add_annotation(p, kind, shape, t);
    let n_steps = p.clips.iter().filter(|c| c.wb_marker).count();
    let c = p.clip_mut(id)?;
    match preset {
        "note" => {
            c.name = "Notizzettel".into();
            c.text = "Hier klicken!".into();
            c.font = crate::fonts::HAND.into();
            c.bold = true;
            c.font_size = (64.0 * k).round();
            c.color = "#d6223b".into();
            c.fill = "#fff3b0".into();
            c.radius = 0.12;
            c.w = (cw * 0.22).round();
            c.h = (120.0 * k).round();
            c.shadow = true;
        }
        "tip" => {
            c.name = "Hinweis-Banner".into();
            c.text = "💡  Tipp: Hier steht der Hinweis für die Zuschauer.".into();
            c.font_size = (34.0 * k).round();
            c.color = "#ffffff".into();
            c.fill = "#0b1d26ee".into();
            c.stroke = "#00e676".into();
            c.stroke_w = (2.0 * k).round();
            c.radius = 0.25;
            c.align = 1;
            c.w = (cw * 0.62).round();
            c.h = (96.0 * k).round();
            c.x = ((cw - c.w) / 2.0).round();
            c.y = (ch - c.h - 60.0 * k).round();
            c.shadow = true;
        }
        "step" => {
            c.name = format!("Schritt {}", n_steps + 1);
            c.text = (n_steps + 1).to_string();
            c.wb_marker = true;
            c.bold = true;
            c.font_size = (40.0 * k).round();
            c.color = "#ffffff".into();
            c.fill = "#1e6bff".into();
            c.stroke = "#ffffff".into();
            c.stroke_w = (4.0 * k).round();
            c.shape = Shape::Ellipse;
            c.w = (64.0 * k).round();
            c.h = c.w;
            c.x = ((cw - c.w) / 2.0).round();
            c.y = ((ch - c.h) / 2.0).round();
            c.shadow = true;
        }
        "card" => {
            c.name = "Projektkarte".into();
            c.wb_card = true;
            c.text = CARD_TEMPLATE.into();
            c.font_size = (22.0 * k).round().max(8.0);
            c.w = (cw * 0.24).round().max(220.0);
            c.x = (40.0 * k).round();
            c.y = (60.0 * k).round();
            c.stroke = "#00c853".into();
            c.fill = "#00000000".into();
            c.shadow = true;
            c.duration = 8.0;
            crate::annot::fit_text_height(c);
        }
        "curved" => {
            c.name = "Pfeil (gebogen)".into();
            c.curve = -0.22;
            c.stroke_w = (10.0 * k).round();
            c.fill = "#ff2d55".into();
        }
        _ => {
            c.name = "Kreis (Handschrift)".into();
            c.hand = true;
            c.fill = "#00000000".into();
            c.stroke = "#ff2d55".into();
            c.stroke_w = (7.0 * k).round();
            c.h = (ch * 0.12).round();
            c.y = ((ch - c.h) / 2.0).round();
            c.shadow = false;
        }
    }
    Some(id)
}

/// Vorlage einer neuen Projektkarte (Format siehe `annot::card_parse`)
pub const CARD_TEMPLATE: &str = "@Schulung\n# Überschrift\nKurze Notiz zur Karte.\n## Aufgaben\n[x] Erste Aufgabe\n[ ] Zweite Aufgabe\n## Entscheidungen\n[ ] Offene Frage?";

/// Abschnitte des Whiteboards (Knopf „Neuer Abschnitt“) als Kapitelmarken: „Abschnitt 1“ beim ersten
/// Eintrag, dann je Abschnitt eine Marke. Zeit der Zeilen = ms im Bildschirmvideo, `shift` = dessen Start im Projekt.
pub fn section_marks(lines: &[serde_json::Value], shift: f64) -> Vec<crate::model::Mark> {
    let op = |l: &serde_json::Value| l.get("op").and_then(|o| o.as_str()).unwrap_or("").to_string();
    let t = |l: &serde_json::Value| l.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0 + shift;
    let secs: Vec<&serde_json::Value> = lines.iter().filter(|l| op(l) == "abschnitt").collect();
    if secs.is_empty() { return Vec::new(); }
    let mut out = Vec::new();
    if let Some(first) = lines.iter().find(|l| matches!(op(l).as_str(), "add" | "update")) {
        out.push(crate::model::Mark { t: snap_frame(t(first), 30), label: "Abschnitt 1".into(), cut: false });
    }
    for (i, l) in secs.iter().enumerate() {
        let n = l.get("n").and_then(|v| v.as_u64()).unwrap_or(i as u64 + 2);
        out.push(crate::model::Mark { t: snap_frame(t(l), 30), label: format!("Abschnitt {n}"), cut: false });
    }
    out
}

/// Wie die Zeichenebene aufgenommen wurde (Zeile `{"op":"aufnahme"}` des Rekorders)
pub struct BoardSource {
    /// true = ein Fenster wurde aufgenommen (Zeichenebene nicht im Video)
    pub window: bool,
    /// Monitor des Fensters
    pub monitor: String,
    /// Lage der Tafel (des Monitors) im Projekt: x, y, Breite, Höhe als Anteil der Projektgröße
    pub rect: [f64; 4],
}

pub fn board_source(lines: &[serde_json::Value]) -> BoardSource {
    let f4 = |v: &serde_json::Value, k: &str| -> Option<[f64; 4]> {
        let a = v.get(k)?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?])
    };
    let rec = lines.iter().find(|l| l.get("op").and_then(|o| o.as_str()) == Some("aufnahme"));
    if let Some(l) = rec {
        if l.get("art").and_then(|a| a.as_str()) == Some("fenster") {
            if let (Some(w), Some(m)) = (f4(l, "fenster"), f4(l, "monitor_rect")) {
                if w[2] > 0.0 && w[3] > 0.0 {
                    // Projekt = Fenster: Monitor relativ zum Fenster, in Fenstergrößen gemessen
                    let rect = [(m[0] - w[0]) / w[2], (m[1] - w[1]) / w[3], m[2] / w[2], m[3] / w[3]];
                    let monitor = l.get("monitor").and_then(|m| m.as_str()).unwrap_or("").to_string();
                    return BoardSource { window: true, monitor, rect };
                }
            }
        }
        // Arbeitsbereich aufgenommen (Hyprland ab 0.57): Die Zeichenebene war vom Mitfilmen ausgenommen, die Tafel ist
        // der ganze Monitor und damit das ganze Bild
        if l.get("art").and_then(|a| a.as_str()) == Some("arbeitsbereich") {
            let monitor = l.get("monitor").and_then(|m| m.as_str()).unwrap_or("").to_string();
            return BoardSource { window: true, monitor, rect: [0.0, 0.0, 1.0, 1.0] };
        }
        // Fenster aufgenommen, aber nicht gefunden: Die Zeichnungen fehlen im Video, also sichtbar über das ganze Bild
        if l.get("art").and_then(|a| a.as_str()) == Some("fenster-unbekannt") {
            return BoardSource { window: true, monitor: String::new(), rect: [0.0, 0.0, 1.0, 1.0] };
        }
    }
    BoardSource { window: false, monitor: String::new(), rect: [0.0, 0.0, 1.0, 1.0] }
}

/// Whiteboard einer eigenen Aufnahme als Ebene: je Abschnitt (Knopf „Neuer Abschnitt“ oder „Alles löschen“)
/// ein Clip auf der Spur „Whiteboard“. Jedes Element erscheint, wenn es angelegt wurde, in seinem letzten
/// Zustand und bleibt bis zum Ende des Abschnitts; gelöschte Elemente und Laserpunkte fallen weg.
/// Zeit der Zeilen = ms im Bildschirmvideo, `shift` = dessen Start im Projekt, `end` = Ende im Projekt.
pub fn add_board_clips(p: &mut Project, lines: &[serde_json::Value], shift: f64, end: f64) -> Vec<u64> {
    use serde_json::Value;
    let src = board_source(lines);
    let fps = p.fps.max(1);
    let (pw, ph) = (p.width as f64, p.height as f64);
    let rect = (src.rect[0] * pw, src.rect[1] * ph, src.rect[2] * pw, src.rect[3] * ph);
    let op = |l: &Value| l.get("op").and_then(|o| o.as_str()).unwrap_or("").to_string();
    let time = |l: &Value| l.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0 + shift;
    // Element des laufenden Abschnitts: Kennung, Zeit, Zustand, Ende (bei der Aufnahme gelöscht)
    struct Item { id: String, t: f64, st: serde_json::Map<String, Value>, until: Option<f64> }
    let mut cur: Vec<Item> = Vec::new();
    let mut sections: Vec<(Vec<Item>, f64)> = Vec::new();
    // Monitor je Element (zwei Zeichenebenen bei zwei Monitoren)
    let mut mon_of: std::collections::HashMap<String, String> = Default::default();
    let r4 = |v: f64| (v * 10000.0).round() / 10000.0;
    for l in lines {
        let id = l.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        match op(l).as_str() {
            "add" => {
                let mut m = l.as_object().cloned().unwrap_or_default();
                for k in ["op", "t", "monitor"] { m.remove(k); }
                if let Some(mon) = l.get("monitor").and_then(|m| m.as_str()) { mon_of.insert(id.clone(), mon.to_string()); }
                if src.window && !src.monitor.is_empty() && mon_of.get(&id).map(|m| m != &src.monitor).unwrap_or(false) { continue; }
                cur.retain(|e| e.id != id || e.until.is_some());
                cur.push(Item { id, t: time(l), st: m, until: None });
            }
            "update" => {
                let t = time(l);
                if let Some(e) = cur.iter_mut().find(|e| e.id == id && e.until.is_none()) {
                    let Some(o) = l.as_object() else { continue };
                    if e.st.get("type").and_then(|t| t.as_str()) == Some("pointer") {
                        // Zeiger: jede neue Stelle kommt mit ihrer Zeit in seinen Weg
                        if let Some(pos) = o.get("pos").and_then(|v| v.as_array()) {
                            let (x, y) = (pos.first().and_then(|v| v.as_f64()).unwrap_or(0.0), pos.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0));
                            let dt = r4((t - e.t).max(0.0));
                            let path = e.st.entry("path").or_insert_with(|| Value::Array(vec![]));
                            if let Some(a) = path.as_array_mut() { a.push(serde_json::json!([dt, x, y])); }
                        }
                        for (k, v) in o { if !matches!(k.as_str(), "op" | "t" | "id" | "monitor" | "pos") { e.st.insert(k.clone(), v.clone()); } }
                    } else {
                        for (k, v) in o { if !matches!(k.as_str(), "op" | "t" | "id" | "monitor") { e.st.insert(k.clone(), v.clone()); } }
                    }
                }
            }
            // bei der Aufnahme gelöscht (auch automatisch ausgeblendet, der Zeiger nach dem Loslassen):
            // bleibt im Abschnitt und verschwindet zu dieser Zeit
            "remove" => {
                let t = time(l);
                if let Some(e) = cur.iter_mut().find(|e| e.id == id && e.until.is_none()) { e.until = Some(t); }
                // gleich wieder weg (kürzer als ein Bild): nichts zu sehen
                cur.retain(|e| e.until.map(|u| u - e.t >= 1.0 / fps as f64).unwrap_or(true));
            }
            "clear" | "abschnitt" => {
                // bei zwei Zeichenebenen leert jede nur ihre eigenen Elemente
                let mon = l.get("monitor").and_then(|m| m.as_str()).unwrap_or("");
                let (gone, keep): (Vec<_>, Vec<_>) = cur.drain(..).partition(|e| mon.is_empty() || mon_of.get(&e.id).map(|m| m == mon).unwrap_or(true));
                cur = keep;
                if !gone.is_empty() { sections.push((gone, time(l))); }
            }
            _ => {}
        }
    }
    if !cur.is_empty() { sections.push((cur, end)); }
    let mut ids = Vec::new();
    // Jeder Abschnitt ist eine eigene Ebene (Spur) mit allen seinen Elementen.
    // Fenster aufgenommen: zu sehen. Bildschirm aufgenommen: schon im Video, deshalb ausgeblendet.
    for (n, (items, until)) in sections.into_iter().enumerate() {
        let first = items.iter().map(|e| e.t).fold(f64::MAX, f64::min);
        let start = snap_frame(first.max(0.0), fps);
        let stop = snap_frame(until.min(end.max(start)), fps).max(start + 1.0 / fps as f64);
        let name = format!("Whiteboard: Abschnitt {}", n + 1);
        // Spurname beginnt mit der Nummer, damit die Spuren auch gekürzt unterscheidbar bleiben
        let tname = format!("Abschnitt {} · Whiteboard", n + 1);
        let track = p.add_track(&if src.window { tname } else { format!("{tname} (schon im Video)") });
        if !src.window { if let Some(t) = p.tracks.iter_mut().find(|t| t.id == track) { t.hidden = true; } }
        let id = p.new_id();
        let board = items.into_iter().map(|e| BoardItem {
            id: e.id,
            t: r4((e.t - start).max(0.0)),
            state: Value::Object(e.st),
            off: false,
            until: e.until.filter(|u| *u < stop - 1e-4).map(|u| r4((u - start).max(0.0))),
            ..Default::default()
        }).collect();
        p.clips.push(Clip {
            id, track, kind: Kind::Board, name,
            start, duration: stop - start, x: rect.0, y: rect.1, w: rect.2, h: rect.3, board, ..Default::default()
        });
        ids.push(id);
    }
    ids
}

/// Jeder Whiteboard-Abschnitt bekommt seine eigene Spur (Projekte aus 0.19.0 bis 0.21.0 hatten eine
/// gemeinsame Spur „Whiteboard“). Die Spur heißt nach dem Abschnitt und liegt direkt über der alten.
pub fn split_board_tracks(p: &mut Project) {
    let tids: Vec<u64> = p.tracks.iter().map(|t| t.id).collect();
    for tid in tids {
        let mut boards: Vec<(u64, f64, String)> = p.clips.iter().filter(|c| c.track == tid && c.kind == Kind::Board).map(|c| (c.id, c.start, c.name.clone())).collect();
        if boards.is_empty() { continue; }
        boards.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some(ti) = p.track_index(tid) else { continue };
        let old = p.tracks[ti].clone();
        // nur Abschnitte auf der Spur: die erste bleibt (umbenannt), die übrigen bekommen neue Spuren darüber
        let only = !p.clips.iter().any(|c| c.track == tid && c.kind != Kind::Board);
        let tname = |name: &str| {
            let n = name.rsplit(' ').next().filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty());
            let base = match n { Some(n) => format!("Abschnitt {n} · Whiteboard"), None => "Whiteboard".to_string() };
            if old.name.contains("schon im Video") { format!("{base} (schon im Video)") } else { base }
        };
        let rest = if only { &boards[1..] } else { &boards[..] };
        if only && (rest.len() > 0 || old.name.starts_with("Whiteboard")) { p.tracks[ti].name = tname(&boards[0].2); }
        for (k, (cid, _, name)) in rest.iter().enumerate() {
            let id = p.new_id();
            p.tracks.insert(ti + 1 + k, Track { id, name: tname(name), hidden: old.hidden, locked: old.locked, ..Default::default() });
            if let Some(c) = p.clip_mut(*cid) { c.track = id; }
        }
    }
}

/// Projekt für den Export: Projektkarten mit der Kennzeichnung „Privat“ bleiben draußen.
pub fn for_export(p: &Project) -> Project {
    let mut q = p.clone();
    q.clips.retain(|c| !(c.wb_card && crate::annot::card_parse(&c.text).private()));
    q
}

/// Projektkarten für WS Productivity: `<video>.board.json` (maschinenlesbar) und `<video>.board.md` (Aufgabenliste).
/// Auch private Karten kommen mit (gekennzeichnet), denn die Dateien sind für das Team, nicht für die Zuschauer.
pub fn write_board(p: &Project, video: &std::path::Path, title: &str) -> anyhow::Result<Option<std::path::PathBuf>> {
    use crate::annot::{card_parse, CardLine};
    let mut cards: Vec<&Clip> = p.clips.iter().filter(|c| c.wb_card).collect();
    if cards.is_empty() { return Ok(None); }
    cards.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    let mut js = Vec::new();
    let mut md = format!("# {}\n\nProjektkarten aus dem Video „{}“.\n", if title.is_empty() { "Board" } else { title }, video.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    for c in cards {
        let k = card_parse(&c.text);
        let mut lines = Vec::new();
        let mut section = String::new();
        md.push_str(&format!("\n## {} ({})\n", if k.title.is_empty() { "Karte" } else { &k.title }, chapter_time(c.start)));
        if !k.tags.is_empty() { md.push_str(&format!("\n_{}_\n", k.tags.join(", "))); }
        md.push('\n');
        for l in &k.lines {
            match l {
                CardLine::Note(t) => { md.push_str(&format!("{t}\n\n")); lines.push(serde_json::json!({"type": "note", "text": t, "section": section})); }
                CardLine::Section(t) => { if !md.ends_with("\n\n") { md.push('\n'); } md.push_str(&format!("### {t}\n\n")); section = t.clone(); }
                CardLine::Task(d, t) => { md.push_str(&format!("- [{}] {t}\n", if *d { "x" } else { " " })); lines.push(serde_json::json!({"type": "task", "text": t, "done": d, "section": section})); }
                CardLine::Bullet(t) => { md.push_str(&format!("- {t}\n")); lines.push(serde_json::json!({"type": "bullet", "text": t, "section": section})); }
                CardLine::Image(f) => { md.push_str(&format!("![Bild]({})\n\n", md_path(f))); lines.push(serde_json::json!({"type": "image", "path": f, "section": section})); }
                CardLine::Video(f) => { md.push_str(&format!("[Video: {}]({})\n\n", file_label(f), md_path(f))); lines.push(serde_json::json!({"type": "video", "path": f, "section": section})); }
                CardLine::File(f) => { md.push_str(&format!("[Datei: {}]({})\n\n", file_label(f), md_path(f))); lines.push(serde_json::json!({"type": "file", "path": f, "section": section})); }
                CardLine::Link(u, t) => { md.push_str(&format!("[{}]({u})\n\n", if t.is_empty() { u } else { t })); lines.push(serde_json::json!({"type": "link", "url": u, "title": t, "section": section})); }
                CardLine::Colors(c) => { md.push_str(&format!("Farben: {}\n\n", c.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(" "))); lines.push(serde_json::json!({"type": "colors", "colors": c, "section": section})); }
                CardLine::Connect(t) => { md.push_str(&format!("→ verbunden mit „{t}“\n\n")); lines.push(serde_json::json!({"type": "connect", "to": t, "section": section})); }
            }
        }
        js.push(serde_json::json!({"title": k.title, "tags": k.tags, "private": k.private(), "time_s": (c.start * 1000.0).round() / 1000.0, "time": chapter_time(c.start), "duration_s": c.duration, "items": lines, "author": c.wb_author}));
    }
    let doc = serde_json::json!({"format": "ws-board", "format_version": 1, "producer": format!("WS.Video {}", crate::VERSION), "title": title, "video": video.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), "cards": js});
    let jp = video.with_extension("board.json");
    std::fs::write(&jp, serde_json::to_string_pretty(&doc)?)?;
    std::fs::write(video.with_extension("board.md"), md)?;
    Ok(Some(jp))
}

fn file_label(p: &str) -> String { std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string()) }
fn md_path(p: &str) -> String { if p.starts_with('/') { format!("file://{}", p.replace(' ', "%20")) } else { p.replace(' ', "%20") } }

/// Kennung der automatisch erzeugten Verbindungslinien zwischen Projektkarten
pub const CONNECTOR: &str = "@verbindung";

/// Verbindungslinien aus den Zeilen „-> Überschrift“ der Projektkarten neu bestimmen. Ändert das Projekt nur,
/// wenn sich etwas ändert. Liefert, ob etwas geändert wurde.
pub fn sync_connections(p: &mut Project) -> bool {
    use crate::annot::{card_parse, CardLine};
    let cards: Vec<(String, Clip)> = p.clips.iter().filter(|c| c.wb_card).map(|c| (card_parse(&c.text).title.to_lowercase(), c.clone())).collect();
    let k = p.height as f64 / 1080.0;
    let mut want: Vec<Clip> = Vec::new();
    for (_, a) in &cards {
        for line in card_parse(&a.text).lines {
            let CardLine::Connect(t) = line else { continue };
            let t = t.to_lowercase();
            // Ziel: Karte mit dieser Überschrift, die zur selben Zeit sichtbar ist
            let Some((_, b)) = cards.iter().find(|(bt, b)| *bt == t && b.id != a.id && b.start < a.end() && b.end() > a.start) else { continue };
            let (s, e) = (a.start.max(b.start), a.end().min(b.end()));
            let ((x0, y0), (x1, y1)) = crate::annot::connector((a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
            want.push(Clip {
                kind: Kind::Arrow, name: format!("Verbindung: {} → {}", card_parse(&a.text).title, card_parse(&b.text).title),
                wb_icon: CONNECTOR.into(), start: s, duration: (e - s).max(0.1),
                x: x0.min(x1), y: y0.min(y1), w: (x1 - x0).abs().max(1.0), h: (y1 - y0).abs().max(1.0),
                arrow_dir: match (x1 >= x0, y1 >= y0) { (true, true) => 0, (true, false) => 1, (false, false) => 2, (false, true) => 3 },
                arrow_head: true, fill: "#16324a".into(), stroke_w: (4.0 * k).round().max(2.0), ..Default::default()
            });
        }
    }
    let have: Vec<&Clip> = p.clips.iter().filter(|c| c.wb_icon == CONNECTOR).collect();
    let same = have.len() == want.len() && have.iter().zip(want.iter()).all(|(h, w)| (h.x, h.y, h.w, h.h, h.start, h.duration, h.arrow_dir) == (w.x, w.y, w.w, w.h, w.start, w.duration, w.arrow_dir));
    if same { return false; }
    let old_track = p.clips.iter().find(|c| c.wb_icon == CONNECTOR).map(|c| c.track);
    p.clips.retain(|c| c.wb_icon != CONNECTOR);
    if want.is_empty() { prune_tracks(p); return true; }
    // eigene Spur unter den Karten, damit die Linien hinter ihnen liegen
    let track = match old_track.filter(|t| p.track(*t).is_some()) {
        Some(t) => t,
        None => {
            let t = p.add_track("Verbindungen");
            let low = cards.iter().filter_map(|(_, c)| p.track_index(c.track)).min().unwrap_or(0);
            let tr = p.tracks.pop().unwrap();
            p.tracks.insert(low, tr);
            t
        }
    };
    for mut c in want { c.id = p.new_id(); c.track = track; p.clips.push(c); }
    true
}

/// Lupe: vergrößerter Ausschnitt des Videos `src` um den Punkt (`fx`, `fy`) der Arbeitsfläche, als runde Kopie
/// mit Rahmen, dazu ein Ring um die Stelle. Liefert die ID der Lupe.
pub fn add_magnifier(p: &mut Project, src: u64, fx: f64, fy: f64, t: f64) -> Option<u64> {
    let s = p.clip(src)?.clone();
    if s.kind != Kind::Video || s.w <= 0.0 || s.h <= 0.0 { return None; }
    let k = p.height as f64 / 1080.0;
    let t = snap_frame(t.max(s.start), p.fps);
    let dur = 4.0f64.min(s.end() - t).max(0.5);
    // Ausschnitt in Arbeitsflächen-Pixeln: Quadrat mit 1/9 der Höhe, auf 2,5-fache Größe
    let r = (p.height as f64 / 18.0).max(20.0);
    let d = (r * 2.0 * 2.5).round();
    // Arbeitsfläche -> Quelle (Anteile), mit bestehendem Zuschnitt
    let (vw, vh) = (1.0 - s.crop[0] - s.crop[2], 1.0 - s.crop[1] - s.crop[3]);
    let u = |px: f64| s.crop[0] + ((px - s.x) / s.w).clamp(0.0, 1.0) * vw;
    let v = |py: f64| s.crop[1] + ((py - s.y) / s.h).clamp(0.0, 1.0) * vh;
    let (u0, u1, v0, v1) = (u(fx - r), u(fx + r), v(fy - r), v(fy + r));
    let track = { let n = p.tracks.len() + 1; p.add_track(&format!("Spur {n}")) };
    let lid = p.new_id();
    let mut lens = s.clone();
    lens.id = lid;
    lens.track = track;
    lens.name = "Lupe".into();
    lens.start = t;
    lens.duration = dur;
    lens.inpoint = s.inpoint + (t - s.start);
    lens.crop = [u0, v0, 1.0 - u1, 1.0 - v1];
    lens.shape = Shape::Ellipse;
    lens.border = (6.0 * k).round();
    lens.border_color = "#00a86b".into();
    lens.shadow = true;
    lens.volume = 0.0;
    lens.muted = true;
    lens.has_audio = false;
    lens.anims.clear();
    lens.cursor = None;
    lens.fade_in = 0.3;
    lens.fade_out = 0.3;
    lens.w = d;
    lens.h = d;
    // rechts oberhalb der Stelle, innerhalb der Fläche
    lens.x = (fx + r * 2.0).min(p.width as f64 - d - 20.0 * k).max(20.0 * k).round();
    lens.y = (fy - d - r).max(20.0 * k).min(p.height as f64 - d - 20.0 * k).round();
    let (lx, ly) = (lens.x + d / 2.0, lens.y + d / 2.0);
    p.clips.push(lens);
    // Ring um die Stelle und Verbindungslinie zur Lupe
    let rid = add_annotation(p, Kind::Shape, Shape::Ellipse, t);
    if let Some(c) = p.clip_mut(rid) {
        c.name = "Lupe: Ring".into();
        c.duration = dur;
        c.x = (fx - r).round(); c.y = (fy - r).round(); c.w = (r * 2.0).round(); c.h = c.w;
        c.fill = "#00000000".into(); c.stroke = "#00a86b".into(); c.stroke_w = (4.0 * k).round(); c.shadow = false;
        c.fade_in = 0.3; c.fade_out = 0.3;
    }
    let aid = add_annotation(p, Kind::Arrow, Shape::Rect, t);
    if let Some(c) = p.clip_mut(aid) {
        // vom Ring zum Rand der Lupe
        let (dx, dy) = (lx - fx, ly - fy);
        let l = (dx * dx + dy * dy).sqrt().max(1.0);
        let (ax, ay) = (fx + dx / l * r, fy + dy / l * r);
        let (bx, by) = (lx - dx / l * d / 2.0, ly - dy / l * d / 2.0);
        c.name = "Lupe: Linie".into();
        c.duration = dur;
        c.arrow_head = false;
        c.x = ax.min(bx).round(); c.y = ay.min(by).round();
        c.w = (bx - ax).abs().max(1.0).round(); c.h = (by - ay).abs().max(1.0).round();
        c.arrow_dir = match (bx >= ax, by >= ay) { (true, true) => 0, (true, false) => 1, (false, false) => 2, (false, true) => 3 };
        c.fill = "#00a86b".into(); c.stroke_w = (4.0 * k).round(); c.shadow = false;
        c.fade_in = 0.3; c.fade_out = 0.3;
    }
    Some(lid)
}

/// SOP-Symbol (Bild aus `file`) am Zeitpunkt `t` einfügen, Mitte der Arbeitsfläche, oberste freie Spur.
pub fn add_symbol(p: &mut Project, id: &str, file: &str, t: f64) -> u64 {
    let cid = add_annotation(p, Kind::Shape, Shape::Rect, t);
    let d = (p.height as f64 * 0.09).round();
    let (cw, ch) = (p.width as f64, p.height as f64);
    if let Some(c) = p.clip_mut(cid) {
        *c = Clip {
            id: c.id, track: c.track, start: c.start, duration: c.duration, kind: Kind::Image,
            name: format!("Symbol: {}", crate::sop::label(id).unwrap_or(id)), path: file.to_string(),
            has_video: true, src_w: crate::sop::SIZE, src_h: crate::sop::SIZE,
            x: ((cw - d) / 2.0).round(), y: ((ch - d) / 2.0).round(), w: d, h: d, wb_icon: id.to_string(), ..Default::default()
        };
    }
    cid
}

/// Clips mit unmöglicher Länge (über einen Tag) auf ihr wirkliches Ende kürzen. Ein einziger solcher Clip macht das
/// ganze Projekt Hunderte Tage lang, und der Export kommt nie an. `measure` liefert die wahre Länge einer Datei.
/// Was hinter dem falschen Ende lag, rückt nach. Liefert die Namen der geänderten Clips (leer = alles in Ordnung).
pub fn repair_lengths(p: &mut Project, measure: &dyn Fn(&str, f64) -> Option<f64>) -> Vec<String> {
    let max = engine::MAX_CLIP;
    let bad = |c: &Clip| c.duration > max || c.media_duration > max;
    let mut names = Vec::new();
    let mut known: std::collections::HashMap<String, Option<f64>> = Default::default();
    let mut real = |path: &str, claimed: f64| *known.entry(path.to_string()).or_insert_with(|| measure(path, claimed).filter(|d| *d <= max));
    for m in p.media.iter_mut().filter(|m| m.duration > max) { m.duration = real(&m.path, m.duration).unwrap_or(0.0); }
    if !p.clips.iter().any(|c| bad(c) || c.start > max) { return names; }
    let frame = 1.0 / p.fps.max(1) as f64;
    let mut order: Vec<u64> = p.clips.iter().filter(|c| bad(c)).map(|c| c.id).collect();
    // erst die Medien (ihre Länge ist messbar), danach Texte, Untertitel usw., die sich nach ihnen richten
    order.sort_by_key(|id| p.clip(*id).map(|c| !matches!(c.kind, Kind::Video | Kind::Audio)).unwrap_or(true));
    for id in order {
        let Some(c) = p.clip(id).cloned() else { continue };
        let mut media = c.media_duration;
        if matches!(c.kind, Kind::Video | Kind::Audio) && !(media > 0.0 && media <= max) { media = real(&c.path, media).unwrap_or(0.0); }
        let others = p.clips.iter().filter(|o| o.id != id && !bad(o) && o.end() <= max).map(|o| o.end()).fold(0.0, f64::max);
        let dur = if c.duration <= max { c.duration }
            else if media > 0.0 { media - c.inpoint }
            else if others > c.start + frame { others - c.start }
            else { 5.0 };
        // auch ein kurzer Rest hinter dem wirklichen Ende der Datei hat keinen Inhalt mehr
        let dur = if media > 0.0 { dur.min(media - c.inpoint) } else { dur };
        names.push(c.name.clone());
        let (old_end, new_end) = if dur < frame { (c.end(), c.start) } else { (c.end(), c.start + dur) };
        if dur < frame { p.clips.retain(|o| o.id != id); }
        else if let Some(k) = p.clip_mut(id) {
            k.duration = dur;
            k.media_duration = media;
            k.fade_in = k.fade_in.min(dur / 2.0);
            k.fade_out = k.fade_out.min(dur / 2.0);
        }
        if old_end > max {
            let fps = p.fps;
            for o in p.clips.iter_mut().filter(|o| o.id != id && o.start >= old_end - 2.0 * frame) { o.start = snap_frame((o.start - old_end + new_end).max(0.0), fps); }
            for m in p.marks.iter_mut().filter(|m| m.t >= old_end - 2.0 * frame) { m.t = (m.t - old_end + new_end).max(0.0); }
        }
    }
    // Clips, die immer noch jenseits eines Tages beginnen: ans Ende des übrigen Projekts
    let end = p.clips.iter().filter(|c| c.end() <= max).map(|c| c.end()).fold(0.0, f64::max);
    let first = p.clips.iter().filter(|c| c.start > max).map(|c| c.start).fold(f64::INFINITY, f64::min);
    for c in p.clips.iter_mut().filter(|c| c.start > max) { c.start = c.start - first + end; names.push(c.name.clone()); }
    if let Some((_, b)) = p.speech_range { if b > max { p.speech_range = None; } }
    names.dedup();
    names
}

/// Wo der sicht- oder hörbare Inhalt des Projekts endet. Dahinter kommt nur noch schwarzes Bild ohne Ton.
/// `picture(pfad, zeit)`: ist im Bild der Datei etwas zu sehen? `sound(pfad)`: Lautstärke-Spitzen, 100 je Sekunde.
/// Was sich nicht prüfen lässt (None), gilt als Inhalt.
pub fn content_end(p: &Project, picture: &dyn Fn(&str, f64) -> Option<bool>, sound: &dyn Fn(&str) -> Option<Vec<f32>>) -> f64 {
    const QUIET: f32 = 0.002;
    let shown = |c: &Clip| c.is_visual() && c.opacity > 0.0 && !p.track(c.track).map(|t| t.hidden).unwrap_or(false);
    let heard = |c: &Clip| c.carries_audio() && !c.muted && c.volume > 0.0 && !p.track(c.track).map(|t| t.muted).unwrap_or(false);
    let mut best = 0.0f64;
    // Anmerkungen, Bilder und Videos, deren letztes Bild nicht schwarz ist: ohne langes Suchen klar
    for c in p.clips.iter().filter(|c| shown(c)) {
        let end = match c.kind {
            Kind::Blur | Kind::Audio => continue,
            Kind::Board => c.board.iter().filter(|i| !i.off).map(|i| c.start + crate::annot::board_item_end(c, i)).fold(0.0, f64::max),
            Kind::Video => {
                if c.end() <= best || !picture(&c.path, c.source_time((c.end() - 0.5).max(c.start))).unwrap_or(true) { continue; }
                c.end()
            }
            _ => c.end(),
        };
        best = best.max(end);
    }
    // Was deutlich weiter reicht, genau ansehen und anhören
    for c in &p.clips {
        if c.end() <= best + 1.0 { continue; }
        if heard(c) {
            let last = match sound(&c.path) {
                None => c.end(),
                Some(w) => {
                    let (a, b) = ((c.inpoint * 100.0) as usize, (((c.inpoint + c.duration) * 100.0) as usize).min(w.len()));
                    (a..b).rev().find(|i| w[*i] > QUIET).map(|i| c.start + (i + 1) as f64 / 100.0 - c.inpoint + 0.3).unwrap_or(0.0)
                }
            };
            best = best.max(last.min(c.end()));
        }
        if c.kind == Kind::Video && shown(c) && c.end() > best + 1.0 {
            let from = c.start.max(best);
            let step = ((c.end() - from) / 40.0).max(1.0);
            let mut t = c.end() - 0.5;
            while t > from {
                if picture(&c.path, c.source_time(t)).unwrap_or(true) { best = best.max((t + step).min(c.end())); break; }
                t -= step;
            }
        }
    }
    best
}

/// Projekt bei `t` enden lassen (für den Export): Späteres entfällt, Längeres wird gekürzt.
pub fn end_at(p: &Project, t: f64) -> Project {
    let mut q = p.clone();
    let t = (t * p.fps.max(1) as f64).ceil() / p.fps.max(1) as f64;
    q.clips.retain(|c| c.start < t - 1e-6);
    for c in q.clips.iter_mut().filter(|c| c.end() > t) { c.duration = t - c.start; c.fade_out = c.fade_out.min(c.duration / 2.0); }
    q.marks.retain(|m| m.t < t);
    q
}

/// Satz für die Hinweiszeile zu den Namen aus `repair_lengths`
pub fn repair_note(names: &[String]) -> String {
    let list = names.iter().take(3).map(|n| format!("„{n}“")).collect::<Vec<_>>().join(", ");
    let more = if names.len() > 3 { format!(" und {} weitere", names.len() - 3) } else { String::new() };
    format!("Falsche Länge korrigiert: {list}{more}. Das Projekt ist wieder so lang wie sein Inhalt.")
}

pub fn duplicate_clip(p: &mut Project, id: u64) -> Option<u64> {
    let mut c = p.clip(id)?.clone();
    c.id = p.new_id();
    c.start = c.end();
    c.track = p.free_track(c.start, c.duration, Some(c.track));
    let nid = c.id;
    p.clips.push(c);
    Some(nid)
}

/// Leere Spuren am oberen Ende entfernen (mindestens zwei bleiben).
pub fn prune_tracks(p: &mut Project) {
    while p.tracks.len() > 2 {
        let last = p.tracks.last().unwrap().id;
        if p.clips.iter().any(|c| c.track == last) { break; }
        p.tracks.pop();
    }
}

/// Projektgröße ändern und alle Clips passend mitskalieren.
pub fn resize_project(p: &mut Project, w: u32, h: u32) {
    let (ow, oh) = (p.width.max(1) as f64, p.height.max(1) as f64);
    let (nw, nh) = (w as f64, h as f64);
    let k = (nw / ow).min(nh / oh);
    let (dx, dy) = ((nw - ow * k) / 2.0, (nh - oh * k) / 2.0);
    for c in p.clips.iter_mut() {
        c.x = c.x * k + dx;
        c.y = c.y * k + dy;
        c.w *= k;
        c.h *= k;
        for a in c.anims.iter_mut() {
            a.x = a.x * k + dx;
            a.y = a.y * k + dy;
            a.w *= k;
            a.h *= k;
        }
        c.font_size *= k;
        c.stroke_w *= k;
        c.border *= k;
    }
    p.width = w;
    p.height = h;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::AudioWhat;

    fn project() -> Project {
        let mut p = Project::default();
        p.tracks.clear();
        p.clips.clear();
        let screen = p.add_track("Bildschirm");
        let mic = p.add_track("Mikrofon");
        let v = MediaItem { path: "/x/video.mp4".into(), name: "Bildschirm".into(), kind: Kind::Video, duration: 10.0, width: 1280, height: 720, has_video: true, has_audio: true, ..Default::default() };
        let a = MediaItem { path: "/x/mikrofon.wav".into(), name: "Mikrofon".into(), kind: Kind::Audio, duration: 12.0, has_audio: true, ..Default::default() };
        clip_from_media(&mut p, &v, 0.0, Some(screen));
        let c1 = clip_from_media(&mut p, &a, 0.0, Some(mic));
        p.clip_mut(c1).unwrap().duration = 4.0;
        let c2 = clip_from_media(&mut p, &a, 5.0, Some(mic));
        let c = p.clip_mut(c2).unwrap();
        c.duration = 6.0;
        c.inpoint = 5.0;
        c.volume = 0.7;
        c.audio.denoise = 1.0;
        p
    }
    fn edited(d: f64) -> MediaItem { MediaItem { path: "/x/ton/bearbeitet.wav".into(), name: "bearbeitet.wav".into(), kind: Kind::Audio, duration: d, has_audio: true, ..Default::default() } }

    #[test]
    fn replace_clip_audio_in_place() {
        let mut p = project();
        let mic = p.tracks[1].id;
        let old = p.clips.iter().find(|c| c.start == 5.0).unwrap().id;
        let id = replace_audio(&mut p, AudioWhat::Clip(old), &edited(6.0), 5.0).unwrap();
        assert!(p.clip(old).is_none());
        let c = p.clip(id).unwrap();
        assert_eq!((c.track, c.start, c.duration, c.inpoint, c.volume), (mic, 5.0, 6.0, 0.0, 1.0));
        assert_eq!(c.audio, AudioFx::default());
        assert_eq!(c.name, "Mikrofon (bearbeitet)");
        assert_eq!(p.clips.len(), 3);
        assert_eq!(p.tracks.len(), 2);
    }

    #[test]
    fn replace_video_audio_mutes_video() {
        let mut p = project();
        let v = p.clips.iter().find(|c| c.kind == Kind::Video).unwrap().id;
        let id = replace_audio(&mut p, AudioWhat::Clip(v), &edited(10.0), 0.0).unwrap();
        let vc = p.clip(v).unwrap();
        assert!(vc.muted && vc.has_video, "Bild bleibt, Ton stumm");
        let c = p.clip(id).unwrap();
        assert_eq!(c.kind, Kind::Audio);
        // neue Spur direkt über dem Bildschirm
        assert_eq!(p.tracks.len(), 3);
        assert_eq!(p.track_index(c.track), Some(1));
        assert_eq!(p.track(c.track).unwrap().name, "Bildschirm (Ton)");
    }

    #[test]
    fn replace_whole_track() {
        let mut p = project();
        let mic = p.tracks[1].id;
        let id = replace_audio(&mut p, AudioWhat::Track(mic), &edited(11.0), 0.0).unwrap();
        let on: Vec<&Clip> = p.clips.iter().filter(|c| c.track == mic).collect();
        assert_eq!(on.len(), 1);
        assert_eq!((on[0].id, on[0].start, on[0].duration), (id, 0.0, 11.0));
        // kein Ton im Ziel: nichts ersetzt
        let mut q = project();
        let none = q.add_track("leer");
        assert!(replace_audio(&mut q, AudioWhat::Track(none), &edited(3.0), 0.0).is_none());
    }

    #[test]
    fn audio_project_selects_and_shifts() {
        let p = project();
        let mic = p.tracks[1].id;
        let c2 = p.clips.iter().find(|c| c.start == 5.0).unwrap().id;
        let (q, off) = engine::audio_project(&p, AudioWhat::Clip(c2), false).unwrap();
        assert_eq!((q.clips.len(), off, q.clips[0].start, q.duration()), (1, 5.0, 0.0, 6.0));
        assert_eq!(q.clips[0].volume, 0.7);
        let (q, _) = engine::audio_project(&p, AudioWhat::Clip(c2), true).unwrap();
        assert_eq!((q.clips[0].volume, q.clips[0].audio.denoise), (1.0, 0.0));
        let (q, off) = engine::audio_project(&p, AudioWhat::Track(mic), false).unwrap();
        assert_eq!((q.clips.len(), off, q.duration()), (2, 0.0, 11.0));
        let (q, _) = engine::audio_project(&p, AudioWhat::All, false).unwrap();
        assert_eq!(q.clips.len(), 3);
        assert!(q.clips.iter().all(|c| !c.has_video));
    }

    const HUGE: f64 = 42949672.96; // 2^32 Hundertstelsekunden, aus Andres Projekt

    #[test]
    fn unmoegliche_laenge_wird_gekuerzt() {
        let mut p = Project::default();
        let (t1, t2) = (p.tracks[0].id, p.tracks[1].id);
        let mk = |id, track, kind, name: &str, start, duration, media_duration| Clip { id, track, kind, name: name.into(), path: format!("/x/{name}"), start, duration, media_duration, has_audio: true, ..Default::default() };
        p.clips.push(mk(11, t1, Kind::Video, "a.mkv", 0.0, 127.0, 127.0));
        p.clips.push(mk(12, t1, Kind::Video, "b.mkv", 127.0, HUGE, HUGE));
        p.clips.push(mk(13, t1, Kind::Video, "c.mkv", 127.0 + HUGE, 4.0, 4.0));
        p.clips.push(mk(14, t2, Kind::Board, "Untertitel", 0.0, 127.0 + HUGE, 0.0));
        let n = repair_lengths(&mut p, &|f, _| (f == "/x/b.mkv").then_some(20.0));
        assert_eq!(n, vec!["b.mkv".to_string(), "Untertitel".into()]);
        assert_eq!((p.clip(12).unwrap().duration, p.clip(12).unwrap().media_duration), (20.0, 20.0));
        assert!((p.clip(13).unwrap().start - 147.0).abs() < 0.05);
        assert!((p.duration() - 151.0).abs() < 0.05, "{}", p.duration());
        assert!(repair_lengths(&mut p, &|_, _| None).is_empty());
    }

    #[test]
    fn unlesbare_datei_und_leerer_rest() {
        let mut p = Project::default();
        let t = p.tracks[0].id;
        p.clips.push(Clip { id: 11, track: t, kind: Kind::Audio, path: "/x/weg.wav".into(), has_audio: true, duration: HUGE, media_duration: HUGE, ..Default::default() });
        repair_lengths(&mut p, &|_, _| None);
        assert_eq!(p.duration(), 5.0);
        // rechter Teil nach dem Teilen: beginnt in der Datei erst hinter deren Ende
        p.clips[0] = Clip { id: 11, track: t, kind: Kind::Audio, path: "/x/a.wav".into(), has_audio: true, start: 30.0, inpoint: 30.0, duration: HUGE - 30.0, media_duration: HUGE, ..Default::default() };
        repair_lengths(&mut p, &|_, _| Some(20.0));
        assert!(p.clips.is_empty());
    }

    #[test]
    fn leeres_ende_wird_erkannt() {
        let mut p = Project::default();
        let (t1, t2) = (p.tracks[0].id, p.tracks[1].id);
        let mk = |id, track, kind, name: &str, start: f64, d: f64| Clip { id, track, kind, path: name.into(), start, duration: d, media_duration: d, has_video: kind == Kind::Video, has_audio: true, ..Default::default() };
        // wie in Andres Video: Aufnahme, danach eine gleich lange stumme Tonspur
        p.clips.push(mk(11, t1, Kind::Video, "a", 0.0, 126.8));
        p.clips.push(mk(12, t2, Kind::Audio, "still", 126.8, 126.83));
        let sound = |f: &str| Some(vec![if f == "still" { 0.0 } else { 0.5 }; 12683]);
        let end = content_end(&p, &|_, _| Some(true), &sound);
        assert_eq!(end, 126.8);
        let q = end_at(&p, end);
        assert_eq!((q.clips.len(), q.duration()), (1, 126.8));
        // hörbarer Ton nach dem Bild bleibt
        p.clips[1].path = "laut".into();
        assert!((content_end(&p, &|_, _| Some(true), &sound) - p.duration()).abs() < 0.05);
        // Video, das ab der Hälfte schwarz und stumm ist
        p.clips.truncate(1);
        let half = content_end(&p, &|_, t| Some(t < 60.0), &|_| Some(vec![0.0; 12683]));
        assert!(half >= 60.0 && half < 64.5, "{half}");
        // nicht prüfbar = Inhalt
        assert_eq!(content_end(&p, &|_, _| None, &|_| None), 126.8);
        // ausgeblendete Spur zählt nicht
        p.clips.push(Clip { id: 13, track: t2, kind: Kind::Text, start: 200.0, duration: 5.0, ..Default::default() });
        p.tracks[1].hidden = true;
        assert_eq!(content_end(&p, &|_, _| Some(true), &sound), 126.8);
    }

    #[test]
    fn ton_neben_das_video() {
        let v = MediaItem { path: "/x/v.mkv".into(), kind: Kind::Video, duration: 126.8, has_video: true, width: 1280, height: 720, ..Default::default() };
        let a = MediaItem { path: "/x/a.mka".into(), kind: Kind::Audio, duration: 126.83, has_audio: true, ..Default::default() };
        let m = MediaItem { path: "/x/musik.mp3".into(), kind: Kind::Audio, duration: 200.0, has_audio: true, ..Default::default() };
        for order in [vec![v.clone(), a.clone(), m.clone()], vec![a, v, m]] {
            let mut p = Project::default();
            place_all(&mut p, &order, 10.0);
            let s = |f: &str| p.clips.iter().find(|c| c.path == f).unwrap().start;
            assert_eq!((s("/x/v.mkv"), s("/x/a.mka")), (10.0, 10.0));
            assert!((s("/x/musik.mp3") - 136.8).abs() < 0.05);
        }
    }

    #[test]
    fn spaeter_systemton_rueckt_nach_vorn() {
        // Andres Aufnahme: 126,8 s lang, der Systemton kam am Ende auf einmal
        assert_eq!(fit_audio(126.8, 126.83, 126.8), (0.0, 126.8));
        assert_eq!(fit_audio(0.02, 126.8, 126.83), (0.02, 126.8));
        // Ton, der wirklich erst später einsetzt, bleibt dort
        assert_eq!(fit_audio(60.0, 66.0, 126.8), (60.0, 66.0));
        assert_eq!(fit_audio(126.8, 20.0, 126.8), (106.8, 20.0));
        assert_eq!(fit_audio(5.0, 9.0, 0.0), (5.0, 9.0));
    }

    #[test]
    fn stummer_systemton_ohne_spur() {
        let f = |n: &str| Some(crate::recorder::session::RecFile { path: n.into(), offset: 0.0 });
        let mut r = RecResult { mic: f("mic"), system: f("sys"), ..Default::default() };
        check_sound(&mut r, &|p| p == "mic");
        assert!(r.system.is_none() && r.mic.is_some() && r.notes.len() == 1);
    }
}
