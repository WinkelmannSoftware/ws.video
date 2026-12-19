//! Bildschirmaufnahme über das Desktop-Portal (xdg-desktop-portal, ScreenCast) und PipeWire.
//! Das ist der offizielle Weg unter Wayland; er funktioniert auf jedem Monitor und jeder Grafikkarte.
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use gtk::gio;
use gtk::glib::{self, prelude::*};
use std::os::fd::OwnedFd;

/// Verbindung, über die die Quelle läuft
enum Backend {
    /// über xdg-desktop-portal (Auswahlfenster des Systems)
    Portal { proxy: Screencast, session: Session<Screencast> },
    /// direkt bei xdg-desktop-portal-hyprland (Arbeitsbereich ohne Auswahlfenster, siehe `open_workspace`)
    Direct { conn: gio::DBusConnection, session: String },
}

pub struct ScreenSource {
    backend: Backend,
    pub node: u32,
    pub size: Option<(i32, i32)>,
    pub position: Option<(i32, i32)>,
    pub cursor_hidden: bool,
    pub restore_token: Option<String>,
    /// Ein Fenster statt eines ganzen Monitors wurde gewählt
    pub window: bool,
    /// Quelle der Art „virtuell“: unter Hyprland ab 0.57 ein Arbeitsbereich (Reiter „Workspaces“) oder ein Bereich
    pub virtual_source: bool,
    /// von WS.Video selbst angeforderter Arbeitsbereich (Name), sonst leer
    pub workspace: String,
    /// Monitor laut Portal (xdg-desktop-portal-hyprland meldet bei Monitoren den Namen als „mapping_id“)
    pub output: Option<String>,
}

/// Name, Pfade und Schnittstellen von xdg-desktop-portal-hyprland
const XDPH: &str = "org.freedesktop.impl.portal.desktop.hyprland";
const XDPH_PATH: &str = "/org/freedesktop/portal/desktop";
const IMPL_SCREENCAST: &str = "org.freedesktop.impl.portal.ScreenCast";

fn opath(p: &str) -> glib::Variant {
    glib::variant::ObjectPath::try_from(p.to_string()).map(|o| o.to_variant()).unwrap_or_else(|_| p.to_variant())
}

/// Antwort einer Portal-Methode (u Antwort, a{sv} Ergebnisse) prüfen
fn portal_results(reply: &glib::Variant, what: &str) -> anyhow::Result<glib::VariantDict> {
    let code = reply.try_child_value(0).and_then(|v| v.get::<u32>()).unwrap_or(2);
    if code != 0 { anyhow::bail!("{what}: Antwort {code}"); }
    let res = reply.try_child_value(1).ok_or_else(|| anyhow::anyhow!("{what}: keine Ergebnisse"))?;
    Ok(glib::VariantDict::new(Some(&res)))
}

/// Verbindungsdatei von PipeWire (wie bei libpipewire: PIPEWIRE_RUNTIME_DIR, XDG_RUNTIME_DIR, USERPROFILE)
fn pipewire_socket() -> std::path::PathBuf {
    let name = std::env::var("PIPEWIRE_REMOTE").ok().filter(|n| !n.is_empty() && !n.contains('/')).unwrap_or_else(|| "pipewire-0".into());
    for k in ["PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR"] {
        if let Ok(d) = std::env::var(k) { if !d.is_empty() { return std::path::Path::new(&d).join(&name); } }
    }
    std::path::PathBuf::from(format!("/run/user/{}/{name}", unsafe { libc::getuid() }))
}

