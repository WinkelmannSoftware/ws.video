//! Seite „Sprache“: Text erkennen, Untertitel anlegen und prüfen, Wörterbuch, SRT/VTT speichern, Modell einrichten.
use super::editor::Editor;
use super::{hbox, label, vbox};
use crate::sprache::{self as sp, Finding, Reason, Transcript};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub fn action(ed: &Rc<Editor>, a: &str) {
    match a {
        "s_recognize" => recognize(ed),
        "s_review" => review(ed),
        "s_dict" => dictionary(ed),
        "s_export" => export(ed),
        "s_model" => setup(ed, None),
        "s_range" => toggle_range(ed),
        "s_md" => save_md(ed),
        "s_ai" => suggest(ed),
        "s_article" => article(ed),
        _ => {}
    }
}

fn dialog(ed: &Rc<Editor>, title: &str, width: i32) -> Option<(gtk::Window, gtk::Box)> {
    let win = ed.window()?;
    let dlg = gtk::Window::builder().transient_for(&win).modal(true).title(title).default_width(width).build();
    let root = vbox(12);
    for m in ["margin-top", "margin-bottom"] { root.set_property(m, 18); }
    for m in ["margin-start", "margin-end"] { root.set_property(m, 20); }
    dlg.set_child(Some(&root));
    root.append(&label(title, "ws-title"));
    Some((dlg, root))
}

fn wrap(text: &str, class: &str) -> gtk::Label {
    let l = label(text, class);
    l.set_wrap(true);
    l.set_xalign(0.0);
    l
}

/// Ordner, in dem Texte des Projekts liegen (ohne gespeichertes Projekt: der Videoordner)
fn base_dir(ed: &Editor) -> PathBuf {
    let d = ed.project_dir();
    if d.as_os_str().is_empty() { crate::settings::videos_dir() } else { d }
}

// ---------------------------------------------------------------------------------------------
// Modell einrichten

/// Modell herunterladen oder eine vorhandene Datei einbinden. `then` läuft, sobald ein Modell da ist.
pub fn setup(ed: &Rc<Editor>, then: Option<Rc<dyn Fn()>>) {
    let Some((dlg, root)) = dialog(ed, "Spracherkennung einrichten", 560) else { return };
    let cur = sp::current_model();
    root.append(&wrap("Die Spracherkennung läuft komplett auf deinem Rechner (whisper.cpp). Nur das Modell wird einmal geladen, danach geht nichts mehr ins Netz.", "ws-dim"));
    let now = wrap(&match &cur {
        Some(p) => format!("Eingerichtet: {}", p.display()),
        None => "Noch kein Modell eingerichtet.".to_string(),
    }, "ws-small");
    root.append(&now);
    let mut group: Option<gtk::CheckButton> = None;
    let radios: Vec<gtk::CheckButton> = sp::MODELS.iter().map(|m| {
        let b = gtk::CheckButton::new();
        let col = vbox(2);
        col.append(&wrap(m.title, ""));
        col.append(&wrap(m.detail, "ws-dim ws-small"));
        b.set_child(Some(&col));
        match &group { Some(g) => b.set_group(Some(g)), None => { b.set_active(true); group = Some(b.clone()); } }
        root.append(&b);
        b
    }).collect();
    let progress = gtk::ProgressBar::new();
    progress.set_visible(false);
    progress.set_show_text(true);
    root.append(&progress);
    let status = wrap("", "ws-small");
    root.append(&status);
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_file = gtk::Button::with_label("Vorhandene Datei einbinden …");
    b_file.set_tooltip_text(Some("Ein Whisper-Modell (ggml, .bin), das schon auf dem Rechner liegt, zum Beispiel aus WS.Productivity"));
    let b_close = gtk::Button::with_label("Schließen");
    let b_load = gtk::Button::with_label("Herunterladen");
    b_load.add_css_class("ws-primary");
    for b in [&b_file, &b_close, &b_load] { buttons.append(b); }
    root.append(&buttons);

    let job: Rc<RefCell<Option<sp::Download>>> = Rc::new(RefCell::new(None));
    let finish = {
        let (dlg, then) = (dlg.clone(), then.clone());
        let ed = ed.clone();
        Rc::new(move |p: PathBuf| {
            ed.show_note(&format!("Spracherkennung eingerichtet: {}", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
            dlg.close();
            if let Some(t) = &then { t(); }
        })
    };
    {
        let job = job.clone();
        dlg.connect_close_request(move |_| {
            if let Some(mut j) = job.borrow_mut().take() { j.cancel(); }
            glib::Propagation::Proceed
        });
    }
    { let d = dlg.clone(); b_close.connect_clicked(move |_| d.close()); }
    {
        let (dlg2, status, finish) = (dlg.clone(), status.clone(), finish.clone());
        b_file.connect_clicked(move |_| {
            let fd = gtk::FileDialog::builder().title("Whisper-Modell wählen").build();
            let f = gtk::FileFilter::new();
            f.set_name(Some("Whisper-Modell (ggml, .bin)"));
            f.add_suffix("bin");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&f);
            fd.set_filters(Some(&filters));
            let (status, finish) = (status.clone(), finish.clone());
            fd.open(Some(&dlg2), gio::Cancellable::NONE, move |res| {
                let Some(path) = res.ok().and_then(|f| f.path()) else { return };
                match sp::adopt_model(&path) { Ok(p) => finish(p), Err(e) => { status.add_css_class("ws-err"); status.set_text(&e); } }
            });
        });
    }
    {
        let (job, progress, status, finish, b_file2) = (job.clone(), progress.clone(), status.clone(), finish.clone(), b_file.clone());
        b_load.connect_clicked(move |b| {
            let idx = radios.iter().position(|r| r.is_active()).unwrap_or(0);
            let m = &sp::MODELS[idx];
            match sp::Download::start(m) {
                Ok(d) => { *job.borrow_mut() = Some(d); }
                Err(e) => { status.add_css_class("ws-err"); status.set_text(&e); return; }
            }
            b.set_sensitive(false);
            b_file2.set_sensitive(false);
            for r in &radios { r.set_sensitive(false); }
            progress.set_visible(true);
            status.remove_css_class("ws-err");
            status.set_text("Wird geladen. Du kannst das Fenster offen lassen und weiterarbeiten; Schließen bricht ab, beim nächsten Mal geht es an derselben Stelle weiter.");
            let total = m.bytes as f64 / 1e6;
            let (job, progress, status, finish, b, b_file3) = (job.clone(), progress.clone(), status.clone(), finish.clone(), b.clone(), b_file2.clone());
            let radios: Vec<gtk::CheckButton> = radios.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
                let mut g = job.borrow_mut();
                let Some(j) = g.as_mut() else { return glib::ControlFlow::Break };
                progress.set_fraction(j.progress());
                progress.set_text(Some(&format!("{:.0} von {:.0} MB", j.loaded_mb(), total)));
                let Some(r) = j.poll() else { return glib::ControlFlow::Continue };
                *g = None;
                drop(g);
                match r {
                    Ok(p) => finish(p),
                    Err(e) => {
                        status.add_css_class("ws-err");
                        status.set_text(&format!("{e}\nAlternativ das Modell selbst laden und mit „Vorhandene Datei einbinden …“ wählen."));
                        b.set_sensitive(true);
                        b_file3.set_sensitive(true);
                        for r in &radios { r.set_sensitive(true); }
                    }
                }
                glib::ControlFlow::Break
            });
        });
    }
    dlg.present();
}

