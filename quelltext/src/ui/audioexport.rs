//! Nur den Ton ausgeben (WAV oder FLAC), in Audacity bearbeiten und wieder einsetzen.
//!
//! Ein Ton-Export ist wahlweise „wie zu hören“ (mit Lautstärke, Blenden und Tonbearbeitung) oder das Original.
//! Eine Spur beginnt in der Datei immer bei 0:00, ein Clip bei seinem Anfang. So passt eine bearbeitete Datei
//! beim Ersetzen genau an dieselbe Stelle zurück.
use super::editor::Editor;
use super::{hbox, label, vbox};
use crate::engine::{AudioExportJob, AudioWhat};
use crate::model::Project;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Ordner im Projekt für ausgegebenen und bearbeiteten Ton
pub const TON_DIR: &str = "ton";

/// Was im Projekt Ton hat: Gesamtton, jede Spur mit Ton, dazu der Clip `clip`.
pub fn targets(p: &Project, clip: Option<u64>) -> Vec<(AudioWhat, String)> {
    let mut v = Vec::new();
    if p.clips.iter().any(|c| c.carries_audio()) { v.push((AudioWhat::All, "Gesamter Ton (wie im Video)".to_string())); }
    for t in &p.tracks {
        let n = p.clips.iter().filter(|c| c.track == t.id && c.carries_audio()).count();
        if n > 0 { v.push((AudioWhat::Track(t.id), format!("Spur „{}“", t.name))); }
    }
    if let Some(c) = clip.and_then(|id| p.clip(id)).filter(|c| c.carries_audio()) {
        v.push((AudioWhat::Clip(c.id), format!("Clip „{}“ ({} bis {})", c.name, crate::model::format_dur(c.start), crate::model::format_dur(c.end()))));
    }
    v
}

/// Kurzer Name für Dateien: „Mikrofon“, „Gesamtton“, „Clip-Name“
fn file_stem(p: &Project, what: AudioWhat) -> String {
    let raw = match what {
        AudioWhat::All => "Gesamtton".to_string(),
        AudioWhat::Track(t) => p.track(t).map(|t| t.name.clone()).unwrap_or_else(|| "Spur".into()),
        AudioWhat::Clip(id) => p.clip(id).map(|c| c.name.clone()).unwrap_or_else(|| "Clip".into()),
    };
    let raw = Path::new(&raw).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(raw);
    let s: String = raw.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let s = s.split('-').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "ton".into() } else { s }
}

/// Wo die Datei auf der Zeitleiste beginnt
fn start_of(p: &Project, what: AudioWhat) -> f64 {
    match what { AudioWhat::Clip(id) => p.clip(id).map(|c| c.start).unwrap_or(0.0), _ => 0.0 }
}

fn ton_dir(ed: &Editor) -> PathBuf {
    let base = ed.project_dir();
    let d = if base.as_os_str().is_empty() { crate::settings::videos_dir().join(TON_DIR) } else { base.join(TON_DIR) };
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Freier Dateiname im Ordner: name.ext, name-2.ext, …
fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() { return first; }
    (2..).map(|n| dir.join(format!("{stem}-{n}.{ext}"))).find(|p| !p.exists()).unwrap()
}

/// Befehl, mit dem Audacity startet (installiert oder als Flatpak), sonst None
pub fn audacity() -> Option<Vec<String>> {
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            if d.join("audacity").is_file() { return Some(vec!["audacity".into()]); }
        }
    }
    let home = glib::home_dir();
    for d in [PathBuf::from("/var/lib/flatpak/app/org.audacityteam.Audacity"), home.join(".local/share/flatpak/app/org.audacityteam.Audacity")] {
        if d.is_dir() { return Some(vec!["flatpak".into(), "run".into(), "org.audacityteam.Audacity".into()]); }
    }
    None
}

