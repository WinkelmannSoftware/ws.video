//! Mausklicks unter Windows und macOS: Zustand der Maustasten regelmäßig abfragen (kein Sonderrecht nötig).
use std::cell::Cell;

/// Gemerkter Zustand der drei Maustasten, damit nur das Drücken zählt
pub struct Maus { vorher: Cell<[bool; 3]> }

pub fn open_mice() -> Vec<Maus> { vec![Maus { vorher: Cell::new(gedrueckt()) }] }

#[cfg(windows)]
fn gedrueckt() -> [bool; 3] {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
    let k = |v: u16| unsafe { GetAsyncKeyState(v as i32) } as u16 & 0x8000 != 0;
    [k(VK_LBUTTON), k(VK_RBUTTON), k(VK_MBUTTON)]
}

#[cfg(target_os = "macos")]
fn gedrueckt() -> [bool; 3] {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" { fn CGEventSourceButtonState(state: i32, button: u32) -> bool; }
    // 0 = kCGEventSourceStateCombinedSessionState; Tasten 0 links, 1 rechts, 2 Mitte
    let k = |b: u32| unsafe { CGEventSourceButtonState(0, b) };
    [k(0), k(1), k(2)]
}

/// Fragt `timeout_ms` lang alle 10 ms ab und liefert gedrückte Maustasten (0 links, 1 rechts, 2 Mitte).
pub fn poll_clicks(mice: &[Maus], timeout_ms: i32) -> Vec<u8> {
    let mut clicks = Vec::new();
    let Some(m) = mice.first() else {
        std::thread::sleep(std::time::Duration::from_millis(timeout_ms.max(0) as u64));
        return clicks;
    };
    let ende = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(0) as u64);
    loop {
        let jetzt = gedrueckt();
        let vorher = m.vorher.replace(jetzt);
        for i in 0..3 { if jetzt[i] && !vorher[i] { clicks.push(i as u8); } }
        if !clicks.is_empty() || std::time::Instant::now() >= ende { return clicks; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