// ---------------------------------------------------------------------------------------------
// Bereich

/// Blaue und rote Marke ein- oder ausblenden. Neu: vom Abspielkopf bis zum Ende (oder alles, wenn er am Ende steht).
fn toggle_range(ed: &Rc<Editor>) {
    let (has, ph, end) = { let st = ed.st.borrow(); (st.project.speech_range.is_some(), st.playhead, st.project.duration()) };
    if end <= 0.5 { ed.show_note("Im Projekt ist noch nichts, für das ein Bereich passt."); return; }
    if has {
        ed.edit(|p| p.speech_range = None);
        ed.show_note("Bereich entfernt: Erkannt wird wieder alles.");
    } else {
        let a = if ph < end - 1.0 { ph } else { 0.0 };
        ed.edit(|p| p.speech_range = Some((a, end)));
        ed.show_note("Blaue Marke = Anfang, rote = Ende. Zieh sie oben in der Zeitleiste an die Stellen, an denen Text erkannt werden soll.");
    }
}

// ---------------------------------------------------------------------------------------------
// Erkennen

struct Run {
    stage: String,
    frac: f64,
    done: Option<Result<Vec<Transcript>, String>>,
}

/// Text erkennen und Untertitel anlegen (ersetzt vorhandene Untertitel nach Rückfrage)
pub fn recognize(ed: &Rc<Editor>) {
    let Some(model) = sp::current_model() else {
        let e = ed.clone();
        setup(ed, Some(Rc::new(move || recognize(&e))));
        return;
    };
    if sp::progress().is_some() { ed.show_note("Die Texterkennung läuft schon. Den Fortschritt siehst du oben in der Zeitleiste."); return; }
    let (sources, has_subs, range) = {
        let st = ed.st.borrow();
        let range = st.project.speech_range;
        let has = st.project.clips.iter().filter(|c| sp::is_sub_clip(c)).any(|c| c.board.iter().any(|it| {
            let t = c.start + crate::annot::board_item_time(c, it);
            range.map(|(a, b)| t >= a && t < b).unwrap_or(true)
        }));
        (sp::sources(&st.project, &st.sel), has, range)
    };
    if sources.is_empty() { ed.show_note("In diesem Projekt gibt es noch keinen Clip mit Ton."); return; }
    let Some(win) = ed.window() else { return };
    let mut detail = String::from("Jetzt: läuft sofort mit der Hälfte der Kerne, du kannst weiterarbeiten.\nHeute Nacht: um 2 Uhr mit allen Kernen, der Rechner muss dann laufen. Beim nächsten Öffnen des Projekts stehen die Untertitel bereit.");
    if has_subs {
        let what = if range.is_some() { "Die Untertitel zwischen der blauen und der roten Marke werden" } else { "Die vorhandenen Untertitel werden" };
        detail.push_str(&format!("\n\n{what} durch neu erkannte ersetzt, Korrekturen daran gehen verloren (Strg+Z macht es rückgängig)."));
    }
    let d = gtk::AlertDialog::builder().message("Wann soll der Text erkannt werden?").detail(detail)
        .buttons(["Abbrechen", "Heute Nacht (2 Uhr)", "Jetzt erkennen"]).cancel_button(0).default_button(2).modal(true).build();
    let ed = ed.clone();
    d.choose(Some(&win), gio::Cancellable::NONE, move |r| match r {
        Ok(2) => start(&ed, model, sources),
        Ok(1) => night(&ed, range),
        _ => {}
    });
}

