//! Spracherkennung: gesprochener Text aus dem Ton, daraus Untertitel, Prüfliste und SRT/VTT.
//!
//! Erkannt wird mit whisper.cpp (eingebaut über whisper-rs) und dem Modell „large-v3-turbo-german“, ganz ohne
//! Netz. Nur das Modell wird einmal heruntergeladen (oder eine vorhandene Datei eingebunden).
//!
//! Ablauf: Jede Tondatei (meist `mikrofon.mka`) wird einmal erkannt und als `text/<name>.transkript.json` im
//! Projektordner abgelegt (Wörter mit Zeit in der Datei und Sicherheit). Die Wörter werden dann über die Clips
//! auf die Zeitleiste gelegt, so passen Untertitel auch nach dem Schneiden. Untertitel sind Elemente eines
//! Whiteboard-Abschnitts „Untertitel“ und lassen sich genauso bearbeiten.
use crate::model::{BoardItem, Clip, Kind, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Name von Spur und Abschnitt der Untertitel
pub const SUB_NAME: &str = "Untertitel";
/// Ordner im Projekt für Texte
pub const TEXT_DIR: &str = "text";
/// Wörter unter dieser Sicherheit kommen in die Prüfliste
pub const UNSURE_P: f32 = 0.45;

// ---------------------------------------------------------------------------------------------
// Modelle

pub struct ModelInfo {
    pub title: &'static str,
    pub detail: &'static str,
    /// Dateiname im Modellordner
    pub file: &'static str,
    pub url: &'static str,
    /// ungefähre Größe in Bytes (für den Fortschritt)
    pub bytes: u64,
}

pub const MODELS: [ModelInfo; 2] = [
    ModelInfo {
        title: "Deutsch, kompakt (empfohlen)",
        detail: "large-v3-turbo-german, 574 MB. Fast so genau wie die volle Fassung, schneller und sparsamer.",
        file: "ggml-large-v3-turbo-german-q5_0.bin",
        url: "https://huggingface.co/cstr/whisper-large-v3-turbo-german-ggml/resolve/main/ggml-model-q5_0.bin",
        bytes: 574_000_000,
    },
    ModelInfo {
        title: "Deutsch, volle Genauigkeit",
        detail: "large-v3-turbo-german, 1,6 GB. Etwas genauer, braucht mehr Speicher und Zeit.",
        file: "ggml-large-v3-turbo-german.bin",
        url: "https://huggingface.co/cstr/whisper-large-v3-turbo-german-ggml/resolve/main/ggml-model.bin",
        bytes: 1_620_000_000,
    },
];

/// Ordner für heruntergeladene Modelle: ~/.local/share/ws-video/modelle
pub fn model_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    base.join("ws-video").join("modelle")
}

/// Ist das eine Modelldatei von whisper.cpp? (beginnt mit „lmgg“ bzw. 0x67676d6c)
pub fn is_model(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut b = [0u8; 4];
    if f.read_exact(&mut b).is_err() { return false; }
    u32::from_le_bytes(b) == 0x6767_6d6c && f.metadata().map(|m| m.len() > 10_000_000).unwrap_or(false)
}

/// Das Modell, mit dem erkannt wird: das eingestellte (eingebundene) oder ein heruntergeladenes.
/// `WS_WHISPER_MODEL` geht vor (für Tests).
pub fn current_model() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WS_WHISPER_MODEL").map(PathBuf::from) { if p.is_file() { return Some(p); } }
    let s = crate::settings::Settings::load();
    if !s.speech_model.is_empty() {
        let p = PathBuf::from(&s.speech_model);
        if is_model(&p) { return Some(p); }
    }
    MODELS.iter().map(|m| model_dir().join(m.file)).find(|p| is_model(p))
}

/// Eine vorhandene Modelldatei einbinden (wird nicht kopiert, nur gemerkt)
pub fn adopt_model(path: &Path) -> Result<PathBuf, String> {
    if !is_model(path) { return Err("Das ist keine Modelldatei von whisper.cpp (ggml, .bin).".into()); }
    let mut s = crate::settings::Settings::load();
    s.speech_model = path.to_string_lossy().to_string();
    s.save();
    Ok(path.to_path_buf())
}

/// Herunterladen mit curl (setzt nach einem Abbruch fort). Läuft als eigener Vorgang.
pub struct Download {
    child: std::process::Child,
    part: PathBuf,
    target: PathBuf,
    bytes: u64,
}

