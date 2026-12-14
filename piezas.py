"""Configuración, colores y piezas visuales que comparten la barra, el dock y los paneles.

Autor: Bryan Magos
"""
import calendar
import copy
import json
import os
import subprocess
from contextlib import contextmanager
from datetime import date, datetime

import numpy as np
import psutil
from PySide6.QtCore import QEvent, QPointF, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFont, QFontMetrics, QIcon, QImage, QLinearGradient, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import (QApplication, QGridLayout, QHBoxLayout, QLabel, QPushButton, QSlider,
                               QVBoxLayout, QWidget)

import guardian
import sistema as so

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "barra_superior.py")
CONFIG_FILE = os.path.join(guardian.DATA_DIR, "config.json")

CFG = {
    "efecto": "blur",        # blur, acrilico, transparente, solido
    "tinte": "tema",         # tema (claro/oscuro de Windows) o acento (color de Windows)
    "opacidad_barra": 0,     # 0-100
    "opacidad_dock": 25,
    "opacidad_paneles": 70,
    "dock_posicion": "izquierda",  # izquierda, abajo
    "dock_modo": "fijo",     # fijo, inteligente, oculto
    "dock_iconos": 38,
    "fijadas": None,         # None: copiar las ancladas en la barra de Windows
    "musica_caratula": True, "musica_artista": True, "musica_botones": True, "musica_progreso": True,
    "musica_estilo": "neon",       # neon, sistema, caratula
    "musica_extras": True,         # me gusta, aleatorio, repetir y silencio
    "musica_visualizador": True,
    "barra_ancho": 100,            # % de la pantalla
    "barra_alto": 40,
    "orden": {"izquierda": ["boton", "app"], "centro": ["musica", "reloj"],
              "derecha": ["buscar", "monitor", "iconos", "bandeja", "estado"]},
    "mostrar_boton": True, "mostrar_app": True, "mostrar_reloj": True,
    "icono_izquierdo": "linea",    # linea, windows, tareas, puntos, texto, imagen
    "icono_imagen": "",
    "color_barra": "original",     # original, blanco, negro
    "color_dock": "original",
    "boton_izquierdo": "inicio",   # inicio (menú de Windows) o actividades
    "dock_papelera": True, "dock_menu": True,
    "bandeja_visibles": ["barra"],  # iconos de bandeja a la vista, en orden
    "musica_ocultar_pausa": False,
    "musica_ancho": 130,
    "musica": True, "monitor": True, "bandeja": True, "buscar": True,
    "buscar_estilo": "barra",      # barra (campo de búsqueda) o icono (solo la lupa)
    "buscar_filtro": "todo",       # todo, audio, zip, doc, exe, carpeta, imagen, video
    "buscar_opciones": 0,          # mayúsculas 1, palabra completa 2, ruta 4, regex 8
    "reemplazar_barra": True, "menu_inicio": True,  # True: menú Inicio de Windows; False: Actividades al estilo GNOME
}


DEFAULT_ORDER = copy.deepcopy(CFG["orden"])


def bar_height():
    return CFG["barra_alto"]


def load_config():
    try:
        with open(CONFIG_FILE, encoding="utf-8") as f:
            CFG.update({k: v for k, v in json.load(f).items() if k in CFG})
    except (OSError, ValueError):
        pass
    # que cada elemento de la barra esté exactamente una vez, aunque se edite el archivo a mano
    seen = []
    order = {z: [n for n in CFG["orden"].get(z, []) if n not in seen and not seen.append(n)] for z in DEFAULT_ORDER}
    for zone, names in DEFAULT_ORDER.items():
        order[zone] += [n for n in names if n not in seen]
    CFG["orden"] = order


def save_config():
    with open(CONFIG_FILE, "w", encoding="utf-8") as f:
        json.dump(CFG, f, indent=2, ensure_ascii=False)


DIAS = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"]
MESES = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto",
         "septiembre", "octubre", "noviembre", "diciembre"]

TEXT_FONT, ICON_FONT = "Segoe UI Variable Text", "Segoe Fluent Icons"
I_WIFI, I_ETH, I_GLOBE, I_BT = "", "", "", ""
I_VOL, I_MUTE, I_SUN, I_POWER = "", "", "", ""
I_PLAY, I_PAUSE, I_NEXT, I_PREV, I_MUSIC = "", "", "", "", ""
I_GEAR, I_LOCK, I_SLEEP, I_RESTART, I_CAMERA = "", "", "", "", ""
I_CHECK, I_CLOSE, I_LEFT, I_RIGHT, I_DOWN = "", "", "", "", ""
I_DARK, I_TRASH, I_ADD = "", "", ""