fn launch_audacity(file: &Path) -> bool {
    let Some(cmd) = audacity() else { return false };
    let mut c = std::process::Command::new(&cmd[0]);
    c.args(&cmd[1..]).arg(file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    match c.spawn() {
        Ok(mut child) => { std::thread::spawn(move || { let _ = child.wait(); }); true }
        Err(e) => { eprintln!("ws-video: Audacity startet nicht: {e}"); false }
    }
}

/// Ton ausgeben und laufend den Fortschritt melden. `done` bekommt das Ergebnis.
fn run_export(project: &Project, what: AudioWhat, original: bool, path: &str, progress: impl Fn(f64) + 'static, done: impl FnOnce(Result<(), String>) + 'static) {
    crate::engine::preload_project(project);
    let job = match AudioExportJob::start(project, what, original, path) {
        Ok(j) => j,
        Err(e) => { done(Err(e.to_string())); return; }
    };
    let job = RefCell::new(Some(job));
    let done = RefCell::new(Some(done));
    glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        let state = match job.borrow().as_ref() { Some(j) => { progress(j.progress()); j.poll() } None => return glib::ControlFlow::Break };
        let Some(result) = state else { return glib::ControlFlow::Continue };
        let j = job.borrow_mut().take();
        if result.is_err() { if let Some(j) = j { j.cancel(); } }
        if let Some(d) = done.borrow_mut().take() { d(result); }
        glib::ControlFlow::Break
    });
}

