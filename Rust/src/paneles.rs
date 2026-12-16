//! Paneles de la barra (como piezas.py y barra_superior.py): calendario, recursos, ajustes rápidos,
//! configuración, opciones de música, modo edición, aplicaciones del dock y menú de la app activa.
//!
//! Solo hay uno abierto a la vez. Cada panel es una ventana translúcida que recibe el teclado y se
//! cierra con Esc, al hacer clic fuera o cuando otra ventana pasa a primer plano.

use crate::barra::{Theme, icon_font, text_font};
use crate::config::Config;
use crate::dock::Dock;
use crate::sistema::{self as so, Volume};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, pos2, vec2,
};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Media::Audio::ISimpleAudioVolume;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, IsZoomed, SetWindowLongPtrW, WS_EX_NOACTIVATE,
};

pub const TITLE: &str = "BarraSuperiorUbuntu panel";

// glifos de Segoe Fluent Icons (los mismos que en piezas.py)
pub const I_VOL: char = '\u{E767}';
pub const I_SUN: char = '\u{E706}';
pub const I_POWER: char = '\u{E7E8}';
pub const I_GEAR: char = '\u{E713}';
pub const I_LOCK: char = '\u{E72E}';
pub const I_SLEEP: char = '\u{E708}';
pub const I_RESTART: char = '\u{E777}';
pub const I_CAMERA: char = '\u{E722}';
pub const I_CHECK: char = '\u{E73E}';
pub const I_CLOSE: char = '\u{E8BB}';
pub const I_LEFT: char = '\u{E76B}';
pub const I_RIGHT: char = '\u{E76C}';

const DIAS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
const DIAS_LARGOS: [&str; 7] = ["Domingo", "Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado"];
const MESES: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre",
                           "octubre", "noviembre", "diciembre"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Calendar,
    Monitor,
    Quick,
    Settings,
    Music,
    Edit,
    DockApps,
    AppMenu,
}

impl Kind {
    fn width(self) -> f32 {
        match self {
            Kind::Calendar => 290.0,
            Kind::Monitor => 320.0,
            Kind::Quick => 360.0,
            Kind::Settings | Kind::Music | Kind::Edit => 480.0,
            Kind::DockApps => 380.0,
            Kind::AppMenu => 310.0,
        }
    }
}

/// Lo que un panel pide a la barra.
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Open(Kind),
    Restart,
    Quit,
    PickImage,
    AddProgram,
    Changed, // cambió algo de la configuración que la barra debe aplicar ya
}

/// Datos de la barra para el panel de recursos.
#[derive(Default)]
pub struct Stats {
    pub history: VecDeque<f32>,
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub mem_pct: f32,
    pub disk_free: u64,
    pub disk_pct: f32,
    pub down: f64,
    pub up: f64,
}

/// Geometría de la barra, para colocar los paneles bajo su elemento.
#[derive(Clone, Copy)]
pub struct Geo {
    pub bar: RECT,
    pub scale: f32,
}

/// Rectángulo (píxeles físicos) de un panel de w×h puntos bajo el elemento, y el del elemento.
pub fn place(geo: Geo, anchor: Rect, w: f32, h: f32) -> (RECT, RECT) {
    let (br, scale) = (geo.bar, geo.scale);
    let (sw, sh) = so::screen_size();
    let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
    let x = (br.left + ((anchor.center().x * scale) as i32) - pw / 2).clamp(8, (sw - 8 - pw).max(8));
    let y = (br.bottom + (6.0 * scale) as i32).min((sh - 8 - ph).max(8));
    let pill = RECT {
        left: br.left + (anchor.left() * scale) as i32, top: br.top,
        right: br.left + (anchor.right() * scale) as i32, bottom: br.bottom,
    };
    (RECT { left: x, top: y, right: x + pw, bottom: y + ph }, pill)
}

pub fn accent(t: &Theme) -> Color32 {
    Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2])
}

/// Color del texto sobre el color de acento.
pub fn on_accent(t: &Theme) -> Color32 {
    let [r, g, b] = t.accent;
    if 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 > 160.0 { Color32::BLACK } else { Color32::WHITE }
}

// ---------------------------------------------------------------- piezas
pub fn text(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) -> Response {
    ui.label(RichText::new(s).font(text_font(size, false)).color(color))
}

pub fn title(ui: &mut egui::Ui, t: &Theme, s: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(s).font(text_font(11.0, true)).color(t.fg));
}

/// Botón ancho de una fila (como los de los paneles de Python).
pub fn row_button(ui: &mut egui::Ui, t: &Theme, s: &str, w: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    ui.painter().rect_filled(r, 10.0, t.a(if resp.hovered() { 34 } else { 18 }));
    ui.painter().text(r.center(), Align2::CENTER_CENTER, s, text_font(9.5, false), t.fg);
    resp
}

/// Botón con un glifo.
pub fn glyph_button(ui: &mut egui::Ui, t: &Theme, g: char, tip: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 10.0, t.a(30));
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, g, icon_font(11.0), t.fg);
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// Segmento de una fila de opciones.
pub fn segment(ui: &mut egui::Ui, t: &Theme, s: &str, on: bool, w: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
    let fill = if on { accent(t) } else if resp.hovered() { t.a(32) } else { t.a(16) };
    ui.painter().rect_filled(r, 9.0, fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, s, text_font(9.0, false), if on { on_accent(t) } else { t.fg });
    resp
}

