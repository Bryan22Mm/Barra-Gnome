//! Dock flotante al estilo de Ubuntu, con vistas previas en vivo de las ventanas.
//!
//! Clic: abrir / ir a la ventana / minimizar (con varias ventanas: vistas previas).
//! Clic central: nueva ventana. Clic derecho: menú. Arrastrar una app fijada: reordenar.

use crate::barra::{Theme, icon_font, text_font};
use crate::config::Config;
use crate::sistema::{self as so, AppBar};
use crate::ventanas::{self as vw, App, Group, IconLoader, Thumbnail, Windows};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Pos2, Rect, Sense, TextureHandle, TextureOptions, ViewportBuilder,
    ViewportId, pos2, vec2,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

const MARGIN: f32 = 6.0; // separación del borde de la pantalla
const PAD: f32 = 6.0; // relleno interior
const GAP: f32 = 3.0;
const SEP: f32 = 9.0;
pub const DOCK_TITLE: &str = "BarraSuperiorUbuntu dock";
const PREVIEW_TITLE: &str = "BarraSuperiorUbuntu vista previa";
const TRASH: &str = "shell:RecycleBinFolder";
const CARD_W: f32 = 232.0;
const CARD_H: f32 = 140.0;
const CAPTION: f32 = 30.0;

#[derive(Clone, PartialEq)]
enum Kind {
    App,
    Trash,
    Grid,
}

struct Item {
    key: String,
    kind: Kind,
    windows: Vec<(HWND, String)>,
    pinned: bool,
}

enum Icon {
    Loading,
    Ready(TextureHandle, ColorImage, Option<(Color32, TextureHandle)>), // original, píxeles y versión de un color
    Missing,
}

struct Preview {
    key: String,
    windows: Vec<(HWND, String)>,
    anchor: RECT, // icono del dock, en píxeles físicos
    hwnd: Option<HWND>,
    thumbs: Vec<(HWND, Thumbnail)>,
    thumbs_for: Option<HWND>,
}

/// Lo que el dock pide a la barra.
#[derive(Clone, Copy, PartialEq)]
pub enum DockRequest {
    Apps,     // cuadrícula de aplicaciones (Actividades)
    DockApps, // agregar o quitar aplicaciones
    Settings,
}

pub struct Dock {
    pub requests: Vec<DockRequest>,
    pub apps: Vec<App>,
    windows: Windows,
    pub groups: Vec<Group>,
    names: HashMap<String, String>,
    catalog: Option<Receiver<Vec<App>>>,
    loader: IconLoader,
    icons: HashMap<String, Icon>,
    hwnd: Option<HWND>,
    styled: bool,
    appbar: Option<AppBar>,
    hidden_amount: f32, // 0 a la vista, 1 fuera de la pantalla
    last_inside: Instant,
    /// ventanas minimizadas en la pasada anterior y hasta cuándo se asoma el dock al minimizar una
    minimized: std::collections::HashSet<isize>,
    peek_until: Option<Instant>,
    last_appbar: Option<Instant>,
    minimized_seen: bool,
    last_frame: Instant,
    last_groups: Option<Instant>,
    last_trash: Option<Instant>,
    trash_full: bool,
    hover_since: Option<(String, Instant)>,
    leave_since: Option<Instant>,
    preview: Option<Preview>,
    dragging: Option<String>,
    menu_open: bool,
}

