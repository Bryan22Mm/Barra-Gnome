# Barra superior — versión en Rust

**Versión 3.1, hecha con Rust.** Migración a Rust de la barra estilo Ubuntu (GNOME). Autor: Bryan Magos.

Usa **egui/eframe** para dibujar y el crate oficial **windows** de Microsoft para Win32/WinRT.
Lee el mismo `config.json` que la versión de Python (`%LOCALAPPDATA%\BarraSuperior`) y usa el
mismo nombre de instancia, así que no pueden abrirse las dos a la vez.

## Compilar

1. `winget install Rustlang.Rustup` y luego `rustup default stable-x86_64-pc-windows-gnu`
2. `winget install BrechtSanders.WinLibs.POSIX.UCRT` (MinGW: aporta `dlltool`, `as` y `windres`)
3. Ejecuta `compilar.cmd`. El programa queda en `target\release\barra_superior.exe`, con su icono
   (dibujado en el color de acento de Windows de quien compila; `set BARRA_ACENTO=E95420` fija otro)
   y los datos de versión de `Cargo.toml` en Propiedades > Detalles.

## Instalador

Con Inno Setup 6 (`winget install JRSoftware.InnoSetup`), `crear_instalador.cmd` compila y crea
`produccion\Instalar Barra superior.exe`: un solo archivo, sin permisos de administrador. Instala en
el mismo sitio y con el mismo identificador que la versión de Python, así que la sustituye (borra
su carpeta `_internal`) y conserva la configuración. Igual que antes, cierra la barra abierta,
ofrece acceso directo e inicio con Windows, y al desinstalar quita todo.

`barra_superior.exe --restaurar` devuelve la barra de tareas de Windows si hiciera falta.

## Estado de la migración

| Fase | Contenido | Estado |
| --- | --- | --- |
| 1 | Barra translúcida (desenfoque/acrílico, color y tema de Windows), espacio reservado (AppBar), botón izquierdo con escritorios, aplicación activa con su icono y menú, reloj, CPU/RAM, red, volumen (rueda del mouse) y batería, orden de elementos de `config.json`, pantalla completa, guardián y una sola copia | ✅ Hecha |
| 2 | Dock flotante: apps fijadas (las mismas que en Python) y abiertas con sus iconos del menú Inicio, papelera, modos fijo/inteligente/oculto con animación, menú del clic derecho (ventanas, fijar/quitar, cerrar), reordenar arrastrando, colores de iconos, vistas previas en vivo (DWM) y ocultar la barra de Windows | ✅ Hecha (falta probar a mano las vistas previas) |
| 3 | Reproductor de música (WinRT) y visualizador (WASAPI + FFT) | ✅ Hecha (falta probar con música sonando) |
| 4 | Bandeja del sistema (iconos de apps en segundo plano, a la vista o en el panel, arrastrándolos), icono propio con su menú y tecla Windows | ✅ Hecha |
| 5 | Búsqueda de archivos: Everything por su protocolo IPC (sintaxis completa, páginas de 150) o Windows Search si no está abierto; campo o solo lupa, filtros, opciones, orden por columna, teclado, menú y arrastrar resultados | ✅ Hecha (falta probar a mano el panel) |
| 6 | Paneles: calendario, monitor de recursos, ajustes rápidos (volumen, brillo, Wi-Fi/Bluetooth, tema, energía), configuración, opciones de música, modo edición (arrastrar elementos), apps del dock y menú de la app activa; Actividades (ventanas con miniaturas en vivo, escritorios y cuadrícula de apps) con la tecla Windows | ✅ Hecha (falta probar a mano los paneles y las Actividades) |
| 7 | Icono, datos de versión e instalador | ✅ Hecha (falta probar a mano la instalación) |

Clic en el reloj, CPU/RAM o los iconos de estado abre su panel; clic derecho en la barra abre la
configuración (sobre el reproductor, sus opciones) y la tecla Windows abre las Actividades.

Novedades de la 3.1:

- Mucho menos consumo de procesador y memoria (ver *Consumo de recursos*).
- Corregido: al ir al escritorio, el dock aparecía en blanco durante unos segundos.

Novedades de la 3.0:

- Botón **Mostrar escritorio** en la esquina derecha de la barra (activado; se quita en Configuración o modo
  edición): un clic minimiza todo, como la barra de tareas de Windows; otro clic lo devuelve.
- El dock se asoma un momento al minimizar una ventana y mientras el menú Inicio está abierto.
- En el modo edición se pueden arrastrar los elementos de la barra sin que se cierre.
- Para un efecto como TranslucentTB (desenfoque sin tinte): Efecto *Desenfoque* y opacidad de la
  barra en 0.

## Consumo de recursos

La barra solo se vuelve a dibujar cuando algo cambia: ventanas que se abren, cierran, minimizan
o cambian de foco llegan como eventos de Windows (`src/avisos.rs`, con `SetWinEventHook`) en vez
de consultarse muchas veces por segundo. El dock oculto vigila el borde con un temporizador ligero,
la reserva de espacio (AppBar) se sincroniza cada medio segundo, el disco y la red se miden solo con
el monitor abierto y las fuentes se mapean en memoria en lugar de copiarse.

`vendor/eframe` es eframe 0.38 con un parche pequeño (explicado en `vendor/eframe/PARCHE.md`): si
una ventana no cambió desde el último fotograma, no la vuelve a pintar con OpenGL.

Medido con la misma configuración (dock inteligente, acrílico), antes y después de optimizar:

| | Antes | Después |
| --- | --- | --- |
| CPU en reposo, dock inteligente | 14,3 % de un núcleo | 0,8 % |
| CPU en reposo, dock fijo | 6,9 % | 1,5 % |
| CPU con el visualizador de música | ~26 % | ~9,5 % |
| Memoria (conjunto de trabajo) | 136 MB | 119 MB |
| Memoria privada | 68 MB | 60 MB |
| Guardián | 8,6 MB | 0,3 MB |
