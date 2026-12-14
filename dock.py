"""Dock flotante al estilo de Ubuntu.

Autor: Bryan Magos
"""
import os
import time

from PySide6.QtCore import QPointF, QPropertyAnimation, QRect, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QCursor, QFontMetrics, QIcon, QPainter, QPixmap
from PySide6.QtWidgets import QApplication, QWidget

import sistema as so
from piezas import (CFG, I_TRASH, MenuPanel, Pill, T, apply_effect, bar_height, draw_icon, draw_windows_logo, icon_font, save_config,
                    text_font)

MARGIN, PAD = 6, 6  # separación del borde de la pantalla y relleno interior


class PreviewCard(QWidget):
    """Una ventana dentro de la vista previa: título, botón de cerrar y su miniatura en vivo."""
    W, H, CAPTION = 232, 140, 30
    chosen = Signal()
    closed = Signal()

    def __init__(self, parent, hwnd, title, icon):
        super().__init__(parent)
        self.hwnd, self.title, self.icon = hwnd, title, icon
        self.hover = False
        self.minimized = bool(so.user32.IsIconic(hwnd))
        self.setFixedSize(self.W, self.H + self.CAPTION)
        self.setToolTip(title)

    def close_rect(self):
        return QRect(self.width() - 28, 3, 24, 24)

    def thumb_rect(self):
        """Dónde va la miniatura (con la proporción de la ventana), en coordenadas de la tarjeta."""
        x0, y0, x1, y1 = so.window_rect(self.hwnd)
        w, h = max(1, x1 - x0), max(1, y1 - y0)
        box = QRect(8, self.CAPTION, self.W - 16, self.H - 8)
        k = min(box.width() / w, box.height() / h)
        tw, th = round(w * k), round(h * k)
        return QRect(box.x() + (box.width() - tw) // 2, box.y() + (box.height() - th) // 2, tw, th)

    def enterEvent(self, _):
        self.hover = True
        self.update()

    def leaveEvent(self, _):
        self.hover = False
        self.update()

    def mouseReleaseEvent(self, e):
        if not self.rect().contains(e.position().toPoint()):
            return
        if e.button() == Qt.MouseButton.MiddleButton or \
                (e.button() == Qt.MouseButton.LeftButton and self.close_rect().contains(e.position().toPoint())):
            self.closed.emit()
        elif e.button() == Qt.MouseButton.LeftButton:
            self.chosen.emit()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if self.hover:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(34))
            p.drawRoundedRect(QRectF(self.rect()), 10, 10)
        x = 10
        if self.icon:
            draw_icon(p, x, (self.CAPTION - 16) / 2, self.icon, 16, self.devicePixelRatioF())
            x += 24
        f = text_font(9)
        p.setFont(f)
        p.setPen(QColor(T.fg))
        right = self.close_rect().left() - 4 if self.hover else self.width() - 10
        p.drawText(QRectF(x, 0, right - x, self.CAPTION), Qt.AlignmentFlag.AlignVCenter,
                   QFontMetrics(f).elidedText(self.title, Qt.TextElideMode.ElideRight, right - x))
        if self.hover:
            p.setFont(icon_font(8))
            p.drawText(self.close_rect(), Qt.AlignmentFlag.AlignCenter, "\uE8BB")
        if self.minimized:  # Windows no dibuja las minimizadas: se muestra el icono en grande
            r = QRect(8, self.CAPTION, self.W - 16, self.H - 8)
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(16))
            p.drawRoundedRect(QRectF(r), 8, 8)
            if self.icon:
                draw_icon(p, r.center().x() - 24, r.center().y() - 24, self.icon, 48, self.devicePixelRatioF())