/// Deslizador: true si cambió el valor.
pub fn slider(ui: &mut egui::Ui, t: &Theme, v: &mut f32, lo: f32, hi: f32, w: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click_and_drag());
    let k = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let track = Rect::from_min_max(pos2(r.left() + 8.0, r.center().y - 2.0), pos2(r.right() - 8.0, r.center().y + 2.0));
    ui.painter().rect_filled(track, 2.0, t.a(50));
    let x = track.left() + track.width() * k;
    ui.painter().rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 2.0, accent(t));
    ui.painter().circle(pos2(x, r.center().y), if resp.hovered() || resp.dragged() { 8.0 } else { 7.0 },
                        Color32::WHITE, Stroke::new(2.0, accent(t)));
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let nv = lo + ((p.x - track.left()) / track.width()).clamp(0.0, 1.0) * (hi - lo);
            if (nv - *v).abs() > f32::EPSILON {
                *v = nv;
                return true;
            }
        }
    }
    false
}

/// Barra de progreso fina.
fn meter(ui: &mut egui::Ui, t: &Theme, pct: f32, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, t.a(50));
    let fill = Rect::from_min_size(r.min, vec2(r.width() * (pct / 100.0).clamp(0.0, 1.0), r.height()));
    ui.painter().rect_filled(fill, 2.0, accent(t));
}

/// Historial de CPU del último par de minutos.
fn sparkline(ui: &mut egui::Ui, t: &Theme, data: &VecDeque<f32>, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    if data.len() < 2 {
        return;
    }
    let n = 60.0;
    let pts: Vec<Pos2> = data.iter().enumerate().map(|(i, v)| {
        pos2(r.right() - (data.len() - 1 - i) as f32 * r.width() / (n - 1.0), r.bottom() - 2.0 - v / 100.0 * (r.height() - 4.0))
    }).collect();
    let a = accent(t);
    // relleno: una franja por tramo (polígonos convexos)
    for pair in pts.windows(2) {
        let poly = vec![pair[0], pair[1], pos2(pair[1].x, r.bottom()), pos2(pair[0].x, r.bottom())];
        ui.painter().add(egui::Shape::convex_polygon(poly, Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 60),
                                                     Stroke::NONE));
    }
    ui.painter().add(egui::Shape::line(pts, Stroke::new(1.6, a)));
}

/// Fila de opciones: nombre a la izquierda (150 px) y segmentos que se reparten el resto.
fn choice_row(ui: &mut egui::Ui, t: &Theme, name: &str, opts: &[(&str, bool)], w: f32) -> Option<usize> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 30.0), Sense::hover());
        ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, name, text_font(9.5, false), t.a(160));
        let each = (w - 154.0 - 4.0 * (opts.len() as f32 - 1.0)) / opts.len() as f32;
        for (i, (s, on)) in opts.iter().enumerate() {
            if segment(ui, t, s, *on, each).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

fn range_row(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, name: &str, key: &str, lo: i64, hi: i64, w: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 24.0), Sense::hover());
        ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, name, text_font(9.5, false), t.a(160));
        let mut v = cfg.int(key) as f32;
        if slider(ui, t, &mut v, lo as f32, hi as f32, w - 158.0) {
            let nv = v.round() as i64;
            if nv != cfg.int(key) {
                cfg.set(key, json!(nv));
                changed = true;
            }
        }
    });
    changed
}

/// Una opción entre varias (valor de una clave).
fn choice(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, name: &str, key: &str, opts: &[(Value, &str)], w: f32) -> bool {
    let cur = cfg.get(key);
    let shown: Vec<(&str, bool)> = opts.iter().map(|(v, s)| (*s, *v == cur)).collect();
    if let Some(i) = choice_row(ui, t, name, &shown, w) {
        cfg.set(key, opts[i].0.clone());
        return true;
    }
    false
}

/// Varios interruptores independientes en una fila.
fn toggles(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, name: &str, keys: &[(&str, &str)], w: f32) -> bool {
    let shown: Vec<(&str, bool)> = keys.iter().map(|(k, s)| (*s, cfg.flag(k))).collect();
    if let Some(i) = choice_row(ui, t, name, &shown, w) {
        let k = keys[i].0;
        cfg.set(k, json!(!cfg.flag(k)));
        return true;
    }
    false
}

fn separator(ui: &mut egui::Ui, t: &Theme) {
    ui.add_space(2.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, t.a(40));
    ui.add_space(2.0);
}

/// Fila de menú con marca opcional.
fn menu_row(ui: &mut egui::Ui, t: &Theme, s: &str, checked: bool, w: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 8.0, t.a(30));
    }
    let shown = crate::musica::elide(ui.painter(), s, &text_font(9.5, false), w - 50.0);
    ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, shown, text_font(9.5, false), t.fg);
    if checked {
        ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, I_CHECK, icon_font(9.0), t.fg);
    }
    resp
}

// ---------------------------------------------------------------- calendario
fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// Día de la semana, 0 = domingo (Sakamoto).
fn weekday(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    ((y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32).rem_euclid(7)) as u32
}

// ---------------------------------------------------------------- servicios en segundo plano
type Radios = Arc<Mutex<Option<HashMap<&'static str, bool>>>>;

