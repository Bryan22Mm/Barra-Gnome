"""
Búsqueda de archivos al estilo Everything.

Si Everything (voidtools) está abierto, se le pregunta directamente por su protocolo IPC oficial
(el mismo que usa su SDK): los resultados salen al instante de su índice, con su sintaxis completa
(comodines, ext:, size:, dm:, regex:, |, !, etc.). Si no está, se usa Windows Search.

Autor: Bryan Magos
"""
import ctypes
import math
import os
import struct
import subprocess
import threading
import winreg
from datetime import datetime, timezone

from PySide6.QtCore import QAbstractTableModel, QEvent, QFileInfo, QMimeData, QModelIndex, QRectF, QSize, Qt, QTimer, QUrl, Signal
from PySide6.QtGui import QAction, QColor, QFontMetrics, QGuiApplication
from PySide6.QtWidgets import QAbstractItemView, QApplication, QFileIconProvider, QHBoxLayout, QHeaderView, QLineEdit, QMenu, QTreeView

from bandeja import COPYDATA, WM_COPYDATA, WM_USER, WNDCLASS, WNDPROC, _LoopThread
from piezas import CFG, Panel, Pill, T, button, icon_font, label, save_config, text_font
from sistema import kernel32, user32

# ---------------------------------------------------------------- protocolo de Everything (everything_ipc.h)
EV_WINDOW = "EVERYTHING_TASKBAR_NOTIFICATION"
EV_QUERY2W = 18
REQ_NAME, REQ_PATH, REQ_SIZE, REQ_MODIFIED = 0x1, 0x2, 0x10, 0x40
ITEM_FOLDER, ITEM_DRIVE = 0x1, 0x2
# opciones de búsqueda (search_flags)
MATCH_CASE, MATCH_WORD, MATCH_PATH, MATCH_REGEX = 0x1, 0x2, 0x4, 0x8
# orden por columna: (ascendente, descendente)
SORTS = ((1, 2), (3, 4), (5, 6), (13, 14))
PAGE = 150
WM_QUERY = WM_USER + 1

# Los mismos filtros que trae Everything (sus macros audio:, zip:... no funcionan por IPC)
FILTERS = (
    ("todo", "Todo", ""),
    ("audio", "Audio", "aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;fla;flac;it;m1a;m2a;m3u;m4a;m4b;mid;midi;mka;"
                       "mod;mp2;mp3;mpa;ogg;opus;ra;rmi;spc;snd;umx;voc;wav;wma;xm"),
    ("zip", "Comprimidos", "7z;ace;arj;bz2;cab;gz;gzip;jar;r00;r01;r02;rar;tar;tgz;txz;xz;z;zip;zst"),
    ("doc", "Documentos", "c;chm;cpp;cs;csv;cxx;doc;docm;docx;dot;dotm;dotx;h;hpp;htm;html;hxx;ini;java;js;json;"
                          "lua;md;mht;mhtml;odp;ods;odt;pdf;php;potm;potx;ppam;pps;ppsm;ppsx;ppt;pptm;pptx;py;"
                          "rtf;sldm;sldx;thmx;txt;vsd;wpd;wps;wri;xlam;xls;xlsb;xlsm;xlsx;xltm;xltx;xml"),
    ("exe", "Ejecutables", "bat;cmd;exe;msi;msp;scr"),
    ("carpeta", "Carpetas", None),
    ("imagen", "Imágenes", "ani;avif;bmp;gif;heic;ico;jfif;jpe;jpeg;jpg;pcx;png;psd;svg;tga;tif;tiff;webp;wmf"),
    ("video", "Video", "3g2;3gp;3gp2;3gpp;amv;asf;avi;bik;divx;f4v;flv;ifo;m1v;m2p;m2t;m2ts;m2v;m4v;mkv;mov;"
                       "mp2v;mp4;mp4v;mpe;mpeg;mpg;mts;ogm;ogv;qt;rm;rmvb;swf;ts;vob;webm;wmv"),
)
FILTER_EXT = {key: ext for key, _, ext in FILTERS}


def _filetime(ft):
    if ft <= 0 or ft >= 0x7FFFFFFFFFFFFFFF:
        return None
    try:
        return datetime.fromtimestamp((ft - 116444736000000000) / 1e7)
    except (OSError, OverflowError, ValueError):
        return None


