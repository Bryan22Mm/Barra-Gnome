//! Barra superior: botón | aplicación activa | reloj | recursos y estado.
//! Misma distribución por zonas que la versión de Python (config "orden").

use crate::bandeja::{self, Click, NotifyAction, Service, TrayIcon};
use crate::actividades::Overview;
use crate::buscar::{self, Search};
use crate::paneles::{self, Action, AppTarget, Env, Geo, Kind, Panels, Stats};
use crate::config::Config;
use crate::dock::{Dock, DockRequest};
use crate::espectro::Spectrum;
use crate::musica::{self, CoverCache, Media, PanelAction};
use crate::guardian;
use crate::sistema::{self as so, AppBar, Volume};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, pos2, vec2,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::System;
use windows::Win32::Foundation::{HWND, RECT};

/// Ancho de la franja "mostrar escritorio" de la esquina.
const CORNER: f32 = 10.0;
pub const TITLE: &str = "BarraSuperiorUbuntu";
const MUSIC_TITLE: &str = "BarraSuperiorUbuntu panel musica";
const TRAY_TITLE: &str = "BarraSuperiorUbuntu panel bandeja";
const I_DOWN: char = '\u{E70D}';
const DIAS: [&str; 7] = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"];
const MESES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];

// glifos de Segoe Fluent Icons (los mismos que en piezas.py)
const I_ETH: char = '\u{E839}';
const I_GLOBE: char = '\u{E774}';
const I_WIFI: char = '\u{E701}';
const I_MUTE: char = '\u{E74F}';
const I_NO_NET: char = '\u{F384}';

// ---------------------------------------------------------------- colores
#[derive(Clone)]
pub struct Theme {
    pub accent: [u8; 3],
    pub dark: bool,
    pub fg: Color32,
    pub mono: bool,
}

impl Theme {
    fn new() -> Self {
        let mut t = Theme { accent: [0, 120, 212], dark: true, fg: Color32::WHITE, mono: false };
        t.sync();
        t
    }

    /// true si el usuario cambió los colores de Windows.
    fn sync(&mut self) -> bool {
        let (accent, dark) = so::windows_colors();
        let changed = accent != self.accent || dark != self.dark;
        self.accent = accent;
        self.dark = dark;
        self.fg = if dark { Color32::WHITE } else { Color32::from_rgb(0x1b, 0x1b, 0x1f) };
        changed
    }

    /// Color de los iconos y textos de la barra: el del tema o blanco/negro fijo.
    pub fn ink(&mut self, mode: &str) {
        let (fg, mono) = match mode {
            "blanco" => (Color32::WHITE, true),
            "negro" => (Color32::from_rgb(0x0c, 0x0c, 0x10), true),
            _ => (if self.dark { Color32::WHITE } else { Color32::from_rgb(0x1b, 0x1b, 0x1f) }, false),
        };
        self.fg = fg;
        self.mono = mono;
    }

    pub fn a(&self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(self.fg.r(), self.fg.g(), self.fg.b(), alpha)
    }

    /// Fondo de la barra. Nunca alfa 0: Windows no entregaría los clics.
    pub fn background(&self, cfg: &Config, opacity: i64) -> Color32 {
        let [r, g, b] = if cfg.str("tinte") == "acento" {
            let [r, g, b] = self.accent;
            if self.dark {
                [(r as f32 / 1.7) as u8, (g as f32 / 1.7) as u8, (b as f32 / 1.7) as u8]
            } else {
                [r.saturating_add(((255 - r) as f32 * 0.33) as u8), g.saturating_add(((255 - g) as f32 * 0.33) as u8),
                 b.saturating_add(((255 - b) as f32 * 0.33) as u8)]
            }
        } else if self.dark {
            [0x17, 0x17, 0x1b]
        } else {
            [0xf5, 0xf5, 0xf8]
        };
        let alpha = if cfg.str("efecto") == "solido" { 255 } else { ((opacity as f32 * 2.55).round() as u8).max(1) };
        Color32::from_rgba_unmultiplied(r, g, b, alpha)
    }
}

pub fn text_font(size: f32, bold: bool) -> FontId {
    // tamaños en puntos de Qt (como en Python): 1 pt = 4/3 px
    FontId::new(size * 4.0 / 3.0, if bold { FontFamily::Name("bold".into()) } else { FontFamily::Proportional })
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size * 4.0 / 3.0, FontFamily::Name("iconos".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let mut add = |name: &str, files: &[&str]| -> bool {
        for f in files {
            let path = dir.join(f);
            if let Some(bytes) = so::map_file(&path) {
                fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
                return true;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
                return true;
            }
        }
        false
    };
    let text = add("texto", &["SegUIVar.ttf", "segoeui.ttf"]);
    let bold = add("negrita", &["seguisb.ttf", "segoeuib.ttf"]);
    let icons = add("glifos", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if text {
        prop.insert(0, "texto".into());
    }
    let mut b = if bold { vec!["negrita".to_string()] } else { vec![] };
    b.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("bold".into()), b);
    let mut i = if icons { vec!["glifos".to_string()] } else { vec![] };
    i.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("iconos".into()), i);
    fonts.font_data.insert("audiowide".into(), Arc::new(FontData::from_static(crate::musica::AUDIOWIDE)));
    let mut a = vec!["audiowide".to_string()];
    a.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("audiowide".into()), a);
    ctx.set_fonts(fonts);
}

// ---------------------------------------------------------------- estado que se dibuja
#[derive(Default)]
struct AppInfo {
    hwnd: Option<HWND>,
    exe: String,
    name: String,
    icon: Option<TextureHandle>,
}

struct Status {
    net: (&'static str, u8),
    volume: Option<(u32, bool)>,
    battery: Option<so::Battery>,
}

pub struct Bar {
    last_fg: Option<HWND>,
    cfg: Config,
    theme: Theme,
    hwnd: Option<HWND>,
    appbar: Option<AppBar>,
    started: Instant,
    last_window: Option<Instant>,
    last_stats: Option<Instant>,
    sys: System,
    cpu: f32,
    ram: f32,
    volume: Volume,
    status: Status,
    app: AppInfo,
    desktops: (usize, usize),
    hidden: bool,
    shape: Option<(String, bool)>, // efecto aplicado y si va redondeada
    dock: Dock,
    scale: f32,
    media: Media,
    info: Option<musica::Info>,
    cover: CoverCache,
    spectrum: Spectrum,
    music_level: u8,
    muted: bool,
    panel: Option<MusicPanel>,
    tray: Service,
    winkey: Service,
    notify: Service,
    avisos: Service,
    last_net: Option<Instant>,
    last_net_bytes: Option<Instant>,
    tray_icons: Vec<TrayIcon>,
    tray_version: u64,
    tray_tex: HashMap<String, (u64, TextureHandle)>,
    tray_slots: Vec<(String, Rect)>, // iconos a la vista en la barra, en puntos de la barra
    tray_panel: Option<Popup>,
    tray_drag: Option<String>,
    search: Search,
    panels: Panels,
    overview: Overview,
    stats: Stats,
    disks: Option<sysinfo::Disks>,
    networks: Option<sysinfo::Networks>,
    slots: HashMap<String, Rect>, // dónde quedó cada elemento (para colocar sus paneles)
    edit_drag: Option<(String, f32)>, // modo edición: elemento arrastrado y x inicial
    left_image: Option<(String, Option<TextureHandle>)>,
    quitting: bool,
}

/// Panel sencillo bajo un elemento de la barra.
struct Popup {
    hwnd: Option<HWND>,
    anchor: Rect,
    opened: Instant,
}

/// Panel desplegable del reproductor.
struct MusicPanel {
    hwnd: Option<HWND>,
    anchor: Rect, // widget de la barra, en puntos de la barra
    seek: Option<f32>,
    audio: Vec<windows::Win32::Media::Audio::ISimpleAudioVolume>,
    opened: Instant,
}

impl Bar {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
        bandeja::set_context(&cc.egui_ctx);
        Bar {
            cfg: Config::load(),
            theme: Theme::new(),
            hwnd: None,
            appbar: None,
            started: Instant::now(),
            last_window: None,
            last_stats: None,
            sys: System::new().expect("sysinfo"),
            cpu: 0.0,
            ram: 0.0,
            volume: Volume::new(),
            status: Status { net: ("", 0), volume: None, battery: None },
            app: AppInfo::default(),
            desktops: (1, 0),
            hidden: false,
            shape: None,
            dock: Dock::new(),
            scale: 1.0,
            media: Media::new(&cc.egui_ctx),
            info: None,
            cover: CoverCache::default(),
            spectrum: Spectrum::new(),
            music_level: 2,
            muted: false,
            panel: None,
            tray: Service::default(),
            winkey: Service::default(),
            notify: Service::default(),
            avisos: Service::default(),
            last_net: None,
            last_net_bytes: None,
            tray_icons: Vec::new(),
            tray_version: 0,
            tray_tex: HashMap::new(),
            tray_slots: Vec::new(),
            tray_panel: None,
            tray_drag: None,
            search: Search::new(),
            panels: Panels::new(),
            overview: Overview::default(),
            stats: Stats { history: VecDeque::from([0.0]), ..Default::default() },
            disks: sysinfo::Disks::new_with_refreshed_list().ok(),
            networks: sysinfo::Networks::new_with_refreshed_list().ok(),
            slots: HashMap::new(),
            edit_drag: None,
            left_image: None,
            last_fg: None,
            quitting: false,
        }
    }