impl Download {
    pub fn start(m: &ModelInfo) -> Result<Download, String> {
        let dir = model_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Ordner {} lässt sich nicht anlegen: {e}", dir.display()))?;
        let target = dir.join(m.file);
        let part = dir.join(format!("{}.teil", m.file));
        let child = std::process::Command::new("curl")
            .args(["-L", "--fail", "-sS", "--retry", "3", "-C", "-", "-o"]).arg(&part).arg(m.url)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped())
            .spawn().map_err(|e| format!("curl fehlt oder startet nicht ({e}). Bitte „sudo pacman -S curl“."))?;
        Ok(Download { child, part, target, bytes: m.bytes })
    }
    pub fn progress(&self) -> f64 {
        let have = std::fs::metadata(&self.part).map(|m| m.len()).unwrap_or(0);
        (have as f64 / self.bytes.max(1) as f64).min(0.999)
    }
    pub fn loaded_mb(&self) -> f64 { std::fs::metadata(&self.part).map(|m| m.len()).unwrap_or(0) as f64 / 1e6 }
    /// None = läuft noch
    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(st)) => {
                if st.success() && is_model(&self.part) {
                    if let Err(e) = std::fs::rename(&self.part, &self.target) { return Some(Err(e.to_string())); }
                    // ein heruntergeladenes Modell gilt ab jetzt (statt einer früher eingebundenen Datei)
                    let mut s = crate::settings::Settings::load();
                    s.speech_model = self.target.to_string_lossy().to_string();
                    s.save();
                    return Some(Ok(self.target.clone()));
                }
                let mut err = String::new();
                if let Some(mut e) = self.child.stderr.take() { use std::io::Read; let _ = e.read_to_string(&mut err); }
                let err = err.trim().to_string();
                Some(Err(if err.is_empty() { "Das Herunterladen ist fehlgeschlagen.".into() } else { format!("Das Herunterladen ist fehlgeschlagen: {err}") }))
            }
            Err(e) => Some(Err(e.to_string())),
        }
    }
    /// Abbrechen; der angefangene Teil bleibt liegen und wird beim nächsten Mal fortgesetzt
    pub fn cancel(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}

// ---------------------------------------------------------------------------------------------
// Erkennen

/// Ein erkanntes Wort. Zeiten in Sekunden (in der Tondatei oder, nach `timeline_words`, auf der Zeitleiste).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Word {
    pub w: String,
    pub a: f64,
    pub b: f64,
    /// Sicherheit 0..1
    pub p: f32,
}

/// Erkannter Text einer Tondatei
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Transcript {
    pub source: String,
    pub size: u64,
    pub mtime: u64,
    pub model: String,
    pub words: Vec<Word>,
}

fn file_stamp(path: &str) -> (u64, u64) {
    let m = std::fs::metadata(path).ok();
    let size = m.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    (size, mtime)
}

/// Ablage des erkannten Textes: <Projektordner>/text/<Name der Tondatei>.transkript.json
pub fn transcript_path(project_dir: &Path, source: &str) -> PathBuf {
    let stem = Path::new(source).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "ton".into());
    project_dir.join(TEXT_DIR).join(format!("{stem}.transkript.json"))
}

/// Gespeicherten Text laden, wenn er zur Datei (Größe, Zeit) und zum Modell passt
pub fn load_transcript(project_dir: &Path, source: &str, model: &str) -> Option<Transcript> {
    let t: Transcript = serde_json::from_str(&std::fs::read_to_string(transcript_path(project_dir, source)).ok()?).ok()?;
    let (size, mtime) = file_stamp(source);
    (t.source == source && t.size == size && t.mtime == mtime && (model.is_empty() || t.model == model)).then_some(t)
}

pub fn save_transcript(project_dir: &Path, t: &Transcript) -> std::io::Result<()> {
    let p = transcript_path(project_dir, &t.source);
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    std::fs::write(&p, serde_json::to_string_pretty(t).unwrap_or_default())?;
    // dazu lesbar als Text, eine Zeile je Satz mit Zeit
    let mut txt = String::new();
    for l in make_lines(&t.words, 90) { txt.push_str(&format!("[{}] {}\n", clock(l.a), l.text)); }
    std::fs::write(p.with_extension("").with_extension("txt"), txt)
}

fn clock(t: f64) -> String { let s = t.max(0.0) as u64; format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }

