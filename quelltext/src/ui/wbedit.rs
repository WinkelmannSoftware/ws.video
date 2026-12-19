//! Whiteboard-Abschnitt im Editor nachbearbeiten: dieselbe Zeichenfläche und Leiste wie bei der
//! Aufnahme liegen über der Vorschau. Jede Änderung geht sofort in die Elemente des Clips
//! (mit Rückgängig-Schritt); erst der Export setzt alles zu einem Video zusammen.

use super::editor::Editor;
use crate::model::{BoardItem, Kind};
use gtk::prelude::*;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Session {
    pub clip: u64,
    pub tafel: crate::whiteboard::Tafel,
    /// in dieser Sitzung gelöschte Elemente: kommen sie per Rückgängig zurück, behalten sie ihre Zeit
    removed: Rc<RefCell<HashMap<String, BoardItem>>>,
}

/// Läuft gerade eine Bearbeitung (für diesen Clip)?
pub fn active(ed: &Editor) -> Option<u64> { ed.wb.borrow().as_ref().map(|s| s.clip) }

/// Zeit im Clip am Abspielkopf (Sekunden ab Clipbeginn) und ob der Abspielkopf im Clip steht
fn local_time(ed: &Editor, clip: u64) -> Option<f64> {
    let st = ed.st.borrow();
    let c = st.project.clip(clip)?;
    let t = st.playhead - c.start;
    (t >= -1e-6 && t < c.duration - 1e-6).then_some(t.max(0.0))
}

/// Bearbeiten beginnen (Doppelklick auf einen Abschnitt oder Knopf in der Liste)
pub fn enter(ed: &Rc<Editor>, clip: u64, select: Option<String>) {
    if active(ed) == Some(clip) {
        if let (Some(s), Some(i)) = (ed.wb.borrow().as_ref(), select) { s.tafel.select(vec![i]); }
        return;
    }
    leave(ed);
    let (start, dur, fps) = {
        let st = ed.st.borrow();
        let Some(c) = st.project.clip(clip).filter(|c| c.kind == Kind::Board) else { return };
        (c.start, c.duration, st.project.fps.max(1) as f64)
    };
    // Abspielkopf in den Abschnitt: ans Ende, dann ist alles zu sehen
    if local_time(ed, clip).is_none() { ed.seek((start + dur - 1.0 / fps).max(start)); }
    if ed.engine.borrow().is_playing() { ed.toggle_play(); }
    crate::annot::set_board_editing(Some(clip));
    let removed: Rc<RefCell<HashMap<String, BoardItem>>> = Rc::new(RefCell::new(HashMap::new()));
    let view = {
        let w = Rc::downgrade(ed);
        Box::new(move || -> ([f64; 4], [f64; 4]) {
            let Some(e) = w.upgrade() else { return ([0.0, 0.0, 1.0, 1.0], [0.0; 4]) };
            let v = super::canvas::view(&e);
            let st = e.st.borrow();
            let (pw, ph) = (st.project.width as f64, st.project.height as f64);
            let r = st.project.clip(clip).map(|c| (c.x, c.y, c.w, c.h)).unwrap_or((0.0, 0.0, pw, ph));
            let (x, y) = v.to_widget(r.0, r.1);
            ([x, y, r.2 * v.s, r.3 * v.s], [v.ox, v.oy, pw * v.s, ph * v.s])
        }) as Box<dyn Fn() -> ([f64; 4], [f64; 4])>
    };
    let sink: Rc<dyn Fn(&Value)> = {
        let (w, rm) = (Rc::downgrade(ed), removed.clone());
        Rc::new(move |v: &Value| { if let Some(e) = w.upgrade() { apply(&e, clip, &rm, v); } })
    };
    let on_exit: Rc<dyn Fn()> = { let w = Rc::downgrade(ed); Rc::new(move || { if let Some(e) = w.upgrade() { leave(&e); } }) };
    let undo: Rc<dyn Fn(bool)> = { let w = Rc::downgrade(ed); Rc::new(move |redo| { if let Some(e) = w.upgrade() { if redo { e.redo() } else { e.undo() } } }) };
    let s = crate::settings::Settings::load();
    let opts = crate::whiteboard::Opts {
        monitor: String::new(),
        right: false,
        top: 12,
        color: if s.wb_color.is_empty() { crate::whiteboard::COLORS[0].0.to_string() } else { s.wb_color.clone() },
        width: (s.wb_width as usize).min(crate::whiteboard::WIDTHS.len() - 1),
        fade: 0.0,
        draw: true,
        // eigene Kennungen für im Editor gezeichnete Elemente
        prefix: "e".into(),
        hidden: false,
    };
    let objects = visible(ed, clip);
    let tafel = crate::whiteboard::Tafel::new(opts, objects, view, sink, on_exit, undo);
    tafel.continue_numbers(highest_number(ed, clip));
    ed.canvas_overlay.add_overlay(&tafel.area());
    ed.canvas_overlay.add_overlay(&tafel.bar());
    if let Some(i) = select { tafel.select(vec![i]); }
    tafel.focus();
    *ed.wb.borrow_mut() = Some(Session { clip, tafel, removed });
    refresh_preview(ed);
    ed.show_note("Whiteboard bearbeiten: dieselben Werkzeuge wie bei der Aufnahme. Neue Elemente erscheinen am Abspielkopf. Esc oder der rote Knopf beendet.");
}

