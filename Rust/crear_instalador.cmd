@echo off
rem Crea "produccion\Instalar Barra superior.exe" con la versión en Rust: un solo archivo que instala todo.
rem Requiere lo mismo que compilar.cmd y además Inno Setup 6 (winget install JRSoftware.InnoSetup).
rem Autor: Bryan Magos
setlocal
cd /d "%~dp0"
call "%~dp0compilar.cmd" || exit /b 1
set "ISCC="
for %%P in ("%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe" "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" "%ProgramFiles%\Inno Setup 6\ISCC.exe") do (
    if not defined ISCC if exist %%P set "ISCC=%%~P"
)
if not defined ISCC (
    echo Falta Inno Setup: winget install JRSoftware.InnoSetup
    exit /b 1
)
"%ISCC%" /Qp instalador.iss || exit /b 1
echo.
echo Listo: %~dp0produccion\Instalar Barra superior.exe
