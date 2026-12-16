//! Vista de Actividades (como actividades.py): buscador, escritorios, ventanas en miniatura y
//! cuadrícula de aplicaciones.

use crate::barra::{Theme, icon_font, text_font};
use crate::dock::Dock;
use crate::paneles::{self, I_CLOSE, accent, segment};
use crate::sistema as so;
use crate::ventanas::{self as vw, Thumbnail};
use eframe::egui::{self, Align2, Color32, CornerRadius, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, SetWindowLongPtrW,
                                              WS_EX_NOACTIVATE};

const TITLE: &str = "BarraSuperiorUbuntu actividades";
const CAPTION: f32 = 34.0;
const GAP: f32 = 22.0;
const CELL: Pos2 = pos2(146.0, 136.0);

#[derive(Default)]
pub struct Overview {
    pub open: bool,
    pub want_apps: bool,
    hwnd: Option<HWND>,
    was_fg: bool,
    opened: Option<Instant>,
    search: String,
    focus: bool,
    current: usize,
    thumbs: Vec<Thumbnail>,
    thumbs_key: Vec<isize>,
}

enum Act {
    Close,
    Pick(HWND),
    CloseWindow(HWND),
    Launch(String),
    Desk(usize),
    NewDesk,
    CloseDesk,
}

impl Overview {
    /// Abre o cierra; si estaba abierta en la otra página, cambia de página.
    pub fn toggle(&mut self, apps: bool) {
        if self.open && self.want_apps == apps {
            self.close();
            return;
        }
        self.open = true;
        self.want_apps = apps;
        self.search.clear();
        self.focus = true;
        self.current = 0;
        self.was_fg = false;
        self.opened = Some(Instant::now());
        self.thumbs.clear();
        self.thumbs_key.clear();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hwnd = None;
        self.thumbs.clear();
        self.thumbs_key.clear();
    }

    /// bar: rectángulo de la barra en píxeles físicos.
    pub fn show(&mut self, ctx: &egui::Context, theme: &Theme, dock: &mut Dock, bar: RECT, scale: f32, bg: Color32) {
        if !self.open {
            return;
        }
        if let Some(h) = self.hwnd {
            let fg = unsafe { GetForegroundWindow() };
            if fg == h {
                self.was_fg = true;
            } else if self.was_fg && !fg.is_invalid() && Some(fg) != dock_window(dock) {
                self.close();
                return;
            }
        }
        let (sw, sh) = so::screen_size();
        let want = RECT { left: 0, top: bar.bottom, right: sw, bottom: sh };
        let size = vec2((want.right - want.left) as f32 / scale, (want.bottom - want.top) as f32 / scale);
        let mut t = theme.clone();
        t.ink("original");
        let mut acts = Vec::new();
        let mut thumb_rects: Vec<(HWND, Rect)> = Vec::new();
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        let groups = dock.groups.clone();
        let apps: Vec<(String, String)> = dock.apps.iter().map(|a| (a.name.clone(), a.id.clone())).collect();
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("actividades"), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            let full = Rect::from_min_size(Pos2::ZERO, size);
            ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, bg);
            // clic en un hueco: cerrar (se registra primero para que todo lo demás tenga prioridad)
            if ui.interact(full, ui.scope_id().with("fondo"), Sense::click()).clicked() {
                acts.push(Act::Close);
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                acts.push(Act::Close);
            }
            let inner = Rect::from_min_max(pos2(90.0, 20.0), pos2(size.x - 90.0, size.y - 24.0));

