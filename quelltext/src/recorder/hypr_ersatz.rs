//! Ersatz für die Hyprland-Anbindung unter Windows und macOS: Monitore, Zeigerposition und aktives Fenster
//! kommen direkt vom System. `available()` meldet hier, dass Zeiger und Monitore bekannt sind; damit nimmt
//! WS.Video ohne Mauszeiger im Bild auf und zeichnet den Zeiger selbst (Zoom, Klick-Ringe).
//! Koordinaten: Windows in echten Bildpunkten (das Programm ist DPI-bewusst), macOS in Punkten.
use crate::cursordata::Monitor;

pub fn available() -> bool { true }

/// Hyprland-Befehle gibt es hier nicht
pub fn request(_cmd: &str) -> Option<String> { None }
pub fn monitor_workspaces() -> Vec<(String, i64, i64)> { vec![] }
pub fn active_workspace(_monitor: &str) -> Option<String> { None }
pub fn client(_title: &str) -> Option<(bool, bool, i64)> { None }
pub fn binds() -> Vec<(u64, String)> { vec![] }
pub fn workspace_capture_monitor(_size: Option<(i32, i32)>, _assigned: &[String], _own: &str) -> Option<String> { None }

pub fn pick_monitor_by_size(mons: &[Monitor], size: (i32, i32), assigned: &[String], own: &str) -> Option<String> {
    let fits: Vec<&Monitor> = mons.iter().filter(|m| m.pw as i32 == size.0 && m.ph as i32 == size.1).collect();
    fits.iter().find(|m| assigned.iter().any(|a| a == &m.name))
        .or_else(|| fits.iter().find(|m| m.name != own))
        .or_else(|| fits.first())
        .map(|m| m.name.clone())
}

pub struct RecWindow {
    pub rect: [f64; 4],
    pub monitor: String,
    pub monitor_rect: [f64; 4],
}
/// Fenster-Aufnahmen gibt es hier (noch) nicht, nur ganze Monitore
pub fn recorded_window(_size: Option<(i32, i32)>) -> Option<RecWindow> { None }

/// Monitor, auf dem der Zeiger gerade steht (wie unter Hyprland der Monitor mit dem Fokus)
pub fn focused_monitor() -> Option<String> {
    let (x, y) = cursor_pos()?;
    monitors().into_iter().find(|m| x >= m.x && y >= m.y && x < m.x + m.w && y < m.y + m.h).map(|m| m.name)
}

#[cfg(windows)]
mod sys {
    use super::Monitor;
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowTextW, MONITORINFOF_PRIMARY};

    unsafe extern "system" fn collect(h: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
        let out = &mut *(data as *mut Vec<(HMONITOR, Monitor, bool)>);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut _) != 0 {
            let r = info.monitorInfo.rcMonitor;
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            let dev = String::from_utf16_lossy(&info.szDevice[..len]);
            // „\\.\DISPLAY2“ → „Bildschirm 2“
            let name = dev.trim_start_matches("\\\\.\\").replace("DISPLAY", "Bildschirm ");
            let (w, h2) = ((r.right - r.left) as f64, (r.bottom - r.top) as f64);
            out.push((h, Monitor { name, x: r.left as f64, y: r.top as f64, w, h: h2, pw: w as u32, ph: h2 as u32, scale: 1.0 },
                      info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0));
        }
        1
    }

    /// Monitore mit Griff (HMONITOR), der Hauptmonitor zuerst
    pub fn monitors_with_handle() -> Vec<(isize, Monitor)> {
        let mut v: Vec<(HMONITOR, Monitor, bool)> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(collect), &mut v as *mut _ as LPARAM); }
        v.sort_by_key(|m| !m.2);
        v.into_iter().map(|(h, m, _)| (h as isize, m)).collect()
    }

    pub fn cursor_pos() -> Option<(f64, f64)> {
        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } == 0 { return None; }
        Some((p.x as f64, p.y as f64))
    }

    pub fn active_window() -> Option<String> {
        let w = unsafe { GetForegroundWindow() };
        if w.is_null() { return None; }
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(w, buf.as_mut_ptr(), buf.len() as i32) };
        Some(String::from_utf16_lossy(&buf[..n.max(0) as usize]))
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::Monitor;
    use core_graphics::display::CGDisplay;
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    /// Monitore mit Nummer (CGDirectDisplayID), der Hauptmonitor zuerst
    pub fn monitors_with_handle() -> Vec<(isize, Monitor)> {
        let ids = CGDisplay::active_displays().unwrap_or_default();
        let mut out: Vec<(isize, Monitor, bool)> = ids.iter().enumerate().map(|(i, &id)| {
            let d = CGDisplay::new(id);
            let b = d.bounds();
            let (pw, ph) = d.display_mode().map(|m| (m.pixel_width() as u32, m.pixel_height() as u32)).unwrap_or((d.pixels_wide() as u32, d.pixels_high() as u32));
            let scale = if b.size.width > 0.0 { pw as f64 / b.size.width } else { 1.0 };
            (id as isize, Monitor { name: format!("Bildschirm {}", i + 1), x: b.origin.x, y: b.origin.y, w: b.size.width, h: b.size.height, pw, ph, scale }, d.is_main())
        }).collect();
        out.sort_by_key(|m| !m.2);
        out.into_iter().map(|(h, m, _)| (h, m)).collect()
    }

    pub fn cursor_pos() -> Option<(f64, f64)> {
        let src = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
        let ev = CGEvent::new(src).ok()?;
        let p = ev.location();
        Some((p.x, p.y))
    }

    pub fn active_window() -> Option<String> { None }
}

pub use sys::monitors_with_handle;

pub fn monitors() -> Vec<Monitor> { monitors_with_handle().into_iter().map(|(_, m)| m).collect() }
pub fn cursor_pos() -> Option<(f64, f64)> { sys::cursor_pos() }
pub fn active_window() -> Option<String> { sys::active_window() }
