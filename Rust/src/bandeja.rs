//! Iconos de la bandeja del sistema, icono propio de la barra y tecla Windows (como bandeja.py).
//!
//! TrayHost crea una ventana "Shell_TrayWnd" por delante de la de Explorer. Las aplicaciones le
//! envían sus iconos; se guarda una copia y se reenvía todo a Explorer, que sigue funcionando igual.

use crate::sistema as so;
use eframe::egui::{self, ColorImage};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, Once, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, keybd_event};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const WM_MASK: u32 = 0x8001;
const MASK_KEY: u8 = 0xE8; // código de tecla sin asignar
const WM_NOTIFY_ICON: u32 = WM_APP + 1;
// Volumen, red, batería, ubicación: la barra ya los muestra por su cuenta
const OWN_GUIDS: [&str; 5] = [
    "73ae2078e323294282c1e41cb67d5b9c", "74ae2078e323294282c1e41cb67d5b9c", "75ae2078e323294282c1e41cb67d5b9c",
    "76ae2078e323294282c1e41cb67d5b9c", "77ae2078e323294282c1e41cb67d5b9c",
];

static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Para despertar a la barra cuando algo cambia en otro hilo.
pub fn set_context(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

pub(crate) fn wake() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Como wake(), pero dentro de un rato (varios avisos seguidos se juntan en un solo fotograma).
pub(crate) fn wake_after(d: Duration) {
    if let Some(c) = CTX.get() {
        c.request_repaint_after(d);
    }
}

/// ¿Es la barra de tareas de Explorer? (no la nuestra)
pub(crate) fn is_taskbar(h: HWND) -> bool {
    if h.0 as isize == TRAY_WINDOW.load(SeqCst) {
        return false;
    }
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n]) == "Shell_TrayWnd"
}

pub(crate) fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(Into::into).unwrap_or_default() }
}

// ---------------------------------------------------------------- hilo con bucle de mensajes
struct LoopThread {
    tid: u32,
    handle: Option<JoinHandle<()>>,
}

impl LoopThread {
    fn start(name: &str, setup: fn(u32) -> bool, teardown: fn()) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let handle = crate::spawn(name, move || unsafe {
            let tid = GetCurrentThreadId();
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // crea la cola de mensajes
            let ok = setup(tid);
            let _ = tx.send(tid);
            if ok {
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    if msg.message == WM_MASK {
                        keybd_event(MASK_KEY, 0, KEYBD_EVENT_FLAGS(0), 0);
                        keybd_event(MASK_KEY, 0, KEYEVENTF_KEYUP, 0);
                    } else {
                        DispatchMessageW(&msg);
                    }
                }
            }
            teardown();
        });
        let tid = rx.recv_timeout(Duration::from_secs(3)).ok()?;
        Some(LoopThread { tid, handle: Some(handle) })
    }
}

impl Drop for LoopThread {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Un servicio que se enciende y apaga según la configuración.
#[derive(Default)]
pub struct Service(Option<LoopThread>);

impl Service {
    pub fn running(&self) -> bool {
        self.0.is_some()
    }

    pub fn stop(&mut self) {
        self.0 = None;
    }

    /// Hilo con su propia ventana o gancho: setup() lo prepara y teardown() lo deshace.
    pub fn start_with(&mut self, name: &str, setup: fn(u32) -> bool, teardown: fn()) {
        if self.0.is_none() {
            self.0 = LoopThread::start(name, setup, teardown);
        }
    }
}

// ---------------------------------------------------------------- iconos de bandeja
#[derive(Clone, PartialEq)]
pub struct TrayIcon {
    pub hwnd: isize,
    pub uid: u32,
    pub callback: u32,
    pub image: Option<Arc<ColorImage>>,
    pub stamp: u64, // cambia con cada imagen nueva
    pub tip: String,
    pub version: u32,
    pub hidden: bool,
    pub guid: String,
    pub exe: String,
    /// estable entre reinicios: su GUID o el programa (y el número, si tiene varios)
    pub id: String,
}

/// Ventana "Shell_TrayWnd" propia, si está activa (ver sistema::AppBar).
pub static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static ICONS: Mutex<Vec<(String, TrayIcon)>> = Mutex::new(Vec::new());
static PUBLISHED: Mutex<(u64, Vec<TrayIcon>)> = Mutex::new((0, Vec::new()));
static TICKS: AtomicU32 = AtomicU32::new(0);
static STAMP: AtomicU64 = AtomicU64::new(1);

/// (versión, iconos visibles); la versión cambia cada vez que cambia la lista.
pub fn icons() -> (u64, Vec<TrayIcon>) {
    PUBLISHED.lock().unwrap().clone()
}

pub fn start_tray(s: &mut Service) {
    if s.0.is_none() {
        s.0 = LoopThread::start("bandeja", host_setup, host_teardown);
    }
}

fn to_front(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
    }
}

