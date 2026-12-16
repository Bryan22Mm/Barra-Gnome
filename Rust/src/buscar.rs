//! Búsqueda de archivos al estilo Everything (como busqueda.py).
//!
//! Si Everything (voidtools) está abierto, se le pregunta directamente por su protocolo IPC oficial
//! (el mismo que usa su SDK): los resultados salen al instante de su índice, con su sintaxis completa
//! (comodines, ext:, size:, dm:, regex:, |, !, etc.). Si no está, se usa Windows Search.

use crate::barra::{Theme, icon_font, text_font};
use crate::bandeja::{self, Service};
use crate::config::Config;
use crate::sistema as so;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    DISPATCH_METHOD, DISPATCH_PROPERTYGET, IDataObject, IDispatch,
};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::System::Variant::VariantTimeToSystemTime;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILFree, SHCreateShellItemArrayFromIDLists, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON,
    SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HRESULT, HSTRING, PCWSTR, w};

// ---------------------------------------------------------------- protocolo de Everything (everything_ipc.h)
const EV_QUERY2W: usize = 18;
const REQ_NAME: u32 = 0x1;
const REQ_PATH: u32 = 0x2;
const REQ_SIZE: u32 = 0x10;
const REQ_MODIFIED: u32 = 0x40;
const ITEM_FOLDER: u32 = 0x1;
const ITEM_DRIVE: u32 = 0x2;
// orden por columna: (ascendente, descendente)
const SORTS: [(u32, u32); 4] = [(1, 2), (3, 4), (5, 6), (13, 14)];
const PAGE: u32 = 150;
const WM_QUERY: u32 = WM_USER + 1;
const I_SEARCH: char = '\u{E721}';
const I_UP: char = '\u{E70E}';
const I_DOWN: char = '\u{E70D}';

// Los mismos filtros que trae Everything (sus macros audio:, zip:... no funcionan por IPC)
const FILTERS: [(&str, &str, Option<&str>); 8] = [
    ("todo", "Todo", Some("")),
    ("audio", "Audio", Some("aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;fla;flac;it;m1a;m2a;m3u;m4a;m4b;mid;midi;mka;\
mod;mp2;mp3;mpa;ogg;opus;ra;rmi;spc;snd;umx;voc;wav;wma;xm")),
    ("zip", "Comprimidos", Some("7z;ace;arj;bz2;cab;gz;gzip;jar;r00;r01;r02;rar;tar;tgz;txz;xz;z;zip;zst")),
    ("doc", "Documentos", Some("c;chm;cpp;cs;csv;cxx;doc;docm;docx;dot;dotm;dotx;h;hpp;htm;html;hxx;ini;java;js;json;\
lua;md;mht;mhtml;odp;ods;odt;pdf;php;potm;potx;ppam;pps;ppsm;ppsx;ppt;pptm;pptx;py;\
rtf;sldm;sldx;thmx;txt;vsd;wpd;wps;wri;xlam;xls;xlsb;xlsm;xlsx;xltm;xltx;xml")),
    ("exe", "Ejecutables", Some("bat;cmd;exe;msi;msp;scr")),
    ("carpeta", "Carpetas", None),
    ("imagen", "Imágenes", Some("ani;avif;bmp;gif;heic;ico;jfif;jpe;jpeg;jpg;pcx;png;psd;svg;tga;tif;tiff;webp;wmf")),
    ("video", "Video", Some("3g2;3gp;3gp2;3gpp;amv;asf;avi;bik;divx;f4v;flv;ifo;m1v;m2p;m2t;m2ts;m2v;m4v;mkv;mov;\
mp2v;mp4;mp4v;mpe;mpeg;mpg;mts;ogm;ogv;qt;rm;rmvb;swf;ts;vob;webm;wmv")),
];
// opciones de búsqueda (search_flags): mayúsculas, palabra completa, ruta, regex
const OPTIONS: [(i64, &str, &str); 4] = [
    (0x1, "Aa", "Distinguir mayúsculas"), (0x2, "Palabra", "Palabras completas"),
    (0x4, "Ruta", "Buscar también en la ruta"), (0x8, ".*", "Expresiones regulares"),
];

#[derive(Clone)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub size: Option<u64>,
    pub mtime: String,
    pub folder: bool,
}

impl Row {
    pub fn full(&self) -> String {
        if self.path.is_empty() {
            if self.name.ends_with(':') { format!("{}\\", self.name) } else { self.name.clone() }
        } else {
            format!("{}\\{}", self.path.trim_end_matches('\\'), self.name)
        }
    }
}

/// Respuesta de una consulta: None en filas = no se pudo buscar.
struct Answer {
    req: u32,
    total: usize,
    offset: usize,
    rows: Option<Vec<Row>>,
    everything: bool,
}

static ANSWERS: Mutex<Vec<Answer>> = Mutex::new(Vec::new());
static PENDING: Mutex<Vec<(u32, String, u32, u32, u32)>> = Mutex::new(Vec::new());
static SEARCH_HWND: AtomicIsize = AtomicIsize::new(0);

fn answer(a: Answer) {
    ANSWERS.lock().unwrap().push(a);
    bandeja::wake();
}

pub fn everything_window() -> Option<HWND> {
    unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), PCWSTR::null()).ok() }
}

