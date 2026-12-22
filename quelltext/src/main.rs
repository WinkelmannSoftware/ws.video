// Windows: kein schwarzes Konsolenfenster neben dem Programm (Befehle schreiben trotzdem in die Konsole, siehe plattform::init)
#![cfg_attr(windows, windows_subsystem = "windows")]
mod annot;
mod anleitung;
mod audiofx;
mod bericht;
mod crashlog;
mod cursordata;
mod elements;
mod engine;
mod model;
mod fonts;
mod ki;
mod kuerzel;
mod ops;
mod plattform;
mod recorder;
mod selbst;
mod settings;
mod sop;
mod sprache;
mod ui;
mod whiteboard;
mod wsrec;

use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "app.wsvideo.WSVideo";

fn main() -> anyhow::Result<()> {
    plattform::init();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--whiteboard-ebene").unwrap_or(false) {
        // Zeichenebene während der Aufnahme (eigener Prozess, siehe whiteboard.rs)
        std::process::exit(whiteboard::run(&args[2..]));
    }
    engine::init()?;
    if args.len() >= 4 && args[1] == "--render" {
        fonts::add_handwriting();
        // ws-video --render projekt.wsvideo ausgabe.mp4 [höhe] [h264|hevc|av1] [soft]
        // auch ein wsrec-Paket (Aufnahme aus WS Remote) lässt sich direkt ausgeben
        let p = match wsrec::package_dir(std::path::Path::new(&args[2])) {
            Some(d) => { annot::set_card_base(&d.join(wsrec::PROJECT_DIR)); wsrec::open_package(&d)?.0 }
            None => {
                if let Some(d) = std::fs::canonicalize(&args[2]).ok().and_then(|f| f.parent().map(|d| d.to_path_buf())) { annot::set_card_base(&d); }
                model::Project::load(std::path::Path::new(&args[2]))?
            }
        };
        // Karten mit Bildern: Höhe erst jetzt bestimmbar (Pfade relativ zum Projekt)
        let mut p = p;
        for c in p.clips.iter_mut() { annot::fit_text_height(c); }
        ops::sync_connections(&mut p);
        let fixed = ops::repair_lengths(&mut p, &engine::checked_duration);
        if !fixed.is_empty() { println!("{}", ops::repair_note(&fixed)); }
        let height = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(p.height);
        let codec = match args.get(5).map(|s| s.as_str()) { Some("hevc") => engine::Codec::Hevc, Some("av1") => engine::Codec::Av1, _ => engine::Codec::H264 };
        let hardware = args.get(6).map(|s| s != "soft").unwrap_or(true);
        // GStreamer braucht einen vollständigen Pfad
        let out = std::path::Path::new(&args[3]);
        let out = if out.is_absolute() { out.to_path_buf() } else { std::env::current_dir()?.join(out) };
        let out_s = out.to_string_lossy().to_string();
        let job = engine::ExportJob::start(&p, &engine::ExportOpts { path: out_s.clone(), height, codec, hardware, quality: 1 })?;
        println!("Encoder: {} (GPU: {})", job.encoder, job.on_gpu);
        let t0 = std::time::Instant::now();
        loop {
            match job.poll() {
                Some(Ok(())) => {
                    println!("fertig in {:.1} s", t0.elapsed().as_secs_f64());
                    if let Ok(Some(f)) = ops::write_chapters(&p, &out) { println!("Kapitel: {}", f.display()); }
                    let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    if let Ok(Some(f)) = ops::write_board(&p, &out, &stem) { println!("Projektkarten: {}", f.display()); }
                    break;
                }
                Some(Err(e)) => { anyhow::bail!("Export fehlgeschlagen: {e}"); }
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--text-erkennen" {
        // ws-video --text-erkennen projekt.wsvideo: Sprache erkennen, Untertitel ins Projekt, Prüfliste ausgeben
        let path = std::fs::canonicalize(&args[2])?;
        let path = path.as_path();
        let mut p = model::Project::load(path)?;
        let model = sprache::current_model().ok_or_else(|| anyhow::anyhow!("Kein Sprachmodell. Erst: ws-video --sprachmodell-laden"))?;
        let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let dict = sprache::load_dict();
        let prompt = sprache::prompt(&dict);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut ts = Vec::new();
        let t0 = std::time::Instant::now();
        for (src, wa, wb) in sprache::source_windows(&p, &sprache::sources(&p, &[]), sprache::work_range(&p, p.speech_range)) {
            let stage: std::sync::Arc<dyn Fn(&str, f64) + Send + Sync> = std::sync::Arc::new(|s: &str, f: f64| { if !s.is_empty() { println!("{s}"); } else if (f * 100.0) as i32 % 10 == 0 { eprint!("\r{:.0} %", f * 100.0); } });
            ts.push(sprache::transcribe_file(&dir, &src, (wa, wb), &model, &prompt, stage, cancel.clone()).map_err(|e| anyhow::anyhow!(e))?);
        }
        eprintln!();
        let lines = sprache::make_lines(&sprache::timeline_words_in(&p, &ts, sprache::work_range(&p, p.speech_range)), 42);
        let range = sprache::work_range(&p, p.speech_range);
        sprache::put_subtitles_in(&mut p, &lines, range);
        p.save(path)?;
        if let Some(mic) = ts.iter().find(|t| t.source.ends_with("mikrofon.mka")) {
            if let Ok(Some(f)) = anleitung::with_speech(&dir, &mic.words, None) { println!("Anleitung mit Text: {}", f.display()); }
        }
        println!("fertig in {:.1} s: {} Untertitel", t0.elapsed().as_secs_f64(), lines.len());
        for l in &lines { println!("  {:>7.2}–{:<7.2} {}", l.a, l.b, l.text); }
        for f in sprache::review(&p, &dict) { println!("Prüfen bei {:.1} s: „{}“ {}", f.t, f.word, f.suggestion.map(|s| format!("→ „{s}“")).unwrap_or_else(|| "(unsicher)".into())); }
        return Ok(());
    }
    if args.len() >= 2 && args[1] == "--nachts" {
        // vorgemerkte Texterkennung (vom systemd-Zeitgeber um 2 Uhr gestartet)
        let (ok, bad) = sprache::run_night(&|s| println!("{s}"));
        println!("Nachtlauf: {ok} erledigt, {bad} mit Fehler");
        return Ok(());
    }
    if args.len() >= 3 && (args[1] == "--text-md" || args[1] == "--vorschlaege" || args[1] == "--artikel") {
        // ws-video --text-md projekt.wsvideo: gesprochenen Text als Markdown speichern
        // ws-video --vorschlaege projekt.wsvideo [suche]: dazu Titel, Beschreibungen und Vorschaubilder von der lokalen KI
        let path = std::fs::canonicalize(&args[2])?;
        let p = model::Project::load(&path)?;
        let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        if args[1] == "--artikel" {
            match ki::run_article(&p, &dir, &settings::Settings::load().ai_model, &|s| println!("{s}")) {
                Ok(r) => {
                    if let Some(f) = &r.article { println!("Artikel:   {} ({} Bilder)", f.display(), r.images); }
                    println!("Anfrage:   {}", r.request.display());
                    if !r.note.is_empty() { println!("{}", r.note); }
                }
                Err(e) => { eprintln!("Fehler: {e}"); std::process::exit(1); }
            }
            return Ok(());
        }
        if args[1] == "--text-md" {
            match ki::write_transcript(&p, &dir) { Ok(f) => println!("{}", f.display()), Err(e) => { eprintln!("{e}"); std::process::exit(1); } }
            return Ok(());
        }
        let search = args.get(3).map(|a| a == "suche").unwrap_or(false);
        match ki::run(&p, &dir, search, &settings::Settings::load().ai_model, &|s| println!("{s}")) {
            Ok(r) => {
                println!("Text:      {}", r.text_md.display());
                println!("Anfrage:   {}", r.request.display());
                if let Some(f) = &r.suggestions { println!("Vorschläge ({}): {}", r.model.clone().unwrap_or_default(), f.display()); }
                for t in &r.thumbs { println!("Bild:      {}", t.display()); }
                if !r.note.is_empty() { println!("{}", r.note); }
            }
            Err(e) => { eprintln!("Fehler: {e}"); std::process::exit(1); }
        }
        return Ok(());
    }
    if args.len() >= 4 && args[1] == "--untertitel-export" {
        // ws-video --untertitel-export projekt.wsvideo ziel.srt|ziel.vtt
        let p = model::Project::load(std::path::Path::new(&args[2]))?;
        let lines = sprache::subtitle_lines(&p);
        let text = if args[3].ends_with(".vtt") { sprache::to_vtt(&lines) } else { sprache::to_srt(&lines) };
        std::fs::write(&args[3], text)?;
        println!("{} Untertitel: {}", lines.len(), args[3]);
        return Ok(());
    }
    if args.len() >= 2 && args[1] == "--sprachmodell-laden" {
        // ws-video --sprachmodell-laden [voll]
        let m = &sprache::MODELS[if args.get(2).map(|a| a == "voll").unwrap_or(false) { 1 } else { 0 }];
        println!("Lade {} nach {} …", m.title, sprache::model_dir().display());
        let mut d = sprache::Download::start(m).map_err(|e| anyhow::anyhow!(e))?;
        loop {
            if let Some(r) = d.poll() { eprintln!(); let f = r.map_err(|e| anyhow::anyhow!(e))?; println!("fertig: {}", f.display()); break; }
            eprint!("\r{:.0} von {:.0} MB", d.loaded_mb(), m.bytes as f64 / 1e6);
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        return Ok(());
    }
    if args.len() >= 4 && args[1] == "--ton-export" {
        // ws-video --ton-export projekt.wsvideo ziel.wav|ziel.flac [alles|spur:NAME|clip:ID] [original]
        let path = std::path::Path::new(&args[2]);
        let p = model::Project::load(path)?;
        let what = match args.get(4).map(|s| s.as_str()).unwrap_or("alles") {
            w if w.starts_with("spur:") => {
                let n = &w[5..];
                let t = p.tracks.iter().find(|t| t.name == n || t.id.to_string() == n).ok_or_else(|| anyhow::anyhow!("Spur {n} gibt es nicht. Spuren: {}", p.tracks.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(", ")))?;
                engine::AudioWhat::Track(t.id)
            }
            w if w.starts_with("clip:") => engine::AudioWhat::Clip(w[5..].parse()?),
            _ => engine::AudioWhat::All,
        };
        let original = args.get(5).map(|s| s == "original").unwrap_or(false);
        let out = std::path::Path::new(&args[3]);
        let out = if out.is_absolute() { out.to_path_buf() } else { std::env::current_dir()?.join(out) };
        let t0 = std::time::Instant::now();
        let job = engine::AudioExportJob::start(&p, what, original, &out.to_string_lossy())?;
        match job.wait() {
            Ok(()) => println!("fertig in {:.1} s: {} ({:.1} s Ton, beginnt bei {:.2} s)", t0.elapsed().as_secs_f64(), out.display(), job.duration, job.offset),
            Err(e) => anyhow::bail!("Ton-Export fehlgeschlagen: {e}"),
        }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-ton" {
        // ws-video --test-ton projekt.wsvideo [rauschen|alles|aus]: Ton aller Clips messen, Bearbeitung setzen, speichern
        let path = std::path::Path::new(&args[2]);
        let mut p = model::Project::load(path)?;
        let mode = args.get(3).map(|s| s.as_str()).unwrap_or("alles");
        let paths: std::collections::BTreeSet<String> = p.clips.iter().filter(|c| c.carries_audio()).map(|c| c.path.clone()).collect();
        for f in paths {
            let t0 = std::time::Instant::now();
            match engine::analyse_audio(&f) {
                Some(pr) => {
                    println!("{f}: Grundrauschen {:.1} dB, Lautstärke {:.1} dB, Spitze {:.1} dB, gleichmäßig: {}, Bänder: {} ({} ms)", pr.floor, pr.loud, pr.peak, pr.steady, pr.noise.len(), t0.elapsed().as_millis());
                    p.audio_profiles.insert(f, pr);
                }
                None => println!("{f}: kein Ton messbar"),
            }
        }
        for c in p.clips.iter_mut().filter(|c| c.carries_audio()) {
            c.audio = match mode {
                "rauschen" => model::AudioFx { denoise: 0.6, ..Default::default() },
                "aus" => model::AudioFx::default(),
                "voll" => model::AudioFx { gate: 0.5, voice: true, bass: 2.0, treble: 2.0, ..model::AudioFx::improved() },
                _ => model::AudioFx::improved(),
            };
        }
        p.save(path)?;
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-monitor" {
        // Monitor ohne Auswahlfenster beim Portal anfordern und wieder schließen
        let name = args[2].clone();
        let ctx = gtk::glib::MainContext::default();
        let out = ctx.block_on(async move {
            let src = recorder::portal::ScreenSource::open_monitor(&name, false).await?;
            let fd = src.fd().await;
            println!("Knoten {} Größe {:?} Monitor {:?} PipeWire {}", src.node, src.size, src.output, if fd.is_ok() { "ok".to_string() } else { format!("{:?}", fd.err()) });
            src.close().await;
            anyhow::Ok(())
        });
        if let Err(e) = out { println!("Fehler: {e}"); std::process::exit(1); }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-arbeitsbereich" {
        // Arbeitsbereich ohne Auswahlfenster beim Portal anfordern (Desktop ohne Zeichnungen) und wieder schließen
        let ws = args[2].clone();
        let ctx = gtk::glib::MainContext::default();
        let out = ctx.block_on(async move {
            let src = recorder::portal::ScreenSource::open_workspace(&ws, false).await?;
            let fd = src.fd().await;
            println!("Knoten {} Größe {:?} Lage {:?} virtuell {} PipeWire {}", src.node, src.size, src.position, src.virtual_source, if fd.is_ok() { "ok".to_string() } else { format!("{:?}", fd.err()) });
            src.close().await;
            anyhow::Ok(())
        });
        if let Err(e) = out { println!("Fehler: {e}"); std::process::exit(1); }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-load" {
        // Zeitmessung: wie lange braucht GES, um Dateien zu laden?
        use ges::prelude::*;
        for a in &args[2..] {
            let t0 = std::time::Instant::now();
            let ok = ges::UriClipAsset::request_sync(&engine::path_uri(a)).is_ok();
            println!("{a}: {} ms ({ok})", t0.elapsed().as_millis());
            let t0 = std::time::Instant::now();
            let ok = engine::probe(a).is_ok();
            println!("  probe: {} ms ({ok})", t0.elapsed().as_millis());
        }
        return Ok(());
    }
    if args.len() >= 2 && args[1] == "--test-record" {
        // Testaufnahme ohne Oberfläche: WS_FAKE=1 ws-video --test-record [Sekunden] [Bilder/s] [kamera] [kamera2] [pause] [soft] [breite=… höhe=…] [größe=auto|original|1440|1080]
        let secs: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4.0);
        let fps: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(30);
        let has = |w: &str| args.iter().skip(2).any(|a| a == w);
        let num = |k: &str, d: i32| args.iter().find_map(|a| a.strip_prefix(k).and_then(|v| v.parse().ok())).unwrap_or(d);
        let opts = recorder::session::RecOptions {
            screen: true, cursor_data: true, camera: if has("kamera") { Some("/dev/video0".into()) } else { None },
            camera2: if has("kamera2") { Some("/dev/video1".into()) } else { None }, mic: if std::env::var_os("WS_NO_AUDIO").is_some() { None } else { Some(String::new()) },
            system: if has("systemton") { Some("@DEFAULT_MONITOR@".into()) } else { None }, fps, hardware: !has("soft"),
            size: recorder::session::RecSize::from_setting(args.iter().find_map(|a| a.strip_prefix("größe=")).unwrap_or("original")),
        };
        let att = recorder::session::attempts(opts.hardware);
        println!("Versuche: {att:?}");
        #[cfg(target_os = "linux")]
        let screen = recorder::session::ScreenInput { fd: None, node: 0, size: Some((num("breite=", 1920), num("höhe=", 1080))), position: None, cursor_hidden: true, monitor: String::new() };
        // Windows/macOS: ohne WS_FAKE wird der Hauptbildschirm wirklich aufgenommen
        #[cfg(not(target_os = "linux"))]
        let screen = {
            let m = recorder::hypr::monitors().into_iter().next();
            println!("Bildschirm: {m:?}");
            let m = m.unwrap_or(cursordata::Monitor { name: String::new(), x: 0.0, y: 0.0, w: 1920.0, h: 1080.0, pw: 1920, ph: 1080, scale: 1.0 });
            recorder::session::ScreenInput { fd: Some(recorder::Fd), node: 0, size: Some((m.pw as i32, m.ph as i32)), position: Some((m.x as i32, m.y as i32)), cursor_hidden: true, monitor: m.name }
        };
        let mut rec = recorder::session::Recording::start(&opts, vec![screen], &att[0])?;
        let t0 = std::time::Instant::now();
        let pause = has("pause");
        let mut paused_once = false;
        while t0.elapsed().as_secs_f64() < secs + if pause { 1.5 } else { 0.0 } {
            std::thread::sleep(std::time::Duration::from_millis(50));
            rec.poll();
            let e = t0.elapsed().as_secs_f64();
            if pause && !paused_once && e > secs / 2.0 { rec.pause(); paused_once = true; println!("Pause bei {:.2}", rec.elapsed()); }
            if paused_once && rec.is_paused() && e > secs / 2.0 + 1.5 { rec.resume(); println!("weiter"); }
            if let Some(err) = &rec.error { anyhow::bail!("Fehler: {err}"); }
        }
        println!("Daten da: {} Pegel {:?} Kamerabild {}", rec.has_data(), rec.levels(), rec.cam_frame().is_some());
        let t1 = std::time::Instant::now();
        let mut r = rec.stop();
        ops::check_sound(&mut r, &engine::has_sound);
        println!("Abschluss nach Stopp: {:.2} s", t1.elapsed().as_secs_f64());
        println!("{r:#?}");
        let project = ops::project_from_recording(&r, fps.max(30), [(model::BgMode::Off, String::new()), (model::BgMode::Off, String::new())]);
        let name = r.dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Aufnahme".into());
        let path = r.dir.join(format!("{name}.{}", model::FILE_EXT));
        project.save(&path)?;
        println!("Projekt: {}", path.display());
        return Ok(());
    }
    if args.get(1).map(|a| a == "--thema-beispiel").unwrap_or(false) {
        // gibt das blaue Design als JSON aus: Vorlage für eigene Designs in ~/.config/ws-video/themen/
        if let Some(t) = ui::theme::all().into_iter().find(|t| t.id == "blau") { println!("{}", t.to_json()); }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-stress" {
        // Belastungsprobe: Clips in schneller Folge neu aufbauen, während die Vorschau läuft oder steht.
        gtk::init()?;
        let mut p = model::Project::load(std::path::Path::new(&args[2]))?;
        let secs: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(20.0);
        let pause_ms: u64 = args.iter().find_map(|a| a.strip_prefix("takt=").and_then(|v| v.parse().ok())).unwrap_or(15);
        let eng = engine::Engine::new(&p)?;
        let ctx = glib::MainContext::default();
        let run = |ms: u64| { let t = std::time::Instant::now(); while t.elapsed().as_millis() < ms as u128 { ctx.iteration(false); eng.borrow_mut().tick(); std::thread::sleep(std::time::Duration::from_millis(2)); } };
        run(1000);
        let ids: Vec<u64> = p.clips.iter().filter(|c| c.kind == model::Kind::Image).map(|c| c.id).collect();
        let ids = if ids.is_empty() { p.clips.iter().map(|c| c.id).collect() } else { ids };
        // art=zieh: einen Clip wie mit der Maus in der Zeitleiste verschieben (viele kleine Schritte)
        let drag = args.iter().any(|a| a == "art=zieh");
        // art=lage: Clips mit Ein- und Ausblenden in der Vorschau verschieben (ändert nur Eigenschaften)
        let lage = args.iter().any(|a| a == "art=lage");
        let ids: Vec<u64> = if drag || lage { p.clips.iter().map(|c| c.id).collect() } else { ids };
        if lage { for c in p.clips.iter_mut() { c.fade_in = 0.5; c.fade_out = 0.5; } }
        let t0 = std::time::Instant::now();
        let mut n = 0u64;
        while t0.elapsed().as_secs_f64() < secs {
            n += 1;
            let id = ids[(n as usize) % ids.len()];
            if let Some(c) = p.clips.iter_mut().find(|c| c.id == id) {
                // abwechselnd Beginn, Dauer und Schatten ändern: Jede dieser Änderungen baut den Clip neu auf
                if lage {
                    let up = (n / 60) % 2 == 0;
                    c.x += if up { 2.0 } else { -2.0 };
                    // jede zweite Runde auch die Größe ändern, wie beim Ziehen an einer Ecke
                    if (n / 120) % 2 == 1 && c.w > 40.0 && c.h > 40.0 { let f = if up { 1.004 } else { 1.0 / 1.004 }; c.w *= f; c.h *= f; }
                }
                else if drag { let k = (n % 200) as f64; c.start = if k < 100.0 { k * 0.03 } else { (200.0 - k) * 0.03 }; }
                else { match n % 3 { 0 => c.start = if c.start > 0.05 { 0.0 } else { 0.1 }, 1 => c.duration = if c.duration > 4.5 { 4.0 } else { 5.0 }, _ => c.shadow = !c.shadow } }
            }
            if (drag || lage) && n % 50 == 0 {
                let st = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let get = |k: &str| st.lines().find(|l| l.starts_with(k)).map(|l| l[k.len()..].trim().to_string()).unwrap_or_default();
                println!("Schritt {n}: Speicher {}, Threads {}", get("VmRSS:"), get("Threads:"));
            }
            eng.borrow_mut().sync(&p);
            if n % 40 == 0 { eng.borrow_mut().play(); }
            if n % 40 == 20 && !lage { eng.borrow_mut().pause(); }
            if n % 25 == 0 { eng.borrow_mut().seek((n % 7) as f64 * 0.5); }
            // unregelmäßiger Takt, damit das Entfernen in jede Phase des Ladens fällt
            run((n * 7) % (pause_ms.max(1) * 2));
        }
        run(1500);
        println!("Belastungsprobe überstanden: {n} Umbauten in {:.0} s", t0.elapsed().as_secs_f64());
        eng.borrow_mut().shutdown();
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--test-play" {
        // Vorschau ohne Oberfläche abspielen und messen:
        //   ws-video --test-play projekt.wsvideo [Sekunden] [Startzeit] [ablauf=p8,h2,s12,p3,e] [retry=Sekunden]
        // Ablauf: pN = N Sekunden abspielen, hN = N Sekunden anhalten, sT = zur Stelle T springen, e = bis zum Ende abspielen
        use std::sync::atomic::Ordering::Relaxed;
        let p = model::Project::load(std::path::Path::new(&args[2]))?;
        let secs: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0);
        let start: f64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let script = args.iter().find_map(|a| a.strip_prefix("ablauf=")).map(|s| s.to_string()).unwrap_or_else(|| format!("p{secs}"));
        let eng = engine::Engine::new(&p)?;
        if let Some(r) = args.iter().find_map(|a| a.strip_prefix("retry=").and_then(|v| v.parse::<f64>().ok())) { eng.borrow_mut().set_pace_retry(r); }
        let ctx = glib::MainContext::default();
        let step = || { ctx.iteration(false); eng.borrow_mut().tick(); std::thread::sleep(std::time::Duration::from_millis(5)); };
        let wait = |d: f64| { let t = std::time::Instant::now(); while t.elapsed().as_secs_f64() < d { step(); } };
        let still = |what: &str| {
            let e = eng.borrow();
            let lag = e.lag().map(|l| format!("{:+.0} ms", l * 1000.0)).unwrap_or_else(|| "unbekannt".into());
            println!("{what}: Position {:.3} s, Abstand des Standbilds {lag}", e.position());
        };
        wait(1.5);
        if start > 0.0 { eng.borrow_mut().seek(start); wait(1.5); }
        let stats = eng.borrow().stats.clone();
        let (mut frames, mut playtime, mut worst) = (0u64, 0.0f64, 0.0f64);
        for st in script.split(',').filter(|s| !s.is_empty()) {
            let (kind, val) = st.split_at(1);
            let v: f64 = val.parse().unwrap_or(0.0);
            match kind {
                "p" | "e" => {
                    let from = eng.borrow().position();
                    eng.borrow_mut().play();
                    let t0 = std::time::Instant::now();
                    let n0 = stats.shown.load(Relaxed);
                    let (mut last_n, mut last_t) = (n0, 0.0f64);
                    let limit = if kind == "e" { 900.0 } else { v };
                    while t0.elapsed().as_secs_f64() < limit && eng.borrow().is_playing() {
                        step();
                        let e = t0.elapsed().as_secs_f64();
                        let lag = eng.borrow().lag().unwrap_or(0.0);
                        if e > 0.3 { worst = worst.max(lag); }
                        if e - last_t >= 1.0 {
                            let n = stats.shown.load(Relaxed);
                            let red = eng.borrow().reduced_fps().map(|f| format!(", Vorschau auf {f:.1} Bilder/s gesenkt")).unwrap_or_default();
                            println!("  {:5.1} s: {:5.1} Bilder/s, Bild {:+.0} ms gegenüber dem Ton, Position {:.2} s{red}", e, (n - last_n) as f64 / (e - last_t), lag * 1000.0, eng.borrow().position());
                            last_n = n;
                            last_t = e;
                        }
                    }
                    let e = t0.elapsed().as_secs_f64();
                    frames += stats.shown.load(Relaxed) - n0;
                    playtime += e;
                    if !eng.borrow().is_playing() {
                        println!("Ende erreicht nach {e:.2} s (Spielzeit ab {from:.2} s: {:.2} s)", eng.borrow().duration - from);
                        wait(1.0);
                        still("Am Ende");
                    }
                }
                "h" => { eng.borrow_mut().pause(); wait(v.max(0.5)); still("Angehalten"); }
                "s" => { eng.borrow_mut().seek(v); wait(1.0); still("Sprung"); }
                _ => {}
            }
        }
        let red = eng.borrow().reduced_fps().map(|f| format!(", Vorschau zuletzt mit {f:.1} Bildern/s")).unwrap_or_default();
        println!("Ergebnis: {:.1} Bilder/s im Mittel, größter Rückstand {:.0} ms, zuletzt {:+.0} ms{red}", frames as f64 / playtime.max(0.001), worst * 1000.0, eng.borrow().lag().unwrap_or(0.0) * 1000.0);
        eng.borrow_mut().shutdown();
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("WS.Video {VERSION}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--bericht" || a.eq_ignore_ascii_case("--fehlerbericht")) {
        let p = crashlog::report()?;
        println!("Fehlerbericht geschrieben: {}\n\n{}", p.display(), bericht::NOTICE);
        return Ok(());
    }
    if args.iter().any(|a| a == "--startmenue") {
        match selbst::integrate() { Ok(t) => { println!("{t}"); return Ok(()); } Err(e) => { eprintln!("{e}"); std::process::exit(1); } }
    }
    if args.iter().any(|a| a == "--startmenue-entfernen") { println!("{}", selbst::disintegrate()); return Ok(()); }
    if args.iter().any(|a| a == "--kuerzel") { kuerzel::show(); return Ok(()); }
    if args.iter().any(|a| a == "--kuerzel-einrichten") { std::process::exit(kuerzel::setup()); }
    if args.iter().any(|a| a == "--kuerzel-entfernen") { std::process::exit(kuerzel::remove()); }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("WS.Video {VERSION}\n\nAufruf:\n  ws-video [projekt.wsvideo | ordner | medien …]\n                                          Programm starten, Projekt (Datei oder Ordner) oder Medien öffnen\n  ws-video --record                       Aufnahme-Fenster öffnen\n  ws-video --start                        Aufnahme sofort starten, mit den letzten Einstellungen\n  ws-video --toggle                       Aufnahme starten, läuft schon eine: beenden (für ein Tastenkürzel)\n  ws-video --stop                         laufende Aufnahme beenden\n  ws-video --pause                        laufende Aufnahme pausieren oder fortsetzen\n  ws-video --whiteboard                   während der Aufnahme: Zeichnen auf dem Bildschirm an/aus\n  ws-video --kuerzel-einrichten           Tastenkürzel für Start, Stopp und Pause in Hyprland eintragen\n  ws-video --kuerzel                      die Zeilen dafür nur anzeigen\n  ws-video --kuerzel-entfernen            die eingetragenen Tastenkürzel wieder entfernen\n  ws-video --render projekt.wsvideo ausgabe.mp4 [höhe] [h264|hevc|av1] [soft]\n                                          Projekt ohne Oberfläche exportieren\n  ws-video --ton-export projekt.wsvideo ziel.wav [alles|spur:NAME|clip:ID] [original]\n                                          nur den Ton ausgeben (WAV oder FLAC), z. B. für Audacity\n  ws-video --sprachmodell-laden [voll]     Modell für die Spracherkennung laden (574 MB, voll: 1,6 GB)\n  ws-video --text-erkennen projekt.wsvideo\n                                          Sprache erkennen und Untertitel anlegen, ohne Oberfläche\n  ws-video --untertitel-export projekt.wsvideo ziel.srt|ziel.vtt\n                                          Untertitel als Datei speichern (SRT für YouTube)\n  ws-video --text-md projekt.wsvideo       gesprochenen Text als Markdown speichern (projekt/text/)\n  ws-video --vorschlaege projekt.wsvideo [suche]\n                                          3 Titel, 3 Beschreibungen und Vorschaubilder von der lokalen KI (Ollama)\n  ws-video --artikel projekt.wsvideo       Artikel für die Webseite von der lokalen KI (mit Bildern)\n  ws-video --nachts                       vorgemerkte Texterkennung jetzt ausführen (sonst nachts um 2 Uhr)\n  ws-video --fehlerbericht                Fehlerbericht mit Angaben zu System und Hardware in den Ordner Downloads schreiben\n  ws-video --startmenue                   AppImage ins Startmenü eintragen (nur AppImage-Fassung)\n  ws-video --startmenue-entfernen         den Eintrag wieder entfernen");
        return Ok(());
    }
    gtk::init()?;
    glib::set_application_name("WS.Video");
    glib::set_prgname(Some(APP_ID));
    let gapp = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    // Strg+Q schließt das Hauptfenster wie das X
    gapp.connect_startup(|a| a.set_accels_for_action("window.close", &["<Ctrl>q"]));
    let state: Rc<RefCell<Option<Rc<ui::App>>>> = Rc::new(RefCell::new(None));
    // Protokoll nur im Hauptprogramm, und erst, wenn es wirklich startet: Ein Kurzaufruf wie `--stop` reicht
    // seine Bitte nur weiter oder endet sofort, er darf das Protokoll nicht anfassen.
    let crashed: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::new(RefCell::new(None));
    gapp.connect_command_line(move |gapp, cl| {
        let args: Vec<String> = cl.arguments().iter().skip(1).map(|a| a.to_string_lossy().to_string()).collect();
        let cwd = cl.cwd();
        let running = state.borrow().is_some();
        let control = args.iter().any(|a| a == "--stop" || a == "--pause" || a == "--whiteboard");
        if control && !running {
            // nichts läuft: ein Tastenkürzel soll das Programm nicht starten
            eprintln!("ws-video: Es läuft gerade keine Aufnahme.");
            return glib::ExitCode::SUCCESS;
        }
        let app = state.borrow_mut().get_or_insert_with(|| {
            *crashed.borrow_mut() = crashlog::install();
            crashlog::watch();
            let a = ui::App::new(gapp);
            a.show_start();
            a
        }).clone();
        let mut media = Vec::new();
        let starter = args.iter().any(|a| a == "--start" || a == "--toggle");
        let mut present = !control && !starter;
        for a in &args {
            match a.as_str() {
                "--stop" => app.command("stop"),
                "--pause" => app.command("pause"),
                "--whiteboard" => app.command("whiteboard"),
                "--start" => app.command("start"),
                "--toggle" => app.command("toggle"),
                "--record" => { app.command("record"); present = false; }
                other if !other.starts_with("--") => {
                    let mut p = std::path::PathBuf::from(other);
                    if p.is_relative() { if let Some(c) = &cwd { p = c.join(p); } }
                    if p.extension().map(|e| e == model::FILE_EXT).unwrap_or(false) || (p.is_dir() && ui::project_file_in(&p).is_some()) || wsrec::package_dir(&p).is_some() { app.open_project(&p); } else if p.exists() { media.push(p.to_string_lossy().to_string()); }
                }
                _ => {}
            }
        }
        if !media.is_empty() { app.open_media(&media); }
        if present { app.window.present(); }
        if let Some(f) = crashed.borrow_mut().take() {
            let d = gtk::AlertDialog::builder().message("WS.Video wurde beim letzten Mal unerwartet beendet").detail(format!("Was dabei passiert ist, steht in\n{}\n\nEin Fehlerbericht fasst das Protokoll und die Angaben zu System und Hardware in einer Datei zusammen, die du weitergeben kannst. Im Terminal geht das auch mit „ws-video --fehlerbericht“.", f.display())).modal(true).buttons(["Schließen", "Fehlerbericht erstellen"]).cancel_button(0).default_button(1).build();
            let win = app.window.clone();
            d.choose(Some(&app.window), gio::Cancellable::NONE, move |r| {
                if r == Ok(1) {
                    match crashlog::report() {
                        Ok(p) => ui::message(&win, "Fehlerbericht erstellt", &format!("Die Datei liegt hier:\n{}\n\n{}", p.display(), bericht::NOTICE)),
                        Err(e) => ui::message(&win, "Der Fehlerbericht konnte nicht geschrieben werden", &e.to_string()),
                    }
                }
            });
        } else if present {
            // AppImage: einmal je Datei anbieten, das Programm ins Startmenü einzutragen
            if let Some(a) = selbst::appimage() {
                let path = a.to_string_lossy().to_string();
                if !selbst::integrated() && app.settings.borrow().menu_asked != path {
                    { let mut st = app.settings.borrow_mut(); st.menu_asked = path; st.save(); }
                    let d = gtk::AlertDialog::builder().message("WS.Video ins Startmenü eintragen?").detail("Dann findest du WS.Video wie jedes andere Programm im Startmenü, und Projektdateien öffnen sich per Doppelklick. Die AppImage-Datei muss dafür an ihrem Platz bleiben. Später geht das auch mit dem Befehl „--startmenue“.").modal(true).buttons(["Nicht jetzt", "Eintragen"]).cancel_button(0).default_button(1).build();
                    let win = app.window.clone();
                    d.choose(Some(&app.window), gio::Cancellable::NONE, move |r| {
                        if r == Ok(1) {
                            match selbst::integrate() {
                                Ok(t) => ui::message(&win, "WS.Video ist eingetragen", &t),
                                Err(e) => ui::message(&win, "Das Eintragen hat nicht geklappt", &e),
                            }
                        }
                    });
                }
            }
        }
        glib::ExitCode::SUCCESS
    });
    fonts::add_bundled();
    fonts::add_handwriting();
    let code = gapp.run();
    // Ordentliches Ende vermerken. (Früher hing das an `is_registered`, das nach `run` aber schon wieder falsch
    // ist: Deshalb galt jedes normale Schließen beim nächsten Start als Absturz.)
    crashlog::finish();
    if code != glib::ExitCode::SUCCESS { anyhow::bail!("WS.Video wurde mit einem Fehler beendet."); }
    Ok(())
}
