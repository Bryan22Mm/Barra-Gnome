//! Ventanas abiertas agrupadas por aplicación, catálogo del menú Inicio, iconos del shell,
//! papelera y miniaturas en vivo (DWM). Misma lógica que sistema.py.
//!
//! La clave de cada aplicación es su id del menú Inicio cuando se conoce (por ejemplo
//! "Microsoft.VisualStudioCode" o "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"); si no, la ruta del .exe.

use crate::sistema::{process_path, wide, window_pid};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE, DWMWA_CLOAKED,
    DwmGetWindowAttribute, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
    ReleaseDC,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
    SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    SIIGBF_ICONONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, PWSTR, w};

// ---------------------------------------------------------------- ventanas
pub type Group = (String, Vec<(HWND, String)>); // clave, [(ventana, título)]

fn window_text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn window_class(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// ¿Saldría en la barra de tareas de Windows?
fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        let owner = GetWindow(h, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false);
        if ex & WS_EX_APPWINDOW.0 == 0 && (owner || ex & WS_EX_NOACTIVATE.0 != 0) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        cloaked == 0
    }
}

fn process_aumid(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = GetApplicationUserModelId(h, &mut len, Some(PWSTR(buf.as_mut_ptr()))).is_ok();
        let _ = CloseHandle(h);
        if ok { String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize]) } else { String::new() }
    }
}

fn window_aumid(h: HWND) -> String {
    unsafe {
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(h) else { return String::new() };
        store.GetValue(&PKEY_AppUserModel_ID).map(|v| v.to_string()).unwrap_or_default()
    }
}

#[derive(Default)]
pub struct Windows {
    ids: HashMap<(isize, u32), (String, String)>, // (ventana, pid) -> (clave, exe)
    order: HashMap<String, usize>,
    known: HashMap<String, String>, // id o ruta en minúsculas -> id del menú Inicio
}

impl Windows {
    pub fn set_catalog(&mut self, apps: &[App]) {
        for a in apps {
            if !a.target.is_empty() {
                self.known.entry(a.target.to_lowercase()).or_insert_with(|| a.id.clone());
            }
        }
        for a in apps {
            self.known.insert(a.id.to_lowercase(), a.id.clone());
        }
        self.ids.clear();
    }

    /// Id del menú Inicio de una app (si se conoce), a partir de su AUMID o su .exe.
    pub fn resolve(&self, id: &str) -> String {
        self.known.get(&id.to_lowercase()).cloned().unwrap_or_else(|| id.to_string())
    }

    pub fn exe(&self, key: &str) -> Option<&str> {
        self.ids.values().find(|(k, _)| k == key).map(|(_, e)| e.as_str())
    }

    /// [(clave, [(ventana, título)])] en orden de aparición.
    pub fn groups(&mut self) -> Vec<Group> {
        let mut found: Vec<HWND> = Vec::new();
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
            unsafe { (*(lp.0 as *mut Vec<HWND>)).push(h) };
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut found as *mut _ as isize));
        }
        let me = std::process::id();
        let mut out: Vec<Group> = Vec::new();
        let mut alive = Vec::new();
        for h in found {
            if !is_app_window(h) {
                continue;
            }
            let title = window_text(h);
            if title.is_empty() || window_class(h) == "Progman" {
                continue;
            }
            let pid = window_pid(h);
            if pid == me {
                continue;
            }
            let ident = (h.0 as isize, pid);
            alive.push(ident);
            if !self.ids.contains_key(&ident) {
                let exe = process_path(pid).unwrap_or_default();
                let mut aumid = window_aumid(h);
                if aumid.is_empty() {
                    aumid = process_aumid(pid);
                }
                let known = self.known.get(&aumid.to_lowercase()).or_else(|| self.known.get(&exe.to_lowercase())).cloned();
                let key = known.unwrap_or_else(|| {
                    if !aumid.is_empty() { aumid } else if !exe.is_empty() { exe.clone() } else { format!("{:?}", h.0) }
                });
                self.ids.insert(ident, (key, exe));
            }
            let key = &self.ids[&ident].0;
            match out.iter_mut().find(|(k, _)| k == key) {
                Some((_, wins)) => wins.push((h, title)),
                None => out.push((key.clone(), vec![(h, title)])),
            }
        }
        self.ids.retain(|k, _| alive.contains(k));
        for (k, _) in &out {
            if !self.order.contains_key(k) {
                let next = self.order.values().max().map_or(0, |m| m + 1);
                self.order.insert(k.clone(), next);
            }
        }
        self.order.retain(|k, _| out.iter().any(|(o, _)| o == k));
        // por hwnd: la lista no cambia de orden al cambiar de ventana
        for (_, wins) in out.iter_mut() {
            wins.sort_by_key(|(h, _)| h.0 as isize);
        }
        out.sort_by_key(|(k, _)| self.order[k]);
        out
    }
}

pub fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn minimize(h: HWND) {
    unsafe {
        let _ = ShowWindowAsync(h, SW_MINIMIZE);
    }
}

