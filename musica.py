"""Reproductor: el widget de la barra y su panel. Funciona con Spotify, navegadores y cualquier
aplicación que use los controles multimedia de Windows.

Autor: Bryan Magos
"""
import os

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import (QColor, QFont, QFontDatabase, QFontMetrics, QImage, QLinearGradient, QPainter, QPainterPath,
                           QPen, QRadialGradient)
from PySide6.QtWidgets import QHBoxLayout, QPushButton, QVBoxLayout, QWidget

import sistema as so
from piezas import (CFG, I_GEAR, I_MUSIC, I_MUTE, I_VOL, Panel, Pill, T, button, fmt_time, icon_font, label,
                    make_slider, rounded, text_font)

I_SHUFFLE, I_REPEAT, I_REPEAT_ONE, I_LIKE = "", "", "", ""
NEON_BG, NEON_PINK, NEON_PURPLE = "#0d0014", "#ff3fc8", "#b23cff"
_font_family = None


def neon():
    return CFG["musica_estilo"] == "neon"


def music_font(size, bold=False):
    """Audiowide en el estilo neón; la letra de Windows en los demás."""
    global _font_family
    if not neon():
        return text_font(size, bold)
    if _font_family is None:
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fuentes", "Audiowide.ttf")
        _font_family = (QFontDatabase.applicationFontFamilies(QFontDatabase.addApplicationFont(path)) or ["Segoe UI"])[0]
    return QFont([_font_family, "Segoe UI"], size)


def cover_color(img):
    """Color medio de la carátula, avivado para que se note como fondo."""
    c = img.scaled(1, 1, Qt.AspectRatioMode.IgnoreAspectRatio, Qt.TransformationMode.SmoothTransformation) \
        .pixelColor(0, 0)
    return QColor.fromHsv(max(0, c.hue()), min(255, round(c.saturation() * 1.5)), max(90, min(190, c.value() + 30)))


# ---------------------------------------------------------------- dibujos
def draw_skip(p, c, size, color, forward):
    """Anterior / siguiente: triángulo macizo con una barra."""
    s = size / 2 * (1 if forward else -1)
    path = QPainterPath(QPointF(c.x() - s, c.y() - size / 2))
    path.lineTo(c.x() + s * 0.55, c.y())
    path.lineTo(c.x() - s, c.y() + size / 2)
    path.closeSubpath()
    path.addRect(QRectF(min(c.x() + s * 0.6, c.x() + s), c.y() - size / 2, abs(s) * 0.4, size))
    path.setFillRule(Qt.FillRule.WindingFill)
    p.fillPath(path, color)


def draw_play(p, c, r, playing, hover=False):
    """Botón central. En neón es un atardecer con franjas; si no, un círculo del color de Windows."""
    p.setPen(Qt.PenStyle.NoPen)
    circle = QPainterPath()
    circle.addEllipse(c, r, r)
    if neon():
        glow = QRadialGradient(c, r * 1.45)
        edge, out = QColor(NEON_PINK), QColor(NEON_PINK)
        edge.setAlpha(230 if hover else 150)
        out.setAlpha(0)
        glow.setColorAt(0.62, edge)
        glow.setColorAt(1, out)
        p.setBrush(glow)
        p.drawEllipse(c, r * 1.45, r * 1.45)
        sun = QLinearGradient(c.x(), c.y() - r, c.x(), c.y() + r)
        sun.setColorAt(0, QColor("#ffd84a"))
        sun.setColorAt(0.5, QColor("#ff9a45"))
        sun.setColorAt(1, QColor("#ff3f86"))
        p.fillPath(circle, sun)
        p.save()
        p.setClipPath(circle, Qt.ClipOperation.IntersectClip)
        for i in range(5):
            p.fillRect(QRectF(c.x() - r, c.y() - r * 0.08 + i * r * 0.23, 2 * r, r * (0.05 + i * 0.016)), QColor("#3a0530"))
        p.restore()
        ink = QColor("#2a0424")
    else:
        fill = QColor(T.accent)
        p.fillPath(circle, fill.lighter(115) if hover else fill)
        ink = QColor(T.on_accent)
    if playing:
        for dx in (-0.36, 0.1):
            p.fillRect(QRectF(c.x() + dx * r, c.y() - r * 0.42, r * 0.26, r * 0.84), ink)
    else:
        tri = QPainterPath(QPointF(c.x() - r * 0.28, c.y() - r * 0.46))
        tri.lineTo(c.x() + r * 0.5, c.y())
        tri.lineTo(c.x() - r * 0.28, c.y() + r * 0.46)
        tri.closeSubpath()
        p.fillPath(tri, ink)


