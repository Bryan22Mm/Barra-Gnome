"""
Oculta la barra de tareas de Windows y la deja como estaba al terminar.

También es un proceso aparte (guardian.py --vigilar PID): si la barra superior se cierra
de golpe, devuelve la barra de Windows. Para recuperarla a mano:  python guardian.py --restaurar

Solo usa la librería estándar.

Autor: Bryan Magos
"""
import ctypes
import json
import os
import subprocess
import sys
import time
import winreg
from ctypes import wintypes

AUTHOR, VERSION = "Bryan Magos", "1.0"
MUTEX = "Local\\BarraSuperiorUbuntu"
FROZEN = getattr(sys, "frozen", False)  # True dentro del .exe
DATA_DIR = os.path.join(os.environ["LOCALAPPDATA"], "BarraSuperior") if FROZEN else \
    os.path.dirname(os.path.abspath(__file__))
os.makedirs(DATA_DIR, exist_ok=True)
STATE_FILE = os.path.join(DATA_DIR, "barra_windows_original.json")
ADVANCED = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"
BOTTOM = 3

user32 = ctypes.WinDLL("user32")
shell32 = ctypes.WinDLL("shell32")
kernel32 = ctypes.WinDLL("kernel32")
HWND, DWORD = wintypes.HWND, wintypes.DWORD
user32.FindWindowExW.restype = HWND
user32.FindWindowExW.argtypes = [HWND, HWND, wintypes.LPCWSTR, wintypes.LPCWSTR]
user32.GetShellWindow.restype = HWND
user32.GetWindowThreadProcessId.argtypes = [HWND, ctypes.POINTER(DWORD)]
user32.IsWindowVisible.argtypes = [HWND]
user32.ShowWindowAsync.argtypes = [HWND, ctypes.c_int]
user32.GetWindowRect.argtypes = [HWND, ctypes.POINTER(wintypes.RECT)]
user32.SendMessageTimeoutW.argtypes = [HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM,
                                       wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t)]
kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.WaitForSingleObject.argtypes = [wintypes.HANDLE, DWORD]
kernel32.OpenMutexW.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]


class APPBARDATA(ctypes.Structure):
    _fields_ = [("cbSize", DWORD), ("hWnd", HWND), ("uCallbackMessage", wintypes.UINT),
                ("uEdge", wintypes.UINT), ("rc", wintypes.RECT), ("lParam", wintypes.LPARAM)]


shell32.SHAppBarMessage.argtypes = [DWORD, ctypes.POINTER(APPBARDATA)]
shell32.SHAppBarMessage.restype = ctypes.c_size_t


def _pid(hwnd):
    p = DWORD()
    user32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
    return p.value


def taskbar_hwnd():
    """La barra de Explorer, no la ventana del mismo nombre que crea bandeja.py."""
    shell = user32.GetShellWindow()
    if not shell:
        return None
    explorer, h = _pid(shell), None
    while True:
        h = user32.FindWindowExW(None, h, "Shell_TrayWnd", None)
        if not h or _pid(h) == explorer:
            return h


def autohide(value=None):
    d = APPBARDATA()
    d.cbSize = ctypes.sizeof(d)
    state = shell32.SHAppBarMessage(4, ctypes.byref(d))
    if value is None:
        return bool(state & 1)
    d.hWnd = taskbar_hwnd()
    d.lParam = (state | 1) if value else (state & ~1)
    shell32.SHAppBarMessage(10, ctypes.byref(d))


def broadcast_setting(name):
    res, s = ctypes.c_size_t(), ctypes.create_unicode_buffer(name)
    user32.SendMessageTimeoutW(0xFFFF, 0x1A, 0, ctypes.addressof(s), 2, 500, ctypes.byref(res))


def location(value=None):
    """0 izquierda, 1 arriba, 2 derecha, 3 abajo"""
    if value is None:
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, ADVANCED) as k:
                return winreg.QueryValueEx(k, "TaskbarLocation")[0]
        except OSError:
            return BOTTOM
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, ADVANCED, 0, winreg.KEY_SET_VALUE) as k:
        winreg.SetValueEx(k, "TaskbarLocation", 0, winreg.REG_DWORD, value)
    broadcast_setting("TraySettings")


def _is_horizontal(hwnd):
    r = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    return r.right - r.left > r.bottom - r.top


_last_try = 0.0


def keep_hidden():
    """Se llama a menudo. Windows solo permite auto-ocultar la barra si está abajo, así que
    primero la mueve (guardando cómo estaba) y después la oculta del todo."""
    global _last_try
    tray = taskbar_hwnd()
    if not tray:
        return
    if user32.IsWindowVisible(tray):
        user32.ShowWindowAsync(tray, 0)
    if time.monotonic() - _last_try < 1.5:
        return
    _last_try = time.monotonic()
    loc, auto = location(), autohide()
    if loc == BOTTOM and auto and os.path.exists(STATE_FILE):
        return
    if not os.path.exists(STATE_FILE):
        with open(STATE_FILE, "w", encoding="utf-8") as f:
            json.dump({"posicion": loc, "autoocultar": auto}, f)
    if loc != BOTTOM:
        location(BOTTOM)
    elif not auto and _is_horizontal(tray):
        autohide(True)


def restore():
    """Deja la barra de Windows como estaba antes de ocultarla."""
    if not os.path.exists(STATE_FILE):
        return
    try:
        with open(STATE_FILE, encoding="utf-8") as f:
            orig = json.load(f)
    except (OSError, ValueError):
        orig = {"posicion": BOTTOM, "autoocultar": False}
    tray = taskbar_hwnd()
    if tray:
        user32.ShowWindowAsync(tray, 4)
        time.sleep(0.2)
    for _ in range(5):
        if autohide() == orig["autoocultar"]:
            break
        autohide(orig["autoocultar"])
        time.sleep(0.4)
    if location() != orig["posicion"]:
        location(orig["posicion"])
    os.remove(STATE_FILE)


def clean_env():
    """Entorno para que el .exe pueda abrir otra copia independiente de sí mismo."""
    return {**os.environ, "PYINSTALLER_RESET_ENVIRONMENT": "1"}


def start_watch():
    if FROZEN:
        subprocess.Popen([sys.executable, "--vigilar", str(os.getpid())], env=clean_env())
        return
    exe = getattr(sys, "_base_executable", sys.executable)
    pyw = os.path.join(os.path.dirname(exe), "pythonw.exe")
    subprocess.Popen([pyw if os.path.exists(pyw) else exe, "-I", os.path.abspath(__file__),
                      "--vigilar", str(os.getpid())], creationflags=subprocess.CREATE_NO_WINDOW)


def _watch(pid):
    h = kernel32.OpenProcess(0x100000, False, pid)  # SYNCHRONIZE
    if h:
        kernel32.WaitForSingleObject(h, 0xFFFFFFFF)
    if not os.path.exists(STATE_FILE):
        return
    time.sleep(3)  # margen por si la barra solo se está reiniciando
    m = kernel32.OpenMutexW(0x100000, False, MUTEX)
    if m:
        kernel32.CloseHandle(m)
        return
    restore()


def run_from_args():
    """True si el programa se abrió solo para vigilar o restaurar."""
    if "--vigilar" in sys.argv:
        _watch(int(sys.argv[-1]))
    elif "--restaurar" in sys.argv:
        restore()
    else:
        return False
    return True


if __name__ == "__main__":
    run_from_args()
