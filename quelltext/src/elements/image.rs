//! `wsimage`: ersetzt das Bild durch eine PNG-Datei mit Transparenz.
//! Damit zeigt die Schnitt-Engine Anmerkungen (Text, Formen, Pfeile) und Schatten: Ändert sich das Bild,
//! wird nur die Eigenschaft `img-path` gesetzt, die Zeitleiste selbst bleibt unverändert.
//!
//! Whiteboard-Abschnitt: `img-path` beginnt mit `board:` und nennt je Bild
//! "von,bis,anfang,ende,ein,aus,x,y,b,h,pfad" (getrennt durch `;`, in Zeichenreihenfolge). Zu sehen sind alle
//! Bilder, deren Zeit erreicht und noch nicht vorbei ist, beim Ein- und Ausblenden mit Deckkraft. Das Bild
//! wird nur neu zusammengesetzt, wenn eines dazukommt, wegfällt oder seine Deckkraft sich ändert.
use gst::glib;
use gst::subclass::prelude::*;
use gst_video::prelude::*;
use gst_video::subclass::prelude::*;
use gtk::cairo;
use std::sync::{LazyLock, Mutex};

struct Cache {
    path: String,
    w: u32,
    h: u32,
    /// BGRA, nicht vormultipliziert, w*h*4 Bytes
    data: Vec<u8>,
}

/// PNG laden und auf die Bildgröße bringen.
fn load(path: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let png = cairo::ImageSurface::create_from_png(&mut f).ok()?;
    let (pw, ph) = (png.width() as f64, png.height() as f64);
    if pw < 1.0 || ph < 1.0 { return None; }
    let mut surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
    {
        let cr = cairo::Context::new(&surf).ok()?;
        cr.scale(w as f64 / pw, h as f64 / ph);
        cr.set_source_surface(&png, 0.0, 0.0).ok()?;
        cr.source().set_filter(cairo::Filter::Good);
        cr.source().set_extend(cairo::Extend::Pad);
        cr.set_operator(cairo::Operator::Source);
        cr.paint().ok()?;
    }
    unpremultiply(&mut surf, w, h)
}

/// Bild eines Whiteboard-Abschnitts: von `t` bis vor `u` zu sehen; das Element, zu dem es gehört, steht von
/// `a` bis `b` und blendet über `fi` Sekunden ein und `fo` Sekunden aus. Rechteck als Anteil des Bildes.
struct BoardEntry { t: f64, u: f64, a: f64, b: f64, fi: f64, fo: f64, r: [f64; 4], path: String }

fn parse_board(desc: &str) -> Vec<BoardEntry> {
    desc.split(';').filter_map(|p| {
        let mut it = p.splitn(11, ',');
        let mut n = || it.next().and_then(|v| v.trim().parse::<f64>().ok());
        let (t, u, a, b, fi, fo, x, y, w, h) = (n()?, n()?, n()?, n()?, n()?, n()?, n()?, n()?, n()?, n()?);
        let path = it.next()?.to_string();
        Some(BoardEntry { t, u, a, b, fi, fo, r: [x, y, w, h], path })
    }).collect()
}

/// Deckkraft eines Bildes zur Zeit `t` (Ein- und Ausblenden des Elements)
fn board_alpha(e: &BoardEntry, t: f64) -> f64 {
    let mut k: f64 = 1.0;
    if e.fi > 1e-4 { k = k.min(((t - e.a) / e.fi).clamp(0.0, 1.0)); }
    if e.fo > 1e-4 { k = k.min(((e.b - t) / e.fo).clamp(0.0, 1.0)); }
    k
}

/// Bilder, die zur Zeit `t` zu sehen sind: Nummer und Deckkraft in 64 Stufen (64 = voll)
fn board_shown(list: &[BoardEntry], t: f64) -> Vec<(usize, u8)> {
    list.iter().enumerate()
        .filter(|(_, e)| e.t <= t + 1e-4 && t + 1e-4 < e.u)
        .map(|(i, e)| (i, (board_alpha(e, t) * 64.0).round() as u8))
        .filter(|(_, k)| *k > 0)
        .collect()
}

thread_local! {
    /// geladene Bilder der Whiteboard-Elemente (der Zeiger nutzt eines für alle Stellen seines Wegs)
    static PNGS: std::cell::RefCell<std::collections::HashMap<String, cairo::ImageSurface>> = Default::default();
}

