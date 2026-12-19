//! SOP-Symbole (WS.Desktop, gleiche IDs wie in WS Remote): Stempel für das Whiteboard und die Schritt-Anleitung.
//! Die Bilder sind ins Programm eingebaut und werden bei Bedarf als PNG in einen Ordner geschrieben, damit sie wie
//! jedes Bild in der Zeitleiste liegen. Gespeichert wird die Symbol-ID, nicht das Bild: So bleibt die Bedeutung
//! erhalten, auch wenn sich die Darstellung ändert.
use std::path::{Path, PathBuf};

/// ID, deutsche Bezeichnung, Bild (256 × 256, farbiger Kreis mit weißem Symbol)
pub const SYMBOLS: [(&str, &str, &[u8]); 21] = [
    ("ws-click", "Mausklick", include_bytes!("../paket/sop-symbole/ws-click.png")),
    ("ws-select", "Auswahl", include_bytes!("../paket/sop-symbole/ws-select.png")),
    ("ws-keyboard", "Tastatureingabe", include_bytes!("../paket/sop-symbole/ws-keyboard.png")),
    ("ws-settings", "Einstellung", include_bytes!("../paket/sop-symbole/ws-settings.png")),
    ("ws-warning", "Warnung", include_bytes!("../paket/sop-symbole/ws-warning.png")),
    ("ws-tip", "Tipp", include_bytes!("../paket/sop-symbole/ws-tip.png")),
    ("ws-error", "Fehler", include_bytes!("../paket/sop-symbole/ws-error.png")),
    ("ws-success", "Erfolg", include_bytes!("../paket/sop-symbole/ws-success.png")),
    ("ws-detail", "Detail", include_bytes!("../paket/sop-symbole/ws-detail.png")),
    ("ws-security", "Sicherheit", include_bytes!("../paket/sop-symbole/ws-security.png")),
    ("ws-pin", "Merkhilfe", include_bytes!("../paket/sop-symbole/ws-pin.png")),
    ("ws-sequence", "Reihenfolge", include_bytes!("../paket/sop-symbole/ws-sequence.png")),
    ("ws-step-1", "Schritt 1", include_bytes!("../paket/sop-symbole/ws-step-1.png")),
    ("ws-step-2", "Schritt 2", include_bytes!("../paket/sop-symbole/ws-step-2.png")),
    ("ws-step-3", "Schritt 3", include_bytes!("../paket/sop-symbole/ws-step-3.png")),
    ("ws-step-4", "Schritt 4", include_bytes!("../paket/sop-symbole/ws-step-4.png")),
    ("ws-step-5", "Schritt 5", include_bytes!("../paket/sop-symbole/ws-step-5.png")),
    ("ws-step-6", "Schritt 6", include_bytes!("../paket/sop-symbole/ws-step-6.png")),
    ("ws-step-7", "Schritt 7", include_bytes!("../paket/sop-symbole/ws-step-7.png")),
    ("ws-step-8", "Schritt 8", include_bytes!("../paket/sop-symbole/ws-step-8.png")),
    ("ws-step-9", "Schritt 9", include_bytes!("../paket/sop-symbole/ws-step-9.png")),
];

pub fn label(id: &str) -> Option<&'static str> { SYMBOLS.iter().find(|s| s.0 == id).map(|s| s.1) }
pub fn bytes(id: &str) -> Option<&'static [u8]> { SYMBOLS.iter().find(|s| s.0 == id).map(|s| s.2) }
pub const SIZE: u32 = 256;

/// Bild des Symbols in `dir` ablegen (falls noch nicht da) und den Pfad liefern
pub fn file_in(dir: &Path, id: &str) -> Option<PathBuf> {
    let data = bytes(id)?;
    let f = dir.join(format!("{id}.png"));
    if std::fs::metadata(&f).map(|m| m.len() as usize == data.len()).unwrap_or(false) { return Some(f); }
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&f, data).ok()?;
    Some(f)
}

/// Ablage außerhalb eines Projekts (Zwischenspeicher)
pub fn cache_file(id: &str) -> Option<PathBuf> { file_in(&gtk::glib::user_cache_dir().join("ws-video").join("sop"), id) }
