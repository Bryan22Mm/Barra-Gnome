@echo off
rem Compila la barra en Rust. Requiere: rustup (toolchain stable-x86_64-pc-windows-gnu)
rem y MinGW-w64 de WinLibs (winget install BrechtSanders.WinLibs.POSIX.UCRT), que aporta dlltool/as.
setlocal
set "MINGW=%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin"
set "PATH=%USERPROFILE%\.cargo\bin;%MINGW%;%PATH%"
cd /d "%~dp0"
cargo build --release || exit /b 1
echo.
echo Listo: %~dp0target\release\barra_superior.exe