def draw_visualizer(p, rect, levels, ratio, color=None):
    """Barras de sonido sobre la línea de progreso: lo ya reproducido brilla, lo demás queda tenue."""
    live = levels is not None and CFG["musica_visualizador"]
    dim = QColor(255, 255, 255, 60) if neon() else T.a(60)
    bright = QLinearGradient(rect.left(), rect.top(), rect.left(), rect.bottom())
    bright.setColorAt(0, QColor(NEON_PINK if neon() else color or T.accent))
    bright.setColorAt(1, QColor(NEON_PURPLE if neon() else color or T.accent))
    cut = rect.left() + rect.width() * ratio
    p.setPen(Qt.PenStyle.NoPen)
    if not live:
        y = rect.bottom() - 2
        p.fillRect(QRectF(rect.left(), y, rect.width(), 2), dim)
        p.fillRect(QRectF(rect.left(), y, cut - rect.left(), 2), bright)
        return
    n = max(2, int(rect.width() // 3))
    for i in range(n):
        pos = i / (n - 1) * (len(levels) - 1)
        a = int(pos)
        v = levels[a] + (levels[min(a + 1, len(levels) - 1)] - levels[a]) * (pos - a)
        h = 1.5 + v * (rect.height() - 1.5)
        x = rect.left() + i * 3
        p.fillRect(QRectF(x, rect.bottom() - h, 2, h), bright if x <= cut else dim)


# ---------------------------------------------------------------- widget de la barra
class MediaPill(Pill):
    """level 2: todos los botones; 1: solo anterior/pausa/siguiente; 0: solo la carátula."""
    command = Signal(str)  # toggle, next, previous, shuffle, repeat, like, mute
    COVER, SMALL, PLAY = 28, 24, 36
    H = 36  # alto de diseño: todo se dibuja a esta medida y se escala al alto real

    def __init__(self, parent):
        super().__init__(parent)
        self.info = self.cover = self.color = self._thumb = self.levels = None
        self.level, self.muted, self.mouse_x = 2, False, -1
        self.setMouseTracking(True)

    def set_info(self, info):
        self.info = info
        thumb = info["thumb"] if info else b""
        if thumb != self._thumb:
            self._thumb = thumb
            img = QImage.fromData(thumb) if thumb else QImage()
            ok = not img.isNull()
            self.cover = rounded(img, self.COVER, 4, self.devicePixelRatioF() * 1.6) if ok else None
            self.color = cover_color(img) if ok else None
        self.setToolTip(f"{info['title']}\n{info['artist']}" if info else "")
        self.update()

    def set_levels(self, levels):
        self.levels = levels
        if self.isVisible() and self.level:
            n = int(9 * self._k())
            self.update(0, self.height() - n, self.width(), n)

    def _k(self):
        return max(0.5, self.height() / self.H)

    def wanted(self):
        return bool(self.info and (self.info["playing"] or not CFG["musica_ocultar_pausa"]))

    # ---- medidas
    def _buttons(self, level=None):
        level = self.level if level is None else level
        if not level or not CFG["musica_botones"] or not self.info:
            return []
        if level == 1 or not CFG["musica_extras"]:
            return ["previous", "toggle", "next"]
        like = ["like"] if "spotify" in self.info["app"].lower() else []
        return like + ["shuffle", "previous", "toggle", "next", "repeat", "mute"]

    def _text_x(self):
        return self.COVER + 16 if CFG["musica_caratula"] else 10

    def width_for(self, level):
        return round(self._k() * self._width_for(level))

    def _width_for(self, level):
        if not level:
            return self.COVER + 12
        return self._text_x() + CFG["musica_ancho"] + 8 + 6 + sum(
            self.PLAY if b == "toggle" else self.SMALL for b in self._buttons(level))

    def _button_rects(self):
        names = self._buttons()
        x = self.width() / self._k() - 6 - sum(self.PLAY if b == "toggle" else self.SMALL for b in names)
        out = []
        for b in names:
            w = self.PLAY if b == "toggle" else self.SMALL
            out.append((b, QRectF(x, 0, w, self.H - 7)))
            x += w
        return out

    def _button_at(self, x):
        return next((b for b, r in self._button_rects() if r.left() <= x < r.right()), None)

    # ---- mouse
    def mouseMoveEvent(self, e):
        before, self.mouse_x = self._button_at(self.mouse_x), e.position().x() / self._k()
        if self._button_at(self.mouse_x) != before:
            self.update()

    def leaveEvent(self, e):
        self.mouse_x = -1
        super().leaveEvent(e)

    def mouseReleaseEvent(self, e):
        b = self._button_at(e.position().x() / self._k())
        if e.button() == Qt.MouseButton.MiddleButton:
            self.command.emit("toggle")
        elif e.button() == Qt.MouseButton.LeftButton and b:
            self.command.emit(b)
        else:
            super().mouseReleaseEvent(e)

    # ---- dibujo
    def paintEvent(self, e):
        self.only_wave = self.level and e.rect().top() >= self.height() - int(9 * self._k())  # 25 veces por segundo
        super().paintEvent(e)

    def draw(self, p):
        if not self.info:
            return
        k = self._k()
        p.scale(k, k)
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        w, h, i = self.width() / k, self.H, self.info
        tint = QColor(NEON_BG) if neon() else QColor(self.color) if CFG["musica_estilo"] == "caratula" and self.color else None
        if tint:
            tint.setAlpha(225 if neon() else 150)
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(tint)
            p.drawRoundedRect(QRectF(0, 0, w, h), 8, 8)
        fg = QColor("white") if tint else QColor(T.fg)
        if not self.only_wave:
            self._draw_content(p, i, fg, h)
        if self.level and CFG["musica_progreso"]:
            draw_visualizer(p, QRectF(7, h - 8, w - 14, 6.5), self.levels if i["playing"] else None,
                            i["pos"] / i["total"] if i["total"] else 0, fg if tint else None)

    def _draw_content(self, p, i, fg, h):
        if CFG["musica_caratula"] or not self.level:
            r = QRectF(6, 2 if self.level else (h - self.COVER) / 2, self.COVER, self.COVER)
            if self.cover:
                p.drawPixmap(r.topLeft(), self.cover)
            else:
                p.setPen(fg)
                p.setFont(icon_font(11))
                p.drawText(r, Qt.AlignmentFlag.AlignCenter, I_MUSIC)
            if neon():  # marco luminoso
                p.setBrush(Qt.BrushStyle.NoBrush)
                for width, alpha in ((4.5, 50), (3, 90), (1.4, 255)):
                    c = QColor(NEON_PINK)
                    c.setAlpha(alpha)
                    p.setPen(QPen(c, width))
                    p.drawRoundedRect(r, 4, 4)
        if not self.level:
            return
        x, room = self._text_x(), CFG["musica_ancho"]
        two = bool(CFG["musica_artista"] and i["artist"])
        title, artist = music_font(9, True), music_font(7)
        p.setPen(fg)
        p.setFont(title)
        p.drawText(QRectF(x, 1 if two else 0, room + 2, 16 if two else h - 7), Qt.AlignmentFlag.AlignVCenter,
                   QFontMetrics(title).elidedText(i["title"], Qt.TextElideMode.ElideRight, room))
        if two:
            soft = QColor(fg)
            soft.setAlpha(205)
            p.setPen(soft)
            p.setFont(artist)
            p.drawText(QRectF(x, 15, room + 2, 13), Qt.AlignmentFlag.AlignVCenter,
                       QFontMetrics(artist).elidedText(i["artist"], Qt.TextElideMode.ElideRight, room))
        over = self._button_at(self.mouse_x)
        for name, r in self._button_rects():
            c = r.center()
            color = QColor(fg)
            color.setAlpha(255 if name == over else 235 if name in ("previous", "next") else 165)
            if name == "toggle":
                draw_play(p, c, 12.5, i["playing"], name == over)
            elif name in ("previous", "next"):
                draw_skip(p, c, 11, color, name == "next")
            else:
                on = {"shuffle": i["shuffle"], "repeat": i["repeat"], "mute": self.muted}.get(name)
                glyph = {"like": I_LIKE, "shuffle": I_SHUFFLE, "mute": I_MUTE if self.muted else I_VOL,
                         "repeat": I_REPEAT_ONE if i["repeat"] == 1 else I_REPEAT}[name]
                p.setPen(QColor(NEON_PINK if neon() else T.accent) if on else color)
                p.setFont(icon_font(10))
                p.drawText(r, Qt.AlignmentFlag.AlignCenter, glyph)


# ---------------------------------------------------------------- panel
class PlayButton(QPushButton):
    def __init__(self, slot):
        super().__init__()
        self.playing = False
        self.setFixedSize(58, 58)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setToolTip("Reproducir o pausar")
        self.clicked.connect(lambda: slot())

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        draw_play(p, QPointF(29, 29), 20, self.playing, self.underMouse())


class Wave(QWidget):
    def __init__(self):
        super().__init__()
        self.setFixedHeight(34)
        self.levels, self.ratio = None, 0

    def paintEvent(self, _):
        draw_visualizer(QPainter(self), QRectF(self.rect()), self.levels, self.ratio)


class MediaPanel(Panel):
    """Carátula grande, barra para saltar dentro de la canción, aleatorio, repetir y volumen."""

    def __init__(self, media, shell):
        super().__init__(390)
        self.media, self.shell, self.info = media, shell, None
        self._thumb = self.color = None
        self.audio = []
        top = QHBoxLayout()
        self.source = button("", self._open_app, "Abrir la aplicación")
        top.addWidget(self.source)
        top.addStretch()
        top.addWidget(button(I_GEAR, lambda: shell.open_music_options(), "Opciones de música", glyph=True))
        self.box.addLayout(top)
        row = QHBoxLayout()
        row.setSpacing(14)
        self.cover = label()
        self.cover.setFixedSize(120, 120)
        self.cover.setAlignment(Qt.AlignmentFlag.AlignCenter)
        row.addWidget(self.cover)
        col = QVBoxLayout()
        col.setSpacing(3)
        self.title, self.artist, self.album = label(head=True), label(), label(dim=True)
        self.title.setWordWrap(True)
        self.title.setMaximumHeight(64)
        col.addStretch()
        for w in (self.title, self.artist, self.album):
            col.addWidget(w)
        col.addStretch()
        row.addLayout(col, 1)
        self.box.addLayout(row)
        self.wave = Wave()
        self.box.addWidget(self.wave)
        self.seek = make_slider(0, 0, 1000)
        self.seek.sliderReleased.connect(self._seek)
        self.box.addWidget(self.seek)
        times = QHBoxLayout()
        self.pos, self.total = label(dim=True), label(dim=True)
        times.addWidget(self.pos)
        times.addStretch()
        times.addWidget(self.total)
        self.box.addLayout(times)
        ctl = QHBoxLayout()
        ctl.setSpacing(8)
        self.like = button(I_LIKE, lambda: shell.media_command("like"), "Guardar en Canciones que te gustan", glyph=True)
        self.shuffle = self._toggle(I_SHUFFLE, "shuffle", "Aleatorio")
        self.play = PlayButton(lambda: media.command("toggle"))
        self.repeat = self._toggle(I_REPEAT, "repeat", "Repetir")
        ctl.addStretch()
        for w in (self.like, self.shuffle, button("", lambda: media.command("previous"), "Anterior", glyph=True),
                  self.play, button("", lambda: media.command("next"), "Siguiente", glyph=True), self.repeat):
            ctl.addWidget(w)
        ctl.addStretch()
        self.box.addLayout(ctl)
        self.vol_row = QWidget()
        vr = QHBoxLayout(self.vol_row)
        vr.setContentsMargins(0, 0, 0, 0)
        vr.setSpacing(12)
        self.vol = make_slider(100)
        self.vol.setToolTip("Volumen de esta aplicación")
        self.vol.valueChanged.connect(lambda v: [a.SetMasterVolume(v / 100, None) for a in self.audio])
        vr.addWidget(label(I_VOL, glyph=True))
        vr.addWidget(self.vol, 1)
        self.box.addWidget(self.vol_row)

    def _toggle(self, glyph, command, tip):
        b = button(glyph, lambda: self.media.command(command), tip, glyph=True)
        b.setCheckable(True)
        return b

    def paintEvent(self, e):
        super().paintEvent(e)
        base = QColor("#4a0a66") if neon() else self.color if CFG["musica_estilo"] == "caratula" else None
        if base:
            g, a, b = QLinearGradient(0, 0, 0, self.height()), QColor(base), QColor(base)
            a.setAlpha(150)
            b.setAlpha(30)
            g.setColorAt(0, a)
            g.setColorAt(1, b)
            QPainter(self).fillRect(self.rect(), g)

    def set_levels(self, levels):
        if self.isVisible():
            self.wave.levels = levels
            self.wave.update()

    def _open_app(self):
        self.hide()
        key, wins = self.shell.media_app()
        if wins:
            so.activate(wins[0][0])
        elif key:
            self.shell.launch(key)

    def _seek(self):
        if self.info and self.info["total"]:
            self.media.command("seek", self.seek.value() / 1000 * self.info["total"])

    def refresh(self):
        key, wins = self.shell.media_app()
        self.source.setText(self.shell.app_name(key, wins) if key else "")
        self.title.setFont(music_font(11, True))
        self.wave.setVisible(CFG["musica_visualizador"])
        self.like.setVisible(bool(key and "spotify" in key.lower()))
        self.audio = self.shell.media_audio()
        self.vol_row.setVisible(bool(self.audio))
        if self.audio:
            self.vol.blockSignals(True)
            self.vol.setValue(round(self.audio[0].GetMasterVolume() * 100))
            self.vol.blockSignals(False)

    def set_info(self, i):
        self.info = i
        if not i:
            self.hide()
            return
        self.title.setText(i["title"])
        for w, key in ((self.artist, "artist"), (self.album, "album")):
            w.setText(QFontMetrics(w.font()).elidedText(i[key], Qt.TextElideMode.ElideRight, 215))
        if i["thumb"] != self._thumb:
            self._thumb = i["thumb"]
            img = QImage.fromData(i["thumb"]) if i["thumb"] else QImage()
            self.color = None if img.isNull() else cover_color(img)
            if img.isNull():
                self.cover.clear()
            else:
                self.cover.setPixmap(rounded(img, 120, 10, self.devicePixelRatioF()))
            self.update()
        self.play.playing = i["playing"]
        self.play.update()
        self.wave.ratio = i["pos"] / i["total"] if i["total"] else 0
        self.seek.setEnabled(i["can_seek"])
        if not self.seek.isSliderDown():
            self.seek.setValue(round(self.wave.ratio * 1000))
        self.pos.setText(fmt_time(i["pos"]) if i["total"] else "")
        self.total.setText(fmt_time(i["total"]) if i["total"] else "")
        self.shuffle.setEnabled(i["shuffle"] is not None)
        self.shuffle.setChecked(bool(i["shuffle"]))
        self.repeat.setEnabled(i["repeat"] is not None)
        self.repeat.setChecked(bool(i["repeat"]))
        self.repeat.setText(I_REPEAT_ONE if i["repeat"] == 1 else I_REPEAT)
