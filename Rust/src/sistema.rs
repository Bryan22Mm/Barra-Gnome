//! Funciones de Windows: AppBar, efecto translúcido, colores, ventana activa, iconos,
//! batería, volumen, red y escritorios virtuales.

use std::ffi::c_void;
use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HGDIOBJ,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, GetMonitorInfoW, ReleaseDC,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW, REG_DWORD,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_KEYUP, VIRTUAL_KEY, keybd_event};
use windows::Win32::UI::Shell::{APPBARDATA, SHAppBarMessage, SHDefExtractIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

// ---------------------------------------------------------------- registro
fn reg_raw(key: &str, name: &str, flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (k, n) = (wide(key), wide(name));
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), flags, None, None, Some(&mut size))
            .is_err()
        {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), flags, None,
                     Some(buf.as_mut_ptr() as *mut c_void), Some(&mut size)).ok().ok()?;
        buf.truncate(size as usize);
        Some(buf)
    }
}

pub fn reg_dword(key: &str, name: &str) -> Option<u32> {
    let b = reg_raw(key, name, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

pub fn reg_set_dword(key: &str, name: &str, value: u32) {
    let (k, n) = (wide(key), wide(name));
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_DWORD.0,
                                Some(&value as *const u32 as *const c_void), 4);
    }
}

// ---------------------------------------------------------------- pantalla y ventanas
pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn dpi_scale(h: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(h) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

pub fn window_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

/// Ventana principal de este proceso con ese título.
pub fn own_window(title: &str) -> Option<HWND> {
    let t = HSTRING::from(title);
    let me = std::process::id();
    let mut h: Option<HWND> = None;
    loop {
        let next = unsafe { FindWindowExW(None, h, PCWSTR::null(), &t) }.ok()?;
        if next.is_invalid() {
            return None;
        }
        if window_pid(next) == me {
            return Some(next);
        }
        h = Some(next);
    }
}

/// Sin botón en la barra de tareas y sin robar el foco al hacer clic.
pub fn make_tool_window(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let ex = (ex | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize) & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
    }
}

pub fn place_window(h: HWND, r: RECT) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top,
                             SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