/// Für heute Nacht vormerken
fn night(ed: &Rc<Editor>, range: Option<(f64, f64)>) {
    ed.save();
    let path = ed.st.borrow().path.clone();
    if path.as_os_str().is_empty() { ed.show_note("Bitte das Projekt zuerst speichern, dann lässt es sich für die Nacht vormerken."); return; }
    let sel_sources = {
        let st = ed.st.borrow();
        st.project.clips.iter().filter(|c| c.carries_audio() && st.sel.contains(&c.id)).map(|c| c.path.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    };
    let job = sp::NightJob { project: path.to_string_lossy().to_string(), range, sources: sel_sources, ..Default::default() };
    match sp::enqueue(job) {
        Ok(()) => ed.show_note("Vorgemerkt für heute Nacht, 2 Uhr. Rechner bitte anlassen. Morgen beim Öffnen legt WS.Video die Untertitel an."),
        Err(e) => { if let Some(w) = ed.window() { super::message(&w, "Vorgemerkt, aber ohne Zeitgeber", &e); } }
    }
}

/// Nachts erkannte Projekte übernehmen: beim Öffnen und danach jede halbe Minute nachsehen
pub fn watch(ed: &Rc<Editor>) {
    let weak = Rc::downgrade(ed);
    let check = move || -> bool {
        let Some(ed) = weak.upgrade() else { return false };
        let path = ed.st.borrow().path.to_string_lossy().to_string();
        if path.is_empty() || sp::progress().is_some() { return true; }
        let mut q = sp::load_queue();
        let Some(i) = q.iter().position(|j| j.project == path && (j.state == "fertig" || j.state == "fehler")) else { return true };
        let job = q.remove(i);
        let _ = sp::save_queue(&q);
        if job.state == "fehler" { ed.show_note(&format!("Die Texterkennung heute Nacht ging nicht: {}", job.note)); return true; }
        let Some(model) = sp::current_model() else { return true };
        ed.modify(false, |p| p.speech_range = job.range);
        let sources = { let st = ed.st.borrow(); if job.sources.is_empty() { sp::sources(&st.project, &[]) } else { job.sources.clone() } };
        // Der Text liegt schon bereit, die Erkennung ist damit sofort fertig
        start(&ed, model, sources);
        true
    };
    let c = Rc::new(check);
    { let c = c.clone(); glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || { c(); }); }
    glib::timeout_add_seconds_local(30, move || if c() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
}

fn start(ed: &Rc<Editor>, model: PathBuf, sources: Vec<String>) {
    ed.pause();
    ed.save();
    let Some((dlg, root)) = dialog(ed, "Text erkennen", 480) else { return };
    dlg.set_resizable(false);
    // nicht modal: Während der Erkennung kann man weiterarbeiten, der Fortschritt steht auch in der Zeitleiste
    dlg.set_modal(false);
    let range = { let st = ed.st.borrow(); sp::work_range(&st.project, st.project.speech_range) };
    if let Some((a, b)) = range { root.append(&wrap(&format!("Bereich {} bis {} (blaue und rote Marke).", crate::model::format_dur(a), crate::model::format_dur(b)), "ws-dim ws-small")); }
    let stage = wrap("Wird vorbereitet …", "");
    root.append(&stage);
    let progress = gtk::ProgressBar::new();
    root.append(&progress);
    root.append(&wrap(&format!("Läuft auf deinem Rechner mit {} von {} Kernen und niedriger Priorität, du kannst weiterarbeiten. Ein erkannter Ton wird gespeichert und nicht noch einmal erkannt.", sp::threads(), std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0)), "ws-dim ws-small"));
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_hide = gtk::Button::with_label("Ausblenden");
    b_hide.set_tooltip_text(Some("Fenster schließen, die Erkennung läuft weiter (Fortschritt oben in der Zeitleiste)"));
    let b_cancel = gtk::Button::with_label("Abbrechen");
    buttons.append(&b_hide);
    buttons.append(&b_cancel);
    root.append(&buttons);
    let cancel = Arc::new(AtomicBool::new(false));
    { let (c, d) = (cancel.clone(), dlg.clone()); b_cancel.connect_clicked(move |_| { c.store(true, Ordering::Relaxed); d.close(); }); }
    { let d = dlg.clone(); b_hide.connect_clicked(move |_| d.set_visible(false)); }
    dlg.present();
    sp::set_progress(Some(0.0));
    let t0 = std::time::Instant::now();
    crate::crashlog::note(&format!("Texterkennung gestartet: {} Quelle(n), Bereich {:?}, {} Threads", sources.len(), range, sp::threads()));

    let run = Arc::new(Mutex::new(Run { stage: String::new(), frac: 0.0, done: None }));
    let dir = base_dir(ed);
    let dict = sp::load_dict();
    let prompt = sp::prompt(&dict);
    let wins = sp::source_windows(&ed.st.borrow().project, &sources, range);
    {
        let (run, cancel) = (run.clone(), cancel.clone());
        std::thread::spawn(move || {
            let n = wins.len().max(1);
            let mut out = Vec::new();
            for (i, (src, wa, wb)) in wins.iter().enumerate() {
                let r2 = run.clone();
                let stage: Arc<dyn Fn(&str, f64) + Send + Sync> = Arc::new(move |s: &str, f: f64| {
                    let mut g = r2.lock().unwrap();
                    if !s.is_empty() { g.stage = if n > 1 { format!("{s} ({} von {n})", i + 1) } else { s.to_string() }; }
                    g.frac = (i as f64 + f) / n as f64;
                });
                match sp::transcribe_file(&dir, src, (*wa, *wb), &model, &prompt, stage, cancel.clone()) {
                    Ok(t) => out.push(t),
                    Err(e) => { run.lock().unwrap().done = Some(Err(e)); return; }
                }
            }
            run.lock().unwrap().done = Some(Ok(out));
        });
    }
    let ed = ed.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        let (s, f, done) = { let mut g = run.lock().unwrap(); (g.stage.clone(), g.frac, g.done.take()) };
        if !s.is_empty() { stage.set_text(&s); }
        progress.set_fraction(f);
        let shown = (f * 100.0).round();
        if sp::progress().map(|p| (p * 100.0).round() != shown).unwrap_or(true) { sp::set_progress(Some(f)); ed.timeline.queue_draw(); }
        if !dlg.is_visible() && !cancel.load(Ordering::Relaxed) { ed.show_note(&format!("Texterkennung läuft: {shown:.0} %")); }
        let Some(done) = done else { return glib::ControlFlow::Continue };
        sp::set_progress(None);
        ed.timeline.queue_draw();
        dlg.close();
        crate::crashlog::note(&format!("Texterkennung beendet nach {:.0} s: {}", t0.elapsed().as_secs_f64(), match &done { Ok(t) => format!("{} Wörter", t.iter().map(|x| x.words.len()).sum::<usize>()), Err(e) => e.clone() }));
        match done {
            Err(e) if e == "abgebrochen" => ed.show_note("Texterkennung abgebrochen."),
            Err(e) => { if let Some(w) = ed.window() { super::message(&w, "Text erkennen ging nicht", &e); } }
            Ok(ts) => apply(&ed, &ts, range),
        }
        glib::ControlFlow::Break
    });
}