/// Ton einer Datei als 16 kHz mono (so will es Whisper)
pub fn decode_16k(path: &str, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    use gst::prelude::*;
    let desc = format!(
        "uridecodebin uri=\"{}\" caps=\"audio/x-raw\" expose-all-streams=false ! audioconvert ! audioresample ! audio/x-raw,format=F32LE,channels=1,rate=16000 ! appsink name=sink sync=false",
        crate::engine::path_uri(path)
    );
    let pipeline = gst::parse::launch(&desc).map_err(|e| e.to_string())?;
    let bin = pipeline.clone().downcast::<gst::Bin>().map_err(|_| "kein Bin".to_string())?;
    let sink = bin.by_name("sink").and_then(|s| s.downcast::<gst_app::AppSink>().ok()).ok_or("kein Ausgang")?;
    pipeline.set_state(gst::State::Playing).map_err(|_| format!("„{path}“ lässt sich nicht lesen"))?;
    let mut out: Vec<f32> = Vec::new();
    while let Ok(sample) = sink.pull_sample() {
        if cancel.load(Ordering::Relaxed) { break; }
        let Some(buf) = sample.buffer() else { continue };
        let Ok(map) = buf.map_readable() else { continue };
        out.extend(map.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    }
    let _ = pipeline.set_state(gst::State::Null);
    if cancel.load(Ordering::Relaxed) { return Err("abgebrochen".into()); }
    if out.is_empty() { return Err(format!("In „{}“ ist kein Ton.", Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())); }
    Ok(out)
}

/// Bekannte Einbildungen von Whisper in stillen Stellen (stammen aus Untertiteln im Trainingsmaterial)
fn is_hallucination(text: &str) -> bool {
    let t = text.to_lowercase();
    let t = t.trim();
    t.is_empty()
        || t.contains("untertitel im auftrag") || t.contains("untertitelung") || t.contains("amara.org")
        || (t.contains("untertitel") && (t.contains("zdf") || t.contains("ard") || t.contains("funk")))
        || t.contains("copyright") || t.starts_with("swr ") || t == "vielen dank." || t == "tschüss." || t == "..."
}

/// Höchstens die Hälfte der Prozessorkerne (etwa 50 % Last), damit der Rechner bedienbar bleibt.
/// `WS_WHISPER_THREADS` setzt die Zahl von Hand.
pub fn threads() -> usize {
    if let Some(n) = std::env::var("WS_WHISPER_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0) { return n; }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    (cores / 2).max(1)
}

extern "C" fn abort_cb(data: *mut std::ffi::c_void) -> bool {
    if data.is_null() { return false; }
    // SAFETY: zeigt auf das AtomicBool im Arc, den `transcribe` bis zum Ende festhält
    unsafe { (*(data as *const AtomicBool)).load(Ordering::Relaxed) }
}

/// Text erkennen. `prompt`: Fachwörter (aus dem Wörterbuch), damit Whisper sie richtig schreibt.
/// `progress` bekommt 0..100.
pub fn transcribe(model: &Path, pcm: &[f32], prompt: &str, progress: impl FnMut(i32) + 'static, cancel: Arc<AtomicBool>) -> Result<Vec<Word>, String> {
    use whisper_rs::{DtwMode, DtwModelPreset, FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};
    quiet_logs();
    let mut cp = WhisperContextParameters::default();
    // genaue Zeit je Wort (Ausrichtung über die Aufmerksamkeit, für large-v3-turbo vorgegeben)
    cp.dtw_parameters.mode = DtwMode::ModelPreset { model_preset: DtwModelPreset::LargeV3Turbo };
    cp.use_gpu(false);
    let ctx = WhisperContext::new_with_params(model, cp).map_err(|e| format!("Das Modell lässt sich nicht laden: {e}"))?;
    let mut state = ctx.create_state().map_err(|e| e.to_string())?;
    let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 3, patience: -1.0 });
    params.set_n_threads(threads() as i32);
    // niedrigere Priorität: Die Erkennung nimmt sich nur, was sonst frei ist (gilt auch für die Rechen-Threads,
    // die whisper.cpp von hier aus startet)
    // SAFETY: setzt nur die Priorität dieses Threads
    unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10); }
    params.set_language(Some("de"));
    params.set_translate(false);
    params.set_token_timestamps(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_nst(true);
    if !prompt.is_empty() { params.set_initial_prompt(prompt); }
    params.set_progress_callback_safe(progress);
    let flag = cancel.clone();
    // SAFETY: `flag` lebt bis nach `full`, der Rückruf liest nur das AtomicBool
    unsafe {
        params.set_abort_callback(Some(abort_cb));
        params.set_abort_callback_user_data(Arc::as_ptr(&flag) as *mut std::ffi::c_void);
    }
    let r = state.full(params, pcm);
    drop(flag);
    if cancel.load(Ordering::Relaxed) { return Err("abgebrochen".into()); }
    r.map_err(|e| format!("Die Erkennung ist fehlgeschlagen: {e}"))?;
    let eot = ctx.token_eot();
    let mut words: Vec<Word> = Vec::new();
    for seg in state.as_iter() {
        let text = seg.to_str_lossy().map(|s| s.to_string()).unwrap_or_default();
        if is_hallucination(&text) { continue; }
        let (s0, s1) = (seg.start_timestamp() as f64 / 100.0, seg.end_timestamp() as f64 / 100.0);
        let mut seg_words: Vec<(Vec<u8>, f64, f64, f32)> = Vec::new();
        let mut probs: Vec<f32> = Vec::new();
        for k in 0..seg.n_tokens() {
            let Some(tok) = seg.get_token(k) else { continue };
            if tok.token_id() >= eot { continue; }
            let d = tok.token_data();
            let bytes = tok.to_bytes().map(|b| b.to_vec()).unwrap_or_default();
            if bytes.is_empty() { continue; }
            probs.push(d.p);
            let t0 = if d.t_dtw >= 0 { d.t_dtw as f64 / 100.0 } else { d.t0 as f64 / 100.0 };
            let t1 = (d.t1 as f64 / 100.0).max(t0);
            let new_word = bytes[0] == b' ' || seg_words.is_empty();
            // Satzzeichen und Wortteile gehören zum Wort davor
            if new_word && !(bytes.iter().all(|c| c.is_ascii_punctuation()) && !seg_words.is_empty()) {
                seg_words.push((bytes, t0, t1, d.p));
            } else if let Some(w) = seg_words.last_mut() {
                w.0.extend_from_slice(&bytes);
                w.2 = w.2.max(t1);
                if bytes.iter().any(|c| c.is_ascii_alphanumeric() || *c >= 0x80) { w.3 = w.3.min(d.p); }
            }
        }
        // Stille, in die nur etwas „hineingehört“ wurde: verwerfen
        let avg = if probs.is_empty() { 0.0 } else { probs.iter().sum::<f32>() / probs.len() as f32 };
        if seg.no_speech_probability() > 0.6 && avg < 0.5 { continue; }
        for (b, a, e, p) in seg_words {
            let w = String::from_utf8_lossy(&b).trim().to_string();
            if w.is_empty() { continue; }
            let a = a.clamp(s0, s1.max(s0));
            words.push(Word { w, a, b: e.clamp(a, s1.max(a)), p });
        }
    }
    // Zeiten aufsteigend und ohne Überlappung
    for i in 1..words.len() {
        if words[i].a < words[i - 1].a { words[i].a = words[i - 1].a; }
        if words[i - 1].b > words[i].a { words[i - 1].b = words[i].a; }
    }
    for w in words.iter_mut() { if w.b < w.a + 0.05 { w.b = w.a + 0.05; } }
    Ok(words)
}

