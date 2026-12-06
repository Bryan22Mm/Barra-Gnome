"""Vista de Actividades: buscador, escritorios, ventanas en miniatura y cuadrícula de aplicaciones.

Autor: Bryan Magos
"""
from PySide6.QtCore import QEvent, QPointF, QRect, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFontMetrics, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import (QApplication, QHBoxLayout, QLineEdit, QListWidget, QListWidgetItem, QStackedWidget,
                               QWidget)

import sistema as so
from piezas import I_CLOSE, Panel, T, bar_height, button, clear_layout, icon_font, text_font


class Tile(QWidget):
    """Una ventana: el hueco de su miniatura y debajo el icono, el título y el botón de cerrar."""
    chosen = Signal()
    closed = Signal()
    CAPTION = 34

    def __init__(self, parent, hwnd, title, icon):
        super().__init__(parent)
        self.hwnd, self.title, self.icon = hwnd, title, icon
        self.hover = False
        self.minimized = bool(so.user32.IsIconic(hwnd))
        self.setMouseTracking(True)

    def enterEvent(self, _):
        self.hover = True
        self.update()

    def leaveEvent(self, _):
        self.hover = False
        self.update()

    def mouseReleaseEvent(self, e):
        close = self._close_rect().contains(e.position())
        if e.button() == Qt.MouseButton.MiddleButton or (e.button() == Qt.MouseButton.LeftButton and close):
            self.closed.emit()
        elif e.button() == Qt.MouseButton.LeftButton:
            self.chosen.emit()

    def _close_rect(self):
        return QRectF(self.width() - 34, self.height() - self.CAPTION + 4, 30, 28)

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        w, h = self.width(), self.height()
        frame = QRectF(1.5, 1.5, w - 3, h - self.CAPTION - 1)
        if self.hover:
            p.setPen(QPen(QColor(T.accent), 3))
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.drawRoundedRect(frame, 8, 8)
        if self.minimized:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(T.a(24))
            p.drawRoundedRect(frame.adjusted(4, 4, -4, -4), 8, 8)
            if self.icon:
                s = 56
                p.drawPixmap(QPointF((w - s) / 2, (frame.height() - s) / 2),
                             self.icon.pixmap(QSize(s, s), self.devicePixelRatioF()))
        f = text_font(10)
        room = w - 34 - 38
        text = QFontMetrics(f).elidedText(self.title, Qt.TextElideMode.ElideRight, room)
        y = h - self.CAPTION + 4
        if self.icon:
            p.drawPixmap(QPointF(6, y + 4), self.icon.pixmap(QSize(20, 20), self.devicePixelRatioF()))
        p.setPen(QColor(T.fg))
        p.setFont(f)
        p.drawText(QRectF(32, y, room + 4, 28), Qt.AlignmentFlag.AlignVCenter, text)
        if self.hover:
            p.setFont(icon_font(9))
            p.drawText(self._close_rect(), Qt.AlignmentFlag.AlignCenter, I_CLOSE)


class WindowsPage(QWidget):
    """Reparte las ventanas para que las miniaturas sean lo más grandes posible."""

    def __init__(self, overview):
        super().__init__()
        self.overview, self.tiles, self.thumbs = overview, [], []

    def clear(self):
        for t in self.thumbs:
            t.close()
        for t in self.tiles:
            t.hide()
            t.deleteLater()
        self.tiles, self.thumbs = [], []

    def fill(self):
        self.clear()
        shell = self.overview.shell
        wins = [(h, t, shell.dock.icon_for(k, ws)) for k, ws in shell.groups for h, t in ws]
        if not wins or not self.isVisible():
            self.update()
            return
        dpr, gap, cap = self.devicePixelRatioF(), 22, Tile.CAPTION
        sizes = []
        for h, _, _ in wins:
            x0, y0, x1, y1 = so.window_rect(h)
            small = so.user32.IsIconic(h) or x1 - x0 < 50 or y1 - y0 < 50
            sizes.append((320, 200) if small else ((x1 - x0) / dpr, (y1 - y0) / dpr))
        best = None
        for cols in range(1, len(wins) + 1):
            rows = -(-len(wins) // cols)
            cw, ch = (self.width() - gap * (cols + 1)) / cols, (self.height() - gap * (rows + 1)) / rows - cap
            if cw > 60 and ch > 40:
                score = sum(min(cw / w, ch / h, 0.8) for w, h in sizes)
                if not best or score > best[0]:
                    best = score, cols, rows, cw, ch
        if not best:
            return
        _, cols, rows, cw, ch = best
        origin = self.mapTo(self.window(), self.rect().topLeft())
        for i, ((hwnd, title, icon), (w, h)) in enumerate(zip(wins, sizes)):
            r, c = divmod(i, cols)
            in_row = min(cols, len(wins) - r * cols)
            left = (self.width() - in_row * cw - (in_row - 1) * gap) / 2
            k = min(cw / w, ch / h, 0.8)
            tw, th = max(150, w * k), h * k
            x = left + c * (cw + gap) + (cw - tw) / 2
            y = gap + r * (ch + cap + gap) + (ch - th) / 2
            tile = Tile(self, hwnd, title, icon)
            tile.setGeometry(QRect(round(x), round(y), round(tw), round(th + cap)))
            tile.chosen.connect(lambda h=hwnd: self.overview.pick(h))
            tile.closed.connect(lambda h=hwnd: so.close_window(h))
            tile.show()
            self.tiles.append(tile)
            if not tile.minimized:
                thumb = so.Thumbnail(int(self.window().winId()), hwnd)
                tx = x + (tw - w * k) / 2
                thumb.place(*(round(v * dpr) for v in (origin.x() + tx + 5, origin.y() + y + 5, w * k - 10, th - 9)))
                self.thumbs.append(thumb)
        self.update()

    def paintEvent(self, _):
        if not self.tiles:
            p = QPainter(self)
            p.setPen(T.a(170))
            p.setFont(text_font(13))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "No hay ventanas abiertas en este escritorio")


