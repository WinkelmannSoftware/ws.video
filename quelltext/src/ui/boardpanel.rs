//! Rechte Leiste für einen Whiteboard-Abschnitt: alle Elemente in der Reihenfolge, in der sie angelegt
//! wurden (Zeit, Art, ein/aus, löschen), darunter das ausgewählte Element (Text und Farbe).
use super::editor::Editor;
use super::{hbox, label, vbox};
use crate::model::*;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub struct BoardPanel {
    pub root: gtk::Box,
    list: gtk::Box,
    edit: gtk::Box,
    edit_title: gtk::Label,
    text: gtk::TextView,
    text_row: gtk::Box,
    color: gtk::ColorDialogButton,
    /// Inhalt der Liste beim letzten Aufbau (gleich = nichts neu bauen)
    sig: RefCell<String>,
    updating: Cell<bool>,
    ed: Weak<Editor>,
}

/// Schlüssel des Textes im Zustand eines Elements (None = Element hat keinen Text)
fn text_key(st: &serde_json::Value) -> Option<&'static str> {
    match st.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "text" | "card" => Some("text"),
        "marker" => Some("label"),
        _ => None,
    }
}

impl BoardPanel {
    pub fn new(ed: &Rc<Editor>, parent: &gtk::Box) -> Rc<BoardPanel> {
        let root = vbox(6);
        root.set_margin_top(10);
        root.append(&label("Whiteboard-Elemente", "ws-h"));
        let hint = label("Jedes Element erscheint zu seiner Zeit und bleibt bis zum Ende des Abschnitts. Klick in der Vorschau wählt ein Element, Ziehen verschiebt es, Doppelklick ändert den Text, Entf löscht es.", "ws-dim ws-small");
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        root.append(&hint);
        let list = vbox(2);
        root.append(&list);

        let edit = vbox(6);
        edit.set_margin_top(8);
        let edit_title = label("", "ws-h");
        edit_title.set_xalign(0.0);
        edit.append(&edit_title);
        let color = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        let crow = hbox(8);
        crow.append(&label("Farbe", "ws-dim ws-small"));
        let sp = hbox(0);
        sp.set_hexpand(true);
        crow.append(&sp);
        crow.append(&color);
        edit.append(&crow);
        let text_row = vbox(4);
        let text = gtk::TextView::new();
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.set_top_margin(6);
        text.set_bottom_margin(6);
        text.set_left_margin(6);
        text.set_right_margin(6);
        let tsc = gtk::ScrolledWindow::builder().child(&text).min_content_height(90).max_content_height(260).propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        tsc.add_css_class("ws-textbox");
        text_row.append(&tsc);
        edit.append(&text_row);
        root.append(&edit);
        parent.append(&root);

        let p = Rc::new(BoardPanel { root, list, edit, edit_title, text, text_row, color, sig: RefCell::new(String::new()), updating: Cell::new(false), ed: Rc::downgrade(ed) });
        {
            // Tippen ändert das Element sofort (wie bei Text-Clips)
            let w = Rc::downgrade(&p);
            p.text.buffer().connect_changed(move |_| { if let Some(p) = w.upgrade() { if !p.updating.get() { p.apply_text(); } } });
        }
        {
            let w = Rc::downgrade(&p);
            p.color.connect_rgba_notify(move |b| {
                let Some(p) = w.upgrade() else { return };
                if p.updating.get() { return; }
                let Some(ed) = p.ed.upgrade() else { return };
                let Some(item) = ed.st.borrow().board_item.clone() else { return };
                let hex = super::hex(&b.rgba());
                ed.edit_board_item(&item, |it| { if let Some(o) = it.state.as_object_mut() { o.insert("color".into(), serde_json::json!(hex)); } });
            });
        }
        p
    }

    fn apply_text(&self) {
        let Some(ed) = self.ed.upgrade() else { return };
        let Some(item) = ed.st.borrow().board_item.clone() else { return };
        let b = self.text.buffer();
        let t = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
        ed.edit_board_item_typing(&item, |it| {
            let Some(k) = text_key(&it.state) else { return };
            if let Some(o) = it.state.as_object_mut() { o.insert(k.into(), serde_json::json!(t)); }
        });
    }