/// Explorer vuelve a ponerse delante de vez en cuando: un temporizador del hilo de la bandeja
/// mira cada medio segundo si su barra está por encima de la nuestra. Se recorren solo las
/// ventanas que hay delante (pocas: la nuestra está casi arriba del todo).
fn keep_front() {
    let h = TRAY_WINDOW.load(SeqCst);
    if h == 0 {
        return;
    }
    let own = HWND(h as *mut c_void);
    let mut cur = own;
    for _ in 0..400 {
        match unsafe { GetWindow(cur, GW_HWNDPREV) } {
            Ok(prev) if !prev.is_invalid() => {
                if is_taskbar(prev) {
                    to_front(own);
                    return;
                }
                cur = prev;
            }
            _ => return,
        }
    }
}

fn host_setup(_tid: u32) -> bool {
    static CLASS: Once = Once::new();
    let inst = instance();
    unsafe {
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: inst,
                lpszClassName: w!("Shell_TrayWnd"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0x0800_0088), w!("Shell_TrayWnd"), w!(""), WINDOW_STYLE(0x8000_0000),
                                    0, 0, 0, 0, None, None, Some(inst), None) else {
            return false;
        };
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        to_front(h);
        SetTimer(Some(h), 1, 1000, None);
        SetTimer(Some(h), 2, 500, None);
        TICKS.store(0, SeqCst);
        ICONS.lock().unwrap().clear();
        TRAY_WINDOW.store(h.0 as isize, SeqCst);
    }
    true
}

fn host_teardown() {
    let h = TRAY_WINDOW.swap(0, SeqCst);
    if h != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(h as *mut c_void));
        }
    }
    ICONS.lock().unwrap().clear();
    emit();
}