impl ScreenSource {
    /// Öffnet die Auswahl des Systems (Monitor, Fenster oder Bereich). Mit `restore` wird die letzte Auswahl
    /// wiederverwendet, sofern das Portal das erlaubt.
    pub async fn open(hide_cursor: bool, restore: Option<String>) -> anyhow::Result<ScreenSource> {
        let proxy = Screencast::new().await.map_err(|e| anyhow::anyhow!("Das Desktop-Portal für Bildschirmaufnahmen ist nicht erreichbar ({e}). Läuft xdg-desktop-portal-hyprland?"))?;
        let session = proxy.create_session(Default::default()).await?;
        let modes = proxy.available_cursor_modes().await.unwrap_or(CursorMode::EMBEDDED);
        let cursor_hidden = hide_cursor && modes.contains(CursorMode::HIDDEN);
        let cursor = if cursor_hidden { CursorMode::HIDDEN } else if modes.contains(CursorMode::EMBEDDED) { CursorMode::EMBEDDED } else { CursorMode::HIDDEN };
        let types = proxy.available_source_types().await.unwrap_or(SourceType::MONITOR);
        let mut opts = SelectSourcesOptions::default()
            .set_cursor_mode(cursor)
            .set_sources(types & (SourceType::MONITOR | SourceType::WINDOW))
            .set_multiple(false)
            .set_persist_mode(PersistMode::ExplicitlyRevoked);
        if let Some(t) = restore.as_deref() {
            if !t.is_empty() { opts = opts.set_restore_token(t); }
        }
        proxy.select_sources(&session, opts).await?;
        let response = proxy
            .start(&session, None, Default::default())
            .await?
            .response()
            .map_err(|e| anyhow::anyhow!("Die Auswahl wurde abgebrochen ({e})."))?;
        let stream = response.streams().first().ok_or_else(|| anyhow::anyhow!("Das Portal hat keine Quelle geliefert."))?;
        let cursor_really_hidden = cursor_hidden;
        Ok(ScreenSource {
            node: stream.pipe_wire_node_id(),
            size: stream.size(),
            position: stream.position(),
            cursor_hidden: cursor_really_hidden,
            restore_token: response.restore_token().map(|s| s.to_string()),
            window: stream.source_type() == Some(SourceType::WINDOW),
            virtual_source: stream.source_type() == Some(SourceType::VIRTUAL),
            workspace: String::new(),
            output: stream.mapping_id().filter(|m| !m.is_empty() && stream.source_type() == Some(SourceType::MONITOR)).map(|m| m.to_string()),
            backend: Backend::Portal { proxy, session },
        })
    }

    /// Arbeitsbereich `workspace` (Name wie in `hyprctl monitors`) ohne Auswahlfenster aufnehmen: direkt bei
    /// xdg-desktop-portal-hyprland (ab 1.5, Hyprland ab 0.57) mit Wiederherstellungsdaten für genau diesen
    /// Arbeitsbereich. Hyprland lässt dabei Ebenen mit der Regel no_screen_share weg, also die Zeichenebene.
    pub async fn open_workspace(workspace: &str, hide_cursor: bool) -> anyhow::Result<ScreenSource> {
        Self::open_direct("workspace", workspace, hide_cursor).await
    }

    /// Monitor `output` (Name wie in `hyprctl monitors`, z. B. DVI-I-2) ohne Auswahlfenster aufnehmen, ebenfalls
    /// direkt bei xdg-desktop-portal-hyprland. So reicht unter Hyprland die Wahl im Feld „Monitor“.
    pub async fn open_monitor(output: &str, hide_cursor: bool) -> anyhow::Result<ScreenSource> {
        Self::open_direct("output", output, hide_cursor).await
    }

    /// `key` = "workspace" (Arbeitsbereich, Quelle der Art „virtuell“) oder "output" (Monitor)
    async fn open_direct(key: &str, name: &str, hide_cursor: bool) -> anyhow::Result<ScreenSource> {
        let ws = key == "workspace";
        let what = if ws { "Arbeitsbereich" } else { "Monitor" };
        let conn = gio::bus_get_future(gio::BusType::Session).await.map_err(|e| anyhow::anyhow!("Sitzungsbus nicht erreichbar ({e})"))?;
        let n = std::process::id();
        let k = { use std::sync::atomic::{AtomicU32, Ordering}; static C: AtomicU32 = AtomicU32::new(0); C.fetch_add(1, Ordering::Relaxed) };
        let session = format!("{XDPH_PATH}/session/wsvideo/s{n}_{k}");
        let request = |m: &str| format!("{XDPH_PATH}/request/wsvideo/{m}{n}_{k}");
        let app = "app.wsvideo.WSVideo";
        let ty = glib::VariantTy::new("(ua{sv})").unwrap();
        let call = |method: &'static str, params: glib::Variant| conn.call_future(Some(XDPH), XDPH_PATH, IMPL_SCREENCAST, method, Some(&params), Some(ty), gio::DBusCallFlags::NONE, 120_000);

        let opts = glib::VariantDict::new(None);
        opts.insert_value("session_handle_token", &format!("s{n}_{k}").to_variant());
        let r = call("CreateSession", glib::Variant::tuple_from_iter([opath(&request("c")), opath(&session), app.to_variant(), opts.end()])).await
            .map_err(|e| anyhow::anyhow!("xdg-desktop-portal-hyprland nicht erreichbar ({e})"))?;
        portal_results(&r, "Sitzung anlegen")?;

        // Wiederherstellungsdaten Version 3 von xdg-desktop-portal-hyprland: Arbeitsbereich bzw. Monitor und Mauszeiger
        let cursor: u32 = if hide_cursor { 1 } else { 2 };
        let data = glib::VariantDict::new(None);
        data.insert_value(key, &name.to_variant());
        data.insert_value("withCursor", &cursor.to_variant());
        data.insert_value("token", &"ws-video".to_variant());
        data.insert_value("timeIssued", &(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)).to_variant());
        let restore = ("hyprland".to_string(), 3u32, data.end()).to_variant();
        let opts = glib::VariantDict::new(None);
        opts.insert_value("types", &(if ws { 4u32 } else { 1u32 }).to_variant());
        opts.insert_value("multiple", &false.to_variant());
        opts.insert_value("cursor_mode", &cursor.to_variant());
        opts.insert_value("restore_data", &restore);
        let close = |conn: &gio::DBusConnection| {
            let c = conn.clone();
            let s = session.clone();
            async move { let _ = c.call_future(Some(XDPH), &s, "org.freedesktop.impl.portal.Session", "Close", None, None, gio::DBusCallFlags::NONE, 5_000).await; }
        };
        let r = match call("SelectSources", glib::Variant::tuple_from_iter([opath(&request("s")), opath(&session), app.to_variant(), opts.end()])).await {
            Ok(r) => r,
            Err(e) => { close(&conn).await; anyhow::bail!("{what} wählen: {e}"); }
        };
        if let Err(e) = portal_results(&r, &format!("{what} wählen")) { close(&conn).await; return Err(e); }