def app_icon():
    """Icono de la aplicación: un escritorio con su barra y su dock, en el color de Windows."""
    icon = QIcon()
    for s in (16, 20, 24, 32, 48, 64, 256):
        pm = QPixmap(s, s)
        pm.fill(Qt.GlobalColor.transparent)
        p = QPainter(pm)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(QColor(T.accent))
        p.drawRoundedRect(QRectF(0, 0, s, s), s * 0.22, s * 0.22)
        p.setBrush(QColor(T.on_accent))
        p.drawRoundedRect(QRectF(s * 0.16, s * 0.18, s * 0.68, s * 0.16), s * 0.05, s * 0.05)
        p.drawRoundedRect(QRectF(s * 0.16, s * 0.42, s * 0.18, s * 0.4), s * 0.05, s * 0.05)
        p.setOpacity(0.45)
        p.drawRoundedRect(QRectF(s * 0.42, s * 0.42, s * 0.42, s * 0.4), s * 0.05, s * 0.05)
        p.end()
        icon.addPixmap(pm)
    return icon


_mono_cache = {}


def mono_pixmap(pm, color):
    """Versión de un solo color: el brillo del icono original pasa a ser transparencia, así se
    conserva el dibujo interior en lugar de quedar una mancha."""
    img = pm.toImage().convertToFormat(QImage.Format.Format_RGBA8888)
    w, h = img.width(), img.height()
    px = np.frombuffer(img.constBits(), np.uint8).reshape(h, img.bytesPerLine())[:, :w * 4].reshape(h, w, 4).astype(float)
    alpha, lum = px[..., 3] / 255, px[..., :3] @ (0.299, 0.587, 0.114) / 255
    solid = lum[alpha > 0.5]
    c = QColor(color)
    if solid.size:
        low, high = np.percentile(solid, (3, 97))
        if high - low > 0.15:
            v = np.clip((lum - low) / (high - low), 0, 1)
            alpha = alpha * (0.18 + 0.82 * (v if c.lightness() > 128 else 1 - v))
    res = np.empty((h, w, 4), np.uint8)
    res[...] = (c.red(), c.green(), c.blue(), 0)
    res[..., 3] = (alpha * 255).astype(np.uint8)
    result = QPixmap.fromImage(QImage(res.tobytes(), w, h, w * 4, QImage.Format.Format_RGBA8888).copy())
    result.setDevicePixelRatio(pm.devicePixelRatio())
    return result


def draw_icon(p, x, y, icon, size, dpr):
    """Dibuja un icono en color, o en blanco/negro si así está configurado."""
    x, y = round(x * dpr) / dpr, round(y * dpr) / dpr  # en píxeles enteros: si no, se ve borroso
    pm = icon.pixmap(QSize(size, size), dpr)
    if T.mono:
        key = icon.cacheKey(), size, T.fg
        if key not in _mono_cache:
            if len(_mono_cache) > 300:
                _mono_cache.clear()
            _mono_cache[key] = mono_pixmap(pm, T.fg)
        pm = _mono_cache[key]
    p.drawPixmap(QPointF(x, y), pm)


def draw_windows_logo(p, cx, cy, size):
    g = QLinearGradient(cx - size / 2, cy - size / 2, cx + size / 2, cy + size / 2)
    g.setColorAt(0, QColor("#6fe0ff"))
    g.setColorAt(1, QColor("#0078d4"))
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(QColor(T.fg) if T.mono else g)
    q, gap = size * 0.48, size * 0.02
    for i in range(4):
        p.drawRoundedRect(QRectF(cx + (gap if i % 2 else -q - gap), cy + (gap if i > 1 else -q - gap), q, q), 1, 1)