/// Dialog „Ton exportieren“. `pre`: vorgewählt (aus dem Rechtsklick auf Spur oder Clip).
pub fn open(ed: &Rc<Editor>, pre: Option<AudioWhat>) {
    let Some(win) = ed.window() else { return };
    ed.pause();
    ed.save();
    let project = ed.st.borrow().project.clone();
    let clip = match pre { Some(AudioWhat::Clip(id)) => Some(id), _ => None };
    let list = targets(&project, clip);
    if list.is_empty() {
        super::message(&win, "Hier ist kein Ton", "In diesem Projekt liegt noch kein Clip mit Ton.");
        return;
    }
    let dlg = gtk::Window::builder().transient_for(&win).modal(true).title("Ton exportieren").default_width(540).resizable(false).build();
    let root = vbox(12);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(20);
    root.set_margin_end(20);
    dlg.set_child(Some(&root));
    root.append(&label("Ton exportieren", "ws-title"));
    let grid = gtk::Grid::builder().row_spacing(10).column_spacing(12).build();
    root.append(&grid);
    let names: Vec<&str> = list.iter().map(|t| t.1.as_str()).collect();
    let dd_what = gtk::DropDown::from_strings(&names);
    dd_what.set_hexpand(true);
    if let Some(w) = pre { if let Some(i) = list.iter().position(|t| t.0 == w) { dd_what.set_selected(i as u32); } }
    let dd_kind = gtk::DropDown::from_strings(&["Wie zu hören (mit Lautstärke und Tonbearbeitung)", "Original (unbearbeitet)"]);
    let dd_fmt = gtk::DropDown::from_strings(&["WAV, 24 Bit (für Audacity und andere Programme)", "FLAC (verlustfrei, kleiner)"]);
    for (i, (t, w)) in [("Ton von", dd_what.clone().upcast::<gtk::Widget>()), ("Fassung", dd_kind.clone().upcast()), ("Format", dd_fmt.clone().upcast())].into_iter().enumerate() {
        grid.attach(&label(t, "ws-dim"), 0, i as i32, 1, 1);
        grid.attach(&w, 1, i as i32, 1, 1);
    }
    let info = label("", "ws-dim ws-small");
    info.set_wrap(true);
    root.append(&info);
    let progress = gtk::ProgressBar::new();
    progress.set_visible(false);
    root.append(&progress);
    let status = label("", "ws-small");
    status.set_wrap(true);
    status.set_visible(false);
    root.append(&status);
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_folder = gtk::Button::with_label("Ordner öffnen");
    b_folder.set_visible(false);
    let b_aud = gtk::Button::with_label("In Audacity öffnen");
    b_aud.set_visible(false);
    let b_close = gtk::Button::with_label("Schließen");
    let b_start = gtk::Button::with_label("Exportieren …");
    b_start.add_css_class("ws-primary");
    for b in [&b_folder, &b_aud, &b_close, &b_start] { buttons.append(b); }
    root.append(&buttons);

    let update_info = {
        let (info, dd_what, list, project) = (info.clone(), dd_what.clone(), list.clone(), project.clone());
        move || {
            let what = list[(dd_what.selected() as usize).min(list.len() - 1)].0;
            let len = crate::engine::audio_project(&project, what, false).map(|(q, _)| q.duration()).unwrap_or(0.0);
            let at = start_of(&project, what);
            let back = match what {
                AudioWhat::Clip(_) => format!("Die Datei beginnt am Anfang des Clips ({}). ", crate::model::format_dur(at)),
                _ => "Die Datei beginnt bei 0:00 der Zeitleiste, Lücken bleiben als Stille erhalten. ".to_string(),
            };
            info.set_text(&format!("Länge {}. {back}Bearbeitet kommt sie mit Rechtsklick auf die Spur oder den Clip › „Ton ersetzen …“ genau an dieselbe Stelle zurück.", crate::model::format_dur(len)));
        }
    };
    update_info();
    { let u = update_info.clone(); dd_what.connect_selected_notify(move |_| u()); }
    { let d = dlg.clone(); b_close.connect_clicked(move |_| d.close()); }
    let out: Rc<RefCell<PathBuf>> = Rc::new(RefCell::new(PathBuf::new()));
    {
        let out = out.clone();
        b_folder.connect_clicked(move |_| {
            if let Some(d) = out.borrow().parent() { let _ = gio::AppInfo::launch_default_for_uri(&crate::engine::path_uri(&d.to_string_lossy()), gio::AppLaunchContext::NONE); }
        });
    }
    {
        let out = out.clone();
        b_aud.connect_clicked(move |_| { launch_audacity(&out.borrow()); });
    }
    {
        let dir = ton_dir(ed);
        let (dlg2, list2, project2) = (dlg.clone(), list.clone(), project.clone());
        let (dd_what, dd_kind, dd_fmt, b_start2, b_folder, b_aud, progress, status, out) = (dd_what.clone(), dd_kind.clone(), dd_fmt.clone(), b_start.clone(), b_folder.clone(), b_aud.clone(), progress.clone(), status.clone(), out.clone());
        b_start.connect_clicked(move |_| {
            let what = list2[(dd_what.selected() as usize).min(list2.len() - 1)].0;
            let original = dd_kind.selected() == 1;
            let ext = if dd_fmt.selected() == 1 { "flac" } else { "wav" };
            let stem = format!("{}{}", file_stem(&project2, what), if original { "-original" } else { "" });
            let fd = gtk::FileDialog::builder().title("Ton speichern").initial_name(format!("{stem}.{ext}")).build();
            fd.set_initial_folder(Some(&gio::File::for_path(&dir)));
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Ton (WAV, FLAC)"));
            filter.add_suffix("wav");
            filter.add_suffix("flac");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            fd.set_filters(Some(&filters));
            let (project, b_start, b_folder, b_aud, progress, status, out, dlg3) = (project2.clone(), b_start2.clone(), b_folder.clone(), b_aud.clone(), progress.clone(), status.clone(), out.clone(), dlg2.clone());
            fd.save(Some(&dlg2), gio::Cancellable::NONE, move |res| {
                let Ok(file) = res else { return };
                let Some(mut path) = file.path() else { return };
                let e = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if e != "wav" && e != "flac" { path.set_extension(ext); }
                *out.borrow_mut() = path.clone();
                status.set_visible(true);
                status.remove_css_class("ws-err");
                status.set_text("Ton wird geschrieben …");
                progress.set_visible(true);
                progress.set_fraction(0.0);
                b_start.set_sensitive(false);
                b_folder.set_visible(false);
                b_aud.set_visible(false);
                let t0 = std::time::Instant::now();
                let p2 = progress.clone();
                let path_s = path.to_string_lossy().to_string();
                run_export(&project, what, original, &path_s, move |f| p2.set_fraction(f), move |r| {
                    b_start.set_sensitive(true);
                    match r {
                        Ok(()) => {
                            progress.set_fraction(1.0);
                            let mb = std::fs::metadata(&path).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
                            status.set_text(&format!("Fertig in {}: {} ({:.1} MB).", crate::model::format_dur(t0.elapsed().as_secs_f64()), path.display(), mb));
                            b_folder.set_visible(true);
                            b_aud.set_visible(audacity().is_some());
                            dlg3.present();
                        }
                        Err(e) => {
                            progress.set_visible(false);
                            status.set_text(&format!("Ton-Export fehlgeschlagen: {e}"));
                            status.add_css_class("ws-err");
                        }
                    }
                });
            });
        });
    }
    dlg.present();
}