#[repr(C)]
struct CopyData {
    kind: usize,
    size: u32,
    ptr: *const u8,
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA {
            let cd = &*(lp.0 as *const CopyData);
            let mut handled = false;
            if cd.kind == 1 && !cd.ptr.is_null() {
                handled = notify(std::slice::from_raw_parts(cd.ptr, cd.size as usize));
            }
            let mut res = 0usize;
            if let Some(tray) = crate::guardian::taskbar_hwnd() {
                SendMessageTimeoutW(tray, msg, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut res));
            }
            return LRESULT(if handled { 1 } else { res as isize });
        }
        if msg == WM_TIMER && wp.0 == 2 {
            keep_front();
            return LRESULT(0);
        }
        if msg == WM_TIMER {
            let t = TICKS.fetch_add(1, SeqCst) + 1;
            let empty = ICONS.lock().unwrap().is_empty();
            // con la barra de Windows ya quieta, pide a las aplicaciones que registren su icono
            if t == 3 || ((t == 8 || t == 20) && empty) {
                to_front(hwnd);
                let _ = SendNotifyMessageW(HWND(0xFFFF as *mut c_void), RegisterWindowMessageW(w!("TaskbarCreated")),
                                           WPARAM(0), LPARAM(0));
            }
            let dead = {
                let mut icons = ICONS.lock().unwrap();
                let before = icons.len();
                icons.retain(|(_, i)| IsWindow(Some(HWND(i.hwnd as *mut c_void))).as_bool());
                icons.len() != before
            };
            if dead {
                emit();
            }
            return LRESULT(0);
        }
        if msg == WM_COMMAND || (WM_USER..0x8000).contains(&msg) {
            if let Some(tray) = crate::guardian::taskbar_hwnd() {
                let _ = PostMessageW(Some(tray), msg, wp, lp);
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn rd(d: &[u8], off: usize) -> u32 {
    d.get(off..off + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0)
}

/// Interpreta un mensaje de Shell_NotifyIcon (estructura de 32 bits). true si se aceptó.
fn notify(d: &[u8]) -> bool {
    if d.len() < 32 || rd(d, 0) != 0x3475_3423 {
        return false;
    }
    let (op, hwnd, uid, flags, callback, hicon) = (rd(d, 4), rd(d, 12) as i32 as isize, rd(d, 16), rd(d, 20), rd(d, 24), rd(d, 28));
    let guid: String = if flags & 0x20 != 0 && d.len() >= 960 {
        d[944..960].iter().map(|b| format!("{b:02x}")).collect()
    } else {
        String::new()
    };
    if OWN_GUIDS.contains(&guid.as_str()) {
        return false;
    }
    let key = if guid.is_empty() { format!("{hwnd}:{uid}") } else { guid.clone() };
    let mut icons = ICONS.lock().unwrap();
    let pos = icons.iter().position(|(k, _)| *k == key);
    if op == 2 {
        // NIM_DELETE
        if let Some(i) = pos {
            icons.remove(i);
            drop(icons);
            emit();
        }
        return true;
    }
    if op == 4 {
        // NIM_SETVERSION
        if let Some(i) = pos {
            icons[i].1.version = rd(d, 808);
        }
        return pos.is_some();
    }
    if op > 1 || (pos.is_none() && hwnd == 0) {
        return false;
    }
    let i = pos.unwrap_or_else(|| {
        icons.push((key, TrayIcon {
            hwnd, uid, callback: 0, image: None, stamp: 0, tip: String::new(), version: 0, hidden: false,
            guid: guid.clone(), exe: owner(hwnd), id: String::new(),
        }));
        icons.len() - 1
    });
    let icon = &mut icons[i].1;
    let before = icon.clone();
    if hwnd != 0 {
        (icon.hwnd, icon.uid) = (hwnd, uid);
    }
    if flags & 1 != 0 {
        icon.callback = callback;
    }
    if flags & 2 != 0 && hicon != 0 {
        let h = HICON(hicon as i32 as isize as *mut c_void);
        if let Some((w, h, px)) = unsafe { so::icon_rgba(h) } {
            icon.image = Some(Arc::new(ColorImage::from_rgba_unmultiplied([w, h], &px)));
            icon.stamp = STAMP.fetch_add(1, SeqCst);
        }
    }
    if flags & 4 != 0 && d.len() >= 288 {
        let tip: Vec<u16> = d[32..288].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        icon.tip = String::from_utf16_lossy(&tip);
    }
    if flags & 8 != 0 && rd(d, 292) & 1 != 0 {
        icon.hidden = rd(d, 288) & 1 != 0;
    }
    let changed = *icon != before || op == 0;
    drop(icons);
    if changed {
        emit();
    }
    true
}

fn owner(hwnd: isize) -> String {
    let pid = so::window_pid(HWND(hwnd as *mut c_void));
    if pid == std::process::id() {
        "barra".into()
    } else {
        so::process_path(pid).unwrap_or_default().to_lowercase()
    }
}

fn emit() {
    let mut out = Vec::new();
    {
        let icons = ICONS.lock().unwrap();
        let mut seen: HashMap<&str, u32> = HashMap::new();
        for (_, i) in icons.iter() {
            let n = seen.entry(&i.exe).or_insert(0);
            *n += 1;
            if i.image.is_some() && !i.hidden {
                let mut c = i.clone();
                c.id = if !i.guid.is_empty() {
                    i.guid.clone()
                } else if *n == 1 {
                    i.exe.clone()
                } else {
                    format!("{}#{}", i.exe, n)
                };
                out.push(c);
            }
        }
    }
    let mut p = PUBLISHED.lock().unwrap();
    p.0 += 1;
    p.1 = out;
    drop(p);
    wake();
}

#[derive(Clone, Copy, PartialEq)]
pub enum Click {
    Left,
    Right,
    Double,
}

/// Reenvía el clic a la aplicación dueña del icono.
pub fn click(icon: &TrayIcon, button: Click) {
    let hwnd = HWND(icon.hwnd as *mut c_void);
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = AllowSetForegroundWindow(so::window_pid(hwnd));
    }
    let mut msgs = match button {
        Click::Left => vec![0x201, 0x202],
        Click::Right => vec![0x204, 0x205],
        Click::Double => vec![0x203, 0x202],
    };
    if icon.version >= 3 && button != Click::Double {
        msgs.push(if button == Click::Left { 0x400 } else { 0x7B });
    }
    for m in msgs {
        let (wp, lp) = if icon.version >= 4 {
            (((pt.x & 0xFFFF) | (pt.y & 0xFFFF) << 16) as u32 as usize, (m | (icon.uid & 0xFFFF) << 16) as isize)
        } else {
            (icon.uid as usize, m as isize)
        };
        unsafe {
            let _ = PostMessageW(Some(hwnd), icon.callback, WPARAM(wp), LPARAM(lp));
        }
    }
}

// ---------------------------------------------------------------- tecla Windows
// Detecta la tecla Windows pulsada sola. No guarda ni bloquea ninguna tecla: solo intercala
// una tecla sin función para que Windows no abra el menú Inicio. Win+E, Win+L, etc. siguen igual.
static WK_TID: AtomicU32 = AtomicU32::new(0);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static DOWN: AtomicBool = AtomicBool::new(false);
static ALONE: AtomicBool = AtomicBool::new(false);
static PRESSED: AtomicBool = AtomicBool::new(false);

pub fn start_win_key(s: &mut Service) {
    if s.0.is_none() {
        s.0 = LoopThread::start("tecla Windows", wk_setup, wk_teardown);
    }
}

/// true una vez por cada pulsación de la tecla Windows sola.
pub fn win_pressed() -> bool {
    PRESSED.swap(false, SeqCst)
}

fn wk_setup(tid: u32) -> bool {
    WK_TID.store(tid, SeqCst);
    match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(wk_proc), Some(instance()), 0) } {
        Ok(h) => {
            HOOK.store(h.0 as isize, SeqCst);
            true
        }
        Err(_) => false,
    }
}