fn quiet_logs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        unsafe extern "C" fn sink(_l: u32, _t: *const std::os::raw::c_char, _d: *mut std::ffi::c_void) {}
        if std::env::var_os("WS_DEBUG").is_none() {
            // SAFETY: eine Funktion ohne Wirkung als Ausgabe der Meldungen von whisper.cpp und ggml
            unsafe {
                whisper_rs_sys::whisper_log_set(Some(sink), std::ptr::null_mut());
                whisper_rs_sys::ggml_log_set(Some(sink), std::ptr::null_mut());
            }
        }
    });
}

/// Eine Tondatei erkennen oder den gespeicherten Text nehmen. `stage` meldet (Abschnitt, 0..1).
pub fn transcribe_file(project_dir: &Path, source: &str, model: &Path, prompt: &str, stage: Arc<dyn Fn(&str, f64) + Send + Sync>, cancel: Arc<AtomicBool>) -> Result<Transcript, String> {
    let mname = model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let key = format!("{mname}|{prompt}");
    if let Some(t) = load_transcript(project_dir, source, &key) { return Ok(t); }
    let name = Path::new(source).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    stage(&format!("Ton von „{name}“ wird gelesen …"), 0.0);
    let pcm = decode_16k(source, &cancel)?;
    let secs = pcm.len() as f64 / 16000.0;
    stage(&format!("Text wird erkannt ({} Ton) …", crate::model::format_dur(secs)), 0.0);
    let st = stage.clone();
    let words = transcribe(model, &pcm, prompt, move |p| st("", p as f64 / 100.0), cancel)?;
    let (size, mtime) = file_stamp(source);
    let t = Transcript { source: source.to_string(), size, mtime, model: key, words };
    if let Err(e) = save_transcript(project_dir, &t) { eprintln!("ws-video: Text nicht gespeichert: {e}"); }
    Ok(t)
}

// ---------------------------------------------------------------------------------------------
// Auf die Zeitleiste

/// Welche Tondateien erkannt werden: die der ausgewählten Clips, sonst das Mikrofon, sonst aller Ton außer dem
/// Systemton.
pub fn sources(p: &Project, sel: &[u64]) -> Vec<String> {
    let is = |c: &Clip, n: &str| Path::new(&c.path).file_name().map(|f| f.to_string_lossy().to_lowercase().contains(n)).unwrap_or(false);
    let pick = |f: &dyn Fn(&Clip) -> bool| {
        let mut v: Vec<String> = Vec::new();
        for c in p.clips.iter().filter(|c| c.carries_audio() && f(c)) { if !v.contains(&c.path) { v.push(c.path.clone()); } }
        v
    };
    let chosen = pick(&|c| sel.contains(&c.id));
    if !chosen.is_empty() { return chosen; }
    let chosen = pick(&|c| !c.muted && is(c, "mikrofon"));
    if !chosen.is_empty() { return chosen; }
    pick(&|c| !c.muted && !is(c, "systemton"))
}

/// Wörter der Tondateien auf die Zeitleiste legen: nur was in einem Clip zu hören ist, an dessen Stelle
pub fn timeline_words(p: &Project, transcripts: &[Transcript]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    for c in p.clips.iter().filter(|c| c.carries_audio() && !c.muted) {
        let Some(t) = transcripts.iter().find(|t| t.source == c.path) else { continue };
        let (from, to) = (c.inpoint, c.inpoint + c.duration);
        for w in t.words.iter() {
            let mid = (w.a + w.b) / 2.0;
            if mid < from || mid >= to { continue; }
            out.push(Word { w: w.w.clone(), a: c.start + (w.a.max(from) - from), b: c.start + (w.b.min(to) - from), p: w.p });
        }
    }
    out.sort_by(|a, b| a.a.total_cmp(&b.a));
    out.dedup_by(|b, a| a.w == b.w && (a.a - b.a).abs() < 0.05);
    out
}

/// Eine Untertitel-Zeile
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub a: f64,
    pub b: f64,
    pub text: String,
    /// Wörter, bei denen die Erkennung unsicher war
    pub unsure: Vec<String>,
}

/// Wort ohne Satzzeichen am Rand
pub fn bare(w: &str) -> &str { w.trim_matches(|c: char| !c.is_alphanumeric()) }

