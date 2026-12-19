//! Hyprland-Anbindung über den IPC-Socket: Monitore und Zeigerposition.
use crate::cursordata::Monitor;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

fn socket_path() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(rt).join("hypr").join(&sig).join(".socket.sock");
        if p.exists() { return Some(p); }
    }
    let old = PathBuf::from("/tmp/hypr").join(&sig).join(".socket.sock");
    if old.exists() { Some(old) } else { None }
}

pub fn available() -> bool { socket_path().is_some() }

pub fn request(cmd: &str) -> Option<String> {
    let mut s = UnixStream::connect(socket_path()?).ok()?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
    let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(300)));
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

pub fn cursor_pos() -> Option<(f64, f64)> {
    let s = request("cursorpos")?;
    let mut it = s.trim().split(',');
    let x: f64 = it.next()?.trim().parse().ok()?;
    let y: f64 = it.next()?.trim().parse().ok()?;
    Some((x, y))
}

/// Je Monitor: Name, Nummer und die Arbeitsumgebung, die er gerade zeigt.
pub fn monitor_workspaces() -> Vec<(String, i64, i64)> {
    let Some(s) = request("j/monitors") else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    v.as_array().cloned().unwrap_or_default().iter().map(|m| (
        m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        m.get("id").and_then(|x| x.as_i64()).unwrap_or(-1),
        m.get("activeWorkspace").and_then(|w| w.get("id")).and_then(|x| x.as_i64()).unwrap_or(-1),
    )).collect()
}

/// Name der Arbeitsumgebung, die der Monitor gerade zeigt (wie `hyprctl monitors`)
pub fn active_workspace(monitor: &str) -> Option<String> {
    let s = request("j/monitors")?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.as_array()?.iter().find(|m| m.get("name").and_then(|n| n.as_str()) == Some(monitor))
        .and_then(|m| m.get("activeWorkspace")).and_then(|w| w.get("name")).and_then(|n| n.as_str()).map(|s| s.to_string())
}

/// Titel des Fensters mit dem Fokus („Programm – Titel“)
pub fn active_window() -> Option<String> {
    let s = request("j/activewindow")?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let title = v.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
    let class = v.get("class").and_then(|t| t.as_str()).unwrap_or("").to_string();
    Some(match (class.is_empty(), title.is_empty()) { (false, false) if !title.to_lowercase().contains(&class.to_lowercase()) => format!("{class} – {title}"), (_, false) => title, (false, true) => class, _ => String::new() })
}

/// Name des Monitors mit dem Fokus
pub fn focused_monitor() -> Option<String> {
    let s = request("j/monitors")?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.as_array()?.iter().find(|m| m.get("focused").and_then(|f| f.as_bool()).unwrap_or(false)).and_then(|m| m.get("name")).and_then(|n| n.as_str()).map(|s| s.to_string())
}

/// Fenster mit genau diesem Titel: (schwebend, angeheftet, Nummer des Monitors)
pub fn client(title: &str) -> Option<(bool, bool, i64)> {
    let s = request("j/clients")?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let c = v.as_array()?.iter().find(|c| c.get("title").and_then(|t| t.as_str()) == Some(title))?.clone();
    Some((
        c.get("floating").and_then(|x| x.as_bool()).unwrap_or(false),
        c.get("pinned").and_then(|x| x.as_bool()).unwrap_or(false),
        c.get("monitor").and_then(|x| x.as_i64()).unwrap_or(-1),
    ))
}

/// Belegte Tasten: (Modifikator-Maske, Taste in Großbuchstaben)
pub fn binds() -> Vec<(u64, String)> {
    let Some(s) = request("j/binds") else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    v.as_array().cloned().unwrap_or_default().iter().map(|b| (
        b.get("modmask").and_then(|x| x.as_u64()).unwrap_or(0),
        b.get("key").and_then(|x| x.as_str()).unwrap_or("").to_uppercase(),
    )).collect()
}

pub fn monitors() -> Vec<Monitor> {
    let Some(s) = request("j/monitors") else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    let mut out = Vec::new();
    for m in v.as_array().cloned().unwrap_or_default() {
        let f = |k: &str| m.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        let scale = if f("scale") > 0.0 { f("scale") } else { 1.0 };
        let (mut pw, mut ph) = (f("width"), f("height"));
        let transform = f("transform") as i32;
        if transform % 2 == 1 { std::mem::swap(&mut pw, &mut ph); }
        out.push(Monitor {
            name: m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            x: f("x"),
            y: f("y"),
            w: pw / scale,
            h: ph / scale,
            pw: pw as u32,
            ph: ph as u32,
            scale,
        });
    }
    out
}