/// Ruta de Everything.exe si está instalado (para abrirlo si está cerrado).
pub fn everything_exe() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\Everything.exe");
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let ok = unsafe {
            RegGetValueW(root, key, PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut len))
        };
        if ok.is_ok() {
            let s = String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]);
            let s = s.trim_matches('"').to_string();
            if std::path::Path::new(&s).is_file() {
                return Some(s);
            }
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(var) {
            let p = format!("{base}\\Everything\\Everything.exe");
            if std::path::Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    let p = format!("{}\\Programs\\Everything\\Everything.exe", std::env::var("LOCALAPPDATA").ok()?);
    std::path::Path::new(&p).is_file().then_some(p)
}

fn system_time_str(st: &SYSTEMTIME) -> String {
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, st, &mut local) }.is_err() {
        return String::new();
    }
    format!("{:02}/{:02}/{} {:02}:{:02}", local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute)
}

fn filetime_str(ft: i64) -> String {
    if ft <= 0 || ft == i64::MAX {
        return String::new();
    }
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut st = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&f, &mut st) }.is_err() {
        return String::new();
    }
    system_time_str(&st)
}

fn rd32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn rd64(d: &[u8], o: usize) -> Option<i64> {
    Some(i64::from_le_bytes(d.get(o..o + 8)?.try_into().ok()?))
}

/// Respuesta EVERYTHING_IPC_LIST2 -> (total, desplazamiento, filas).
fn parse_list2(d: &[u8]) -> Option<(usize, usize, Vec<Row>)> {
    let (total, count, offset, flags) = (rd32(d, 0)?, rd32(d, 4)?, rd32(d, 8)?, rd32(d, 12)?);
    let mut rows = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let item_flags = rd32(d, 20 + 8 * i)?;
        let mut pos = rd32(d, 24 + 8 * i)? as usize;
        let text = |pos: &mut usize| -> Option<String> {
            let n = rd32(d, *pos)? as usize;
            let raw = d.get(*pos + 4..*pos + 4 + 2 * n)?;
            *pos += 4 + 2 * (n + 1);
            Some(String::from_utf16_lossy(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
        };
        let name = if flags & REQ_NAME != 0 { text(&mut pos)? } else { String::new() };
        let path = if flags & REQ_PATH != 0 { text(&mut pos)? } else { String::new() };
        let mut size = None;
        if flags & REQ_SIZE != 0 {
            size = Some(rd64(d, pos)?);
            pos += 8;
        }
        let mtime = if flags & REQ_MODIFIED != 0 { filetime_str(rd64(d, pos)?) } else { String::new() };
        let folder = item_flags & (ITEM_FOLDER | ITEM_DRIVE) != 0;
        rows.push(Row { name, path, size: size.filter(|s| !folder && *s >= 0).map(|s| s as u64), mtime, folder });
    }
    Some((total as usize, offset as usize, rows))
}

#[repr(C)]
struct CopyData {
    kind: usize,
    size: u32,
    ptr: *const u8,
}

fn searcher_setup(_tid: u32) -> bool {
    static CLASS: std::sync::Once = std::sync::Once::new();
    let inst = bandeja::instance();
    unsafe {
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(searcher_proc),
                hInstance: inst,
                lpszClassName: w!("BarraSuperiorBusqueda"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BarraSuperiorBusqueda"), w!(""), WINDOW_STYLE(0),
                                    0, 0, 0, 0, None, None, Some(inst), None) else {
            return false;
        };
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        SEARCH_HWND.store(h.0 as isize, SeqCst);
    }
    true
}

fn searcher_teardown() {
    let h = SEARCH_HWND.swap(0, SeqCst);
    if h != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(h as *mut c_void));
        }
    }
}

unsafe extern "system" fn searcher_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_QUERY {
            let jobs = std::mem::take(&mut *PENDING.lock().unwrap());
            for (req, text, flags, sort, offset) in jobs {
                send(hwnd, req, &text, flags, sort, offset);
            }
            return LRESULT(0);
        }
        if msg == WM_COPYDATA {
            let cd = &*(lp.0 as *const CopyData);
            let req = cd.kind as u32;
            let parsed = if cd.ptr.is_null() { None } else { parse_list2(std::slice::from_raw_parts(cd.ptr, cd.size as usize)) };
            match parsed {
                Some((total, offset, rows)) => answer(Answer { req, total, offset, rows: Some(rows), everything: true }),
                None => answer(Answer { req, total: 0, offset: 0, rows: None, everything: true }),
            }
            return LRESULT(1);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn send(own: HWND, req: u32, text: &str, flags: u32, sort: u32, offset: u32) {
    let Some(ev) = everything_window() else {
        answer(Answer { req, total: 0, offset: 0, rows: None, everything: false });
        return;
    };
    let mut body = Vec::new();
    for v in [own.0 as usize as u32, req, flags, offset, PAGE, REQ_NAME | REQ_PATH | REQ_SIZE | REQ_MODIFIED, sort] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    for c in text.encode_utf16().chain([0]) {
        body.extend_from_slice(&c.to_le_bytes());
    }
    let cd = CopyData { kind: EV_QUERY2W, size: body.len() as u32, ptr: body.as_ptr() };
    let mut res = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(ev, WM_COPYDATA, WPARAM(own.0 as usize), LPARAM(&cd as *const CopyData as isize),
                            SMTO_ABORTIFHUNG, 3000, Some(&mut res))
    };
    if ok.0 == 0 || res == 0 {
        answer(Answer { req, total: 0, offset: 0, rows: None, everything: true });
    }
}