class Theme:
    """Colores sincronizados con Windows: acento y modo claro/oscuro."""

    def __init__(self):
        self.state = None
        self.accent, self.dark = "#0078d4", True
        self.fg, self.on_accent = "white", "white"
        self.mono = False  # True mientras se dibuja con iconos en blanco o negro

    @contextmanager
    def ink(self, mode):
        """Dibuja lo que haya dentro con el color de iconos elegido."""
        if mode == "original":
            yield
            return
        fg, self.fg, self.mono = self.fg, "white" if mode == "blanco" else "#0c0c10", True
        try:
            yield
        finally:
            self.fg, self.mono = fg, False

    def sync(self):
        """True si el usuario cambió los colores de Windows."""
        state = so.windows_colors()
        if state == self.state:
            return False
        self.state = state
        self.accent, self.dark = state
        self.fg = "white" if self.dark else "#1b1b1f"
        c = QColor(self.accent)
        light = 0.299 * c.red() + 0.587 * c.green() + 0.114 * c.blue() > 160
        self.on_accent = "#1b1b1f" if light else "white"
        return True

    def a(self, alpha):
        """Color del texto con transparencia (resaltados, líneas)."""
        c = QColor(self.fg)
        c.setAlpha(alpha)
        return c

    def css(self, alpha):
        c = QColor(self.fg)
        return f"rgba({c.red()},{c.green()},{c.blue()},{alpha})"

    def background(self, opacity):
        """Fondo de barra, dock y paneles. Nunca alfa 0: Windows no entregaría los clics."""
        if CFG["tinte"] == "acento":
            c = QColor(self.accent)
            c = c.darker(170) if self.dark else c.lighter(150)
        else:
            c = QColor("#17171b" if self.dark else "#f5f5f8")
        c.setAlpha(255 if CFG["efecto"] == "solido" else max(1, round(opacity * 2.55)))
        return c

    def stylesheet(self):
        t, a = self.css, self.accent
        dim = "#b4b4b8" if self.dark else "#56565e"
        return f"""
* {{ font-family: "{TEXT_FONT}", "Segoe UI"; font-size: 10pt; color: {self.fg}; }}
QLabel {{ background: transparent; }}
QLabel[dim="true"] {{ color: {dim}; font-size: 9pt; }}
QLabel[head="true"] {{ font-weight: 600; }}
QLabel[glyph="true"] {{ font-family: "{ICON_FONT}"; font-size: 12pt; }}
QPushButton {{ background: transparent; border: none; border-radius: 6px; padding: 6px 10px; text-align: left; }}
QPushButton:hover {{ background: {t(28)}; }}
QPushButton:pressed {{ background: {t(45)}; }}
QPushButton:disabled {{ color: {dim}; }}
QPushButton[glyph="true"] {{ font-family: "{ICON_FONT}"; font-size: 12pt; padding: 7px; text-align: center; }}
QPushButton[tile="true"] {{ background: {t(22)}; padding: 12px 16px; border-radius: 20px; }}
QPushButton[tile="true"]:hover {{ background: {t(38)}; }}
QPushButton[tile="true"]:checked, QPushButton[seg="true"]:checked {{ background: {a}; color: {self.on_accent}; }}
QPushButton[glyph="true"]:checked {{ color: {a}; background: {t(28)}; }}
QPushButton[seg="true"] {{ background: {t(18)}; padding: 6px 8px; text-align: center; font-size: 9pt; }}
QPushButton[seg="true"]:hover:!checked {{ background: {t(36)}; }}
QLineEdit {{ background: {t(26)}; border: 1px solid {t(34)}; border-radius: 18px; padding: 8px 18px;
             selection-background-color: {a}; }}
QLineEdit:focus {{ border-color: {a}; }}
QListWidget {{ background: transparent; border: none; outline: none; }}
QListWidget::item {{ border-radius: 12px; padding: 8px 2px; }}
QListWidget::item:hover {{ background: {t(24)}; }}
QListWidget::item:selected {{ background: {t(40)}; color: {self.fg}; }}
QTreeView {{ background: transparent; border: none; outline: none; }}
QTreeView::item {{ padding: 3px 2px; border: none; }}
QTreeView::item:hover {{ background: {t(20)}; }}
QTreeView::item:selected {{ background: {t(42)}; color: {self.fg}; }}
QHeaderView {{ background: transparent; }}
QHeaderView::section {{ background: transparent; border: none; border-bottom: 1px solid {t(34)}; padding: 4px 6px;
                        color: {dim}; font-size: 9pt; }}
QHeaderView::section:hover {{ background: {t(20)}; }}
QMenu {{ background: {"#26262a" if self.dark else "#ffffff"}; border: 1px solid {"#48484e" if self.dark else "#c8c8ce"};
         padding: 4px; }}
QMenu::item {{ padding: 6px 22px 6px 14px; border-radius: 4px; }}
QMenu::item:selected {{ background: {t(30)}; }}
QMenu::separator {{ height: 1px; background: {t(34)}; margin: 4px 8px; }}
QScrollBar:horizontal {{ background: transparent; height: 8px; }}
QScrollBar::handle:horizontal {{ background: {t(60)}; border-radius: 4px; min-width: 30px; }}
QScrollBar:vertical {{ background: transparent; width: 8px; }}
QScrollBar::handle:vertical {{ background: {t(60)}; border-radius: 4px; min-height: 30px; }}
QScrollBar::add-line, QScrollBar::sub-line {{ height: 0; width: 0; }}
QScrollBar::add-page, QScrollBar::sub-page {{ background: transparent; }}
QSlider {{ background: transparent; }}
QSlider::groove:horizontal {{ height: 4px; background: {t(50)}; border-radius: 2px; }}
QSlider::sub-page:horizontal {{ background: {a}; border-radius: 2px; }}
QSlider::handle:horizontal {{ background: {self.fg}; width: 14px; height: 14px; margin: -5px 0; border-radius: 7px; }}
QToolTip {{ background: {"#26262a" if self.dark else "#ffffff"}; color: {self.fg}; border: 1px solid {"#48484e" if self.dark else "#c8c8ce"}; padding: 4px; }}
"""