/// Monitor eines aufgenommenen Arbeitsbereichs (Hyprland ab 0.57: Das Portal meldet ihn als „virtuelle“ Quelle in
/// der Bildgröße seines Monitors). Passen mehrere Monitore, zählt der zugeordnete, sonst einer, auf dem WS.Video
/// nicht läuft. None = keiner passt (dann wurde ein Bereich gewählt).
pub fn workspace_capture_monitor(size: Option<(i32, i32)>, assigned: &[String], own: &str) -> Option<String> {
    let (w, h) = size?;
    pick_monitor_by_size(&monitors(), (w, h), assigned, own)
}

pub fn pick_monitor_by_size(mons: &[Monitor], size: (i32, i32), assigned: &[String], own: &str) -> Option<String> {
    let fits: Vec<&Monitor> = mons.iter().filter(|m| m.pw as i32 == size.0 && m.ph as i32 == size.1).collect();
    fits.iter().find(|m| assigned.iter().any(|a| a == &m.name))
        .or_else(|| fits.iter().find(|m| m.name != own))
        .or_else(|| fits.first())
        .map(|m| m.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arbeitsbereich_monitor() {
        let m = |name: &str, pw: u32, ph: u32| Monitor { name: name.into(), x: 0.0, y: 0.0, w: pw as f64, h: ph as f64, pw, ph, scale: 1.0 };
        let mons = vec![m("eDP-1", 3840, 2160), m("DVI-I-2", 2560, 1440), m("HDMI-A-1", 2560, 1440)];
        assert_eq!(pick_monitor_by_size(&mons, (3840, 2160), &[], "DVI-I-2").as_deref(), Some("eDP-1"));
        // zwei gleich große: der zugeordnete, sonst nicht der eigene
        assert_eq!(pick_monitor_by_size(&mons, (2560, 1440), &["HDMI-A-1".into()], "").as_deref(), Some("HDMI-A-1"));
        assert_eq!(pick_monitor_by_size(&mons, (2560, 1440), &[], "DVI-I-2").as_deref(), Some("HDMI-A-1"));
        // Bereich: kein Monitor passt
        assert_eq!(pick_monitor_by_size(&mons, (800, 600), &[], ""), None);
    }
}

/// Fenster, das gerade aufgenommen wird: Lage und Größe (logische Pixel), Monitor (Name und Rechteck)
pub struct RecWindow {
    pub rect: [f64; 4],
    pub monitor: String,
    pub monitor_rect: [f64; 4],
}

/// Das Portal nennt bei einer Fenster-Aufnahme nur die Bildgröße (Bildpunkte). Gesucht wird das Fenster,
/// dessen Größe mal Skalierung dazu passt; bei mehreren das zuletzt benutzte, sonst das aktive Fenster.
pub fn recorded_window(size: Option<(i32, i32)>) -> Option<RecWindow> {
    let mons: serde_json::Value = serde_json::from_str(&request("j/monitors")?).ok()?;
    let clients: serde_json::Value = serde_json::from_str(&request("j/clients")?).ok()?;
    let mons = mons.as_array()?;
    let f = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
    let pair = |v: &serde_json::Value, k: &str| -> Option<(f64, f64)> { let a = v.get(k)?.as_array()?; Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)) };
    let mon_of = |c: &serde_json::Value| mons.iter().find(|m| m.get("id").and_then(|x| x.as_i64()) == c.get("monitor").and_then(|x| x.as_i64()));
    let mut best: Option<(i64, &serde_json::Value)> = None;
    for c in clients.as_array()? {
        if !c.get("mapped").and_then(|x| x.as_bool()).unwrap_or(true) || c.get("hidden").and_then(|x| x.as_bool()).unwrap_or(false) { continue; }
        let Some((w, h)) = pair(c, "size") else { continue };
        let Some(m) = mon_of(c) else { continue };
        let scale = if f(m, "scale") > 0.0 { f(m, "scale") } else { 1.0 };
        let hit = match size {
            Some((sw, sh)) => ((w * scale).round() - sw as f64).abs() <= 4.0 && ((h * scale).round() - sh as f64).abs() <= 4.0,
            None => false,
        };
        let focus = c.get("focusHistoryID").and_then(|x| x.as_i64()).unwrap_or(i64::MAX);
        let rank = if hit { focus } else if focus == 0 { i64::MAX / 2 } else { continue };
        if best.map(|b| rank < b.0).unwrap_or(true) { best = Some((rank, c)); }
    }
    let c = best?.1;
    let m = mon_of(c)?;
    let (x, y) = pair(c, "at")?;
    let (w, h) = pair(c, "size")?;
    let scale = if f(m, "scale") > 0.0 { f(m, "scale") } else { 1.0 };
    let (mut pw, mut ph) = (f(m, "width"), f(m, "height"));
    if (f(m, "transform") as i32) % 2 == 1 { std::mem::swap(&mut pw, &mut ph); }
    Some(RecWindow {
        rect: [x, y, w, h],
        monitor: m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        monitor_rect: [f(m, "x"), f(m, "y"), pw / scale, ph / scale],
    })
}