/// Wi-Fi y Bluetooth (WinRT). set: radio que se enciende o se apaga.
fn radios(out: Radios, set: Option<(&'static str, bool)>) {
    crate::spawn("paneles", move || {
        use windows::Devices::Radios::{Radio, RadioKind, RadioState};
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let read = || -> windows::core::Result<HashMap<&'static str, bool>> {
            if set.is_some() {
                let _ = Radio::RequestAccessAsync()?.join();
            }
            let mut found = HashMap::new();
            for r in Radio::GetRadiosAsync()?.join()? {
                let k = match r.Kind()? {
                    RadioKind::WiFi => "wifi",
                    RadioKind::Bluetooth => "bluetooth",
                    _ => continue,
                };
                if let Some((kind, on)) = set {
                    if kind == k {
                        let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join();
                    }
                }
                found.insert(k, r.State()? == RadioState::On);
            }
            Ok(found)
        };
        *out.lock().unwrap() = Some(read().unwrap_or_default());
        crate::bandeja::wake();
    });
}

/// Los 5 programas que más consumen, cada 2 s mientras el panel de recursos está abierto.
fn top_processes(out: Arc<Mutex<Vec<(String, f32, u64)>>>, running: Arc<AtomicBool>) {
    crate::spawn("paneles", move || {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
        let Ok(mut sys) = System::new() else { return };
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        let mut first = true;
        while running.load(SeqCst) {
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
            let mut agg: HashMap<String, (f32, u64)> = HashMap::new();
            for p in sys.processes().values() {
                let e = agg.entry(p.name().to_string_lossy().to_string()).or_default();
                e.0 += if first { 0.0 } else { p.cpu_usage() / cores };
                e.1 += p.memory();
            }
            first = false;
            let mut rows: Vec<(String, f32, u64)> = agg.into_iter().map(|(n, (c, m))| (n, c, m)).collect();
            rows.sort_by(|a, b| (b.1.round() as i64, b.2).cmp(&(a.1.round() as i64, a.2)));
            rows.truncate(5);
            *out.lock().unwrap() = rows;
            crate::bandeja::wake();
            for _ in 0..20 {
                if !running.load(SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

fn fmt_rate(b: f64) -> String {
    if b >= 1048576.0 {
        format!("{:.1} MB/s", b / 1048576.0)
    } else {
        format!("{:.0} KB/s", b / 1024.0)
    }
}

// ---------------------------------------------------------------- estado
struct Open {
    kind: Kind,
    anchor: Rect,
    hwnd: Option<HWND>,
    opened: Instant,
    was_fg: bool,
    height: f32,
}

/// Aplicación del menú de la app activa.
pub struct AppTarget {
    pub key: String,
    pub hwnd: HWND,
    pub wins: Vec<(HWND, String)>,
    pub audio: Vec<ISimpleAudioVolume>,
}

pub struct Panels {
    open: Option<Open>,
    month: (i32, u32),
    armed: Option<(usize, Instant)>,
    radios: Radios,
    bright: Arc<Mutex<Option<Option<u32>>>>,
    filter: String,
    focus_filter: bool,
    procs: Arc<Mutex<Vec<(String, f32, u64)>>>,
    procs_running: Arc<AtomicBool>,
    pub app: Option<AppTarget>,
}

pub struct Env<'a> {
    pub cfg: &'a mut Config,
    pub theme: &'a Theme,
    pub dock: &'a mut Dock,
    pub volume: &'a mut Volume,
    pub stats: &'a Stats,
    pub geo: Geo,
}

impl Panels {
    pub fn new() -> Self {
        Panels {
            open: None,
            month: (2000, 1),
            armed: None,
            radios: Arc::new(Mutex::new(None)),
            bright: Arc::new(Mutex::new(None)),
            filter: String::new(),
            focus_filter: false,
            procs: Arc::new(Mutex::new(Vec::new())),
            procs_running: Arc::new(AtomicBool::new(false)),
            app: None,
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        self.open.as_ref().map(|o| o.kind)
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn close(&mut self) {
        self.open = None;
        self.armed = None;
        self.procs_running.store(false, SeqCst);
    }

    /// Abre un panel bajo el elemento; si ya estaba abierto ese mismo, lo cierra.
    pub fn toggle(&mut self, kind: Kind, anchor: Rect) {
        if self.kind() == Some(kind) {
            self.close();
            return;
        }
        self.close();
        match kind {
            Kind::Calendar => {
                let (y, m, ..) = so::now();
                self.month = (y, m);
            }
            Kind::Quick => {
                radios(self.radios.clone(), None);
                let b = self.bright.clone();
                *b.lock().unwrap() = None;
                crate::spawn("paneles", move || {
                    *b.lock().unwrap() = Some(crate::com::brightness());
                    crate::bandeja::wake();
                });
            }
            Kind::Monitor => {
                self.procs_running.store(true, SeqCst);
                top_processes(self.procs.clone(), self.procs_running.clone());
            }
            Kind::DockApps => {
                self.filter.clear();
                self.focus_filter = true;
            }
            _ => {}
        }
        let height = match kind {
            Kind::DockApps => 560.0,
            Kind::Calendar => 420.0,
            Kind::Quick => 380.0,
            Kind::Monitor => 420.0,
            _ => 400.0,
        };
        self.open = Some(Open { kind, anchor, hwnd: None, opened: Instant::now(), was_fg: false, height });
    }

    /// Dibuja el panel abierto. Devuelve lo que la barra debe hacer.
    pub fn show(&mut self, ctx: &egui::Context, env: &mut Env) -> Vec<Action> {
        let mut acts = Vec::new();
        let Some(open) = self.open.as_ref() else { return acts };
        let (kind, anchor, height, hwnd, was_fg, opened) = (open.kind, open.anchor, open.height, open.hwnd, open.was_fg, open.opened);
        let w = kind.width();
        let (want, pill) = place(env.geo, anchor, w, height);
        // se cierra al perder el foco o con un clic fuera
        if let Some(h) = hwnd {
            let fg = unsafe { GetForegroundWindow() };
            if fg == h {
                self.open.as_mut().unwrap().was_fg = true;
            } else if was_fg && !fg.is_invalid() && !(kind == Kind::Edit && so::window_pid(fg) == std::process::id()) {
                self.close();
                return acts;
            }
        }
        if opened.elapsed() > Duration::from_millis(300) && so::mouse_down() {
            let (x, y) = so::cursor();
            let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
            // en el modo edición la barra es parte del panel: ahí se arrastran los elementos
            if !inside(&want) && !inside(&pill) && !(kind == Kind::Edit && inside(&env.geo.bar)) {
                self.close();
                return acts;
            }
        }
        if self.armed.is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3)) {
            self.armed = None;
        }
        let mut t = env.theme.clone();
        t.ink("original");
        let bg = env.theme.background(env.cfg, env.cfg.int("opacidad_paneles"));
        let margin = if kind == Kind::AppMenu { 8.0 } else { 14.0 };
        let inner_w = w - 2.0 * margin;
        let mut measured = height;
        let mut close = false;
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("panel"), builder, |ui, _| {
            ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, bg);
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                close = true;
            }
            let resp = egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing = if kind == Kind::AppMenu { vec2(4.0, 1.0) } else { vec2(8.0, 8.0) };
                match kind {
                    Kind::Calendar => self.calendar(ui, &t, inner_w, &mut close),
                    Kind::Monitor => self.monitor(ui, &t, env.stats, inner_w, &mut close),
                    Kind::Quick => self.quick(ui, &t, env, inner_w, &mut acts, &mut close),
                    Kind::Settings => settings(ui, &t, env.cfg, inner_w, &mut acts, &mut close),
                    Kind::Music => music(ui, &t, env.cfg, inner_w, &mut acts),
                    Kind::Edit => edit(ui, &t, env.cfg, inner_w, &mut acts, &mut close),
                    Kind::DockApps => self.dock_apps(ui, &t, env, inner_w, &mut acts, &mut close),
                    Kind::AppMenu => self.app_menu(ui, &t, env, inner_w, &mut acts, &mut close),
                }
            });
            measured = resp.response.rect.height();
        });
        if close {
            self.close();
            return acts;
        }
        let Some(open) = self.open.as_mut() else { return acts };
        if kind != Kind::DockApps && (measured - open.height).abs() > 0.5 {
            open.height = measured;
        }
        // la ventana: estilo la primera vez, posición y foco
        if open.hwnd.is_none_or(|h| !crate::ventanas::is_window(h)) {
            open.hwnd = so::own_window(TITLE);
            if let Some(h) = open.hwnd {
                so::make_tool_window(h);
                unsafe {
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE.0 as isize);
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
                }
                so::set_accent(h, match env.cfg.str("efecto") {
                    "blur" => so::ACCENT_BLUR,
                    "acrilico" => so::ACCENT_ACRYLIC,
                    _ => so::ACCENT_NONE,
                }, 0x0100_0000);
                so::round_corners(h, true);
                so::place_window(h, want);
                so::force_foreground(h);
            }
        } else if let Some(h) = open.hwnd {
            let (want, _) = place(env.geo, anchor, w, open.height);
            if so::window_rect(h) != want {
                so::place_window(h, want);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(if kind == Kind::Calendar { 500 } else { 250 }));
        acts
    }

    // ---- calendario
    fn calendar(&mut self, ui: &mut egui::Ui, t: &Theme, w: f32, close: &mut bool) {
        let (y, m, d, wd, hh, mm, ss) = so::now();
        ui.label(RichText::new(format!("{hh:02}:{mm:02}:{ss:02}")).font(text_font(22.0, true)).color(t.fg));
        text(ui, &format!("{}, {d} de {} de {y}", DIAS_LARGOS[wd as usize], MESES[m as usize - 1]), 9.5, t.a(160));
        let (cy, cm) = self.month;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let name = format!("{}{} {cy}", MESES[cm as usize - 1][..1].to_uppercase(), &MESES[cm as usize - 1][1..]);
            if row_button(ui, t, &name, w - 72.0).on_hover_text("Volver a hoy").clicked() {
                self.month = (y, m);
            }
            let step = |s: &mut Self, k: i32| {
                let i = s.month.0 * 12 + s.month.1 as i32 - 1 + k;
                s.month = (i.div_euclid(12), i.rem_euclid(12) as u32 + 1);
            };
            if glyph_button(ui, t, I_LEFT, "Mes anterior").clicked() {
                step(self, -1);
            }
            if glyph_button(ui, t, I_RIGHT, "Mes siguiente").clicked() {
                step(self, 1);
            }
        });
        let (cy, cm) = self.month;
        let cell = 30.0;
        let gap = (w - 7.0 * cell) / 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, 7.0 * (cell + 4.0)), Sense::hover());
        let p = ui.painter();
        for (c, name) in DIAS.iter().enumerate() {
            p.text(pos2(r.left() + c as f32 * (cell + gap) + cell / 2.0, r.top() + cell / 2.0), Align2::CENTER_CENTER,
                   *name, text_font(9.0, false), t.a(150));
        }
        let offset = (weekday(cy, cm, 1) + 6) % 7; // semanas desde el lunes
        let dim = days_in_month(cy, cm);
        let (py, pm) = if cm == 1 { (cy - 1, 12) } else { (cy, cm - 1) };
        let prev_dim = days_in_month(py, pm);
        let cells = (offset + dim).div_ceil(7) * 7;
        for i in 0..cells {
            let (day, this_month) = if i < offset {
                (prev_dim - offset + i + 1, false)
            } else if i - offset < dim {
                (i - offset + 1, true)
            } else {
                (i - offset - dim + 1, false)
            };
            let c = pos2(r.left() + (i % 7) as f32 * (cell + gap) + cell / 2.0,
                         r.top() + (1 + i / 7) as f32 * (cell + 4.0) + cell / 2.0);
            let today = this_month && (cy, cm, day) == (y, m, d);
            if today {
                p.circle_filled(c, cell / 2.0, accent(t));
            }
            let color = if today { on_accent(t) } else if this_month { t.fg } else { Color32::from_rgb(0x77, 0x77, 0x7c) };
            p.text(c, Align2::CENTER_CENTER, day.to_string(), text_font(9.5, today), color);
        }
        if row_button(ui, t, "Notificaciones de Windows", w).clicked() {
            *close = true;
            so::send_keys(&[0x5B, b'N']);
        }
    }

    // ---- recursos
    fn monitor(&mut self, ui: &mut egui::Ui, t: &Theme, s: &Stats, w: f32, close: &mut bool) {
        let gb = 1073741824.0;
        let head = |ui: &mut egui::Ui, name: &str, value: String| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(name).font(text_font(10.0, true)).color(t.fg));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    text(ui, &value, 9.5, t.a(160));
                });
            });
        };
        head(ui, "CPU", format!("{:.0} %", s.cpu));
        sparkline(ui, t, &s.history, w);
        head(ui, "Memoria", format!("{:.1} de {:.1} GB", s.mem_used as f64 / gb, s.mem_total as f64 / gb));
        meter(ui, t, s.mem_pct, w);
        head(ui, "Disco", format!("{:.0} GB libres", s.disk_free as f64 / gb));
        meter(ui, t, s.disk_pct, w);
        head(ui, "Red", format!("↓ {}   ↑ {}", fmt_rate(s.down), fmt_rate(s.up)));
        ui.add_space(6.0);
        text(ui, "Lo que más consume", 9.5, t.a(160));
        for (name, cpu, mem) in self.procs.lock().unwrap().iter() {
            let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
            let p = ui.painter();
            let name = crate::musica::elide(p, name.trim_end_matches(".exe"), &text_font(9.5, false), 165.0);
            p.text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, name, text_font(9.5, false), t.fg);
            p.text(pos2(r.right() - 66.0, r.center().y), Align2::RIGHT_CENTER, format!("{cpu:.0} %"), text_font(9.5, false), t.a(160));
            let m = *mem as f64;
            let ms = if m >= gb { format!("{:.1} GB", m / gb) } else { format!("{:.0} MB", m / 1048576.0) };
            p.text(pos2(r.right(), r.center().y), Align2::RIGHT_CENTER, ms, text_font(9.5, false), t.a(160));
        }
        if row_button(ui, t, "Abrir Administrador de tareas", w).clicked() {
            *close = true;
            so::open("taskmgr.exe");
        }
    }

    // ---- ajustes rápidos
    fn quick(&mut self, ui: &mut egui::Ui, t: &Theme, env: &mut Env, w: f32, acts: &mut Vec<Action>, close: &mut bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let info = so::battery().map(|b| format!("{} %{}", b.percent, if b.plugged { " · conectada" } else { "" }))
                .unwrap_or_default();
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0 * 36.0 - 60.0, 34.0), Sense::hover());
            ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, info, text_font(9.5, false), t.a(160));
            if glyph_button(ui, t, I_CAMERA, "Captura de pantalla").clicked() {
                *close = true;
                so::open("ms-screenclip:");
            }
            if glyph_button(ui, t, I_GEAR, "Configuración de Windows").clicked() {
                *close = true;
                so::open("ms-settings:");
            }
            if glyph_button(ui, t, I_LOCK, "Bloquear").clicked() {
                *close = true;
                so::lock();
            }
            // piden un segundo clic antes de suspender, reiniciar o apagar
            for (i, (g, name)) in [(I_SLEEP, "Suspender"), (I_RESTART, "Reiniciar"), (I_POWER, "Apagar")].iter().enumerate() {
                let armed = self.armed.is_some_and(|(k, _)| k == i);
                let resp = if armed {
                    let label = format!("¿{name}?");
                    let tw = ui.painter().layout_no_wrap(label.clone(), text_font(9.0, false), Color32::WHITE).size().x + 18.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(tw, 34.0), Sense::click());
                    ui.painter().rect_filled(r, 10.0, accent(t));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, text_font(9.0, false), on_accent(t));
                    resp
                } else {
                    glyph_button(ui, t, *g, name)
                };
                if resp.clicked() {
                    if armed {
                        *close = true;
                        match i {
                            0 => so::suspend(),
                            1 => so::power("/r"),
                            _ => so::power("/s"),
                        }
                    } else {
                        self.armed = Some((i, Instant::now()));
                    }
                }
            }
        });
        // volumen y brillo
        let vol = env.volume.get();
        if let Some((v, _)) = vol {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(RichText::new(I_VOL.to_string()).font(icon_font(11.0)).color(t.fg));
                let mut f = v as f32;
                if slider(ui, t, &mut f, 0.0, 100.0, ui.available_width()) {
                    env.volume.set(f.round() as u32);
                }
            });
        }
        let bright = *self.bright.lock().unwrap();
        if let Some(Some(b)) = bright {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(RichText::new(I_SUN.to_string()).font(icon_font(11.0)).color(t.fg));
                let mut f = b as f32;
                if slider(ui, t, &mut f, 0.0, 100.0, ui.available_width()) {
                    let v = f.round() as u32;
                    *self.bright.lock().unwrap() = Some(Some(v));
                    crate::com::set_brightness(v);
                }
            });
        }
        // interruptores
        let radios = self.radios.lock().unwrap().clone();
        let tile_w = (w - 8.0) / 2.0;
        let tile = |ui: &mut egui::Ui, s: &str, on: bool, enabled: bool| -> bool {
            let (r, resp) = ui.allocate_exact_size(vec2(tile_w, 44.0), if enabled { Sense::click() } else { Sense::hover() });
            let fill = if !enabled { t.a(10) } else if on { accent(t) } else if resp.hovered() { t.a(32) } else { t.a(18) };
            ui.painter().rect_filled(r, 12.0, fill);
            let color = if !enabled { t.a(90) } else if on { on_accent(t) } else { t.fg };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, s, text_font(9.5, false), color);
            enabled && resp.clicked()
        };
        let wifi = radios.as_ref().and_then(|r| r.get("wifi").copied());
        let bt = radios.as_ref().and_then(|r| r.get("bluetooth").copied());
        ui.horizontal(|ui| {
            if tile(ui, "Wi-Fi", wifi == Some(true), wifi.is_some()) {
                radios_set(&self.radios, "wifi", wifi != Some(true));
            }
            if tile(ui, "Bluetooth", bt == Some(true), bt.is_some()) {
                radios_set(&self.radios, "bluetooth", bt != Some(true));
            }
        });
        ui.horizontal(|ui| {
            if tile(ui, "Estilo oscuro", t.dark, true) {
                so::set_dark_mode(!t.dark);
            }
            let muted = vol.is_some_and(|(_, m)| m);
            if tile(ui, "Silencio", muted, vol.is_some()) {
                env.volume.toggle_mute();
                acts.push(Action::Changed);
            }
        });
        for (s, uri) in [("Elegir red Wi-Fi", "ms-availablenetworks:"), ("Salida de sonido", "ms-settings:sound")] {
            if row_button(ui, t, s, w).clicked() {
                *close = true;
                so::open(uri);
            }
        }
        if row_button(ui, t, "Configuración de la barra y el dock", w).clicked() {
            acts.push(Action::Open(Kind::Settings));
        }
    }

    // ---- aplicaciones del dock
    fn dock_apps(&mut self, ui: &mut egui::Ui, t: &Theme, env: &mut Env, w: f32, acts: &mut Vec<Action>, close: &mut bool) {
        let ctx = ui.ctx().clone();
        ui.label(RichText::new("Aplicaciones del dock").font(text_font(11.0, true)).color(t.fg));
        let edit_rect = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover()).0;
        ui.painter().rect(edit_rect, 18.0, t.a(26), Stroke::new(1.0, t.a(34)), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect.shrink2(vec2(16.0, 8.0))));
        let resp = child.add(egui::TextEdit::singleline(&mut self.filter).frame(egui::Frame::NONE)
            .font(text_font(10.0, false)).text_color(t.fg).hint_text("Buscar").desired_width(f32::INFINITY));
        if self.focus_filter {
            resp.request_focus();
            self.focus_filter = false;
        }
        let pins = env.cfg.pinned().unwrap_or_default();
        let mut rows: Vec<(String, String)> = pins.iter().map(|k| (env.dock.key_name(k), k.clone())).collect();
        rows.extend(env.dock.apps.iter().filter(|a| !pins.contains(&a.id)).map(|a| (a.name.clone(), a.id.clone())));
        let f = self.filter.trim().to_lowercase();
        rows.retain(|(n, _)| f.is_empty() || n.to_lowercase().contains(&f));
        let list_h = 560.0 - 28.0 - 20.0 - 36.0 - 34.0 - 3.0 * 8.0;
        let mut flip = None;
        egui::ScrollArea::vertical().id_salt("apps del dock").max_height(list_h).min_scrolled_height(list_h)
            .auto_shrink([false, false]).show_rows(ui, 40.0, rows.len(), |ui, range| {
                for i in range {
                    let (name, key) = &rows[i];
                    let on = pins.contains(key);
                    let (r, resp) = ui.allocate_exact_size(vec2(w - 10.0, 40.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 12.0, t.a(24));
                    }
                    if let Some(tex) = env.dock.icon(&ctx, key, None) {
                        let ir = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 12.0), vec2(24.0, 24.0));
                        ui.painter().image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    let shown = crate::musica::elide(ui.painter(), name, &text_font(9.5, false), r.width() - 80.0);
                    ui.painter().text(pos2(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, shown, text_font(9.5, false), t.fg);
                    if on {
                        ui.painter().text(pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, I_CHECK, icon_font(9.0), t.fg);
                    }
                    if resp.on_hover_text(if on { "Quitar del dock" } else { "Agregar al dock" }).clicked() {
                        flip = Some(key.clone());
                    }
                }
            });
        if let Some(k) = flip {
            env.dock.toggle_pin(env.cfg, &k);
        }
        if row_button(ui, t, "Agregar otro programa (.exe)", w).clicked() {
            *close = true;
            acts.push(Action::AddProgram);
        }
    }

    // ---- menú de la aplicación activa
    fn app_menu(&mut self, ui: &mut egui::Ui, t: &Theme, env: &mut Env, w: f32, _acts: &mut Vec<Action>, close: &mut bool) {
        let Some(app) = self.app.as_ref() else {
            *close = true;
            return;
        };
        let (key, hwnd, wins) = (app.key.clone(), app.hwnd, app.wins.clone());
        let pinned = env.cfg.pinned().unwrap_or_default().contains(&key);
        let top = so::is_topmost(hwnd);
        let name = env.dock.key_name(&key);
        let (r, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
        ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, name, text_font(9.5, false), t.a(160));
        if let Some(first) = app.audio.first() {
            let mut v = unsafe { first.GetMasterVolume().unwrap_or(1.0) } * 100.0;
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(RichText::new(I_VOL.to_string()).font(icon_font(11.0)).color(t.fg));
                if slider(ui, t, &mut v, 0.0, 100.0, ui.available_width() - 12.0) {
                    for a in &app.audio {
                        unsafe {
                            let _ = a.SetMasterVolume(v / 100.0, std::ptr::null());
                        }
                    }
                }
            });
        }
        if wins.len() > 1 {
            for (h, title) in &wins {
                let s = if title.chars().count() < 40 { title.clone() } else { title.chars().take(38).collect::<String>() + "…" };
                if menu_row(ui, t, &s, *h == hwnd, w).clicked() {
                    *close = true;
                    crate::ventanas::activate(*h);
                }
            }
            separator(ui, t);
        }
        if menu_row(ui, t, "Nueva ventana", false, w).clicked() {
            *close = true;
            crate::ventanas::launch(&key);
        }
        if menu_row(ui, t, if pinned { "Quitar del dock" } else { "Fijar en el dock" }, false, w).clicked() {
            *close = true;
            env.dock.toggle_pin(env.cfg, &key);
        }
        separator(ui, t);
        if menu_row(ui, t, "Siempre visible", top, w).clicked() {
            *close = true;
            so::set_topmost(hwnd, !top);
        }
        let max = unsafe { IsZoomed(hwnd).as_bool() };
        if menu_row(ui, t, if max { "Restaurar" } else { "Maximizar" }, false, w).clicked() {
            *close = true;
            so::toggle_maximized(hwnd);
        }
        if menu_row(ui, t, "Minimizar", false, w).clicked() {
            *close = true;
            crate::ventanas::minimize(hwnd);
        }
        separator(ui, t);
        if menu_row(ui, t, "Cerrar ventana", false, w).clicked() {
            *close = true;
            crate::ventanas::close_window(hwnd);
        }
        if wins.len() > 1 && menu_row(ui, t, &format!("Cerrar las {} ventanas", wins.len()), false, w).clicked() {
            *close = true;
            for (h, _) in &wins {
                crate::ventanas::close_window(*h);
            }
        }
    }
}

