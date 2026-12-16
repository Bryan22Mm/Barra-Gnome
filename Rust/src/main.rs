//! Barra superior estilo Ubuntu (GNOME) translúcida para Windows 11 — versión en Rust.
//!
//! Autor: Bryan Magos

#![windows_subsystem = "windows"]

mod actividades;
mod avisos;
mod bandeja;
mod barra;
mod buscar;
mod com;
mod config;
mod dock;
mod espectro;
mod guardian;
mod icono;
mod musica;
mod paneles;
mod sistema;
mod ventanas;

use eframe::egui;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::PCWSTR;

/// Hilo con nombre (se ve en el Administrador de tareas y en los depuradores).
pub fn spawn<F, T>(name: &str, f: F) -> std::thread::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new().name(format!("barra: {name}")).spawn(f).expect("no se pudo crear un hilo")
}

static MUTEX: AtomicIsize = AtomicIsize::new(0);

/// Una sola copia a la vez (el mismo nombre que la versión de Python).
fn acquire_mutex() -> bool {
    let name = sistema::wide(guardian::MUTEX);
    unsafe {
        let Ok(h) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else { return false };
        if windows::Win32::Foundation::GetLastError() == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return false;
        }
        MUTEX.store(h.0 as isize, Ordering::SeqCst);
        true
    }
}

pub fn release_mutex() {
    let h = MUTEX.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(h as *mut _));
        }
    }
}

fn main() -> eframe::Result {
    if guardian::run_from_args() || !acquire_mutex() {
        return Ok(());
    }
    guardian::start_watch();
    let cfg = config::Config::load();
    let height = cfg.int("barra_alto").clamp(24, 80) as f32;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(barra::TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([1200.0, height]),
        ..Default::default()
    };
    eframe::run_native(barra::TITLE, options, Box::new(|cc| Ok(Box::new(barra::Bar::new(cc)))))
}