T = Theme()


def apply_effect(hwnd, round_it=False):
    state = {"blur": so.ACCENT_BLUR, "acrilico": so.ACCENT_ACRYLIC}.get(CFG["efecto"], so.ACCENT_NONE)
    so.set_accent(hwnd, state, 0x01000000)
    if round_it:
        so.round_corners(hwnd)


def make_slider(value, low=0, high=100):
    s = QSlider(Qt.Orientation.Horizontal)
    s.setRange(low, high)
    s.setValue(value)
    s.setFocusPolicy(Qt.FocusPolicy.NoFocus)
    return s


def clear_layout(layout):
    while layout.count():
        it = layout.takeAt(0)
        if it.widget():
            it.widget().hide()
            it.widget().deleteLater()
        elif it.layout():
            clear_layout(it.layout())


def text_font(size=10, bold=False):
    f = QFont([TEXT_FONT, "Segoe UI"], size)
    f.setWeight(QFont.Weight.DemiBold if bold else QFont.Weight.Normal)
    return f


def icon_font(size=11):
    return QFont([ICON_FONT, "Segoe MDL2 Assets"], size)


def label(text="", **props):
    w = QLabel(text)
    w.setTextFormat(Qt.TextFormat.PlainText)  # los títulos de ventanas y canciones no son HTML
    for k, v in props.items():
        w.setProperty(k, v)
    return w


def button(text, slot, tip="", **props):
    w = QPushButton(text)
    for k, v in props.items():
        w.setProperty(k, v)
    w.setToolTip(tip)
    w.setFocusPolicy(Qt.FocusPolicy.NoFocus)
    w.clicked.connect(lambda *_: slot())
    return w