/// Erkannten Text als Untertitel ins Projekt legen, die Anleitung ergänzen und die Prüfliste zeigen
fn apply(ed: &Rc<Editor>, ts: &[Transcript], range: Option<(f64, f64)>) {
    let lines = { let st = ed.st.borrow(); sp::make_lines(&sp::timeline_words_in(&st.project, ts, range), 42) };
    if lines.is_empty() { ed.show_note("Im Ton wurde keine Sprache erkannt."); return; }
    let mut id = None;
    ed.edit(|p| { id = sp::put_subtitles_in(p, &lines, range); });
    // Schritt-Anleitung der Aufnahme: neue Fassung mit dem Gesagten unter jedem Bild
    let dir = ed.project_dir();
    let mut guide = String::new();
    if let Some(mic) = ts.iter().find(|t| std::path::Path::new(&t.source).parent() == Some(dir.as_path()) && t.source.ends_with("mikrofon.mka")) {
        match crate::anleitung::with_speech(&dir, &mic.words, None) {
            Ok(Some(f)) => guide = format!(" Anleitung mit Text: {}.", f.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            Ok(None) => {}
            Err(e) => eprintln!("ws-video: Anleitung mit Text: {e}"),
        }
    }
    let n = sp::review(&ed.st.borrow().project, &sp::load_dict()).len();
    ed.select(id, false);
    let check = if n == 0 { " Keine Stelle zur Prüfung.".to_string() } else { format!(" {n} {} zur Prüfung.", if n == 1 { "Stelle" } else { "Stellen" }) };
    ed.show_note(&format!("{} Untertitel angelegt.{check}{guide}", lines.len()));
    if n > 0 { review(ed); }
}

// ---------------------------------------------------------------------------------------------
// Prüfen

fn context_markup(f: &Finding) -> String {
    let t = &f.text;
    match t.find(&f.word) {
        Some(i) => format!("{}<b><span foreground=\"#ffb74d\">{}</span></b>{}", glib::markup_escape_text(&t[..i]), glib::markup_escape_text(&f.word), glib::markup_escape_text(&t[i + f.word.len()..])),
        None => glib::markup_escape_text(t).to_string(),
    }
}

/// Prüfliste: jede unsichere oder verdächtige Stelle mit Vorschlag. Nichts wird ohne dich geändert.
pub fn review(ed: &Rc<Editor>) {
    if !ed.st.borrow().project.clips.iter().any(sp::is_sub_clip) {
        ed.show_note("Noch keine Untertitel. Zuerst „Text erkennen“.");
        return;
    }
    let Some((dlg, root)) = dialog(ed, "Untertitel prüfen", 720) else { return };
    dlg.set_default_height(560);
    let head = wrap("", "ws-dim");
    root.append(&head);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("ws-list");
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).min_content_height(320).build();
    root.append(&scroll);
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_dict = gtk::Button::with_label("Wörterbuch …");
    let b_close = gtk::Button::with_label("Fertig");
    b_close.add_css_class("ws-primary");
    buttons.append(&b_dict);
    buttons.append(&b_close);
    root.append(&buttons);
    { let d = dlg.clone(); b_close.connect_clicked(move |_| d.close()); }

    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let changed = Rc::new(std::cell::Cell::new(false));
    let f = {
        let (ed, list, head, fill2, changed) = (ed.clone(), list.clone(), head.clone(), fill.clone(), changed.clone());
        Rc::new(move || {
            while let Some(c) = list.first_child() { list.remove(&c); }
            let dict = sp::load_dict();
            let found = sp::review(&ed.st.borrow().project, &dict);
            head.set_text(&if found.is_empty() {
                "Alles geprüft. Es gibt keine unsicheren Stellen mehr.".to_string()
            } else {
                format!("{} {}. Orange markiert ist das Wort, um das es geht. „Übernehmen“ schreibt den Text aus dem Feld in den Untertitel, „Passt so“ lässt ihn, wie er ist. Ein Klick auf die Zeile springt zur Stelle.", found.len(), if found.len() == 1 { "Stelle" } else { "Stellen" })
            });
            for f in found {
                let row = vbox(6);
                for m in ["margin-top", "margin-bottom"] { row.set_property(m, 8); }
                for m in ["margin-start", "margin-end"] { row.set_property(m, 6); }
                let top = hbox(10);
                top.append(&label(&crate::model::format_dur(f.t), "ws-dim ws-small"));
                let why = match (&f.reason, &f.suggestion) {
                    (Reason::Dict, Some(s)) => format!("Wörterbuch: gemeint ist wohl „{s}“"),
                    _ => "Unsicher erkannt: bitte anhören".to_string(),
                };
                top.append(&label(&why, "ws-small"));
                row.append(&top);
                let ctx = gtk::Label::new(None);
                ctx.set_markup(&context_markup(&f));
                ctx.set_wrap(true);
                ctx.set_xalign(0.0);
                row.append(&ctx);
                let act = hbox(6);
                let entry = gtk::Entry::new();
                entry.set_text(f.suggestion.as_deref().unwrap_or(&f.word));
                entry.set_hexpand(true);
                let b_play = gtk::Button::with_label("Anhören");
                b_play.set_tooltip_text(Some("Spielt die Stelle ab"));
                let b_take = gtk::Button::with_label("Übernehmen");
                b_take.add_css_class("ws-primary");
                let b_ok = gtk::Button::with_label("Passt so");
                let b_add = gtk::Button::with_label("Ins Wörterbuch");
                b_add.set_tooltip_text(Some("Übernimmt den Text aus dem Feld und merkt ihn als Begriff für künftige Erkennungen"));
                for w in [entry.clone().upcast::<gtk::Widget>(), b_play.clone().upcast(), b_take.clone().upcast(), b_ok.clone().upcast(), b_add.clone().upcast()] { act.append(&w); }
                row.append(&act);
                let jump = { let (ed, f) = (ed.clone(), f.clone()); move || { ed.pause(); ed.seek(f.t); ed.select(Some(f.clip), false); ed.select_board_item(Some(f.item.clone())); } };
                { let j = jump.clone(); let g = gtk::GestureClick::new(); g.connect_released(move |_, _, _, _| j()); ctx.add_controller(g); }
                {
                    let (ed, j) = (ed.clone(), jump.clone());
                    b_play.connect_clicked(move |_| {
                        j();
                        ed.toggle_play();
                        let e = ed.clone();
                        glib::timeout_add_seconds_local_once(4, move || e.pause());
                    });
                }
                let done: Rc<dyn Fn(Option<String>, bool)> = {
                    let (ed, f, fill, changed) = (ed.clone(), f.clone(), fill2.clone(), changed.clone());
                    Rc::new(move |new: Option<String>, dict_add: bool| {
                        changed.set(true);
                        if dict_add { if let Some(n) = &new { if let Err(e) = sp::add_to_dict(n) { eprintln!("ws-video: Wörterbuch: {e}"); } } }
                        ed.edit(|p| sp::resolve(p, &f, new.as_deref()));
                        let r = fill.borrow().clone();
                        if let Some(r) = r { glib::idle_add_local_once(move || r()); }
                    })
                };
                { let (e, d) = (entry.clone(), done.clone()); b_take.connect_clicked(move |_| d(Some(e.text().to_string()), false)); }
                { let (e, d) = (entry.clone(), done.clone()); entry.connect_activate(move |_| d(Some(e.text().to_string()), false)); }
                { let d = done.clone(); b_ok.connect_clicked(move |_| d(None, false)); }
                { let (e, d) = (entry.clone(), done.clone()); b_add.connect_clicked(move |_| d(Some(e.text().to_string()), true)); }
                list.append(&row);
            }
        })
    };
    *fill.borrow_mut() = Some(f.clone());
    {
        let (ed, f) = (ed.clone(), f.clone());
        b_dict.connect_clicked(move |_| { let f = f.clone(); dictionary_then(&ed, Some(Rc::new(move || f()))); });
    }
    // Kreis aus Rückruf und Liste beim Schließen auflösen
    {
        let (fill, ed) = (fill.clone(), ed.clone());
        dlg.connect_close_request(move |_| {
            *fill.borrow_mut() = None;
            if changed.get() { refresh_guide(&ed); }
            glib::Propagation::Proceed
        });
    }
    f();
    dlg.present();
}