/// Die gezeigten Bilder eines Abschnitts zu einem Bild zusammensetzen
fn compose_board(list: &[BoardEntry], shown: &[(usize, u8)], w: u32, h: u32) -> Option<Vec<u8>> {
    let mut surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
    {
        let cr = cairo::Context::new(&surf).ok()?;
        for (e, k) in shown.iter().filter_map(|&(i, k)| list.get(i).map(|e| (e, k))) {
            let png = PNGS.with(|m| {
                let mut m = m.borrow_mut();
                if let Some(s) = m.get(&e.path) { return Some(s.clone()); }
                let mut f = std::fs::File::open(&e.path).ok()?;
                let s = cairo::ImageSurface::create_from_png(&mut f).ok()?;
                if m.len() > 400 { m.clear(); }
                m.insert(e.path.clone(), s.clone());
                Some(s)
            });
            let Some(png) = png else { continue };
            let (pw, ph) = (png.width() as f64, png.height() as f64);
            if pw < 1.0 || ph < 1.0 { continue; }
            let _ = cr.save();
            cr.translate(e.r[0] * w as f64, e.r[1] * h as f64);
            cr.scale(e.r[2] * w as f64 / pw, e.r[3] * h as f64 / ph);
            let _ = cr.set_source_surface(&png, 0.0, 0.0);
            cr.source().set_filter(cairo::Filter::Good);
            let _ = if k >= 64 { cr.paint() } else { cr.paint_with_alpha(k as f64 / 64.0) };
            let _ = cr.restore();
        }
    }
    unpremultiply(&mut surf, w, h)
}

