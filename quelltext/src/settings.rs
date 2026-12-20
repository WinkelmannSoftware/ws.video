//! Einstellungen (Aufnahme-Vorgaben, zuletzt geöffnete Projekte) als JSON in ~/.config/ws-video.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub recent: Vec<String>,
    pub rec_screen: bool,
    pub rec_camera: bool,
    pub rec_mic: bool,
    pub rec_system: bool,
    pub camera_device: String,
    pub mic_device: String,
    pub system_device: String,
    pub rec_fps: u32,
    pub rec_hardware: bool,
    /// Größe der Bildschirmaufnahme: "auto", "original", "1440" oder "1080"
    pub rec_size: String,
    pub rec_cursor_data: bool,
    pub restore_token: String,
    /// Aktivem Bildschirm folgen: zweite Quelle und die Monitore beider Quellen (Namen aus Hyprland, leer = automatisch)
    pub rec_follow: bool,
    pub restore_token2: String,
    pub rec_monitor1: String,
    pub rec_monitor2: String,
    pub export_dir: String,
    pub export_hardware: bool,
    pub export_codec: u32,
    pub export_quality: u32,
    /// Kamera-Hintergrund für neue Aufnahmen (0 Original, 1 entfernen, 2 unscharf, 3 Bild).
    /// Bleibt aus Gründen der Verträglichkeit erhalten; maßgeblich sind `cam_bg_on` und `cam_bg_kind`.
    pub cam_bg_mode: u32,
    pub cam_bg_image: String,
    /// Hintergrund der Kamera austauschen ja/nein und wie (1 entfernen, 2 unscharf, 3 Bild; 0 = noch nicht gesetzt)
    pub cam_bg_on: bool,
    pub cam_bg_kind: u32,
    /// zweite Kamera: eingeschaltet, Gerät, Hintergrund (standardmäßig unverändert)
    pub rec_camera2: bool,
    pub camera2_device: String,
    pub cam2_bg_on: bool,
    pub cam2_bg_kind: u32,
    pub cam2_bg_image: String,
    /// AppImage-Datei, für die schon nach dem Eintrag ins Startmenü gefragt wurde
    pub menu_asked: String,
    /// Whiteboard während der Aufnahme: an/aus, Schritt-Anleitung erstellen, Farbe, Stärke (0..2),
    /// Ausblenden nach Sekunden (0 = bleibt), Leiste rechts, Abstand der Leiste von oben (Pixel)
    pub wb_on: bool,
    pub wb_guide: bool,
    pub wb_color: String,
    pub wb_width: u32,
    pub wb_fade: f64,
    pub wb_right: bool,
    pub wb_top: i32,
    /// Editor: Breite der linken und rechten Leiste und Höhe der Zeitleiste in Pixeln,
    /// nachdem man den Teiler gezogen hat (0 = passt sich dem Fenster an)
    pub ed_left: i32,
    pub ed_right: i32,
    pub ed_bottom: i32,
    /// Spracherkennung: eingebundene oder heruntergeladene Modelldatei (leer = im Modellordner suchen)
    pub speech_model: String,
    /// lokale KI (Ollama): Modellname, leer = automatisch wählen
    pub ai_model: String,
    /// YouTube-Suchvorschläge in die Anfrage nehmen
    pub ai_search: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            speech_model: String::new(),
            ai_model: String::new(),
            ai_search: true,
            recent: Vec::new(),
            rec_screen: true,
            rec_camera: false,
            rec_mic: true,
            rec_system: false,
            camera_device: String::new(),
            mic_device: String::new(),
            system_device: String::new(),
            rec_fps: 30,
            rec_hardware: true,
            rec_size: "auto".to_string(),
            rec_cursor_data: true,
            restore_token: String::new(),
            rec_follow: false,
            restore_token2: String::new(),
            rec_monitor1: String::new(),
            rec_monitor2: String::new(),
            export_dir: String::new(),
            export_hardware: true,
            export_codec: 0,
            export_quality: 1,
            cam_bg_mode: 0,
            cam_bg_image: String::new(),
            cam_bg_on: false,
            cam_bg_kind: 0,
            rec_camera2: false,
            camera2_device: String::new(),
            cam2_bg_on: false,
            cam2_bg_kind: 1,
            cam2_bg_image: String::new(),
            menu_asked: String::new(),
            wb_on: false,
            wb_guide: false,
            wb_color: "#ff3d3d".into(),
            wb_width: 1,
            wb_fade: 0.0,
            wb_right: false,
            wb_top: 160,
            ed_left: 0,
            ed_right: 0,
            ed_bottom: 0,
        }
    }
}

fn path() -> PathBuf {
    let d = gtk::glib::user_config_dir().join("ws-video");
    let _ = std::fs::create_dir_all(&d);
    d.join("einstellungen.json")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        // Einstellungen bis 0.9.0 kannten nur eine Auswahl (0 = Original): in Schalter und Art aufteilen
        if s.cam_bg_kind == 0 {
            s.cam_bg_on = s.cam_bg_mode > 0;
            s.cam_bg_kind = if s.cam_bg_mode > 0 { s.cam_bg_mode.min(3) } else { 1 };
        }
        s.cam_bg_kind = s.cam_bg_kind.clamp(1, 3);
        s.cam2_bg_kind = s.cam2_bg_kind.clamp(1, 3);
        s
    }
    /// Hintergrund-Modus der Kamera `n` (1 oder 2) für neue Aufnahmen: 0 = Original, sonst 1 bis 3; dazu das Bild.
    pub fn cam_bg(&self, n: usize) -> (u32, String) {
        if n == 2 {
            (if self.cam2_bg_on { self.cam2_bg_kind.clamp(1, 3) } else { 0 }, self.cam2_bg_image.clone())
        } else {
            (if self.cam_bg_on { self.cam_bg_kind.clamp(1, 3) } else { 0 }, self.cam_bg_image.clone())
        }
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) { let _ = std::fs::write(path(), s); }
    }
    pub fn add_recent(&mut self, p: &str) {
        self.recent.retain(|x| x != p);
        self.recent.insert(0, p.to_string());
        self.recent.truncate(12);
        self.save();
    }
    pub fn recent_existing(&self) -> Vec<String> {
        self.recent.iter().filter(|p| std::path::Path::new(p).exists()).cloned().collect()
    }
}

pub fn videos_dir() -> PathBuf {
    let base = gtk::glib::user_special_dir(gtk::glib::UserDirectory::Videos).unwrap_or_else(|| gtk::glib::home_dir().join("Videos"));
    let d = base.join("WS.Video");
    let _ = std::fs::create_dir_all(&d);
    d
}
