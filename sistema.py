"""Todo lo que habla con Windows: ventanas, iconos, barra de tareas, audio, brillo, música.

Autor: Bryan Magos
"""
import asyncio
import ctypes
import os
import sys
import threading
import time
import uuid
import winreg
from ctypes import wintypes
from datetime import datetime, timezone

import psutil
from PySide6.QtCore import QObject, Signal
from PySide6.QtGui import QImage

import guardian

APP_NAME = "BarraSuperiorUbuntu"

# Instancias propias: así los argtypes no chocan con los de comtypes/pycaw
user32 = ctypes.WinDLL("user32", use_last_error=True)
shell32 = ctypes.WinDLL("shell32")
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32")
dwmapi = ctypes.WinDLL("dwmapi")
ole32 = ctypes.WinDLL("ole32")
powrprof = ctypes.WinDLL("powrprof")

HWND, DWORD, UINT, BOOL = wintypes.HWND, wintypes.DWORD, wintypes.UINT, wintypes.BOOL
PTR = ctypes.c_void_p


def _proto(dll, name, restype, *argtypes):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = restype, argtypes
    return fn


WNDENUMPROC = ctypes.WINFUNCTYPE(BOOL, HWND, wintypes.LPARAM)
_proto(user32, "EnumWindows", BOOL, WNDENUMPROC, wintypes.LPARAM)
_proto(user32, "IsWindowVisible", BOOL, HWND)
_proto(user32, "IsWindow", BOOL, HWND)
_proto(user32, "IsIconic", BOOL, HWND)
_proto(user32, "GetWindow", HWND, HWND, UINT)
_proto(user32, "GetWindowLongW", ctypes.c_long, HWND, ctypes.c_int)
_proto(user32, "GetWindowTextW", ctypes.c_int, HWND, wintypes.LPWSTR, ctypes.c_int)
_proto(user32, "GetClassNameW", ctypes.c_int, HWND, wintypes.LPWSTR, ctypes.c_int)
_proto(user32, "GetWindowRect", BOOL, HWND, ctypes.POINTER(wintypes.RECT))
_proto(user32, "GetWindowThreadProcessId", DWORD, HWND, ctypes.POINTER(DWORD))
_proto(user32, "GetForegroundWindow", HWND)
_proto(user32, "SetForegroundWindow", BOOL, HWND)
_proto(user32, "ShowWindowAsync", BOOL, HWND, ctypes.c_int)
_proto(user32, "PostMessageW", BOOL, HWND, UINT, wintypes.WPARAM, wintypes.LPARAM)
_proto(user32, "SendMessageTimeoutW", ctypes.c_ssize_t, HWND, UINT, wintypes.WPARAM, wintypes.LPARAM,
       UINT, UINT, ctypes.POINTER(ctypes.c_size_t))
_proto(user32, "GetClassLongPtrW", ctypes.c_size_t, HWND, ctypes.c_int)
_proto(user32, "FindWindowW", HWND, wintypes.LPCWSTR, wintypes.LPCWSTR)
_proto(user32, "SetWindowPos", BOOL, HWND, HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, UINT)
_proto(user32, "SetWindowCompositionAttribute", BOOL, HWND, PTR)
_proto(dwmapi, "DwmGetWindowAttribute", ctypes.c_long, HWND, DWORD, PTR, DWORD)
_proto(dwmapi, "DwmSetWindowAttribute", ctypes.c_long, HWND, DWORD, PTR, DWORD)
_proto(kernel32, "CreateMutexW", wintypes.HANDLE, PTR, BOOL, wintypes.LPCWSTR)
_proto(kernel32, "CloseHandle", BOOL, wintypes.HANDLE)
_proto(kernel32, "OpenProcess", wintypes.HANDLE, DWORD, BOOL, DWORD)
_proto(kernel32, "QueryFullProcessImageNameW", BOOL, wintypes.HANDLE, DWORD, wintypes.LPWSTR,
       ctypes.POINTER(DWORD))
_proto(kernel32, "GetApplicationUserModelId", ctypes.c_long, wintypes.HANDLE, ctypes.POINTER(UINT),
       wintypes.LPWSTR)
_proto(gdi32, "GetDIBits", ctypes.c_int, wintypes.HDC, wintypes.HBITMAP, UINT, UINT, PTR, PTR, UINT)
_proto(gdi32, "DeleteObject", BOOL, PTR)
_proto(gdi32, "GetObjectW", ctypes.c_int, PTR, ctypes.c_int, PTR)
_proto(user32, "GetDC", wintypes.HDC, HWND)
_proto(user32, "ReleaseDC", ctypes.c_int, HWND, wintypes.HDC)
_proto(shell32, "SHCreateItemFromParsingName", ctypes.c_long, wintypes.LPCWSTR, PTR, PTR, ctypes.POINTER(PTR))
_proto(shell32, "SHGetPropertyStoreForWindow", ctypes.c_long, HWND, PTR, ctypes.POINTER(PTR))
_proto(ole32, "PropVariantClear", ctypes.c_long, PTR)
_proto(powrprof, "SetSuspendState", ctypes.c_ubyte, ctypes.c_ubyte, ctypes.c_ubyte, ctypes.c_ubyte)


