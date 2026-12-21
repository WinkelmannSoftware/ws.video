//! Kleinigkeiten, die jedes System anders löst (Thread-Priorität, Konsole, Bildschirmskalierung).

/// Rechenlastige Aufnahme-Threads etwas zurücknehmen, damit der übrige Rechner flüssig bleibt
pub fn calm_thread() { nice_thread(5) }

/// Priorität des laufenden Threads senken (Linux: nice-Wert `n`, Windows: „unter normal“)
#[allow(unused_variables)]
pub fn nice_thread(n: i32) {
    #[cfg(target_os = "linux")]
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS as _, tid, n);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Beim Programmstart: Windows soll echte Bildpunkte melden (sonst passen Zeiger und Aufnahme bei 150 % nicht
/// zusammen), und Befehle wie `ws-video --version` schreiben in die Eingabeaufforderung, aus der sie kamen.
pub fn init() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    // Windows/macOS: Programm aus dem Paket (Installer bzw. WS.Video.app) – GStreamer-Bausteine, Einstellungsschemata
    // und Symbole liegen neben dem Programm. Muss vor dem Start von GStreamer und GTK gesetzt sein.
    #[cfg(not(target_os = "linux"))]
    if let Some(d) = exe_dir() {
        let base = if d.join("../Resources/lib").is_dir() { d.join("../Resources") } else { d.join("..") };
        let plugins = base.join("lib/gstreamer-1.0");
        if plugins.is_dir() && std::env::var_os("GST_PLUGIN_SYSTEM_PATH_1_0").is_none() {
            std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &plugins);
            let scanner = base.join(if cfg!(windows) { "libexec/gstreamer-1.0/gst-plugin-scanner.exe" } else { "libexec/gstreamer-1.0/gst-plugin-scanner" });
            if scanner.is_file() { std::env::set_var("GST_PLUGIN_SCANNER_1_0", scanner); }
            // eigener Zwischenspeicher je Version, damit ein Update keine alten Bausteine meldet
            std::env::set_var("GST_REGISTRY_1_0", gtk::glib::user_cache_dir().join("WS.Video").join(format!("gst-registry-{}.bin", crate::VERSION)));
        }
        if cfg!(target_os = "macos") && base.join("share/glib-2.0/schemas").is_dir() {
            std::env::set_var("XDG_DATA_DIRS", base.join("share"));
            std::env::set_var("GSETTINGS_SCHEMA_DIR", base.join("share/glib-2.0/schemas"));
        }
    }
    // Windows/macOS: mitgelieferte Schriften (Inter) liegen im Paket unter share/ws-video/schriften
    #[cfg(not(target_os = "linux"))]
    if std::env::var_os("WS_FONT_DIR").is_none() {
        if let Some(d) = exe_dir() {
            for cand in [d.join("../share/ws-video/schriften"), d.join("../Resources/share/ws-video/schriften")] {
                if cand.is_dir() { std::env::set_var("WS_FONT_DIR", cand); break; }
            }
        }
    }
}

/// Ordner neben dem Programm (Windows/macOS: dort liegen GStreamer-Bausteine, Schriften und Vorlagen)
#[allow(dead_code)]
pub fn exe_dir() -> Option<std::path::PathBuf> { std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf()) }

/// Persönlicher Ordner (Linux/macOS: HOME, Windows: USERPROFILE)
pub fn home() -> std::path::PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from).unwrap_or_default()
}

/// Schriftdatei nur für dieses Programm anmelden (Windows: GDI, macOS: Core Text; Linux über fontconfig in fonts.rs)
#[cfg(windows)]
pub fn register_font(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe { windows_sys::Win32::Graphics::Gdi::AddFontResourceExW(w.as_ptr(), windows_sys::Win32::Graphics::Gdi::FR_PRIVATE, std::ptr::null()); }
}
#[cfg(target_os = "macos")]
pub fn register_font(path: &std::path::Path) {
    use core_foundation::base::TCFType;
    use core_foundation::url::{CFURL, CFURLRef};
    #[link(name = "CoreText", kind = "framework")]
    extern "C" { fn CTFontManagerRegisterFontsForURL(url: CFURLRef, scope: u32, error: *mut *const std::ffi::c_void) -> u8; }
    let Some(url) = CFURL::from_path(path, false) else { return };
    // 1 = kCTFontManagerScopeProcess
    unsafe { CTFontManagerRegisterFontsForURL(url.as_concrete_TypeRef(), 1, std::ptr::null_mut()); }
}

/// Hilfsprogramm starten (curl usw.). Windows: ohne aufblitzendes Konsolenfenster.
pub fn command(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); } // CREATE_NO_WINDOW
    c
}