/// Cairo-Fläche -> BGRA ohne Vormultiplikation (so erwartet es GStreamer)
fn unpremultiply(surf: &mut cairo::ImageSurface, w: u32, h: u32) -> Option<Vec<u8>> {
    surf.flush();
    let stride = surf.stride() as usize;
    let data = surf.data().ok()?;
    let wu = w as usize;
    let mut out = vec![0u8; wu * h as usize * 4];
    for y in 0..h as usize {
        let src = &data[y * stride..y * stride + wu * 4];
        let dst = &mut out[y * wu * 4..(y + 1) * wu * 4];
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u32;
            if a == 255 {
                d.copy_from_slice(s);
            } else if a > 0 {
                // Cairo speichert vormultipliziert, GStreamer erwartet die reinen Farbwerte
                d[0] = ((s[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                d[1] = ((s[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                d[2] = ((s[2] as u32 * 255 + a / 2) / a).min(255) as u8;
                d[3] = a as u8;
            }
        }
    }
    Some(out)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WsImage {
        pub path: Mutex<String>,
        /// Whiteboard-Abschnitt: zerlegte Beschreibung (Text, Elemente)
        pub(super) board: Mutex<(String, Vec<BoardEntry>)>,
        pub roll: Mutex<(String, super::super::roll::Roll)>,
        pub(super) cache: Mutex<Option<Cache>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WsImage {
        const NAME: &'static str = "WsImage";
        type Type = super::WsImage;
        type ParentType = gst_video::VideoFilter;
    }

    impl ObjectImpl for WsImage {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPS: LazyLock<Vec<glib::ParamSpec>> = LazyLock::new(|| vec![glib::ParamSpecString::builder("img-path").build(), glib::ParamSpecString::builder("roll").build()]);
            PROPS.as_ref()
        }
        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let s = value.get::<Option<String>>().ok().flatten().unwrap_or_default();
            if pspec.name() == "roll" {
                let r = super::super::roll::parse(&s);
                *self.roll.lock().unwrap() = (s, r);
            } else {
                *self.path.lock().unwrap() = s;
            }
        }
        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            if pspec.name() == "roll" { self.roll.lock().unwrap().0.to_value() } else { self.path.lock().unwrap().to_value() }
        }
    }
    impl GstObjectImpl for WsImage {}
    impl ElementImpl for WsImage {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static META: LazyLock<gst::subclass::ElementMetadata> = LazyLock::new(|| {
                gst::subclass::ElementMetadata::new("WS.Video Bild", "Filter/Effect/Video", "Zeigt eine PNG-Datei mit Transparenz", "WS.Video")
            });
            Some(&*META)
        }
        fn pad_templates() -> &'static [gst::PadTemplate] {
            static T: LazyLock<Vec<gst::PadTemplate>> = LazyLock::new(|| {
                let caps = gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Bgra).build();
                vec![
                    gst::PadTemplate::new("src", gst::PadDirection::Src, gst::PadPresence::Always, &caps).unwrap(),
                    gst::PadTemplate::new("sink", gst::PadDirection::Sink, gst::PadPresence::Always, &caps).unwrap(),
                ]
            });
            T.as_ref()
        }
    }
    impl BaseTransformImpl for WsImage {
        const MODE: gst_base::subclass::BaseTransformMode = gst_base::subclass::BaseTransformMode::AlwaysInPlace;
        const PASSTHROUGH_ON_SAME_CAPS: bool = false;
        const TRANSFORM_IP_ON_PASSTHROUGH: bool = false;
    }
    impl VideoFilterImpl for WsImage {
        fn transform_frame_ip(&self, frame: &mut gst_video::VideoFrameRef<&mut gst::BufferRef>) -> Result<gst::FlowSuccess, gst::FlowError> {
            let path = self.path.lock().unwrap().clone();
            let (w, h) = (frame.width(), frame.height());
            let t = frame.buffer().pts().map(|p| p.nseconds() as f64 / 1e9).unwrap_or(0.0);
            // Whiteboard-Abschnitt: Schlüssel = Beschreibung + gezeigte Bilder
            let board = path.strip_prefix("board:").map(|desc| {
                let mut b = self.board.lock().unwrap();
                if b.0 != desc { *b = (desc.to_string(), parse_board(desc)); }
                board_shown(&b.1, t)
            });
            let key = match &board { Some(n) => format!("{path}#{n:?}"), None => path.clone() };
            let mut guard = self.cache.lock().unwrap();
            let rebuild = match guard.as_ref() { Some(c) => c.path != key || c.w != w || c.h != h, None => true };
            if rebuild {
                let data = match board {
                    Some(n) => { let b = self.board.lock().unwrap(); if n.is_empty() { None } else { compose_board(&b.1, &n, w, h) } }
                    None => if path.is_empty() { None } else { load(&path, w, h) },
                };
                *guard = Some(Cache { path: key, w, h, data: data.unwrap_or_else(|| vec![0u8; w as usize * h as usize * 4]) });
            }
            let c = guard.as_ref().unwrap();
            let roll = self.roll.lock().unwrap().1;
            let stride = frame.plane_stride()[0] as usize;
            let data = frame.plane_data_mut(0).map_err(|_| gst::FlowError::Error)?;
            let row = w as usize * 4;
            for y in 0..h as usize {
                data[y * stride..y * stride + row].copy_from_slice(&c.data[y * row..(y + 1) * row]);
            }
            super::super::roll::apply(&roll, t, data, stride, w as usize, h as usize);
            Ok(gst::FlowSuccess::Ok)
        }
    }
}

glib::wrapper! {
    pub struct WsImage(ObjectSubclass<imp::WsImage>) @extends gst_video::VideoFilter, gst_base::BaseTransform, gst::Element, gst::Object;
}

pub fn register() -> Result<(), glib::BoolError> {
    gst::Element::register(None, "wsimage", gst::Rank::NONE, WsImage::static_type())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn einblenden_und_ausblenden() {
        let l = parse_board("2.0000,4.0000,2.0000,4.0000,0.5000,0.2500,0.1,0.1,0.2,0.2,/tmp/a.png;0.0000,10.0000,0.0000,10.0000,0.0000,0.0000,0,0,1,1,/tmp/b.png");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].path, "/tmp/a.png");
        // am Anfang unsichtbar, nach 0,25 s halb, nach 0,5 s ganz, kurz vor dem Ende halb
        assert_eq!(board_shown(&l, 2.0), vec![(1, 64)]);
        assert_eq!(board_shown(&l, 2.25), vec![(0, 32), (1, 64)]);
        assert_eq!(board_shown(&l, 3.0), vec![(0, 64), (1, 64)]);
        assert_eq!(board_shown(&l, 3.875), vec![(0, 32), (1, 64)]);
        assert_eq!(board_shown(&l, 4.0), vec![(1, 64)]);
    }
}