// ---------------------------------------------------------------- plan B: Windows Search
// Solo carpetas indexadas y sin sintaxis de Everything. Se usa ADO por IDispatch, como en Python.
use crate::com::{Var, call, get, invoke, var_i4, var_str};
fn windows_search(req: u32, text: String, sort: u32) {
    crate::spawn("busqueda", move || {
        let rows = unsafe { ws_run(&text, sort) };
        match rows {
            Ok(rows) => answer(Answer { req, total: rows.len(), offset: 0, rows: Some(rows), everything: false }),
            Err(_) => answer(Answer { req, total: 0, offset: 0, rows: None, everything: false }),
        }
    });
}

unsafe fn ws_run(text: &str, sort: u32) -> windows::core::Result<Vec<Row>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (mut words, mut cond) = (Vec::new(), vec!["SCOPE='file:'".to_string()]);
        for w in text.split_whitespace() {
            let low = w.to_lowercase();
            if low == "folder:" {
                cond.push("System.FileAttributes >= 0 AND System.Kind = 'folder'".into());
            } else if let Some(exts) = low.strip_prefix("ext:") {
                // el IN de Windows Search falla: se encadenan con OR
                let any: Vec<String> = exts.split(';').filter(|e| !e.is_empty())
                    .map(|e| format!("System.FileExtension = '.{}'", e.replace('\'', ""))).collect();
                if !any.is_empty() {
                    cond.push(format!("({})", any.join(" OR ")));
                }
            } else {
                words.push(w.replace('\'', "''").replace('%', "[%]").replace('*', "%").replace('?', "_"));
            }
        }
        cond.extend(words.iter().map(|w| format!("System.FileName LIKE '%{w}%'")));
        let column = ["System.FileName", "System.ItemFolderPathDisplay", "System.Size", "System.DateModified"];
        let col = SORTS.iter().position(|(a, d)| *a == sort || *d == sort).unwrap_or(0);
        let order = format!("{}{}", column[col], if sort == SORTS[col].1 { " DESC" } else { "" });
        let sql = format!("SELECT TOP 500 System.FileName, System.ItemUrl, System.Size, System.DateModified, \
                           System.FileAttributes FROM SystemIndex WHERE {} ORDER BY {order}", cond.join(" AND "));
        let conn: IDispatch = CoCreateInstance(&CLSIDFromProgID(w!("ADODB.Connection"))?, None, CLSCTX_ALL)?;
        call(&conn, "Open", vec![var_str("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")])?;
        let rs: IDispatch = CoCreateInstance(&CLSIDFromProgID(w!("ADODB.Recordset"))?, None, CLSCTX_ALL)?;
        call(&rs, "Open", vec![var_str(&sql), var_str("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")])?;
        let mut rows = Vec::new();
        while !get(&rs, "EOF")?.truth() {
            let fields = get(&rs, "Fields")?.dispatch().ok_or(windows::core::Error::empty())?;
            let field = |i: i32| -> windows::core::Result<Var> {
                let f = invoke(&fields, "Item", DISPATCH_METHOD | DISPATCH_PROPERTYGET, vec![var_i4(i)])?
                    .dispatch().ok_or(windows::core::Error::empty())?;
                get(&f, "Value")
            };
            let name = field(0)?.string();
            let url = field(1)?.string();
            let attrs = field(4)?.int().unwrap_or(0);
            let folder = attrs & 0x10 != 0;
            let full = if url.to_lowercase().starts_with("file:") { url[5..].replace('/', "\\") } else { String::new() };
            let path = full.rsplit_once('\\').map(|(p, _)| p.to_string()).unwrap_or_default();
            // Windows Search da la fecha en UTC
            let mtime = field(3)?.date().map(|d| {
                let mut st = SYSTEMTIME::default();
                if VariantTimeToSystemTime(d, &mut st) != 0 { system_time_str(&st) } else { String::new() }
            }).unwrap_or_default();
            let size = if folder { None } else { field(2)?.int().map(|s| s.max(0) as u64) };
            rows.push(Row { name, path, size, mtime, folder });
            call(&rs, "MoveNext", vec![])?;
        }
        let _ = call(&rs, "Close", vec![]);
        let _ = call(&conn, "Close", vec![]);
        Ok(rows)
    }
}

// ---------------------------------------------------------------- arrastrar resultados fuera
#[windows::core::implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            HRESULT(0x0004_0101) // DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            HRESULT(0x0004_0100) // DRAGDROP_S_DROP
        } else {
            HRESULT(0)
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        HRESULT(0x0004_0102) // DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Arrastre de archivos (copiar o crear acceso directo, como en la versión de Python).
fn drag_files(paths: &[String]) {
    unsafe {
        let _ = OleInitialize(None);
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        for p in paths {
            let mut pidl = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None).is_ok() {
                pidls.push(pidl);
            }
        }
        if !pidls.is_empty() {
            let ids: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const _).collect();
            if let Ok(arr) = SHCreateShellItemArrayFromIDLists(&ids) {
                if let Ok(data) = arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) {
                    let src: IDropSource = DropSource.into();
                    let mut effect = DROPEFFECT(0);
                    let _ = DoDragDrop(&data, &src, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect);
                }
            }
        }
        for p in pidls {
            ILFree(Some(p));
        }
    }
}