# ---------------------------------------------------------------- una sola instancia
_mutex = None


def acquire_mutex():
    global _mutex
    _mutex = kernel32.CreateMutexW(None, False, f"Local\\{APP_NAME}")
    return ctypes.get_last_error() != 183  # ERROR_ALREADY_EXISTS


def release_mutex():
    global _mutex
    if _mutex:
        kernel32.CloseHandle(_mutex)
        _mutex = None


# ---------------------------------------------------------------- AppBar y barra de tareas
class APPBARDATA(ctypes.Structure):
    _fields_ = [("cbSize", DWORD), ("hWnd", HWND), ("uCallbackMessage", UINT),
                ("uEdge", UINT), ("rc", wintypes.RECT), ("lParam", wintypes.LPARAM)]


_proto(shell32, "SHAppBarMessage", ctypes.c_size_t, DWORD, ctypes.POINTER(APPBARDATA))
ABM_NEW, ABM_REMOVE, ABM_QUERYPOS, ABM_SETPOS = 0, 1, 2, 3
ABE_LEFT, ABE_TOP, ABE_BOTTOM = 0, 1, 3


def _abd(hwnd=None):
    d = APPBARDATA()
    d.cbSize = ctypes.sizeof(APPBARDATA)
    d.hWnd = hwnd
    return d


def screen_size():
    return user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)


tray_window = None  # ventana de bandeja.TrayHost, si está activa


def _appbar_message(msg, data):
    """SHAppBarMessage directo a Explorer. Si pasa por nuestra ventana de bandeja, Explorer
    responde que sí pero no reserva el espacio; por eso se aparta un instante."""
    mine = tray_window
    if mine:
        user32.SetWindowPos(mine, -2, 0, 0, 0, 0, 0x13)
        user32.SetWindowPos(mine, 1, 0, 0, 0, 0, 0x13)
    try:
        return shell32.SHAppBarMessage(msg, ctypes.byref(data))
    finally:
        if mine:
            user32.SetWindowPos(mine, -1, 0, 0, 0, 0, 0x13)


class AppBar:
    """Reserva un borde de la pantalla para que las ventanas maximizadas no lo tapen."""

    def __init__(self, hwnd, edge, size):
        self.hwnd, self.edge, self.size = hwnd, edge, size
        self.rect = None
        self.tray = None
        self.last_set = 0.0

    def sync(self):
        """Se llama cada segundo. Devuelve el rectángulo nuevo si algo cambió (resolución,
        barra de tareas oculta/movida, Explorer reiniciado) o None si todo sigue igual."""
        tray = guardian.taskbar_hwnd()
        if not tray:
            return None  # Explorer se está reiniciando
        d = _abd(self.hwnd)
        d.uCallbackMessage = 0x0400 + 0x42
        if tray != self.tray:
            _appbar_message(ABM_NEW, d)
            self.tray, self.rect = tray, None
        d.uEdge = self.edge
        d.rc.left, d.rc.top = 0, 0
        d.rc.right, d.rc.bottom = screen_size()
        self._trim(d.rc)
        shell32.SHAppBarMessage(ABM_QUERYPOS, ctypes.byref(d))
        self._trim(d.rc)
        rect = (d.rc.left, d.rc.top, d.rc.right, d.rc.bottom)
        if rect == self.rect:
            # Explorer olvida las reservas cuando su propia barra cambia de sitio
            if self._reserved() or time.monotonic() - self.last_set < 1:
                return None
            _appbar_message(ABM_REMOVE, d)
            _appbar_message(ABM_NEW, d)
        _appbar_message(ABM_SETPOS, d)
        self.rect, self.last_set = rect, time.monotonic()
        return rect

    def _reserved(self):
        w, r = wintypes.RECT(), self.rect
        user32.SystemParametersInfoW(0x30, 0, ctypes.byref(w), 0)
        return {ABE_TOP: w.top >= r[3], ABE_BOTTOM: w.bottom <= r[1], ABE_LEFT: w.left >= r[2]}[self.edge]

    def _trim(self, rc):
        if self.edge == ABE_TOP:
            rc.bottom = rc.top + self.size
        elif self.edge == ABE_BOTTOM:
            rc.top = rc.bottom - self.size
        else:
            rc.right = rc.left + self.size
            rc.top, rc.bottom = 0, screen_size()[1]  # que no dependa de la barra superior

    def remove(self):
        if self.tray:
            _appbar_message(ABM_REMOVE, _abd(self.hwnd))
            self.tray = self.rect = None


# ---------------------------------------------------------------- efecto translúcido
class _ACCENT(ctypes.Structure):
    _fields_ = [("state", ctypes.c_int), ("flags", ctypes.c_int),
                ("color", ctypes.c_uint), ("anim", ctypes.c_int)]