class Preview(QWidget):
    """Vistas previas de las ventanas de una aplicación al pasar el mouse por su icono del dock."""

    def __init__(self, dock):
        super().__init__(None, Qt.WindowType.Tool | Qt.WindowType.FramelessWindowHint |
                         Qt.WindowType.WindowStaysOnTopHint | Qt.WindowType.WindowDoesNotAcceptFocus |
                         Qt.WindowType.NoDropShadowWindowHint)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setWindowTitle(so.APP_NAME + " vista previa")
        self.dock, self.key, self.windows = dock, None, ()
        self.cards, self.thumbs = [], []
        self.show_timer = QTimer(self, singleShot=True, interval=450)
        self.show_timer.timeout.connect(self._show_pending)
        self.hide_timer = QTimer(self, singleShot=True, interval=300)
        self.hide_timer.timeout.connect(self._maybe_hide)
        self.pending = None

    # -- cuándo se muestra
    def hover_item(self, it):
        self.hide_timer.stop()
        if not it.windows or self.dock.dragging or self.dock.shell.popup_open():
            self.pending = None
            self.show_timer.stop()
            if self.isVisible() and it.key != self.key:
                self.close_preview()
            return
        self.pending = it
        if self.isVisible():  # ya hay una abierta: se cambia al instante, como en Windows
            self._show_pending()
        else:
            self.show_timer.start()

    def leave_item(self):
        self.show_timer.stop()
        self.pending = None
        self.hide_timer.start()

    def enterEvent(self, _):
        self.hide_timer.stop()

    def leaveEvent(self, _):
        self.hide_timer.start()

    def _maybe_hide(self):
        if not self.geometry().contains(QCursor.pos()):
            self.close_preview()

    def _show_pending(self):
        it = self.pending
        try:  # el dock pudo reconstruirse entretanto y borrar ese icono
            if it is not None and it.parent() is self.dock and it.windows:
                self.open_for(it)
        except RuntimeError:
            self.pending = None

    # -- contenido
    def open_for(self, it):
        if self.isVisible() and self.key == it.key and self.windows == tuple(it.windows):
            return
        self.clear()
        self.key, self.windows = it.key, tuple(it.windows)
        scr = QApplication.primaryScreen().availableGeometry()
        gap, pad = 6, 8
        per_row = max(1, min(len(self.windows), (scr.width() - 40) // (PreviewCard.W + gap)))
        for i, (hwnd, title) in enumerate(self.windows):
            card = PreviewCard(self, hwnd, title, it.icon)
            r, c = divmod(i, per_row)
            card.move(pad + c * (PreviewCard.W + gap), pad + r * (PreviewCard.H + PreviewCard.CAPTION + gap))
            card.chosen.connect(lambda h=hwnd: self._choose(h))
            card.closed.connect(lambda h=hwnd: self._close_window(h))
            card.show()
            self.cards.append(card)
        rows = -(-len(self.cards) // per_row)
        self.setFixedSize(2 * pad + per_row * PreviewCard.W + (per_row - 1) * gap,
                          2 * pad + rows * (PreviewCard.H + PreviewCard.CAPTION) + (rows - 1) * gap)
        # junto al icono, hacia dentro de la pantalla
        a = QRect(it.mapToGlobal(it.rect().topLeft()), it.size())
        if CFG["dock_posicion"] == "abajo":
            x, y = a.center().x() - self.width() // 2, self.dock.home.top() - 8 - self.height()
        else:
            x, y = self.dock.home.right() + 8, a.center().y() - self.height() // 2
        self.move(max(scr.left() + 4, min(x, scr.right() - 4 - self.width())),
                  max(scr.top() + bar_height() + 4, min(y, scr.bottom() - 4 - self.height())))
        apply_effect(int(self.winId()), True)
        self.show()
        self.raise_()
        self._place_thumbnails()

    def _place_thumbnails(self):
        dpr, dest = self.devicePixelRatioF(), int(self.winId())
        for card in self.cards:
            if card.minimized:
                continue
            t = so.Thumbnail(dest, card.hwnd)
            r = card.thumb_rect().translated(card.pos())
            t.place(*(round(v * dpr) for v in (r.x(), r.y(), r.width(), r.height())))
            self.thumbs.append(t)

    def clear(self):
        for t in self.thumbs:
            t.close()
        self.thumbs = []
        for c in self.cards:
            c.hide()
            c.deleteLater()
        self.cards = []

    def close_preview(self):
        self.show_timer.stop()
        self.hide_timer.stop()
        self.pending = None
        self.clear()
        self.key, self.windows = None, ()
        self.hide()

    def refresh_from(self, items):
        """Tras reconstruir el dock: actualiza la vista abierta (p. ej. si se cerró una ventana)."""
        if not self.isVisible():
            return
        it = next((i for i in items if i.key == self.key and i.windows), None)
        if it is None:
            self.close_preview()
        elif tuple(it.windows) != self.windows:
            self.open_for(it)

    def _choose(self, hwnd):
        self.close_preview()
        so.activate(hwnd)

    def _close_window(self, hwnd):
        so.close_window(hwnd)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
        p.fillRect(self.rect(), T.background(CFG["opacidad_paneles"]))


class DockItem(Pill):
    """Clic: abrir/alternar. Clic central: nueva ventana. Clic derecho: menú. Arrastrar: reordenar."""
    middle = Signal()
    menu = Signal()
    dragged = Signal(object)
    ink_key = "color_dock"

    def __init__(self, dock, key, icon=None, windows=(), active=False, kind="app", tip=""):
        super().__init__(dock)
        self.key, self.icon, self.windows, self.active, self.kind = key, icon, windows, active, kind
        self.press = None
        self.setToolTip(tip)

    def enterEvent(self, e):
        super().enterEvent(e)
        if self.kind == "app":
            self.parent().preview.hover_item(self)

    def leaveEvent(self, e):
        super().leaveEvent(e)
        if self.kind == "app":
            self.parent().preview.leave_item()

    def mousePressEvent(self, e):
        self.press = e.position().toPoint()
        if e.button() != Qt.MouseButton.LeftButton or len(self.windows) < 2:
            self.parent().preview.close_preview()

    def mouseMoveEvent(self, e):
        if self.press and self.kind == "app" and e.buttons() & Qt.MouseButton.LeftButton:
            if self.parent().dragging or (e.position().toPoint() - self.press).manhattanLength() > 12:
                self.parent().dragging = self
                self.dragged.emit(e.globalPosition().toPoint())

    def mouseReleaseEvent(self, e):
        self.press = None
        if self.parent().dragging:
            self.parent().end_drag()
        elif e.button() == Qt.MouseButton.MiddleButton:
            self.middle.emit()
        elif e.button() == Qt.MouseButton.RightButton:
            self.menu.emit()
        else:
            super().mouseReleaseEvent(e)

    def contextMenuEvent(self, e):
        e.accept()

    def draw(self, p):
        w, h, s = self.width(), self.height(), CFG["dock_iconos"]
        if self.active and not self.hover:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(30))
            p.drawRoundedRect(QRectF(self.rect()), 8, 8)
        if self.kind == "grid" and CFG["menu_inicio"]:
            draw_windows_logo(p, w / 2, h / 2, s * 0.76)
        elif self.kind == "grid":  # nueve puntos: "Mostrar aplicaciones"
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(QColor(T.fg))
            step, r = s * 0.27, s * 0.075
            for i in range(9):
                p.drawEllipse(QPointF(w / 2 + (i % 3 - 1) * step, h / 2 + (i // 3 - 1) * step), r, r)
        elif self.kind == "trash" and not self.icon:
            p.setPen(QColor(T.fg))
            p.setFont(icon_font(round(s * 0.5)))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, I_TRASH)
        elif self.icon:
            p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
            draw_icon(p, (w - s) / 2, (h - s) / 2, self.icon, s, self.devicePixelRatioF())
        else:
            p.setPen(QColor(T.fg))
            p.setFont(text_font(round(s * 0.4), True))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, (self.toolTip() or "?")[:1].upper())
        # un punto por ventana, como en Ubuntu
        n = min(4, len(self.windows))
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(QColor(T.accent) if self.active else T.a(200))
        for i in range(n):
            off = (i - (n - 1) / 2) * 6
            p.drawEllipse(QPointF(w / 2 + off, h - 2) if CFG["dock_posicion"] == "abajo"
                          else QPointF(2, h / 2 + off), 2, 2)


class Dock(QWidget):
    def __init__(self, shell):
        super().__init__(None, Qt.WindowType.Tool | Qt.WindowType.FramelessWindowHint |
                         Qt.WindowType.WindowStaysOnTopHint | Qt.WindowType.WindowDoesNotAcceptFocus |
                         Qt.WindowType.NoDropShadowWindowHint)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self.setAttribute(Qt.WidgetAttribute.WA_AlwaysShowToolTips)
        self.setWindowTitle(so.APP_NAME + " dock")
        self.shell = shell
        self.items, self.state, self.dragging = [], None, None
        self.icons = {}
        self.line = None           # posición del separador
        self.home = QRect()        # dónde va el dock cuando está visible
        self.shown, self.last_inside = True, 0.0
        self.appbar = None
        self.preview = Preview(self)
        self.hwnd = int(self.winId())
        self.anim = QPropertyAnimation(self, b"pos", self)
        self.anim.setDuration(160)
        self.anim.finished.connect(lambda: self.shown or self.hide())
        self.poll = QTimer(self, interval=100)
        self.poll.timeout.connect(self.tick)
        self.trash_full = so.trash_has_items()
        self.trash_timer = QTimer(self, interval=4000)
        self.trash_timer.timeout.connect(self.check_trash)
        self.trash_timer.start()
        self.apply_config()
        self.poll.start()

    def apply_config(self):
        """Tras cambiar posición, tamaño, modo o aspecto."""
        self.remove_appbar()
        if CFG["dock_modo"] == "fijo":
            size = CFG["dock_iconos"] + 10 + 2 * PAD + 2 * MARGIN
            edge = so.ABE_BOTTOM if CFG["dock_posicion"] == "abajo" else so.ABE_LEFT
            self.appbar = so.AppBar(self.hwnd, edge, round(size * self.devicePixelRatioF()))
        self.state = None
        apply_effect(self.hwnd, True)
        self.rebuild()

    def remove_appbar(self):
        if self.appbar:
            self.appbar.remove()
            self.appbar = None

    def paintEvent(self, _):
        p = QPainter(self)
        p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Source)
        p.fillRect(self.rect(), T.background(CFG["opacidad_dock"]))
        if self.line:
            p.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceOver)
            p.fillRect(self.line, T.a(70))

    # ---- contenido
    def icon_for(self, key, windows):
        if key not in self.icons:
            img = self.shell.windows.icon(key, windows[0][0]) if windows else \
                so.shell_icon(key if os.path.isabs(key) else "shell:AppsFolder\\" + key)
            if img:
                self.icons[key] = QIcon(QPixmap.fromImage(img))
        return self.icons.get(key)

    def reload_icons(self):
        self.icons.clear()
        self.shell.windows.forget_icons()
        self.state = None

    def check_trash(self):
        full = so.trash_has_items()
        if full != self.trash_full:
            self.trash_full = full
            self.icons.pop("shell:RecycleBinFolder", None)
            self.state = None

    def trash_icon(self):
        key = "shell:RecycleBinFolder"
        if key not in self.icons:
            img = so.shell_icon(key)
            if img:
                self.icons[key] = QIcon(QPixmap.fromImage(img))
        return self.icons.get(key)

    def entries(self):
        """[(clave, ventanas)]: primero las fijadas y después las demás abiertas."""
        groups = dict(self.shell.groups)
        pinned = CFG["fijadas"] or []
        return [(k, groups.get(k, [])) for k in pinned] + [(k, w) for k, w in groups.items() if k not in pinned]

    def rebuild(self):
        if self.dragging:
            return
        entries, active = self.entries(), self.shell.active
        scr = QApplication.primaryScreen().geometry()
        state = (entries, active, scr)
        if state == self.state:
            return
        self.state = state
        for it in self.items:
            it.hide()
            it.deleteLater()
        vertical = CFG["dock_posicion"] != "abajo"
        cell, gap, sep = CFG["dock_iconos"] + 10, 3, 9
        room = (scr.height() - bar_height() if vertical else scr.width()) - 2 * MARGIN - 2 * PAD - sep
        fit = max(1, room // (cell + gap) - 2)
        self.items = []
        for key, wins in entries[:fit]:
            it = DockItem(self, key, self.icon_for(key, wins), wins, any(h == active for h, _ in wins),
                          tip=self.shell.app_name(key, wins))
            it.clicked.connect(lambda i=it: self.activate_item(i))
            it.middle.connect(lambda i=it: self.launch(i.key))
            it.menu.connect(lambda i=it: self.item_menu(i))
            it.dragged.connect(lambda pt, i=it: self.drag_to(i, pt))
            self.items.append(it)
        trash = DockItem(self, "papelera", self.trash_icon(), kind="trash", tip="Papelera")
        trash.clicked.connect(lambda: (self.shell.close_panels(), os.startfile("shell:RecycleBinFolder")))
        trash.menu.connect(lambda i=trash: self.popup(i, [("Abrir", lambda: os.startfile("shell:RecycleBinFolder")),
                                                          ("Vaciar papelera", so.empty_trash)]))
        grid = DockItem(self, "", kind="grid", tip="Inicio" if CFG["menu_inicio"] else "Mostrar aplicaciones")
        grid.clicked.connect(lambda: self.shell.open_apps())
        grid.menu.connect(lambda: self.popup(grid, [
            ("Agregar o quitar aplicaciones", lambda: self.shell.open_dock_apps(grid)),
            ("Configuración", self.shell.open_settings)]))
        for it, key in ((trash, "dock_papelera"), (grid, "dock_menu")):
            if CFG[key]:
                self.items.append(it)
            else:
                it.hide()
                it.deleteLater()
        extras = [it for it in self.items if it.kind != "app"]

        pos, self.line = PAD, None
        for i, it in enumerate(self.items):
            if extras and it is extras[0] and i:
                self.line = QRect(PAD + 6, pos + 2, cell - 12, 1) if vertical else QRect(pos + 2, PAD + 6, 1, cell - 12)
                pos += sep
            it.setGeometry(*((PAD, pos) if vertical else (pos, PAD)), cell, cell)
            pos += cell + gap
        length, thick = pos - gap + PAD, cell + 2 * PAD
        if vertical:
            self.home = QRect(scr.left() + MARGIN, scr.top() + bar_height() + (scr.height() - bar_height() - length) // 2,
                              thick, length)
        else:
            self.home = QRect(scr.left() + (scr.width() - length) // 2, scr.bottom() + 1 - thick - MARGIN, length, thick)
        self.setFixedSize(self.home.size())
        self.anim.stop()
        self.move(self.home.topLeft() if self.shown else self.away())
        for it in self.items:
            it.hover = self.isVisible() and it.rect().contains(it.mapFromGlobal(QCursor.pos()))
            it.show()
        self.preview.refresh_from(self.items)
        self.update()

    # ---- acciones
    def launch(self, key):
        self.shell.close_panels()
        self.shell.launch(key)

    def activate_item(self, it):
        if not it.windows:
            self.launch(it.key)
        elif len(it.windows) > 1:
            self.shell.close_panels()
            if self.preview.isVisible() and self.preview.key == it.key:
                self.preview.close_preview()
            else:
                self.preview.open_for(it)
        else:
            self.shell.close_panels()
            hwnd = it.windows[0][0]
            if so.user32.GetForegroundWindow() == hwnd and not so.user32.IsIconic(hwnd):
                so.minimize(hwnd)
            else:
                so.activate(hwnd)

    def item_menu(self, it):
        rows = [(t if len(t) < 42 else t[:40] + "…", lambda h=h: so.activate(h), h == self.shell.active)
                for h, t in it.windows]
        if rows:
            rows.append(None)
        pinned = it.key in (CFG["fijadas"] or [])
        rows += [("Nueva ventana" if it.windows else "Abrir", lambda: self.launch(it.key)),
                 ("Quitar del dock" if pinned else "Fijar en el dock", lambda: self.toggle_pin(it.key))]
        if it.windows:
            rows.append(None)
            rows.append(("Cerrar" if len(it.windows) == 1 else f"Cerrar {len(it.windows)} ventanas",
                         lambda: [so.close_window(h) for h, _ in it.windows]))
        rows += [None, ("Agregar o quitar aplicaciones", lambda: self.shell.open_dock_apps(it))]
        self.popup(it, [it.toolTip()] + rows)

    def popup(self, it, rows):
        self.preview.close_preview()
        side = "up" if CFG["dock_posicion"] == "abajo" else "right"
        self.shell.open_popup(MenuPanel(rows, 320), QRect(it.mapToGlobal(it.rect().topLeft()), it.size()), side, it.key)

    def toggle_pin(self, key):
        pins = CFG["fijadas"] = list(CFG["fijadas"] or [])
        pins.remove(key) if key in pins else pins.append(key)
        save_config()
        self.rebuild()

    def drag_to(self, it, pt):
        """Mueve el icono arrastrado a la posición del que tiene debajo."""
        pt = self.mapFromGlobal(pt)
        pins = list(CFG["fijadas"] or [])
        other = next((o for o in self.items if o is not it and o.kind == "app" and o.geometry().contains(pt)), None)
        if other and it.key in pins and other.key in pins:
            a, b = pins.index(it.key), pins.index(other.key)
            pins.insert(b, pins.pop(a))
            CFG["fijadas"] = pins
            apps = [i for i in self.items if i.kind == "app"]
            slots = [i.geometry() for i in apps]
            apps.insert(apps.index(other), apps.pop(apps.index(it))) if b < a else \
                apps.insert(apps.index(other) + 1, it) or apps.remove(it)
            for i, g in zip(apps, slots):
                i.setGeometry(g)
            self.items = apps + [i for i in self.items if i.kind != "app"]

    def end_drag(self):
        self.dragging = None
        save_config()
        self.state = None
        QTimer.singleShot(0, self.rebuild)

    # ---- mostrar y ocultar
    def away(self):
        """Posición fuera de la pantalla."""
        d = self.home.width() + MARGIN + 2 if CFG["dock_posicion"] != "abajo" else self.home.height() + MARGIN + 2
        return self.home.topLeft() - (QRect(0, 0, 0, 0).topLeft() +
                                      (QPointF(d, 0) if CFG["dock_posicion"] != "abajo" else QPointF(0, -d)).toPoint())

    def covered(self):
        """¿Hay alguna ventana encima del sitio del dock?"""
        r = self.devicePixelRatioF()
        x0, y0, x1, y1 = (v * r for v in (self.home.left(), self.home.top(), self.home.right(), self.home.bottom()))
        for _, wins in self.shell.groups:
            for h, _ in wins:
                if not so.user32.IsIconic(h):
                    a, b, c, d = so.window_rect(h)
                    if a < x1 and c > x0 and b < y1 and d > y0:
                        return True
        return False

    def tick(self):
        if self.shell.fullscreen:
            want = False
        elif CFG["dock_modo"] == "fijo" or self.shell.overview.isVisible() or self.dragging or self.shell.dock_popup_open() \
                or self.preview.isVisible():
            want = True
        else:
            pt = QCursor.pos()
            zone = self.home.adjusted(-MARGIN - 2, -8, 8, MARGIN + 2)
            scr = QApplication.primaryScreen().geometry()
            edge = pt.y() >= scr.bottom() if CFG["dock_posicion"] == "abajo" else \
                pt.x() <= scr.left() and pt.y() > bar_height()
            now = time.monotonic()
            if edge or (self.shown and zone.contains(pt)):
                self.last_inside = now
            want = now - self.last_inside < 0.4 or (CFG["dock_modo"] == "inteligente" and not self.covered())
        if want and not self.isVisible():
            self.show()
            self.raise_()
        if want != self.shown:
            self.shown = want
            self.anim.stop()
            self.anim.setStartValue(self.pos())
            self.anim.setEndValue(self.home.topLeft() if want else self.away())
            self.anim.start()
