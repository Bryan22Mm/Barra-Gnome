//! Reproductor: el widget de la barra y su panel. Funciona con Spotify, navegadores y cualquier
//! aplicación que use los controles multimedia de Windows (WinRT GlobalSystemMediaTransportControls).

use crate::barra::{Theme, icon_font, text_font};
use crate::config::Config;
use crate::sistema::{self as so, process_path};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke,
    StrokeKind, TextureHandle, TextureOptions, pos2, vec2,
};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Media::MediaPlaybackAutoRepeatMode;
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::Media::Audio::{
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::Interface;

#[allow(dead_code)]
pub const NEON_BG: Color32 = Color32::from_rgb(0x0d, 0x00, 0x14);
pub const NEON_PINK: Color32 = Color32::from_rgb(0xff, 0x3f, 0xc8);
pub const NEON_PURPLE: Color32 = Color32::from_rgb(0xb2, 0x3c, 0xff);
const I_SHUFFLE: char = '\u{E8B1}';
const I_REPEAT: char = '\u{E8EE}';
const I_REPEAT_ONE: char = '\u{E8ED}';
const I_LIKE: char = '\u{ECC8}';
const I_MUSIC: char = '\u{E8D6}';
const I_VOL: char = '\u{E767}';
const I_MUTE: char = '\u{E74F}';

pub const AUDIOWIDE: &[u8] = include_bytes!("../../fuentes/Audiowide.ttf");

// ---------------------------------------------------------------- sesión multimedia
#[derive(Clone)]
pub struct Info {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String, // AUMID de la aplicación que reproduce
    pub playing: bool,
    pos: f64,
    pub total: f64,
    read_at: Instant,
    pub can_seek: bool,
    pub shuffle: Option<bool>,
    pub repeat: Option<i32>, // 0 no, 1 una, 2 todas
    pub cover: Option<Arc<(usize, usize, Vec<u8>)>>,
}

impl Info {
    /// Posición actual, contando lo que avanzó desde la última lectura.
    pub fn position(&self) -> f64 {
        let p = if self.playing { self.pos + self.read_at.elapsed().as_secs_f64() } else { self.pos };
        p.min(self.total)
    }
}

pub enum Cmd {
    Toggle,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek(f64),
}

pub struct Media {
    info: Arc<Mutex<Option<Info>>>,
    tx: Sender<Cmd>,
}

impl Media {
    pub fn new(ctx: &egui::Context) -> Self {
        let info = Arc::new(Mutex::new(None));
        let (tx, rx) = channel();
        let (out, ctx) = (info.clone(), ctx.clone());
        crate::spawn("musica", move || media_thread(out, rx, ctx));
        Media { info, tx }
    }

    pub fn info(&self) -> Option<Info> {
        self.info.lock().unwrap().clone()
    }

    pub fn command(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

fn media_thread(out: Arc<Mutex<Option<Info>>>, rx: Receiver<Cmd>, ctx: egui::Context) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut manager: Option<Manager> = None;
    let mut cover_key = String::new();
    let mut cover: Option<Arc<(usize, usize, Vec<u8>)>> = None;
    let mut retries = 0;
    let mut last_key = None;
    loop {
        if manager.is_none() {
            manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
        }
        let session = manager.as_ref().and_then(|m| m.GetCurrentSession().ok());
        let info = session.as_ref().and_then(|s| read(s, &mut cover_key, &mut cover, &mut retries).ok().flatten());
        if session.is_none() && manager.is_some() {
            manager = manager.filter(|m| m.GetSessions().is_ok());
        }
        // solo se redibuja si cambió algo o si suena (la barra de progreso avanza)
        let key = info.as_ref().map(|i| (i.title.clone(), i.artist.clone(), i.album.clone(), i.app.clone(), i.playing,
                                         i.total.to_bits(), i.can_seek, i.shuffle, i.repeat,
                                         i.cover.as_ref().map(|c| Arc::as_ptr(c) as usize)));
        let wake = info.as_ref().is_some_and(|i| i.playing) || key != last_key;
        last_key = key;
        *out.lock().unwrap() = info;
        if wake {
            ctx.request_repaint();
        }
        if let Ok(cmd) = rx.recv_timeout(Duration::from_secs(1)) {
            if let Some(s) = &session {
                let _ = run(s, cmd);
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
}

fn run(s: &Session, cmd: Cmd) -> windows::core::Result<()> {
    match cmd {
        Cmd::Toggle => s.TryTogglePlayPauseAsync()?.join().map(|_| ()),
        Cmd::Next => s.TrySkipNextAsync()?.join().map(|_| ()),
        Cmd::Previous => s.TrySkipPreviousAsync()?.join().map(|_| ()),
        Cmd::Seek(sec) => s.TryChangePlaybackPositionAsync((sec * 10_000_000.0) as i64)?.join().map(|_| ()),
        Cmd::Shuffle => {
            let now = s.GetPlaybackInfo()?.IsShuffleActive().and_then(|v| v.Value()).unwrap_or(false);
            s.TryChangeShuffleActiveAsync(!now)?.join().map(|_| ())
        }
        Cmd::Repeat => {
            let now = s.GetPlaybackInfo()?.AutoRepeatMode().and_then(|v| v.Value()).map(|m| m.0).unwrap_or(0);
            let next = match now { 0 => 2, 2 => 1, _ => 0 }; // no -> todas -> una -> no
            s.TryChangeAutoRepeatModeAsync(MediaPlaybackAutoRepeatMode(next))?.join().map(|_| ())
        }
    }
}

fn read(s: &Session, cover_key: &mut String, cover: &mut Option<Arc<(usize, usize, Vec<u8>)>>, retries: &mut u32)
        -> windows::core::Result<Option<Info>> {
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let title = p.Title()?.to_string_lossy();
    if title.is_empty() {
        return Ok(None);
    }
    let (artist, app) = (p.Artist()?.to_string_lossy(), s.SourceAppUserModelId()?.to_string_lossy());
    let key = format!("{app}|{title}|{artist}");
    if key != *cover_key {
        *cover_key = key;
        *cover = None;
        *retries = 4;
    }
    if *retries > 0 {
        // la carátula suele llegar un poco después que el título
        *retries -= 1;
        if let Some(c) = p.Thumbnail().ok().and_then(|t| decode_cover(&t).ok()) {
            *cover = Some(Arc::new(c));
        }
    }
    let pb = s.GetPlaybackInfo()?;
    let playing = pb.PlaybackStatus()? == Status::Playing;
    let can = pb.Controls()?;
    let t = s.GetTimelineProperties()?;
    let total = t.EndTime()?.duration as f64 / 1e7;
    let mut pos = t.Position()?.duration as f64 / 1e7;
    if playing && total > 0.0 {
        let updated = t.LastUpdatedTime()?.universal_time;
        let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
        let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
        pos += ((now - updated) as f64 / 1e7).max(0.0);
    }
    Ok(Some(Info {
        title,
        artist,
        album: p.AlbumTitle()?.to_string_lossy(),
        app,
        playing,
        pos: pos.min(total),
        total,
        read_at: Instant::now(),
        can_seek: total > 0.0 && can.IsPlaybackPositionEnabled()?,
        shuffle: if can.IsShuffleEnabled()? { Some(pb.IsShuffleActive().and_then(|v| v.Value()).unwrap_or(false)) } else { None },
        repeat: if can.IsRepeatEnabled()? { Some(pb.AutoRepeatMode().and_then(|v| v.Value()).map(|m| m.0).unwrap_or(0)) } else { None },
        cover: cover.clone(),
    }))
}

/// La carátula, decodificada por Windows a 160×160 RGBA.
fn decode_cover(r: &windows::Storage::Streams::IRandomAccessStreamReference) -> windows::core::Result<(usize, usize, Vec<u8>)> {
    let stream: IRandomAccessStream = r.OpenReadAsync()?.join()?.cast()?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let tr = BitmapTransform::new()?;
    tr.SetScaledWidth(160)?;
    tr.SetScaledHeight(160)?;
    tr.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, &tr,
                                                ExifOrientationMode::IgnoreExifOrientation,
                                                ColorManagementMode::DoNotColorManage)?.join()?;
    Ok((160, 160, data.DetachPixelData()?.to_vec()))
}

/// Imagen de un archivo (png, jpg, ico...) a size×size RGBA. En otro hilo: WinRT bloquea.
pub fn decode_file(path: &str, size: u32) -> Option<(usize, usize, Vec<u8>)> {
    let path = path.to_string();
    crate::spawn("imagen", move || -> Option<(usize, usize, Vec<u8>)> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let run = || -> windows::core::Result<(usize, usize, Vec<u8>)> {
            let file = windows::Storage::StorageFile::GetFileFromPathAsync(&windows::core::HSTRING::from(path.as_str()))?.join()?;
            let stream: IRandomAccessStream = file.OpenReadAsync()?.join()?.cast()?;
            let dec = BitmapDecoder::CreateAsync(&stream)?.join()?;
            let tr = BitmapTransform::new()?;
            tr.SetScaledWidth(size)?;
            tr.SetScaledHeight(size)?;
            tr.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
            let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, &tr,
                                                        ExifOrientationMode::RespectExifOrientation,
                                                        ColorManagementMode::DoNotColorManage)?.join()?;
            Ok((size as usize, size as usize, data.DetachPixelData()?.to_vec()))
        };
        run().ok()
    }).join().ok().flatten()
}

// ---------------------------------------------------------------- volumen de la aplicación
/// Controles de volumen de un programa (vacío si no está usando el audio).
pub fn app_audio(exe: &str) -> Vec<ISimpleAudioVolume> {
    let mut out = Vec::new();
    if exe.is_empty() {
        return out;
    }
    let exe = exe.to_lowercase();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else { return out };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(list) = mgr.GetSessionEnumerator() else { return out };
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(c) = list.GetSession(i) else { continue };
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            let pid = c2.GetProcessId().unwrap_or(0);
            let path = if pid != 0 { process_path(pid).unwrap_or_default().to_lowercase() } else { String::new() };
            let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if path == exe || (!exe.contains('\\') && name == exe) {
                if let Ok(v) = c.cast::<ISimpleAudioVolume>() {
                    out.push(v);
                }
            }
        }
    }
    out
}