/// Wörter zu Zeilen fassen: höchstens `max_chars` Zeichen, neue Zeile nach einer Pause oder einem Satzende,
/// höchstens 6 Sekunden. Eine Zeile bleibt kurz stehen, aber nie über die nächste hinaus.
pub fn make_lines(words: &[Word], max_chars: usize) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut cur: Vec<&Word> = Vec::new();
    let flush = |cur: &mut Vec<&Word>, lines: &mut Vec<Line>| {
        if cur.is_empty() { return; }
        let text = cur.iter().map(|w| w.w.as_str()).collect::<Vec<_>>().join(" ");
        let mut unsure: Vec<String> = cur.iter().filter(|w| w.p < UNSURE_P && !bare(&w.w).is_empty()).map(|w| bare(&w.w).to_string()).collect();
        unsure.dedup();
        lines.push(Line { a: cur[0].a, b: cur[cur.len() - 1].b, text, unsure });
        cur.clear();
    };
    for w in words {
        if let Some(last) = cur.last() {
            let len: usize = cur.iter().map(|x| x.w.chars().count() + 1).sum::<usize>() + w.w.chars().count();
            let sentence_end = last.w.ends_with(['.', '?', '!']);
            let comma = last.w.ends_with([',', ';', ':']);
            let gap = w.a - last.b;
            let long = w.b - cur[0].a > 6.0;
            if len > max_chars || gap > 0.7 || long || (sentence_end && len > max_chars / 3) || (comma && len > max_chars * 2 / 3) { flush(&mut cur, &mut lines); }
        }
        cur.push(w);
    }
    flush(&mut cur, &mut lines);
    // Standzeit: 0,4 s nachhalten, mindestens 0,9 s, nie über den Beginn der nächsten Zeile
    let n = lines.len();
    for i in 0..n {
        let next = if i + 1 < n { lines[i + 1].a - 0.04 } else { f64::INFINITY };
        let want = (lines[i].b + 0.4).max(lines[i].a + 0.9);
        lines[i].b = want.min(next).max(lines[i].a + 0.1);
    }
    lines
}

/// Ist das ein Untertitel-Abschnitt?
pub fn is_sub_clip(c: &Clip) -> bool { c.kind == Kind::Board && c.name == SUB_NAME }

/// Zustand eines Untertitels (Whiteboard-Text, unten in der Mitte)
pub fn sub_state(text: &str, unsure: &[String]) -> Value {
    let mut v = json!({
        "type": "text", "sub": true, "anchor": "bc", "pos": [0.5, 0.93], "text": text,
        "size": 0.042, "color": "#ffffff", "fill": "#000000b8"
    });
    if !unsure.is_empty() { v["unsure"] = json!(unsure); }
    v
}

/// Untertitel ins Projekt: ein Whiteboard-Abschnitt „Untertitel“ auf einer eigenen Spur ganz oben, jede Zeile
/// ein Element. Vorhandene Untertitel werden ersetzt. Gibt die ID des Abschnitts zurück.
pub fn put_subtitles(p: &mut Project, lines: &[Line]) -> Option<u64> {
    let old_tracks: Vec<u64> = p.clips.iter().filter(|c| is_sub_clip(c)).map(|c| c.track).collect();
    p.clips.retain(|c| !is_sub_clip(c));
    for t in old_tracks { if !p.clips.iter().any(|c| c.track == t) { p.tracks.retain(|x| x.id != t); } }
    if lines.is_empty() { return None; }
    let end = p.duration().max(lines.iter().map(|l| l.b).fold(0.0, f64::max));
    let track = p.add_track(SUB_NAME);
    let id = p.new_id();
    let board = lines.iter().enumerate().map(|(i, l)| BoardItem {
        id: format!("u{}", i + 1),
        t: r4(l.a),
        until: Some(r4(l.b)),
        state: sub_state(&l.text, &l.unsure),
        ..Default::default()
    }).collect();
    p.clips.push(Clip {
        id, track, kind: Kind::Board, name: SUB_NAME.into(),
        start: 0.0, duration: end, x: 0.0, y: 0.0, w: p.width as f64, h: p.height as f64, board, ..Default::default()
    });
    Some(id)
}

fn r4(v: f64) -> f64 { (v * 10000.0).round() / 10000.0 }

/// Untertitel des Projekts: (Beginn, Ende, Text) auf der Zeitleiste
pub fn subtitle_lines(p: &Project) -> Vec<(f64, f64, String)> {
    let mut out = Vec::new();
    for c in p.clips.iter().filter(|c| is_sub_clip(c)) {
        if p.track(c.track).map(|t| t.hidden).unwrap_or(false) { continue; }
        for it in c.board.iter().filter(|i| !i.off) {
            let (a, b) = (crate::annot::board_item_time(c, it), crate::annot::board_item_end(c, it));
            let text = it.state.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
            if b > a && !text.is_empty() { out.push((c.start + a, c.start + b, text)); }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn stamp(t: f64, sep: char) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{sep}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// SRT (für YouTube und die meisten Programme)
pub fn to_srt(lines: &[(f64, f64, String)]) -> String {
    lines.iter().enumerate().map(|(i, (a, b, t))| format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(*a, ','), stamp(*b, ','), t)).collect()
}

/// WebVTT (für Webseiten)
pub fn to_vtt(lines: &[(f64, f64, String)]) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for (a, b, t) in lines { s.push_str(&format!("{} --> {}\n{}\n\n", stamp(*a, '.'), stamp(*b, '.'), t)); }
    s
}

// ---------------------------------------------------------------------------------------------
// Wörterbuch und Prüfliste

/// ~/.config/ws-video/woerterbuch.txt, ein Begriff je Zeile
pub fn dict_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("ws-video").join("woerterbuch.txt")
}