            // -- buscador
            let er = Rect::from_center_size(pos2(size.x / 2.0, inner.top() + 18.0), vec2(420.0, 36.0));
            let edit_id = ui.scope_id().with("buscar app");
            let focused = vctx.memory(|m| m.has_focus(edit_id));
            ui.painter().rect(er, 18.0, t.a(26), Stroke::new(1.0, if focused { accent(&t) } else { t.a(34) }), StrokeKind::Inside);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(er.shrink2(vec2(18.0, 8.0))));
            let before = self.search.clone();
            let resp = child.add(egui::TextEdit::singleline(&mut self.search).id(edit_id).frame(egui::Frame::NONE)
                .font(text_font(10.0, false)).text_color(t.fg).hint_text("Escribe para buscar").desired_width(f32::INFINITY));
            if self.focus {
                resp.request_focus();
                self.focus = false;
            }
            if self.search != before {
                self.current = 0;
            }

            // -- escritorios
            let (n, cur) = so::desktops();
            let mut labels: Vec<(String, bool)> = (0..n).map(|i| (format!("Escritorio {}", i + 1), i == cur)).collect();
            labels.push(("+".into(), false));
            if n > 1 {
                labels.push(("Cerrar actual".into(), false));
            }
            let widths: Vec<f32> = labels.iter().map(|(s, _)| {
                ui.painter().layout_no_wrap(s.clone(), text_font(9.0, false), Color32::WHITE).size().x + 26.0
            }).collect();
            let total: f32 = widths.iter().sum::<f32>() + 6.0 * (labels.len() - 1) as f32;
            let mut x = size.x / 2.0 - total / 2.0;
            let dy = er.bottom() + 14.0;
            for (i, ((s, on), w)) in labels.iter().zip(&widths).enumerate() {
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, dy), vec2(*w, 30.0))));
                let r = segment(&mut c, &t, s, *on, *w);
                let r = if s == "+" { r.on_hover_text("Nuevo escritorio") } else { r };
                if r.clicked() {
                    acts.push(if i < n { Act::Desk(i) } else if s == "+" { Act::NewDesk } else { Act::CloseDesk });
                }
                x += w + 6.0;
            }
            let page = Rect::from_min_max(pos2(inner.left(), dy + 30.0 + 14.0), inner.max);

            let query = self.search.trim().to_lowercase();
            if query.is_empty() && !self.want_apps {
                // -- ventanas
                let wins: Vec<(String, HWND, String)> = groups.iter()
                    .flat_map(|(k, ws)| ws.iter().map(move |(h, ti)| (k.clone(), *h, ti.clone()))).collect();
                if wins.is_empty() {
                    ui.painter().text(page.center(), Align2::CENTER_CENTER, "No hay ventanas abiertas en este escritorio",
                                      text_font(13.0, false), t.a(170));
                }
                let sizes: Vec<(f32, f32, bool)> = wins.iter().map(|(_, h, _)| {
                    let r = so::window_rect(*h);
                    let (w, hh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
                    let mini = vw::is_minimized(*h) || w < 50.0 || hh < 50.0;
                    if mini { (320.0, 200.0, true) } else { (w / scale, hh / scale, false) }
                }).collect();
                let (pw, ph) = (page.width(), page.height());
                let mut best: Option<(f32, usize, f32, f32)> = None;
                for cols in 1..=wins.len() {
                    let rows = wins.len().div_ceil(cols);
                    let cw = (pw - GAP * (cols as f32 + 1.0)) / cols as f32;
                    let ch = (ph - GAP * (rows as f32 + 1.0)) / rows as f32 - CAPTION;
                    if cw > 60.0 && ch > 40.0 {
                        let score: f32 = sizes.iter().map(|(w, h, _)| (cw / w).min(ch / h).min(0.8)).sum();
                        if best.is_none_or(|b| score > b.0) {
                            best = Some((score, cols, cw, ch));
                        }
                    }
                }
                if let Some((_, cols, cw, ch)) = best {
                    for (i, ((key, hwnd, title), (w, h, mini))) in wins.iter().zip(&sizes).enumerate() {
                        let (r, c) = (i / cols, i % cols);
                        let in_row = cols.min(wins.len() - r * cols) as f32;
                        let left = (pw - in_row * cw - (in_row - 1.0) * GAP) / 2.0;
                        let k = (cw / w).min(ch / h).min(0.8);
                        let (tw, th) = ((w * k).max(150.0), h * k);
                        let x = page.left() + left + c as f32 * (cw + GAP) + (cw - tw) / 2.0;
                        let y = page.top() + GAP + r as f32 * (ch + CAPTION + GAP) + (ch - th) / 2.0;
                        let tile = Rect::from_min_size(pos2(x, y), vec2(tw, th + CAPTION));
                        let resp = ui.interact(tile, ui.scope_id().with(("ventana", hwnd.0 as isize)), Sense::click());
                        let frame = Rect::from_min_size(tile.min + vec2(1.5, 1.5), vec2(tw - 3.0, th - 1.0));
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_stroke(frame, 8.0, Stroke::new(3.0, accent(&t)), StrokeKind::Middle);
                        }
                        let icon = dock.icon(&vctx, key, None);
                        if *mini {
                            p.rect_filled(frame.shrink(4.0), 8.0, t.a(24));
                            if let Some(tex) = &icon {
                                let ir = Rect::from_center_size(frame.center(), vec2(56.0, 56.0));
                                p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                            }
                        } else {
                            let tx = x + (tw - w * k) / 2.0;
                            thumb_rects.push((*hwnd, Rect::from_min_size(pos2(tx + 5.0, y + 5.0), vec2(w * k - 10.0, th - 9.0))));
                        }
                        let cy = tile.bottom() - CAPTION + 4.0;
                        if let Some(tex) = &icon {
                            let ir = Rect::from_min_size(pos2(x + 6.0, cy + 4.0), vec2(20.0, 20.0));
                            p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                        }
                        let shown = crate::musica::elide(p, title, &text_font(10.0, false), tw - 34.0 - 38.0);
                        p.text(pos2(x + 32.0, cy + 14.0), Align2::LEFT_CENTER, shown, text_font(10.0, false), t.fg);
                        let close_r = Rect::from_min_size(pos2(tile.right() - 34.0, cy), vec2(30.0, 28.0));
                        if resp.hovered() {
                            p.text(close_r.center(), Align2::CENTER_CENTER, I_CLOSE, icon_font(9.0), t.fg);
                        }
                        let on_close = resp.interact_pointer_pos().is_some_and(|q| close_r.contains(q));
                        if resp.middle_clicked() || (resp.clicked() && on_close) {
                            acts.push(Act::CloseWindow(*hwnd));
                        } else if resp.clicked() {
                            acts.push(Act::Pick(*hwnd));
                        }
                    }
                }
            } else {
                // -- aplicaciones
                let shown: Vec<&(String, String)> = apps.iter().filter(|(n, _)| query.is_empty() || n.to_lowercase().contains(&query)).collect();
                let cols = ((page.width() / CELL.x).floor() as usize).max(1);
                // las flechas mueven la selección sin salir del buscador
                let step = ui.input_mut(|i| {
                    if i.consume_key(Modifiers::NONE, Key::ArrowDown) { cols as isize }
                    else if i.consume_key(Modifiers::NONE, Key::ArrowUp) { -(cols as isize) }
                    else if i.consume_key(Modifiers::SHIFT, Key::Tab) { -1 }
                    else if i.consume_key(Modifiers::NONE, Key::Tab) { 1 }
                    else if i.consume_key(Modifiers::NONE, Key::ArrowRight) && !focused { 1 }
                    else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) && !focused { -1 }
                    else { 0 }
                });
                if step != 0 && !shown.is_empty() {
                    self.current = (self.current as isize + step).clamp(0, shown.len() as isize - 1) as usize;
                }
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                    if let Some((_, id)) = shown.get(self.current) {
                        acts.push(Act::Launch(id.clone()));
                    }
                }
                let grid_w = cols as f32 * CELL.x;
                let area = Rect::from_min_size(pos2(page.center().x - grid_w / 2.0, page.top()), vec2(grid_w, page.height()));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
                let rows = shown.len().div_ceil(cols);
                egui::ScrollArea::vertical().id_salt("apps").auto_shrink([false, false])
                    .show_rows(&mut child, CELL.y, rows, |ui, range| {
                        for row in range {
                            let (rr, _) = ui.allocate_exact_size(vec2(grid_w, CELL.y), Sense::hover());
                            for c in 0..cols {
                                let i = row * cols + c;
                                let Some((name, id)) = shown.get(i) else { break };
                                let cell = Rect::from_min_size(pos2(rr.left() + c as f32 * CELL.x, rr.top()), vec2(138.0, 130.0));
                                let resp = ui.interact(cell, ui.scope_id().with(("app", id.as_str())), Sense::click());
                                let sel = !query.is_empty() && i == self.current;
                                if sel {
                                    ui.painter().rect_filled(cell, 12.0, t.a(40));
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(cell, 12.0, t.a(24));
                                }
                                if let Some(tex) = dock.icon(&vctx, id, None) {
                                    let ir = Rect::from_center_size(pos2(cell.center().x, cell.top() + 44.0), vec2(64.0, 64.0));
                                    ui.painter().image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                let job = egui::text::LayoutJob::simple(name.to_string(), text_font(9.5, false), t.fg, cell.width() - 12.0);
                                let mut job = job;
                                job.halign = egui::Align::Center;
                                job.wrap.max_rows = 2;
                                let g = ui.painter().layout_job(job);
                                ui.painter().galley(pos2(cell.center().x, cell.top() + 84.0), g, t.fg);
                                if resp.on_hover_text(name.as_str()).clicked() {
                                    acts.push(Act::Launch(id.clone()));
                                }
                            }
                        }
                    });
            }
        });

        // -- la ventana
        if self.hwnd.is_none_or(|h| !vw::is_window(h)) {
            self.hwnd = so::own_window(TITLE);
            if let Some(h) = self.hwnd {
                so::make_tool_window(h);
                unsafe {
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE.0 as isize);
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
                }
                so::set_accent(h, so::ACCENT_BLUR, 0x0100_0000);
                so::place_window(h, want);
                so::force_foreground(h);
                dock.raise();
            }
        } else if let Some(h) = self.hwnd {
            if so::window_rect(h) != want {
                so::place_window(h, want);
                dock.raise();
            }
        }
        // -- miniaturas en vivo: se rehacen si cambian las ventanas o su sitio
        if let Some(h) = self.hwnd {
            let key: Vec<isize> = thumb_rects.iter()
                .flat_map(|(w, r)| [w.0 as isize, r.left() as isize, r.top() as isize, r.width() as isize, r.height() as isize])
                .collect();
            if key != self.thumbs_key {
                self.thumbs.clear();
                for (src, r) in &thumb_rects {
                    if let Some(th) = Thumbnail::new(h, *src) {
                        th.place(RECT {
                            left: (r.left() * scale).round() as i32, top: (r.top() * scale).round() as i32,
                            right: (r.right() * scale).round() as i32, bottom: (r.bottom() * scale).round() as i32,
                        });
                        self.thumbs.push(th);
                    }
                }
                self.thumbs_key = key;
            }
        }
        for a in acts {
            match a {
                Act::Close => self.close(),
                Act::Pick(h) => {
                    self.close();
                    vw::activate(h);
                }
                Act::CloseWindow(h) => vw::close_window(h),
                Act::Launch(id) => {
                    self.close();
                    vw::launch(&id);
                }
                Act::Desk(i) => {
                    self.close();
                    so::go_to_desktop(i);
                }
                Act::NewDesk => {
                    self.close();
                    so::new_desktop();
                }
                Act::CloseDesk => {
                    self.close();
                    so::close_desktop();
                }
            }
        }
        let _ = paneles::TITLE;
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

fn dock_window(_dock: &Dock) -> Option<HWND> {
    so::own_window(crate::dock::DOCK_TITLE)
}