/// Spotify no ofrece "me gusta" a otras aplicaciones: se usa su atajo Alt+Mayús+B, que necesita
/// tener la ventana delante un instante.
pub fn spotify_like(hwnd: windows::Win32::Foundation::HWND) {
    let (raw, prev) = (hwnd.0 as isize, crate::ventanas::foreground_window().0 as isize);
    crate::spawn("musica: orden", move || {
        use windows::Win32::Foundation::HWND;
        let h = HWND(raw as *mut _);
        let was_min = crate::ventanas::is_minimized(h);
        crate::ventanas::activate(h);
        std::thread::sleep(Duration::from_millis(350));
        if crate::ventanas::foreground_window() == h {
            so::send_keys(&[0x12, 0x10, b'B']);
        }
        std::thread::sleep(Duration::from_millis(250));
        if was_min {
            crate::ventanas::minimize(h);
        }
        if prev != 0 && prev != raw {
            crate::ventanas::activate(HWND(prev as *mut _));
        }
    });
}

// ---------------------------------------------------------------- dibujos
fn neon(cfg: &Config) -> bool {
    cfg.str("musica_estilo") == "neon"
}

pub fn music_font(cfg: &Config, size: f32, bold: bool) -> FontId {
    if neon(cfg) { FontId::new(size * 4.0 / 3.0, FontFamily::Name("audiowide".into())) } else { text_font(size, bold) }
}