class _WCAD(ctypes.Structure):
    _fields_ = [("attr", ctypes.c_int), ("data", PTR), ("size", ctypes.c_size_t)]


ACCENT_NONE, ACCENT_BLUR, ACCENT_ACRYLIC = 0, 3, 4


def set_accent(hwnd, state, abgr=0):
    """El mismo mecanismo que usa TranslucentTB."""
    a = _ACCENT(state, 0, abgr, 0)
    d = _WCAD(19, ctypes.cast(ctypes.byref(a), PTR), ctypes.sizeof(a))
    user32.SetWindowCompositionAttribute(hwnd, ctypes.byref(d))


def round_corners(hwnd, on=True):
    v = ctypes.c_int(2 if on else 1)  # DWMWCP_ROUND o DWMWCP_DONOTROUND
    dwmapi.DwmSetWindowAttribute(hwnd, 33, ctypes.byref(v), 4)


# ---------------------------------------------------------------- iconos
class _GUID(ctypes.Structure):
    _fields_ = [("b", ctypes.c_ubyte * 16)]

    def __init__(self, s):
        super().__init__((ctypes.c_ubyte * 16)(*uuid.UUID(s).bytes_le))


class _SIZE(ctypes.Structure):
    _fields_ = [("cx", ctypes.c_long), ("cy", ctypes.c_long)]


class _BITMAP(ctypes.Structure):
    _fields_ = [("type", ctypes.c_long), ("w", ctypes.c_long), ("h", ctypes.c_long), ("wb", ctypes.c_long),
                ("planes", wintypes.WORD), ("bpp", wintypes.WORD), ("bits", PTR)]


class _PROPERTYKEY(ctypes.Structure):
    _fields_ = [("fmtid", _GUID), ("pid", DWORD)]


class _PROPVARIANT(ctypes.Structure):
    _fields_ = [("vt", ctypes.c_ushort), ("r", ctypes.c_ushort * 3), ("ptr", PTR), ("ptr2", PTR)]


_IID_FACTORY = _GUID("bcc18b79-ba16-442f-80c4-8a59c30c463b")
_IID_STORE = _GUID("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99")
_PKEY_AUMID = _PROPERTYKEY(_GUID("9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3"), 5)


def _vcall(obj, index, *args, types=()):
    """Llama al método `index` de la vtable de un objeto COM."""
    vtbl = ctypes.cast(obj, ctypes.POINTER(ctypes.POINTER(PTR))).contents
    return ctypes.WINFUNCTYPE(ctypes.c_long, PTR, *types)(vtbl[index])(obj, *args)


def _hbitmap_to_image(hbm):
    bm = _BITMAP()
    gdi32.GetObjectW(hbm, ctypes.sizeof(bm), ctypes.byref(bm))
    w, h = bm.w, abs(bm.h)
    if not w or not h:
        return None
    header = (ctypes.c_byte * 40)()
    ctypes.memmove(header, b"".join((
        (40).to_bytes(4, "little"), w.to_bytes(4, "little"), (-h).to_bytes(4, "little", signed=True),
        (1).to_bytes(2, "little"), (32).to_bytes(2, "little"))), 16)
    buf = ctypes.create_string_buffer(w * h * 4)
    dc = user32.GetDC(None)
    gdi32.GetDIBits(dc, hbm, 0, h, buf, header, 0)
    user32.ReleaseDC(None, dc)
    raw = buf.raw
    # según la aplicación, Windows entrega el alfa premultiplicado o no
    straight = any(c > a for ch in range(3) for c, a in zip(raw[ch::4], raw[3::4]))
    fmt = QImage.Format.Format_ARGB32 if straight else QImage.Format.Format_ARGB32_Premultiplied
    return QImage(raw, w, h, w * 4, fmt).copy()


def shell_icon(parsing_name, size=96):
    """Icono de un .exe o de una app ('shell:AppsFolder\\<id>'). Requiere COM iniciado."""
    obj = PTR()
    if shell32.SHCreateItemFromParsingName(parsing_name, None, ctypes.byref(_IID_FACTORY), ctypes.byref(obj)) < 0:
        return None
    hbm = PTR()
    try:
        hr = _vcall(obj, 3, _SIZE(size, size), 4, ctypes.byref(hbm), types=(_SIZE, ctypes.c_int, PTR))
        return _hbitmap_to_image(hbm) if hr >= 0 and hbm else None
    finally:
        if hbm:
            gdi32.DeleteObject(hbm)
        _vcall(obj, 2)


def _window_icon(hwnd):
    res = ctypes.c_size_t()
    for kind in (1, 2, 0):  # ICON_BIG, ICON_SMALL2, ICON_SMALL
        if user32.SendMessageTimeoutW(hwnd, 0x7F, kind, 0, 2, 60, ctypes.byref(res)) and res.value:
            return QImage.fromHICON(res.value)
    icon = user32.GetClassLongPtrW(hwnd, -14)
    return QImage.fromHICON(icon) if icon else None


