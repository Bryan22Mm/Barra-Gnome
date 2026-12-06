"""Punto de entrada del .exe. El guardián usa el mismo ejecutable, pero sin cargar la interfaz.

Autor: Bryan Magos
"""
import ctypes
import sys

import guardian

if __name__ == "__main__":
    if not guardian.run_from_args():
        import barra_superior
        if getattr(sys, "frozen", False):
            # que los programas abiertos desde el dock no hereden la carpeta de DLL del .exe
            ctypes.WinDLL("kernel32").SetDllDirectoryW(None)
        barra_superior.main()
