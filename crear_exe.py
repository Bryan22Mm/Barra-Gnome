"""
Crea "produccion\\Instalar Barra superior.exe": un solo archivo que instala todo.

    python -m pip install -r requirements.txt pyinstaller
    winget install JRSoftware.InnoSetup
    python crear_exe.py

Autor: Bryan Magos
"""
import os
import shutil
import subprocess
import tempfile

import PyInstaller.__main__
from PySide6.QtCore import QSize
from PySide6.QtWidgets import QApplication

import piezas
from guardian import AUTHOR, VERSION

HERE = os.path.dirname(os.path.abspath(__file__))
# fuera del proyecto: PyInstaller deja ahí un .exe incompleto que da error de DLL si se abre
BUILD = tempfile.mkdtemp(prefix="barra_superior_")
ICON = os.path.join(BUILD, "icono.ico")
ISCC = next((p for p in (os.path.expandvars(r"%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"),
                         os.path.expandvars(r"%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"),
                         os.path.expandvars(r"%ProgramFiles%\Inno Setup 6\ISCC.exe")) if os.path.exists(p)), None)
if not ISCC:
    raise SystemExit("Falta Inno Setup: winget install JRSoftware.InnoSetup")

app = QApplication([])
piezas.T.sync()
if not piezas.app_icon().pixmap(QSize(256, 256), 1.0).save(ICON, "ICO"):
    raise SystemExit("No se pudo crear el icono")

# datos que Windows muestra en Propiedades > Detalles
numbers = tuple(int(n) for n in (VERSION + ".0.0.0").split(".")[:4])
fields = {"CompanyName": AUTHOR, "FileDescription": "Barra superior", "ProductName": "Barra superior",
          "FileVersion": VERSION, "ProductVersion": VERSION, "LegalCopyright": f"© 2026 {AUTHOR}",
          "OriginalFilename": "BarraSuperior.exe"}
INFO = os.path.join(BUILD, "version.txt")
with open(INFO, "w", encoding="utf-8") as f:
    f.write(f"""VSVersionInfo(ffi=FixedFileInfo(filevers={numbers}, prodvers={numbers}), kids=[
    StringFileInfo([StringTable('0C0A04B0', [{", ".join(f"StringStruct({k!r}, {v!r})" for k, v in fields.items())}])]),
    VarFileInfo([VarStruct('Translation', [0x0C0A, 1200])])])""")

try:
    PyInstaller.__main__.run([
        os.path.join(HERE, "inicio.py"), "--name", "BarraSuperior", "--noconfirm", "--clean", "--windowed", "--onedir",
        "--icon", ICON, "--version-file", INFO, "--add-data", os.path.join(HERE, "fuentes") + ";fuentes",
        "--collect-all", "winrt", "--hidden-import", "comtypes.stream", "--exclude-module", "tkinter",
        "--distpath", os.path.join(HERE, "dist"), "--workpath", BUILD, "--specpath", BUILD,
    ])
    subprocess.run([ISCC, "/Qp", f"/DIcono={ICON}", f"/DAutor={AUTHOR}", f"/DVersion={VERSION}",
                    os.path.join(HERE, "instalador.iss")], check=True)
finally:
    shutil.rmtree(BUILD, ignore_errors=True)
shutil.rmtree(os.path.join(HERE, "dist"), ignore_errors=True)  # ya va dentro del instalador
print("Listo:", os.path.join(HERE, "produccion", "Instalar Barra superior.exe"))