/// Color medio de la carátula, avivado para que se note como fondo.
pub fn cover_color(c: &(usize, usize, Vec<u8>)) -> Color32 {
    let n = (c.0 * c.1).max(1) as f32;
    let sum = c.2.chunks(4).fold([0f32; 3], |a, p| [a[0] + p[0] as f32, a[1] + p[1] as f32, a[2] + p[2] as f32]);
    let (r, g, b) = (sum[0] / n / 255.0, sum[1] / n / 255.0, sum[2] / n / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let h = if max == min { 0.0 } else if max == r { 60.0 * ((g - b) / (max - min)).rem_euclid(6.0) }
            else if max == g { 60.0 * ((b - r) / (max - min) + 2.0) } else { 60.0 * ((r - g) / (max - min) + 4.0) };
    let s = if max == 0.0 { 0.0 } else { ((max - min) / max * 1.5).min(1.0) };
    let v = ((max * 255.0 + 30.0).clamp(90.0, 190.0)) / 255.0;
    let c2 = v * s;
    let x = c2 * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as i32 { 0 => (c2, x, 0.0), 1 => (x, c2, 0.0), 2 => (0.0, c2, x), 3 => (0.0, x, c2), 4 => (x, 0.0, c2), _ => (c2, 0.0, x) };
    let m = v - c2;
    Color32::from_rgb(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

/// Círculo con degradado vertical (varios tonos de arriba a abajo).
fn gradient_circle(p: &Painter, c: Pos2, r: f32, stops: &[(f32, Color32)]) {
    let color_at = |y: f32| {
        let t = ((y - (c.y - r)) / (2.0 * r)).clamp(0.0, 1.0);
        let i = stops.windows(2).position(|w| t <= w[1].0).unwrap_or(stops.len() - 2);
        let (a, b) = (stops[i], stops[i + 1]);
        lerp(a.1, b.1, (t - a.0) / (b.0 - a.0).max(1e-4))
    };
    let mut m = Mesh::default();
    m.colored_vertex(c, color_at(c.y));
    let n = 48;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let v = c + vec2(a.cos(), a.sin()) * r;
        m.colored_vertex(v, color_at(v.y));
        if i > 0 {
            m.add_triangle(0, i as u32, i as u32 + 1);
        }
    }
    p.add(Shape::mesh(m));
}

/// Anillo que se desvanece hacia fuera (resplandor).
fn glow(p: &Painter, c: Pos2, inner: f32, outer: f32, color: Color32) {
    let mut m = Mesh::default();
    let n = 48;
    let clear = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let d = vec2(a.cos(), a.sin());
        m.colored_vertex(c + d * inner, color);
        m.colored_vertex(c + d * outer, clear);
        if i > 0 {
            let k = (i * 2) as u32;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(Shape::mesh(m));
}

/// Botón central. En neón es un atardecer con franjas; si no, un círculo del color de Windows.
pub fn draw_play(p: &Painter, c: Pos2, r: f32, playing: bool, hover: bool, cfg: &Config, t: &Theme) {
    let ink;
    if neon(cfg) {
        glow(p, c, r * 0.9, r * 1.45, Color32::from_rgba_unmultiplied(0xff, 0x3f, 0xc8, if hover { 230 } else { 150 }));
        gradient_circle(p, c, r, &[(0.0, Color32::from_rgb(0xff, 0xd8, 0x4a)), (0.5, Color32::from_rgb(0xff, 0x9a, 0x45)),
                                   (1.0, Color32::from_rgb(0xff, 0x3f, 0x86))]);
        for i in 0..5 {
            let (y0, h) = (c.y - r * 0.08 + i as f32 * r * 0.23, r * (0.05 + i as f32 * 0.016));
            let dy = (y0 - c.y).abs().max((y0 + h - c.y).abs());
            if dy < r {
                let half = (r * r - dy * dy).sqrt();
                p.rect_filled(Rect::from_min_size(pos2(c.x - half, y0), vec2(2.0 * half, h)), 0.0, Color32::from_rgb(0x3a, 0x05, 0x30));
            }
        }
        ink = Color32::from_rgb(0x2a, 0x04, 0x24);
    } else {
        let a = Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2]);
        p.circle_filled(c, r, if hover { lerp(a, Color32::WHITE, 0.15) } else { a });
        let light = 0.299 * t.accent[0] as f32 + 0.587 * t.accent[1] as f32 + 0.114 * t.accent[2] as f32 > 160.0;
        ink = if light { Color32::from_rgb(0x1b, 0x1b, 0x1f) } else { Color32::WHITE };
    }
    if playing {
        for dx in [-0.36, 0.1] {
            p.rect_filled(Rect::from_min_size(pos2(c.x + dx * r, c.y - r * 0.42), vec2(r * 0.26, r * 0.84)), 0.0, ink);
        }
    } else {
        p.add(Shape::convex_polygon(vec![pos2(c.x - r * 0.28, c.y - r * 0.46), pos2(c.x + r * 0.5, c.y),
                                         pos2(c.x - r * 0.28, c.y + r * 0.46)], ink, Stroke::NONE));
    }
}

/// Anterior / siguiente: triángulo macizo con una barra.
fn draw_skip(p: &Painter, c: Pos2, size: f32, color: Color32, forward: bool) {
    let s = size / 2.0 * if forward { 1.0 } else { -1.0 };
    p.add(Shape::convex_polygon(vec![pos2(c.x - s, c.y - size / 2.0), pos2(c.x + s * 0.55, c.y), pos2(c.x - s, c.y + size / 2.0)],
                                color, Stroke::NONE));
    let x = (c.x + s * 0.6).min(c.x + s);
    p.rect_filled(Rect::from_min_size(pos2(x, c.y - size / 2.0), vec2(s.abs() * 0.4, size)), 0.0, color);
}

/// Barras de sonido sobre la línea de progreso: lo ya reproducido brilla, lo demás queda tenue.
pub fn draw_visualizer(p: &Painter, r: Rect, levels: Option<&[f32]>, ratio: f32, color: Option<Color32>, cfg: &Config, t: &Theme) {
    let dim = if neon(cfg) { Color32::from_rgba_unmultiplied(255, 255, 255, 60) } else { t.a(60) };
    let accent = color.unwrap_or(Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2]));
    let (top, bottom) = if neon(cfg) { (NEON_PINK, NEON_PURPLE) } else { (accent, accent) };
    let cut = r.left() + r.width() * ratio;
    let live = levels.filter(|_| cfg.flag("musica_visualizador"));
    let Some(levels) = live else {
        let y = r.bottom() - 2.0;
        p.rect_filled(Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), 2.0)), 0.0, dim);
        p.rect_filled(Rect::from_min_size(pos2(r.left(), y), vec2((cut - r.left()).max(0.0), 2.0)), 0.0, top);
        return;
    };
    let n = ((r.width() / 3.0) as usize).max(2);
    let mut m = Mesh::default();
    for i in 0..n {
        let pos = i as f32 / (n - 1) as f32 * (levels.len() - 1) as f32;
        let a = pos as usize;
        let v = levels[a] + (levels[(a + 1).min(levels.len() - 1)] - levels[a]) * (pos - a as f32);
        let h = 1.5 + v * (r.height() - 1.5);
        let x = r.left() + i as f32 * 3.0;
        let (ct, cb) = if x <= cut { (lerp(bottom, top, h / r.height()), bottom) } else { (dim, dim) };
        let k = m.vertices.len() as u32;
        m.colored_vertex(pos2(x, r.bottom() - h), ct);
        m.colored_vertex(pos2(x + 2.0, r.bottom() - h), ct);
        m.colored_vertex(pos2(x, r.bottom()), cb);
        m.colored_vertex(pos2(x + 2.0, r.bottom()), cb);
        m.add_triangle(k, k + 1, k + 2);
        m.add_triangle(k + 1, k + 2, k + 3);
    }
    p.add(Shape::mesh(m));
}