def parse_list2(data):
    """Respuesta EVERYTHING_IPC_LIST2 -> (total, desplazamiento, [(nombre, ruta, tamaño, fecha, carpeta)])."""
    total, count, offset, flags, _ = struct.unpack_from("<5I", data)
    rows = []
    for i in range(count):
        item_flags, pos = struct.unpack_from("<2I", data, 20 + 8 * i)
        values = {}
        for flag in (REQ_NAME, REQ_PATH):
            if flags & flag:
                n, = struct.unpack_from("<I", data, pos)
                values[flag] = data[pos + 4:pos + 4 + 2 * n].decode("utf-16-le", "replace")
                pos += 4 + 2 * (n + 1)
        size = mtime = None
        if flags & REQ_SIZE:
            size, = struct.unpack_from("<q", data, pos)
            pos += 8
        if flags & REQ_MODIFIED:
            mtime = _filetime(struct.unpack_from("<q", data, pos)[0])
            pos += 8
        folder = bool(item_flags & (ITEM_FOLDER | ITEM_DRIVE))
        rows.append((values.get(REQ_NAME, ""), values.get(REQ_PATH, ""),
                     None if folder or size is None or size < 0 else size, mtime, folder))
    return total, offset, rows


def everything_running():
    return bool(user32.FindWindowW(EV_WINDOW, None))