# ---------------------------------------------------------------- ventanas abiertas
def window_text(hwnd):
    b = ctypes.create_unicode_buffer(512)
    user32.GetWindowTextW(hwnd, b, 512)
    return b.value


def window_class(hwnd):
    b = ctypes.create_unicode_buffer(256)
    user32.GetClassNameW(hwnd, b, 256)
    return b.value


def _window_aumid(hwnd):
    store = PTR()
    if shell32.SHGetPropertyStoreForWindow(hwnd, ctypes.byref(_IID_STORE), ctypes.byref(store)) < 0:
        return ""
    pv = _PROPVARIANT()
    try:
        _vcall(store, 5, ctypes.byref(_PKEY_AUMID), ctypes.byref(pv), types=(PTR, PTR))
        return ctypes.wstring_at(pv.ptr) if pv.vt == 31 and pv.ptr else ""
    finally:
        ole32.PropVariantClear(ctypes.byref(pv))
        _vcall(store, 2)


def _process_info(pid):
    """(ruta del exe, AUMID del paquete)"""
    h = kernel32.OpenProcess(0x1000, False, pid)
    if not h:
        return "", ""
    try:
        b, n = ctypes.create_unicode_buffer(1024), DWORD(1024)
        exe = b.value if kernel32.QueryFullProcessImageNameW(h, 0, b, ctypes.byref(n)) else ""
        b2, n2 = ctypes.create_unicode_buffer(512), UINT(512)
        aumid = b2.value if kernel32.GetApplicationUserModelId(h, ctypes.byref(n2), b2) == 0 else ""
        return exe, aumid
    finally:
        kernel32.CloseHandle(h)


class Windows:
    """Ventanas que saldrían en la barra de tareas, agrupadas por aplicación.

    La clave es el id del menú Inicio cuando se conoce; si no, la ruta del .exe."""

    def __init__(self):
        self._ids = {}     # (hwnd, pid) -> (clave, exe, aumid)
        self._icons = {}   # clave -> QImage
        self._order = {}   # clave -> orden de aparición
        self._known = {}   # id o ruta en minúsculas -> id del menú Inicio

    def set_catalog(self, apps):
        for _, app_id, target in apps:
            if target:
                self._known.setdefault(target.lower(), app_id)
        for _, app_id, _ in apps:
            self._known[app_id.lower()] = app_id
        self._ids = {}

    @staticmethod
    def _is_app_window(hwnd):
        if not user32.IsWindowVisible(hwnd):
            return False
        ex = user32.GetWindowLongW(hwnd, -20)
        if ex & 0x80:  # WS_EX_TOOLWINDOW
            return False
        if not ex & 0x40000 and (user32.GetWindow(hwnd, 4) or ex & 0x08000000):
            return False
        cloaked = DWORD()
        dwmapi.DwmGetWindowAttribute(hwnd, 14, ctypes.byref(cloaked), 4)
        return not cloaked.value

    def groups(self):
        """[(clave, [(hwnd, título), ...]), ...]"""
        found = []

        @WNDENUMPROC
        def cb(hwnd, _):
            if self._is_app_window(hwnd):
                title = window_text(hwnd)
                if title and window_class(hwnd) != "Progman":
                    found.append((hwnd, title))
            return True

        user32.EnumWindows(cb, 0)
        out, alive = {}, set()
        for hwnd, title in found:
            pid = DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
            if pid.value == os.getpid():
                continue
            ident = (hwnd, pid.value)
            alive.add(ident)
            if ident not in self._ids:
                exe, aumid = _process_info(pid.value)
                aumid = _window_aumid(hwnd) or aumid
                known = self._known.get(aumid.lower()) or self._known.get(exe.lower())
                self._ids[ident] = (known or aumid or exe or str(hwnd), exe, aumid)
            out.setdefault(self._ids[ident][0], []).append((hwnd, title))
        self._ids = {k: v for k, v in self._ids.items() if k in alive}
        for key in out:
            self._order.setdefault(key, len(self._order) and max(self._order.values()) + 1)
        self._order = {k: v for k, v in self._order.items() if k in out}
        # sorted() por hwnd: la lista no cambia de orden al cambiar de ventana
        return [(k, sorted(out[k])) for k in sorted(out, key=self._order.get)]

    def forget_icons(self):
        self._icons = {}

    def resolve(self, app_id):
        return self._known.get(app_id.lower(), app_id)

    def exe(self, key):
        return next((e for k, e, _ in self._ids.values() if k == key), "")

    def icon(self, key, hwnd):
        if key not in self._icons:
            exe, aumid = next(((e, a) for k, e, a in self._ids.values() if k == key), ("", ""))
            img = shell_icon("shell:AppsFolder\\" + aumid) if aumid else None
            img = img or _window_icon(hwnd) or (shell_icon(exe) if exe else None)
            if img is None or img.isNull():
                return None
            self._icons[key] = img
        return self._icons[key]