/// Bearbeiten beenden
pub fn leave(ed: &Editor) {
    let Some(s) = ed.wb.borrow_mut().take() else { return };
    s.tafel.finish();
    // Farbe und Stärke für das nächste Mal merken
    let o = s.tafel.opts();
    let mut set = crate::settings::Settings::load();
    if set.wb_color != o.color || set.wb_width as usize != o.width {
        set.wb_color = o.color.clone();
        set.wb_width = o.width as u32;
        set.save();
    }
    ed.canvas_overlay.remove_overlay(&s.tafel.area());
    ed.canvas_overlay.remove_overlay(&s.tafel.bar());
    crate::annot::set_board_editing(None);
    refresh_preview(ed);
    ed.hide_note();
    ed.canvas.grab_focus();
}

/// Vorschau neu zeichnen lassen (der bearbeitete Abschnitt kommt dort nicht vor, solange die Fläche ihn zeigt)
fn refresh_preview(ed: &Editor) {
    ed.sync_engine();
    let ph = ed.st.borrow().playhead;
    ed.engine.borrow_mut().seek(ph);
    ed.canvas.queue_draw();
    ed.timeline.queue_draw();
}

/// Höchste Nummer im ganzen Abschnitt (auch vor oder nach dem Abspielkopf), damit neue Nummern weiterzählen
fn highest_number(ed: &Editor, clip: u64) -> u32 {
    let st = ed.st.borrow();
    st.project.clip(clip).map(|c| c.board.iter()
        .filter(|i| i.state.get("type").and_then(|t| t.as_str()) == Some("marker"))
        .filter_map(|i| i.state.get("label").and_then(|l| l.as_str()).and_then(|l| l.trim().parse::<u32>().ok()))
        .max().unwrap_or(0)).unwrap_or(0)
}

/// Elemente am Abspielkopf
fn visible(ed: &Editor, clip: u64) -> Vec<(String, Value)> {
    let Some(t) = local_time(ed, clip) else { return Vec::new() };
    let st = ed.st.borrow();
    st.project.clip(clip).map(|c| crate::annot::board_visible(c, t)).unwrap_or_default()
}

/// Nach einer Änderung von außen (Liste, Rückgängig) oder einem Sprung: Fläche auf den Stand bringen.
/// Steht der Abspielkopf nicht mehr im Abschnitt oder ist er weg, endet die Bearbeitung.
pub fn reload(ed: &Editor) {
    let Some(clip) = active(ed) else { return };
    let ok = ed.st.borrow().project.clip(clip).map(|c| c.kind == Kind::Board).unwrap_or(false);
    if !ok || local_time(ed, clip).is_none() { leave(ed); return; }
    let objs = visible(ed, clip);
    let highest = highest_number(ed, clip);
    if let Some(s) = ed.wb.borrow().as_ref() { s.tafel.set_objects(objs); s.tafel.continue_numbers(highest); }
}

/// Liste rechts hat ein Element gewählt
pub fn select(ed: &Editor, item: Option<String>) {
    if let Some(s) = ed.wb.borrow().as_ref() { s.tafel.select(item.into_iter().collect()); }
}

/// Eine Änderung der Zeichenfläche in die Elemente des Clips übernehmen
fn apply(ed: &Editor, clip: u64, removed: &Rc<RefCell<HashMap<String, BoardItem>>>, v: &Value) {
    let op = v.get("op").and_then(|o| o.as_str()).unwrap_or("").to_string();
    if !matches!(op.as_str(), "add" | "update" | "remove" | "clear") { return; }
    let id = v.get("id").and_then(|o| o.as_str()).unwrap_or("").to_string();
    let mut state = v.clone();
    if let Some(o) = state.as_object_mut() { o.remove("op"); }
    if op == "add" && state.get("type").and_then(|t| t.as_str()) == Some("pointer") { return; }
    let (ph, exists) = {
        let st = ed.st.borrow();
        (st.playhead, st.project.clip(clip).is_some())
    };
    if !exists { return; }
    ed.wb_applying.set(true);
    ed.edit_coalesced("wb-edit", |p| {
        let Some(c) = p.clip_mut(clip) else { return };
        match op.as_str() {
            "add" => {
                if let Some(it) = c.board.iter_mut().find(|i| i.id == id) { it.state = state; return; }
                let (t, until) = match removed.borrow_mut().remove(&id) {
                    Some(old) => (old.t, old.until),
                    None => ((ph - c.start).max(0.0) + c.inpoint, None),
                };
                c.board.push(BoardItem { id: id.clone(), t, state, off: false, until, ..Default::default() });
            }
            "update" => {
                if let (Some(it), Some(f)) = (c.board.iter_mut().find(|i| i.id == id), state.as_object()) {
                    if let Some(o) = it.state.as_object_mut() { for (k, val) in f { o.insert(k.clone(), val.clone()); } }
                }
            }
            "remove" => {
                if let Some(i) = c.board.iter().position(|i| i.id == id) {
                    let it = c.board.remove(i);
                    removed.borrow_mut().insert(it.id.clone(), it);
                }
            }
            _ => {
                // „Alles entfernen“: was gerade zu sehen ist
                let tl = ph - c.start;
                let gone: Vec<String> = crate::annot::board_visible(c, tl).into_iter().map(|o| o.0).collect();
                c.board.retain(|i| {
                    if gone.contains(&i.id) { removed.borrow_mut().insert(i.id.clone(), i.clone()); false } else { true }
                });
            }
        }
    });
    ed.wb_applying.set(false);
}