        let r = match call("Start", glib::Variant::tuple_from_iter([opath(&request("t")), opath(&session), app.to_variant(), "".to_variant(), glib::VariantDict::new(None).end()])).await {
            Ok(r) => r,
            Err(e) => { close(&conn).await; anyhow::bail!("Aufnahme ({what} {name}) starten: {e}"); }
        };
        let res = match portal_results(&r, &format!("Aufnahme ({what} {name}) starten")) { Ok(d) => d, Err(e) => { close(&conn).await; return Err(e); } };
        let Some(streams) = res.lookup_value("streams", None) else { close(&conn).await; anyhow::bail!("Das Portal hat keine Quelle geliefert.") };
        let Some(first) = streams.try_child_value(0) else { close(&conn).await; anyhow::bail!("Das Portal hat keine Quelle geliefert.") };
        let node = first.try_child_value(0).and_then(|v| v.get::<u32>()).unwrap_or(0);
        let props = glib::VariantDict::new(first.try_child_value(1).as_ref());
        let pair = |k: &str| props.lookup_value(k, None).and_then(|v| v.get::<(i32, i32)>());
        let source_type = props.lookup_value("source_type", None).and_then(|v| v.get::<u32>()).unwrap_or(0);
        // nur genau das Gewünschte ist richtig: Hat das Portal etwas anderes gewählt (z. B. nach Rückfrage), abbrechen
        let want = if ws { 4 } else { 1 };
        if node == 0 || source_type != want { close(&conn).await; anyhow::bail!("Das Portal hat nicht den {what} {name} geliefert."); }
        Ok(ScreenSource {
            node,
            size: pair("size"),
            position: pair("position"),
            cursor_hidden: hide_cursor,
            restore_token: None,
            window: false,
            virtual_source: ws,
            workspace: if ws { name.to_string() } else { String::new() },
            output: if ws { None } else { Some(name.to_string()) },
            backend: Backend::Direct { conn, session },
        })
    }

    /// Neue Verbindung zu PipeWire für eine Pipeline.
    pub async fn fd(&self) -> anyhow::Result<OwnedFd> {
        match &self.backend {
            Backend::Portal { proxy, session } => Ok(proxy.open_pipe_wire_remote(session, Default::default()).await?),
            // ohne Portal: eigene Verbindung zu PipeWire (WS.Video läuft nicht in einer Sandbox)
            Backend::Direct { .. } => {
                let path = pipewire_socket();
                let s = std::os::unix::net::UnixStream::connect(&path).map_err(|e| anyhow::anyhow!("PipeWire nicht erreichbar ({}: {e})", path.display()))?;
                Ok(OwnedFd::from(s))
            }
        }
    }

    pub async fn close(&self) {
        match &self.backend {
            Backend::Portal { session, .. } => { let _ = session.close().await; }
            Backend::Direct { conn, session } => {
                let _ = conn.call_future(Some(XDPH), session, "org.freedesktop.impl.portal.Session", "Close", None, None, gio::DBusCallFlags::NONE, 5_000).await;
            }
        }
    }

    /// Von WS.Video selbst angeforderter Arbeitsbereich (ohne Auswahlfenster)
    pub fn is_direct(&self) -> bool { matches!(self.backend, Backend::Direct { .. }) }

    pub fn describe(&self) -> String {
        let size = match self.size {
            Some((w, h)) => format!("{w} × {h}"),
            None => "Quelle gewählt".to_string(),
        };
        match &self.output { Some(m) => format!("{size} ({m})"), None => size }
    }
}