def activate(hwnd):
    if user32.IsIconic(hwnd):
        user32.ShowWindowAsync(hwnd, 9)
    user32.SetForegroundWindow(hwnd)


def minimize(hwnd):
    user32.ShowWindowAsync(hwnd, 6)


def close_window(hwnd):
    user32.PostMessageW(hwnd, 0x10, 0, 0)


_SHELL_CLASSES = {"Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "ForegroundStaging",
                  "XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "Windows.UI.Core.CoreWindow"}


def foreground_is_fullscreen():
    fg = user32.GetForegroundWindow()
    if not fg or window_class(fg) in _SHELL_CLASSES:
        return False
    r = wintypes.RECT()
    user32.GetWindowRect(fg, ctypes.byref(r))
    sw, sh = screen_size()
    return r.left <= 0 and r.top <= 0 and r.right >= sw and r.bottom >= sh


def send_keys(*vks):
    for vk in vks:
        user32.keybd_event(vk, 0, 0, 0)
    for vk in reversed(vks):
        user32.keybd_event(vk, 0, 2, 0)


# ---------------------------------------------------------------- energía y red
def suspend():
    threading.Thread(target=powrprof.SetSuspendState, args=(0, 0, 0), daemon=True).start()


def battery_status():
    """(porcentaje, conectado a la corriente, ahorro de batería) o None si no hay batería."""
    b = psutil.sensors_battery()
    if not b:
        return None
    raw = (ctypes.c_ubyte * 12)()  # SYSTEM_POWER_STATUS; el cuarto byte es el ahorro de batería
    kernel32.GetSystemPowerStatus(raw)
    return min(100, round(b.percent)), bool(b.power_plugged), raw[3] == 1


def network_state():
    """(tipo, barras): 'wifi' con 0-5 barras, 'eth', 'limitada' (sin Internet) o None. La misma
    información que usa el icono de red de Windows."""
    try:
        from winrt.windows.networking.connectivity import NetworkInformation
        p = NetworkInformation.get_internet_connection_profile()
        if not p:
            return None, 0
        if int(p.get_network_connectivity_level()) < 3:
            return "limitada", 0
        if p.is_wlan_connection_profile:
            bars = p.get_signal_bars()
            return "wifi", 5 if bars is None else int(bars)
        return "eth", 0
    except Exception:
        return None, 0


# ---------------------------------------------------------------- audio y brillo
def _endpoint():
    from pycaw.pycaw import AudioUtilities
    return AudioUtilities.GetSpeakers().EndpointVolume


def get_volume():
    """(0-100, silenciado) o None si no hay salida de audio."""
    try:
        v = _endpoint()
        return round(v.GetMasterVolumeLevelScalar() * 100), bool(v.GetMute())
    except Exception:
        return None


def set_volume(pct):
    try:
        v = _endpoint()
        v.SetMasterVolumeLevelScalar(max(0, min(100, pct)) / 100, None)
        if pct > 0 and v.GetMute():
            v.SetMute(0, None)
    except Exception:
        pass


def toggle_mute():
    try:
        v = _endpoint()
        v.SetMute(0 if v.GetMute() else 1, None)
    except Exception:
        pass


def _wmi(query):
    import comtypes.client
    return list(comtypes.client.CoGetObject(r"winmgmts:\\.\root\wmi").ExecQuery(query))


def get_brightness():
    """0-100, o None si la pantalla no lo permite (monitores externos)."""
    try:
        return int(_wmi("SELECT * FROM WmiMonitorBrightness")[0].Properties_("CurrentBrightness").Value)
    except Exception:
        return None


def set_brightness(pct):
    try:
        for o in _wmi("SELECT * FROM WmiMonitorBrightnessMethods"):
            p = o.Methods_("WmiSetBrightness").InParameters.SpawnInstance_()
            p.Properties_("Brightness").Value = int(pct)
            p.Properties_("Timeout").Value = 0
            o.ExecMethod_("WmiSetBrightness", p)
        return True
    except Exception:
        return False


# ---------------------------------------------------------------- inicio con Windows
RUN_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"


def autostart_enabled():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY) as k:
            winreg.QueryValueEx(k, APP_NAME)
            return True
    except OSError:
        return False


def set_autostart(enabled, script):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_SET_VALUE) as k:
        if enabled:
            pyw = os.path.join(os.path.dirname(sys.executable), "pythonw.exe")
            exe = pyw if os.path.exists(pyw) else sys.executable
            command = f'"{sys.executable}"' if guardian.FROZEN else f'"{exe}" "{script}"'
            winreg.SetValueEx(k, APP_NAME, 0, winreg.REG_SZ, command)
        else:
            try:
                winreg.DeleteValue(k, APP_NAME)
            except OSError:
                pass


