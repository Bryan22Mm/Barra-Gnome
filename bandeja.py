"""
Iconos de la bandeja del sistema y tecla Windows.

TrayHost crea una ventana "Shell_TrayWnd" por delante de la de Explorer. Las aplicaciones le
envían sus iconos; se guarda una copia y se reenvía todo a Explorer, que sigue funcionando igual.

Autor: Bryan Magos
"""
import ctypes
import os
import struct
import threading
from ctypes import wintypes as wt

from PySide6.QtCore import QObject, Signal
from PySide6.QtGui import QImage

import guardian
import sistema
from sistema import _process_info, _proto, kernel32, user32

LRESULT = ctypes.c_ssize_t
WNDPROC = ctypes.WINFUNCTYPE(LRESULT, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
HOOKPROC = ctypes.WINFUNCTYPE(LRESULT, ctypes.c_int, wt.WPARAM, wt.LPARAM)


class WNDCLASS(ctypes.Structure):
    _fields_ = [("style", wt.UINT), ("proc", WNDPROC), ("cls", ctypes.c_int), ("wnd", ctypes.c_int),
                ("inst", wt.HINSTANCE), ("icon", wt.HANDLE), ("cursor", wt.HANDLE), ("bg", wt.HANDLE),
                ("menu", wt.LPCWSTR), ("name", wt.LPCWSTR)]


class COPYDATA(ctypes.Structure):
    _fields_ = [("kind", ctypes.c_size_t), ("size", wt.DWORD), ("ptr", ctypes.c_void_p)]


class KBDLL(ctypes.Structure):
    _fields_ = [("vk", wt.DWORD), ("scan", wt.DWORD), ("flags", wt.DWORD), ("time", wt.DWORD),
                ("extra", ctypes.c_size_t)]


_proto(user32, "DefWindowProcW", LRESULT, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
_proto(user32, "RegisterClassW", wt.ATOM, ctypes.POINTER(WNDCLASS))
_proto(user32, "CreateWindowExW", wt.HWND, wt.DWORD, wt.LPCWSTR, wt.LPCWSTR, wt.DWORD, ctypes.c_int,
       ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.HWND, wt.HANDLE, wt.HINSTANCE, ctypes.c_void_p)
_proto(user32, "DestroyWindow", wt.BOOL, wt.HWND)
_proto(user32, "GetMessageW", ctypes.c_int, ctypes.POINTER(wt.MSG), wt.HWND, wt.UINT, wt.UINT)
_proto(user32, "DispatchMessageW", LRESULT, ctypes.POINTER(wt.MSG))
_proto(user32, "SendNotifyMessageW", wt.BOOL, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
_proto(user32, "SetTimer", ctypes.c_size_t, wt.HWND, ctypes.c_size_t, wt.UINT, ctypes.c_void_p)
_proto(user32, "ChangeWindowMessageFilterEx", wt.BOOL, wt.HWND, wt.UINT, wt.DWORD, ctypes.c_void_p)
_proto(user32, "SetWindowsHookExW", wt.HANDLE, ctypes.c_int, HOOKPROC, wt.HINSTANCE, wt.DWORD)
_proto(user32, "CallNextHookEx", LRESULT, wt.HANDLE, ctypes.c_int, wt.WPARAM, wt.LPARAM)
_proto(user32, "UnhookWindowsHookEx", wt.BOOL, wt.HANDLE)
_proto(user32, "PostThreadMessageW", wt.BOOL, wt.DWORD, wt.UINT, wt.WPARAM, wt.LPARAM)
_proto(kernel32, "GetModuleHandleW", wt.HMODULE, wt.LPCWSTR)

WM_COPYDATA, WM_TIMER, WM_COMMAND, WM_USER, WM_QUIT = 0x4A, 0x113, 0x111, 0x400, 0x12
WM_MASK = 0x8001
# Volumen, red, batería, ubicación: la barra ya los muestra por su cuenta
_OWN_GUIDS = tuple(f"7{n}ae2078e323294282c1e41cb67d5b9c" for n in "34567")


class _LoopThread(QObject):
    """Hilo con su propio bucle de mensajes de Windows."""

    def __init__(self):
        super().__init__()
        self._thread, self._tid = None, 0

    def start(self):
        if self._thread:
            return
        ready = threading.Event()
        self._thread = threading.Thread(target=self._run, args=(ready,), daemon=True)
        self._thread.start()
        ready.wait(3)

    def stop(self):
        if self._thread:
            user32.PostThreadMessageW(self._tid, WM_QUIT, 0, 0)
            self._thread.join(2)
            self._thread = None

    def _run(self, ready):
        self._tid = kernel32.GetCurrentThreadId()
        try:
            self._setup()
        finally:
            ready.set()
        msg = wt.MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            if msg.message == WM_MASK:
                user32.keybd_event(WinKey.MASK, 0, 0, 0)
                user32.keybd_event(WinKey.MASK, 0, 2, 0)
            else:
                user32.DispatchMessageW(ctypes.byref(msg))
        self._teardown()


class TrayHost(_LoopThread):
    changed = Signal(list)  # [icono, ...]; cada icono es un dict

    _class_proc = None  # la clase de ventana solo se registra una vez

    def __init__(self):
        super().__init__()
        self._icons, self._hwnd = {}, None

    def _setup(self):
        inst = kernel32.GetModuleHandleW(None)
        self._icons = {}
        if TrayHost._class_proc is None:
            TrayHost._class_proc = WNDPROC(self._proc)
            wc = WNDCLASS(proc=TrayHost._class_proc, inst=inst, name="Shell_TrayWnd")
            user32.RegisterClassW(ctypes.byref(wc))
        self._hwnd = user32.CreateWindowExW(0x08000088, "Shell_TrayWnd", "", 0x80000000,
                                            0, 0, 0, 0, None, None, inst, None)
        user32.ChangeWindowMessageFilterEx(self._hwnd, WM_COPYDATA, 1, None)
        self._to_front()
        user32.SetTimer(self._hwnd, 1, 1000, None)
        self._ticks = 0
        sistema.tray_window = self._hwnd

    def _teardown(self):
        sistema.tray_window = None
        user32.DestroyWindow(self._hwnd)
        self._hwnd = None
        self._icons = {}
        self.changed.emit([])

    def _to_front(self):
        user32.SetWindowPos(self._hwnd, -1, 0, 0, 0, 0, 0x13)

    def _proc(self, hwnd, msg, wp, lp):
        try:
            if msg == WM_COPYDATA:
                cd = ctypes.cast(lp, ctypes.POINTER(COPYDATA)).contents
                kind = cd.kind
                handled = False
                if kind == 1:
                    try:
                        handled = self._notify(ctypes.string_at(cd.ptr, cd.size))
                    except (struct.error, ValueError):
                        pass
                res = ctypes.c_size_t()
                tray = guardian.taskbar_hwnd()
                if tray:
                    user32.SendMessageTimeoutW(tray, msg, wp, lp, 2, 2000, ctypes.byref(res))
                return 1 if handled else ctypes.c_ssize_t(res.value).value
            if msg == WM_TIMER:
                self._ticks += 1
                # con la barra de Windows ya quieta, pide a las aplicaciones que registren su icono
                if self._ticks == 3 or (self._ticks in (8, 20) and not self._icons):
                    self._to_front()
                    user32.SendNotifyMessageW(0xFFFF, user32.RegisterWindowMessageW("TaskbarCreated"), 0, 0)
                if user32.FindWindowW("Shell_TrayWnd", None) != hwnd:
                    self._to_front()
                dead = [k for k, i in self._icons.items() if not user32.IsWindow(i["hwnd"])]
                for k in dead:
                    del self._icons[k]
                if dead:
                    self._emit()
                return 0
            if msg == WM_COMMAND or WM_USER <= msg < 0x8000:
                tray = guardian.taskbar_hwnd()
                if tray:
                    user32.PostMessageW(tray, msg, wp, lp)
                return 0
        except Exception:
            pass
        return user32.DefWindowProcW(hwnd, msg, wp, lp)

    def _notify(self, d):
        """Interpreta un mensaje de Shell_NotifyIcon. True si se aceptó."""
        sig, op, _, hwnd, uid, flags, callback, hicon = struct.unpack_from("<8I", d)
        if sig != 0x34753423:
            return False
        guid = d[944:960].hex() if flags & 0x20 and len(d) >= 960 else ""
        key = guid or (hwnd, uid)
        if guid in _OWN_GUIDS:
            return False
        if op == 2:  # NIM_DELETE
            if self._icons.pop(key, None):
                self._emit()
            return True
        icon = self._icons.get(key)
        if op == 4:  # NIM_SETVERSION
            if icon:
                icon["version"] = struct.unpack_from("<I", d, 808)[0]
            return bool(icon)
        if op not in (0, 1) or (icon is None and not hwnd):
            return False
        if icon is None:
            icon = self._icons[key] = {"hwnd": hwnd, "uid": uid, "callback": 0, "image": None,
                                       "tip": "", "version": 0, "hidden": False, "guid": guid,
                                       "exe": self._owner(hwnd)}
        before = dict(icon)
        if hwnd:
            icon["hwnd"], icon["uid"] = hwnd, uid
        if flags & 1:
            icon["callback"] = callback
        if flags & 2 and hicon:
            img = QImage.fromHICON(hicon)
            if not img.isNull():
                icon["image"] = img
        if flags & 4:
            icon["tip"] = d[32:288].decode("utf-16le", "replace").split("\0")[0]
        if flags & 8:
            state, mask = struct.unpack_from("<2I", d, 288)
            if mask & 1:
                icon["hidden"] = bool(state & 1)
        if icon != before or op == 0:
            self._emit()
        return True

    @staticmethod
    def _owner(hwnd):
        pid = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        return "barra" if pid.value == os.getpid() else _process_info(pid.value)[0].lower()

    def _emit(self):
        """Cada icono lleva un id estable entre reinicios: su GUID o el programa (y el número, si tiene varios)."""
        out, seen = [], {}
        for i in self._icons.values():
            n = seen[i["exe"]] = seen.get(i["exe"], 0) + 1
            if i["image"] and not i["hidden"]:
                out.append({**i, "id": i["guid"] or (i["exe"] if n == 1 else f"{i['exe']}#{n}")})
        self.changed.emit(out)


def tray_click(icon, button):
    """Reenvía el clic a la aplicación dueña del icono. button: 'left', 'right' o 'double'."""
    pt, pid = wt.POINT(), wt.DWORD()
    user32.GetCursorPos(ctypes.byref(pt))
    user32.GetWindowThreadProcessId(icon["hwnd"], ctypes.byref(pid))
    user32.AllowSetForegroundWindow(pid.value)
    v = icon["version"]
    msgs = {"left": [0x201, 0x202], "right": [0x204, 0x205], "double": [0x203, 0x202]}[button]
    if v >= 3 and button != "double":
        msgs.append(0x400 if button == "left" else 0x7B)
    for m in msgs:
        if v >= 4:
            wp, lp = (pt.x & 0xFFFF) | (pt.y & 0xFFFF) << 16, m | (icon["uid"] & 0xFFFF) << 16
        else:
            wp, lp = icon["uid"], m
        user32.PostMessageW(icon["hwnd"], icon["callback"], wp, lp)


class WinKey(_LoopThread):
    """Detecta la tecla Windows pulsada sola. No guarda ni bloquea ninguna tecla: solo intercala
    una tecla sin función para que Windows no abra el menú Inicio. Win+E, Win+L, etc. siguen igual."""
    pressed = Signal()
    MASK = 0xE8  # código sin asignar

    def __init__(self):
        super().__init__()
        self._hook = None
        self._down = self._alone = False
        self.accept_injected = False  # solo para pruebas

    def _setup(self):
        self._cb = HOOKPROC(self._proc)
        self._hook = user32.SetWindowsHookExW(13, self._cb, kernel32.GetModuleHandleW(None), 0)

    def _teardown(self):
        user32.UnhookWindowsHookEx(self._hook)
        self._down = False

    def _proc(self, code, wp, lp):
        if code == 0:
            k = ctypes.cast(lp, ctypes.POINTER(KBDLL)).contents
            if k.vk != self.MASK and (not k.flags & 0x10 or self.accept_injected):
                up = wp in (0x101, 0x105)
                if k.vk in (0x5B, 0x5C):
                    if up:
                        if self._down and self._alone:
                            self.pressed.emit()
                        self._down = False
                    elif not self._down:
                        self._down = True
                        # Ctrl, Alt o Mayús ya pulsadas: es un atajo, no la tecla sola
                        self._alone = not any(user32.GetAsyncKeyState(v) & 0x8000 for v in (0x10, 0x11, 0x12))
                        # se envía al salir de aquí: dentro del gancho llegaría antes que la tecla Windows
                        user32.PostThreadMessageW(self._tid, WM_MASK, 0, 0)
                elif not up:
                    self._alone = False
        return user32.CallNextHookEx(None, code, wp, lp)