def rounded(image, size, radius, dpr):
    """Pixmap cuadrado con las esquinas redondeadas (carátulas)."""
    px = round(size * dpr)
    img = image.scaled(px, px, Qt.AspectRatioMode.KeepAspectRatioByExpanding,
                       Qt.TransformationMode.SmoothTransformation)
    out = QPixmap(px, px)
    out.fill(Qt.GlobalColor.transparent)
    p = QPainter(out)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    path = QPainterPath()
    path.addRoundedRect(QRectF(0, 0, px, px), radius * dpr, radius * dpr)
    p.setClipPath(path)
    p.drawImage((px - img.width()) // 2, (px - img.height()) // 2, img)
    p.end()
    out.setDevicePixelRatio(dpr)
    return out


def fmt_time(s):
    return f"{int(s) // 60}:{int(s) % 60:02d}"


def fmt_rate(b):
    return f"{b / 1048576:.1f} MB/s" if b >= 1048576 else f"{b / 1024:.0f} KB/s"


def volume_glyph(vol):
    """vol: (porcentaje, silenciado) o None. Los mismos cuatro niveles que Windows."""
    if not vol or vol[1]:
        return I_MUTE
    return "\uE992" if vol[0] == 0 else "\uE993" if vol[0] < 33 else "\uE994" if vol[0] < 66 else "\uE995"


def network_glyph(kind, bars):
    if kind == "wifi":
        return ("\uE872", "\uE872", "\uE873", "\uE874", I_WIFI, I_WIFI)[min(5, bars)]
    return {"eth": I_ETH, "limitada": I_GLOBE}.get(kind, "\uF384")


def draw_battery(p, x, cy, pct, plugged, saver):
    """Como la de Windows 11: verde al cargar, amarilla en ahorro y roja cuando queda poca."""
    w, h = 21, 11
    body = QRectF(x + 0.5, cy - h / 2, w, h)
    color = QColor(T.fg) if T.mono else QColor("#6ccb5f") if plugged else QColor("#fcd53f") if saver else \
        QColor("#ff5f57") if pct <= 20 else QColor(T.fg)
    p.setPen(QPen(QColor(T.fg), 1.2))
    p.setBrush(Qt.BrushStyle.NoBrush)
    p.drawRoundedRect(body, 3.5, 3.5)
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(QColor(T.fg))
    p.drawRoundedRect(QRectF(body.right() + 1.2, cy - 2.2, 1.8, 4.4), 0.9, 0.9)
    p.setBrush(color)
    inner = body.adjusted(1.9, 1.9, -1.9, -1.9)
    inner.setWidth(max(2.0, inner.width() * pct / 100))
    p.drawRoundedRect(inner, 2, 2)
    if plugged:
        bolt = QPainterPath(QPointF(x + 12.8, cy - 6.5))
        for dx, dy in ((7.2, 1.0), (10.6, 1.0), (9.2, 6.5), (14.8, -1.2), (11.4, -1.2)):
            bolt.lineTo(x + dx, cy + dy)
        bolt.closeSubpath()
        p.setPen(QPen(QColor("#17171b" if QColor(T.fg).lightness() > 128 else "#f5f5f8"), 1.6))
        p.setBrush(QColor(T.fg))
        p.drawPath(bolt)
        p.setPen(Qt.PenStyle.NoPen)
        p.drawPath(bolt)


# ---------------------------------------------------------------- piezas de la barra
class Pill(QWidget):
    """Zona clicable que se ilumina al pasar el mouse."""
    clicked = Signal()
    wheel = Signal(int)
    pad = 10
    ink_key = "color_barra"

    def __init__(self, parent):
        super().__init__(parent)
        self.hover = False

    def enterEvent(self, _):
        self.hover = True
        self.update()

    def leaveEvent(self, _):
        self.hover = False
        self.update()

    def mouseReleaseEvent(self, e):
        if e.button() == Qt.MouseButton.LeftButton and self.rect().contains(e.position().toPoint()):
            self.clicked.emit()

    def wheelEvent(self, e):
        self.wheel.emit(1 if e.angleDelta().y() > 0 else -1)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        with T.ink(CFG[self.ink_key]):
            if self.hover:
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(T.a(36))
                p.drawRoundedRect(QRectF(self.rect()), 8, 8)
            p.setPen(QColor(T.fg))
            self.draw(p)

    def draw(self, p):
        pass


class SegmentPill(Pill):
    """Fila de textos e iconos: [(texto, fuente, color, ancho fijo o None), ...]"""

    def __init__(self, parent, gap=8):
        super().__init__(parent)
        self.gap, self.segments = gap, []

    def set_segments(self, segments):
        if segments != self.segments:
            self.segments = segments
            self.update()

    @staticmethod
    def _w(seg):
        return seg[3] or QFontMetrics(seg[1]).horizontalAdvance(seg[0])

    def wanted_width(self):
        return sum(map(self._w, self.segments)) + self.gap * max(0, len(self.segments) - 1) + 2 * self.pad

    def draw(self, p):
        x = self.pad
        for seg in self.segments:
            w = self._w(seg)
            if isinstance(seg[0], tuple):  # batería: (porcentaje, conectada, ahorro)
                draw_battery(p, x, self.height() / 2, *seg[0])
                x += w + self.gap
                continue
            p.setFont(seg[1])
            p.setPen(QColor(seg[2] or T.fg))
            p.drawText(QRectF(x, 0, w + 2, self.height()), Qt.AlignmentFlag.AlignVCenter, seg[0])
            x += w + self.gap


class MonitorPill(Pill):
    """CPU y RAM: etiqueta, barrita vertical y porcentaje."""

    def __init__(self, parent):
        super().__init__(parent)
        self.values = {"CPU": 0, "RAM": 0}

    def wanted_width(self):
        return 2 * 74 + 2 * self.pad - 6

    def set_values(self, cpu, ram):
        self.values = {"CPU": cpu, "RAM": ram}
        self.update()

    def draw(self, p):
        x, h = self.pad, self.height()
        for name, v in self.values.items():
            p.setFont(text_font(8))
            p.setPen(T.a(190))
            p.drawText(QRectF(x, 0, 28, h), Qt.AlignmentFlag.AlignVCenter, name)
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(60))
            p.drawRoundedRect(QRectF(x + 27, 6, 4, h - 12), 2, 2)
            p.setBrush(QColor("#ff5c5c" if v >= 85 else T.fg))
            fill = max(2.0, (h - 12) * v / 100)
            p.drawRoundedRect(QRectF(x + 27, h - 6 - fill, 4, fill), 2, 2)
            p.setPen(QColor(T.fg))
            p.setFont(text_font(9))
            p.drawText(QRectF(x + 35, 0, 36, h), Qt.AlignmentFlag.AlignVCenter, f"{v:.0f}%")
            x += 74