pub const DICT_START: &str = "# Wörterbuch für die Spracherkennung: ein Begriff je Zeile, genau so geschrieben, wie er im Text stehen soll.\n# Zeilen mit # sind Notizen.\nWS.Video\nWinkelmann.Software\nOmarchy\nHyprland\nWayland\nLinux\nGitHub\nClaude\nWhiteboard\n";

pub fn load_dict() -> Vec<String> {
    let text = std::fs::read_to_string(dict_path()).unwrap_or_else(|_| DICT_START.to_string());
    parse_dict(&text)
}

pub fn parse_dict(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.to_string()).collect();
    v.dedup();
    v
}

pub fn dict_text() -> String { std::fs::read_to_string(dict_path()).unwrap_or_else(|_| DICT_START.to_string()) }

pub fn save_dict_text(text: &str) -> std::io::Result<()> {
    let p = dict_path();
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    std::fs::write(p, text)
}

pub fn add_to_dict(word: &str) -> std::io::Result<()> {
    let w = word.trim();
    if w.is_empty() || load_dict().iter().any(|x| x == w) { return Ok(()); }
    let mut t = dict_text();
    if !t.ends_with('\n') { t.push('\n'); }
    t.push_str(w);
    t.push('\n');
    save_dict_text(&t)
}

/// Fachwörter als Vorgabe für Whisper (höchstens etwa 200 Zeichen, sonst verdrängen sie den Zusammenhang)
pub fn prompt(dict: &[String]) -> String {
    let mut s = String::new();
    for d in dict {
        if s.len() + d.len() > 200 { break; }
        if !s.is_empty() { s.push_str(", "); }
        s.push_str(d);
    }
    if s.is_empty() { s } else { format!("Begriffe: {s}.") }
}

/// Zum Vergleichen: klein, Umlaute ausgeschrieben, nur Buchstaben und Ziffern
fn norm(s: &str) -> String {
    let mut o = String::new();
    for c in s.to_lowercase().chars() {
        match c {
            'ä' => o.push_str("ae"), 'ö' => o.push_str("oe"), 'ü' => o.push_str("ue"), 'ß' => o.push_str("ss"),
            c if c.is_alphanumeric() => o.push(c),
            _ => {}
        }
    }
    o
}

