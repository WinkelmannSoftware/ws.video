//! GStreamer-Quellen je System: Bildschirm, Kamera, Mikrofon und Systemton.
//! Linux: PipeWire (über das Portal), V4L2 und PulseAudio/PipeWire.
//! Windows: Desktop Duplication (d3d11screencapturesrc), Media Foundation (mfvideosrc) und WASAPI.
//! macOS: AVFoundation (avfvideosrc) und Core Audio (osxaudiosrc).
use super::Fd;

/// Bildschirmquelle `name` für den Monitor `monitor` (Linux: PipeWire-Knoten `node` über `fd`).
/// `extra` hängt Eigenschaften der PipeWire-Quelle an (nur Linux).
#[allow(unused_variables)]
pub fn screen(name: &str, fd: &Fd, node: u32, monitor: &str, cursor_hidden: bool, extra: &str) -> String {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        format!("pipewiresrc name={name} fd={} path={node} do-timestamp=true {extra}", fd.as_raw_fd())
    }
    #[cfg(windows)]
    {
        let handle = super::hypr::monitors_with_handle().into_iter().find(|(_, m)| m.name == monitor).map(|(h, _)| h).unwrap_or(0);
        let pick = if handle != 0 { format!("monitor-handle={}", handle as u64) } else { format!("monitor-index={node}") };
        format!("d3d11screencapturesrc name={name} {pick} show-cursor={} do-timestamp=true ! d3d11download", !cursor_hidden)
    }
    #[cfg(target_os = "macos")]
    {
        format!("avfvideosrc name={name} capture-screen=true capture-screen-cursor={} device-index={node} do-timestamp=true", !cursor_hidden)
    }
}

/// Kamera `dev` (Linux: /dev/videoN, Windows: Gerätepfad, macOS: Nummer), `caps` aus `devices::camera_format`
pub fn camera(name: &str, dev: &str) -> String {
    let named = if name.is_empty() { String::new() } else { format!("name={name} ") };
    #[cfg(target_os = "linux")]
    { format!("v4l2src {named}device={dev}") }
    #[cfg(windows)]
    { format!("mfvideosrc {named}device-path=\"{}\"", dev.replace('\\', "\\\\").replace('"', "\\\"")) }
    #[cfg(target_os = "macos")]
    { format!("avfvideosrc {named}device-index={}", dev.parse::<u32>().unwrap_or(0)) }
}

/// Name des Kamera-Elements, um die Formate abzufragen
pub fn camera_element(dev: &str) -> Option<gst::Element> {
    #[cfg(target_os = "linux")]
    { gst::ElementFactory::make("v4l2src").property("device", dev).build().ok() }
    #[cfg(windows)]
    { gst::ElementFactory::make("mfvideosrc").property("device-path", dev).build().ok() }
    #[cfg(target_os = "macos")]
    { gst::ElementFactory::make("avfvideosrc").property("device-index", dev.parse::<i32>().unwrap_or(0)).build().ok() }
}

/// Mikrofon `dev` (leer = Standard). `extra` = weitere Eigenschaften (z. B. provide-clock=false do-timestamp=true)
pub fn mic(name: &str, dev: &str, extra: &str) -> String {
    let named = if name.is_empty() { String::new() } else { format!("name={name} ") };
    let device = if dev.is_empty() { String::new() } else { format!("device=\"{}\" ", dev.replace('\\', "\\\\").replace('"', "\\\"")) };
    #[cfg(target_os = "linux")]
    { format!("pulsesrc {named}{device}{extra} client-name=WS.Video") }
    #[cfg(windows)]
    { format!("wasapi2src {named}{device}{extra}") }
    #[cfg(target_os = "macos")]
    {
        let device = if dev.is_empty() { String::new() } else { format!("device={} ", dev.parse::<i32>().unwrap_or(0)) };
        format!("osxaudiosrc {named}{device}{extra}")
    }
}

/// Systemton: Mitschnitt des Ausgabegeräts `dev` („@DEFAULT_MONITOR@“ = Standard-Ausgabe)
pub fn system(name: &str, dev: &str, extra: &str) -> String {
    #[cfg(target_os = "linux")]
    { mic(name, dev, extra) }
    #[cfg(windows)]
    {
        let named = if name.is_empty() { String::new() } else { format!("name={name} ") };
        let dev = dev.trim_end_matches(".monitor");
        let device = if dev.is_empty() || dev == "@DEFAULT_MONITOR@" { String::new() } else { format!("device=\"{}\" ", dev.replace('\\', "\\\\").replace('"', "\\\"")) };
        format!("wasapi2src {named}{device}loopback=true {extra}")
    }
    #[cfg(target_os = "macos")]
    {
        // macOS gibt den Systemton nur über ein Zusatzgerät heraus (z. B. BlackHole); das erscheint dann als Mikrofon
        mic(name, if dev == "@DEFAULT_MONITOR@" { "" } else { dev }, extra)
    }
}

/// Gibt es auf diesem System eine Aufnahme des Systemtons ohne Zusatzprogramm?
pub fn system_sound_supported() -> bool { !cfg!(target_os = "macos") }