def everything_exe():
    """Ruta de Everything.exe si está instalado (para abrirlo si está cerrado)."""
    for root, key in ((winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Everything.exe"),
                      (winreg.HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Everything.exe")):
        try:
            with winreg.OpenKey(root, key) as k:
                path = winreg.QueryValue(k, None).strip('"')
                if os.path.isfile(path):
                    return path
        except OSError:
            pass
    for base in (os.environ.get("ProgramFiles", ""), os.environ.get("ProgramFiles(x86)", ""),
                 os.path.join(os.environ.get("LOCALAPPDATA", ""), "Programs")):
        path = os.path.join(base, "Everything", "Everything.exe")
        if base and os.path.isfile(path):
            return path
    return None


class Searcher(_LoopThread):
    """Envía consultas a Everything desde un hilo con su propia ventana para recibir las respuestas."""
    results = Signal(int, int, int, list)  # consulta, total, desplazamiento, filas
    failed = Signal(int)

    _class_proc = None
    CLASS = "BarraSuperiorBusqueda"

    def __init__(self):
        super().__init__()
        self._hwnd, self._pending, self._lock = None, [], threading.Lock()

    # -- desde la interfaz
    def query(self, req, text, flags, sort, offset, count=PAGE):
        if not everything_running():
            self._windows_search(req, text, sort)
            return
        self.start()
        with self._lock:
            self._pending.append((req, text, flags, sort, offset, count))
        user32.PostMessageW(self._hwnd, WM_QUERY, 0, 0)

    # -- hilo de mensajes
    def _setup(self):
        inst = kernel32.GetModuleHandleW(None)
        if Searcher._class_proc is None:
            Searcher._class_proc = WNDPROC(self._proc)
            wc = WNDCLASS(proc=Searcher._class_proc, inst=inst, name=self.CLASS)
            user32.RegisterClassW(ctypes.byref(wc))
        self._hwnd = user32.CreateWindowExW(0, self.CLASS, "", 0, 0, 0, 0, 0, None, None, inst, None)
        user32.ChangeWindowMessageFilterEx(self._hwnd, WM_COPYDATA, 1, None)

    def _teardown(self):
        user32.DestroyWindow(self._hwnd)
        self._hwnd = None

    def _proc(self, hwnd, msg, wp, lp):
        if msg == WM_QUERY:
            with self._lock:
                pending, self._pending = self._pending, []
            for job in pending:
                self._send(*job)
            return 0
        if msg == WM_COPYDATA:
            cd = ctypes.cast(lp, ctypes.POINTER(COPYDATA)).contents
            data = ctypes.string_at(cd.ptr, cd.size)
            try:
                total, offset, rows = parse_list2(data)
            except struct.error:
                self.failed.emit(int(cd.kind))
            else:
                self.results.emit(int(cd.kind), total, offset, rows)
            return 1
        return user32.DefWindowProcW(hwnd, msg, wp, lp)

    def _send(self, req, text, flags, sort, offset, count):
        ev = user32.FindWindowW(EV_WINDOW, None)
        body = struct.pack("<7I", self._hwnd, req, flags, offset, count,
                           REQ_NAME | REQ_PATH | REQ_SIZE | REQ_MODIFIED, sort) + (text + "\0").encode("utf-16-le")
        buf = ctypes.create_string_buffer(body, len(body))
        cd = COPYDATA(EV_QUERY2W, len(body), ctypes.cast(buf, ctypes.c_void_p))
        res = ctypes.c_size_t()
        ok = ev and user32.SendMessageTimeoutW(ev, WM_COPYDATA, self._hwnd, ctypes.addressof(cd), 2, 3000,
                                                ctypes.byref(res))
        if not ok or not res.value:
            self.failed.emit(req)

    # -- plan B: Windows Search (solo carpetas indexadas, sin sintaxis de Everything)
    def _windows_search(self, req, text, sort):
        threading.Thread(target=self._ws_run, args=(req, text, sort), daemon=True).start()

    def _ws_run(self, req, text, sort):
        rows = []
        try:
            import comtypes
            import comtypes.client
            comtypes.CoInitialize()
            words, cond = [], ["SCOPE='file:'"]
            for w in text.split():
                low = w.lower()
                if low == "folder:":
                    cond.append("System.Kind = 'folder'")
                elif low.startswith("ext:"):
                    exts = " OR ".join("System.FileExtension = '.%s'" % e.replace("'", "") for e in w[4:].split(";") if e)
                    if exts:
                        cond.append(f"({exts})")
                else:
                    words.append(w.replace("'", "''").replace("%", "[%]").replace("*", "%").replace("?", "_"))
            cond += [f"System.FileName LIKE '%{w}%'" for w in words]
            column = ("System.FileName", "System.ItemFolderPathDisplay", "System.Size", "System.DateModified")
            col = next(i for i, pair in enumerate(SORTS) if sort in pair)
            order = column[col] + (" DESC" if sort == SORTS[col][1] else "")
            sql = (f"SELECT TOP 500 System.FileName, System.ItemUrl, System.Size, System.DateModified, System.Kind "
                   f"FROM SystemIndex WHERE {' AND '.join(cond)} ORDER BY {order}")
            conn = comtypes.client.CreateObject("ADODB.Connection", dynamic=True)
            conn.Open("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")
            rs = comtypes.client.CreateObject("ADODB.Recordset", dynamic=True)
            rs.Open(sql, conn)
            while not rs.EOF:
                name, url, size, mtime, kind = (rs.Fields.Item(i).Value for i in range(5))
                full = (url or "")[5:].replace("/", "\\") if (url or "").lower().startswith("file:") else ""
                folder = bool(kind and "folder" in kind)
                if isinstance(mtime, datetime):  # Windows Search la da en UTC
                    mtime = mtime.replace(tzinfo=timezone.utc).astimezone().replace(tzinfo=None)
                size = None if folder or size is None else int(size)
                rows.append((name or "", os.path.dirname(full), size, mtime, folder))
                rs.MoveNext()
            rs.Close()
            conn.Close()
        except Exception:
            self.failed.emit(req)
            return
        self.results.emit(req, len(rows), 0, rows)


# ---------------------------------------------------------------- modelo de resultados
class Results(QAbstractTableModel):
    HEADERS = ("Nombre", "Ruta", "Tamaño", "Fecha de modificación")
    more = Signal(int)          # pide la siguiente página desde este desplazamiento
    sort_changed = Signal(int)  # tipo de orden de Everything

    def __init__(self):
        super().__init__()
        self.rows, self.total, self.waiting = [], 0, False
        self.icons = QFileIconProvider()
        self.cache = {}

    def reset(self, total, rows):
        self.beginResetModel()
        self.rows, self.total, self.waiting = list(rows), total, False
        self.endResetModel()

    def append(self, offset, rows):
        self.waiting = False
        if offset != len(self.rows) or not rows:
            return
        self.beginInsertRows(QModelIndex(), len(self.rows), len(self.rows) + len(rows) - 1)
        self.rows += rows
        self.endInsertRows()

    def full_path(self, row):
        name, path = self.rows[row][:2]
        return os.path.join(path, name) if path else name + ("\\" if name.endswith(":") else "")

    # -- Qt
    def rowCount(self, parent=QModelIndex()):
        return 0 if parent.isValid() else len(self.rows)

    def columnCount(self, parent=QModelIndex()):
        return 0 if parent.isValid() else 4

    def headerData(self, section, orientation, role=Qt.ItemDataRole.DisplayRole):
        if orientation == Qt.Orientation.Horizontal and role == Qt.ItemDataRole.DisplayRole:
            return self.HEADERS[section]
        if role == Qt.ItemDataRole.TextAlignmentRole and section == 2:
            return int(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        return None

    def data(self, index, role=Qt.ItemDataRole.DisplayRole):
        name, path, size, mtime, folder = self.rows[index.row()]
        col = index.column()
        if role == Qt.ItemDataRole.DisplayRole:
            if col == 0:
                return name
            if col == 1:
                return path
            if col == 2:
                return "" if size is None else f"{math.ceil(size / 1024):,} KB".replace(",", ".")
            return mtime.strftime("%d/%m/%Y %H:%M") if mtime else ""
        if role == Qt.ItemDataRole.DecorationRole and col == 0:
            return self._icon(index.row())
        if role == Qt.ItemDataRole.ToolTipRole and col in (0, 1):
            return self.full_path(index.row())
        if role == Qt.ItemDataRole.TextAlignmentRole and col == 2:
            return int(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        if role == Qt.ItemDataRole.ForegroundRole and col > 0:
            return T.a(170)
        return None

    def _icon(self, row):
        name, _, _, _, folder = self.rows[row]
        if folder:
            key = "<carpeta>"
        else:
            ext = os.path.splitext(name)[1].lower()
            # estos tipos tienen un icono propio por archivo
            key = self.full_path(row) if ext in (".exe", ".lnk", ".ico", ".url", ".cur", ".ani", ".msc", "") else ext
        if key not in self.cache:
            if len(self.cache) > 800:
                self.cache.clear()
            if folder:
                self.cache[key] = self.icons.icon(QFileIconProvider.IconType.Folder)
            else:
                self.cache[key] = self.icons.icon(QFileInfo(self.full_path(row)))
        return self.cache[key]

    def canFetchMore(self, parent=QModelIndex()):
        return not parent.isValid() and len(self.rows) < self.total and not self.waiting

    def fetchMore(self, parent=QModelIndex()):
        if self.canFetchMore(parent):
            self.waiting = True
            self.more.emit(len(self.rows))

    def sort(self, column, order=Qt.SortOrder.AscendingOrder):
        self.sort_changed.emit(SORTS[column][0 if order == Qt.SortOrder.AscendingOrder else 1])

    def flags(self, index):
        return super().flags(index) | Qt.ItemFlag.ItemIsDragEnabled

    def mimeTypes(self):
        return ["text/uri-list"]

    def mimeData(self, indexes):
        rows = sorted({i.row() for i in indexes})
        data = QMimeData()
        data.setUrls([QUrl.fromLocalFile(self.full_path(r)) for r in rows])
        return data


# ---------------------------------------------------------------- en la barra
class SearchPill(Pill):
    """Campo de búsqueda en la barra; al hacer clic se abre el panel de resultados."""
    compact = False

    def __init__(self, parent):
        super().__init__(parent)
        self.text = ""
        self.setToolTip("Buscar archivos y carpetas")

    def set_text(self, text):
        if text != self.text:
            self.text = text
            self.update()

    def wanted_width(self):
        return 40 if self.icon_only() else 220

    def icon_only(self):
        return self.compact or CFG["buscar_estilo"] == "icono"

    def draw(self, p):
        w, h = self.width(), self.height()
        if self.icon_only():
            p.setFont(icon_font(12))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "")
            return
        box = QRectF(2, h / 2 - 13, w - 4, 26)
        p.setPen(T.a(40))
        p.setBrush(T.a(30 if self.hover else 18))
        p.drawRoundedRect(box, 13, 13)
        p.setPen(QColor(T.fg))
        p.setFont(icon_font(10))
        p.drawText(QRectF(12, 0, 18, h), Qt.AlignmentFlag.AlignVCenter, "")
        f = text_font(9)
        p.setFont(f)
        text = self.text or "Buscar archivos"
        p.setPen(QColor(T.fg) if self.text else T.a(150))
        p.drawText(QRectF(36, 0, w - 48, h), Qt.AlignmentFlag.AlignVCenter,
                   QFontMetrics(f).elidedText(text, Qt.TextElideMode.ElideRight, int(w - 48)))


class SearchPanel(Panel):
    """Resultados al instante mientras se escribe, como la ventana de Everything."""
    OPTIONS = ((MATCH_CASE, "Aa", "Distinguir mayúsculas"), (MATCH_WORD, "Palabra", "Palabras completas"),
               (MATCH_PATH, "Ruta", "Buscar también en la ruta"), (MATCH_REGEX, ".*", "Expresiones regulares"))

    def __init__(self, shell, pill):
        super().__init__(860)
        self.shell, self.pill = shell, pill
        self.req, self.sort_type = 0, SORTS[0][0]
        self.searcher = Searcher()
        self.searcher.results.connect(self._results)
        self.searcher.failed.connect(self._failed)

        self.edit = QLineEdit()
        self.edit.setPlaceholderText("Buscar en todo el equipo  ·  admite la sintaxis de Everything: *.pdf  ext:mp3  size:>10mb  dm:hoy")
        self.edit.textChanged.connect(self._typed)
        self.edit.installEventFilter(self)
        self.box.addWidget(self.edit)

        row = QHBoxLayout()
        row.setSpacing(4)
        self.filter_buttons = {}
        for key, name, _ in FILTERS:
            b = button(name, lambda k=key: self._set_filter(k), seg=True)
            b.setCheckable(True)
            self.filter_buttons[key] = b
            row.addWidget(b)
        row.addStretch()
        self.option_buttons = {}
        for flag, name, tip in self.OPTIONS:
            b = button(name, lambda f=flag: self._toggle_option(f), tip, seg=True)
            b.setCheckable(True)
            self.option_buttons[flag] = b
            row.addWidget(b)
        self.box.addLayout(row)

        self.model = Results()
        self.model.more.connect(self._more)
        self.model.sort_changed.connect(self._sort)
        self.view = QTreeView()
        self.view.setModel(self.model)
        self.view.setRootIsDecorated(False)
        self.view.setUniformRowHeights(True)
        self.view.setSortingEnabled(True)
        self.view.header().setSortIndicator(0, Qt.SortOrder.AscendingOrder)
        self.view.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        self.view.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.view.setDragEnabled(True)
        self.view.setDragDropMode(QAbstractItemView.DragDropMode.DragOnly)
        self.view.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.view.setMinimumHeight(420)
        self.view.setIconSize(QSize(18, 18))
        head = self.view.header()
        head.setStretchLastSection(False)
        head.setSectionResizeMode(0, QHeaderView.ResizeMode.Interactive)
        head.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        head.resizeSection(0, 270)
        head.resizeSection(2, 90)
        head.resizeSection(3, 140)
        self.view.activated.connect(lambda i: self.open_row(i.row()))
        self.view.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.view.customContextMenuRequested.connect(self._menu)
        self.view.installEventFilter(self)
        self.box.addWidget(self.view, 1)

        foot = QHBoxLayout()
        self.status = label(dim=True)
        self.engine = label(dim=True)
        self.start_button = button("Abrir Everything", self._start_everything)
        self.start_button.hide()
        foot.addWidget(self.status)
        foot.addStretch()
        foot.addWidget(self.engine)
        foot.addWidget(self.start_button)
        self.box.addLayout(foot)

        self.debounce = QTimer(self, singleShot=True, interval=60)
        self.debounce.timeout.connect(self.search)

    # -- búsqueda
    def query_text(self):
        text = self.edit.text().strip()
        key = CFG["buscar_filtro"]
        ext = FILTER_EXT.get(key, "")
        prefix = "folder: " if key == "carpeta" else f"ext:{ext} " if ext else ""
        return prefix + text

    def search(self):
        self.req = (self.req + 1) & 0x7FFFFFFF
        self.pill.set_text(self.edit.text().strip())
        self.searcher.query(self.req, self.query_text(), CFG["buscar_opciones"], self.sort_type, 0)

    def _more(self, offset):
        self.searcher.query(self.req, self.query_text(), CFG["buscar_opciones"], self.sort_type, offset)

    def _typed(self, _):
        self.debounce.start()

    def _results(self, req, total, offset, rows):
        if req != self.req:
            return  # respuesta de una consulta anterior
        if offset == 0:
            self.model.reset(total, rows)
            if rows:
                self.view.setCurrentIndex(self.model.index(0, 0))
                self.view.scrollToTop()
        else:
            self.model.append(offset, rows)
        self._update_footer(total)

    def _failed(self, req):
        if req == self.req:
            self.model.reset(0, [])
            self._update_footer(None)

    def _update_footer(self, total):
        ev = everything_running()
        if total is None:
            self.status.setText("No se pudo buscar")
        else:
            self.status.setText(f"{total:,} objeto{'s' if total != 1 else ''}".replace(",", "."))
        self.engine.setText("Everything" if ev else "Windows Search (solo carpetas indexadas)")
        self.start_button.setVisible(not ev and bool(everything_exe()))

    def _set_filter(self, key):
        CFG["buscar_filtro"] = key
        save_config()
        self._sync_buttons()
        self.search()

    def _toggle_option(self, flag):
        CFG["buscar_opciones"] ^= flag
        save_config()
        self._sync_buttons()
        self.search()

    def _sort(self, sort_type):
        self.sort_type = sort_type
        self.search()

    def _sync_buttons(self):
        for key, b in self.filter_buttons.items():
            b.setChecked(CFG["buscar_filtro"] == key)
        for flag, b in self.option_buttons.items():
            b.setChecked(bool(CFG["buscar_opciones"] & flag))

    def _start_everything(self):
        exe = everything_exe()
        if exe:
            subprocess.Popen([exe, "-startup"], creationflags=0x08000000)
            QTimer.singleShot(1500, self.search)

    # -- acciones
    def _selected_rows(self):
        rows = sorted({i.row() for i in self.view.selectionModel().selectedRows()})
        return rows or ([self.view.currentIndex().row()] if self.view.currentIndex().isValid() else [])

    def open_row(self, row):
        if 0 <= row < len(self.model.rows):
            path = self.model.full_path(row)
            self.hide()
            try:
                os.startfile(path)
            except OSError:
                pass

    def open_location(self, row):
        if 0 <= row < len(self.model.rows):
            path = self.model.full_path(row)
            self.hide()
            subprocess.Popen(f'explorer.exe /select,"{path}"')

    def _copy(self, what):
        rows = self._selected_rows()
        text = "\r\n".join(self.model.rows[r][0] if what == "nombre" else self.model.full_path(r) for r in rows)
        QGuiApplication.clipboard().setText(text)

    def _menu(self, pos):
        index = self.view.indexAt(pos)
        if not index.isValid():
            return
        row = index.row()
        menu = QMenu(self)
        for text, slot in (("Abrir", lambda: self.open_row(row)),
                           ("Abrir ubicación", lambda: self.open_location(row)),
                           None,
                           ("Copiar ruta completa", lambda: self._copy("ruta")),
                           ("Copiar nombre", lambda: self._copy("nombre"))):
            if text is None:
                menu.addSeparator()
                continue
            act = QAction(text, menu)
            act.triggered.connect(slot)
            menu.addAction(act)
        menu.exec(self.view.viewport().mapToGlobal(pos))

    # -- teclado: el cuadro de texto mueve la selección de la lista, como en Everything
    def eventFilter(self, obj, e):
        if e.type() != QEvent.Type.KeyPress:
            return False
        key, mods = e.key(), e.modifiers()
        ctrl = bool(mods & Qt.KeyboardModifier.ControlModifier)
        row = self.view.currentIndex().row()
        if key in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            (self.open_location if ctrl else self.open_row)(max(row, 0))
            return True
        if key == Qt.Key.Key_Escape:
            self.hide()
            return True
        if obj is self.edit and key in (Qt.Key.Key_Down, Qt.Key.Key_Up, Qt.Key.Key_PageDown, Qt.Key.Key_PageUp):
            self.view.setFocus()
            QGuiApplication.sendEvent(self.view, e)
            self.edit.setFocus()
            return True
        if obj is self.view and ctrl and key == Qt.Key.Key_C:
            self._copy("ruta")
            return True
        if obj is self.view and e.text() and e.text().isprintable() and not ctrl:
            self.edit.setFocus()  # escribir con la lista enfocada sigue escribiendo en la búsqueda
            QGuiApplication.sendEvent(self.edit, e)
            return True
        return False

    # -- panel
    def refresh(self):
        self._sync_buttons()

    def present(self):
        super().present()
        self.edit.setFocus()
        self.edit.selectAll()
        self.search()

    def changeEvent(self, e):
        # el menú contextual no debe cerrar el panel
        if e.type() == QEvent.Type.ActivationChange and QApplication.activePopupWidget():
            return
        super().changeEvent(e)

    def shutdown(self):
        self.searcher.stop()