pub fn close_window(h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn is_minimized(h: HWND) -> bool {
    unsafe { IsIconic(h).as_bool() }
}

pub fn is_window(h: HWND) -> bool {
    unsafe { IsWindow(Some(h)).as_bool() }
}

pub fn foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn launch(key: &str) {
    let target = if std::path::Path::new(key).is_absolute() || key.starts_with("shell:") {
        key.to_string()
    } else {
        format!("shell:AppsFolder\\{key}")
    };
    let t = wide(&target);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

// ---------------------------------------------------------------- catálogo del menú Inicio
#[derive(Clone)]
pub struct App {
    pub name: String,
    pub id: String,
    pub target: String,
}

fn take_pwstr(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// Lee shell:AppsFolder (incluye las apps de la Store). Lento: va en un hilo.
pub fn load_catalog() -> Vec<App> {
    const SKIP_EXT: [&str; 7] = [".html", ".htm", ".url", ".txt", ".chm", ".pdf", ".rtf"];
    const SKIP_WORDS: [&str; 5] = ["uninstall", "desinstalar", "readme", "http://", "https://"];
    let mut apps = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) else { return apps };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return apps };
        loop {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut n = 0u32;
            if items.Next(&mut batch, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = batch[0].take() else { break };
            let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
            let id = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_pwstr).unwrap_or_default();
            let low = format!("{name} {id}").to_lowercase();
            if id.is_empty() || SKIP_EXT.iter().any(|e| id.to_lowercase().ends_with(e)) || SKIP_WORDS.iter().any(|w| low.contains(w)) {
                continue;
            }
            let target = it.cast::<IShellItem2>().ok()
                .and_then(|i2| i2.GetString(&PKEY_Link_TargetParsingPath).ok())
                .map(take_pwstr).unwrap_or_default();
            apps.push(App { name, id, target });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

// ---------------------------------------------------------------- iconos
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>, // premultiplicado
}

fn hbitmap_image(hbm: HBITMAP) -> Option<Image> {
    unsafe {
        let mut bm = BITMAP::default();
        GetObjectW(HGDIOBJ(hbm.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
        let (w, h) = (bm.bmWidth as usize, bm.bmHeight.unsigned_abs() as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let mut px = vec![0u8; w * h * 4];
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let dc = GetDC(None);
        let ok = GetDIBits(dc, hbm, 0, h as u32, Some(px.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if ok == 0 {
            return None;
        }
        // según la aplicación, Windows entrega el alfa premultiplicado o no
        let straight = px.chunks(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        for p in px.chunks_mut(4) {
            p.swap(0, 2);
            if straight {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = (*c as u32 * a / 255) as u8;
                }
            }
        }
        Some(Image { w, h, rgba: px })
    }
}

/// Icono de un .exe, de una app ("shell:AppsFolder\\<id>") o de una carpeta especial.
pub fn shell_icon(parsing: &str, size: i32) -> Option<Image> {
    let p = wide(parsing);
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY).ok()?;
        let img = hbitmap_image(hbm);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        img
    }
}

/// Hilo que carga iconos sin frenar el dibujo. Se le pide (clave, exe) y responde (clave, imagen).
pub struct IconLoader {
    tx: Sender<(String, String)>,
    pub rx: Receiver<(String, Option<Image>)>,
}

impl IconLoader {
    pub fn new() -> Self {
        let (tx, jobs) = channel::<(String, String)>();
        let (done, rx) = channel();
        crate::spawn("iconos", move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for (key, exe) in jobs {
                let parsing = if key.starts_with("shell:") || std::path::Path::new(&key).is_absolute() {
                    key.split('|').next().unwrap_or(&key).to_string()
                } else {
                    format!("shell:AppsFolder\\{key}")
                };
                let img = shell_icon(&parsing, 96).or_else(|| if exe.is_empty() { None } else { shell_icon(&exe, 96) });
                if done.send((key, img)).is_err() {
                    break;
                }
                crate::bandeja::wake();
            }
        });
        IconLoader { tx, rx }
    }

    pub fn request(&self, key: &str, exe: &str) {
        let _ = self.tx.send((key.to_string(), exe.to_string()));
    }
}

// ---------------------------------------------------------------- papelera
pub fn trash_has_items() -> bool {
    let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() && q.i64NumItems > 0 }
}

pub fn empty_trash() {
    unsafe {
        let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), 0); // Windows pide confirmación
    }
}

// ---------------------------------------------------------------- miniaturas en vivo
pub struct Thumbnail(isize);

impl Thumbnail {
    pub fn new(dest: HWND, src: HWND) -> Option<Self> {
        unsafe { DwmRegisterThumbnail(dest, src).ok().map(Thumbnail) }
    }

    /// Rectángulo en píxeles físicos dentro de la ventana de destino.
    pub fn place(&self, r: RECT) {
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: r,
            opacity: 255,
            fVisible: BOOL(1),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.0, &p);
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