/// Icono pequeño de un archivo (o de su tipo).
fn file_icon(path: &str, by_type: bool, folder: bool) -> Option<ColorImage> {
    let mut info = SHFILEINFOW::default();
    let mut flags = SHGFI_ICON | SHGFI_SMALLICON;
    let attrs: FILE_FLAGS_AND_ATTRIBUTES = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    if by_type {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    unsafe {
        let ok = SHGetFileInfoW(&HSTRING::from(path), attrs, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, flags);
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let img = so::icon_rgba(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        img.map(|(w, h, px)| ColorImage::from_rgba_unmultiplied([w, h], &px))
    }
}

/// Windows solo cede el foco a quien generó la última entrada: se envía una tecla sin función.
fn force_foreground(h: HWND) {
    so::force_foreground(h);
}

fn fmt_size(size: u64) -> String {
    let kb = size.div_ceil(1024).to_string();
    let mut out = String::new();
    for (i, c) in kb.chars().enumerate() {
        if i > 0 && (kb.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out + " KB"
}

fn fmt_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    format!("{out} objeto{}", if n == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------- campo y panel
pub const TITLE: &str = "BarraSuperiorUbuntu panel busqueda";
pub const WIDTH: f32 = 860.0;
pub const HEIGHT: f32 = 600.0;
const ROW_H: f32 = 24.0;

enum Act {
    Open(usize),
    Location(usize),
    Menu(usize),
    Drag(Vec<String>),
    Copy(bool), // true: ruta completa
    Filter(&'static str),
    Option(i64),
    Sort(usize),
    StartEverything,
    Close,
}

#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub anchor: Option<Rect>,
    hwnd: Option<HWND>,
    opened: Option<Instant>,
    was_foreground: bool,
    pub text: String,
    typed: Option<Instant>,
    req: u32,
    sort: u32,
    rows: Vec<Row>,
    total: usize,
    waiting: bool,
    failed: bool,
    everything: bool,
    current: Option<usize>,
    selected: BTreeSet<usize>,
    pivot: usize,
    scroll: f32,
    scroll_to: bool,
    focus_edit: bool,
    retry_at: Option<Instant>,
    icons: HashMap<String, Option<TextureHandle>>,
    exe: Option<Option<String>>,
    searcher: Service,
}

impl Search {
    pub fn new() -> Self {
        Search { sort: SORTS[0].0, ..Default::default() }
    }

    pub fn icon_only(cfg: &Config, level: u8) -> bool {
        level == 0 || cfg.str("buscar_estilo") == "icono"
    }

    pub fn pill_width(cfg: &Config, level: u8) -> f32 {
        if Self::icon_only(cfg, level) { 40.0 } else { 220.0 }
    }

    /// Campo de búsqueda en la barra (o solo la lupa).
    pub fn draw_pill(&self, p: &egui::Painter, r: Rect, t: &Theme, cfg: &Config, level: u8, hover: bool) {
        if Self::icon_only(cfg, level) {
            p.text(r.center(), Align2::CENTER_CENTER, I_SEARCH, icon_font(12.0), t.fg);
            return;
        }
        let bx = Rect::from_min_max(pos2(r.left() + 2.0, r.center().y - 13.0), pos2(r.right() - 2.0, r.center().y + 13.0));
        p.rect(bx, 13.0, t.a(if hover || self.open { 30 } else { 18 }), Stroke::new(1.0, t.a(40)), StrokeKind::Inside);
        p.text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, I_SEARCH, icon_font(10.0), t.fg);
        let font = text_font(9.0, false);
        let (text, color) = if self.text.trim().is_empty() { ("Buscar archivos", t.a(150)) } else { (self.text.trim(), t.fg) };
        let shown = crate::musica::elide(p, text, &font, r.width() - 48.0);
        p.text(pos2(r.left() + 36.0, r.center().y), Align2::LEFT_CENTER, shown, font, color);
    }

    pub fn toggle(&mut self, cfg: &Config, anchor: Rect) {
        if self.open {
            self.close();
            return;
        }
        self.open = true;
        self.anchor = Some(anchor);
        self.opened = Some(Instant::now());
        self.was_foreground = false;
        self.focus_edit = true;
        self.search(cfg);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hwnd = None;
    }

    pub fn shutdown(&mut self) {
        self.close();
        self.searcher.stop();
    }

    fn query_text(&self, cfg: &Config) -> String {
        let text = self.text.trim();
        match FILTERS.iter().find(|f| f.0 == cfg.str("buscar_filtro")) {
            Some((_, _, None)) => format!("folder: {text}"),
            Some((_, _, Some(ext))) if !ext.is_empty() => format!("ext:{ext} {text}"),
            _ => text.to_string(),
        }
    }

    fn query(&mut self, cfg: &Config, offset: u32) {
        let (req, text, flags, sort) = (self.req, self.query_text(cfg), cfg.int("buscar_opciones") as u32, self.sort);
        if everything_window().is_none() {
            if offset == 0 {
                windows_search(req, text, sort);
            }
            return;
        }
        if !self.searcher.running() {
            self.searcher.start_with("everything", searcher_setup, searcher_teardown);
        }
        PENDING.lock().unwrap().push((req, text, flags, sort, offset));
        let h = SEARCH_HWND.load(SeqCst);
        if h != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut c_void)), WM_QUERY, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn search(&mut self, cfg: &Config) {
        self.req = (self.req + 1) & 0x7FFF_FFFF;
        self.typed = None;
        self.waiting = false;
        self.query(cfg, 0);
    }

    /// Respuestas que llegaron desde el último fotograma.
    fn poll(&mut self) {
        let answers = std::mem::take(&mut *ANSWERS.lock().unwrap());
        for a in answers {
            if a.req != self.req {
                continue; // respuesta de una consulta anterior
            }
            self.everything = a.everything;
            match a.rows {
                None => {
                    self.failed = true;
                    self.rows.clear();
                    self.total = 0;
                }
                Some(rows) if a.offset == 0 => {
                    self.failed = false;
                    self.total = a.total;
                    self.rows = rows;
                    self.selected.clear();
                    self.current = (!self.rows.is_empty()).then_some(0);
                    if self.current.is_some() {
                        self.selected.insert(0);
                    }
                    self.pivot = 0;
                    self.scroll = 0.0;
                    self.scroll_to = true;
                }
                Some(rows) => {
                    if a.offset == self.rows.len() {
                        self.rows.extend(rows);
                    }
                }
            }
            self.waiting = false;
        }
    }

    fn icon(&mut self, ctx: &egui::Context, row: usize) -> Option<TextureHandle> {
        let r = &self.rows[row];
        let ext = r.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        // estos tipos tienen un icono propio por archivo
        let own = ["exe", "lnk", "ico", "url", "cur", "ani", "msc", ""].contains(&ext.as_str());
        let key = if r.folder { "<carpeta>".to_string() } else if own { r.full() } else { format!(".{ext}") };
        if let Some(t) = self.icons.get(&key) {
            return t.clone();
        }
        if self.icons.len() > 800 {
            self.icons.clear();
        }
        let img = if r.folder {
            file_icon("carpeta", true, true)
        } else if own {
            file_icon(&r.full(), false, false)
        } else {
            file_icon(&format!("archivo.{ext}"), true, false)
        };
        let tex = img.map(|i| ctx.load_texture(format!("busqueda {key}"), i, TextureOptions::LINEAR));
        self.icons.insert(key, tex.clone());
        tex
    }

    fn selected_rows(&self) -> Vec<usize> {
        if self.selected.is_empty() { self.current.into_iter().collect() } else { self.selected.iter().copied().collect() }
    }

    fn select_only(&mut self, i: usize) {
        self.current = Some(i);
        self.selected.clear();
        self.selected.insert(i);
        self.pivot = i;
        self.scroll_to = true;
    }

    /// Panel de resultados. want: rectángulo en píxeles físicos; pill: el campo en la barra.
    pub fn show(&mut self, ctx: &egui::Context, cfg: &mut Config, theme: &Theme, want: RECT, pill: RECT) {
        if !self.open {
            return;
        }
        self.poll();
        if self.typed.is_some_and(|t| t.elapsed() >= Duration::from_millis(60)) {
            self.search(cfg);
        }
        if self.retry_at.is_some_and(|t| Instant::now() >= t) {
            self.retry_at = None;
            self.search(cfg);
        }
        // se cierra al perder el foco o con un clic fuera
        if let Some(h) = self.hwnd {
            let fg = unsafe { GetForegroundWindow() };
            if fg == h {
                self.was_foreground = true;
            } else if self.was_foreground && fg.0 as isize != 0 {
                self.close();
                return;
            }
        }
        if self.opened.is_some_and(|t| t.elapsed() > Duration::from_millis(300)) && so::mouse_down() {
            let (x, y) = so::cursor();
            let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
            if !inside(&want) && !inside(&pill) {
                self.close();
                return;
            }
        }
        let mut t = theme.clone();
        t.ink("original");
        let bg = theme.background(cfg, cfg.int("opacidad_paneles"));
        let accent = Color32::from_rgb(t.accent[0], t.accent[1], t.accent[2]);
        let mut acts: Vec<Act> = Vec::new();
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position([0.0, 0.0])
            .with_inner_size([10.0, 10.0]);
        let filter = cfg.str("buscar_filtro").to_string();
        let options = cfg.int("buscar_opciones");
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("busqueda"), builder, |ui, _| {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, CornerRadius::ZERO, bg);
            let inner = full.shrink(14.0);
            let vctx = ui.ctx().clone();

            // -- teclado: el cuadro de texto mueve la selección de la lista, como en Everything
            let n = self.rows.len();
            let (ctrl, esc, enter, down, up, pgdn, pgup) = ui.input_mut(|i| (
                i.modifiers.ctrl,
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
            ));
            if esc {
                acts.push(Act::Close);
            }
            if enter {
                let row = self.current.unwrap_or(0);
                if row < n {
                    acts.push(if ctrl { Act::Location(row) } else { Act::Open(row) });
                }
            }
            let page = 17isize;
            for (pressed, step) in [(down, 1isize), (up, -1), (pgdn, page), (pgup, -page)] {
                if pressed && n > 0 {
                    let cur = self.current.map(|c| c as isize).unwrap_or(-1);
                    self.select_only((cur + step).clamp(0, n as isize - 1) as usize);
                }
            }

            // -- cuadro de búsqueda
            let edit_rect = Rect::from_min_size(inner.min, vec2(inner.width(), 36.0));
            let edit_id = ui.scope_id().with("busqueda texto");
            let focused = vctx.memory(|m| m.has_focus(edit_id));
            ui.painter().rect(edit_rect, 18.0, t.a(26), Stroke::new(1.0, if focused { accent } else { t.a(34) }),
                              StrokeKind::Inside);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect.shrink2(vec2(18.0, 8.0))));
            let before = self.text.clone();
            let resp = child.add(
                egui::TextEdit::singleline(&mut self.text)
                    .id(edit_id)
                    .frame(egui::Frame::NONE)
                    .font(text_font(10.0, false))
                    .text_color(t.fg)
                    .desired_width(f32::INFINITY)
                    .hint_text("Buscar en todo el equipo  ·  admite la sintaxis de Everything: *.pdf  ext:mp3  size:>10mb  dm:hoy"),
            );
            if self.focus_edit {
                resp.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(&vctx, edit_id) {
                    let all = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0), egui::text::CCursor::new(self.text.chars().count()));
                    state.cursor.set_char_range(Some(all));
                    state.store(&vctx, edit_id);
                }
                self.focus_edit = false;
            }
            if self.text != before {
                self.typed = Some(Instant::now());
            }
            // escribir con la lista enfocada sigue escribiendo en la búsqueda
            if !resp.has_focus() {
                let typed: String = ui.input(|i| i.events.iter().filter_map(|e| match e {
                    egui::Event::Text(s) => Some(s.clone()),
                    _ => None,
                }).collect());
                if !typed.is_empty() && !ctrl {
                    self.text.push_str(&typed);
                    self.typed = Some(Instant::now());
                    resp.request_focus();
                    if let Some(mut state) = egui::TextEdit::load_state(&vctx, edit_id) {
                        let end = egui::text::CCursor::new(self.text.chars().count());
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                        state.store(&vctx, edit_id);
                    }
                }
                if ctrl && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                    acts.push(Act::Copy(true));
                }
            }

            // -- filtros y opciones
            let mut x = inner.left();
            let y = edit_rect.bottom() + 8.0;
            let seg = |ui: &mut egui::Ui, x: f32, text: &str, on: bool, id: &str| -> (egui::Response, f32) {
                let font = text_font(9.0, false);
                let w = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x + 22.0;
                let r = Rect::from_min_size(pos2(x, y), vec2(w, 26.0));
                let resp = ui.interact(r, ui.scope_id().with(("busqueda seg", id)), Sense::click());
                let fill = if on { accent } else if resp.hovered() { t.a(30) } else { t.a(16) };
                ui.painter().rect_filled(r, 13.0, fill);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, if on { Color32::WHITE } else { t.fg });
                (resp, w)
            };
            for (key, name, _) in FILTERS {
                let (r, w) = seg(ui, x, name, filter == key, key);
                if r.clicked() {
                    acts.push(Act::Filter(key));
                }
                x += w + 4.0;
            }
            let mut xr = inner.right();
            for (flag, name, tip) in OPTIONS.iter().rev() {
                let font = text_font(9.0, false);
                let w = ui.painter().layout_no_wrap(name.to_string(), font, Color32::WHITE).size().x + 22.0;
                xr -= w;
                let (r, _) = seg(ui, xr, name, options & flag != 0, name);
                if r.clicked() {
                    acts.push(Act::Option(*flag));
                }
                r.on_hover_text(*tip);
                xr -= 4.0;
            }

            // -- encabezados
            let head = Rect::from_min_size(pos2(inner.left(), y + 26.0 + 8.0), vec2(inner.width(), 26.0));
            let foot_h = 26.0;
            let list = Rect::from_min_max(pos2(inner.left(), head.bottom()), pos2(inner.right(), inner.bottom() - foot_h - 6.0));
            let widths = [270.0, inner.width() - 270.0 - 90.0 - 140.0, 90.0, 140.0];
            let names = ["Nombre", "Ruta", "Tamaño", "Fecha de modificación"];
            let sort_col = SORTS.iter().position(|(a, d)| *a == self.sort || *d == self.sort).unwrap_or(0);
            let desc = self.sort == SORTS[sort_col].1;
            let dim = t.a(170);
            let mut hx = head.left();
            for (i, (w, name)) in widths.iter().zip(names).enumerate() {
                let r = Rect::from_min_size(pos2(hx, head.top()), vec2(*w, head.height()));
                let resp = ui.interact(r, ui.scope_id().with(("busqueda col", i)), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, t.a(20));
                }
                if resp.clicked() {
                    acts.push(Act::Sort(i));
                }
                let font = text_font(9.0, false);
                let (pos, align) = if i == 2 { (pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER) }
                                   else { (pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER) };
                let g = ui.painter().text(pos, align, name, font, dim);
                if i == sort_col {
                    let ax = if i == 2 { g.left() - 10.0 } else { g.right() + 8.0 };
                    ui.painter().text(pos2(ax, r.center().y), Align2::CENTER_CENTER, if desc { I_DOWN } else { I_UP },
                                      icon_font(7.0), dim);
                }
                hx += w;
            }
            ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, t.a(34)));

            // -- lista (solo se dibujan las filas visibles)
            let mut list_ui = ui.new_child(egui::UiBuilder::new().max_rect(list));
            let visible_rows = (list.height() / ROW_H).floor() as usize;
            if self.scroll_to {
                if let Some(c) = self.current {
                    let top = c as f32 * ROW_H;
                    if top < self.scroll {
                        self.scroll = top;
                    } else if top + ROW_H > self.scroll + list.height() {
                        self.scroll = top + ROW_H - list.height();
                    }
                }
            }
            let mut area = egui::ScrollArea::vertical().id_salt("busqueda lista").auto_shrink([false, false]);
            if self.scroll_to {
                area = area.vertical_scroll_offset(self.scroll);
                self.scroll_to = false;
            }
            let mut wanted_more = false;
            let out = area.show_rows(&mut list_ui, ROW_H, n, |ui, range| {
                if range.end + 20 >= n {
                    wanted_more = true;
                }
                for i in range {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click_and_drag());
                    let sel = self.selected.contains(&i);
                    if sel {
                        ui.painter().rect_filled(r, 6.0, t.a(42));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 6.0, t.a(20));
                    }
                    let tex = self.icon(&vctx, i);
                    let row = &self.rows[i];
                    let p = ui.painter_at(r);
                    let font = text_font(9.5, false);
                    let mut cx = r.left();
                    if let Some(tex) = tex {
                        let s = vctx.pixels_per_point();
                        let snap = |v: f32| (v * s).round() / s;
                        let ir = Rect::from_min_size(pos2(snap(cx + 6.0), snap(r.center().y - 8.0)), vec2(16.0, 16.0));
                        p.image(tex.id(), ir, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    let name = crate::musica::elide(&p, &row.name, &font, widths[0] - 34.0);
                    p.text(pos2(cx + 28.0, r.center().y), Align2::LEFT_CENTER, name, font.clone(), t.fg);
                    cx += widths[0];
                    let path = crate::musica::elide(&p, &row.path, &font, widths[1] - 12.0);
                    p.text(pos2(cx + 6.0, r.center().y), Align2::LEFT_CENTER, path, font.clone(), dim);
                    cx += widths[1];
                    if let Some(size) = row.size {
                        p.text(pos2(cx + widths[2] - 8.0, r.center().y), Align2::RIGHT_CENTER, fmt_size(size), font.clone(), dim);
                    }
                    cx += widths[2];
                    p.text(pos2(cx + 6.0, r.center().y), Align2::LEFT_CENTER, &row.mtime, font, dim);
                    let resp = resp.on_hover_text_at_pointer(row.full());

                    let shift = ui.input(|i| i.modifiers.shift);
                    if resp.drag_started() {
                        if !self.selected.contains(&i) {
                            self.select_only(i);
                        }
                        acts.push(Act::Drag(self.selected_rows().iter().map(|&k| self.rows[k].full()).collect()));
                    } else if resp.double_clicked() {
                        acts.push(Act::Open(i));
                    } else if resp.clicked() {
                        if ctrl {
                            if !self.selected.remove(&i) {
                                self.selected.insert(i);
                            }
                            self.current = Some(i);
                            self.pivot = i;
                        } else if shift {
                            let (a, b) = (self.pivot.min(i), self.pivot.max(i));
                            self.selected = (a..=b).collect();
                            self.current = Some(i);
                        } else {
                            self.select_only(i);
                        }
                        vctx.memory_mut(|m| m.surrender_focus(edit_id));
                    } else if resp.secondary_clicked() {
                        if !self.selected.contains(&i) {
                            self.select_only(i);
                        }
                        acts.push(Act::Menu(i));
                    }
                }
            });
            self.scroll = out.state.clamped_offset().y;
            let _ = visible_rows;
            if wanted_more && self.rows.len() < self.total && !self.waiting && self.everything {
                acts.push(Act::Sort(usize::MAX)); // marcador: pedir más (ver abajo)
            }

            // -- pie
            let fy = inner.bottom() - foot_h / 2.0;
            let status = if self.failed { "No se pudo buscar".to_string() } else { fmt_count(self.total) };
            ui.painter().text(pos2(inner.left() + 4.0, fy), Align2::LEFT_CENTER, status, text_font(9.0, false), dim);
            let ev = everything_window().is_some();
            let engine = if ev { "Everything" } else { "Windows Search (solo carpetas indexadas)" };
            let mut ex = inner.right() - 4.0;
            if !ev && self.exe.get_or_insert_with(everything_exe).is_some() {
                let (r, w) = {
                    let font = text_font(9.0, false);
                    let w = ui.painter().layout_no_wrap("Abrir Everything".into(), font.clone(), Color32::WHITE).size().x + 24.0;
                    let r = Rect::from_min_size(pos2(ex - w, fy - 13.0), vec2(w, 26.0));
                    let resp = ui.interact(r, ui.scope_id().with("busqueda everything"), Sense::click());
                    ui.painter().rect_filled(r, 13.0, if resp.hovered() { t.a(40) } else { t.a(26) });
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, "Abrir Everything", font, t.fg);
                    (resp, w)
                };
                if r.clicked() {
                    acts.push(Act::StartEverything);
                }
                ex -= w + 10.0;
            }
            ui.painter().text(pos2(ex, fy), Align2::RIGHT_CENTER, engine, text_font(9.0, false), dim);
        });

        // -- la ventana: estilo la primera vez, posición y foco
        if self.hwnd.is_none_or(|h| !crate::ventanas::is_window(h)) {
            self.hwnd = so::own_window(TITLE);
            if let Some(h) = self.hwnd {
                so::make_tool_window(h);
                // a diferencia de los otros paneles, este sí recibe el teclado
                unsafe {
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE.0 as isize);
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
                }
                so::set_accent(h, match cfg.str("efecto") {
                    "blur" => so::ACCENT_BLUR,
                    "acrilico" => so::ACCENT_ACRYLIC,
                    _ => so::ACCENT_NONE,
                }, 0x0100_0000);
                so::round_corners(h, true);
                so::place_window(h, want);
                force_foreground(h);
            }
        } else if let Some(h) = self.hwnd {
            if so::window_rect(h) != want {
                so::place_window(h, want);
            }
        }

        for a in acts {
            match a {
                Act::Close => self.close(),
                Act::Open(i) => {
                    if let Some(r) = self.rows.get(i) {
                        let path = r.full();
                        self.close();
                        so::open(&path);
                    }
                }
                Act::Location(i) => {
                    if let Some(r) = self.rows.get(i) {
                        let path = r.full();
                        self.close();
                        use std::os::windows::process::CommandExt;
                        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
                    }
                }
                Act::Copy(full) => {
                    let text = self.selected_rows().iter()
                        .map(|&r| if full { self.rows[r].full() } else { self.rows[r].name.clone() })
                        .collect::<Vec<_>>().join("\r\n");
                    ctx.copy_text(text);
                }
                Act::Menu(i) => {
                    let Some(h) = self.hwnd else { continue };
                    match so::popup_menu(h, &["Abrir", "Abrir ubicación", "", "Copiar ruta completa", "Copiar nombre"]) {
                        Some(0) => {
                            if let Some(r) = self.rows.get(i) {
                                let path = r.full();
                                self.close();
                                so::open(&path);
                            }
                        }
                        Some(1) => {
                            if let Some(r) = self.rows.get(i) {
                                let path = r.full();
                                self.close();
                                use std::os::windows::process::CommandExt;
                                let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
                            }
                        }
                        Some(c @ (3 | 4)) => {
                            let text = self.selected_rows().iter()
                                .map(|&r| if c == 3 { self.rows[r].full() } else { self.rows[r].name.clone() })
                                .collect::<Vec<_>>().join("\r\n");
                            ctx.copy_text(text);
                        }
                        _ => {}
                    }
                }
                Act::Drag(paths) => {
                    drag_files(&paths);
                    // Windows se quedó con el botón al soltar: egui no se enteró
                    if let Some(h) = self.hwnd {
                        unsafe {
                            let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                Act::Filter(key) => {
                    cfg.set("buscar_filtro", serde_json::json!(key));
                    self.search(cfg);
                }
                Act::Option(flag) => {
                    let v = cfg.int("buscar_opciones") ^ flag;
                    cfg.set("buscar_opciones", serde_json::json!(v));
                    self.search(cfg);
                }
                Act::Sort(usize::MAX) => {
                    self.waiting = true;
                    let offset = self.rows.len() as u32;
                    self.query(cfg, offset);
                }
                Act::Sort(col) => {
                    let (asc, desc) = SORTS[col];
                    self.sort = if self.sort == asc { desc } else { asc };
                    self.search(cfg);
                }
                Act::StartEverything => {
                    if let Some(Some(exe)) = &self.exe {
                        use std::os::windows::process::CommandExt;
                        let _ = std::process::Command::new(exe).arg("-startup").creation_flags(0x0800_0000).spawn();
                        self.retry_at = Some(Instant::now() + Duration::from_millis(1500));
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(if self.typed.is_some() { 30 } else { 150 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(s: &mut Search) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            if !ANSWERS.lock().unwrap().is_empty() {
                s.poll();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("sin respuesta");
    }

    #[test]
    fn list2() {
        // un resultado: carpeta "C:" sin ruta, con tamaño y fecha
        let mut d = Vec::new();
        for v in [1u32, 1, 0, REQ_NAME | REQ_PATH | REQ_SIZE | REQ_MODIFIED, 1] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&ITEM_DRIVE.to_le_bytes());
        d.extend_from_slice(&28u32.to_le_bytes());
        d.extend_from_slice(&2u32.to_le_bytes());
        for c in "C:".encode_utf16().chain([0]) {
            d.extend_from_slice(&c.to_le_bytes());
        }
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&5i64.to_le_bytes());
        d.extend_from_slice(&133_000_000_000_000_000i64.to_le_bytes());
        let (total, offset, rows) = parse_list2(&d).unwrap();
        assert_eq!((total, offset, rows.len()), (1, 0, 1));
        assert_eq!(rows[0].full(), "C:\\");
        assert!(rows[0].folder && rows[0].size.is_none() && !rows[0].mtime.is_empty());
    }

    #[test]
    fn everything() {
        if everything_window().is_none() {
            return;
        }
        let cfg = Config::load();
        let mut s = Search::new();
        s.text = "barra_superior.rs".into();
        s.search(&cfg);
        wait(&mut s);
        println!("Everything: {} resultados (filtro {:?}), primero {:?}", s.total, cfg.str("buscar_filtro"),
                 s.rows.first().map(|r| (r.full(), r.size, r.mtime.clone())));
        assert!(!s.failed && s.everything);
        // segunda página
        s.text = "".into();
        s.search(&cfg);
        wait(&mut s);
        let first = s.rows.len();
        s.query(&cfg, first as u32);
        wait(&mut s);
        println!("todo: {} objetos, cargados {} -> {}", s.total, first, s.rows.len());
        assert!(s.rows.len() > first || s.total <= first);
    }

    #[test]
    fn windows_search() {
        let rows = unsafe { ws_run("ext:pdf;docx;png", 6) }.expect("Windows Search");
        println!("Windows Search: {} resultados", rows.len());
        for r in rows.iter().take(3) {
            println!("  {} | {:?} | {}", r.full(), r.size, r.mtime);
        }
        let folders = unsafe { ws_run("folder: barra", 1) }.expect("Windows Search carpetas");
        println!("carpetas: {} {:?}", folders.len(), folders.first().map(|r| (r.full(), r.folder)));
    }
}