pub fn show_window(h: HWND, on: bool) {
    unsafe {
        let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub fn foreground_is_fullscreen(own: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == own || fg == GetShellWindow() || fg == GetDesktopWindow() {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if cls == "WorkerW" || cls == "Progman" {
            return false;
        }
        let r = window_rect(fg);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

// ---------------------------------------------------------------- AppBar
pub const ABE_LEFT: u32 = 0;
pub const ABE_TOP: u32 = 1;
pub const ABE_BOTTOM: u32 = 3;

/// Reserva un borde de la pantalla para que las ventanas maximizadas no lo tapen.
pub struct AppBar {
    hwnd: HWND,
    edge: u32,
    pub size: i32,
    registered: Option<HWND>, // barra de Explorer con la que se registró
    pub rect: Option<RECT>,
    last_set: Option<Instant>,
}

impl AppBar {
    pub fn new(hwnd: HWND, edge: u32, size: i32) -> Self {
        AppBar { hwnd, edge, size, registered: None, rect: None, last_set: None }
    }

    fn data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: WM_USER + 0x42,
            uEdge: self.edge,
            ..Default::default()
        }
    }

    fn trim(&self, rc: &mut RECT) {
        match self.edge {
            ABE_TOP => rc.bottom = rc.top + self.size,
            ABE_BOTTOM => rc.top = rc.bottom - self.size,
            _ => {
                rc.right = rc.left + self.size;
                rc.top = 0; // que no dependa de la barra superior
                rc.bottom = screen_size().1;
            }
        }
    }

    /// SHAppBarMessage directo a Explorer. Si pasa por nuestra ventana de bandeja, Explorer
    /// responde que sí pero no reserva el espacio; por eso se aparta un instante.
    unsafe fn message(msg: u32, d: &mut APPBARDATA) -> usize {
        let mine = crate::bandeja::TRAY_WINDOW.load(std::sync::atomic::Ordering::SeqCst);
        let h = HWND(mine as *mut c_void);
        let flags = SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE;
        unsafe {
            if mine != 0 {
                let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
            }
            let r = SHAppBarMessage(msg, d);
            if mine != 0 {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            }
            r
        }
    }

    /// Se llama cada segundo. true si el rectángulo cambió.
    pub fn sync(&mut self) -> bool {
        let Some(tray) = crate::guardian::taskbar_hwnd() else { return false };
        let mut d = self.data();
        unsafe {
            if self.registered != Some(tray) {
                Self::message(0, &mut d); // ABM_NEW
                self.registered = Some(tray);
                self.rect = None;
            }
            let (w, h) = screen_size();
            d.rc = RECT { left: 0, top: 0, right: w, bottom: h };
            self.trim(&mut d.rc);
            SHAppBarMessage(2, &mut d); // ABM_QUERYPOS (directo, como en Python)
            self.trim(&mut d.rc);
            if self.rect == Some(d.rc) {
                // Explorer olvida las reservas cuando su propia barra cambia de sitio
                if self.reserved() || self.last_set.is_some_and(|t| t.elapsed().as_secs_f32() < 1.0) {
                    return false;
                }
                Self::message(1, &mut d);
                Self::message(0, &mut d);
            }
            Self::message(3, &mut d); // ABM_SETPOS
        }
        self.rect = Some(d.rc);
        self.last_set = Some(Instant::now());
        true
    }

    fn reserved(&self) -> bool {
        let mut w = RECT::default();
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut w as *mut RECT as *mut c_void),
                                          SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        self.rect.is_some_and(|r| match self.edge {
            ABE_TOP => w.top >= r.bottom,
            ABE_BOTTOM => w.bottom <= r.top,
            _ => w.left >= r.right,
        })
    }

    pub fn remove(&mut self) {
        if self.registered.take().is_some() {
            let mut d = self.data();
            unsafe { Self::message(1, &mut d) };
            self.rect = None;
        }
    }
}

// ---------------------------------------------------------------- efecto translúcido
pub const ACCENT_NONE: i32 = 0;
pub const ACCENT_BLUR: i32 = 3;
pub const ACCENT_ACRYLIC: i32 = 4;

#[repr(C)]
struct Accent {
    state: i32,
    flags: i32,
    color: u32,
    anim: i32,
}

#[repr(C)]
struct CompositionData {
    attr: i32,
    data: *mut c_void,
    size: usize,
}

/// El mismo mecanismo que usa TranslucentTB (función no documentada de user32).
pub fn set_accent(h: HWND, state: i32, abgr: u32) {
    type Fn = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;
    unsafe {
        let Ok(user32) = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("user32.dll")) else { return };
        let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(
            user32, windows::core::s!("SetWindowCompositionAttribute")) else { return };
        let f: Fn = std::mem::transmute(f);
        let mut a = Accent { state, flags: 0, color: abgr, anim: 0 };
        let mut d = CompositionData { attr: 19, data: &mut a as *mut _ as *mut c_void, size: std::mem::size_of::<Accent>() };
        let _ = f(h, &mut d);
    }
}

pub fn round_corners(h: HWND, on: bool) {
    let v: i32 = if on { 2 } else { 1 }; // DWMWCP_ROUND o DWMWCP_DONOTROUND
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &v as *const i32 as *const c_void, 4);
    }
}

