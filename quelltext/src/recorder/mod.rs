pub mod devices;
pub mod quellen;
pub mod session;

// Linux: Hyprland-IPC, Desktop-Portal mit PipeWire und evdev.
// Windows und macOS: dieselben Funktionen mit den Mitteln des Systems (siehe *_ersatz.rs),
// damit der übrige Rekorder nicht wissen muss, auf welchem System er läuft.
#[cfg(target_os = "linux")]
pub mod hypr;
#[cfg(not(target_os = "linux"))]
#[path = "hypr_ersatz.rs"]
pub mod hypr;

#[cfg(target_os = "linux")]
pub mod input;
#[cfg(not(target_os = "linux"))]
#[path = "input_ersatz.rs"]
pub mod input;

#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(not(target_os = "linux"))]
#[path = "portal_ersatz.rs"]
pub mod portal;

/// Verbindung, die eine Bildschirmquelle offen hält (Linux: PipeWire-Dateideskriptor, sonst nichts)
#[cfg(target_os = "linux")]
pub type Fd = std::os::fd::OwnedFd;
#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct Fd;
