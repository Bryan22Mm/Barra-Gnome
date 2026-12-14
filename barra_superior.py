"""
Escritorio estilo Ubuntu (GNOME) translúcido para Windows 11. Reemplaza la barra de tareas.

Barra superior: Actividades | aplicación activa | reloj | música, recursos, bandeja y ajustes rápidos
Dock flotante:  aplicaciones fijadas y abiertas, papelera y cuadrícula de aplicaciones
Clic derecho en la barra: configuración.

Dependencias:  python -m pip install -r requirements.txt
Ejecutar:      pythonw barra_superior.py
Si algún día falta la barra de Windows:  python guardian.py --restaurar

Autor: Bryan Magos
"""
import copy
import os
import subprocess
import sys
from collections import deque
from datetime import datetime

import psutil
from PySide6.QtCore import QMetaObject, QPoint, QPointF, QRect, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QCursor, QFontMetrics, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import (QApplication, QFileDialog, QGridLayout, QHBoxLayout, QLabel, QLineEdit, QListWidget,
                               QListWidgetItem, QSystemTrayIcon, QWidget)

import guardian
import sistema as so
from actividades import Overview
from bandeja import TrayHost, WinKey, tray_click
from busqueda import SearchPanel, SearchPill
from dock import Dock
from espectro import Spectrum
from musica import MediaPanel, MediaPill
from piezas import (CFG, DEFAULT_ORDER, DIAS, I_CAMERA, I_DOWN, I_GEAR, I_LOCK, I_POWER,
                    I_RESTART, I_SLEEP, I_SUN, I_VOL, MESES, SCRIPT, CalendarPanel, ConfirmButton,
                    MenuPanel, MonitorPanel, MonitorPill, Panel, Pill, SegmentPill, T,
                    app_icon, apply_effect, bar_height, button, clear_layout, draw_icon, draw_windows_logo, fmt_rate, icon_font, label, load_config,
                    make_slider, network_glyph, power, save_config, text_font, volume_glyph)


# ---------------------------------------------------------------- piezas propias de la barra
class LeftPill(Pill):
    """Botón izquierdo, con el icono que elija el usuario."""
    middle = Signal()

    def __init__(self, parent):
        super().__init__(parent)
        self.state = (1, 0)
        self.image = self.image_path = None

    def set_state(self, state):
        self.setToolTip("Inicio (clic central: Actividades)" if CFG["boton_izquierdo"] == "inicio" else "Actividades")
        if state != self.state:
            self.state = state
            self.update()

    def mouseReleaseEvent(self, e):
        if e.button() == Qt.MouseButton.MiddleButton:
            self.middle.emit()
        else:
            super().mouseReleaseEvent(e)

    def wanted_width(self):
        kind = CFG["icono_izquierdo"]
        if kind == "linea":
            return 2 * 12 + 30 + (self.state[0] - 1) * 14
        if kind == "texto":
            return QFontMetrics(text_font(10, True)).horizontalAdvance("Actividades") + 24
        return 40

    def draw(self, p):
        kind, w, h = CFG["icono_izquierdo"], self.width(), self.height()
        if kind == "linea":  # la de GNOME: raya para el escritorio actual y puntos para los demás
            x = 12
            p.setPen(Qt.PenStyle.NoPen)
            for i in range(self.state[0]):
                cur = i == self.state[1]
                p.setBrush(QColor(T.fg) if cur else T.a(130))
                p.drawRoundedRect(QRectF(x, h / 2 - 4, 30 if cur else 8, 8), 4, 4)
                x += 36 if cur else 14
        elif kind == "windows":
            draw_windows_logo(p, w / 2, h / 2, 18)
        elif kind == "puntos":
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(T.fg))
            for i in range(9):
                p.drawEllipse(QPointF(w / 2 + (i % 3 - 1) * 6, h / 2 + (i // 3 - 1) * 6), 1.8, 1.8)
        elif kind == "texto":
            p.setFont(text_font(10, True))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "Actividades")
        else:
            if kind == "imagen" and CFG["icono_imagen"] != self.image_path:
                self.image_path = CFG["icono_imagen"]
                pm = QPixmap(self.image_path)
                self.image = None if pm.isNull() else QIcon(pm)
            if kind == "imagen" and self.image:
                draw_icon(p, w / 2 - 11, h / 2 - 11, self.image, 22, self.devicePixelRatioF())
            else:
                p.setFont(icon_font(12))
                p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "\uE7C4")


class AppPill(Pill):
    """Icono y nombre de la aplicación en primer plano."""

    def __init__(self, parent):
        super().__init__(parent)
        self.name, self.icon = "", None

    def set_app(self, name, icon):
        self.name, self.icon = name, icon
        self.update()

    def wanted_width(self):
        w = QFontMetrics(text_font(10, True)).horizontalAdvance(self.name)
        return min(210, 10 + 24 + w + 12) if self.name else 0

    def draw(self, p):
        h, f = self.height(), text_font(10, True)
        if self.icon:
            draw_icon(p, 10, (h - 18) / 2, self.icon, 18, self.devicePixelRatioF())
        p.setFont(f)
        w = self.width() - 34 - 8
        p.drawText(QRectF(34, 0, w + 4, h), Qt.AlignmentFlag.AlignVCenter,
                   QFontMetrics(f).elidedText(self.name, Qt.TextElideMode.ElideRight, w + 2))


class AppMenu(MenuPanel):
    """Menú de la aplicación activa."""

    def __init__(self, shell, key, hwnd, wins):
        pinned = key in (CFG["fijadas"] or [])
        top = so.is_topmost(hwnd)
        rows = [shell.app_name(key, wins)]
        if len(wins) > 1:
            rows += [(t if len(t) < 40 else t[:38] + "…", lambda h=h: so.activate(h), h == hwnd) for h, t in wins]
            rows.append(None)
        rows += [
            ("Nueva ventana", lambda: shell.launch(key)),
            ("Quitar del dock" if pinned else "Fijar en el dock", lambda: shell.dock.toggle_pin(key)),
            None,
            ("Siempre visible", lambda: so.set_topmost(hwnd, not top), top),
            ("Restaurar" if so.user32.IsZoomed(hwnd) else "Maximizar", lambda: so.toggle_maximized(hwnd)),
            ("Minimizar", lambda: so.minimize(hwnd)),
            None,
            ("Cerrar ventana", lambda: so.close_window(hwnd)),
        ]
        if len(wins) > 1:
            rows.append((f"Cerrar las {len(wins)} ventanas", lambda: [so.close_window(h) for h, _ in wins]))
        super().__init__(rows, 310)
        audio = so.app_audio(shell.windows.exe(key))
        if audio:
            row = QHBoxLayout()
            row.setContentsMargins(10, 8, 12, 8)
            row.setSpacing(12)
            s = make_slider(round(audio[0].GetMasterVolume() * 100))
            s.setToolTip("Volumen de esta aplicación")
            s.valueChanged.connect(lambda v: [a.SetMasterVolume(v / 100, None) for a in audio])
            row.addWidget(label(I_VOL, glyph=True))
            row.addWidget(s, 1)
            self.box.insertLayout(1, row)


class TrayIcon(QWidget):
    """Icono de bandeja. Se arrastra a la barra para dejarlo a la vista, o fuera de ella para ocultarlo."""

    def __init__(self, icon, shell, parent=None, size=40):
        super().__init__(parent)
        self.icon, self.shell = icon, shell
        self.hover = self.double = False
        self.press = self.ghost = None
        self.pix = QIcon(QPixmap.fromImage(icon["image"]))
        self.setFixedSize(size, size)
        self.setToolTip(icon["tip"])

    def enterEvent(self, _):
        self.hover = True
        self.update()

    def leaveEvent(self, _):
        self.hover = False
        self.update()

    def mousePressEvent(self, e):
        self.press = e.position().toPoint()

    def mouseMoveEvent(self, e):
        if not self.press or not e.buttons() & Qt.MouseButton.LeftButton:
            return
        if not self.ghost and (e.position().toPoint() - self.press).manhattanLength() > 8:
            self.shell.tray_dragging = True
            self.ghost = QLabel(None, Qt.WindowType.ToolTip | Qt.WindowType.FramelessWindowHint |
                                Qt.WindowType.WindowTransparentForInput)
            self.ghost.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
            self.ghost.setPixmap(self.pix.pixmap(QSize(24, 24), self.devicePixelRatioF()))
            self.ghost.show()
        if self.ghost:
            self.ghost.move(e.globalPosition().toPoint() - QPoint(12, 12))

    def mouseReleaseEvent(self, e):
        self.press = None
        if self.ghost:
            self.ghost.deleteLater()
            self.ghost = None
            self.shell.tray_drop(self.icon["id"], e.globalPosition().toPoint())
        elif self.double:
            self.double = False
        elif self.rect().contains(e.position().toPoint()):
            kind = {Qt.MouseButton.LeftButton: "left", Qt.MouseButton.RightButton: "right"}.get(e.button())
            if kind:
                tray_click(self.icon, kind)

    def mouseDoubleClickEvent(self, e):
        if e.button() == Qt.MouseButton.LeftButton:
            self.double = True
            tray_click(self.icon, "double")

    def contextMenuEvent(self, e):
        e.accept()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if self.hover:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(36))
            p.drawRoundedRect(QRectF(self.rect()), 8, 8)
        # al tamaño exacto en que la aplicación entrega su icono (16 px lógicos, como Windows): sin reescalar
        dpr, s = self.devicePixelRatioF(), 16
        with T.ink(CFG["color_barra"] if self.parent() is self.shell else "original"):
            draw_icon(p, (self.width() - s) / 2, (self.height() - s) / 2, self.pix, s, dpr)