/// (color de acento [r, g, b], modo oscuro)
pub fn windows_colors() -> ([u8; 3], bool) {
    let c = reg_dword(r"Software\Microsoft\Windows\DWM", "AccentColor").unwrap_or(0xFFD47800); // AABBGGRR
    let light = reg_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme")
        .unwrap_or(0);
    ([(c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8], light == 0)
}

/// (cuántos escritorios virtuales hay, índice del actual)
pub fn desktops() -> (usize, usize) {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
    let ids = reg_raw(key, "VirtualDesktopIDs", RRF_RT_REG_BINARY).unwrap_or_default();
    let cur = reg_raw(key, "CurrentVirtualDesktop", RRF_RT_REG_BINARY).unwrap_or_default();
    let n = (ids.len() / 16).max(1);
    let i = (0..n).find(|i| ids.get(i * 16..i * 16 + 16) == Some(&cur[..])).unwrap_or(0);
    (n, i)
}

// ---------------------------------------------------------------- aplicación activa
pub struct Foreground {
    pub hwnd: HWND,
    pub exe: String,
    pub title: String,
}

pub fn foreground() -> Option<Foreground> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(h, &mut buf) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        Some(Foreground { hwnd: h, exe: process_path(window_pid(h)).unwrap_or_default(), title })
    }
}

/// ¿Está abierto el menú Inicio (o la búsqueda) de Windows?
pub fn start_menu_open() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        if String::from_utf16_lossy(&cls[..n]) != "Windows.UI.Core.CoreWindow" {
            return false;
        }
        let exe = process_path(window_pid(fg)).unwrap_or_default().to_lowercase();
        exe.ends_with("\\startmenuexperiencehost.exe") || exe.ends_with("\\searchhost.exe")
    }
}

/// Un archivo de solo lectura proyectado en memoria para toda la vida del programa (las fuentes
/// de Windows): sus páginas se comparten con la caché del sistema en lugar de copiarse.
pub fn map_file(path: &std::path::Path) -> Option<&'static [u8]> {
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, GetFileSizeEx,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY};
    let name = HSTRING::from(path.as_os_str());
    unsafe {
        let file = CreateFileW(&name, FILE_GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_DELETE, None, OPEN_EXISTING,
                               FILE_ATTRIBUTE_NORMAL, None).ok()?;
        let mut size = 0i64;
        let sized = GetFileSizeEx(file, &mut size).is_ok() && size > 0;
        let mapping = if sized { CreateFileMappingW(file, None, PAGE_READONLY, 0, 0, PCWSTR::null()).ok() } else { None };
        let _ = CloseHandle(file);
        let mapping = mapping?;
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(mapping); // la vista sigue viva
        if view.Value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view.Value as *const u8, size as usize))
    }
}

pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Nombre "bonito" de un programa: la descripción de su .exe ("Visual Studio Code").
pub fn app_name(exe: &str) -> String {
    let stem = std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let w = wide(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if size == 0 {
            return stem;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, size, data.as_mut_ptr() as *mut c_void).is_err() {
            return stem;
        }
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let mut langs: Vec<(u16, u16)> = Vec::new();
        if VerQueryValueW(data.as_ptr() as *const c_void, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() {
            let pairs = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            langs.extend(pairs.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])));
        }
        langs.push((0x0409, 0x04B0));
        for (lang, cp) in langs {
            let q = wide(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
            if VerQueryValueW(data.as_ptr() as *const c_void, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() && len > 1 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                let s = s.trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    stem
}

/// Icono de un .exe en RGBA (ancho, alto, píxeles).
pub fn exe_icon(exe: &str, size: u32) -> Option<(usize, usize, Vec<u8>)> {
    let w = wide(exe);
    let mut icon = HICON::default();
    unsafe {
        if SHDefExtractIconW(PCWSTR(w.as_ptr()), 0, 0, Some(&mut icon), None, size).is_err() || icon.is_invalid() {
            return None;
        }
        let out = icon_rgba(icon);
        let _ = DestroyIcon(icon);
        out
    }
}

pub unsafe fn icon_rgba(icon: HICON) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(HGDIOBJ(info.hbmColor.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
        let (w, h) = (bm.bmWidth as usize, bm.bmHeight as usize);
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
        let ok = GetDIBits(dc, info.hbmColor, 0, h as u32, Some(px.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        if ok == 0 || w == 0 {
            return None;
        }
        let no_alpha = px.chunks(4).all(|p| p[3] == 0);
        for p in px.chunks_mut(4) {
            p.swap(0, 2); // BGRA -> RGBA
            if no_alpha {
                p[3] = 255;
            }
        }
        Some((w, h, px))
    }
}

// ---------------------------------------------------------------- estado
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
    pub saver: bool,
}

pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return None; // sin batería
    }
    Some(Battery { percent: s.BatteryLifePercent, plugged: s.ACLineStatus == 1, saver: s.SystemStatusFlag == 1 })
}

pub struct Volume {
    ep: Option<IAudioEndpointVolume>,
}

impl Volume {
    pub fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Volume { ep: None }
    }

    fn endpoint(&mut self) -> Option<&IAudioEndpointVolume> {
        if self.ep.is_none() {
            unsafe {
                let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
                self.ep = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok();
            }
        }
        self.ep.as_ref()
    }

    /// (porcentaje, silenciado)
    pub fn get(&mut self) -> Option<(u32, bool)> {
        let r = self.endpoint().and_then(|ep| unsafe {
            Some(((ep.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as u32, ep.GetMute().ok()?.as_bool()))
        });
        if r.is_none() {
            self.ep = None; // cambió el dispositivo de salida
        }
        r
    }

    pub fn set(&mut self, pct: u32) {
        if let Some(ep) = self.endpoint() {
            unsafe {
                let _ = ep.SetMasterVolumeLevelScalar(pct.min(100) as f32 / 100.0, std::ptr::null());
            }
        }
    }

    pub fn toggle_mute(&mut self) {
        if let Some(ep) = self.endpoint() {
            unsafe {
                if let Ok(m) = ep.GetMute() {
                    let _ = ep.SetMute(!m.as_bool(), std::ptr::null());
                }
            }
        }
    }

    pub fn change(&mut self, delta: f32) {
        if let Some(ep) = self.endpoint() {
            unsafe {
                if let Ok(v) = ep.GetMasterVolumeLevelScalar() {
                    let _ = ep.SetMasterVolumeLevelScalar((v + delta).clamp(0.0, 1.0), std::ptr::null());
                }
            }
        }
    }
}

/// ("wifi" | "eth" | "limitada" | "", barras de señal 0-5)
/// ¿Cambió la conexión desde la última vez? La primera llamada se apunta a los avisos de Windows.
pub fn network_changed() -> bool {
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    static CHANGED: AtomicBool = AtomicBool::new(true);
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        let handler = NetworkStatusChangedEventHandler::new(|_| {
            CHANGED.store(true, Ordering::SeqCst);
            crate::bandeja::wake();
            Ok(())
        });
        let _ = NetworkInformation::NetworkStatusChanged(&handler);
    });
    CHANGED.swap(false, Ordering::SeqCst)
}

pub fn network() -> (&'static str, u8) {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return ("", 0) };
    let level = p.GetNetworkConnectivityLevel().unwrap_or(NetworkConnectivityLevel::None);
    if level != NetworkConnectivityLevel::InternetAccess {
        return if level == NetworkConnectivityLevel::None { ("", 0) } else { ("limitada", 0) };
    }
    if p.IsWlanConnectionProfile().unwrap_or(false) {
        let bars = p.GetSignalBars().ok().and_then(|b| b.Value().ok()).unwrap_or(5);
        ("wifi", bars)
    } else {
        ("eth", 0)
    }
}

/// ¿Está pulsado algún botón del mouse? (para cerrar paneles al hacer clic fuera)
pub fn mouse_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { [0x01, 0x02, 0x04].iter().any(|&vk| GetAsyncKeyState(vk) as u16 & 0x8000 != 0) }
}

/// Posición del cursor en píxeles físicos.
pub fn cursor() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