# ---------------------------------------------------------------- aplicaciones instaladas
class AppCatalog(QObject):
    """Lee el menú Inicio en segundo plano (incluye las apps de la Store)."""
    loaded = Signal(list)            # [(nombre, id, ruta del .exe), ...]
    icon_ready = Signal(str, QImage)  # id, icono
    _SKIP_EXT = (".html", ".htm", ".url", ".txt", ".chm", ".pdf", ".rtf")
    _SKIP_WORDS = ("uninstall", "desinstalar", "readme", "http://", "https://")

    def start(self):
        threading.Thread(target=self._run, daemon=True).start()

    def _run(self):
        import comtypes
        import comtypes.client
        comtypes.CoInitialize()
        try:
            items = comtypes.client.CreateObject("Shell.Application", dynamic=True) \
                .NameSpace("shell:AppsFolder").Items()
            apps = []
            for i in range(items.Count):
                it = items.Item(i)
                name, path = it.Name, it.Path
                low = f"{name} {path}".lower()
                if path.lower().endswith(self._SKIP_EXT) or any(w in low for w in self._SKIP_WORDS):
                    continue
                try:
                    target = it.ExtendedProperty("System.Link.TargetParsingPath") or ""
                except Exception:
                    target = ""
                apps.append((name, path, target))
            apps.sort(key=lambda a: a[0].lower())
            self.loaded.emit(apps)
            for _, path, _ in apps:
                img = shell_icon("shell:AppsFolder\\" + path)
                if img:
                    self.icon_ready.emit(path, img)
        except Exception:
            self.loaded.emit([])


def launch(app_id):
    os.startfile(app_id if os.path.isabs(app_id) else "shell:AppsFolder\\" + app_id)


def shortcut_target(path):
    """Ruta del programa al que apunta un .lnk."""
    import comtypes.client
    try:
        return comtypes.client.CreateObject("WScript.Shell", dynamic=True).CreateShortcut(path).TargetPath
    except Exception:
        return ""


