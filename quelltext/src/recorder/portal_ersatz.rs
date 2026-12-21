//! Bildschirmquelle unter Windows und macOS: Es gibt kein Auswahlfenster des Systems, WS.Video nimmt den
//! im Feld „Monitor“ gewählten Bildschirm direkt auf (Windows: Desktop Duplication über
//! d3d11screencapturesrc, macOS: avfvideosrc). Gleiche Schnittstelle wie portal.rs unter Linux.
use super::{hypr, Fd};

pub struct ScreenSource {
    /// Griff des Monitors (Windows: HMONITOR, macOS: CGDirectDisplayID)
    pub node: u32,
    pub handle: isize,
    pub size: Option<(i32, i32)>,
    pub position: Option<(i32, i32)>,
    pub cursor_hidden: bool,
    pub restore_token: Option<String>,
    pub window: bool,
    pub virtual_source: bool,
    pub workspace: String,
    pub output: Option<String>,
}

impl ScreenSource {
    fn from_monitor(name: Option<&str>, hide_cursor: bool) -> anyhow::Result<ScreenSource> {
        let mons = hypr::monitors_with_handle();
        let pick = name.and_then(|n| mons.iter().position(|(_, m)| m.name == n))
            .or_else(|| { let f = hypr::focused_monitor()?; mons.iter().position(|(_, m)| m.name == f) })
            .or(if mons.is_empty() { None } else { Some(0) })
            .ok_or_else(|| anyhow::anyhow!("Kein Bildschirm gefunden."))?;
        let (handle, m) = &mons[pick];
        Ok(ScreenSource {
            node: pick as u32, handle: *handle,
            size: Some((m.pw as i32, m.ph as i32)), position: Some((m.x as i32, m.y as i32)),
            cursor_hidden: hide_cursor, restore_token: None, window: false, virtual_source: false,
            workspace: String::new(), output: Some(m.name.clone()),
        })
    }

    /// Ohne Auswahlfenster: der Bildschirm, auf dem der Zeiger steht
    pub async fn open(hide_cursor: bool, _restore: Option<String>) -> anyhow::Result<ScreenSource> { Self::from_monitor(None, hide_cursor) }
    pub async fn open_workspace(_workspace: &str, _hide_cursor: bool) -> anyhow::Result<ScreenSource> {
        anyhow::bail!("Arbeitsbereiche gibt es nur unter Hyprland.")
    }
    pub async fn open_monitor(output: &str, hide_cursor: bool) -> anyhow::Result<ScreenSource> { Self::from_monitor(Some(output), hide_cursor) }
    pub async fn fd(&self) -> anyhow::Result<Fd> { Ok(Fd) }
    pub async fn close(&self) {}
    pub fn is_direct(&self) -> bool { true }
    pub fn describe(&self) -> String {
        let size = self.size.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default();
        match &self.output { Some(m) => format!("{size} ({m})"), None => size }
    }
}