fn lev(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Begriff aus dem Wörterbuch, den `word` vermutlich meint (anders geschrieben oder leicht verhört)
pub fn dict_suggest(word: &str, dict: &[String]) -> Option<String> {
    let w = bare(word);
    let nw = norm(w);
    if nw.chars().count() < 4 { return None; }
    let mut best: Option<(usize, &String)> = None;
    for d in dict {
        if d == w { return None; }
        let nd = norm(d);
        if nd.is_empty() { continue; }
        let dist = lev(&nw, &nd);
        // erlaubt: gleiche Buchstaben (nur Schreibweise), sonst etwa ein Fehler je vier Buchstaben
        let allowed = (nd.chars().count().max(nw.chars().count()) / 4).max(1);
        if dist <= allowed && best.map(|b| dist < b.0).unwrap_or(true) { best = Some((dist, d)); }
    }
    best.map(|b| b.1.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reason { Unsure, Dict }

/// Eine Stelle zur Prüfung
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub clip: u64,
    pub item: String,
    /// so steht es im Text (ein Wort oder zwei, die zusammengehören)
    pub word: String,
    pub suggestion: Option<String>,
    pub reason: Reason,
    /// Zeit auf der Zeitleiste
    pub t: f64,
    pub text: String,
}

fn str_list(st: &Value, key: &str) -> Vec<String> {
    st.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default()
}

/// Prüfliste aller Untertitel: unsichere Wörter und Wörter, die einem Begriff im Wörterbuch ähneln.
/// Was du als richtig bestätigt hast („ok“), kommt nicht wieder.
pub fn review(p: &Project, dict: &[String]) -> Vec<Finding> {
    let mut out = Vec::new();
    for c in p.clips.iter().filter(|c| is_sub_clip(c)) {
        let mut items: Vec<&BoardItem> = c.board.iter().filter(|i| !i.off).collect();
        items.sort_by(|a, b| a.t.total_cmp(&b.t));
        for it in items {
            let text = it.state.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let ok = str_list(&it.state, "ok");
            let unsure = str_list(&it.state, "unsure");
            let t = c.start + crate::annot::board_item_time(c, it);
            let toks: Vec<&str> = text.split_whitespace().collect();
            let mut seen: Vec<String> = Vec::new();
            let mut k = 0;
            while k < toks.len() {
                let w = bare(toks[k]);
                if w.is_empty() || ok.iter().any(|o| o == w) { k += 1; continue; }
                // zwei Wörter, die ein Begriff sind („Hyper Land“ → „Hyprland“)
                if k + 1 < toks.len() {
                    let pair = format!("{} {}", w, bare(toks[k + 1]));
                    let joined = format!("{}{}", w, bare(toks[k + 1]));
                    if !ok.contains(&pair) {
                        if let Some(s) = dict_suggest(&joined, dict).filter(|s| norm(s) == norm(&joined) || !dict.iter().any(|d| d == w)) {
                            if dict_suggest(w, dict).is_none() && !dict.iter().any(|d| d == w) {
                                out.push(Finding { clip: c.id, item: it.id.clone(), word: pair.clone(), suggestion: Some(s), reason: Reason::Dict, t, text: text.clone() });
                                seen.push(pair);
                                k += 2;
                                continue;
                            }
                        }
                    }
                }
                if let Some(s) = dict_suggest(w, dict) {
                    out.push(Finding { clip: c.id, item: it.id.clone(), word: w.to_string(), suggestion: Some(s), reason: Reason::Dict, t, text: text.clone() });
                    seen.push(w.to_string());
                } else if unsure.iter().any(|u| u == w) && !seen.iter().any(|s| s == w) {
                    out.push(Finding { clip: c.id, item: it.id.clone(), word: w.to_string(), suggestion: None, reason: Reason::Unsure, t, text: text.clone() });
                    seen.push(w.to_string());
                }
                k += 1;
            }
        }
    }
    out
}

/// `word` (ganzes Wort, das erste Vorkommen) im Text durch `new` ersetzen
pub fn replace_word(text: &str, word: &str, new: &str) -> String {
    let mut search = 0;
    while let Some(off) = text[search..].find(word) {
        let i = search + off;
        let j = i + word.len();
        let before_ok = text[..i].chars().next_back().map(|c| !c.is_alphanumeric()).unwrap_or(true);
        let after_ok = text[j..].chars().next().map(|c| !c.is_alphanumeric()).unwrap_or(true);
        if before_ok && after_ok { return format!("{}{}{}", &text[..i], new, &text[j..]); }
        search = j;
    }
    text.to_string()
}

/// Prüfstelle erledigen: `new` = Some(Text) ersetzt das Wort, None bestätigt es als richtig
pub fn resolve(p: &mut Project, f: &Finding, new: Option<&str>) {
    let Some(c) = p.clip_mut(f.clip) else { return };
    let Some(it) = c.board.iter_mut().find(|i| i.id == f.item) else { return };
    let Some(o) = it.state.as_object_mut() else { return };
    match new {
        Some(n) if n.trim() != f.word => {
            let text = o.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
            o.insert("text".into(), json!(replace_word(&text, &f.word, n.trim())));
            // das neue Wort gilt als geprüft
            let mut ok = str_list(&Value::Object(o.clone()), "ok");
            for w in n.split_whitespace() { let w = bare(w).to_string(); if !w.is_empty() && !ok.contains(&w) { ok.push(w); } }
            o.insert("ok".into(), json!(ok));
        }
        _ => {
            let mut ok = str_list(&Value::Object(o.clone()), "ok");
            if !ok.contains(&f.word) { ok.push(f.word.clone()); }
            o.insert("ok".into(), json!(ok));
        }
    }
    let left: Vec<String> = str_list(&Value::Object(o.clone()), "unsure").into_iter().filter(|u| u != &f.word && !f.word.split(' ').any(|x| x == u)).collect();
    if left.is_empty() { o.remove("unsure"); } else { o.insert("unsure".into(), json!(left)); }
}

/// Ganze Sätze: (Beginn des ersten Worts, Satz)
pub fn sentences(words: &[Word]) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    let mut cur: Vec<&Word> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        // Satzende, oder eine lange Pause ohne Satzzeichen
        let pause = words.get(i + 1).map(|n| n.a - w.b > 1.5).unwrap_or(true);
        cur.push(w);
        if w.w.ends_with(['.', '?', '!']) || pause {
            out.push((cur[0].a, cur.iter().map(|x| x.w.as_str()).collect::<Vec<_>>().join(" ")));
            cur.clear();
        }
    }
    out
}