fn rounded_image(p: &Painter, tex: &TextureHandle, r: Rect, radius: f32) {
    p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE)
        .with_texture(tex.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))));
}

pub(crate) fn elide(p: &Painter, text: &str, font: &FontId, max: f32) -> String {
    let w = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if w(text) <= max {
        return text.to_string();
    }
    let mut cs: Vec<char> = text.chars().collect();
    while cs.len() > 1 {
        cs.pop();
        let s = cs.iter().collect::<String>().trim_end().to_string() + "…";
        if w(&s) <= max {
            return s;
        }
    }
    "…".into()
}

pub fn fmt_time(s: f64) -> String {
    format!("{}:{:02}", s as i64 / 60, s as i64 % 60)
}

// ---------------------------------------------------------------- widget de la barra
pub const COVER: f32 = 28.0;
const SMALL: f32 = 24.0;
const PLAY: f32 = 36.0;
const H: f32 = 36.0; // alto de diseño: todo se dibuja a esta medida y se escala al alto real

/// level 2: todos los botones; 1: solo anterior/pausa/siguiente; 0: solo la carátula.
pub fn buttons(cfg: &Config, info: &Info, level: u8) -> Vec<&'static str> {
    if level == 0 || !cfg.flag("musica_botones") {
        return vec![];
    }
    if level == 1 || !cfg.flag("musica_extras") {
        return vec!["previous", "toggle", "next"];
    }
    let mut v = if info.app.to_lowercase().contains("spotify") { vec!["like"] } else { vec![] };
    v.extend(["shuffle", "previous", "toggle", "next", "repeat", "mute"]);
    v
}