/// Ton durch eine Datei ersetzen, die der Nutzer auswählt.
pub fn replace_dialog(ed: &Rc<Editor>, what: AudioWhat) {
    let Some(win) = ed.window() else { return };
    ed.pause();
    let fd = gtk::FileDialog::builder().title("Ton ersetzen: Datei wählen").build();
    fd.set_initial_folder(Some(&gio::File::for_path(ton_dir(ed))));
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Ton (WAV, FLAC, MP3, OGG, M4A …)"));
    for s in ["wav", "flac", "mp3", "ogg", "opus", "m4a", "aac", "mka", "aif", "aiff"] { filter.add_suffix(s); }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    fd.set_filters(Some(&filters));
    let weak = Rc::downgrade(ed);
    fd.open(Some(&win), gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        let Some(e) = weak.upgrade() else { return };
        let path = e.adopt(&path.to_string_lossy());
        apply_replacement(&e, what, &path);
    });
}

/// Datei in das Projekt setzen. Liefert die Id des neuen Ton-Clips.
fn apply_replacement(ed: &Rc<Editor>, what: AudioWhat, path: &str) -> Option<u64> {
    let m = match crate::ops::media_item(path) {
        Ok(m) if m.has_audio && m.duration > 0.0 => m,
        Ok(_) => { ed.show_note("In dieser Datei ist kein Ton."); return None; }
        Err(err) => { ed.show_note(&format!("Die Datei lässt sich nicht lesen: {err}")); return None; }
    };
    let at = start_of(&ed.st.borrow().project, what);
    let ok = crate::engine::audio_project(&ed.st.borrow().project, what, false).is_some();
    if !ok { ed.show_note("Der Ton, der ersetzt werden soll, ist nicht mehr da (Clip gelöscht?). Lege die Datei einfach selbst auf die Zeitleiste."); return None; }
    let mut new_id = None;
    ed.edit(|p| { new_id = crate::ops::replace_audio(p, what, &m, at); });
    if let Some(id) = new_id {
        ed.select(Some(id), false);
        ed.show_note(&format!("Ton ersetzt durch {} (Lautstärke 100 %, ohne weitere Tonbearbeitung). Strg+Z macht es rückgängig.", m.name));
    }
    new_id
}

// ---------------------------------------------------------------------------------------------
// In Audacity bearbeiten: Ton ausgeben, Audacity öffnen, den Ordner beobachten und den bearbeiteten Ton
// von selbst übernehmen.

struct Watch {
    _monitor: gio::FileMonitor,
    dir: PathBuf,
    /// Dateiname ohne Endung, unter dem der Ton ausgegeben wurde (Audacity schlägt ihn beim Exportieren vor)
    stem: String,
    target: AudioWhat,
    project: PathBuf,
    since: std::time::SystemTime,
    n: u32,
    /// Datei → (Größe, Änderungszeit) beim letzten Übernehmen
    taken: std::collections::HashMap<PathBuf, (u64, std::time::SystemTime)>,
    pending: std::collections::HashSet<PathBuf>,
}

thread_local! {
    static WATCHES: RefCell<Vec<Rc<RefCell<Watch>>>> = const { RefCell::new(Vec::new()) };
}

fn is_audio(p: &Path) -> bool {
    matches!(p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref(), Some("wav" | "flac" | "mp3" | "ogg" | "opus" | "m4a" | "aiff" | "aif"))
}

fn is_snapshot(p: &Path) -> bool {
    p.file_stem().map(|s| s.to_string_lossy().contains("-audacity-")).unwrap_or(false)
}