fn wk_teardown() {
    let h = HOOK.swap(0, SeqCst);
    if h != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut c_void));
        }
    }
    DOWN.store(false, SeqCst);
}

unsafe extern "system" fn wk_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == 0 {
            let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            if k.vkCode != MASK_KEY as u32 && k.flags.0 & 0x10 == 0 {
                let up = wp.0 == 0x101 || wp.0 == 0x105;
                if k.vkCode == 0x5B || k.vkCode == 0x5C {
                    if up {
                        if DOWN.load(SeqCst) && ALONE.load(SeqCst) {
                            PRESSED.store(true, SeqCst);
                            wake();
                        }
                        DOWN.store(false, SeqCst);
                    } else if !DOWN.load(SeqCst) {
                        DOWN.store(true, SeqCst);
                        // Ctrl, Alt o Mayús ya pulsadas: es un atajo, no la tecla sola
                        ALONE.store(![0x10, 0x11, 0x12].iter().any(|&v| GetAsyncKeyState(v) as u16 & 0x8000 != 0), SeqCst);
                        // se envía al salir de aquí: dentro del gancho llegaría antes que la tecla Windows
                        let _ = PostThreadMessageW(WK_TID.load(SeqCst), WM_MASK, WPARAM(0), LPARAM(0));
                    }
                } else if !up {
                    ALONE.store(false, SeqCst);
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

// ---------------------------------------------------------------- icono propio
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NotifyAction {
    Settings,
    Edit,
    DockApps,
    ToggleTaskbar,
    Restart,
    Quit,
}

static NOTIFY_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_ICON: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static ACTIONS: Mutex<Vec<NotifyAction>> = Mutex::new(Vec::new());
/// La barra lo actualiza para que el menú diga "Mostrar" o "Desactivar" la barra de Windows.
pub static TASKBAR_REPLACED: AtomicBool = AtomicBool::new(true);

pub fn start_notify(s: &mut Service) {
    if s.0.is_none() {
        s.0 = LoopThread::start("icono propio", notify_setup, notify_teardown);
    }
}

/// Opciones elegidas en el menú del icono propio.
pub fn notify_actions() -> Vec<NotifyAction> {
    std::mem::take(&mut *ACTIONS.lock().unwrap())
}

fn notify_setup(_tid: u32) -> bool {
    static CLASS: Once = Once::new();
    let inst = instance();
    unsafe {
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(notify_proc),
                hInstance: inst,
                lpszClassName: w!("BarraSuperiorBandeja"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), SeqCst);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("BarraSuperiorBandeja"), w!("Barra superior"), WS_POPUP,
                                    0, 0, 0, 0, None, None, Some(inst), None) else {
            return false;
        };
        let _ = ChangeWindowMessageFilterEx(h, TASKBAR_CREATED.load(SeqCst), MSGFLT_ALLOW, None);
        NOTIFY_HWND.store(h.0 as isize, SeqCst);
        let size = GetSystemMetrics(SM_CXSMICON).max(16) as usize;
        let (accent, _) = so::windows_colors();
        if let Some(icon) = make_hicon(size, &crate::icono::app_icon_rgba(size, accent)) {
            NOTIFY_ICON.store(icon.0 as isize, SeqCst);
        }
        add_icon(h);
    }
    true
}

fn notify_teardown() {
    let h = NOTIFY_HWND.swap(0, SeqCst);
    unsafe {
        if h != 0 {
            let hwnd = HWND(h as *mut c_void);
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
            let _ = DestroyWindow(hwnd);
        }
        let i = NOTIFY_ICON.swap(0, SeqCst);
        if i != 0 {
            let _ = DestroyIcon(HICON(i as *mut c_void));
        }
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_NOTIFY_ICON,
        hIcon: HICON(NOTIFY_ICON.load(SeqCst) as *mut c_void),
        ..Default::default()
    };
    for (d, s) in nid.szTip.iter_mut().zip("Barra superior".encode_utf16()) {
        *d = s;
    }
    nid
}

fn add_icon(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
    }
}

