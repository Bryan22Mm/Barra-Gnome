//! Oculta la barra de tareas de Windows y la deja como estaba al terminar.
//!
//! También es un proceso aparte (`--vigilar PID`): si la barra superior se cierra de golpe,
//! devuelve la barra de Windows. Para recuperarla a mano: `barra_superior.exe --restaurar`.
//! Usa el mismo archivo de estado que la versión de Python.

use crate::config::data_dir;
use crate::sistema::{self, wide};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Threading::{OpenMutexW, OpenProcess, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
                                        WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetShellWindow, GetWindowRect, IsWindowVisible, SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOWNA,
    SendMessageTimeoutW, ShowWindowAsync, WM_SETTINGCHANGE, HWND_BROADCAST,
};
use windows::core::{PCWSTR, w};

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const BOTTOM: u32 = 3;
pub const MUTEX: &str = "Local\\BarraSuperiorUbuntu";

fn state_file() -> PathBuf {
    data_dir().join("barra_windows_original.json")
}

/// La barra de Explorer (no otra ventana con el mismo nombre de clase).
pub fn taskbar_hwnd() -> Option<HWND> {
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return None;
        }
        let explorer = sistema::window_pid(shell);
        let mut h: Option<HWND> = None;
        loop {
            let next = FindWindowExW(None, h, w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
            if next.is_invalid() {
                return None;
            }
            if sistema::window_pid(next) == explorer {
                return Some(next);
            }
            h = Some(next);
        }
    }
}

fn appbar_data() -> APPBARDATA {
    APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() }
}

pub fn autohide() -> bool {
    let mut d = appbar_data();
    unsafe { SHAppBarMessage(4, &mut d) & 1 != 0 } // ABM_GETSTATE
}

pub fn set_autohide(value: bool) {
    let mut d = appbar_data();
    let state = unsafe { SHAppBarMessage(4, &mut d) } as isize;
    if let Some(t) = taskbar_hwnd() {
        d.hWnd = t;
    }
    d.lParam = LPARAM(if value { state | 1 } else { state & !1 });
    unsafe { SHAppBarMessage(10, &mut d) }; // ABM_SETSTATE
}

pub fn broadcast_setting(name: &str) {
    let s = wide(name);
    let mut res = 0usize;
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(s.as_ptr() as isize),
                            SMTO_ABORTIFHUNG, 500, Some(&mut res));
    }
}

/// 0 izquierda, 1 arriba, 2 derecha, 3 abajo
pub fn location() -> u32 {
    sistema::reg_dword(ADVANCED, "TaskbarLocation").unwrap_or(BOTTOM)
}

pub fn set_location(value: u32) {
    sistema::reg_set_dword(ADVANCED, "TaskbarLocation", value);
    broadcast_setting("TraySettings");
}

fn is_horizontal(h: HWND) -> bool {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r.right - r.left > r.bottom - r.top
}

static LAST_TRY: Mutex<Option<Instant>> = Mutex::new(None);

/// Se llama a menudo. Windows solo permite auto-ocultar la barra si está abajo, así que
/// primero la mueve (guardando cómo estaba) y después la oculta del todo.
pub fn keep_hidden() {
    let Some(tray) = taskbar_hwnd() else { return };
    unsafe {
        if IsWindowVisible(tray).as_bool() {
            let _ = ShowWindowAsync(tray, SW_HIDE);
        }
    }
    {
        let mut last = LAST_TRY.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let (loc, auto, file) = (location(), autohide(), state_file());
    if loc == BOTTOM && auto && file.exists() {
        return;
    }
    if !file.exists() {
        let _ = std::fs::write(&file, json!({"posicion": loc, "autoocultar": auto}).to_string());
    }
    if loc != BOTTOM {
        set_location(BOTTOM);
    } else if !auto && is_horizontal(tray) {
        set_autohide(true);
    }
}

/// Deja la barra de Windows como estaba antes de ocultarla.
pub fn restore() {
    let file = state_file();
    if !file.exists() {
        return;
    }
    let orig: serde_json::Value = std::fs::read_to_string(&file).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({"posicion": BOTTOM, "autoocultar": false}));
    let pos = orig["posicion"].as_u64().unwrap_or(BOTTOM as u64) as u32;
    let auto = orig["autoocultar"].as_bool().unwrap_or(false);
    if let Some(t) = taskbar_hwnd() {
        unsafe {
            let _ = ShowWindowAsync(t, SW_SHOWNA);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    for _ in 0..5 {
        if autohide() == auto {
            break;
        }
        set_autohide(auto);
        std::thread::sleep(Duration::from_millis(400));
    }
    if location() != pos {
        set_location(pos);
    }
    let _ = std::fs::remove_file(file);
}

/// Lanza otra copia de este programa que vigila a esta.
pub fn start_watch() {
    use std::os::windows::process::CommandExt;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .args(["--vigilar", &std::process::id().to_string()])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
    }
}

fn watch(pid: u32) {
    // este proceso solo espera: que devuelva la memoria que usó al arrancar
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::EmptyWorkingSet(
            windows::Win32::System::Threading::GetCurrentProcess());
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
    }
    if !state_file().exists() {
        return;
    }
    std::thread::sleep(Duration::from_secs(3)); // por si la barra solo se está reiniciando
    let name = wide(MUTEX);
    unsafe {
        if let Ok(m) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            let _ = CloseHandle(m);
            return;
        }
    }
    restore();
}

/// true si el programa se abrió solo para vigilar o restaurar.
pub fn run_from_args() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--vigilar") {
        if let Some(pid) = args.last().and_then(|p| p.parse().ok()) {
            watch(pid);
        }
        true
    } else if args.iter().any(|a| a == "--restaurar") {
        restore();
        true
    } else {
        false
    }
}