# ---------------------------------------------------------------- paneles desplegables
class Panel(QWidget):
    """Ventana emergente translúcida. Se cierra con Esc o al hacer clic fuera."""
    rounded = True
    dock = None  # lo asigna la barra; los menús no deben quedar debajo

    def __init__(self, width=None):
        super().__init__(None, Qt.WindowType.Tool | Qt.WindowType.FramelessWindowHint |
                         Qt.WindowType.WindowStaysOnTopHint | Qt.WindowType.NoDropShadowWindowHint)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        if width:
            self.setFixedWidth(width)
        self.setWindowTitle(so.APP_NAME + " panel")
        self.box = QVBoxLayout(self)
        self.box.setContentsMargins(14, 14, 14, 14)
        self.box.setSpacing(8)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
        p.fillRect(self.rect(), T.background(CFG["opacidad_paneles"]))

    def open_at(self, anchor, side="down"):
        """anchor: rectángulo del botón en coordenadas de pantalla. side: hacia dónde se abre."""
        self.refresh()
        self.adjustSize()
        area, gap = QApplication.primaryScreen().geometry().adjusted(8, bar_height() + 6, -8, -8), 8
        d = Panel.dock
        if side == "down" and d and d.shown and CFG["dock_posicion"] == "izquierda":
            area.setLeft(d.home.right() + 8)
        c = anchor.center()
        x, y = {"down": (c.x() - self.width() // 2, anchor.bottom() + gap),
                "right": (anchor.right() + gap, c.y() - self.height() // 2),
                "up": (c.x() - self.width() // 2, anchor.top() - gap - self.height())}[side]
        self.move(max(area.left(), min(x, area.right() - self.width())),
                  max(area.top(), min(y, area.bottom() - self.height())))
        self.present()

    def present(self):
        hwnd = int(self.winId())
        apply_effect(hwnd, self.rounded)
        self.show()
        self.raise_()
        so.force_foreground(hwnd)
        self.activateWindow()

    def refresh(self):
        pass

    def keyPressEvent(self, e):
        if e.key() == Qt.Key.Key_Escape:
            self.hide()

    def changeEvent(self, e):
        if e.type() == QEvent.Type.ActivationChange and self.isVisible() and not self.isActiveWindow():
            self.hide()

class MenuPanel(Panel):
    """Lista de opciones. items: (texto, acción, marcado), un texto suelto (título) o None (separador)."""

    def __init__(self, items, width=300):
        super().__init__(width)
        self.box.setContentsMargins(8, 8, 8, 8)
        self.box.setSpacing(1)
        for it in items:
            if it is None:
                line = QWidget()
                line.setFixedHeight(1)
                line.setStyleSheet(f"background: {T.css(40)};")
                self.box.addSpacing(4)
                self.box.addWidget(line)
                self.box.addSpacing(4)
            elif isinstance(it, str):
                t = label(it, dim=True)
                t.setContentsMargins(10, 4, 0, 2)
                self.box.addWidget(t)
            else:
                self.box.addWidget(self._row(*it))

    def _row(self, text, action, checked=None):
        def run():
            self.hide()
            action()
        b = button("", run)
        b.setFixedHeight(32)
        row = QHBoxLayout(b)
        row.setContentsMargins(10, 0, 10, 0)
        lb = label(text)
        mark = label(I_CHECK if checked else "", glyph=True)
        for w in (lb, mark):
            w.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        row.addWidget(lb, 1)
        row.addWidget(mark)
        return b


def power(flag):
    subprocess.Popen(["shutdown", flag, "/t", "0"], creationflags=subprocess.CREATE_NO_WINDOW)


class ConfirmButton(QPushButton):
    """Pide un segundo clic antes de suspender, reiniciar o apagar."""

    def __init__(self, icon, name, action):
        super().__init__(icon)
        self.icon_text, self.name, self.action, self.armed = icon, name, action, False
        self.setProperty("glyph", True)
        self.setToolTip(name)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.timer = QTimer(self, singleShot=True, interval=3000)
        self.timer.timeout.connect(self._disarm)
        self.clicked.connect(self._click)

    def _click(self):
        if self.armed:
            self._disarm()
            self.window().hide()
            self.action()
        else:
            self.armed = True
            self.setText(f"¿{self.name}?")
            self.setStyleSheet(f'background: {T.accent}; color: {T.on_accent}; font-family: "{TEXT_FONT}"; font-size: 9pt;')
            self.timer.start()

    def _disarm(self):
        self.armed = False
        self.setText(self.icon_text)
        self.setStyleSheet("")

    def hideEvent(self, e):
        self._disarm()
        super().hideEvent(e)


class CalendarPanel(Panel):
    def __init__(self):
        super().__init__(290)
        self.big = label()
        self.big.setStyleSheet("font-size: 22pt; font-weight: 600;")
        self.full = label(dim=True)
        self.box.addWidget(self.big)
        self.box.addWidget(self.full)
        nav = QHBoxLayout()
        self.title = button("", self.refresh, "Volver a hoy")
        nav.addWidget(self.title, 1)
        nav.addWidget(button(I_LEFT, lambda: self._move(-1), "Mes anterior", glyph=True))
        nav.addWidget(button(I_RIGHT, lambda: self._move(1), "Mes siguiente", glyph=True))
        self.box.addLayout(nav)
        grid = QGridLayout()
        grid.setSpacing(4)
        for c, d in enumerate(DIAS):
            h = label(d, dim=True)
            h.setAlignment(Qt.AlignmentFlag.AlignCenter)
            grid.addWidget(h, 0, c)
        self.cells = []
        for i in range(42):
            cell = label()
            cell.setFixedSize(30, 30)
            cell.setAlignment(Qt.AlignmentFlag.AlignCenter)
            grid.addWidget(cell, 1 + i // 7, i % 7, Qt.AlignmentFlag.AlignCenter)
            self.cells.append(cell)
        self.box.addLayout(grid)
        self.box.addWidget(button("Notificaciones de Windows", self._notifications))

    def _notifications(self):
        self.hide()
        so.send_keys(0x5B, 0x4E)  # Win+N

    def _move(self, step):
        m = self.year * 12 + self.month - 1 + step
        self.year, self.month = m // 12, m % 12 + 1
        self._draw()

    def refresh(self):
        self.year, self.month = date.today().year, date.today().month
        self._draw()

    def tick(self, now):
        self.big.setText(f"{now:%H:%M:%S}")
        day = calendar.weekday(now.year, now.month, now.day)
        names = ["Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado", "Domingo"]
        self.full.setText(f"{names[day]}, {now.day} de {MESES[now.month - 1]} de {now.year}")

    def _draw(self):
        self.tick(datetime.now())
        self.title.setText(f"{MESES[self.month - 1].capitalize()} {self.year}")
        days = list(calendar.Calendar(0).itermonthdates(self.year, self.month))
        for i, cell in enumerate(self.cells):
            d = days[i] if i < len(days) else None
            cell.setText(str(d.day) if d else "")
            if d == date.today():
                cell.setStyleSheet(f"background: {T.accent}; color: {T.on_accent}; border-radius: 15px; font-weight: 600;")
            else:
                cell.setStyleSheet("" if d and d.month == self.month else "color: #77777c;")


class Meter(QWidget):
    """Barra de progreso fina."""

    def __init__(self):
        super().__init__()
        self.setFixedHeight(4)
        self.value = 0

    def set_value(self, v):
        self.value = max(0, min(100, v))
        self.update()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(T.a(50))
        p.drawRoundedRect(QRectF(self.rect()), 2, 2)
        p.setBrush(QColor(T.accent))
        p.drawRoundedRect(QRectF(0, 0, self.width() * self.value / 100, self.height()), 2, 2)


class Sparkline(QWidget):
    """Historial de CPU del último par de minutos."""

    def __init__(self, data):
        super().__init__()
        self.data = data
        self.setFixedHeight(48)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        w, h, n = self.width(), self.height(), self.data.maxlen
        pts = [QPointF(w - (len(self.data) - 1 - i) * w / (n - 1), h - 2 - v / 100 * (h - 4))
               for i, v in enumerate(self.data)]
        if len(pts) < 2:
            return
        line = QPainterPath(pts[0])
        for pt in pts[1:]:
            line.lineTo(pt)
        area = QPainterPath(line)
        area.lineTo(pts[-1].x(), h)
        area.lineTo(pts[0].x(), h)
        fill = QColor(T.accent)
        fill.setAlpha(60)
        p.fillPath(area, fill)
        p.setPen(QPen(QColor(T.accent), 1.6))
        p.drawPath(line)


class MonitorPanel(Panel):
    def __init__(self, history):
        super().__init__(320)
        self.rows = {}
        for name in ("CPU", "Memoria", "Disco"):
            self._row(name)
            if name == "CPU":
                self.graph = Sparkline(history)
                self.box.addWidget(self.graph)
            else:
                self.rows[name + "_m"] = Meter()
                self.box.addWidget(self.rows[name + "_m"])
        self._row("Red")
        self.box.addSpacing(6)
        self.box.addWidget(label("Lo que más consume", dim=True))
        self.procs = []
        for _ in range(5):
            r = QHBoxLayout()
            cells = label(), label(dim=True), label(dim=True)
            cells[1].setFixedWidth(44)
            cells[2].setFixedWidth(62)
            for c in cells[1:]:
                c.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            r.addWidget(cells[0], 1)
            r.addWidget(cells[1])
            r.addWidget(cells[2])
            self.box.addLayout(r)
            self.procs.append(cells)
        self.box.addWidget(button("Abrir Administrador de tareas", self._taskmgr))
        self.top = so.TopProcesses()
        self.top.ready.connect(self._set_procs)

    def _row(self, name):
        r = QHBoxLayout()
        v = label(dim=True)
        v.setAlignment(Qt.AlignmentFlag.AlignRight)
        r.addWidget(label(name, head=True))
        r.addWidget(v, 1)
        self.box.addLayout(r)
        self.rows[name] = v

    def _taskmgr(self):
        self.hide()
        os.startfile("taskmgr.exe")

    def refresh(self):
        self.top.refresh()

    def _set_procs(self, rows):
        for cells, (name, cpu, mem) in zip(self.procs, rows):
            name = name.removesuffix(".exe")
            cells[0].setText(QFontMetrics(cells[0].font()).elidedText(name, Qt.TextElideMode.ElideRight, 165))
            cells[1].setText(f"{cpu:.0f} %")
            cells[2].setText(f"{mem / 1073741824:.1f} GB" if mem >= 1073741824 else f"{mem / 1048576:.0f} MB")

    def update_stats(self, cpu, mem, down, up):
        gb = 1073741824
        self.rows["CPU"].setText(f"{cpu:.0f} %")
        self.rows["Memoria"].setText(f"{mem.used / gb:.1f} de {mem.total / gb:.1f} GB")
        self.rows["Memoria_m"].set_value(mem.percent)
        d = psutil.disk_usage(os.environ.get("SystemDrive", "C:") + "\\")
        self.rows["Disco"].setText(f"{d.free / gb:.0f} GB libres")
        self.rows["Disco_m"].set_value(d.percent)
        self.rows["Red"].setText(f"↓ {fmt_rate(down)}   ↑ {fmt_rate(up)}")
        self.graph.update()
        self.top.refresh()