fn text_x(cfg: &Config) -> f32 {
    if cfg.flag("musica_caratula") { COVER + 16.0 } else { 10.0 }
}

pub fn wanted(cfg: &Config, info: &Option<Info>) -> bool {
    cfg.flag("musica") && info.as_ref().is_some_and(|i| i.playing || !cfg.flag("musica_ocultar_pausa"))
}

/// Ancho en la barra para un nivel, a un alto de barra dado.
pub fn width_for(cfg: &Config, info: &Info, level: u8, height: f32) -> f32 {
    let k = (height / H).max(0.5);
    let w = if level == 0 {
        COVER + 12.0
    } else {
        text_x(cfg) + cfg.int("musica_ancho").clamp(40, 400) as f32 + 14.0
            + buttons(cfg, info, level).iter().map(|b| if *b == "toggle" { PLAY } else { SMALL }).sum::<f32>()
    };
    (w * k).round()
}

fn button_rects(cfg: &Config, info: &Info, level: u8, r: Rect, k: f32) -> Vec<(&'static str, Rect)> {
    let names = buttons(cfg, info, level);
    let mut x = r.width() / k - 6.0 - names.iter().map(|b| if *b == "toggle" { PLAY } else { SMALL }).sum::<f32>();
    names.into_iter().map(|b| {
        let w = if b == "toggle" { PLAY } else { SMALL };
        let rect = Rect::from_min_size(r.min + vec2(x * k, 0.0), vec2(w * k, (H - 7.0) * k));
        x += w;
        (b, rect)
    }).collect()
}