def pinned_in_taskbar(apps):
    """Ids de las aplicaciones que el usuario tenía ancladas en la barra de Windows."""
    folder = os.path.expandvars(r"%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
    try:
        names = {os.path.splitext(f)[0].lower(): os.path.join(folder, f) for f in os.listdir(folder)}
    except OSError:
        names = {}
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,
                            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband") as k:
            blob = winreg.QueryValueEx(k, "Favorites")[0]
    except OSError:
        blob = b""
    found = {}
    for name, app_id, _ in apps:
        pos = blob.find(app_id.encode("utf-16le")) if "!" in app_id else -1
        if pos < 0 and name.lower() in names:
            pos = max(0, blob.find((name + ".lnk").encode("utf-16le")))
        if pos >= 0:
            found.setdefault(app_id, pos)
            names.pop(name.lower(), None)
    for name, link in names.items():  # programas que no están en el menú Inicio (portables)
        target = shortcut_target(link)
        if target and all(target.lower() != t.lower() for _, i, t in apps if i in found):
            found[target] = max(0, blob.lower().find((name + ".lnk").encode("utf-16le")))
    return sorted(found, key=found.get)


# ---------------------------------------------------------------- procesos que más consumen
class TopProcesses(QObject):
    ready = Signal(list)  # [(nombre, cpu %, bytes de RAM), ...]

    def __init__(self):
        super().__init__()
        self._prev, self._t, self._busy = {}, 0.0, False

    def refresh(self):
        if not self._busy:
            self._busy = True
            threading.Thread(target=self._run, daemon=True).start()

    def _run(self):
        try:
            now, cur, agg = time.monotonic(), {}, {}
            span = (now - self._t) * (psutil.cpu_count() or 1)
            for p in psutil.process_iter(["name", "cpu_times", "memory_info"]):
                i = p.info
                if not p.pid or not i["cpu_times"] or not i["memory_info"]:
                    continue
                cur[p.pid] = used = i["cpu_times"].user + i["cpu_times"].system
                a = agg.setdefault(i["name"] or "?", [0.0, 0])
                a[0] += max(0.0, used - self._prev.get(p.pid, used))
                a[1] += i["memory_info"].rss
            first = not self._prev
            self._prev, self._t = cur, now
            rows = [(n, 0.0 if first else c / span * 100, m) for n, (c, m) in agg.items()]
            rows.sort(key=lambda r: (round(r[1]), r[2]), reverse=True)
            self.ready.emit(rows[:5])
        finally:
            self._busy = False


# ---------------------------------------------------------------- música, Wi-Fi y Bluetooth (WinRT)
class Media(QObject):
    """Sesión multimedia actual: Spotify, YouTube en el navegador, etc."""
    changed = Signal(object)  # dict o None
    radios = Signal(dict)     # {'wifi': bool, 'bluetooth': bool}
    _KINDS = {1: "wifi", 3: "bluetooth"}

    def __init__(self):
        super().__init__()
        self._loop = asyncio.new_event_loop()
        self._session = None
        self._key, self._thumb, self._retries = None, b"", 0

    def start(self):
        threading.Thread(target=self._thread, daemon=True).start()

    def _thread(self):
        ole32.CoInitializeEx(None, 0)  # MTA
        asyncio.set_event_loop(self._loop)
        self._loop.create_task(self._poll())
        self._loop.run_forever()

    def _submit(self, coro):
        asyncio.run_coroutine_threadsafe(coro, self._loop)

    async def _poll(self):
        from winrt.windows.media.control import GlobalSystemMediaTransportControlsSessionManager as Manager
        manager = None
        while True:
            try:
                manager = manager or await Manager.request_async()
                self._session = manager.get_current_session()
                self.changed.emit(await self._read(self._session) if self._session else None)
            except Exception:
                self.changed.emit(None)
                manager = None
            await asyncio.sleep(1)

    async def _read(self, s):
        p = await s.try_get_media_properties_async()
        if not p or not p.title:
            return None
        key = (s.source_app_user_model_id, p.title, p.artist)
        if key != self._key:
            self._key, self._thumb, self._retries = key, b"", 4
        if self._retries:  # la carátula suele llegar un poco después que el título
            self._retries -= 1
            self._thumb = await self._read_thumb(p.thumbnail) or self._thumb
        playing = int(s.get_playback_info().playback_status) == 4
        t = s.get_timeline_properties()
        pos, total = t.position.total_seconds(), t.end_time.total_seconds()
        if playing and total:
            pos += max(0.0, (datetime.now(timezone.utc) - t.last_updated_time).total_seconds())
        info = s.get_playback_info()
        can = info.controls
        return {"can_seek": bool(total and can.is_playback_position_enabled),
                "shuffle": bool(info.is_shuffle_active) if can.is_shuffle_enabled else None,
                "repeat": int(info.auto_repeat_mode or 0) if can.is_repeat_enabled else None,  # 0 no, 1 una, 2 todas
                "title": p.title, "artist": p.artist, "album": p.album_title, "playing": playing,
                "pos": min(pos, total), "total": total, "thumb": self._thumb,
                "app": s.source_app_user_model_id}

    @staticmethod
    async def _read_thumb(ref):
        if not ref:
            return b""
        try:
            from winrt.windows.storage.streams import Buffer, InputStreamOptions
            stream = await ref.open_read_async()
            buf = Buffer(stream.size)
            await stream.read_async(buf, buf.capacity, InputStreamOptions.READ_AHEAD)
            return bytes(buf)
        except Exception:
            return b""

    def command(self, name, value=None):
        """name: 'toggle', 'next', 'previous', 'shuffle', 'repeat' o 'seek' (value en segundos)"""
        async def run():
            s = self._session
            if s:
                try:
                    if name == "seek":
                        await s.try_change_playback_position_async(int(value * 10_000_000))
                    elif name == "shuffle":
                        await s.try_change_shuffle_active_async(not s.get_playback_info().is_shuffle_active)
                    elif name == "repeat":
                        from winrt.windows.media import MediaPlaybackAutoRepeatMode as Mode
                        now = int(s.get_playback_info().auto_repeat_mode or 0)
                        await s.try_change_auto_repeat_mode_async(Mode({0: 2, 2: 1, 1: 0}[now]))
                    else:
                        await {"toggle": s.try_toggle_play_pause_async, "next": s.try_skip_next_async,
                               "previous": s.try_skip_previous_async}[name]()
                    await asyncio.sleep(0.15)
                    self.changed.emit(await self._read(s))
                except Exception:
                    pass
        self._submit(run())

    def refresh_radios(self):
        self._submit(self._radios())

    def set_radio(self, kind, on):
        self._submit(self._radios(kind, on))

    async def _radios(self, kind=None, on=None):
        try:
            from winrt.windows.devices.radios import Radio, RadioState
            if kind:
                await Radio.request_access_async()
            out = {}
            for r in await Radio.get_radios_async():
                k = self._KINDS.get(int(r.kind))
                if not k:
                    continue
                if k == kind:
                    await r.set_state_async(RadioState.ON if on else RadioState.OFF)
                out[k] = int(r.state) == 1
            self.radios.emit(out)
        except Exception:
            self.radios.emit({})


# ---------------------------------------------------------------- colores de Windows
PERSONALIZE = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"


def _reg(path, name, default):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as k:
            return winreg.QueryValueEx(k, name)[0]
    except OSError:
        return default


def windows_colors():
    """(color de acento '#rrggbb', modo oscuro)"""
    c = _reg(r"Software\Microsoft\Windows\DWM", "AccentColor", 0xFFD47800) & 0xFFFFFFFF  # AABBGGRR
    return (f"#{c & 0xFF:02x}{c >> 8 & 0xFF:02x}{c >> 16 & 0xFF:02x}",
            not _reg(PERSONALIZE, "SystemUsesLightTheme", 0))


def set_dark_mode(dark):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, PERSONALIZE, 0, winreg.KEY_SET_VALUE) as k:
        for name in ("AppsUseLightTheme", "SystemUsesLightTheme"):
            winreg.SetValueEx(k, name, 0, winreg.REG_DWORD, 0 if dark else 1)
    threading.Thread(target=guardian.broadcast_setting, args=("ImmersiveColorSet",), daemon=True).start()


