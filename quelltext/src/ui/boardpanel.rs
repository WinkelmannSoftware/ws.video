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
    end_label: gtk::Label,
    end_clear: gtk::Button,
    fade_in: gtk::SpinButton,
    fade_out: gtk::SpinButton,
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
        let hint = label("Jeder Abschnitt ist eine eigene Spur, jedes Element darin ein eigener Balken: kein Video, sondern Text, Pfeil, Karte … und jederzeit bearbeitbar. In der Zeitleiste ziehen verschiebt ein Element in der Zeit, an den Kanten ändert es Beginn und Ende, die Punkte oben stellen Ein- und Ausblenden ein. In der Vorschau: Klick wählt, Ziehen verschiebt, Doppelklick öffnet die Werkzeuge der Aufnahme. Strg+C / Strg+V kopiert ein Element, Entf löscht es.", "ws-dim ws-small");
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        root.append(&hint);
        let open = gtk::Button::with_label("Whiteboard bearbeiten");
        open.add_css_class("ws-primary");
        open.set_tooltip_text(Some("Dieselbe Zeichenfläche und Leiste wie bei der Aufnahme über der Vorschau (auch per Doppelklick). Esc beendet."));
        {
            let w = Rc::downgrade(ed);
            open.connect_clicked(move |_| {
                let Some(e) = w.upgrade() else { return };
                let (clip, item) = { let st = e.st.borrow(); (st.sel.first().copied(), st.board_item.clone()) };
                if let Some(clip) = clip { super::wbedit::enter(&e, clip, item); }
            });
        }
        root.append(&open);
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
        // Ende: wann das Element wieder verschwindet
        let erow = hbox(6);
        let end_label = label("", "ws-dim ws-small");
        end_label.set_xalign(0.0);
        end_label.set_hexpand(true);
        end_label.set_wrap(true);
        let end_here = gtk::Button::with_label("Hier ausblenden");
        end_here.add_css_class("ws-small");
        end_here.set_tooltip_text(Some("Das Element verschwindet am Abspielkopf"));
        let end_clear = gtk::Button::with_label("Bis zum Ende");
        end_clear.add_css_class("ws-small");
        end_clear.set_tooltip_text(Some("Das Element bleibt bis zum Ende des Abschnitts"));
        // Text oben, Knöpfe darunter, damit die rechte Leiste nicht breiter wird
        edit.append(&end_label);
        let sp3 = hbox(0);
        sp3.set_hexpand(true);
        erow.append(&sp3);
        erow.append(&end_here);
        erow.append(&end_clear);
        edit.append(&erow);
        // Ein- und Ausblenden in Sekunden (je eine Zeile, damit die Leiste schmal bleibt)
        let fade_row = |name: &str, tip: &str| {
            let row = hbox(6);
            let l = label(name, "ws-dim ws-small");
            l.set_xalign(0.0);
            l.set_hexpand(true);
            row.append(&l);
            let b = gtk::SpinButton::with_range(0.0, 5.0, 0.1);
            b.set_digits(1);
            b.set_width_chars(4);
            b.set_tooltip_text(Some(tip));
            row.append(&b);
            row.append(&label("s", "ws-dim ws-small"));
            edit.append(&row);
            b
        };
        let fade_in = fade_row("Einblenden", "Sekunden, in denen das Element weich erscheint (0 = sofort)");
        let fade_out = fade_row("Ausblenden", "Sekunden, in denen das Element weich verschwindet (0 = sofort)");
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

        {
            let w = Rc::downgrade(ed);
            end_here.connect_clicked(move |_| {
                let Some(e) = w.upgrade() else { return };
                let (item, ph, clip) = { let st = e.st.borrow(); (st.board_item.clone(), st.playhead, st.sel.first().and_then(|id| st.project.clip(*id)).map(|c| (c.start, c.inpoint))) };
                let (Some(item), Some((start, inpoint))) = (item, clip) else { return };
                let u = ph - start + inpoint;
                e.edit_board_item(&item, |it| { if u > it.t + 1e-3 { it.until = Some((u * 10000.0).round() / 10000.0); } });
            });
            let w = Rc::downgrade(ed);
            end_clear.connect_clicked(move |_| {
                let Some(e) = w.upgrade() else { return };
                let Some(item) = e.st.borrow().board_item.clone() else { return };
                e.edit_board_item(&item, |it| it.until = None);
            });
        }
        let p = Rc::new(BoardPanel { root, list, edit, edit_title, text, text_row, color, end_label, end_clear, fade_in, fade_out, sig: RefCell::new(String::new()), updating: Cell::new(false), ed: Rc::downgrade(ed) });
        {
            // Tippen ändert das Element sofort (wie bei Text-Clips)
            let w = Rc::downgrade(&p);
            p.text.buffer().connect_changed(move |_| { if let Some(p) = w.upgrade() { if !p.updating.get() { p.apply_text(); } } });
        }
        for out in [false, true] {
            let w = Rc::downgrade(&p);
            let b = if out { p.fade_out.clone() } else { p.fade_in.clone() };
            b.connect_value_changed(move |b| {
                let Some(p) = w.upgrade() else { return };
                if p.updating.get() { return; }
                let Some(ed) = p.ed.upgrade() else { return };
                let (Some(item), Some(cid)) = ({ let st = ed.st.borrow(); (st.board_item.clone(), st.sel.first().copied()) }) else { return };
                let v = (b.value() * 100.0).round() / 100.0;
                ed.edit_coalesced(&format!("board_fade:{cid}:{item}:{out}"), |pr| {
                    let Some(c) = pr.clip_mut(cid) else { return };
                    let dur = c.duration;
                    let Some(it) = c.board.iter().find(|i| i.id == item).cloned() else { return };
                    let len = (crate::annot::board_item_end(c, &it) - crate::annot::board_item_time(c, &it)).clamp(0.0, dur);
                    if let Some(it) = c.board.iter_mut().find(|i| i.id == item) {
                        if out { it.fade_out = v.min((len - it.fade_in).max(0.0)); } else { it.fade_in = v.min((len - it.fade_out).max(0.0)); }
                    }
                });
            });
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
        let sig = format!("{}|{:.3}|{:.3}|{:.3}|{:?}|{}", c.id, c.start, c.inpoint, c.duration, sel, items.iter().map(|i| format!("{}:{:.3}:{:?}:{}:{}", i.id, i.t, i.until, i.off, crate::annot::board_item_label(&i.state))).collect::<Vec<_>>().join(";"));
        if *self.sig.borrow() != sig {
            *self.sig.borrow_mut() = sig;
            while let Some(w) = self.list.first_child() { self.list.remove(&w); }
            for it in &items {
                let row = hbox(4);
                let chosen = sel.as_deref() == Some(it.id.as_str());
                let at = c.start + crate::annot::board_item_time(c, it);
                let until = crate::annot::board_item_until(c, it);
                let time = gtk::Button::with_label(&if until.is_finite() { format!("{}–{}", format_time(at, fps), format_time(c.start + until.max(0.0), fps)) } else { format_time(at, fps) });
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
            let until = crate::annot::board_item_until(c, it);
            self.end_label.set_text(&if until.is_finite() { format!("Verschwindet bei {}", format_time(c.start + until.max(0.0), fps)) } else { "Bleibt bis zum Ende des Abschnitts".to_string() });
            self.end_clear.set_visible(until.is_finite());
            if !self.fade_in.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) { self.fade_in.set_value(it.fade_in); }
            if !self.fade_out.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) { self.fade_out.set_value(it.fade_out); }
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

}