class TrayPanel(Panel):
    """Iconos de bandeja que no están a la vista en la barra."""

    def __init__(self, shell):
        super().__init__()
        self.shell = shell
        self.box.setContentsMargins(8, 8, 8, 8)
        self.grid = QGridLayout()
        self.grid.setSpacing(2)
        self.box.addLayout(self.grid)
        self.box.addWidget(label("Arrastra un icono a la barra para verlo siempre", dim=True))
        self.icons = []

    def set_icons(self, icons):
        self.icons = icons
        if self.isVisible():
            self.refresh()

    def refresh(self):
        clear_layout(self.grid)
        for i, icon in enumerate(self.icons):
            self.grid.addWidget(TrayIcon(icon, self.shell), i // 6, i % 6)


# ---------------------------------------------------------------- ajustes rápidos
class QuickPanel(Panel):
    def __init__(self, media, bar):
        super().__init__(360)
        self.media = media
        head = QHBoxLayout()
        head.setSpacing(2)
        self.info = label(dim=True)
        head.addWidget(self.info, 1)
        head.addWidget(button(I_CAMERA, lambda: self._open("ms-screenclip:"), "Captura de pantalla", glyph=True))
        head.addWidget(button(I_GEAR, lambda: self._open("ms-settings:"), "Configuración de Windows", glyph=True))
        head.addWidget(button(I_LOCK, lambda: (self.hide(), so.user32.LockWorkStation()), "Bloquear", glyph=True))
        head.addWidget(ConfirmButton(I_SLEEP, "Suspender", so.suspend))
        head.addWidget(ConfirmButton(I_RESTART, "Reiniciar", lambda: power("/r")))
        head.addWidget(ConfirmButton(I_POWER, "Apagar", lambda: power("/s")))
        self.box.addLayout(head)
        self.vol, self.vol_row = self._slider(I_VOL, "Volumen")
        self.bri, self.bri_row = self._slider(I_SUN, "Brillo")
        self.vol.valueChanged.connect(so.set_volume)
        self.bri_timer = QTimer(self, singleShot=True, interval=80)
        self.bri_timer.timeout.connect(lambda: so.set_brightness(self.bri.value()))
        self.bri.valueChanged.connect(lambda _: self.bri_timer.start())
        grid = QGridLayout()
        grid.setSpacing(8)
        self.wifi = self._tile("Wi-Fi", lambda: media.set_radio("wifi", self.wifi.isChecked()))
        self.bt = self._tile("Bluetooth", lambda: media.set_radio("bluetooth", self.bt.isChecked()))
        self.dark = self._tile("Estilo oscuro", lambda: so.set_dark_mode(self.dark.isChecked()))
        self.mute = self._tile("Silencio", lambda: (so.toggle_mute(), bar.tick_status()))
        for i, t in enumerate((self.wifi, self.bt, self.dark, self.mute)):
            grid.addWidget(t, i // 2, i % 2)
        self.box.addLayout(grid)
        for text, uri in (("Elegir red Wi-Fi", "ms-availablenetworks:"), ("Salida de sonido", "ms-settings:sound")):
            self.box.addWidget(button(text, lambda u=uri: self._open(u)))
        self.box.addWidget(button("Configuración de la barra y el dock", bar.open_settings))
        media.radios.connect(self._set_radios)

    @staticmethod
    def _tile(text, slot):
        b = button(text, slot, tile=True)
        b.setCheckable(True)
        return b

    def _slider(self, icon, tip):
        holder = QWidget()
        row = QHBoxLayout(holder)
        row.setContentsMargins(2, 0, 2, 0)
        row.setSpacing(12)
        s = make_slider(0)
        s.setToolTip(tip)
        row.addWidget(label(icon, glyph=True))
        row.addWidget(s, 1)
        self.box.addWidget(holder)
        return s, holder

    def _open(self, uri):
        self.hide()
        os.startfile(uri)

    def _set_radios(self, r):
        for tile, k in ((self.wifi, "wifi"), (self.bt, "bluetooth")):
            tile.setEnabled(k in r)
            tile.setChecked(r.get(k, False))

    @staticmethod
    def _quiet(slider, value):
        if not slider.isSliderDown():
            slider.blockSignals(True)
            slider.setValue(value)
            slider.blockSignals(False)
            slider.update()

    def sync_volume(self, v):
        self.vol_row.setEnabled(v is not None)
        self.mute.setEnabled(v is not None)
        if v:
            self._quiet(self.vol, v[0])
            self.mute.setChecked(v[1])

    def refresh(self):
        self.media.refresh_radios()
        self.dark.setChecked(T.dark)
        self.sync_volume(so.get_volume())
        b = so.get_brightness()
        self.bri_row.setVisible(b is not None)
        if b is not None:
            self._quiet(self.bri, b)
        bat = so.battery_status()
        self.info.setText(f"{bat[0]} %{' · conectada' if bat[1] else ''}" if bat else "")


# ---------------------------------------------------------------- configuración
class OptionsPanel(Panel):
    """Base de los paneles de opciones: cada cambio se aplica y se guarda al momento."""

    def __init__(self, shell):
        super().__init__(480)
        self.shell, self.syncs = shell, []
        self.box.setSpacing(5)
        self.build()

    def _title(self, text):
        t = label(text, head=True)
        t.setContentsMargins(0, 7, 0, 0)
        self.box.addWidget(t)

    def _row(self, text):
        row = QHBoxLayout()
        row.setSpacing(4)
        name = label(text, dim=True)
        name.setFixedWidth(150)
        row.addWidget(name)
        self.box.addLayout(row)
        return row

    def _segment(self, row, text, slot, state):
        b = button(text, lambda: (slot(), self.refresh()), seg=True)
        b.setCheckable(True)
        row.addWidget(b, 1)
        self.syncs.append(lambda: b.setChecked(state()))

    def _choice(self, text, key, options):
        """Una opción entre varias; con key=None, cada botón se activa por separado."""
        row = self._row(text)
        for value, name in options:
            if key is None:
                self._segment(row, name, lambda v=value: self.shell.set_option(v, not CFG[v]), lambda v=value: CFG[v])
            else:
                self._segment(row, name, lambda v=value: self.shell.set_option(key, v), lambda v=value: CFG[key] == v)

    def _auto(self):
        row = self._row("Iniciar con Windows")
        self._segment(row, "Sí", lambda: so.set_autostart(True, SCRIPT), so.autostart_enabled)
        self._segment(row, "No", lambda: so.set_autostart(False, SCRIPT), lambda: not so.autostart_enabled())

    def _range(self, text, key, low, high):
        row = self._row(text)
        s = make_slider(CFG[key], low, high)
        s.valueChanged.connect(lambda v: self.shell.set_option(key, v))
        row.addWidget(s)
        self.syncs.append(lambda: s.setValue(CFG[key]))

    def refresh(self):
        for sync in self.syncs:
            sync()


class MusicOptions(OptionsPanel):
    def build(self):
        self._title("Música")
        self._choice("Estilo", "musica_estilo", (("neon", "Neón"), ("sistema", "Windows"), ("caratula", "Carátula")))
        self._choice("Mostrar", None, (("musica_caratula", "Carátula"), ("musica_artista", "Artista"),
                                       ("musica_progreso", "Progreso")))
        self._choice("Controles", None, (("musica_botones", "Botones"), ("musica_extras", "Extras"),
                                         ("musica_visualizador", "Visualizador")))
        self._choice("En pausa", "musica_ocultar_pausa", ((False, "Seguir visible"), (True, "Ocultar")))
        self._range("Ancho del título", "musica_ancho", 60, 260)


class EditPanel(OptionsPanel):
    """Modo edición: mientras está abierto, los elementos de la barra se pueden arrastrar."""

    def build(self):
        self._title("Modo edición")
        hint = label("Arrastra los elementos de la barra a donde quieras.", dim=True)
        self.box.addWidget(hint)
        self._choice("Mostrar", None, (("mostrar_boton", "Botón"), ("mostrar_app", "App activa"), ("mostrar_reloj", "Reloj")))
        self._choice("", None, (("musica", "Música"), ("monitor", "Recursos"), ("bandeja", "Bandeja"),
                                ("buscar", "Búsqueda")))
        self._choice("Búsqueda", "buscar_estilo", (("barra", "Barra de búsqueda"), ("icono", "Solo el icono")))
        self._range("Ancho de la barra", "barra_ancho", 40, 100)
        self._range("Alto de la barra", "barra_alto", 28, 60)
        self._title("Iconos")
        self._choice("Botón izquierdo", "icono_izquierdo", (("linea", "Línea"), ("windows", "Windows"), ("tareas", "Tareas")))
        row = self._row("")
        for value, name in (("puntos", "Puntos"), ("texto", "Texto")):
            self._segment(row, name, lambda v=value: self.shell.set_option("icono_izquierdo", v),
                          lambda v=value: CFG["icono_izquierdo"] == v)
        self._segment(row, "Imagen…", self._pick_image, lambda: CFG["icono_izquierdo"] == "imagen")
        colors = (("original", "Original"), ("blanco", "Blanco"), ("negro", "Negro"))
        self._choice("Color en la barra", "color_barra", colors)
        self._choice("Color en el dock", "color_dock", colors)
        foot = QHBoxLayout()
        foot.addWidget(button("Restablecer posiciones", self._reset))
        foot.addStretch()
        foot.addWidget(button("Listo", self.hide))
        self.box.addLayout(foot)

    def _pick_image(self):
        self.hide()
        path, _ = QFileDialog.getOpenFileName(None, "Icono del botón", "", "Imágenes (*.png *.ico *.svg *.jpg *.jpeg *.webp)")
        if path:
            self.shell.set_option("icono_imagen", path)
            self.shell.set_option("icono_izquierdo", "imagen")
        self.shell.open_edit()

    def _reset(self):
        self.shell.set_option("orden", copy.deepcopy(DEFAULT_ORDER))

    def showEvent(self, e):
        super().showEvent(e)
        self.shell.set_editing(True)

    def hideEvent(self, e):
        super().hideEvent(e)
        self.shell.set_editing(False)


class EditOverlay(QWidget):
    """Capa sobre la barra en modo edición: marca cada elemento y permite arrastrarlo."""
    NAMES = {"boton": "Botón", "app": "App activa", "musica": "Música", "reloj": "Reloj", "monitor": "Recursos",
             "iconos": "Iconos", "bandeja": "Bandeja", "estado": "Estado", "buscar": "Búsqueda"}

    def __init__(self, bar):
        super().__init__(bar)
        self.bar, self.drag, self.x0, self.x = bar, None, 0, 0
        self.setMouseTracking(True)
        self.setCursor(Qt.CursorShape.OpenHandCursor)
        self.hide()

    def mousePressEvent(self, e):
        self.drag = next((n for n, _, r in self.bar.placed if r.contains(e.position().toPoint())), None)
        self.x0 = self.x = e.position().x()
        self.update()

    def mouseMoveEvent(self, e):
        self.x = e.position().x()
        if self.drag:
            self.update()
        name = next((n for n, _, r in self.bar.placed if r.contains(e.position().toPoint())), None)
        self.setToolTip(self.NAMES.get(name, ""))

    def target(self):
        """(zona, posición dentro de la zona, x de la marca). La barra se divide en tres tercios."""
        zone = ("izquierda", "centro", "derecha")[max(0, min(2, int(self.x * 3 / max(1, self.width()))))]
        row = [(n, r) for n, z, r in self.bar.placed if z == zone and n != self.drag]
        after = [(n, r) for n, r in row if r.center().x() > self.x]
        mark = after[0][1].left() - 2 if after else row[-1][1].right() + 3 if row else \
            {"izquierda": 4, "centro": self.width() // 2, "derecha": self.width() - 5}[zone]
        return zone, after[0][0] if after else None, mark

    def mouseReleaseEvent(self, _):
        name, self.drag = self.drag, None
        if name and abs(self.x - self.x0) > 8:
            self.drag = name
            zone, before, _ = self.target()
            self.drag = None
            order = {z: [n for n in names if n != name] for z, names in CFG["orden"].items()}
            names = order[zone]
            names.insert(names.index(before) if before else len(names), name)
            self.bar.set_option("orden", order)
        self.update()

    def contextMenuEvent(self, e):
        e.accept()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        shade = QColor(T.accent)
        shade.setAlpha(45)
        p.fillRect(self.rect(), shade)
        live = {n for n, w in self.bar.widgets().items() if w}
        for name, _, r in self.bar.placed:
            moving = name == self.drag and abs(self.x - self.x0) > 8
            box = QRectF(r).adjusted(0.5, 0.5, -0.5, -0.5)
            if moving:
                box.translate(self.x - self.x0, 0)
            p.setPen(QPen(QColor(T.accent if moving else T.fg), 1.4, Qt.PenStyle.SolidLine if moving else Qt.PenStyle.DashLine))
            fill = QColor(T.accent)
            fill.setAlpha(150 if moving else 0)
            p.setBrush(fill)
            p.drawRoundedRect(box, 7, 7)
            if moving or name not in live:
                p.setPen(QColor(T.on_accent if moving else T.fg))
                p.setFont(text_font(9))
                p.drawText(box, Qt.AlignmentFlag.AlignCenter, self.NAMES[name])
        if self.drag and abs(self.x - self.x0) > 8:
            p.fillRect(QRectF(self.target()[2] - 1.5, 2, 3, self.height() - 4), QColor(T.fg))


class DockApps(Panel):
    """Lista de todas las aplicaciones: las marcadas están en el dock."""

    def __init__(self, shell):
        super().__init__(380)
        self.setFixedHeight(560)
        self.shell, self.apps = shell, []
        self.box.addWidget(label("Aplicaciones del dock", head=True))
        self.search = QLineEdit()
        self.search.setPlaceholderText("Buscar")
        self.search.textChanged.connect(self._filter)
        self.box.addWidget(self.search)
        self.list = QListWidget()
        self.list.setIconSize(QSize(24, 24))
        self.list.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.list.itemClicked.connect(self._flip)
        self.box.addWidget(self.list, 1)
        self.box.addWidget(button("Agregar otro programa (.exe)", self._browse))

    def refresh(self):
        pins = CFG["fijadas"] or []
        rows = [(self.shell.app_name(k), k) for k in pins]
        rows += [(n, k) for k, n in self.shell.names.items() if k not in pins]
        self.list.clear()
        for name, key in rows:
            it = QListWidgetItem(name)
            it.setData(Qt.ItemDataRole.UserRole, key)
            src = self.shell.overview.items.get(key)
            icon = src.icon() if src else self.shell.dock.icon_for(key, ())
            if icon:
                it.setIcon(icon)
            self._mark(it, key in pins)
            self.list.addItem(it)
        self.search.clear()
        self.search.setFocus()

    @staticmethod
    def _mark(it, on):
        name = it.text().removesuffix("   ✓")
        it.setText(name + "   ✓" if on else name)
        it.setToolTip("Quitar del dock" if on else "Agregar al dock")

    def _flip(self, it):
        key = it.data(Qt.ItemDataRole.UserRole)
        self.shell.dock.toggle_pin(key)
        self._mark(it, key in CFG["fijadas"])

    def _filter(self, text):
        for i in range(self.list.count()):
            self.list.item(i).setHidden(text.strip().lower() not in self.list.item(i).text().lower())

    def _browse(self):
        self.hide()
        path, _ = QFileDialog.getOpenFileName(None, "Agregar al dock", "", "Programas (*.exe)")
        if path:
            key = self.shell.windows.resolve(os.path.normpath(path))
            if key not in (CFG["fijadas"] or []):
                self.shell.dock.toggle_pin(key)


class SettingsPanel(OptionsPanel):
    def build(self):
        shell = self.shell
        self._title("Apariencia")
        self._choice("Efecto", "efecto", (("blur", "Desenfoque"), ("acrilico", "Acrílico"),
                                          ("transparente", "Transparente"), ("solido", "Sólido")))
        self._choice("Color", "tinte", (("tema", "Tema de Windows"), ("acento", "Color de Windows")))
        self._range("Opacidad de la barra", "opacidad_barra", 0, 100)
        self._range("Opacidad del dock", "opacidad_dock", 0, 100)
        self._range("Opacidad de los menús", "opacidad_paneles", 30, 100)
        self._title("Dock")
        self._choice("Mostrar", None, (("dock_papelera", "Papelera"), ("dock_menu", "Botón de Inicio")))
        self._choice("Posición", "dock_posicion", (("izquierda", "Izquierda"), ("abajo", "Abajo")))
        self._choice("Ocultar", "dock_modo", (("fijo", "Nunca"), ("inteligente", "Si estorba"), ("oculto", "Siempre")))
        self._range("Tamaño de los iconos", "dock_iconos", 24, 56)
        self.box.addWidget(button("Agregar o quitar aplicaciones del dock", lambda: shell.open_dock_apps()))
        self._title("Barra superior")
        self._choice("Botón izquierdo", "boton_izquierdo", (("inicio", "Menú de Windows"), ("actividades", "Actividades")))
        self.box.addWidget(button("Modo edición: mover elementos, tamaño e iconos", shell.open_edit))
        self.box.addWidget(button("Opciones de música", shell.open_music_options))
        self._title("Sistema")
        self._choice("Barra de Windows", "reemplazar_barra", ((True, "Desactivada"), (False, "Visible")))
        self._choice("Tecla Windows y dock", "menu_inicio", ((True, "Menú Inicio"), (False, "Actividades")))
        self._auto()
        foot = QHBoxLayout()
        foot.addWidget(label(f"Versión {guardian.VERSION} · {guardian.AUTHOR}", dim=True))
        foot.addStretch()
        foot.addWidget(button("Reiniciar barra", shell.restart))
        foot.addWidget(button("Salir", shell.quit))
        self.box.addLayout(foot)


# ---------------------------------------------------------------- la barra
class TopBar(QWidget):
    def __init__(self):
        super().__init__(None, Qt.WindowType.Tool | Qt.WindowType.FramelessWindowHint |
                         Qt.WindowType.WindowStaysOnTopHint | Qt.WindowType.WindowDoesNotAcceptFocus |
                         Qt.WindowType.NoDropShadowWindowHint)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setAttribute(Qt.WidgetAttribute.WA_AlwaysShowToolTips)
        self.setWindowTitle(so.APP_NAME)
        self.windows, self.groups, self.names = so.Windows(), [], {}
        self.active = None          # ventana en primer plano (sin contar las nuestras)
        self.active_key = None
        self.fullscreen = self.quitting = False
        self.history = deque([0.0], maxlen=60)
        self.net_prev = None
        self.popup = self.popup_owner = None
        self.popup_side = "down"
        self.tray_icons, self.tray_buttons, self.tray_dragging = [], [], False
        self.placed, self.editing, self.overlay = [], False, None  # placed: [(elemento, zona, rectángulo)]

        self.desks, self.app = LeftPill(self), AppPill(self)
        self.clock = SegmentPill(self)
        self.media_pill, self.monitor = MediaPill(self), MonitorPill(self)
        self.tray_pill, self.status = SegmentPill(self), SegmentPill(self)
        self.search_pill = SearchPill(self)
        self.overlay = EditOverlay(self)
        self.tray_pill.setToolTip("Aplicaciones en segundo plano")

        self.media, self.catalog = so.Media(), so.AppCatalog()
        self.tray, self.winkey = TrayHost(), WinKey()
        self.overview = Overview(self)
        self.p_calendar, self.p_media = CalendarPanel(), MediaPanel(self.media, self)
        self.p_monitor, self.p_tray = MonitorPanel(self.history), TrayPanel(self)
        self.p_quick, self.p_settings = QuickPanel(self.media, self), SettingsPanel(self)
        self.p_music, self.p_dock = MusicOptions(self), DockApps(self)
        self.p_edit, self.p_search = EditPanel(self), SearchPanel(self, self.search_pill)
        self.panels = [self.p_calendar, self.p_media, self.p_monitor, self.p_tray, self.p_quick, self.p_settings, self.p_music,
                       self.p_dock, self.p_edit, self.p_search]
        self.dock = Panel.dock = Dock(self)
        self.spectrum = Spectrum()
        self.spectrum.levels.connect(self._levels)

        for pill, panel in ((self.clock, self.p_calendar), (self.media_pill, self.p_media),
                            (self.monitor, self.p_monitor), (self.tray_pill, self.p_tray),
                            (self.status, self.p_quick), (self.search_pill, self.p_search)):
            pill.clicked.connect(lambda pl=pill, pn=panel: self.toggle(pn, pl))
        self.desks.clicked.connect(self._left_click)
        self.desks.middle.connect(self.toggle_overview)
        self.desks.wheel.connect(lambda d: so.go_to_desktop(max(0, min(so.desktops()[0] - 1, so.desktops()[1] - d))))
        self.app.clicked.connect(self.open_app_menu)
        self.media_pill.command.connect(self.media_command)
        self.media_pill.wheel.connect(self._wheel_media)
        self.status.wheel.connect(self._wheel_volume)
        self.media.changed.connect(self._media_changed)
        self.catalog.loaded.connect(self._catalog_loaded)
        self.catalog.icon_ready.connect(self.overview.set_icon)
        self.tray.changed.connect(self._tray_changed)
        self.notify = QSystemTrayIcon(app_icon(), self)  # icono propio, en esta bandeja y en la de Windows
        self.notify.setToolTip("Barra superior")
        self.notify.activated.connect(self._notify_menu)
        self.winkey.pressed.connect(self._win_pressed)

        self.hwnd = int(self.winId())
        self.appbar = so.AppBar(self.hwnd, so.ABE_TOP, round(bar_height() * self.devicePixelRatioF()))
        self.apply_shape()
        self.apply_system()
        self.tick_clock()
        self.tick_stats()
        self.tick_status()
        self.show()
        self.dock.show()
        self._notify_visible(True)
        self.tick_window()
        self.tick_apps()
        self.timers = []
        for ms, fn in ((250, self.tick_apps), (500, self.tick_window), (2000, self.tick_stats), (2000, self.tick_status)):
            t = QTimer(self, interval=ms)
            t.timeout.connect(fn)
            t.start()
            self.timers.append(t)
        self.media.start()
        self.catalog.start()

    # ---- configuración
    def apply_system(self):
        self.tray.start() if CFG["bandeja"] else self.tray.stop()
        self.winkey.stop() if CFG["menu_inicio"] else self.winkey.start()
        if CFG["reemplazar_barra"]:
            guardian.keep_hidden()
        else:
            guardian.restore()

    def set_option(self, key, value):
        if CFG[key] == value:
            return
        CFG[key] = value
        save_config()
        if key in ("bandeja", "menu_inicio", "reemplazar_barra"):
            self.apply_system()
            self.dock.state = None
        elif key == "efecto":
            self.apply_shape()
            for p in self.panels:
                if p.isVisible():
                    apply_effect(int(p.winId()), True)
        elif key == "barra_ancho":
            self.apply_shape()
            self.tick_window()
        elif key == "barra_alto":  # el espacio se reserva en el siguiente tick_window, no en cada paso
            self.appbar.size = round(value * self.devicePixelRatioF())
            self.dock.state = None
        if key == "color_dock":
            self.dock.state = None
        if key.startswith("musica"):
            self._media_active()
        if key.startswith("dock") or key == "efecto":
            self.dock.apply_config()
            self.tick_window()
        for w in (self, self.dock, *self.panels):
            w.update()
        for w in (*self.findChildren(QWidget), *self.dock.findChildren(QWidget)):
            w.update()
        self.relayout()

    def apply_shape(self):
        apply_effect(self.hwnd)
        so.round_corners(self.hwnd, CFG["barra_ancho"] < 100)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
        p.fillRect(self.rect(), T.background(CFG["opacidad_barra"]))

    def widgets(self):
        """Elemento -> widgets que lo forman ahora mismo (vacío si no hay nada que mostrar)."""
        return {
            "boton": [self.desks] if CFG["mostrar_boton"] else [],
            "app": [self.app] if CFG["mostrar_app"] and self.app.name else [],
            "musica": [self.media_pill] if CFG["musica"] and self.media_pill.wanted() else [],
            "reloj": [self.clock] if CFG["mostrar_reloj"] else [],
            "monitor": [self.monitor] if CFG["monitor"] else [],
            "iconos": list(self.tray_buttons) if CFG["bandeja"] else [],
            "bandeja": [self.tray_pill] if CFG["bandeja"] else [],
            "estado": [self.status],
            "buscar": [self.search_pill] if CFG["buscar"] else [],
        }

    def _place(self, widths):
        """Reparte los elementos en las tres zonas. Devuelve ([(elemento, zona, x, ancho)], caben)."""
        gap, m, total = 4, 4, self.width()
        zones = {z: [n for n in names if n in widths] for z, names in CFG["orden"].items()}

        def size(names):
            return sum(widths[n] + gap for n in names) - gap if names else 0
        left, mid, right = zones["izquierda"], zones["centro"], zones["derecha"]
        if "reloj" in mid:  # el reloj queda en el centro exacto y lo demás a sus lados
            before = mid[:mid.index("reloj")]
            mid_x = (total - widths["reloj"]) // 2 - (size(before) + gap if before else 0)
        else:
            mid_x = (total - size(mid)) // 2
        out, ok, end = [], True, 0
        for zone, names, x in (("izquierda", left, m), ("centro", mid, mid_x), ("derecha", right, total - m - size(right))):
            if names and x < end:
                ok = False
            for n in names:
                out.append((n, zone, x, widths[n]))
                x += widths[n] + gap
            end = max(end, x)
        return out, ok and end <= total + gap

    def relayout(self):
        h, y, live = self.height() - 4, 2, self.widgets()
        enabled = {"app": CFG["mostrar_app"], "musica": CFG["musica"], "iconos": CFG["bandeja"], "buscar": CFG["buscar"]}

        def width(name):
            if not live[name]:  # en modo edición se reserva un hueco para poder moverlo
                return 90 if self.editing and enabled.get(name) else 0
            if name == "iconos":
                return 30 * len(live[name])
            return live[name][0].wanted_width() if name != "musica" else self.media_pill.width_for(self.media_pill.level)
        # si no caben: primero la música con menos botones y después se ocultan los menos importantes
        for level, hidden in ((2, ()), (1, ()), (0, ()), (0, ("monitor",)), (0, ("monitor", "musica")),
                              (0, ("monitor", "musica", "app")), (0, ("monitor", "musica", "app", "iconos"))):
            self.media_pill.level = level
            self.search_pill.compact = level == 0  # si falta espacio, la búsqueda queda solo como lupa
            widths = {n: w for n in live if n not in hidden and (w := width(n))}
            placed, ok = self._place(widths)
            if ok:
                break
        self.placed = [(n, z, QRect(x, y, w, h)) for n, z, x, w in placed]
        shown = {n: r for n, _, r in self.placed}
        for pill in (self.desks, self.app, self.media_pill, self.clock, self.monitor, self.tray_pill, self.status,
                     self.search_pill):
            name = next((n for n, ws in live.items() if pill in ws and n in shown), None)
            if name:
                pill.setGeometry(shown[name])
            pill.setVisible(bool(name))
        side = min(30, h)
        for i, b in enumerate(self.tray_buttons):
            b.setFixedSize(side, side)
            if "iconos" in shown:
                b.move(shown["iconos"].x() + i * 30 + (30 - side) // 2, (self.height() - side) // 2)
            b.setVisible("iconos" in shown)
        self.media_pill.update()
        self.overlay.setGeometry(self.rect())
        self.overlay.raise_()
        self.overlay.update()

    def resizeEvent(self, _):
        self.relayout()

    # ---- paneles
    @staticmethod
    def _anchor(pill):
        return QRect(pill.mapToGlobal(pill.rect().topLeft()), pill.size())

    def toggle(self, panel, pill):
        was_open = panel.isVisible()
        self.close_panels()
        if not was_open:
            panel.open_at(self._anchor(pill))

    def popup_open(self):
        return bool(self.popup and self.popup.isVisible())

    def dock_popup_open(self):
        """Solo los menús del propio dock lo mantienen a la vista."""
        return (self.popup_open() and self.popup_side != "down") or self.p_dock.isVisible()

    def close_panels(self):
        self.dock.preview.close_preview()
        for p in (*self.panels, self.overview, self.popup):
            if p:
                p.hide()

    def open_popup(self, panel, anchor, side="down", owner=None):
        again = self.popup_open() and owner is not None and self.popup_owner == owner
        self.close_panels()
        if self.popup:
            self.popup.deleteLater()
        self.popup, self.popup_owner, self.popup_side = panel, owner, side
        if not again:  # segundo clic en el mismo botón: solo cerrar
            panel.open_at(anchor, side)

    def toggle_overview(self, apps=False):
        was_open = self.overview.isVisible() and self.overview.want_apps == apps
        self.close_panels()
        if not was_open:
            self.overview.open(apps)

    def _left_click(self):
        if CFG["boton_izquierdo"] == "inicio":
            self.close_panels()
            so.send_keys(0x5B)  # tecla Windows
        else:
            self.toggle_overview()

    def open_dock_apps(self, item=None):
        self.close_panels()
        if item:
            side = "up" if CFG["dock_posicion"] == "abajo" else "right"
            self.p_dock.open_at(self._anchor(item), side)
        else:
            self.p_dock.open_at(self._anchor(self.status))

    def _notify_visible(self, on):
        """Nunca llamar a show(), hide() ni setIcon() directamente con el icono visible: Windows consulta
        a nuestra bandeja (otro hilo de Python) mientras Qt retiene el intérprete y ambos se bloquean.
        En cola, lo ejecuta el bucle de Qt con el intérprete libre."""
        QMetaObject.invokeMethod(self.notify, "show" if on else "hide", Qt.ConnectionType.QueuedConnection)

    def _notify_menu(self, _reason):
        """Menú del icono propio de la bandeja."""
        hidden = CFG["reemplazar_barra"]
        rows = ["Barra superior",
                ("Configuración", self.open_settings),
                ("Modo edición de la barra", self.open_edit),
                ("Agregar o quitar aplicaciones del dock", self.open_dock_apps),
                ("Mostrar la barra de Windows" if hidden else "Desactivar la barra de Windows",
                 lambda: self.set_option("reemplazar_barra", not hidden)),
                None, ("Reiniciar", self.restart), ("Salir", self.quit)]
        self.open_popup(MenuPanel(rows, 330), QRect(QCursor.pos(), QSize(1, 1)))

    def open_apps(self):
        """Botón de la cuadrícula del dock."""
        if CFG["menu_inicio"]:
            self.close_panels()
            so.send_keys(0x5B)  # tecla Windows
        else:
            self.toggle_overview(apps=True)

    def _win_pressed(self):
        if self.overview.isVisible():
            self.overview.hide()
        else:
            self.toggle_overview()

    def open_settings(self):
        self.toggle(self.p_settings, self.status)

    def open_edit(self):
        self.close_panels()
        c = self.geometry()
        self.p_edit.open_at(QRect(c.center().x(), c.top(), 1, c.height()))

    def set_editing(self, on):
        self.editing = on
        self.overlay.setVisible(on)
        self.relayout()

    def open_music_options(self):
        self.toggle(self.p_music, self.media_pill if self.media_pill.isVisible() else self.status)

    def contextMenuEvent(self, e):
        if self.media_pill.isVisible() and self.media_pill.geometry().contains(e.pos()):
            self.open_music_options()
        else:
            self.open_settings()

    def media_app(self):
        """(clave, ventanas) de la aplicación que está reproduciendo."""
        info = self.media_pill.info
        key = self.windows.resolve(info["app"]) if info else None
        return key, dict(self.groups).get(key, [])

    def media_audio(self):
        key, _ = self.media_app()
        return so.app_audio(self.windows.exe(key)) if key else []

    def media_command(self, name):
        if name == "like":
            key, wins = self.media_app()
            self.close_panels()
            if wins:
                so.spotify_like(wins[0][0], QTimer.singleShot)
            elif key:
                self.launch(key)  # sin ventana no hay a quién enviarle el atajo
        elif name == "mute":
            audio = self.media_audio()
            if audio:
                self.media_pill.muted = not audio[0].GetMute()
                for a in audio:
                    a.SetMute(self.media_pill.muted, None)
                self.media_pill.update()
        else:
            self.media.command(name)

    def _wheel_media(self, d):
        for a in self.media_audio():
            a.SetMasterVolume(max(0.0, min(1.0, a.GetMasterVolume() + 0.04 * d)), None)

    def _levels(self, levels):
        self.media_pill.set_levels(levels)
        self.p_media.set_levels(levels)

    def _media_active(self):
        """El análisis de sonido solo trabaja cuando hay algo que dibujar."""
        info = self.media_pill.info
        self.spectrum.set_active(bool(info and info["playing"] and CFG["musica"] and CFG["musica_visualizador"]
                                      and CFG["musica_progreso"] and not self.fullscreen))

    def open_app_menu(self):
        wins = dict(self.groups).get(self.active_key)
        if wins and self.active:
            self.open_popup(AppMenu(self, self.active_key, self.active, wins), self._anchor(self.app), owner="app")

    # ---- aplicaciones
    def app_name(self, key, wins=()):
        if key in self.names:
            return self.names[key]
        exe = key if os.path.isabs(key) else self.windows.exe(key)
        if exe:
            return os.path.splitext(os.path.basename(exe))[0].capitalize()
        return wins[0][1] if wins else key

    def launch(self, key):
        try:
            so.launch(key)
        except OSError:
            pass

    def _catalog_loaded(self, apps):
        if not apps:
            return
        self.names = {app_id: name for name, app_id, _ in apps}
        self.windows.set_catalog(apps)
        self.overview.set_apps(apps)
        if CFG["fijadas"] is None:
            CFG["fijadas"] = so.pinned_in_taskbar(apps)
            save_config()
        self.dock.state = None
        self.active_key = None
        self.tick_apps()

    def tick_apps(self):
        self.groups = self.windows.groups()
        fg = so.user32.GetForegroundWindow()
        key = next((k for k, wins in self.groups if any(h == fg for h, _ in wins)), None)
        if key or (fg and so.window_class(fg) in ("Progman", "WorkerW")):
            changed = key != self.active_key
            self.active, self.active_key = (fg if key else None), key
        else:  # un panel nuestro o algo del sistema: se conserva la última, si sigue abierta
            changed = bool(self.active and not so.user32.IsWindow(self.active))
            if changed:
                self.active = self.active_key = None
        if changed:
            wins = dict(self.groups).get(self.active_key)
            if wins:
                self.app.set_app(self.app_name(self.active_key, wins), self.dock.icon_for(self.active_key, wins))
            else:
                self.app.set_app("", None)
            self.relayout()
        self.dock.rebuild()

    # ---- actualizaciones periódicas
    def tick_clock(self):
        n = datetime.now()
        text = f"{n.day} {MESES[n.month - 1][:3]}  {n:%H:%M}"
        self.clock.set_segments([(f"{DIAS[n.weekday()]} {text}", text_font(10, True), None, None)])
        if self.p_calendar.isVisible():
            self.p_calendar.tick(n)
        QTimer.singleShot(1005 - n.microsecond // 1000, self.tick_clock)

    def tick_stats(self):
        cpu, mem, net = psutil.cpu_percent(), psutil.virtual_memory(), psutil.net_io_counters()
        self.history.append(cpu)
        self.monitor.set_values(cpu, mem.percent)
        down = up = 0
        if self.net_prev:
            down = max(0, net.bytes_recv - self.net_prev.bytes_recv) / 2
            up = max(0, net.bytes_sent - self.net_prev.bytes_sent) / 2
        self.net_prev = net
        self.monitor.setToolTip(f"↓ {fmt_rate(down)}   ↑ {fmt_rate(up)}")
        if self.p_monitor.isVisible():
            self.p_monitor.update_stats(cpu, mem, down, up)

    def tick_status(self):
        if T.sync():  # cambió el color de acento o el modo claro/oscuro
            QApplication.instance().setStyleSheet(T.stylesheet())
            self._notify_visible(False)
            QTimer.singleShot(300, lambda: (self.notify.setIcon(app_icon()), self._notify_visible(True)))
            self.dock.reload_icons()  # algunas aplicaciones cambian de icono con el tema
            for w in (self, self.dock, *self.panels):
                w.update()
        (net, bars), vol, bat = so.network_state(), so.get_volume(), so.battery_status()
        ic, dim = icon_font(11), "#9a9a9e"
        seg = [(network_glyph(net, bars), ic, None if net else dim, None),
               (volume_glyph(vol), ic, None if vol else dim, None)]
        if bat:
            seg += [(bat, ic, None, 25), (f"{bat[0]}%", text_font(9), None, None)]
        self.status.set_segments(seg)
        self.status.setToolTip(f"Volumen {vol[0]} %" if vol else "")
        self.tray_pill.set_segments([(I_DOWN, icon_font(9), None, None)])
        if self.p_quick.isVisible():
            self.p_quick.sync_volume(vol)
        self.relayout()

    def _wheel_volume(self, d):
        v = so.get_volume()
        if v:
            so.set_volume(v[0] + 2 * d)
            self.tick_status()

    def _media_changed(self, info):
        before = self.media_pill.width_for(2), self.media_pill.wanted()
        self.media_pill.set_info(info)
        self.p_media.set_info(info)
        self._media_active()
        if (self.media_pill.width_for(2), self.media_pill.wanted()) != before:
            self.relayout()

    def _tray_changed(self, icons):
        self.tray_icons = icons
        if self.tray_dragging:
            return  # se redibuja al soltar
        by_id = {i["id"]: i for i in icons}
        for b in self.tray_buttons:
            b.hide()
            b.deleteLater()
        self.tray_buttons = [TrayIcon(by_id[k], self, self, 30) for k in CFG["bandeja_visibles"] if k in by_id]
        self.p_tray.set_icons([i for i in icons if i["id"] not in CFG["bandeja_visibles"]])
        self.relayout()

    def tray_drop(self, icon_id, pos):
        """Soltar sobre la barra lo deja a la vista en ese sitio; soltarlo fuera lo guarda en el panel."""
        self.tray_dragging = False
        shown = [k for k in CFG["bandeja_visibles"] if k != icon_id]
        if self.geometry().contains(pos):
            x = self.mapFromGlobal(pos).x()
            after = [b.icon["id"] for b in self.tray_buttons if b.x() + b.width() / 2 > x and b.icon["id"] != icon_id]
            shown.insert(shown.index(after[0]) if after else len(shown), icon_id)
        CFG["bandeja_visibles"] = shown
        save_config()
        # se espera a que termine el evento del icono antes de reemplazarlo
        QTimer.singleShot(0, lambda: self._tray_changed(self.tray_icons))

    def tick_window(self):
        if self.quitting:
            return
        if CFG["reemplazar_barra"]:
            guardian.keep_hidden()
        self.desks.set_state(so.desktops())
        self.fullscreen = so.foreground_is_fullscreen()
        if self.fullscreen == self.isVisible():
            self.setVisible(not self.fullscreen)
        self.appbar.sync()
        rect = self.appbar.rect
        if rect:  # se reserva todo el borde, pero la barra puede ser más estrecha y va centrada
            full = rect[2] - rect[0]
            side = (full - full * CFG["barra_ancho"] // 100) // 2
            rect = rect[0] + side, rect[1], rect[2] - side, rect[3]
        if rect and so.raw_rect(self.hwnd) != rect:  # Qt u otro programa pudo moverla
            x0, y0, x1, y1 = rect
            so.user32.SetWindowPos(self.hwnd, None, x0, y0, x1 - x0, y1 - y0, 0x14)  # NOZORDER | NOACTIVATE
        if self.dock.appbar:
            self.dock.appbar.sync()

    # ---- salida
    def shutdown(self):
        """Deja Windows como estaba."""
        if self.quitting:
            return
        self.quitting = True
        self.close_panels()
        self.hide()
        self.dock.poll.stop()
        self.dock.hide()
        self.spectrum.set_active(False)
        self.winkey.stop()
        self.dock.remove_appbar()
        self.appbar.remove()
        self.tray.stop()
        self.p_search.shutdown()
        self.notify.hide()  # después de cerrar nuestra bandeja (ver _notify_visible)

    def quit(self):
        self.shutdown()
        guardian.restore()
        QApplication.quit()

    def restart(self):
        self.shutdown()
        so.release_mutex()
        subprocess.Popen([sys.executable] if guardian.FROZEN else [sys.executable, SCRIPT], env=guardian.clean_env())
        QApplication.quit()

    def session_ending(self, _manager):
        # al apagar el equipo: si la barra no arranca con Windows, devolver la de Windows
        if not so.autostart_enabled():
            guardian.restore()

    def closeEvent(self, _):
        self.quit()


def main():
    if not so.acquire_mutex():
        return
    sys.setswitchinterval(0.002)  # el hilo del teclado debe responder rápido
    load_config()
    T.sync()
    app = QApplication(sys.argv)
    app.setQuitOnLastWindowClosed(False)
    app.setStyle("Fusion")
    app.setWindowIcon(app_icon())
    app.setStyleSheet(T.stylesheet())
    guardian.start_watch()
    bar = TopBar()
    app.commitDataRequest.connect(bar.session_ending, Qt.ConnectionType.DirectConnection)
    app.exec()
    os._exit(0)  # los hilos de WinRT no deben seguir vivos mientras Qt se destruye


if __name__ == "__main__":
    main()