/// Qué botón hay bajo el puntero (None: el resto del widget).
pub fn button_at(cfg: &Config, info: &Info, level: u8, r: Rect, pt: Pos2) -> Option<&'static str> {
    let k = (r.height() / H).max(0.5);
    button_rects(cfg, info, level, r, k).into_iter().find(|(_, br)| br.contains(pt)).map(|(b, _)| b)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pill(p: &Painter, r: Rect, cfg: &Config, t: &Theme, info: &Info, level: u8, cover: Option<&TextureHandle>,
                 levels: Option<&[f32]>, hover: Option<Pos2>, muted: bool) {
    let k = (r.height() / H).max(0.5);
    let at = |x: f32, y: f32| r.min + vec2(x * k, y * k);
    let style = cfg.str("musica_estilo");
    let tint = if neon(cfg) { Some(Color32::from_rgba_unmultiplied(0x0d, 0x00, 0x14, 225)) }
               else if style == "caratula" { info.cover.as_ref().map(|c| { let x = cover_color(c); Color32::from_rgba_unmultiplied(x.r(), x.g(), x.b(), 150) }) }
               else { None };
    if let Some(tc) = tint {
        p.rect_filled(r, 8.0 * k, tc);
    }
    let fg = if tint.is_some() { Color32::WHITE } else { t.fg };
    // carátula
    if cfg.flag("musica_caratula") || level == 0 {
        let y = if level > 0 { 2.0 } else { (H - COVER) / 2.0 };
        let cr = Rect::from_min_size(at(6.0, y), vec2(COVER * k, COVER * k));
        match cover {
            Some(tex) => rounded_image(p, tex, cr, 4.0 * k),
            None => { p.text(cr.center(), Align2::CENTER_CENTER, I_MUSIC, icon_font(11.0 * k), fg); }
        }
        if neon(cfg) {
            for (w, a) in [(4.5, 50), (3.0, 90), (1.4, 255)] {
                p.rect_stroke(cr, 4.0 * k, Stroke::new(w * k, Color32::from_rgba_unmultiplied(0xff, 0x3f, 0xc8, a)), StrokeKind::Middle);
            }
        }
    }
    if level == 0 {
        return;
    }
    // título y artista
    let (x, room) = (text_x(cfg), cfg.int("musica_ancho").clamp(40, 400) as f32);
    let two = cfg.flag("musica_artista") && !info.artist.is_empty();
    let tf = music_font(cfg, 9.0 * k, true);
    let title = elide(p, &info.title, &tf, room * k);
    let ty = if two { 9.0 } else { (H - 7.0) / 2.0 };
    p.text(at(x, ty), Align2::LEFT_CENTER, title, tf, fg);
    if two {
        let af = music_font(cfg, 7.0 * k, false);
        let artist = elide(p, &info.artist, &af, room * k);
        p.text(at(x, 21.5), Align2::LEFT_CENTER, artist, af, Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 205));
    }
    // botones
    let over = hover.and_then(|pt| button_at(cfg, info, level, r, pt));
    let accent = if neon(cfg) { NEON_PINK } else { Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2]) };
    for (name, br) in button_rects(cfg, info, level, r, k) {
        let c = br.center();
        let alpha = if Some(name) == over { 255 } else if matches!(name, "previous" | "next") { 235 } else { 165 };
        let color = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), alpha);
        match name {
            "toggle" => draw_play(p, c, 12.5 * k, info.playing, Some(name) == over, cfg, t),
            "previous" | "next" => draw_skip(p, c, 11.0 * k, color, name == "next"),
            _ => {
                let on = match name { "shuffle" => info.shuffle == Some(true), "repeat" => info.repeat.is_some_and(|r| r > 0), "mute" => muted, _ => false };
                let glyph = match name {
                    "like" => I_LIKE,
                    "shuffle" => I_SHUFFLE,
                    "mute" => if muted { I_MUTE } else { I_VOL },
                    _ => if info.repeat == Some(1) { I_REPEAT_ONE } else { I_REPEAT },
                };
                p.text(c, Align2::CENTER_CENTER, glyph, icon_font(10.0 * k), if on { accent } else { color });
            }
        }
    }
    if cfg.flag("musica_progreso") {
        let vr = Rect::from_min_size(at(7.0, H - 8.0), vec2(r.width() - 14.0 * k, 6.5 * k));
        let ratio = if info.total > 0.0 { (info.position() / info.total) as f32 } else { 0.0 };
        draw_visualizer(p, vr, if info.playing { levels } else { None }, ratio, tint.map(|_| fg), cfg, t);
    }
}

/// Textura de la carátula, que solo se vuelve a subir cuando cambia.
#[derive(Default)]
pub struct CoverCache {
    src: Option<Arc<(usize, usize, Vec<u8>)>>,
    pub tex: Option<TextureHandle>,
}

impl CoverCache {
    pub fn update(&mut self, ctx: &egui::Context, info: &Option<Info>) {
        let src = info.as_ref().and_then(|i| i.cover.clone());
        let same = match (&src, &self.src) { (Some(a), Some(b)) => Arc::ptr_eq(a, b), (None, None) => true, _ => false };
        if !same {
            self.tex = src.as_ref().map(|c| {
                ctx.load_texture("caratula", ColorImage::from_rgba_unmultiplied([c.0, c.1], &c.2), TextureOptions::LINEAR)
            });
            self.src = src;
        }
    }
}