/// Die Anleitung mit gesprochenem Text an die korrigierten Untertitel angleichen (dieselbe Fassung neu schreiben)
fn refresh_guide(ed: &Rc<Editor>) {
    let dir = ed.project_dir();
    if dir.as_os_str().is_empty() { return; }
    let Some(ver) = crate::anleitung::speech_version(&dir) else { return };
    let mic = dir.join("mikrofon.mka").to_string_lossy().to_string();
    let words = sp::words_from_subtitles(&ed.st.borrow().project, &mic);
    if words.is_empty() { return; }
    match crate::anleitung::with_speech(&dir, &words, Some(&ver)) {
        Ok(Some(_)) => ed.show_note("Korrekturen auch in die Schritt-Anleitung übernommen."),
        Ok(None) => {}
        Err(e) => eprintln!("ws-video: Anleitung auffrischen: {e}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Wörterbuch

pub fn dictionary(ed: &Rc<Editor>) { dictionary_then(ed, None) }

fn dictionary_then(ed: &Rc<Editor>, then: Option<Rc<dyn Fn()>>) {
    let Some((dlg, root)) = dialog(ed, "Wörterbuch", 520) else { return };
    dlg.set_default_height(520);
    root.append(&wrap("Ein Begriff je Zeile, genau so geschrieben, wie er im Untertitel stehen soll (Namen, Programme, Fachwörter). Die Erkennung bekommt die Begriffe als Vorgabe, und die Prüfliste schlägt sie vor, wenn ein Wort ähnlich klingt.", "ws-dim"));
    let view = gtk::TextView::new();
    view.set_monospace(true);
    view.buffer().set_text(&sp::dict_text());
    let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).min_content_height(280).build();
    root.append(&scroll);
    root.append(&wrap(&format!("Gespeichert in {}", sp::dict_path().display()), "ws-dim ws-small"));
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_close = gtk::Button::with_label("Abbrechen");
    let b_save = gtk::Button::with_label("Speichern");
    b_save.add_css_class("ws-primary");
    buttons.append(&b_close);
    buttons.append(&b_save);
    root.append(&buttons);
    { let d = dlg.clone(); b_close.connect_clicked(move |_| d.close()); }
    {
        let (d, ed) = (dlg.clone(), ed.clone());
        b_save.connect_clicked(move |_| {
            let b = view.buffer();
            let text = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
            match sp::save_dict_text(&text) {
                Ok(()) => { ed.show_note(&format!("Wörterbuch gespeichert ({} Begriffe).", sp::parse_dict(&text).len())); d.close(); if let Some(t) = &then { t(); } }
                Err(e) => { if let Some(w) = ed.window() { super::message(&w, "Wörterbuch nicht gespeichert", &e.to_string()); } }
            }
        });
    }
    dlg.present();
}

// ---------------------------------------------------------------------------------------------
// Speichern

/// Untertitel als SRT (YouTube) oder VTT (Webseiten) speichern
pub fn export(ed: &Rc<Editor>) {
    let lines = sp::subtitle_lines(&ed.st.borrow().project);
    if lines.is_empty() { ed.show_note("Noch keine Untertitel. Zuerst „Text erkennen“."); return; }
    let Some(win) = ed.window() else { return };
    let dir = base_dir(ed);
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "untertitel".into());
    let fd = gtk::FileDialog::builder().title("Untertitel speichern").initial_name(format!("{name}.srt")).build();
    fd.set_initial_folder(Some(&gio::File::for_path(&dir)));
    let f = gtk::FileFilter::new();
    f.set_name(Some("Untertitel (SRT für YouTube, VTT für Webseiten)"));
    f.add_suffix("srt");
    f.add_suffix("vtt");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&f);
    fd.set_filters(Some(&filters));
    let ed = ed.clone();
    fd.save(Some(&win), gio::Cancellable::NONE, move |res| {
        let Some(mut path) = res.ok().and_then(|f| f.path()) else { return };
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext != "srt" && ext != "vtt" { path.set_extension("srt"); }
        let vtt = path.extension().map(|e| e == "vtt").unwrap_or(false);
        let text = if vtt { sp::to_vtt(&lines) } else { sp::to_srt(&lines) };
        match std::fs::write(&path, text) {
            Ok(()) => ed.show_note(&format!("{} Untertitel gespeichert: {}", lines.len(), path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
            Err(e) => { if let Some(w) = ed.window() { super::message(&w, "Untertitel nicht gespeichert", &e.to_string()); } }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Text als Markdown, Vorschläge für YouTube

fn open_path(p: &std::path::Path) {
    let _ = gio::AppInfo::launch_default_for_uri(&crate::engine::path_uri(&p.to_string_lossy()), gio::AppLaunchContext::NONE);
}

fn save_md(ed: &Rc<Editor>) {
    ed.save();
    let res = { let st = ed.st.borrow(); crate::ki::write_transcript(&st.project, &base_dir(ed)) };
    match res {
        Ok(path) => { ed.show_note(&format!("Text gespeichert: text/{}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())); open_path(&path); }
        Err(e) => ed.show_note(&e),
    }
}

fn suggest(ed: &Rc<Editor>) {
    if sp::subtitle_lines(&ed.st.borrow().project).is_empty() { ed.show_note("Noch keine Untertitel. Zuerst „Text erkennen“."); return; }
    ed.save();
    let Some((dlg, root)) = dialog(ed, "Titel, Beschreibung und Vorschaubilder", 560) else { return };
    dlg.set_modal(false);
    let settings = crate::settings::Settings::load();
    let models = crate::ki::ollama_models();
    let model = models.as_ref().ok().and_then(|m| crate::ki::pick_model(m, &settings.ai_model));
    root.append(&wrap("Aus deinem gesprochenen Text entstehen zwei Dateien im Projektordner unter text/: der ganze Text als Markdown und Vorschläge mit 3 Titeln, 3 Beschreibungen (mit Kapiteln) und Suchbegriffen. Dazu 3 Vorschaubilder aus deinem Video mit einer Frage als Überschrift, je mit neongrünem und neonblauem Rahmen.", ""));
    let status = match (&models, &model) {
        (Err(_), _) => format!("Die lokale KI (Ollama) läuft nicht. Dann entsteht eine fertige Anfrage, die du in Claude oder ChatGPT einfügst. Einrichten im Terminal:\nsudo pacman -S ollama && sudo systemctl enable --now ollama && ollama pull {}", crate::ki::MODEL_HINT),
        (Ok(_), None) => format!("Ollama läuft, hat aber noch kein Modell. Im Terminal: ollama pull {}", crate::ki::MODEL_HINT),
        (Ok(_), Some(m)) => format!("Lokale KI: {m}. Läuft komplett auf deinem Rechner und dauert ein paar Minuten, du kannst weiterarbeiten."),
    };
    let (status, cmd) = match status.split_once('\n') { Some((a, b)) => (a.to_string(), Some(b.to_string())), None => (status, None) };
    root.append(&wrap(&status, "ws-dim ws-small"));
    if let Some(cmd) = cmd {
        let e = gtk::Entry::new();
        e.set_text(&cmd);
        e.set_editable(false);
        root.append(&e);
    }
    let search = gtk::CheckButton::new();
    search.set_active(settings.ai_search);
    let row = hbox(8);
    row.append(&search);
    let sl = wrap("Echte Suchbegriffe dazunehmen (YouTube-Suchvorschläge). Dafür gehen nur ein paar Stichwörter an Google.", "");
    sl.set_hexpand(true);
    row.append(&sl);
    { let search = search.clone(); let g = gtk::GestureClick::new(); g.connect_released(move |_, _, _, _| if search.is_sensitive() { search.set_active(!search.is_active()); }); sl.add_controller(g); }
    root.append(&row);
    let stage = wrap("", "");
    stage.set_selectable(true);
    root.append(&stage);
    let spinner = gtk::Spinner::new();
    root.append(&spinner);
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_folder = gtk::Button::with_label("Ordner öffnen");
    let b_copy = gtk::Button::with_label("Anfrage kopieren (für Claude/ChatGPT)");
    let b_go = gtk::Button::with_label(if model.is_some() { "Vorschläge erstellen" } else { "Anfrage erstellen" });
    b_go.add_css_class("ws-primary");
    b_copy.set_visible(false);
    buttons.append(&b_folder);
    buttons.append(&b_copy);
    buttons.append(&b_go);
    root.append(&buttons);
    let dir = base_dir(ed);
    { let td = crate::ki::text_dir(&dir); b_folder.connect_clicked(move |_| { let _ = std::fs::create_dir_all(&td); open_path(&td); }); }
    let request: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    {
        let request = request.clone();
        let dlg = dlg.clone();
        b_copy.connect_clicked(move |_| {
            if let Some(text) = request.borrow().as_ref().and_then(|p| std::fs::read_to_string(p).ok()) { dlg.clipboard().set_text(&text); }
        });
    }
    {
        let ed = ed.clone();
        let (stage, spinner, b_copy, search) = (stage.clone(), spinner.clone(), b_copy.clone(), search.clone());
        let wanted = settings.ai_model.clone();
        b_go.connect_clicked(move |b| {
            b.set_sensitive(false);
            search.set_sensitive(false);
            spinner.start();
            let with_search = search.is_active();
            let mut s = crate::settings::Settings::load();
            if s.ai_search != with_search { s.ai_search = with_search; s.save(); }
            let project = ed.st.borrow().project.clone();
            let (dir, wanted) = (dir.clone(), wanted.clone());
            let msg: Arc<Mutex<String>> = Arc::new(Mutex::new("Wird vorbereitet …".into()));
            let done: Arc<Mutex<Option<Result<crate::ki::Result_, String>>>> = Arc::new(Mutex::new(None));
            {
                let (msg, done) = (msg.clone(), done.clone());
                std::thread::spawn(move || {
                    crate::crashlog::note("KI-Vorschläge gestartet");
                    let m2 = msg.clone();
                    let r = crate::ki::run(&project, &dir, with_search, &wanted, &move |t: &str| { *m2.lock().unwrap() = t.to_string(); });
                    crate::crashlog::note(&format!("KI-Vorschläge beendet: {}", if r.is_ok() { "ok" } else { "Fehler" }));
                    *done.lock().unwrap() = Some(r);
                });
            }
            let (stage, spinner, b_copy, request, b) = (stage.clone(), spinner.clone(), b_copy.clone(), request.clone(), b.clone());
            glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
                let Some(r) = done.lock().unwrap().take() else { stage.set_text(&msg.lock().unwrap()); return glib::ControlFlow::Continue };
                spinner.stop();
                b.set_sensitive(true);
                b.set_label("Noch einmal");
                match r {
                    Ok(r) => {
                        *request.borrow_mut() = Some(r.request.clone());
                        b_copy.set_visible(true);
                        let mut t = String::from("Fertig. Im Ordner text/:\n• ");
                        t.push_str(&r.text_md.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                        if let Some(f) = &r.suggestions { t.push_str(&format!("\n• {}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())); }
                        if !r.thumbs.is_empty() { t.push_str(&format!("\n• {} Vorschaubilder (vorschaubild-…png)", r.thumbs.len())); }
                        t.push_str(&format!("\n• {} (zum Einfügen in Claude oder ChatGPT)", r.request.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
                        if !r.note.is_empty() { t.push_str(&format!("\n\n{}", r.note)); }
                        stage.set_text(&t);
                        if let Some(f) = &r.suggestions { open_path(f); }
                    }
                    Err(e) => stage.set_text(&format!("Das ging nicht: {e}")),
                }
                glib::ControlFlow::Break
            });
        });
    }
    dlg.present();
}

fn article(ed: &Rc<Editor>) {
    if sp::subtitle_lines(&ed.st.borrow().project).is_empty() { ed.show_note("Noch keine Untertitel. Zuerst „Text erkennen“."); return; }
    ed.save();
    let Some((dlg, root)) = dialog(ed, "Artikel für die Webseite", 560) else { return };
    dlg.set_modal(false);
    let settings = crate::settings::Settings::load();
    let models = crate::ki::ollama_models();
    let model = models.as_ref().ok().and_then(|m| crate::ki::pick_model(m, &settings.ai_model));
    root.append(&wrap("Aus deinem gesprochenen Text schreibt die lokale KI einen persönlichen Artikel: welches Problem du hattest und wie du es Schritt für Schritt gelöst hast. Ohne YouTube-Sprache: „auf meinem Kanal“ wird zu „auf meiner Webseite“, Zuschauer zu Lesern. Dazu ein Bild aus der Aufnahme zu jedem Abschnitt und ein Titelbild mit neongrünem Rahmen. Alles liegt danach im Projektordner unter text/.", ""));
    let status = match (&models, &model) {
        (Err(_), _) => "Die lokale KI (Ollama) läuft nicht. Dann entsteht eine fertige Anfrage, die du in Claude oder ChatGPT einfügst.".to_string(),
        (Ok(_), None) => format!("Ollama läuft, hat aber noch kein Modell. Im Terminal: ollama pull {}", crate::ki::MODEL_HINT),
        (Ok(_), Some(m)) => format!("Lokale KI: {m}. Läuft komplett auf deinem Rechner und dauert einige Minuten, du kannst weiterarbeiten."),
    };
    root.append(&wrap(&status, "ws-dim ws-small"));
    let stage = wrap("", "");
    stage.set_selectable(true);
    root.append(&stage);
    let spinner = gtk::Spinner::new();
    root.append(&spinner);
    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    let b_rules = gtk::Button::with_label("Ersetzungen …");
    b_rules.set_tooltip_text(Some("Liste „gesagt => im Artikel“ bearbeiten, z. B. auf meinem Kanal => auf meiner Webseite"));
    let b_folder = gtk::Button::with_label("Ordner öffnen");
    let b_copy = gtk::Button::with_label("Anfrage kopieren");
    let b_go = gtk::Button::with_label(if model.is_some() { "Artikel schreiben" } else { "Anfrage erstellen" });
    b_go.add_css_class("ws-primary");
    b_copy.set_visible(false);
    for b in [&b_rules, &b_folder, &b_copy, &b_go] { buttons.append(b); }
    root.append(&buttons);
    b_rules.connect_clicked(|_| { let _ = crate::ki::load_web_rules(); open_path(&crate::ki::web_rules_path()); });
    let dir = base_dir(ed);
    { let td = crate::ki::text_dir(&dir); b_folder.connect_clicked(move |_| { let _ = std::fs::create_dir_all(&td); open_path(&td); }); }
    let request: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    {
        let request = request.clone();
        let dlg = dlg.clone();
        b_copy.connect_clicked(move |_| {
            if let Some(text) = request.borrow().as_ref().and_then(|p| std::fs::read_to_string(p).ok()) { dlg.clipboard().set_text(&text); }
        });
    }
    {
        let ed = ed.clone();
        let (stage, spinner, b_copy) = (stage.clone(), spinner.clone(), b_copy.clone());
        let wanted = settings.ai_model.clone();
        b_go.connect_clicked(move |b| {
            b.set_sensitive(false);
            spinner.start();
            let project = ed.st.borrow().project.clone();
            let (dir, wanted) = (dir.clone(), wanted.clone());
            let msg: Arc<Mutex<String>> = Arc::new(Mutex::new("Wird vorbereitet …".into()));
            let done: Arc<Mutex<Option<Result<crate::ki::ArticleResult, String>>>> = Arc::new(Mutex::new(None));
            {
                let (msg, done) = (msg.clone(), done.clone());
                std::thread::spawn(move || {
                    crate::crashlog::note("Artikel gestartet");
                    let m2 = msg.clone();
                    let r = crate::ki::run_article(&project, &dir, &wanted, &move |t: &str| { *m2.lock().unwrap() = t.to_string(); });
                    crate::crashlog::note(&format!("Artikel beendet: {}", if r.is_ok() { "ok" } else { "Fehler" }));
                    *done.lock().unwrap() = Some(r);
                });
            }
            let (stage, spinner, b_copy, request, b) = (stage.clone(), spinner.clone(), b_copy.clone(), request.clone(), b.clone());
            glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
                let Some(r) = done.lock().unwrap().take() else { stage.set_text(&msg.lock().unwrap()); return glib::ControlFlow::Continue };
                spinner.stop();
                b.set_sensitive(true);
                b.set_label("Noch einmal");
                let fname = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                match r {
                    Ok(r) => {
                        *request.borrow_mut() = Some(r.request.clone());
                        b_copy.set_visible(true);
                        let mut t = String::from("Fertig. Im Ordner text/:");
                        if let Some(f) = &r.article { t.push_str(&format!("\n• {}\n• artikel-bilder/ (Titelbild und {} Bilder)", fname(f), r.images)); }
                        t.push_str(&format!("\n• {} (zum Einfügen in Claude oder ChatGPT)", fname(&r.request)));
                        if !r.note.is_empty() { t.push_str(&format!("\n\n{}", r.note)); }
                        stage.set_text(&t);
                        if let Some(f) = &r.article { open_path(f); }
                    }
                    Err(e) => stage.set_text(&format!("Das ging nicht: {e}")),
                }
                glib::ControlFlow::Break
            });
        });
    }
    dlg.present();
}