    fn bar_height(&self) -> i64 {
        self.cfg.int("barra_alto").clamp(24, 80)
    }

    // ---- ventana: posición, espacio reservado, efecto
    /// `thorough`: también los servicios, la barra de Windows y el espacio reservado (hablar con
    /// Explorer cuesta). Si solo se movió una ventana basta con mirar la pantalla completa.
    fn tick_window(&mut self, thorough: bool) {
        let Some(h) = self.hwnd.or_else(|| so::own_window(TITLE)) else { return };
        if self.hwnd.is_none() {
            so::make_tool_window(h);
            self.hwnd = Some(h);
        }
        let scale = so::dpi_scale(h);
        self.scale = scale;
        let height = (self.bar_height() as f32 * scale).round() as i32;
        if thorough || self.appbar.as_ref().is_none_or(|ab| ab.size != height) {
            self.apply_system();
            // la barra de Windows se oculta: el dock la sustituye
            if self.cfg.flag("reemplazar_barra") {
                guardian::keep_hidden();
            } else {
                guardian::restore();
            }
            let ab = self.appbar.get_or_insert_with(|| AppBar::new(h, so::ABE_TOP, height));
            ab.size = height;
            ab.sync();
            self.desktops = so::desktops();
        }
        let Some(ab) = self.appbar.as_ref() else { return };
        // en pantalla completa (vídeos, juegos) la barra se aparta
        let full = so::foreground_is_fullscreen(h);
        if full != self.hidden {
            self.hidden = full;
            so::show_window(h, !full);
        }
        if let Some(r) = ab.rect.filter(|_| !full) {
            let width = r.right - r.left;
            let side = (width - width * self.cfg.int("barra_ancho").clamp(30, 100) as i32 / 100) / 2;
            let want = RECT { left: r.left + side, top: r.top, right: r.right - side, bottom: r.top + height };
            if so::window_rect(h) != want {
                so::place_window(h, want);
            }
        }
        let shape = (self.cfg.str("efecto").to_string(), self.cfg.int("barra_ancho") < 100);
        if self.shape.as_ref() != Some(&shape) {
            let state = match shape.0.as_str() {
                "blur" => so::ACCENT_BLUR,
                "acrilico" => so::ACCENT_ACRYLIC,
                _ => so::ACCENT_NONE,
            };
            so::set_accent(h, state, 0x0100_0000);
            so::round_corners(h, shape.1);
            self.shape = Some(shape);
        }
    }

    fn tick_app(&mut self, ctx: &egui::Context) {
        // misma ventana activa que en la pasada anterior: nada que preguntar
        let h = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        let uwp_title = self.app.exe.to_lowercase().ends_with("\\applicationframehost.exe");
        if self.last_fg == Some(h) && !uwp_title {
            return;
        }
        self.last_fg = Some(h);
        let Some(fg) = so::foreground() else { return };
        if fg.exe.is_empty() {
            self.last_fg = None; // se vuelve a intentar en la próxima pasada
        }
        if Some(fg.hwnd) == self.hwnd || fg.exe.is_empty() || std::process::id() == so::window_pid(fg.hwnd) {
            return; // nuestras propias ventanas no cuentan
        }
        let exe_name = std::path::Path::new(&fg.exe).file_name().map(|s| s.to_string_lossy().to_lowercase());
        if matches!(exe_name.as_deref(), Some("explorer.exe")) && fg.title.is_empty() {
            self.app = AppInfo::default(); // escritorio
            return;
        }
        self.app.hwnd = Some(fg.hwnd);
        if fg.exe == self.app.exe {
            return;
        }
        let uwp = matches!(exe_name.as_deref(), Some("applicationframehost.exe"));
        self.app.name = if uwp { fg.title.clone() } else { so::app_name(&fg.exe) };
        self.app.icon = so::exe_icon(&fg.exe, 48).map(|(w, h, px)| {
            ctx.load_texture("app", ColorImage::from_rgba_unmultiplied([w, h], &px), TextureOptions::LINEAR)
        });
        self.app.exe = fg.exe;
    }

    fn tick_stats(&mut self) {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.cpu = self.sys.global_cpu_usage();
        let total = self.sys.total_memory().max(1) as f32;
        self.ram = (total - self.sys.available_memory() as f32) / total * 100.0;
        // datos del panel de recursos
        let s = &mut self.stats;
        s.cpu = self.cpu;
        s.history.push_back(self.cpu);
        while s.history.len() > 60 {
            s.history.pop_front();
        }
        s.mem_total = self.sys.total_memory();
        s.mem_used = s.mem_total.saturating_sub(self.sys.available_memory());
        s.mem_pct = self.ram;
        // disco y velocidad de red solo se ven en el panel de recursos: se miden con él abierto
        let monitor = self.panels.kind() == Some(Kind::Monitor);
        if !monitor {
            self.last_net_bytes = None;
            return;
        }
        if let Some(disks) = self.disks.as_mut() {
            disks.refresh(true);
            let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
            if let Some(d) = disks.iter().find(|d| d.mount_point().to_string_lossy().to_uppercase().starts_with(&sys_drive)) {
                s.disk_free = d.available_space();
                s.disk_pct = 100.0 - d.available_space() as f32 / d.total_space().max(1) as f32 * 100.0;
            }
        }
        if let Some(nets) = self.networks.as_mut() {
            nets.refresh(true);
            let (rx, tx) = nets.iter().fold((0u64, 0u64), |(a, b), (_, n)| (a + n.received(), b + n.transmitted()));
            // bytes desde la medida anterior; la primera vez con el panel abierto no hay referencia
            match self.last_net_bytes.replace(Instant::now()) {
                Some(t) => {
                    let secs = t.elapsed().as_secs_f64().max(0.1);
                    (s.down, s.up) = (rx as f64 / secs, tx as f64 / secs);
                }
                None => (s.down, s.up) = (0.0, 0.0),
            }
        }
    }

