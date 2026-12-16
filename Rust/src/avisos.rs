//! Avisos de Windows para que la barra solo se redibuje cuando algo cambia, en lugar de hacerlo
//! varias veces por segundo por si acaso: ventana activa, ventanas que se abren, cierran,
//! minimizan o se mueven, y el cursor en el borde de la pantalla cuando el dock está escondido.
//!
//! Autor: Bryan Magos

use crate::bandeja::{self, Service};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU8, AtomicU32, Ordering::SeqCst};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Algo cambió en la lista de ventanas o en la ventana activa.
static CHANGED: AtomicBool = AtomicBool::new(true);
/// Una ventana conocida (o la activa) se movió o cambió de tamaño.
static MOVED: AtomicBool = AtomicBool::new(false);
/// Ventanas que muestra el dock: sus cambios interesan aunque no sean la activa.
static KNOWN: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Borde que despierta al dock escondido: 0 ninguno, 1 izquierda, 2 abajo.
static EDGE: AtomicU8 = AtomicU8::new(0);
static EDGE_MIN_Y: AtomicI32 = AtomicI32::new(0);
static EDGE_HIT: AtomicBool = AtomicBool::new(false);
static PID: AtomicU32 = AtomicU32::new(0);
static HOOKS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static TIMER: AtomicIsize = AtomicIsize::new(0);

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WINEVENT_SKIPOWNPROCESS: u32 = 2;

pub fn start(s: &mut Service) {
    if !s.running() {
        s.start_with("avisos", setup, teardown);
    }
}

/// ¿Cambió algo en las ventanas desde la última vez? (lo consume quien pregunta)
pub fn take_changed() -> bool {
    CHANGED.swap(false, SeqCst)
}

pub fn take_moved() -> bool {
    MOVED.swap(false, SeqCst)
}

/// El dock avisa de qué ventanas está mostrando.
pub fn set_known(hwnds: impl Iterator<Item = HWND>) {
    *KNOWN.lock().unwrap() = Some(hwnds.map(|h| h.0 as isize).collect());
}

/// El dock escondido pide que lo despierten cuando el cursor llegue a su borde.
/// `edge`: 0 nada, 1 borde izquierdo (por debajo de `min_y`), 2 borde inferior.
pub fn watch_edge(edge: u8, min_y: i32) {
    EDGE.store(edge, SeqCst);
    EDGE_MIN_Y.store(min_y, SeqCst);
}

fn setup(_tid: u32) -> bool {
    PID.store(std::process::id(), SeqCst);
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    ];
    let mut hooks = HOOKS.lock().unwrap();
    for (a, b) in ranges {
        let h = unsafe {
            SetWinEventHook(a, b, None, Some(event_proc), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        };
        if !h.is_invalid() {
            hooks.push(h.0 as isize);
        }
    }
    // el cursor solo se mira si el dock está escondido, y es una comprobación muy barata
    let t = unsafe { SetTimer(None, 0, 60, Some(edge_timer)) };
    TIMER.store(t as isize, SeqCst);
    !hooks.is_empty()
}

fn teardown() {
    for h in HOOKS.lock().unwrap().drain(..) {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(h as *mut _));
        }
    }
    let t = TIMER.swap(0, SeqCst);
    if t != 0 {
        unsafe {
            let _ = KillTimer(None, t as usize);
        }
    }
}

fn is_known(h: HWND) -> bool {
    KNOWN.lock().unwrap().as_ref().is_some_and(|k| k.contains(&(h.0 as isize)))
}

/// Ventana de aplicación de primer nivel (las que puede mostrar el dock).
fn is_app_window(h: HWND) -> bool {
    unsafe {
        if GetAncestor(h, GA_ROOT) != h || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        ex & WS_EX_TOOLWINDOW.0 == 0 || ex & WS_EX_APPWINDOW.0 != 0
    }
}

unsafe extern "system" fn event_proc(_hook: HWINEVENTHOOK, event: u32, h: HWND, obj: i32, child: i32, _tid: u32, _t: u32) {
    if obj != 0 || child != 0 || h.is_invalid() {
        return; // solo ventanas enteras (OBJID_WINDOW), no sus partes
    }
    match event {
        EVENT_SYSTEM_FOREGROUND => {
            CHANGED.store(true, SeqCst);
            bandeja::wake();
        }
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND | EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => {
            if is_known(h) || bandeja::is_taskbar(h) {
                CHANGED.store(true, SeqCst);
                bandeja::wake();
            }
        }
        EVENT_OBJECT_CREATE | EVENT_OBJECT_SHOW => {
            if bandeja::is_taskbar(h) || (unsafe { IsWindowVisible(h).as_bool() } && is_app_window(h)) {
                CHANGED.store(true, SeqCst);
                bandeja::wake();
            }
        }
        EVENT_OBJECT_LOCATIONCHANGE | EVENT_SYSTEM_MOVESIZEEND => {
            if is_known(h) || h == unsafe { GetForegroundWindow() } {
                MOVED.store(true, SeqCst);
                // al arrastrar una ventana llegan muchos: basta con unos pocos fotogramas por segundo
                bandeja::wake_after(Duration::from_millis(80));
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn edge_timer(_h: HWND, _m: u32, _id: usize, _t: u32) {
    let edge = EDGE.load(SeqCst);
    if edge == 0 {
        EDGE_HIT.store(false, SeqCst);
        return;
    }
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let hit = match edge {
        1 => pt.x <= 0 && pt.y > EDGE_MIN_Y.load(SeqCst),
        _ => pt.y >= unsafe { GetSystemMetrics(SM_CYSCREEN) } - 1,
    };
    if hit && !EDGE_HIT.swap(true, SeqCst) {
        bandeja::wake();
    } else if !hit {
        EDGE_HIT.store(false, SeqCst);
    }
}