impl Dock {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        crate::spawn("catalogo", move || {
            let _ = tx.send(vw::load_catalog());
            crate::bandeja::wake();
        });
        Dock {
            requests: Vec::new(),
            apps: Vec::new(),
            windows: Windows::default(),
            groups: Vec::new(),
            names: HashMap::new(),
            catalog: Some(rx),
            loader: IconLoader::new(),
            icons: HashMap::new(),
            hwnd: None,
            styled: false,
            appbar: None,
            hidden_amount: 0.0,
            last_inside: Instant::now(),
            minimized: Default::default(),
            peek_until: None,
            last_appbar: None,
            minimized_seen: false,
            last_frame: Instant::now(),
            last_groups: None,
            last_trash: None,
            trash_full: vw::trash_has_items(),
            hover_since: None,
            leave_since: None,
            preview: None,
            dragging: None,
            menu_open: false,
        }
    }

    // ---- datos
    /// Se abrió, cerró o minimizó alguna ventana: la lista se vuelve a leer en la próxima pasada.
    pub fn windows_changed(&mut self) {
        self.last_groups = None;
    }

    fn poll(&mut self, ctx: &egui::Context, cfg: &mut Config) {
        if let Some(rx) = &self.catalog {
            if let Ok(apps) = rx.try_recv() {
                self.names = apps.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
                self.windows.set_catalog(&apps);
                self.catalog = None;
                self.apps = apps;
                self.last_groups = None;
                if cfg.pinned().is_none() {
                    cfg.set("fijadas", Value::Array(vec![]));
                }
            }
        }
        if self.last_groups.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
            self.last_groups = Some(Instant::now());
            self.groups = self.windows.groups();
            crate::avisos::set_known(self.groups.iter().flat_map(|(_, w)| w.iter().map(|(h, _)| *h)));
        }
        if self.last_trash.is_none_or(|t| t.elapsed() >= Duration::from_secs(4)) {
            self.last_trash = Some(Instant::now());
            let full = vw::trash_has_items();
            if full != self.trash_full {
                self.trash_full = full;
                self.icons.remove(TRASH);
            }
        }
        while let Ok((key, img)) = self.loader.rx.try_recv() {
            let icon = match img {
                Some(i) => {
                    let image = ColorImage::from_rgba_premultiplied([i.w, i.h], &i.rgba);
                    Icon::Ready(ctx.load_texture(format!("icono {key}"), image.clone(), TextureOptions::LINEAR), image, None)
                }
                None => Icon::Missing,
            };
            self.icons.insert(key, icon);
        }
    }

    fn items(&self, cfg: &Config) -> Vec<Item> {
        let pinned = cfg.pinned().unwrap_or_default();
        let wins = |k: &str| self.groups.iter().find(|(g, _)| g == k).map(|(_, w)| w.clone()).unwrap_or_default();
        let mut out: Vec<Item> = pinned.iter()
            .map(|k| Item { key: k.clone(), kind: Kind::App, windows: wins(k), pinned: true })
            .collect();
        out.extend(self.groups.iter().filter(|(k, _)| !pinned.contains(k))
            .map(|(k, w)| Item { key: k.clone(), kind: Kind::App, windows: w.clone(), pinned: false }));
        if cfg.flag("dock_papelera") {
            out.push(Item { key: TRASH.into(), kind: Kind::Trash, windows: vec![], pinned: false });
        }
        if cfg.flag("dock_menu") {
            out.push(Item { key: String::new(), kind: Kind::Grid, windows: vec![], pinned: false });
        }
        out
    }

    fn name(&self, item: &Item) -> String {
        match item.kind {
            Kind::Trash => return "Papelera".into(),
            Kind::Grid => return "Inicio".into(),
            Kind::App => {}
        }
        if let Some(n) = self.names.get(&item.key) {
            return n.clone();
        }
        let exe = if std::path::Path::new(&item.key).is_absolute() { Some(item.key.as_str()) } else { self.windows.exe(&item.key) };
        if let Some(stem) = exe.and_then(|e| std::path::Path::new(e).file_stem()) {
            let s = stem.to_string_lossy();
            let mut c = s.chars();
            return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
        }
        item.windows.first().map(|(_, t)| t.clone()).unwrap_or_else(|| item.key.clone())
    }

    /// Nombre de una app por su clave (como app_name() en Python).
    pub fn key_name(&self, key: &str) -> String {
        self.name(&Item { key: key.to_string(), kind: Kind::App, windows: vec![], pinned: false })
    }

    /// Clave del dock para un programa elegido a mano (.exe).
    pub fn resolve(&self, path: &str) -> String {
        self.windows.resolve(path)
    }

    pub fn exe(&self, key: &str) -> Option<String> {
        self.windows.exe(key).map(String::from)
    }

    /// El dock por delante de Actividades.
    pub fn raise(&self) {
        if let Some(h) = self.hwnd {
            so::place_window(h, so::window_rect(h));
        }
    }

    pub fn icon(&mut self, ctx: &egui::Context, key: &str, mono: Option<Color32>) -> Option<TextureHandle> {
        if !self.icons.contains_key(key) {
            self.icons.insert(key.to_string(), Icon::Loading);
            let exe = self.windows.exe(key).unwrap_or("").to_string();
            self.loader.request(key, &exe);
        }
        match self.icons.get_mut(key)? {
            Icon::Ready(tex, image, alt) => match mono {
                None => Some(tex.clone()),
                Some(color) => {
                    if alt.as_ref().is_none_or(|(c, _)| *c != color) {
                        *alt = Some((color, ctx.load_texture(format!("mono {key}"), mono_image(image, color),
                                                             TextureOptions::LINEAR)));
                    }
                    alt.as_ref().map(|(_, t)| t.clone())
                }
            },
            _ => None,
        }
    }

    pub fn toggle_pin(&mut self, cfg: &mut Config, key: &str) {
        let mut pins = cfg.pinned().unwrap_or_default();
        if let Some(i) = pins.iter().position(|k| k == key) {
            pins.remove(i);
        } else {
            pins.push(key.to_string());
        }
        cfg.set("fijadas", Value::Array(pins.into_iter().map(Value::String).collect()));
    }

    // ---- geometría (en píxeles físicos)
    fn layout(&self, items: &[Item], cfg: &Config) -> (Vec<(f32, f32)>, f32, f32, Option<f32>) {
        // posiciones a lo largo del dock, largo total, grosor, posición del separador
        let cell = cfg.int("dock_iconos").clamp(24, 96) as f32 + 10.0;
        let mut pos = PAD;
        let mut out = Vec::new();
        let mut line = None;
        let first_extra = items.iter().position(|i| i.kind != Kind::App);
        for (i, _) in items.iter().enumerate() {
            if Some(i) == first_extra && i > 0 {
                line = Some(pos + 2.0);
                pos += SEP;
            }
            out.push((pos, cell));
            pos += cell + GAP;
        }
        (out, (pos - GAP + PAD).max(cell + 2.0 * PAD), cell + 2.0 * PAD, line)
    }

    fn home(&self, cfg: &Config, length: f32, thick: f32, scale: f32, bar_h: f32) -> RECT {
        let (sw, sh) = so::screen_size();
        let (sw, sh) = (sw as f32, sh as f32);
        let (l, t, m, top) = (length * scale, thick * scale, MARGIN * scale, bar_h * scale);
        let r = if cfg.str("dock_posicion") == "abajo" {
            let x = (sw - l) / 2.0;
            (x, sh - t - m, x + l, sh - m)
        } else {
            let y = top + (sh - top - l) / 2.0;
            (m, y, m + t, y + l)
        };
        RECT { left: r.0.round() as i32, top: r.1.round() as i32, right: r.2.round() as i32, bottom: r.3.round() as i32 }
    }

    /// ¿Hay alguna ventana encima del sitio del dock?
    fn covered(&self, home: &RECT) -> bool {
        self.groups.iter().flat_map(|(_, w)| w.iter()).any(|(h, _)| {
            if vw::is_minimized(*h) {
                return false;
            }
            let r = so::window_rect(*h);
            r.left < home.right && r.right > home.left && r.top < home.bottom && r.bottom > home.top
        })
    }

    fn want_visible(&mut self, cfg: &Config, home: &RECT, fullscreen: bool, scale: f32) -> bool {
        if fullscreen {
            return false;
        }
        let mode = cfg.str("dock_modo");
        // al minimizar una ventana el dock se asoma un momento, para ver adónde fue
        let now_min: std::collections::HashSet<isize> = self.groups.iter().flat_map(|(_, w)| w.iter())
            .filter(|(h, _)| vw::is_minimized(*h)).map(|(h, _)| h.0 as isize).collect();
        // (una ventana que aparece ya minimizada también cuenta; la primera pasada no)
        if self.minimized_seen && now_min.iter().any(|h| !self.minimized.contains(h)) {
            self.peek_until = Some(Instant::now() + Duration::from_millis(1600));
        }
        self.minimized_seen = true;
        self.minimized = now_min;
        if self.peek_until.is_some_and(|t| Instant::now() < t) {
            return true;
        }
        if mode == "fijo" || self.dragging.is_some() || self.preview.is_some() || self.menu_open || so::start_menu_open() {
            return true;
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let (_, sh) = so::screen_size();
        let bottom = cfg.str("dock_posicion") == "abajo";
        let edge = if bottom { pt.y >= sh - 1 } else { pt.x <= 0 && pt.y as f32 > 40.0 * scale };
        let m = (MARGIN * scale + 2.0) as i32;
        let zone = RECT { left: home.left - m, top: home.top - 8, right: home.right + 8, bottom: home.bottom + m };
        let inside = pt.x >= zone.left && pt.x <= zone.right && pt.y >= zone.top && pt.y <= zone.bottom;
        if edge || (self.hidden_amount < 0.5 && inside) {
            self.last_inside = Instant::now();
        }
        self.last_inside.elapsed() < Duration::from_millis(400) || (mode == "inteligente" && !self.covered(home))
    }

    // ---- dibujo y eventos
    /// Se llama en cada pasada de la barra.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ctx: &egui::Context, cfg: &mut Config, theme: &Theme, scale: f32, bar_h: f32,
                fullscreen: bool, active: Option<HWND>) {
        self.poll(ctx, cfg);
        let items = self.items(cfg);
        let (slots, length, thick, line) = self.layout(&items, cfg);
        let vertical = cfg.str("dock_posicion") != "abajo";
        let home = self.home(cfg, length, thick, scale, bar_h);

        // espacio reservado en modo fijo
        let size = ((thick + 2.0 * MARGIN) * scale).round() as i32;
        let edge = if vertical { so::ABE_LEFT } else { so::ABE_BOTTOM };
        if cfg.str("dock_modo") == "fijo" && !fullscreen {
            if let Some(h) = self.hwnd {
                let ab = self.appbar.get_or_insert_with(|| AppBar::new(h, edge, size));
                // hablar con Explorer cuesta: basta con repasarlo dos veces por segundo o si cambia
                if ab.size != size || self.last_appbar.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
                    ab.size = size;
                    ab.sync();
                    self.last_appbar = Some(Instant::now());
                }
            }
        } else if let Some(mut ab) = self.appbar.take() {
            ab.remove();
            self.last_appbar = None;
        }

        // animación al mostrar u ocultar
        let want = self.want_visible(cfg, &home, fullscreen, scale);
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.1);
        self.last_frame = Instant::now();
        let target = if want { 0.0 } else { 1.0 };
        let step = dt / 0.16;
        self.hidden_amount = if self.hidden_amount < target { (self.hidden_amount + step).min(target) }
                             else { (self.hidden_amount - step).max(target) };
        let away = ((if vertical { home.right - home.left } else { home.bottom - home.top }) as f32 + MARGIN * scale + 2.0)
            * self.hidden_amount;
        let mut rect = home;
        if vertical {
            rect.left -= away as i32;
            rect.right -= away as i32;
        } else {
            rect.top += away as i32;
            rect.bottom += away as i32;
        }
        let animating = self.hidden_amount != target;

        let mut dock_theme = theme.clone();
        dock_theme.ink(cfg.str("color_dock"));
        let mono = dock_theme.mono.then_some(dock_theme.fg);
        let bg = dock_theme.background(cfg, cfg.int("opacidad_dock"));
        let icon_size = cfg.int("dock_iconos").clamp(24, 96) as f32;

        let builder = ViewportBuilder::default()
            .with_title(DOCK_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position([4.0, 200.0])
            .with_inner_size([60.0, 300.0]);
        let mut events: Vec<(usize, &'static str)> = Vec::new();
        let mut hovered: Option<usize> = None;
        let mut drag_target: Option<usize> = None;
        let mut released_drag = false;
        let texts: Vec<String> = items.iter().map(|i| self.name(i)).collect();
        let icons: Vec<Option<TextureHandle>> = items.iter().map(|i| match i.kind {
            Kind::Grid => None,
            _ => self.icon(ctx, &i.key, mono),
        }).collect();
        let dragging = self.dragging.clone();

        ctx.show_viewport_immediate(ViewportId::from_hash_of("dock"), builder, |ui, _| {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, bg);
            if let Some(l) = line {
                let r = if vertical { Rect::from_min_size(pos2(PAD + 6.0, l), vec2(thick - 2.0 * PAD - 12.0, 1.0)) }
                        else { Rect::from_min_size(pos2(l, PAD + 6.0), vec2(1.0, thick - 2.0 * PAD - 12.0)) };
                ui.painter().rect_filled(r.translate(full.min.to_vec2()), 0.0, dock_theme.a(70));
            }
            for (i, (item, (pos, cell))) in items.iter().zip(&slots).enumerate() {
                let r = if vertical { Rect::from_min_size(pos2(PAD, *pos), vec2(*cell, *cell)) }
                        else { Rect::from_min_size(pos2(*pos, PAD), vec2(*cell, *cell)) }
                    .translate(full.min.to_vec2());
                let resp = ui.interact(r, ui.scope_id().with(("item", i)), Sense::click_and_drag());
                let p = ui.painter();
                let is_active = active.is_some_and(|a| item.windows.iter().any(|(h, _)| *h == a));
                if resp.hovered() || dragging.as_deref() == Some(item.key.as_str()) {
                    hovered = Some(i);
                    p.rect_filled(r, 8.0, dock_theme.a(36));
                } else if is_active {
                    p.rect_filled(r, 8.0, dock_theme.a(30));
                }
                let c = r.center();
                match (&item.kind, &icons[i]) {
                    (Kind::Grid, _) if cfg.flag("menu_inicio") => draw_windows_logo(p, c, icon_size * 0.76, &dock_theme),
                    (Kind::Grid, _) => {
                        let (step, rad) = (icon_size * 0.27, icon_size * 0.075);
                        for k in 0..9 {
                            let d = vec2((k % 3 - 1) as f32 * step, (k / 3 - 1) as f32 * step);
                            p.circle_filled(c + d, rad, dock_theme.fg);
                        }
                    }
                    (_, Some(tex)) => {
                        let ir = Rect::from_center_size(c, vec2(icon_size, icon_size));
                        p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    (Kind::Trash, None) => {
                        p.text(c, Align2::CENTER_CENTER, '\u{E74D}', icon_font(icon_size * 0.5 * 0.75), dock_theme.fg);
                    }
                    (_, None) => {
                        let letter = texts[i].chars().next().unwrap_or('?').to_uppercase().to_string();
                        p.text(c, Align2::CENTER_CENTER, letter, text_font(icon_size * 0.4 * 0.75, true), dock_theme.fg);
                    }
                }
                // un punto por ventana, como en Ubuntu
                let n = item.windows.len().min(4);
                let dot = if is_active { Color32::from_rgb(theme.accent[0], theme.accent[1], theme.accent[2]) }
                          else { dock_theme.a(200) };
                for k in 0..n {
                    let off = (k as f32 - (n as f32 - 1.0) / 2.0) * 6.0;
                    let at = if vertical { pos2(r.left() + 2.0, c.y + off) } else { pos2(c.x + off, r.bottom() - 2.0) };
                    p.circle_filled(at, 2.0, dot);
                }
                if resp.hovered() && dragging.is_none() {
                    resp.clone().on_hover_text(&texts[i]);
                }
                if resp.drag_started() && item.pinned {
                    events.push((i, "drag"));
                }
                if dragging.is_some() {
                    if let Some(pt) = ui.ctx().pointer_latest_pos() {
                        if r.contains(pt) && item.pinned {
                            drag_target = Some(i);
                        }
                    }
                }
                if resp.drag_stopped() {
                    released_drag = true;
                }
                if resp.clicked() {
                    events.push((i, "click"));
                } else if resp.middle_clicked() {
                    events.push((i, "middle"));
                } else if resp.secondary_clicked() {
                    events.push((i, "menu"));
                }
            }
        });

        // ventana del dock: estilo, posición y tamaño
        if self.hwnd.is_none_or(|h| !vw::is_window(h)) {
            self.hwnd = so::own_window(DOCK_TITLE);
            self.styled = false;
            if let Some(mut ab) = self.appbar.take() {
                ab.remove();
            }
        }
        if let Some(h) = self.hwnd {
            if !self.styled {
                so::make_tool_window(h);
                self.styled = true;
            }
            let effect = match cfg.str("efecto") {
                "blur" => so::ACCENT_BLUR,
                "acrilico" => so::ACCENT_ACRYLIC,
                _ => so::ACCENT_NONE,
            };
            so::set_accent(h, effect, 0x0100_0000);
            so::round_corners(h, true);
            let gone = self.hidden_amount >= 1.0;
            let cur = so::window_rect(h);
            let visible = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(h).as_bool() };
            if gone && visible {
                so::show_window(h, false);
            } else if !gone && (cur != rect || !visible) {
                so::place_window(h, rect);
            }
        }

        // acciones
        for (i, what) in events {
            let item = &items[i];
            match what {
                "click" => self.activate(item, &slots[i], rect, vertical, scale),
                "middle" if item.kind == Kind::App => vw::launch(&item.key),
                "menu" => self.menu(cfg, item),
                "drag" => self.dragging = Some(item.key.clone()),
                _ => {}
            }
        }
        if let (Some(key), Some(t)) = (self.dragging.clone(), drag_target) {
            let mut pins = cfg.pinned().unwrap_or_default();
            if let (Some(a), Some(b)) = (pins.iter().position(|k| *k == key), pins.iter().position(|k| *k == items[t].key)) {
                if a != b {
                    let k = pins.remove(a);
                    pins.insert(b, k);
                    cfg.set("fijadas", Value::Array(pins.into_iter().map(Value::String).collect()));
                }
            }
        }
        if released_drag {
            self.dragging = None;
        }

        // vistas previas al pasar el mouse
        self.update_preview(ctx, cfg, &items, &slots, hovered, rect, vertical, scale, theme, &icons);

        // fotogramas solo mientras se mueve o tiene el cursor encima; si no, cuando venza algún plazo
        let busy = animating || hovered.is_some() || self.preview.is_some() || self.dragging.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(30));
        } else {
            let now = Instant::now();
            let mut wait = Duration::from_secs(4); // papelera
            if let Some(t) = self.peek_until.filter(|t| *t > now) {
                wait = wait.min(t - now + Duration::from_millis(10));
            }
            let since = self.last_inside.elapsed();
            if since < Duration::from_millis(400) {
                wait = wait.min(Duration::from_millis(410) - since);
            }
            ctx.request_repaint_after(wait);
        }
        // escondido: el borde de la pantalla lo despierta
        let watch = if cfg.str("dock_modo") == "fijo" || self.hidden_amount <= 0.0 { 0 }
                    else if vertical { 1 } else { 2 };
        crate::avisos::watch_edge(watch, (40.0 * scale) as i32);
    }

    fn item_anchor(slot: &(f32, f32), dock: RECT, vertical: bool, scale: f32) -> RECT {
        let (pos, cell) = (slot.0 * scale, slot.1 * scale);
        if vertical {
            let top = dock.top + pos as i32;
            RECT { left: dock.left, top, right: dock.right, bottom: top + cell as i32 }
        } else {
            let left = dock.left + pos as i32;
            RECT { left, top: dock.top, right: left + cell as i32, bottom: dock.bottom }
        }
    }

    fn activate(&mut self, item: &Item, slot: &(f32, f32), dock: RECT, vertical: bool, scale: f32) {
        match item.kind {
            Kind::Trash => {
                self.preview = None;
                vw::launch(TRASH);
            }
            Kind::Grid => self.requests.push(DockRequest::Apps), // la barra decide: menú Inicio o Actividades
            Kind::App if item.windows.is_empty() => {
                self.preview = None;
                vw::launch(&item.key);
            }
            Kind::App if item.windows.len() > 1 => {
                if self.preview.as_ref().is_some_and(|p| p.key == item.key) {
                    self.preview = None;
                } else {
                    self.open_preview(item, Self::item_anchor(slot, dock, vertical, scale));
                }
            }
            Kind::App => {
                self.preview = None;
                let h = item.windows[0].0;
                if vw::foreground_window() == h && !vw::is_minimized(h) {
                    vw::minimize(h);
                } else {
                    vw::activate(h);
                }
            }
        }
    }

    fn menu(&mut self, cfg: &mut Config, item: &Item) {
        self.preview = None;
        let Some(owner) = self.hwnd else { return };
        self.menu_open = true;
        match item.kind {
            Kind::Trash => {
                if let Some(i) = so::popup_menu(owner, &["Abrir", "Vaciar papelera"]) {
                    if i == 0 { vw::launch(TRASH) } else { vw::empty_trash() }
                }
            }
            Kind::Grid => match so::popup_menu(owner, &["Agregar o quitar aplicaciones", "Configuración"]) {
                Some(0) => self.requests.push(DockRequest::DockApps),
                Some(1) => self.requests.push(DockRequest::Settings),
                _ => {}
            },
            Kind::App => {
                let mut rows: Vec<String> = item.windows.iter().map(|(_, t)| {
                    if t.chars().count() < 42 { t.clone() } else { t.chars().take(40).collect::<String>() + "…" }
                }).collect();
                let nw = rows.len();
                if nw > 0 {
                    rows.push(String::new());
                }
                let first = rows.len();
                rows.push(if item.windows.is_empty() { "Abrir".into() } else { "Nueva ventana".into() });
                rows.push(if item.pinned { "Quitar del dock".into() } else { "Fijar en el dock".into() });
                if nw > 0 {
                    rows.push(String::new());
                    rows.push(if nw == 1 { "Cerrar".into() } else { format!("Cerrar {nw} ventanas") });
                }
                rows.push(String::new());
                let more = rows.len();
                rows.push("Agregar o quitar aplicaciones".into());
                let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
                match so::popup_menu(owner, &refs) {
                    Some(i) if i < nw => vw::activate(item.windows[i].0),
                    Some(i) if i == first => vw::launch(&item.key),
                    Some(i) if i == first + 1 => self.toggle_pin(cfg, &item.key),
                    Some(i) if i == first + 3 && nw > 0 => item.windows.iter().for_each(|(h, _)| vw::close_window(*h)),
                    Some(i) if i == more => self.requests.push(DockRequest::DockApps),
                    _ => {}
                }
            }
        }
        self.menu_open = false;
    }

    // ---- vistas previas
    fn open_preview(&mut self, item: &Item, anchor: RECT) {
        self.preview = Some(Preview {
            key: item.key.clone(),
            windows: item.windows.clone(),
            anchor,
            hwnd: None,
            thumbs: Vec::new(),
            thumbs_for: None,
        });
        self.leave_since = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn update_preview(&mut self, ctx: &egui::Context, cfg: &Config, items: &[Item], slots: &[(f32, f32)],
                      hovered: Option<usize>, dock: RECT, vertical: bool, scale: f32, theme: &Theme,
                      icons: &[Option<TextureHandle>]) {
        // cuándo se abre, se cambia o se cierra
        let hovered_app = hovered.filter(|&i| items[i].kind == Kind::App && !items[i].windows.is_empty()
                                          && self.dragging.is_none());
        match hovered_app {
            Some(i) => {
                self.leave_since = None;
                let item = &items[i];
                let anchor = Self::item_anchor(&slots[i], dock, vertical, scale);
                if self.preview.as_ref().is_some_and(|p| p.key != item.key) {
                    self.open_preview(item, anchor); // ya hay una abierta: se cambia al instante
                } else if self.preview.is_none() {
                    match &self.hover_since {
                        Some((k, t)) if *k == item.key => {
                            if t.elapsed() >= Duration::from_millis(450) {
                                self.open_preview(item, anchor);
                            }
                        }
                        _ => self.hover_since = Some((item.key.clone(), Instant::now())),
                    }
                }
            }
            None => {
                self.hover_since = None;
                if let Some(p) = &self.preview {
                    let over = p.hwnd.is_some_and(|h| {
                        let r = so::window_rect(h);
                        let mut pt = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut pt);
                        }
                        pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
                    });
                    if over {
                        self.leave_since = None;
                    } else if self.leave_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(300) {
                        self.preview = None;
                    }
                }
            }
        }
        let Some(p) = self.preview.as_mut() else { return };
        // las ventanas pudieron cambiar (una se cerró, otra se abrió)
        if let Some(item) = items.iter().find(|i| i.key == p.key) {
            if item.windows.is_empty() {
                self.preview = None;
                return;
            }
            if item.windows.iter().map(|w| w.0).ne(p.windows.iter().map(|w| w.0)) {
                p.windows = item.windows.clone();
                p.thumbs_for = None;
            } else {
                p.windows = item.windows.clone(); // títulos nuevos
            }
        }
        let icon = items.iter().position(|i| i.key == p.key).and_then(|i| icons[i].clone());

        // tamaño y posición, junto al icono y hacia dentro de la pantalla
        let (gap, pad) = (6.0, 8.0);
        let (sw, sh) = so::screen_size();
        let per_row = ((sw as f32 / scale - 40.0) / (CARD_W + gap)).floor().max(1.0) as usize;
        let per_row = per_row.min(p.windows.len());
        let rows = p.windows.len().div_ceil(per_row);
        let w = 2.0 * pad + per_row as f32 * CARD_W + (per_row as f32 - 1.0) * gap;
        let h = 2.0 * pad + rows as f32 * (CARD_H + CAPTION) + (rows as f32 - 1.0) * gap;
        let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
        let a = p.anchor;
        let (mut x, mut y) = if vertical {
            (dock.right + (8.0 * scale) as i32, (a.top + a.bottom) / 2 - ph / 2)
        } else {
            ((a.left + a.right) / 2 - pw / 2, dock.top - (8.0 * scale) as i32 - ph)
        };
        x = x.clamp(4, (sw - 4 - pw).max(4));
        y = y.clamp((40.0 * scale) as i32 + 4, (sh - 4 - ph).max(4));
        let want = RECT { left: x, top: y, right: x + pw, bottom: y + ph };

        let mut card_rects: Vec<Rect> = Vec::new();
        let mut actions: Vec<(HWND, bool)> = Vec::new(); // (ventana, cerrar)
        let builder = ViewportBuilder::default()
            .with_title(PREVIEW_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        let bg = theme.background(cfg, cfg.int("opacidad_paneles"));
        let windows = p.windows.clone();
        ctx.show_viewport_immediate(ViewportId::from_hash_of("vista previa"), builder, |ui, _| {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, bg);
            for (i, (hwnd, title)) in windows.iter().enumerate() {
                let (r, c) = (i / per_row, i % per_row);
                let card = Rect::from_min_size(
                    full.min + vec2(pad + c as f32 * (CARD_W + gap), pad + r as f32 * (CARD_H + CAPTION + gap)),
                    vec2(CARD_W, CARD_H + CAPTION));
                card_rects.push(card.translate(-full.min.to_vec2()));
                let resp = ui.interact(card, ui.scope_id().with(("tarjeta", i)), Sense::click());
                let painter = ui.painter_at(card);
                let close = Rect::from_min_size(pos2(card.right() - 28.0, card.top() + 3.0), vec2(24.0, 24.0));
                if resp.hovered() {
                    painter.rect_filled(card, 10.0, theme.a(34));
                }
                let mut tx = card.left() + 10.0;
                if let Some(tex) = &icon {
                    painter.image(tex.id(), Rect::from_min_size(pos2(tx, card.top() + 7.0), vec2(16.0, 16.0)),
                                  Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    tx += 24.0;
                }
                let right = if resp.hovered() { close.left() - 4.0 } else { card.right() - 10.0 };
                let font = text_font(9.0, false);
                let mut t = title.clone();
                while t.chars().count() > 1
                    && ui.painter().layout_no_wrap(t.clone(), font.clone(), Color32::WHITE).size().x > right - tx {
                    let mut cs: Vec<char> = t.trim_end_matches('…').chars().collect();
                    cs.pop();
                    t = cs.into_iter().collect::<String>() + "…";
                }
                painter.text(pos2(tx, card.top() + CAPTION / 2.0), Align2::LEFT_CENTER, t, font, theme.fg);
                if resp.hovered() {
                    painter.text(close.center(), Align2::CENTER_CENTER, '\u{E8BB}', icon_font(8.0), theme.fg);
                }
                if vw::is_minimized(*hwnd) {
                    // Windows no dibuja las minimizadas: se muestra el icono en grande
                    let area = Rect::from_min_size(pos2(card.left() + 8.0, card.top() + CAPTION), vec2(CARD_W - 16.0, CARD_H - 8.0));
                    painter.rect_filled(area, 8.0, theme.a(16));
                    if let Some(tex) = &icon {
                        painter.image(tex.id(), Rect::from_center_size(area.center(), vec2(48.0, 48.0)),
                                      Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                }
                let on_close = ui.ctx().pointer_latest_pos().is_some_and(|pt| close.contains(pt));
                if resp.middle_clicked() || (resp.clicked() && on_close) {
                    actions.push((*hwnd, true));
                } else if resp.clicked() {
                    actions.push((*hwnd, false));
                }
            }
        });

        if p.hwnd.is_none_or(|h| !vw::is_window(h)) {
            p.hwnd = so::own_window(PREVIEW_TITLE);
            p.thumbs_for = None;
            if let Some(h) = p.hwnd {
                so::make_tool_window(h);
                so::set_accent(h, match cfg.str("efecto") {
                    "blur" => so::ACCENT_BLUR,
                    "acrilico" => so::ACCENT_ACRYLIC,
                    _ => so::ACCENT_NONE,
                }, 0x0100_0000);
                so::round_corners(h, true);
            }
        }
        let Some(ph_wnd) = p.hwnd else { return };
        if so::window_rect(ph_wnd) != want {
            so::place_window(ph_wnd, want);
            p.thumbs_for = None;
        }
        // miniaturas en vivo de DWM, con la proporción de cada ventana
        if p.thumbs_for != Some(ph_wnd) && card_rects.len() == p.windows.len() {
            p.thumbs.clear();
            for ((src, _), card) in p.windows.iter().zip(&card_rects) {
                if vw::is_minimized(*src) {
                    continue;
                }
                let Some(t) = Thumbnail::new(ph_wnd, *src) else { continue };
                let wr = so::window_rect(*src);
                let (ww, wh) = ((wr.right - wr.left).max(1) as f32, (wr.bottom - wr.top).max(1) as f32);
                let bw = (CARD_W - 16.0) * scale;
                let bh = (CARD_H - 8.0) * scale;
                let k = (bw / ww).min(bh / wh);
                let (tw, th) = (ww * k, wh * k);
                let bx = (card.left() + 8.0) * scale + (bw - tw) / 2.0;
                let by = (card.top() + CAPTION) * scale + (bh - th) / 2.0;
                t.place(RECT { left: bx as i32, top: by as i32, right: (bx + tw) as i32, bottom: (by + th) as i32 });
                p.thumbs.push((*src, t));
            }
            p.thumbs_for = Some(ph_wnd);
        }
        for (h, close) in actions {
            if close {
                vw::close_window(h);
            } else {
                self.preview = None;
                vw::activate(h);
            }
        }
    }

    /// (clave, ventanas, exe) de la app que reproduce música, a partir de su AUMID.
    pub fn media_app(&self, aumid: &str) -> (String, Vec<(HWND, String)>, String) {
        let key = self.windows.resolve(aumid);
        let wins = self.groups.iter().find(|(k, _)| *k == key).map(|(_, w)| w.clone()).unwrap_or_default();
        let exe = self.windows.exe(&key).map(String::from)
            .unwrap_or_else(|| if aumid.to_lowercase().ends_with(".exe") { aumid.to_string() } else { String::new() });
        (key, wins, exe)
    }

    pub fn app_name(&self, key: &str, wins: &[(HWND, String)]) -> String {
        self.name(&Item { key: key.to_string(), kind: Kind::App, windows: wins.to_vec(), pinned: false })
    }

    pub fn shutdown(&mut self) {
        self.preview = None;
        if let Some(mut ab) = self.appbar.take() {
            ab.remove();
        }
        if let Some(h) = self.hwnd {
            so::show_window(h, false);
        }
    }
}

fn draw_windows_logo(p: &egui::Painter, c: Pos2, size: f32, t: &Theme) {
    let (q, gap) = (size * 0.48, size * 0.02);
    for i in 0..4 {
        let x = if i % 2 == 1 { c.x + gap } else { c.x - q - gap };
        let y = if i > 1 { c.y + gap } else { c.y - q - gap };
        let col = if t.mono { t.fg } else { Color32::from_rgb(0x3a, 0xa8, 0xf0) };
        p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(q, q)), 1.0, col);
    }
}