fn radios_set(r: &Radios, kind: &'static str, on: bool) {
    if let Some(m) = r.lock().unwrap().as_mut() {
        m.insert(kind, on); // se ve al momento; después se confirma
    }
    radios(r.clone(), Some((kind, on)));
}

// ---------------------------------------------------------------- opciones
fn settings(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, w: f32, acts: &mut Vec<Action>, close: &mut bool) {
    let mut ch = false;
    title(ui, t, "Apariencia");
    ch |= choice(ui, t, cfg, "Efecto", "efecto", &[(json!("blur"), "Desenfoque"), (json!("acrilico"), "Acrílico"),
                                                   (json!("transparente"), "Transparente"), (json!("solido"), "Sólido")], w);
    ch |= choice(ui, t, cfg, "Color", "tinte", &[(json!("tema"), "Tema de Windows"), (json!("acento"), "Color de Windows")], w);
    ch |= range_row(ui, t, cfg, "Opacidad de la barra", "opacidad_barra", 0, 100, w);
    ch |= range_row(ui, t, cfg, "Opacidad del dock", "opacidad_dock", 0, 100, w);
    ch |= range_row(ui, t, cfg, "Opacidad de los menús", "opacidad_paneles", 30, 100, w);
    title(ui, t, "Dock");
    ch |= toggles(ui, t, cfg, "Mostrar", &[("dock_papelera", "Papelera"), ("dock_menu", "Botón de Inicio")], w);
    ch |= choice(ui, t, cfg, "Posición", "dock_posicion", &[(json!("izquierda"), "Izquierda"), (json!("abajo"), "Abajo")], w);
    ch |= choice(ui, t, cfg, "Ocultar", "dock_modo", &[(json!("fijo"), "Nunca"), (json!("inteligente"), "Si estorba"),
                                                       (json!("oculto"), "Siempre")], w);
    ch |= range_row(ui, t, cfg, "Tamaño de los iconos", "dock_iconos", 24, 56, w);
    if row_button(ui, t, "Agregar o quitar aplicaciones del dock", w).clicked() {
        acts.push(Action::Open(Kind::DockApps));
    }
    title(ui, t, "Barra superior");
    ch |= choice(ui, t, cfg, "Botón izquierdo", "boton_izquierdo", &[(json!("inicio"), "Menú de Windows"),
                                                                     (json!("actividades"), "Actividades")], w);
    ch |= choice(ui, t, cfg, "Mostrar escritorio", "boton_escritorio",
                 &[(json!(true), "Botón en la esquina"), (json!(false), "No")], w);
    if row_button(ui, t, "Modo edición: mover elementos, tamaño e iconos", w).clicked() {
        acts.push(Action::Open(Kind::Edit));
    }
    if row_button(ui, t, "Opciones de música", w).clicked() {
        acts.push(Action::Open(Kind::Music));
    }
    title(ui, t, "Sistema");
    ch |= choice(ui, t, cfg, "Barra de Windows", "reemplazar_barra", &[(json!(true), "Desactivada"), (json!(false), "Visible")], w);
    ch |= choice(ui, t, cfg, "Tecla Windows y dock", "menu_inicio", &[(json!(true), "Menú Inicio"), (json!(false), "Actividades")], w);
    let auto = so::autostart_enabled();
    if let Some(i) = choice_row(ui, t, "Iniciar con Windows", &[("Sí", auto), ("No", !auto)], w) {
        so::set_autostart(i == 0);
    }
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(w - 2.0 * 128.0 - 16.0, 34.0), Sense::hover());
        ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER,
                          format!("Versión {} · hecha con Rust · Bryan Magos", env!("CARGO_PKG_VERSION")), text_font(9.0, false), t.a(150));
        if row_button(ui, t, "Reiniciar barra", 128.0).clicked() {
            *close = true;
            acts.push(Action::Restart);
        }
        if row_button(ui, t, "Salir", 128.0).clicked() {
            *close = true;
            acts.push(Action::Quit);
        }
    });
    if ch {
        acts.push(Action::Changed);
    }
}