/// Wörter der Untertitel (mit deinen Korrekturen) zurück in die Zeit der Tondatei `source`, z. B. für die
/// Schritt-Anleitung. Je Zeile werden die Wörter gleichmäßig über ihre Dauer verteilt.
pub fn words_from_subtitles(p: &Project, source: &str) -> Vec<Word> {
    let mut out = Vec::new();
    for (a, b, text) in subtitle_lines(p) {
        let Some(c) = p.clips.iter().find(|c| c.carries_audio() && c.path == source && a >= c.start - 1e-6 && a < c.end()) else { continue };
        let toks: Vec<&str> = text.split_whitespace().collect();
        let n = toks.len().max(1) as f64;
        let (sa, sb) = (c.source_time(a), c.source_time(b.min(c.end())));
        for (k, t) in toks.iter().enumerate() {
            let x = sa + (sb - sa) * k as f64 / n;
            out.push(Word { w: t.to_string(), a: x, b: x + (sb - sa) / n, p: 1.0 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn w(s: &str, a: f64, b: f64, p: f32) -> Word { Word { w: s.into(), a, b, p } }

    #[test]
    fn zeilen() {
        let words = vec![
            w("Hallo", 0.0, 0.4, 0.9), w("und", 0.45, 0.6, 0.9), w("willkommen.", 0.6, 1.1, 0.9),
            w("Heute", 1.2, 1.5, 0.9), w("zeige", 1.5, 1.8, 0.3), w("ich", 1.8, 1.9, 0.9), w("euch", 1.9, 2.1, 0.9),
            w("Hyprland.", 3.5, 4.0, 0.9),
        ];
        let l = make_lines(&words, 42);
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l[0].text, "Hallo und willkommen.");
        assert_eq!(l[1].text, "Heute zeige ich euch");
        assert_eq!(l[1].unsure, vec!["zeige".to_string()]);
        assert!(l[0].b <= l[1].a);
        assert!((l[1].b - 2.5).abs() < 1e-9);
    }

    #[test]
    fn woerterbuch() {
        let d = parse_dict(DICT_START);
        assert_eq!(dict_suggest("Hyperland", &d).as_deref(), Some("Hyprland"));
        assert_eq!(dict_suggest("hyprland,", &d).as_deref(), Some("Hyprland"));
        assert_eq!(dict_suggest("Hyprland", &d), None);
        assert_eq!(dict_suggest("Haus", &d), None);
        assert_eq!(dict_suggest("Omarchi", &d).as_deref(), Some("Omarchy"));
        assert!(prompt(&d).starts_with("Begriffe: WS.Video, "));
    }

    #[test]
    fn pruefen_und_erledigen() {
        let mut p = Project::default();
        p.width = 1920; p.height = 1080;
        let lines = vec![
            Line { a: 1.0, b: 2.0, text: "Ich starte Hyper Land jetzt".into(), unsure: vec![] },
            Line { a: 2.0, b: 3.0, text: "Das ist Omarchi auf dem Rechner".into(), unsure: vec!["Rechner".into()] },
        ];
        let id = put_subtitles(&mut p, &lines).unwrap();
        let d = parse_dict(DICT_START);
        let f = review(&p, &d);
        assert_eq!(f.len(), 3, "{f:?}");
        assert_eq!(f[0].word, "Hyper Land");
        assert_eq!(f[0].suggestion.as_deref(), Some("Hyprland"));
        assert_eq!(f[1].word, "Omarchi");
        assert_eq!(f[2].reason, Reason::Unsure);
        resolve(&mut p, &f[0], Some("Hyprland"));
        resolve(&mut p, &f[2], None);
        let c = p.clip(id).unwrap();
        assert_eq!(c.board[0].state["text"], "Ich starte Hyprland jetzt");
        assert!(c.board[1].state.get("unsure").is_none());
        let f2 = review(&p, &d);
        assert_eq!(f2.len(), 1);
        // noch einmal anlegen ersetzt, statt zu verdoppeln
        put_subtitles(&mut p, &lines);
        assert_eq!(p.clips.iter().filter(|c| is_sub_clip(c)).count(), 1);
        assert_eq!(p.tracks.iter().filter(|t| t.name == SUB_NAME).count(), 1);
        let srt = to_srt(&subtitle_lines(&p));
        assert!(srt.starts_with("1\n00:00:01,000 --> 00:00:02,000\nIch starte Hyper Land jetzt\n\n2\n"), "{srt}");
        assert!(to_vtt(&subtitle_lines(&p)).starts_with("WEBVTT\n\n00:00:01.000 --> "));
    }

    #[test]
    fn schnitt_verschiebt_woerter() {
        let mut p = Project::default();
        let tr = p.add_track("Mikrofon");
        // Clip zeigt die Quelle ab 10 s an Stelle 2 s, 5 s lang
        p.clips.push(Clip { id: 99, track: tr, kind: Kind::Audio, path: "/x/mikrofon.mka".into(), has_audio: true, start: 2.0, inpoint: 10.0, duration: 5.0, ..Default::default() });
        let t = Transcript { source: "/x/mikrofon.mka".into(), words: vec![w("weg", 3.0, 3.5, 1.0), w("da", 11.0, 11.5, 1.0), w("auch", 14.0, 14.4, 1.0), w("raus", 16.0, 16.3, 1.0)], ..Default::default() };
        let tw = timeline_words(&p, &[t]);
        assert_eq!(tw.iter().map(|w| w.w.as_str()).collect::<Vec<_>>(), vec!["da", "auch"]);
        assert!((tw[0].a - 3.0).abs() < 1e-9);
        assert_eq!(sources(&p, &[]), vec!["/x/mikrofon.mka".to_string()]);
    }

    #[test]
    fn ersetzen_ganzer_woerter() {
        assert_eq!(replace_word("Haus und Hausmeister", "Haus", "Heim"), "Heim und Hausmeister");
        assert_eq!(replace_word("im Hausmeister Haus.", "Haus", "Heim"), "im Hausmeister Heim.");
        assert!(!is_hallucination("Hallo zusammen"));
        assert!(is_hallucination("Untertitel im Auftrag des ZDF, 2021"));
        let s = sentences(&[w("Hallo.", 0.0, 0.5, 1.0), w("Jetzt", 1.0, 1.2, 1.0), w("klicken", 1.2, 1.5, 1.0), w("ohne", 4.0, 4.2, 1.0), w("Punkt", 4.2, 4.5, 1.0)]);
        assert_eq!(s, vec![(0.0, "Hallo.".to_string()), (1.0, "Jetzt klicken".to_string()), (4.0, "ohne Punkt".to_string())]);
    }
}