unsafe extern "system" fn notify_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NOTIFY_ICON {
            let event = lp.0 as u32 & 0xFFFF;
            if event == 0x202 || event == 0x205 {
                let replaced = TASKBAR_REPLACED.load(SeqCst);
                let toggle = if replaced { "Mostrar la barra de Windows" } else { "Desactivar la barra de Windows" };
                let items = ["Configuración", "Modo edición de la barra", "Agregar o quitar aplicaciones del dock", toggle,
                             "", "Reiniciar", "Salir"];
                let choice = match so::popup_menu(hwnd, &items) {
                    Some(0) => Some(NotifyAction::Settings),
                    Some(1) => Some(NotifyAction::Edit),
                    Some(2) => Some(NotifyAction::DockApps),
                    Some(3) => Some(NotifyAction::ToggleTaskbar),
                    Some(5) => Some(NotifyAction::Restart),
                    Some(6) => Some(NotifyAction::Quit),
                    _ => None,
                };
                if let Some(c) = choice {
                    ACTIONS.lock().unwrap().push(c);
                    wake();
                }
            }
            return LRESULT(0);
        }
        if msg != 0 && msg == TASKBAR_CREATED.load(SeqCst) {
            add_icon(hwnd); // Explorer (o nuestra bandeja) empezó de nuevo
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn make_hicon(s: usize, rgba: &[u8]) -> Option<HICON> {
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: s as i32,
            biHeight: -(s as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, s * s * 4);
        for (d, p) in dst.chunks_mut(4).zip(rgba.chunks(4)) {
            d.copy_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let zeros = vec![0u8; s.div_ceil(16) * 2 * s];
        let mask = CreateBitmap(s as i32, s as i32, 1, 1, Some(zeros.as_ptr() as *const c_void));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}