    fn tick_status(&mut self) {
        // la conexión avisa cuando cambia; la señal del Wi-Fi se repasa cada medio minuto
        if so::network_changed() || self.last_net.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
            self.last_net = Some(Instant::now());
            self.status.net = so::network();
        }
        self.status.volume = self.volume.get();
        self.status.battery = so::battery();
    }

    // ---- elementos
    fn clock_text() -> String {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{} {} {}  {:02}:{:02}", DIAS[t.wDayOfWeek as usize % 7], t.wDay, MESES[(t.wMonth as usize + 11) % 12],
                t.wHour, t.wMinute)
    }

    fn volume_glyph(&self) -> char {
        match self.status.volume {
            None | Some((_, true)) => I_MUTE,
            Some((0, _)) => '\u{E992}',
            Some((v, _)) if v < 33 => '\u{E993}',
            Some((v, _)) if v < 66 => '\u{E994}',
            _ => '\u{E995}',
        }
    }

    fn network_glyph(&self) -> char {
        match self.status.net {
            ("wifi", bars) => ['\u{E872}', '\u{E872}', '\u{E873}', '\u{E874}', I_WIFI, I_WIFI][bars.min(5) as usize],
            ("eth", _) => I_ETH,
            ("limitada", _) => I_GLOBE,
            _ => I_NO_NET,
        }
    }

    fn text_width(ui: &egui::Ui, text: &str, font: FontId) -> f32 {
        ui.painter().layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
    }

    /// Ancho que quiere cada elemento (0 = no se muestra).
    fn widths(&self, ui: &egui::Ui, level: u8, height: f32) -> Vec<(String, f32)> {
        let c = &self.cfg;
        let editing = self.panels.kind() == Some(Kind::Edit);
        let mut out = Vec::new();
        for zone in c.orden() {
            for name in zone {
                let w = match name.as_str() {
                    "boton" if c.flag("mostrar_boton") => match c.str("icono_izquierdo") {
                        "linea" => 24.0 + 30.0 + (self.desktops.0.saturating_sub(1)) as f32 * 14.0,
                        "texto" => Self::text_width(ui, "Actividades", text_font(10.0, true)) + 24.0,
                        _ => 40.0,
                    },
                    "app" if c.flag("mostrar_app") && !self.app.name.is_empty() => {
                        (10.0 + 24.0 + Self::text_width(ui, &self.app.name, text_font(10.0, true)) + 12.0).min(210.0)
                    }
                    "reloj" if c.flag("mostrar_reloj") => {
                        Self::text_width(ui, &Self::clock_text(), text_font(10.0, true)) + 20.0
                    }
                    "monitor" if c.flag("monitor") => 2.0 * 74.0 + 2.0 * 10.0 - 6.0,
                    "estado" => self.status_width(ui),
                    "buscar" if c.flag("buscar") => Search::pill_width(c, level),
                    "iconos" if c.flag("bandeja") => 30.0 * self.tray_shown().len() as f32,
                    "bandeja" if c.flag("bandeja") => Self::text_width(ui, &I_DOWN.to_string(), icon_font(9.0)) + 20.0,
                    "musica" if musica::wanted(c, &self.info) => {
                        musica::width_for(c, self.info.as_ref().unwrap(), level, height)
                    }
                    _ => 0.0,
                };
                // en modo edición se reserva un hueco para poder mover lo que ahora está vacío
                let enabled = match name.as_str() {
                    "app" => c.flag("mostrar_app"),
                    "musica" => c.flag("musica"),
                    "iconos" => c.flag("bandeja"),
                    "buscar" => c.flag("buscar"),
                    _ => false,
                };
                let w = if w == 0.0 && editing && enabled { 90.0 } else { w };
                if w > 0.0 {
                    out.push((name, w));
                }
            }
        }
        out
    }

    fn status_width(&self, ui: &egui::Ui) -> f32 {
        let mut w = 10.0 + 18.0 + 8.0 + 18.0;
        if let Some(b) = &self.status.battery {
            w += 8.0 + 26.0 + 4.0 + Self::text_width(ui, &format!("{}%", b.percent), text_font(10.0, false));
        }
        w + 10.0
    }

    /// Reparte los elementos en las tres zonas, como _place() en Python.
    fn place(&self, widths: &[(String, f32)], total: f32, hidden: &[&str]) -> (Vec<(String, f32, f32)>, bool) {
        let (gap, m) = (4.0, 4.0);
        let order = self.cfg.orden();
        let get = |n: &str| widths.iter().find(|(k, _)| k == n).map(|(_, w)| *w);
        let zones: Vec<Vec<(String, f32)>> = order.iter()
            .map(|z| z.iter().filter(|n| !hidden.contains(&n.as_str())).filter_map(|n| get(n).map(|w| (n.clone(), w))).collect())
            .collect();
        let size = |z: &[(String, f32)]| if z.is_empty() { 0.0 } else { z.iter().map(|(_, w)| w + gap).sum::<f32>() - gap };
        let mid = &zones[1];
        let mid_x = if let Some(i) = mid.iter().position(|(n, _)| n == "reloj") {
            let before = &mid[..i];
            (total - mid[i].1) / 2.0 - if before.is_empty() { 0.0 } else { size(before) + gap }
        } else {
            (total - size(mid)) / 2.0
        };
        let starts = [m, mid_x, total - m - size(&zones[2])];
        let (mut out, mut ok, mut end) = (Vec::new(), true, 0.0f32);
        for (zone, x0) in zones.iter().zip(starts) {
            let mut x = x0;
            if !zone.is_empty() && x < end {
                ok = false;
            }
            for (n, w) in zone {
                out.push((n.clone(), x, *w));
                x += w + gap;
            }
            end = end.max(x);
        }
        (out, ok && end <= total + gap)
    }

    // ---- dibujo de cada elemento
    fn draw_left(&self, p: &egui::Painter, r: Rect) {
        let t = &self.theme;
        match self.cfg.str("icono_izquierdo") {
            "linea" => {
                let mut x = r.left() + 12.0;
                for i in 0..self.desktops.0 {
                    let cur = i == self.desktops.1;
                    let w = if cur { 30.0 } else { 8.0 };
                    p.rect_filled(Rect::from_min_size(pos2(x, r.center().y - 4.0), vec2(w, 8.0)), 4.0,
                                  if cur { t.fg } else { t.a(130) });
                    x += if cur { 36.0 } else { 14.0 };
                }
            }
            "texto" => {
                p.text(r.center(), Align2::CENTER_CENTER, "Actividades", text_font(10.0, true), t.fg);
            }
            "windows" => {
                let (c, q, gap) = (r.center(), 18.0 * 0.48, 18.0 * 0.02);
                for i in 0..4 {
                    let x = if i % 2 == 1 { c.x + gap } else { c.x - q - gap };
                    let y = if i > 1 { c.y + gap } else { c.y - q - gap };
                    let col = if t.mono { t.fg } else { Color32::from_rgb(0x3a, 0xa8, 0xf0) };
                    p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(q, q)), 1.0, col);
                }
            }
            "imagen" if self.left_image.as_ref().is_some_and(|(_, t)| t.is_some()) => {
                let tex = self.left_image.as_ref().unwrap().1.as_ref().unwrap();
                let ir = Rect::from_center_size(r.center(), vec2(22.0, 22.0));
                p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            }
            "puntos" => {
                for i in 0..9 {
                    let c = r.center() + vec2((i % 3 - 1) as f32 * 6.0, (i / 3 - 1) as f32 * 6.0);
                    p.circle_filled(c, 1.8, t.fg);
                }
            }
            _ => {
                p.text(r.center(), Align2::CENTER_CENTER, '\u{E7C4}', icon_font(12.0), t.fg);
            }
        }
    }

    fn draw_app(&self, p: &egui::Painter, r: Rect) {
        let t = &self.theme;
        if let Some(icon) = &self.app.icon {
            let ir = Rect::from_min_size(pos2(r.left() + 10.0, r.center().y - 9.0), vec2(18.0, 18.0));
            p.image(icon.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    if t.mono { t.fg } else { Color32::WHITE });
        }
        let font = text_font(10.0, true);
        let max_w = r.width() - 34.0 - 8.0;
        let mut name = self.app.name.clone();
        if Self::galley_w(p, &name, &font) > max_w {
            let mut chars: Vec<char> = name.chars().collect();
            while chars.len() > 1 {
                chars.pop();
                name = format!("{}…", chars.iter().collect::<String>().trim_end());
                if Self::galley_w(p, &name, &font) <= max_w {
                    break;
                }
            }
        }
        p.text(pos2(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, name, font, t.fg);
    }

    fn galley_w(p: &egui::Painter, text: &str, font: &FontId) -> f32 {
        p.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x
    }

    fn draw_monitor(&self, p: &egui::Painter, r: Rect) {
        let t = &self.theme;
        let mut x = r.left() + 10.0;
        let h = r.height();
        for (name, v) in [("CPU", self.cpu), ("RAM", self.ram)] {
            p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, name, text_font(8.0, false), t.a(190));
            let track = Rect::from_min_size(pos2(x + 27.0, r.top() + 6.0), vec2(4.0, h - 12.0));
            p.rect_filled(track, 2.0, t.a(60));
            let fill = ((h - 12.0) * v / 100.0).max(2.0);
            let col = if v >= 85.0 { Color32::from_rgb(0xff, 0x5c, 0x5c) } else { t.fg };
            p.rect_filled(Rect::from_min_size(pos2(x + 27.0, r.bottom() - 6.0 - fill), vec2(4.0, fill)), 2.0, col);
            p.text(pos2(x + 35.0, r.center().y), Align2::LEFT_CENTER, format!("{v:.0}%"), text_font(9.0, false), t.fg);
            x += 74.0;
        }
    }

    fn draw_status(&self, p: &egui::Painter, r: Rect) {
        let t = &self.theme;
        let cy = r.center().y;
        let mut x = r.left() + 10.0;
        p.text(pos2(x + 9.0, cy), Align2::CENTER_CENTER, self.network_glyph(), icon_font(11.0), t.fg);
        x += 18.0 + 8.0;
        p.text(pos2(x + 9.0, cy), Align2::CENTER_CENTER, self.volume_glyph(), icon_font(11.0), t.fg);
        x += 18.0;
        if let Some(b) = &self.status.battery {
            x += 8.0;
            self.draw_battery(p, x, cy, b);
            x += 26.0 + 4.0;
            p.text(pos2(x, cy), Align2::LEFT_CENTER, format!("{}%", b.percent), text_font(10.0, false), t.fg);
        }
    }

    /// Como la de Windows 11: verde al cargar, amarilla en ahorro y roja cuando queda poca.
    fn draw_battery(&self, p: &egui::Painter, x: f32, cy: f32, b: &so::Battery) {
        let t = &self.theme;
        let (w, h) = (21.0, 11.0);
        let body = Rect::from_min_size(pos2(x + 0.5, cy - h / 2.0), vec2(w, h));
        let color = if t.mono { t.fg } else if b.plugged { Color32::from_rgb(0x6c, 0xcb, 0x5f) }
                    else if b.saver { Color32::from_rgb(0xfc, 0xd5, 0x3f) }
                    else if b.percent <= 20 { Color32::from_rgb(0xff, 0x5f, 0x57) } else { t.fg };
        p.rect_stroke(body, 3.5, Stroke::new(1.2, t.fg), StrokeKind::Middle);
        p.rect_filled(Rect::from_min_size(pos2(body.right() + 1.2, cy - 2.2), vec2(1.8, 4.4)), 0.9, t.fg);
        let inner = body.shrink(1.9);
        let fill = Rect::from_min_size(inner.min, vec2((inner.width() * b.percent as f32 / 100.0).max(2.0), inner.height()));
        p.rect_filled(fill, 2.0, color);
        if b.plugged {
            let pts: Vec<Pos2> = [(12.8, -6.5), (7.2, 1.0), (10.6, 1.0), (9.2, 6.5), (14.8, -1.2), (11.4, -1.2)]
                .iter().map(|(dx, dy)| pos2(x + dx, cy + dy)).collect();
            let edge = if t.fg.r() > 128 { Color32::from_rgb(0x17, 0x17, 0x1b) } else { Color32::from_rgb(0xf5, 0xf5, 0xf8) };
            p.add(egui::Shape::convex_polygon(pts, t.fg, Stroke::new(1.0, edge)));
        }
    }

    // ---- acciones
    fn clicked(&mut self, name: &str, button: egui::PointerButton, r: Rect) {
        use egui::PointerButton::*;
        match (name, button) {
            ("boton", Primary) if self.cfg.str("boton_izquierdo") == "inicio" => {
                self.close_panels();
                so::send_win_key();
            }
            ("boton", _) => self.toggle_overview(false), // clic central: Actividades
            ("app", Primary) => self.open_app_menu(r),
            ("reloj", Primary) => self.open_panel(Kind::Calendar, Some(r)),
            ("monitor", Primary) => self.open_panel(Kind::Monitor, Some(r)),
            ("estado", Primary) => self.open_panel(Kind::Quick, Some(r)),
            _ => {}
        }
    }

    // ---- paneles
    fn close_panels(&mut self) {
        self.panel = None;
        self.tray_panel = None;
        self.search.close();
        self.panels.close();
        self.overview.close();
    }

    fn toggle_overview(&mut self, apps: bool) {
        let was = self.overview.open && self.overview.want_apps == apps;
        self.close_panels();
        if !was {
            self.overview.toggle(apps);
        }
    }

    /// Bajo qué elemento se abre cada panel (si no está a la vista, bajo el estado).
    fn anchor_for(&self, kind: Kind) -> Rect {
        let get = |n: &str| self.slots.get(n).copied();
        let own = match kind {
            Kind::Calendar => get("reloj"),
            Kind::Monitor => get("monitor"),
            Kind::Music => get("musica"),
            Kind::AppMenu => get("app"),
            Kind::Edit => {
                let w = self.hwnd.map(|h| { let r = so::window_rect(h); (r.right - r.left) as f32 / self.scale }).unwrap_or(800.0);
                Some(Rect::from_min_size(pos2(w / 2.0, 0.0), vec2(1.0, 1.0)))
            }
            _ => None,
        };
        own.or_else(|| get("estado")).unwrap_or(Rect::from_min_size(pos2(800.0, 0.0), vec2(1.0, 1.0)))
    }

    fn open_panel(&mut self, kind: Kind, anchor: Option<Rect>) {
        let was = self.panels.kind() == Some(kind);
        self.close_panels();
        if !was {
            let a = anchor.unwrap_or_else(|| self.anchor_for(kind));
            self.panels.toggle(kind, a);
            if kind == Kind::Monitor {
                // referencia para medir la red: la primera medida llega medio segundo después
                if let Some(nets) = self.networks.as_mut() {
                    nets.refresh(true);
                }
                self.last_net_bytes = Some(Instant::now());
                (self.stats.down, self.stats.up) = (0.0, 0.0);
                self.last_stats = Instant::now().checked_sub(Duration::from_millis(1500));
            }
        }
    }

    fn open_app_menu(&mut self, r: Rect) {
        let Some(h) = self.app.hwnd else { return };
        let Some((key, wins)) = self.dock.groups.iter().find(|(_, w)| w.iter().any(|(x, _)| *x == h)).cloned() else { return };
        let audio = musica::app_audio(&self.dock.exe(&key).unwrap_or_default());
        self.panels.app = Some(AppTarget { key, hwnd: h, wins, audio });
        self.open_panel(Kind::AppMenu, Some(r));
    }

    fn panel_actions(&mut self, ctx: &egui::Context, acts: Vec<Action>) {
        for a in acts {
            match a {
                Action::Open(k) => self.open_panel(k, None),
                Action::Restart => return self.restart(ctx),
                Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Action::PickImage => {
                    let filter = ("Imágenes", "*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.gif;*.webp");
                    if let Some(p) = so::pick_file(self.hwnd, "Icono del botón", filter) {
                        self.cfg.set("icono_imagen", serde_json::json!(p));
                        self.cfg.set("icono_izquierdo", serde_json::json!("imagen"));
                    }
                    self.open_panel(Kind::Edit, None);
                }
                Action::AddProgram => {
                    if let Some(p) = so::pick_file(self.hwnd, "Agregar al dock", ("Programas", "*.exe")) {
                        let key = self.dock.resolve(&p);
                        if !self.cfg.pinned().unwrap_or_default().contains(&key) {
                            self.dock.toggle_pin(&mut self.cfg, &key);
                        }
                    }
                }
                Action::Changed => {
                    self.shape = None;
                    self.last_window = None;
                }
            }
        }
    }

    /// Modo edición: marca cada elemento y permite arrastrarlo a otra zona o posición.
    /// Franja de la esquina: un clic minimiza todo y muestra el escritorio (otro clic lo devuelve).
    fn desktop_corner(&mut self, ui: &mut egui::Ui, r: Rect, editing: bool) {
        let resp = ui.interact(r, ui.scope_id().with("escritorio"), Sense::click());
        let line = Rect::from_center_size(pos2(r.left() + 0.5, r.center().y), vec2(1.0, r.height() * 0.5));
        ui.painter().rect_filled(line, 0.0, self.theme.a(70));
        if resp.hovered() && !editing {
            ui.painter().rect_filled(r.shrink2(vec2(1.0, 3.0)), 3.0, self.theme.a(40));
        }
        if !editing {
            if resp.clicked() {
                self.close_panels();
                so::send_keys(&[0x5B, 0x44]); // Win+D
            }
            resp.on_hover_text("Mostrar escritorio");
        }
    }

    fn edit_overlay(&mut self, ui: &mut egui::Ui, full: Rect, placed: &[(String, usize, Rect)], live: &[String]) {
        let t = self.theme.clone();
        let a = paneles::accent(&t);
        ui.painter().rect_filled(full, 0.0, Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 45));
        let resp = ui.interact(full, ui.scope_id().with("edicion"), Sense::click_and_drag());
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.edit_drag = placed.iter().find(|(_, _, r)| r.contains(p)).map(|(n, _, _)| (n.clone(), p.x));
            }
        }
        let x = resp.interact_pointer_pos().or(resp.hover_pos()).map(|p| p.x).unwrap_or(0.0);
        let moving = self.edit_drag.clone().filter(|(_, x0)| (x - x0).abs() > 8.0);
        // destino: la barra se divide en tres tercios
        let zone = ((x * 3.0 / full.width().max(1.0)) as usize).min(2);
        let drag_name = moving.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
        let row: Vec<&(String, usize, Rect)> = placed.iter().filter(|(n, z, _)| *z == zone && *n != drag_name).collect();
        let after = row.iter().find(|(_, _, r)| r.center().x > x).map(|(n, _, r)| (n.clone(), r.left()));
        let mark = match (&after, row.last()) {
            (Some((_, l)), _) => l - 2.0,
            (None, Some((_, _, r))) => r.right() + 3.0,
            _ => [4.0, full.width() / 2.0, full.width() - 5.0][zone],
        };
        for (name, _, r) in placed {
            let mv = moving.as_ref().is_some_and(|(n, x0)| n == name && { let _ = x0; true });
            let bx = if mv { r.translate(vec2(x - moving.as_ref().unwrap().1, 0.0)) } else { *r }.shrink(0.5);
            if mv {
                ui.painter().rect(bx, 7.0, Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 150), Stroke::new(1.4, a),
                                  StrokeKind::Inside);
            } else {
                let pts = [bx.left_top(), bx.right_top(), bx.right_bottom(), bx.left_bottom(), bx.left_top()];
                ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.4, t.fg), 4.0, 3.0));
            }
            if mv || !live.contains(name) {
                ui.painter().text(bx.center(), Align2::CENTER_CENTER, paneles::element_name(name), text_font(9.0, false),
                                  if mv { paneles::on_accent(&t) } else { t.fg });
            }
        }
        if moving.is_some() {
            ui.painter().rect_filled(Rect::from_min_max(pos2(full.left() + mark - 1.5, full.top() + 2.0),
                                                        pos2(full.left() + mark + 1.5, full.bottom() - 2.0)), 0.0, t.fg);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            if let Some(p) = resp.hover_pos() {
                if let Some((n, _, _)) = placed.iter().find(|(_, _, r)| r.contains(p)) {
                    resp.clone().on_hover_text(paneles::element_name(n));
                }
            }
        }
        if resp.drag_stopped() {
            if let Some((name, _)) = moving {
                let zones = ["izquierda", "centro", "derecha"];
                let mut order: Vec<Vec<String>> = self.cfg.orden().iter()
                    .map(|z| z.iter().filter(|n| **n != name).cloned().collect()).collect();
                let names = &mut order[zone];
                let at = after.and_then(|(b, _)| names.iter().position(|n| *n == b)).unwrap_or(names.len());
                names.insert(at, name);
                let v: serde_json::Map<String, serde_json::Value> = zones.iter().zip(order)
                    .map(|(z, list)| (z.to_string(), serde_json::json!(list))).collect();
                self.cfg.set("orden", serde_json::Value::Object(v));
            }
            self.edit_drag = None;
        }
    }

    // ---- música
    fn media_audio(&self) -> Vec<windows::Win32::Media::Audio::ISimpleAudioVolume> {
        let Some(info) = &self.info else { return vec![] };
        let (_, _, exe) = self.dock.media_app(&info.app);
        musica::app_audio(&exe)
    }

    fn media_volume(&mut self, delta: f32) {
        for a in self.media_audio() {
            unsafe {
                if let Ok(v) = a.GetMasterVolume() {
                    let _ = a.SetMasterVolume((v + delta).clamp(0.0, 1.0), std::ptr::null());
                }
            }
        }
    }

    fn media_button(&mut self, b: &str) {
        match b {
            "toggle" => self.media.command(musica::Cmd::Toggle),
            "next" => self.media.command(musica::Cmd::Next),
            "previous" => self.media.command(musica::Cmd::Previous),
            "shuffle" => self.media.command(musica::Cmd::Shuffle),
            "repeat" => self.media.command(musica::Cmd::Repeat),
            "like" => self.media_like(),
            "mute" => {
                let audio = self.media_audio();
                if let Some(first) = audio.first() {
                    let now = unsafe { first.GetMute().map(|m| m.as_bool()).unwrap_or(false) };
                    self.muted = !now;
                    for a in &audio {
                        unsafe {
                            let _ = a.SetMute(self.muted, std::ptr::null());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn media_like(&mut self) {
        let Some(info) = &self.info else { return };
        let (key, wins, _) = self.dock.media_app(&info.app);
        self.panel = None;
        match wins.first() {
            Some((h, _)) => musica::spotify_like(*h),
            None => crate::ventanas::launch(&key), // sin ventana no hay a quién enviarle el atajo
        }
    }

    fn toggle_panel(&mut self, anchor: Rect) {
        if self.panel.take().is_some() {
            return;
        }
        self.close_panels();
        self.panel = Some(MusicPanel { hwnd: None, anchor, seek: None, audio: self.media_audio(), opened: Instant::now() });
    }

    fn music_panel(&mut self, ctx: &egui::Context) {
        let (Some(info), Some(bar)) = (self.info.clone(), self.hwnd) else {
            self.panel = None;
            return;
        };
        let Some(panel) = self.panel.as_mut() else { return };
        let scale = self.scale;
        let volume = panel.audio.first().and_then(|a| unsafe { a.GetMasterVolume().ok() });
        let (w, h) = (390.0, musica::panel_height(&self.cfg, volume.is_some()));
        // debajo del widget, sin salirse de la pantalla
        let br = so::window_rect(bar);
        let (sw, sh) = so::screen_size();
        let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
        let x = (br.left + ((panel.anchor.center().x * scale) as i32) - pw / 2).clamp(8, (sw - 8 - pw).max(8));
        let y = (br.bottom + (6.0 * scale) as i32).min((sh - 8 - ph).max(8));
        let want = RECT { left: x, top: y, right: x + pw, bottom: y + ph };
        // se cierra al hacer clic fuera
        if panel.opened.elapsed() > Duration::from_millis(300) && so::mouse_down() {
            let pt = so::cursor();
            let inside = |r: &RECT| pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom;
            let pill = RECT {
                left: br.left + (panel.anchor.left() * scale) as i32, top: br.top,
                right: br.left + (panel.anchor.right() * scale) as i32, bottom: br.bottom,
            };
            if !inside(&want) && !inside(&pill) {
                self.panel = None;
                return;
            }
        }
        let app_name = {
            let (key, wins, _) = self.dock.media_app(&info.app);
            self.dock.app_name(&key, &wins)
        };
        let theme = self.theme.clone();
        let cfg = &self.cfg;
        let levels = self.spectrum.levels();
        let live = self.spectrum.active();
        let cover = self.cover.tex.clone();
        let bg = theme.background(cfg, cfg.int("opacidad_paneles"));
        let mut seek = panel.seek;
        let mut actions = Vec::new();
        let builder = egui::ViewportBuilder::default()
            .with_title(MUSIC_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("musica"), builder, |ui, _| {
            ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, bg);
            actions = musica::panel_ui(ui, cfg, &theme, &info, cover.as_ref(), live.then_some(&levels[..]), &app_name,
                                       volume, &mut seek);
        });
        panel.seek = seek;
        if panel.hwnd.is_none_or(|h| !crate::ventanas::is_window(h)) {
            panel.hwnd = so::own_window(MUSIC_TITLE);
            if let Some(h) = panel.hwnd {
                so::make_tool_window(h);
                so::set_accent(h, match self.cfg.str("efecto") {
                    "blur" => so::ACCENT_BLUR,
                    "acrilico" => so::ACCENT_ACRYLIC,
                    _ => so::ACCENT_NONE,
                }, 0x0100_0000);
                so::round_corners(h, true);
            }
        }
        if let Some(h) = panel.hwnd {
            if so::window_rect(h) != want {
                so::place_window(h, want);
            }
        }
        for a in actions {
            match a {
                PanelAction::Cmd(c) => self.media.command(c),
                PanelAction::Like => self.media_like(),
                PanelAction::Volume(v) => {
                    if let Some(p) = &self.panel {
                        for a in &p.audio {
                            unsafe {
                                let _ = a.SetMasterVolume(v, std::ptr::null());
                            }
                        }
                    }
                }
                PanelAction::OpenApp => {
                    let (key, wins, _) = self.dock.media_app(&info.app);
                    self.panel = None;
                    match wins.first() {
                        Some((h, _)) => crate::ventanas::activate(*h),
                        None => crate::ventanas::launch(&key),
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    // ---- bandeja
    /// Enciende o apaga la bandeja, la tecla Windows y el icono propio según la configuración.
    fn apply_system(&mut self) {
        if self.cfg.flag("bandeja") {
            bandeja::start_tray(&mut self.tray);
        } else if self.tray.running() {
            self.tray.stop();
            self.tray_panel = None;
        }
        if self.cfg.flag("menu_inicio") {
            self.winkey.stop();
        } else {
            bandeja::start_win_key(&mut self.winkey);
        }
        bandeja::start_notify(&mut self.notify);
        crate::avisos::start(&mut self.avisos);
        bandeja::TASKBAR_REPLACED.store(self.cfg.flag("reemplazar_barra"), std::sync::atomic::Ordering::SeqCst);
    }

    /// Iconos a la vista en la barra, en el orden guardado.
    fn tray_shown(&self) -> Vec<TrayIcon> {
        self.cfg.list("bandeja_visibles").iter()
            .filter_map(|k| self.tray_icons.iter().find(|i| &i.id == k).cloned())
            .collect()
    }

    fn tray_hidden(&self) -> Vec<TrayIcon> {
        let shown = self.cfg.list("bandeja_visibles");
        self.tray_icons.iter().filter(|i| !shown.contains(&i.id)).cloned().collect()
    }

    /// Textura del icono (en blanco o negro si la barra usa un color fijo).
    fn tray_texture(&mut self, ctx: &egui::Context, icon: &TrayIcon, mono: Option<Color32>) -> Option<TextureHandle> {
        let image = icon.image.as_ref()?;
        let key = format!("{}|{:?}", icon.id, mono);
        if let Some((stamp, tex)) = self.tray_tex.get(&key) {
            if *stamp == icon.stamp {
                return Some(tex.clone());
            }
        }
        let img = match mono {
            Some(c) => crate::dock::mono_image(image, c),
            None => (**image).clone(),
        };
        let tex = ctx.load_texture(format!("bandeja {key}"), img, TextureOptions::LINEAR);
        self.tray_tex.insert(key, (icon.stamp, tex.clone()));
        Some(tex)
    }

    /// Dibuja un icono a 16 puntos (el tamaño en que lo entrega la aplicación), alineado a píxeles físicos.
    fn paint_tray_icon(p: &egui::Painter, r: Rect, tex: &TextureHandle) {
        let s = p.ctx().pixels_per_point();
        let snap = |v: f32| (v * s).round() / s;
        let ir = Rect::from_min_size(pos2(snap(r.center().x - 8.0), snap(r.center().y - 8.0)), vec2(16.0, 16.0));
        p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    }

    /// Iconos a la vista en la barra: clic, doble clic, clic derecho y arrastre.
    fn bar_tray_icons(&mut self, ui: &mut egui::Ui, r: Rect) {
        let ctx = ui.ctx().clone();
        let mono = self.theme.mono.then_some(self.theme.fg);
        let side = r.height().min(30.0);
        self.tray_slots.clear();
        for (i, icon) in self.tray_shown().into_iter().enumerate() {
            let cell = Rect::from_center_size(pos2(r.left() + i as f32 * 30.0 + 15.0, r.center().y), vec2(side, side));
            self.tray_slots.push((icon.id.clone(), cell));
            let resp = ui.interact(cell, ui.scope_id().with(("bandeja", &icon.id)), Sense::click_and_drag());
            if resp.hovered() && self.tray_drag.is_none() {
                ui.painter().rect_filled(cell, 8.0, self.theme.a(36));
            }
            if let Some(tex) = self.tray_texture(&ctx, &icon, mono) {
                if self.tray_drag.as_ref() != Some(&icon.id) {
                    Self::paint_tray_icon(ui.painter(), cell, &tex);
                }
            }
            self.tray_response(&resp, &icon);
        }
    }

    fn tray_response(&mut self, resp: &egui::Response, icon: &TrayIcon) {
        if resp.drag_started() {
            self.tray_drag = Some(icon.id.clone());
        } else if resp.double_clicked() {
            bandeja::click(icon, Click::Double);
        } else if resp.clicked() {
            bandeja::click(icon, Click::Left);
        } else if resp.secondary_clicked() {
            bandeja::click(icon, Click::Right);
        }
        if !icon.tip.is_empty() && self.tray_drag.is_none() {
            resp.clone().on_hover_text(&icon.tip);
        }
    }

    /// Soltar sobre la barra lo deja a la vista en ese sitio; soltarlo fuera lo guarda en el panel.
    fn tray_drag_tick(&mut self, ctx: &egui::Context) {
        let Some(id) = self.tray_drag.clone() else { return };
        if so::mouse_down() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        self.tray_drag = None;
        let Some(bar) = self.hwnd else { return };
        let br = so::window_rect(bar);
        let (cx, cy) = so::cursor();
        let mut shown: Vec<String> = self.cfg.list("bandeja_visibles").into_iter().filter(|k| *k != id).collect();
        if cx >= br.left && cx < br.right && cy >= br.top && cy < br.bottom {
            let x = (cx - br.left) as f32 / self.scale;
            let after = self.tray_slots.iter().find(|(k, r)| r.center().x > x && *k != id).map(|(k, _)| k.clone());
            let at = after.and_then(|a| shown.iter().position(|k| *k == a)).unwrap_or(shown.len());
            shown.insert(at, id);
        }
        self.cfg.set("bandeja_visibles", serde_json::json!(shown));
        self.tray_version = 0; // vuelve a leer la lista
        ctx.request_repaint();
    }

    fn toggle_tray_panel(&mut self, anchor: Rect) {
        if self.tray_panel.take().is_some() {
            return;
        }
        self.close_panels();
        self.tray_panel = Some(Popup { hwnd: None, anchor, opened: Instant::now() });
    }

    /// Rectángulo (píxeles físicos) de un panel de w×h puntos bajo el elemento, y el del elemento.
    fn popup_rects(&self, anchor: Rect, w: f32, h: f32) -> Option<(RECT, RECT)> {
        let br = so::window_rect(self.hwnd?);
        let scale = self.scale;
        let (sw, sh) = so::screen_size();
        let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
        let x = (br.left + ((anchor.center().x * scale) as i32) - pw / 2).clamp(8, (sw - 8 - pw).max(8));
        let y = (br.bottom + (6.0 * scale) as i32).min((sh - 8 - ph).max(8));
        let pill = RECT {
            left: br.left + (anchor.left() * scale) as i32, top: br.top,
            right: br.left + (anchor.right() * scale) as i32, bottom: br.bottom,
        };
        Some((RECT { left: x, top: y, right: x + pw, bottom: y + ph }, pill))
    }

    /// Clic fuera del panel y de su elemento.
    fn clicked_outside(opened: Instant, rects: &[RECT]) -> bool {
        if opened.elapsed() < Duration::from_millis(300) || !so::mouse_down() {
            return false;
        }
        let pt = so::cursor();
        !rects.iter().any(|r| pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom)
    }

    /// Busca la ventana del panel la primera vez y le da el efecto de la barra; después la coloca.
    fn place_popup(&self, hwnd: &mut Option<HWND>, title: &str, want: RECT) {
        if hwnd.is_none_or(|h| !crate::ventanas::is_window(h)) {
            *hwnd = so::own_window(title);
            if let Some(h) = *hwnd {
                so::make_tool_window(h);
                so::set_accent(h, match self.cfg.str("efecto") {
                    "blur" => so::ACCENT_BLUR,
                    "acrilico" => so::ACCENT_ACRYLIC,
                    _ => so::ACCENT_NONE,
                }, 0x0100_0000);
                so::round_corners(h, true);
            }
        }
        if let Some(h) = *hwnd {
            if so::window_rect(h) != want {
                so::place_window(h, want);
            }
        }
    }

    /// Panel con los iconos que no están a la vista en la barra.
    fn tray_panel_ui(&mut self, ctx: &egui::Context) {
        let Some(panel) = &self.tray_panel else { return };
        let (anchor, opened) = (panel.anchor, panel.opened);
        let hidden = self.tray_hidden();
        let (cols, cell, gap, m) = (6usize, 40.0f32, 2.0f32, 8.0f32);
        let rows = hidden.len().div_ceil(cols);
        let w = 2.0 * m + cols as f32 * cell + (cols - 1) as f32 * gap;
        let h = 2.0 * m + rows as f32 * (cell + gap) + if rows > 0 { 4.0 } else { 0.0 } + 18.0;
        let Some((want, pill)) = self.popup_rects(anchor, w, h) else { return };
        if self.tray_drag.is_none() && Self::clicked_outside(opened, &[want, pill]) {
            self.tray_panel = None;
            return;
        }
        let textures: Vec<(TrayIcon, Option<TextureHandle>)> =
            hidden.into_iter().map(|i| { let t = self.tray_texture(ctx, &i, None); (i, t) }).collect();
        let theme = self.theme.clone();
        let mut theme_panel = theme.clone();
        theme_panel.ink("original");
        let bg = theme.background(&self.cfg, self.cfg.int("opacidad_paneles"));
        let dragging = self.tray_drag.clone();
        let mut responses = Vec::new();
        let builder = egui::ViewportBuilder::default()
            .with_title(TRAY_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("bandeja"), builder, |ui, _| {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, bg);
            for (n, (icon, tex)) in textures.iter().enumerate() {
                let (row, col) = (n / cols, n % cols);
                let r = Rect::from_min_size(
                    pos2(full.left() + m + col as f32 * (cell + gap), full.top() + m + row as f32 * (cell + gap)),
                    vec2(cell, cell));
                let resp = ui.interact(r, ui.scope_id().with(("oculto", &icon.id)), Sense::click_and_drag());
                if resp.hovered() && dragging.is_none() {
                    ui.painter().rect_filled(r, 8.0, theme_panel.a(36));
                }
                if let Some(tex) = tex {
                    if dragging.as_ref() != Some(&icon.id) {
                        Self::paint_tray_icon(ui.painter(), r, tex);
                    }
                }
                responses.push((resp, icon.clone()));
            }
            ui.painter().text(pos2(full.left() + m + 4.0, full.bottom() - m - 9.0), Align2::LEFT_CENTER,
                              "Arrastra un icono a la barra para verlo siempre", text_font(9.0, false),
                              theme_panel.fg.gamma_multiply(0.6));
        });
        for (resp, icon) in responses {
            self.tray_response(&resp, &icon);
            if resp.clicked() || resp.secondary_clicked() {
                self.tray_panel = None; // como en Windows: el menú de la app queda solo
            }
        }
        if let Some(p) = self.tray_panel.as_mut() {
            let mut hwnd = p.hwnd;
            let _ = p;
            self.place_popup(&mut hwnd, TRAY_TITLE, want);
            if let Some(p) = self.tray_panel.as_mut() {
                p.hwnd = hwnd;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(200));
    }

    fn restart(&mut self, ctx: &egui::Context) {
        self.shutdown();
        if let Ok(exe) = std::env::current_exe() {
            crate::release_mutex();
            let _ = std::process::Command::new(exe).spawn();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn shutdown(&mut self) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.panel = None;
        self.tray_panel = None;
        self.panels.close();
        self.overview.close();
        self.search.shutdown();
        self.spectrum.set_active(false);
        self.winkey.stop();
        self.tray.stop();
        self.notify.stop(); // después de cerrar nuestra bandeja
        self.avisos.stop();
        self.dock.shutdown();
        if let Some(ab) = self.appbar.as_mut() {
            ab.remove();
        }
        if let Some(h) = self.hwnd {
            so::show_window(h, false);
        }
        crate::guardian::restore();
    }
}

impl eframe::App for Bar {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.quitting {
            return;
        }
        let due = |t: &Option<Instant>, ms: u64| t.is_none_or(|t| t.elapsed() >= Duration::from_millis(ms));
        // los avisos de Windows adelantan las comprobaciones: sin ellos basta con mirar de vez en cuando
        let changed = crate::avisos::take_changed();
        if changed {
            self.dock.windows_changed();
        }
        let moved = crate::avisos::take_moved();
        let periodic = due(&self.last_window, 500);
        if periodic {
            self.last_window = Some(Instant::now());
            if self.cfg.reload_if_changed() {
                self.shape = None;
            }
            if self.theme.sync() {
                self.shape = None;
            }
        }
        if periodic || changed || moved {
            self.tick_window(periodic || changed);
        }
        if due(&self.last_stats, 2000) {
            self.last_stats = Some(Instant::now());
            self.tick_stats();
            self.tick_status();
        }
        if self.started.elapsed() > Duration::from_millis(300) {
            self.tick_app(ctx);
        }
        if bandeja::win_pressed() {
            if self.overview.open {
                self.overview.close();
            } else {
                self.toggle_overview(false);
            }
        }
        for a in bandeja::notify_actions() {
            match a {
                NotifyAction::Settings => self.open_panel(Kind::Settings, None),
                NotifyAction::Edit => self.open_panel(Kind::Edit, None),
                NotifyAction::DockApps => self.open_panel(Kind::DockApps, None),
                NotifyAction::ToggleTaskbar => {
                    let v = !self.cfg.flag("reemplazar_barra");
                    self.cfg.set("reemplazar_barra", serde_json::json!(v));
                    self.last_window = None;
                }
                NotifyAction::Restart => return self.restart(ctx),
                NotifyAction::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }
        // en reposo solo cambian los datos (cada 2 s) y el reloj (cada minuto); lo demás llega por avisos
        let stats_in = self.last_stats.map_or(0, |t| 2000u64.saturating_sub(t.elapsed().as_millis() as u64));
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let minute_in = (60 - t.wSecond as u64) * 1000 - t.wMilliseconds as u64 + 20;
        ctx.request_repaint_after(Duration::from_millis(stats_in.min(minute_in).max(50)));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (version, icons) = bandeja::icons();
        if version != self.tray_version && self.tray_drag.is_none() {
            // durante un arrastre se espera a soltar
            self.tray_version = version;
            self.tray_icons = icons;
        }
        let mode = self.cfg.str("color_barra").to_string();
        self.theme.ink(&mode);
        // icono propio del botón izquierdo
        if self.cfg.str("icono_izquierdo") == "imagen" {
            let path = self.cfg.str("icono_imagen").to_string();
            if self.left_image.as_ref().is_none_or(|(p, _)| *p != path) {
                let tex = musica::decode_file(&path, 64).map(|(w, h, px)| {
                    ui.ctx().load_texture("icono izquierdo", ColorImage::from_rgba_unmultiplied([w, h], &px), TextureOptions::LINEAR)
                });
                self.left_image = Some((path, tex));
            }
        }
        let whole = ui.max_rect();
        let ctx = ui.ctx().clone();
        let bg = self.theme.background(&self.cfg, self.cfg.int("opacidad_barra"));
        ui.painter().rect_filled(whole, CornerRadius::ZERO, bg);
        // "mostrar escritorio": una franja en la esquina derecha, como en la barra de tareas de Windows
        let corner = if self.cfg.flag("boton_escritorio") { CORNER } else { 0.0 };
        let full = Rect::from_min_max(whole.min, pos2(whole.right() - corner, whole.bottom()));

        // si no caben: primero la música con menos botones y después se ocultan los menos importantes
        let (y, h) = (full.top() + 2.0, full.height() - 4.0);
        self.info = self.media.info();
        self.cover.update(&ctx, &self.info);
        let tiers: [(u8, &[&str]); 7] = [(2, &[]), (1, &[]), (0, &[]), (0, &["monitor"]), (0, &["monitor", "musica"]),
                                         (0, &["monitor", "musica", "app"]), (0, &["monitor", "musica", "app", "iconos"])];
        let mut placed = Vec::new();
        for (level, hidden) in tiers {
            let widths = self.widths(ui, level, h);
            let (p, ok) = self.place(&widths, full.width(), hidden);
            placed = p;
            self.music_level = level;
            if ok {
                break;
            }
        }
        // el fondo va primero: en egui, lo último que se registra recibe el clic
        let empty = ui.interact(full, ui.scope_id().with("fondo"), Sense::click());
        let mut menu_wanted = empty.secondary_clicked();
        let mut menu_on_music = false;
        let mut action = None;
        let editing = self.panels.kind() == Some(Kind::Edit);
        let order = self.cfg.orden();
        let zone_of = |n: &str| order.iter().position(|z| z.iter().any(|k| k == n)).unwrap_or(0);
        let mut placed_rects: Vec<(String, usize, Rect)> = Vec::new();
        self.slots.clear();
        for (name, x, w) in &placed {
            let r = Rect::from_min_size(pos2(full.left() + x, y), vec2(*w, h));
            self.slots.insert(name.clone(), r);
            placed_rects.push((name.clone(), zone_of(name), r));
            // en el modo edición los elementos no responden: los clics son para arrastrarlos
            let resp = ui.interact(r, ui.scope_id().with(name), if editing { Sense::hover() } else { Sense::click() });
            if resp.hovered() && !editing {
                if name != "iconos" && !(name == "buscar" && !Search::icon_only(&self.cfg, self.music_level)) {
                    ui.painter().rect_filled(r, 8.0, self.theme.a(36));
                }
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    match name.as_str() {
                        "estado" => {
                            self.volume.change(if scroll > 0.0 { 0.04 } else { -0.04 });
                            self.status.volume = self.volume.get();
                        }
                        "boton" => so::send_keys(&[0x11, 0x5B, if scroll > 0.0 { 0x25 } else { 0x27 }]),
                        "musica" => self.media_volume(if scroll > 0.0 { 0.04 } else { -0.04 }),
                        _ => {}
                    }
                }
            }
            if name == "musica" {
                if let Some(info) = self.info.clone() {
                    if resp.clicked() {
                        let at = resp.interact_pointer_pos().unwrap_or(r.center());
                        match musica::button_at(&self.cfg, &info, self.music_level, r, at) {
                            Some(b) => self.media_button(b),
                            None => self.toggle_panel(r),
                        }
                    } else if resp.middle_clicked() {
                        self.media.command(musica::Cmd::Toggle);
                    }
                    let levels = self.spectrum.levels();
                    musica::draw_pill(&ui.painter_at(r), r, &self.cfg, &self.theme, &info, self.music_level,
                                      self.cover.tex.as_ref(), self.spectrum.active().then_some(&levels[..]),
                                      if resp.hovered() { resp.hover_pos() } else { None }, self.muted);
                }
            }
            if name == "bandeja" && resp.clicked() {
                self.toggle_tray_panel(r);
            }
            if name == "buscar" && resp.clicked() {
                let was = self.search.open;
                self.close_panels();
                if !was {
                    self.search.toggle(&self.cfg, r);
                }
            }
            if name == "buscar" {
                resp.clone().on_hover_text("Buscar archivos y carpetas");
            }
            if name == "iconos" {
                self.bar_tray_icons(ui, r);
            }
            for button in [egui::PointerButton::Primary, egui::PointerButton::Middle] {
                if resp.clicked_by(button) && !["musica", "bandeja", "iconos", "buscar"].contains(&name.as_str()) {
                    action = Some((name.clone(), button, r));
                }
            }
            if resp.secondary_clicked() {
                menu_wanted = true;
                menu_on_music = name == "musica";
            }
            let p = ui.painter_at(r);
            match name.as_str() {
                "boton" => self.draw_left(&p, r),
                "app" => self.draw_app(&p, r),
                "reloj" => {
                    p.text(r.center(), Align2::CENTER_CENTER, Self::clock_text(), text_font(10.0, true), self.theme.fg);
                }
                "monitor" => self.draw_monitor(&p, r),
                "estado" => self.draw_status(&p, r),
                "buscar" => self.search.draw_pill(&p, r, &self.theme, &self.cfg, self.music_level, resp.hovered()),
                "bandeja" => {
                    p.text(r.center(), Align2::CENTER_CENTER, I_DOWN, icon_font(9.0), self.theme.fg);
                }
                _ => {}
            }
        }
        if corner > 0.0 {
            self.desktop_corner(ui, Rect::from_min_max(pos2(full.right(), whole.top()), whole.max), editing);
        }
        if editing {
            // lo que ahora mismo tiene contenido (lo demás es un hueco reservado)
            let live: Vec<String> = self.widths(ui, self.music_level, h).into_iter().map(|(n, _)| n).filter(|n| {
                match n.as_str() {
                    "app" => !self.app.name.is_empty(),
                    "musica" => musica::wanted(&self.cfg, &self.info),
                    "iconos" => !self.tray_shown().is_empty(),
                    _ => true,
                }
            }).collect();
            self.edit_overlay(ui, full, &placed_rects, &live);
            action = None;
            menu_wanted = false;
        } else {
            self.edit_drag = None;
        }
        // el análisis de sonido solo trabaja cuando hay algo que dibujar
        let playing = self.info.as_ref().is_some_and(|i| i.playing);
        let show_wave = playing && musica::wanted(&self.cfg, &self.info) && self.cfg.flag("musica_visualizador")
            && (self.cfg.flag("musica_progreso") || self.panel.is_some()) && !self.hidden;
        if show_wave != self.spectrum.active() {
            self.spectrum.set_active(show_wave);
        }
        if show_wave {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        self.music_panel(&ctx);
        self.tray_panel_ui(&ctx);
        if self.search.open {
            let theme = self.theme.clone();
            match self.popup_rects(self.search.anchor.unwrap_or(Rect::NOTHING), buscar::WIDTH, buscar::HEIGHT) {
                Some((want, pill)) => self.search.show(&ctx, &mut self.cfg, &theme, want, pill),
                None => self.search.close(),
            }
        }
        self.tray_drag_tick(&ctx);
        // paneles y Actividades
        if let Some(bar) = self.hwnd {
            let geo = Geo { bar: so::window_rect(bar), scale: self.scale };
            if self.panels.is_open() {
                let theme = self.theme.clone();
                let mut env = Env { cfg: &mut self.cfg, theme: &theme, dock: &mut self.dock, volume: &mut self.volume,
                                    stats: &self.stats, geo };
                let acts = self.panels.show(&ctx, &mut env);
                self.panel_actions(&ctx, acts);
            }
            if self.overview.open {
                let mut t = self.theme.clone();
                t.ink("original");
                let bg = t.background(&self.cfg, self.cfg.int("opacidad_paneles"));
                self.overview.show(&ctx, &self.theme, &mut self.dock, geo.bar, self.scale, bg);
            }
        }
        let base = self.theme.clone();
        let bar_h = self.bar_height() as f32;
        self.dock.show(&ctx, &mut self.cfg, &base, self.scale, bar_h, self.hidden, self.app.hwnd);
        for req in std::mem::take(&mut self.dock.requests) {
            match req {
                DockRequest::Apps if self.cfg.flag("menu_inicio") => {
                    self.close_panels();
                    so::send_win_key();
                }
                DockRequest::Apps => self.toggle_overview(true),
                DockRequest::DockApps => self.open_panel(Kind::DockApps, None),
                DockRequest::Settings => self.open_panel(Kind::Settings, None),
            }
        }
        if let Some((name, button, r)) = action {
            self.clicked(&name, button, r);
        }
        if menu_wanted {
            // clic derecho: opciones de música sobre el reproductor; si no, la configuración
            self.open_panel(if menu_on_music { Kind::Music } else { Kind::Settings }, None);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}
