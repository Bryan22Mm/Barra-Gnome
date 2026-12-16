# Barra superior

Barra y dock al estilo de Ubuntu (GNOME), translúcidos, para Windows 11. Sustituyen a la barra de tareas y la devuelven a su sitio al salir.

**Autor:** Bryan Magos

> **Versión 3.1 (desde la 3.0, migrada a Rust).** Toda la aplicación se ha reescrito en Rust (carpeta [`Rust`](Rust)), con
> [egui](https://github.com/emilk/egui) para la interfaz y el crate oficial [`windows`](https://github.com/microsoft/windows-rs)
> de Microsoft. Es un solo `.exe`, sin Python ni Qt, y usa la misma configuración que la versión anterior.
> El código en Python de la versión 2.0 sigue en la raíz del repositorio.

## Qué incluye

- **Barra superior:** aplicación activa con su menú, reloj y calendario, música, uso de CPU y RAM, bandeja del sistema y ajustes rápidos.
- **Dock flotante:** aplicaciones fijadas y abiertas. Puede estar fijo, ocultarse si estorba u ocultarse siempre.
- **Reproductor:** controles, progreso y visualizador en vivo. Funciona con Spotify, navegadores y cualquier aplicación que use los controles multimedia de Windows.
- **Búsqueda de archivos:** resultados al instante mientras escribes, con filtros, orden por columna y la sintaxis de [Everything](https://www.voidtools.com/). Usa el índice de Everything si está abierto; si no, Windows Search.
- **Actividades:** miniaturas de las ventanas, buscador y escritorios virtuales.
- **Modo edición:** mueve los elementos de la barra y cambia su tamaño y sus iconos.
- **Aspecto:** desenfoque, acrílico, transparente o sólido, con el color de acento y el tema de Windows.

## Novedades en la versión 3.1

- **Menos consumo:** la barra solo se redibuja cuando algo cambia. En reposo usa alrededor del 1 % de un núcleo (antes, 14 %) y menos memoria, con el mismo diseño y las mismas funciones.
- Corregido: al ir al escritorio, el dock aparecía en blanco durante unos segundos.

## Novedades en la versión 3.0

- **Migrada a Rust:** un solo ejecutable, más ligero y rápido al arrancar, con el mismo diseño y las mismas funciones.
- Botón **Mostrar escritorio** en la esquina superior derecha de la barra: un clic minimiza todo y muestra el escritorio, como en la barra de tareas de Windows.
- El dock se asoma al minimizar una ventana y mientras el menú Inicio está abierto.
- El modo edición ya no se cierra al arrastrar los elementos de la barra.
- Icono y datos de versión en el `.exe`.

## Novedades en la versión 2.0

- Búsqueda de archivos en la barra superior, al estilo de Everything, como campo de búsqueda o solo como icono.
- Vistas previas en vivo de las ventanas al pasar el cursor por las aplicaciones del dock.
- Los iconos de la bandeja ya no se ven borrosos con escalas como 125 %.

## Instalar

Necesitas Windows 11 de 64 bits. Descarga `Instalar Barra superior.exe` desde la sección **Releases** y ábrelo. No pide permisos de administrador.

El programa no tiene firma digital, así que Windows puede mostrar "Windows protegió su PC". Para continuar: *Más información → Ejecutar de todas formas*.

## Compilar la versión en Rust

1. `winget install Rustlang.Rustup` y luego `rustup default stable-x86_64-pc-windows-gnu`
2. `winget install BrechtSanders.WinLibs.POSIX.UCRT` (MinGW)
3. `winget install JRSoftware.InnoSetup` (solo para el instalador)
4. En la carpeta `Rust`: `compilar.cmd` crea `target\release\barra_superior.exe` y `crear_instalador.cmd` crea `produccion\Instalar Barra superior.exe`.

Más detalles en [`Rust/LEEME.md`](Rust/LEEME.md).

## Ejecutar la versión 2.0 (Python) desde el código

Con Python 3.14:

```powershell
python -m pip install -r requirements.txt
pythonw barra_superior.py
```

## Crear el instalador de la versión 2.0 (Python)

```powershell
python -m pip install pyinstaller
winget install JRSoftware.InnoSetup
python crear_exe.py
```

El resultado queda en `produccion`.

## Si falta la barra de tareas de Windows

Un proceso guardián la restaura si el programa se cierra de golpe. Para hacerlo a mano, pulsa Win+R y ejecuta:

```
"%LOCALAPPDATA%\Programs\BarraSuperior\BarraSuperior.exe" --restaurar
```

Desde el código: `barra_superior.exe --restaurar` (Rust) o `python guardian.py --restaurar` (Python)

## Limitaciones

- Solo cubre la pantalla principal.
- Las notificaciones siguen siendo las de Windows, y el dock no muestra contadores de mensajes.
- El botón "me gusta" usa el atajo de teclado de Spotify: su ventana aparece un instante y, si la canción ya estaba guardada, la quita.

## Privacidad

- El visualizador analiza el sonido que sale por los altavoces, solo en memoria. No usa el micrófono ni guarda nada.
- Si asignas la tecla Windows a Actividades, el programa detecta cuándo se pulsa sola. No registra lo que escribes.

## Archivos

| Archivo | Contenido |
| --- | --- |
| `Rust/` | **Versión 3.1 en Rust** (código en `Rust/src`, instalador en `Rust/instalador.iss`) |
| `inicio.py` | Punto de entrada del `.exe` |
| `barra_superior.py` | Barra, ajustes rápidos y configuración |
| `dock.py` | Dock |
| `actividades.py` | Vista de Actividades |
| `musica.py`, `espectro.py` | Reproductor y visualizador |
| `busqueda.py` | Búsqueda de archivos (Everything / Windows Search) |
| `bandeja.py` | Iconos de bandeja y tecla Windows |
| `guardian.py` | Oculta y restaura la barra de Windows |
| `sistema.py` | Funciones de Windows |
| `piezas.py` | Configuración, colores y componentes |
| `crear_exe.py`, `instalador.iss` | Compilación e instalador |

## Créditos

Tipografía [Audiowide](https://fonts.google.com/specimen/Audiowide), con licencia SIL Open Font License (`fuentes/Audiowide-OFL.txt`). Desde la 3.0 está hecha con Rust, [egui/eframe](https://github.com/emilk/egui), [windows-rs](https://github.com/microsoft/windows-rs) y [sysinfo](https://github.com/GuillaumeGomez/sysinfo); la 2.0, con Qt for Python (PySide6).