    /// Anzeigen (nur für einen Whiteboard-Abschnitt) und auf den Stand bringen
    pub fn refresh(&self, ed: &Editor, clip: Option<&Clip>) {
        let Some(c) = clip.filter(|c| c.kind == Kind::Board) else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        let (sel, fps) = { let st = ed.st.borrow(); (st.board_item.clone(), st.project.fps) };
        let mut items: Vec<&BoardItem> = c.board.iter().collect();
        items.sort_by(|a, b| a.t.total_cmp(&b.t));
        let sig = format!("{}|{:.3}|{:.3}|{:?}|{}", c.id, c.start, c.inpoint, sel, items.iter().map(|i| format!("{}:{:.3}:{}:{}", i.id, i.t, i.off, crate::annot::board_item_label(&i.state))).collect::<Vec<_>>().join(";"));
        if *self.sig.borrow() != sig {
            *self.sig.borrow_mut() = sig;
            while let Some(w) = self.list.first_child() { self.list.remove(&w); }
            for it in &items {
                let row = hbox(4);
                let chosen = sel.as_deref() == Some(it.id.as_str());
                let at = c.start + crate::annot::board_item_time(c, it);
                let time = gtk::Button::with_label(&format_time(at, fps));
                time.add_css_class("ws-flat");
                time.add_css_class("ws-small");
                time.set_tooltip_text(Some("Zu diesem Zeitpunkt springen"));
                let name = gtk::Button::with_label(&crate::annot::board_item_label(&it.state));
                name.add_css_class("ws-flat");
                name.set_hexpand(true);
                if let Some(l) = name.child().and_then(|c| c.downcast::<gtk::Label>().ok()) {
                    l.set_xalign(0.0);
                    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                }
                if chosen { name.add_css_class("ws-primary"); }
                if it.off { name.set_opacity(0.45); }
                let eye = super::icon_button(if it.off { "eye-off" } else { "eye" }, "", if it.off { "Einblenden" } else { "Ausblenden (bleibt in der Liste, kommt nicht ins Video)" });
                eye.add_css_class("ws-flat");
                let del = super::icon_button("delete", "", "Element löschen");
                del.add_css_class("ws-flat");
                row.append(&time);
                row.append(&name);
                row.append(&eye);
                row.append(&del);
                self.list.append(&row);
                let id = it.id.clone();
                let w = self.ed.clone();
                // Springen: ein Bild nach dem Erscheinen, damit das Element sicher zu sehen ist
                let jump = at + 1.0 / fps.max(1) as f64;
                time.connect_clicked(move |_| { if let Some(e) = w.upgrade() { e.seek(jump); } });
                let (w, iid) = (self.ed.clone(), id.clone());
                name.connect_clicked(move |_| {
                    let Some(e) = w.upgrade() else { return };
                    if e.st.borrow().playhead < jump - 1e-6 { e.seek(jump); }
                    e.select_board_item(Some(iid.clone()));
                });
                let (w, iid) = (self.ed.clone(), id.clone());
                eye.connect_clicked(move |_| { if let Some(e) = w.upgrade() { e.edit_board_item(&iid, |it| it.off = !it.off); } });
                let (w, iid) = (self.ed.clone(), id);
                del.connect_clicked(move |_| { if let Some(e) = w.upgrade() { e.delete_board_item(&iid); } });
            }
            if items.is_empty() { self.list.append(&label("Keine Elemente in diesem Abschnitt.", "ws-dim ws-small")); }
        }
        // ausgewähltes Element
        let chosen = sel.and_then(|id| c.board.iter().find(|i| i.id == id));
        self.edit.set_visible(chosen.is_some());
        if let Some(it) = chosen {
            self.updating.set(true);
            self.edit_title.set_text(&crate::annot::board_item_label(&it.state));
            let col = it.state.get("color").and_then(|v| v.as_str()).unwrap_or("#ff3d3d");
            self.color.set_rgba(&super::rgba(col));
            let key = text_key(&it.state);
            self.text_row.set_visible(key.is_some());
            if let Some(k) = key {
                let want = it.state.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let b = self.text.buffer();
                let have = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
                if !self.text.has_focus() && have != want { b.set_text(&want); }
            }
            self.updating.set(false);
        }
    }

    /// Schreibmarke in den Text des ausgewählten Elements (Doppelklick in der Vorschau)
    pub fn focus_text(&self) {
        if self.text_row.is_visible() && self.text.grab_focus() {
            // alles markieren: gleich lostippen ersetzt den Text
            let b = self.text.buffer();
            b.select_range(&b.start_iter(), &b.end_iter());
        }
    }
}