pub fn edit_in_audacity(ed: &Rc<Editor>, what: AudioWhat) {
    let Some(win) = ed.window() else { return };
    ed.pause();
    ed.save();
    let project = ed.st.borrow().project.clone();
    let proj_path = ed.st.borrow().path.clone();
    if crate::engine::audio_project(&project, what, false).is_none() { ed.show_note("Hier ist kein Ton."); return; }
    let dir = ton_dir(ed);
    let stem = file_stem(&project, what);
    let path = free_name(&dir, &stem, "wav");
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(stem);
    ed.show_note("Ton für Audacity wird vorbereitet …");
    let weak = Rc::downgrade(ed);
    let path2 = path.clone();
    let path_s = path.to_string_lossy().to_string();
    run_export(&project, what, false, &path_s, |_| {}, move |r| {
        let Some(e) = weak.upgrade() else { return };
        if let Err(err) = r { e.show_note(&format!("Ton für Audacity konnte nicht geschrieben werden: {err}")); return; }
        start_watch(&e, &dir, &stem, what, &proj_path);
        let hint = format!("Zum Zurückholen in Audacity „Datei › Exportieren › Als WAV exportieren“ wählen, Ordner „{}“ im Projekt, Name „{}“ lassen und überschreiben. WS.Video übernimmt den Ton dann von selbst.", TON_DIR, stem);
        if launch_audacity(&path2) {
            e.show_note(&format!("Audacity öffnet {}. {hint}", path2.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
        } else {
            super::message(&win, "Audacity ist nicht installiert",
                &format!("Den Ton habe ich trotzdem schon abgelegt: {}\n\nAudacity installieren (im Terminal):\nsudo pacman -S audacity\n\n{hint}", path2.display()));
        }
    });
}

fn start_watch(ed: &Rc<Editor>, dir: &Path, stem: &str, what: AudioWhat, project: &Path) {
    let Ok(monitor) = gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) else {
        ed.show_note("Den Ordner „ton“ kann ich nicht beobachten. Hole den bearbeiteten Ton mit Rechtsklick › „Ton ersetzen …“.");
        return;
    };
    monitor.set_rate_limit(300);
    let w = Rc::new(RefCell::new(Watch {
        _monitor: monitor.clone(), dir: dir.to_path_buf(), stem: stem.to_string(), target: what, project: project.to_path_buf(),
        since: std::time::SystemTime::now(), n: 0, taken: Default::default(), pending: Default::default(),
    }));
    // Die gerade ausgegebene Datei gilt als schon übernommen
    {
        let f = dir.join(format!("{stem}.wav"));
        if let Ok(m) = std::fs::metadata(&f) { w.borrow_mut().taken.insert(f, (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH))); }
    }
    WATCHES.with(|ws| {
        let mut ws = ws.borrow_mut();
        // dieselbe Datei nur einmal beobachten
        ws.retain(|x| !(x.borrow().dir == dir && x.borrow().stem == stem));
        ws.push(w.clone());
    });
    let weak = Rc::downgrade(ed);
    let ww = Rc::downgrade(&w);
    monitor.connect_changed(move |_, file, other, ev| {
        use gio::FileMonitorEvent as E;
        let f = match ev {
            E::Renamed | E::MovedIn => other.and_then(|o| o.path()).or_else(|| file.path()),
            E::ChangesDoneHint | E::Created | E::Changed => file.path(),
            _ => None,
        };
        let Some(f) = f else { return };
        if !is_audio(&f) || is_snapshot(&f) { return; }
        let Some(w) = ww.upgrade() else { return };
        // Gehört die Datei zu dieser Bearbeitung? Gleicher Name (Audacity schlägt ihn vor) oder als einzige
        let fstem = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let mine = fstem.starts_with(&w.borrow().stem) || WATCHES.with(|ws| ws.borrow().iter().filter(|x| x.borrow().dir == w.borrow().dir).count() == 1);
        if !mine || !w.borrow_mut().pending.insert(f.clone()) { return; }
        settle(weak.clone(), Rc::downgrade(&w), f, None);
    });
}