# ---------------------------------------------------------------- escritorios virtuales
def desktops():
    """(cuántos hay, índice del actual)"""
    key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops"
    ids, cur = _reg(key, "VirtualDesktopIDs", b""), _reg(key, "CurrentVirtualDesktop", b"")
    n = max(1, len(ids) // 16)
    return n, next((i for i in range(n) if ids[i * 16:i * 16 + 16] == cur), 0)


def go_to_desktop(index):
    step = index - desktops()[1]
    for _ in range(abs(step)):
        send_keys(0x5B, 0x11, 0x27 if step > 0 else 0x25)  # Win+Ctrl+flecha


def new_desktop():
    send_keys(0x5B, 0x11, 0x44)  # Win+Ctrl+D


def close_desktop():
    send_keys(0x5B, 0x11, 0x73)  # Win+Ctrl+F4


# ---------------------------------------------------------------- acciones sobre la ventana activa
_proto(user32, "IsZoomed", BOOL, HWND)


def force_foreground(hwnd):
    """Windows solo cede el foco a quien generó la última entrada: se envía una tecla sin función."""
    user32.keybd_event(0xE8, 0, 0, 0)
    user32.keybd_event(0xE8, 0, 2, 0)
    user32.SetForegroundWindow(hwnd)


def is_topmost(hwnd):
    return bool(user32.GetWindowLongW(hwnd, -20) & 8)


def set_topmost(hwnd, on):
    user32.SetWindowPos(hwnd, -1 if on else -2, 0, 0, 0, 0, 0x13)


def toggle_maximized(hwnd):
    user32.ShowWindowAsync(hwnd, 9 if user32.IsZoomed(hwnd) else 3)


def raw_rect(hwnd):
    r = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    return r.left, r.top, r.right, r.bottom


def window_rect(hwnd):
    r = wintypes.RECT()
    dwmapi.DwmGetWindowAttribute(hwnd, 9, ctypes.byref(r), 16)  # sin la sombra
    return r.left, r.top, r.right, r.bottom


def app_audio(exe):
    """Controles de volumen de una aplicación (vacío si no está usando el audio)."""
    out = []
    try:
        from pycaw.pycaw import AudioUtilities
        for s in AudioUtilities.GetAllSessions():
            if s.ProcessId and exe and _process_info(s.ProcessId)[0].lower() == exe.lower():
                out.append(s.SimpleAudioVolume)
    except Exception:
        pass
    return out


def spotify_like(hwnd, later):
    """Spotify no ofrece "me gusta" a otras aplicaciones: se usa su atajo Alt+Mayús+B, que necesita
    tener la ventana delante un instante. later(ms, función) programa el paso siguiente."""
    prev, was_min = user32.GetForegroundWindow(), bool(user32.IsIconic(hwnd))
    activate(hwnd)

    def press():
        if user32.GetForegroundWindow() == hwnd:
            send_keys(0x12, 0x10, 0x42)
        later(250, back)

    def back():
        if was_min:
            minimize(hwnd)
        if prev and prev != hwnd:
            user32.SetForegroundWindow(prev)
    later(350, press)


# ---------------------------------------------------------------- papelera
class _BININFO(ctypes.Structure):
    _fields_ = [("size", DWORD), ("bytes", ctypes.c_int64), ("items", ctypes.c_int64)]


def trash_has_items():
    q = _BININFO(ctypes.sizeof(_BININFO))
    return shell32.SHQueryRecycleBinW(None, ctypes.byref(q)) == 0 and q.items > 0


def empty_trash():
    shell32.SHEmptyRecycleBinW(None, None, 0)  # Windows pide confirmación


# ---------------------------------------------------------------- miniaturas en vivo
class _THUMB(ctypes.Structure):
    _fields_ = [("flags", DWORD), ("dest", wintypes.RECT), ("src", wintypes.RECT),
                ("opacity", ctypes.c_ubyte), ("visible", BOOL), ("client", BOOL)]


_proto(dwmapi, "DwmRegisterThumbnail", ctypes.c_long, HWND, HWND, ctypes.POINTER(PTR))
_proto(dwmapi, "DwmUnregisterThumbnail", ctypes.c_long, PTR)
_proto(dwmapi, "DwmUpdateThumbnailProperties", ctypes.c_long, PTR, ctypes.POINTER(_THUMB))


class Thumbnail:
    def __init__(self, dest, src):
        self.h = PTR()
        self.ok = dwmapi.DwmRegisterThumbnail(dest, src, ctypes.byref(self.h)) == 0

    def place(self, x, y, w, h):
        if self.ok:
            p = _THUMB(flags=1 | 4 | 8, dest=wintypes.RECT(x, y, x + w, y + h), opacity=255, visible=True)
            dwmapi.DwmUpdateThumbnailProperties(self.h, ctypes.byref(p))

    def close(self):
        if self.ok:
            dwmapi.DwmUnregisterThumbnail(self.h)
            self.ok = False