class Overview(Panel):
    rounded = False

    def __init__(self, shell):
        super().__init__()
        self.shell, self.items = shell, {}
        self.want_apps, self.last_state = False, None
        self.box.setContentsMargins(90, 20, 90, 24)
        self.box.setSpacing(14)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Escribe para buscar")
        self.search.setFixedWidth(420)
        self.search.textChanged.connect(self._filter)
        self.search.returnPressed.connect(self._launch_current)
        self.search.installEventFilter(self)
        self.box.addWidget(self.search, 0, Qt.AlignmentFlag.AlignHCenter)
        self.desks = QHBoxLayout()
        self.desks.setSpacing(6)
        self.box.addLayout(self.desks)

        self.stack = QStackedWidget()
        self.page = WindowsPage(self)
        self.list = QListWidget()
        self.list.setViewMode(QListWidget.ViewMode.IconMode)
        self.list.setResizeMode(QListWidget.ResizeMode.Adjust)
        self.list.setMovement(QListWidget.Movement.Static)
        self.list.setIconSize(QSize(64, 64))
        self.list.setGridSize(QSize(146, 136))
        self.list.setWordWrap(True)
        self.list.setUniformItemSizes(True)
        self.list.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.list.setVerticalScrollMode(QListWidget.ScrollMode.ScrollPerPixel)
        self.list.itemClicked.connect(self._launch)
        self.stack.addWidget(self.page)
        self.stack.addWidget(self.list)
        self.box.addWidget(self.stack, 1)
        self.timer = QTimer(self, interval=400)
        self.timer.timeout.connect(self._watch)

    # ---- abrir y cerrar
    def open(self, apps):
        self.want_apps = apps
        self.search.clear()
        self._filter("")
        self._draw_desks()
        scr = QApplication.primaryScreen().geometry()
        self.setGeometry(scr.adjusted(0, bar_height(), 0, 0))
        self.present()
        self.shell.dock.raise_()
        self.search.setFocus()
        self.last_state = None
        self._watch()
        self.timer.start()

    def hideEvent(self, e):
        self.timer.stop()
        self.page.clear()
        super().hideEvent(e)

    def mouseReleaseEvent(self, _):
        self.hide()  # clic en un hueco

    def pick(self, hwnd):
        self.hide()
        so.activate(hwnd)

    def _watch(self):
        """Redibuja las miniaturas si se abre o se cierra una ventana."""
        state = (self.stack.currentIndex(), [(k, [h for h, _ in w]) for k, w in self.shell.groups])
        if state != self.last_state:
            self.last_state = state
            self.page.fill() if state[0] == 0 else self.page.clear()

    # ---- escritorios
    def _draw_desks(self):
        clear_layout(self.desks)
        n, cur = so.desktops()
        self.desks.addStretch()
        for i in range(n):
            b = button(f"Escritorio {i + 1}", lambda i=i: self._desk(so.go_to_desktop, i), seg=True)
            b.setCheckable(True)
            b.setChecked(i == cur)
            self.desks.addWidget(b)
        self.desks.addWidget(button("+", lambda: self._desk(so.new_desktop), "Nuevo escritorio", seg=True))
        if n > 1:
            self.desks.addWidget(button("Cerrar actual", lambda: self._desk(so.close_desktop), seg=True))
        self.desks.addStretch()

    def _desk(self, fn, *args):
        self.hide()
        fn(*args)

    # ---- aplicaciones
    def set_apps(self, apps):
        self.list.clear()
        self.items = {}
        for name, app_id, _ in apps:
            it = QListWidgetItem(name)
            it.setData(Qt.ItemDataRole.UserRole, app_id)
            it.setToolTip(name)
            it.setTextAlignment(Qt.AlignmentFlag.AlignHCenter)
            it.setSizeHint(QSize(138, 130))
            self.list.addItem(it)
            self.items[app_id] = it

    def set_icon(self, app_id, img):
        if app_id in self.items:
            self.items[app_id].setIcon(QIcon(QPixmap.fromImage(img)))

    def _filter(self, text):
        text, first = text.strip().lower(), None
        for i in range(self.list.count()):
            it = self.list.item(i)
            it.setHidden(text not in it.text().lower())
            if first is None and not it.isHidden():
                first = it
        self.list.setCurrentItem(first if text else None)
        self.list.scrollToTop()
        self.stack.setCurrentIndex(1 if text or self.want_apps else 0)
        if self.isVisible():
            self._watch()

    def eventFilter(self, obj, e):
        """Las flechas mueven la selección sin salir del buscador."""
        if e.type() == QEvent.Type.KeyPress and self.stack.currentIndex() == 1:
            cols = max(1, self.list.viewport().width() // self.list.gridSize().width())
            step = {Qt.Key.Key_Down: cols, Qt.Key.Key_Up: -cols, Qt.Key.Key_Tab: 1, Qt.Key.Key_Backtab: -1}.get(e.key())
            if step:
                shown = [i for i in range(self.list.count()) if not self.list.item(i).isHidden()]
                if shown:
                    cur = self.list.currentRow()
                    pos = min(max(shown.index(cur) + step, 0), len(shown) - 1) if cur in shown else 0
                    self.list.setCurrentRow(shown[pos])
                return True
        return super().eventFilter(obj, e)

    def _launch_current(self):
        if self.list.currentItem():
            self._launch(self.list.currentItem())

    def _launch(self, item):
        self.hide()
        self.shell.launch(item.data(Qt.ItemDataRole.UserRole))