/// Warten, bis Audacity die Datei fertig geschrieben hat (Größe und Zeit bleiben eine Sekunde gleich), dann übernehmen.
fn settle(ed: std::rc::Weak<Editor>, w: std::rc::Weak<RefCell<Watch>>, f: PathBuf, last: Option<(u64, std::time::SystemTime)>) {
    glib::timeout_add_local_once(std::time::Duration::from_millis(1000), move || {
        let Some(w) = w.upgrade() else { return };
        let Some(e) = ed.upgrade() else { return };
        let now = std::fs::metadata(&f).ok().map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)));
        let Some(now) = now else { w.borrow_mut().pending.remove(&f); return };
        if Some(now) != last || now.0 == 0 { settle(Rc::downgrade(&e), Rc::downgrade(&w), f, Some(now)); return; }
        w.borrow_mut().pending.remove(&f);
        let fresh = { let w = w.borrow(); now.1 >= w.since && w.taken.get(&f) != Some(&now) };
        if !fresh { return; }
        if e.st.borrow().path != w.borrow().project { return; }
        w.borrow_mut().taken.insert(f.clone(), now);
        // Eigene Kopie, damit die Vorschau die neue Fassung lädt und Audacity die Datei weiter überschreiben kann
        let snap = {
            let mut w = w.borrow_mut();
            w.n += 1;
            let ext = f.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| "wav".into());
            w.dir.join(format!("{}-audacity-{}.{ext}", w.stem, w.n))
        };
        if let Err(err) = std::fs::copy(&f, &snap) { e.show_note(&format!("Bearbeiteter Ton konnte nicht übernommen werden: {err}")); return; }
        let target = w.borrow().target;
        if let Some(id) = apply_replacement(&e, target, &snap.to_string_lossy()) {
            w.borrow_mut().target = AudioWhat::Clip(id);
            e.show_note(&format!("Ton aus Audacity übernommen ({}). Strg+Z macht es rückgängig.", f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
        }
    });
}

/// Menü beim Rechtsklick auf eine Spur oder einen Clip mit Ton.
pub fn context_menu(ed: &Rc<Editor>, what: AudioWhat, x: f64, y: f64) {
    let pop = gtk::Popover::new();
    pop.set_parent(&ed.timeline);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.set_has_arrow(true);
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 2);
    bx.set_margin_top(6); bx.set_margin_bottom(6); bx.set_margin_start(6); bx.set_margin_end(6);
    pop.set_child(Some(&bx));
    pop.connect_closed(|p| { let p = p.clone(); glib::idle_add_local_once(move || p.unparent()); });
    let track = matches!(what, AudioWhat::Track(_));
    let items: [(&str, &str, u8); 3] = if track {
        [("Tonspur exportieren …", "Ganze Spur als WAV oder FLAC speichern, ab 0:00", 0),
         ("Tonspur in Audacity bearbeiten", "Spur so ausgeben, wie sie zu hören ist, in Audacity öffnen; nach dem Exportieren dort übernimmt WS.Video den Ton von selbst", 1),
         ("Tonspur ersetzen …", "Ton dieser Spur durch eine Datei ersetzen, die bei 0:00 beginnt", 2)]
    } else {
        [("Ton exportieren …", "Ton dieses Clips als WAV oder FLAC speichern", 0),
         ("In Audacity bearbeiten", "Ton so ausgeben, wie er zu hören ist, in Audacity öffnen; nach dem Exportieren dort übernimmt WS.Video den Ton von selbst", 1),
         ("Ton ersetzen …", "Ton dieses Clips durch eine Datei ersetzen (zum Beispiel nach dem Bearbeiten)", 2)]
    };
    let weak = Rc::downgrade(ed);
    for (text, tip, act) in items {
        let b = gtk::Button::with_label(text);
        b.add_css_class("flat");
        b.set_tooltip_text(Some(tip));
        if let Some(l) = b.child().and_downcast::<gtk::Label>() { l.set_xalign(0.0); }
        let (w, pop) = (weak.clone(), pop.clone());
        b.connect_clicked(move |_| {
            pop.popdown();
            let Some(e) = w.upgrade() else { return };
            match act { 0 => open(&e, Some(what)), 1 => edit_in_audacity(&e, what), _ => replace_dialog(&e, what) }
        });
        bx.append(&b);
    }
    pop.popup();
}