fn music(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, w: f32, acts: &mut Vec<Action>) {
    let mut ch = false;
    title(ui, t, "Música");
    ch |= choice(ui, t, cfg, "Estilo", "musica_estilo", &[(json!("neon"), "Neón"), (json!("sistema"), "Windows"),
                                                          (json!("caratula"), "Carátula")], w);
    ch |= toggles(ui, t, cfg, "Mostrar", &[("musica_caratula", "Carátula"), ("musica_artista", "Artista"),
                                           ("musica_progreso", "Progreso")], w);
    ch |= toggles(ui, t, cfg, "Controles", &[("musica_botones", "Botones"), ("musica_extras", "Extras"),
                                             ("musica_visualizador", "Visualizador")], w);
    ch |= choice(ui, t, cfg, "En pausa", "musica_ocultar_pausa", &[(json!(false), "Seguir visible"), (json!(true), "Ocultar")], w);
    ch |= range_row(ui, t, cfg, "Ancho del título", "musica_ancho", 60, 260, w);
    if ch {
        acts.push(Action::Changed);
    }
}

fn edit(ui: &mut egui::Ui, t: &Theme, cfg: &mut Config, w: f32, acts: &mut Vec<Action>, close: &mut bool) {
    let mut ch = false;
    title(ui, t, "Modo edición");
    text(ui, "Arrastra los elementos de la barra a donde quieras.", 9.5, t.a(160));
    ch |= toggles(ui, t, cfg, "Mostrar", &[("mostrar_boton", "Botón"), ("mostrar_app", "App activa"), ("mostrar_reloj", "Reloj")], w);
    ch |= toggles(ui, t, cfg, "", &[("musica", "Música"), ("monitor", "Recursos"), ("bandeja", "Bandeja"), ("buscar", "Búsqueda")], w);
    ch |= toggles(ui, t, cfg, "", &[("boton_escritorio", "Mostrar escritorio (esquina)")], w);
    ch |= choice(ui, t, cfg, "Búsqueda", "buscar_estilo", &[(json!("barra"), "Barra de búsqueda"), (json!("icono"), "Solo el icono")], w);
    ch |= range_row(ui, t, cfg, "Ancho de la barra", "barra_ancho", 40, 100, w);
    ch |= range_row(ui, t, cfg, "Alto de la barra", "barra_alto", 28, 60, w);
    title(ui, t, "Iconos");
    ch |= choice(ui, t, cfg, "Botón izquierdo", "icono_izquierdo", &[(json!("linea"), "Línea"), (json!("windows"), "Windows"),
                                                                     (json!("tareas"), "Tareas")], w);
    let kind = cfg.str("icono_izquierdo").to_string();
    match choice_row(ui, t, "", &[("Puntos", kind == "puntos"), ("Texto", kind == "texto"), ("Imagen…", kind == "imagen")], w) {
        Some(0) => {
            cfg.set("icono_izquierdo", json!("puntos"));
            ch = true;
        }
        Some(1) => {
            cfg.set("icono_izquierdo", json!("texto"));
            ch = true;
        }
        Some(_) => {
            *close = true;
            acts.push(Action::PickImage);
        }
        None => {}
    }
    let colors = [(json!("original"), "Original"), (json!("blanco"), "Blanco"), (json!("negro"), "Negro")];
    ch |= choice(ui, t, cfg, "Color en la barra", "color_barra", &colors, w);
    ch |= choice(ui, t, cfg, "Color en el dock", "color_dock", &colors, w);
    ui.horizontal(|ui| {
        if row_button(ui, t, "Restablecer posiciones", 190.0).clicked() {
            cfg.set("orden", crate::config::default_order());
            ch = true;
        }
        ui.add_space(w - 190.0 - 110.0 - 16.0);
        if row_button(ui, t, "Listo", 110.0).clicked() {
            *close = true;
        }
    });
    if ch {
        acts.push(Action::Changed);
    }
}

/// Nombres de los elementos de la barra (modo edición).
pub fn element_name(n: &str) -> &'static str {
    match n {
        "boton" => "Botón",
        "app" => "App activa",
        "musica" => "Música",
        "reloj" => "Reloj",
        "monitor" => "Recursos",
        "iconos" => "Iconos",
        "bandeja" => "Bandeja",
        "estado" => "Estado",
        "buscar" => "Búsqueda",
        _ => "",
    }
}