// ---------------------------------------------------------------- acciones
pub fn send_win_key() {
    unsafe {
        keybd_event(VIRTUAL_KEY(0x5B).0 as u8, 0, Default::default(), 0);
        keybd_event(VIRTUAL_KEY(0x5B).0 as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

pub fn send_keys(keys: &[u8]) {
    unsafe {
        for &k in keys {
            keybd_event(k, 0, Default::default(), 0);
        }
        for &k in keys.iter().rev() {
            keybd_event(k, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

pub fn open(target: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd").args(["/c", "start", "", target]).creation_flags(0x0800_0000).spawn();
}

/// Menú nativo de Windows en la posición del cursor. Devuelve el índice elegido.
pub fn popup_menu(owner: HWND, items: &[&str]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, text) in items.iter().enumerate() {
            if text.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let t = wide(text);
                let _ = AppendMenuW(menu, MF_STRING, i + 1, PCWSTR(t.as_ptr()));
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(owner); // si no, el menú no se cierra al hacer clic fuera
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if cmd.0 > 0 { Some(cmd.0 as usize - 1) } else { None }
    }
}


// ---------------------------------------------------------------- paneles: energía, tema, inicio, escritorios
/// Windows solo cede el foco a quien generó la última entrada: se envía una tecla sin función.
pub fn force_foreground(h: HWND) {
    unsafe {
        keybd_event(0xE8, 0, windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(h);
    }
}

pub fn suspend() {
    crate::spawn("sistema", || unsafe {
        let _ = windows::Win32::System::Power::SetSuspendState(0, 0, 0);
    });
}

pub fn lock() {
    unsafe {
        let _ = windows::Win32::System::Shutdown::LockWorkStation();
    }
}

/// flag: "/r" reiniciar o "/s" apagar.
pub fn power(flag: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("shutdown").args([flag, "/t", "0"]).creation_flags(0x0800_0000).spawn();
}

const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

pub fn set_dark_mode(dark: bool) {
    for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        reg_set_dword(PERSONALIZE, name, if dark { 0 } else { 1 });
    }
    crate::spawn("tema", || crate::guardian::broadcast_setting("ImmersiveColorSet"));
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_NAME: &str = "BarraSuperiorUbuntu";

pub fn autostart_enabled() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_ANY, RegGetValueW};
    let (k, n) = (wide(RUN_KEY), wide(APP_NAME));
    unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_ANY, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    let (k, n) = (wide(RUN_KEY), wide(APP_NAME));
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return };
            let cmd = wide(&format!("\"{}\"", exe.display()));
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_SZ.0,
                                    Some(cmd.as_ptr() as *const c_void), (cmd.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()));
        }
    }
}

/// Diálogo de Windows para elegir un archivo. filter: ("Imágenes", "*.png;*.jpg").
pub fn pick_file(owner: Option<HWND>, title: &str, filter: (&str, &str)) -> Option<String> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let (name, spec, t) = (wide(filter.0), wide(filter.1), wide(title));
        let specs = [COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }];
        d.SetFileTypes(&specs).ok()?;
        d.SetTitle(PCWSTR(t.as_ptr())).ok()?;
        d.Show(owner).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

pub fn go_to_desktop(index: usize) {
    let cur = desktops().1 as isize;
    let step = index as isize - cur;
    for _ in 0..step.abs() {
        send_keys(&[0x5B, 0x11, if step > 0 { 0x27 } else { 0x25 }]); // Win+Ctrl+flecha
    }
}

pub fn new_desktop() {
    send_keys(&[0x5B, 0x11, b'D']);
}

pub fn close_desktop() {
    send_keys(&[0x5B, 0x11, 0x73]); // Win+Ctrl+F4
}

pub fn is_topmost(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0 }
}

pub fn set_topmost(h: HWND, on: bool) {
    unsafe {
        let _ = SetWindowPos(h, Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0,
                             SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
    }
}

pub fn toggle_maximized(h: HWND) {
    unsafe {
        let _ = ShowWindowAsync(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
    }
}

/// Fecha y hora local: (año, mes, día, día de la semana 0=domingo, hora, minuto, segundo).
pub fn now() -> (i32, u32, u32, u32, u32, u32, u32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wDayOfWeek as u32, t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
}