// ---------------------------------------------------------------- panel
pub enum PanelAction {
    Cmd(Cmd),
    Like,
    OpenApp,
    Volume(f32),
}

/// Carátula grande, barra para saltar dentro de la canción, aleatorio, repetir y volumen de la app.
#[allow(clippy::too_many_arguments)]
pub fn panel_ui(ui: &mut egui::Ui, cfg: &Config, t: &Theme, info: &Info, cover: Option<&TextureHandle>, levels: Option<&[f32]>,
                app_name: &str, volume: Option<f32>, seek: &mut Option<f32>) -> Vec<PanelAction> {
    let mut out = Vec::new();
    let full = ui.max_rect();
    let p = ui.painter().clone();
    // fondo de color: morado en neón, el de la carátula en ese estilo
    let base = if neon(cfg) { Some(Color32::from_rgb(0x4a, 0x0a, 0x66)) }
               else if cfg.str("musica_estilo") == "caratula" { info.cover.as_ref().map(|c| cover_color(c)) } else { None };
    if let Some(b) = base {
        let mut m = Mesh::default();
        let (top, bot) = (Color32::from_rgba_unmultiplied(b.r(), b.g(), b.b(), 150), Color32::from_rgba_unmultiplied(b.r(), b.g(), b.b(), 30));
        m.colored_vertex(full.left_top(), top);
        m.colored_vertex(full.right_top(), top);
        m.colored_vertex(full.left_bottom(), bot);
        m.colored_vertex(full.right_bottom(), bot);
        m.add_triangle(0, 1, 2);
        m.add_triangle(1, 2, 3);
        p.add(Shape::mesh(m));
    }
    let inner = full.shrink(14.0);
    let fg = t.fg;
    let dim = t.a(170);
    // aplicación de origen
    let src = Rect::from_min_size(inner.min, vec2(inner.width(), 24.0));
    let resp = ui.interact(src, ui.scope_id().with("origen"), egui::Sense::click());
    if resp.hovered() {
        p.rect_filled(src, 6.0, t.a(28));
    }
    p.text(pos2(src.left() + 8.0, src.center().y), Align2::LEFT_CENTER, app_name, text_font(10.0, false), fg);
    if resp.clicked() {
        out.push(PanelAction::OpenApp);
    }
    // carátula y textos
    let cr = Rect::from_min_size(pos2(inner.left(), src.bottom() + 10.0), vec2(120.0, 120.0));
    match cover {
        Some(tex) => rounded_image(&p, tex, cr, 10.0),
        None => {
            p.rect_filled(cr, 10.0, t.a(20));
            p.text(cr.center(), Align2::CENTER_CENTER, I_MUSIC, icon_font(28.0), dim);
        }
    }
    let tx = cr.right() + 14.0;
    let room = inner.right() - tx;
    let tf = music_font(cfg, 11.0, true);
    let galley = p.layout(info.title.clone(), tf, fg, room);
    let lines = galley.size().y.min(64.0);
    let mut y = cr.center().y - (lines + 38.0) / 2.0;
    p.galley(pos2(tx, y), galley, fg);
    y += lines + 4.0;
    p.text(pos2(tx, y), Align2::LEFT_TOP, elide(&p, &info.artist, &text_font(10.0, false), room), text_font(10.0, false), fg);
    p.text(pos2(tx, y + 18.0), Align2::LEFT_TOP, elide(&p, &info.album, &text_font(9.0, false), room), text_font(9.0, false), dim);
    // visualizador y posición
    let mut y = cr.bottom() + 12.0;
    let ratio = if info.total > 0.0 { (info.position() / info.total) as f32 } else { 0.0 };
    if cfg.flag("musica_visualizador") {
        draw_visualizer(&p, Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), 34.0)),
                        if info.playing { levels } else { None }, seek.unwrap_or(ratio), None, cfg, t);
        y += 40.0;
    }
    let bar = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), 16.0));
    let resp = ui.interact(bar, ui.scope_id().with("posicion"), egui::Sense::click_and_drag());
    let shown = seek.unwrap_or(ratio);
    let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 4.0));
    let accent = Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2]);
    p.rect_filled(track, 2.0, t.a(50));
    p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * shown, 4.0)), 2.0, accent);
    if info.can_seek {
        p.circle_filled(pos2(track.left() + track.width() * shown, track.center().y), 7.0, fg);
        if let Some(pt) = resp.interact_pointer_pos() {
            *seek = Some(((pt.x - track.left()) / track.width()).clamp(0.0, 1.0));
        }
        if resp.drag_stopped() || resp.clicked() {
            if let Some(v) = seek.take() {
                out.push(PanelAction::Cmd(Cmd::Seek(v as f64 * info.total)));
            }
        }
    }
    y += 20.0;
    if info.total > 0.0 {
        let pos = seek.map(|v| v as f64 * info.total).unwrap_or(info.position());
        p.text(pos2(inner.left(), y), Align2::LEFT_TOP, fmt_time(pos), text_font(9.0, false), dim);
        p.text(pos2(inner.right(), y), Align2::RIGHT_TOP, fmt_time(info.total), text_font(9.0, false), dim);
    }
    y += 22.0;
    // controles
    let spotify = info.app.to_lowercase().contains("spotify");
    let mut row: Vec<(&str, f32)> = vec![];
    if spotify {
        row.push(("like", 36.0));
    }
    row.extend([("shuffle", 36.0), ("previous", 36.0), ("toggle", 58.0), ("next", 36.0), ("repeat", 36.0)]);
    let total_w: f32 = row.iter().map(|(_, w)| w + 8.0).sum::<f32>() - 8.0;
    let mut x = inner.center().x - total_w / 2.0;
    for (name, w) in row {
        let r = Rect::from_min_size(pos2(x, y), vec2(w, 58.0));
        let br = Rect::from_center_size(r.center(), vec2(w, w));
        let resp = ui.interact(br, ui.scope_id().with(name), egui::Sense::click());
        let enabled = match name { "shuffle" => info.shuffle.is_some(), "repeat" => info.repeat.is_some(), _ => true };
        let on = match name { "shuffle" => info.shuffle == Some(true), "repeat" => info.repeat.is_some_and(|r| r > 0), _ => false };
        if resp.hovered() && name != "toggle" && enabled {
            p.rect_filled(br, 6.0, t.a(28));
        }
        let color = if !enabled { t.a(90) } else if on { accent } else { fg };
        match name {
            "toggle" => draw_play(&p, br.center(), 20.0, info.playing, resp.hovered(), cfg, t),
            "previous" => { p.text(br.center(), Align2::CENTER_CENTER, '\u{E892}', icon_font(12.0), color); }
            "next" => { p.text(br.center(), Align2::CENTER_CENTER, '\u{E893}', icon_font(12.0), color); }
            "like" => { p.text(br.center(), Align2::CENTER_CENTER, I_LIKE, icon_font(12.0), color); }
            "shuffle" => { p.text(br.center(), Align2::CENTER_CENTER, I_SHUFFLE, icon_font(12.0), color); }
            _ => { p.text(br.center(), Align2::CENTER_CENTER, if info.repeat == Some(1) { I_REPEAT_ONE } else { I_REPEAT }, icon_font(12.0), color); }
        }
        if resp.clicked() && enabled {
            out.push(match name {
                "toggle" => PanelAction::Cmd(Cmd::Toggle),
                "previous" => PanelAction::Cmd(Cmd::Previous),
                "next" => PanelAction::Cmd(Cmd::Next),
                "shuffle" => PanelAction::Cmd(Cmd::Shuffle),
                "repeat" => PanelAction::Cmd(Cmd::Repeat),
                _ => PanelAction::Like,
            });
        }
        x += w + 8.0;
    }
    y += 66.0;
    // volumen de esta aplicación
    if let Some(v) = volume {
        p.text(pos2(inner.left() + 8.0, y + 8.0), Align2::CENTER_CENTER, I_VOL, icon_font(12.0), fg);
        let bar = Rect::from_min_size(pos2(inner.left() + 30.0, y), vec2(inner.width() - 30.0, 16.0));
        let resp = ui.interact(bar, ui.scope_id().with("volumen"), egui::Sense::click_and_drag());
        let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 4.0));
        p.rect_filled(track, 2.0, t.a(50));
        p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * v, 4.0)), 2.0, accent);
        p.circle_filled(pos2(track.left() + track.width() * v, track.center().y), 7.0, fg);
        if let Some(pt) = resp.interact_pointer_pos() {
            out.push(PanelAction::Volume(((pt.x - track.left()) / track.width()).clamp(0.0, 1.0)));
        }
    }
    let _ = CornerRadius::ZERO;
    out
}

/// Alto que necesita el panel.
pub fn panel_height(cfg: &Config, has_volume: bool) -> f32 {
    14.0 + 24.0 + 10.0 + 120.0 + 12.0 + if cfg.flag("musica_visualizador") { 40.0 } else { 0.0 } + 20.0 + 22.0 + 66.0
        + if has_volume { 24.0 } else { 0.0 } + 14.0
}