/// Versión de un solo color: el brillo del icono original pasa a ser transparencia,
/// así se conserva el dibujo interior en lugar de quedar una mancha (como mono_pixmap en Python).
pub fn mono_image(image: &ColorImage, color: Color32) -> ColorImage {
    let px = image.pixels();
    let lum: Vec<(f32, f32)> = px.iter().map(|c| {
        let a = c.a() as f32 / 255.0;
        let l: f32 = if a > 0.0 { (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0 / a } else { 0.0 };
        (a, l.min(1.0))
    }).collect();
    let mut solid: Vec<f32> = lum.iter().filter(|(a, _)| *a > 0.5).map(|(_, l)| *l).collect();
    solid.sort_by(|a, b| a.total_cmp(b));
    let (lo, hi) = if solid.is_empty() { (0.0, 1.0) } else {
        (solid[solid.len() * 3 / 100], solid[(solid.len() * 97 / 100).min(solid.len() - 1)])
    };
    let light = color.r() as u32 + color.g() as u32 + color.b() as u32 > 384;
    let out = lum.iter().map(|(a, l)| {
        let mut alpha = *a;
        if hi - lo > 0.15 {
            let v = ((l - lo) / (hi - lo)).clamp(0.0, 1.0);
            alpha *= 0.18 + 0.82 * if light { v } else { 1.0 - v };
        }
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (alpha * 255.0) as u8)
    }).collect::<Vec<Color32>>();
    let mut res = image.clone();
    res.pixels_mut().copy_from_slice(&out);
    res
}
