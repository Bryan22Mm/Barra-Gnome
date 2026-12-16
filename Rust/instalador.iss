; Instalador de Barra superior, versión en Rust (Inno Setup 6). Lo compila crear_instalador.cmd
; Autor: Bryan Magos
#define Nombre "Barra superior"
#define Exe "BarraSuperior.exe"
#define Compilado "target\release\barra_superior.exe"
#define Icono "target\release\icono.ico"
#define Autor "Bryan Magos"
#define Version GetStringFileInfo(AddBackslash(SourcePath) + Compilado, "ProductVersion")

[Setup]
AppId={{6E0B7C0D-3C52-4B7E-9A0B-5D1B7A2F4C11}
AppName={#Nombre}
AppVersion={#Version}
AppPublisher={#Autor}
AppCopyright=© 2026 {#Autor}
VersionInfoVersion={#Version}
VersionInfoCompany={#Autor}
VersionInfoDescription=Instalador de {#Nombre}
DefaultDirName={localappdata}\Programs\BarraSuperior
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir=produccion
OutputBaseFilename=Instalar Barra superior
SetupIconFile={#Icono}
UninstallDisplayIcon={app}\{#Exe}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "escritorio"; Description: "Crear un acceso directo en el escritorio"
Name: "inicio"; Description: "Abrir al iniciar Windows"

[InstallDelete]
; restos de la versión de Python (PyInstaller): la de Rust es un solo .exe
Type: filesandordirs; Name: "{app}\_internal"

[Files]
Source: "{#Compilado}"; DestDir: "{app}"; DestName: "{#Exe}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Nombre}"; Filename: "{app}\{#Exe}"
Name: "{autodesktop}\{#Nombre}"; Filename: "{app}\{#Exe}"; Tasks: escritorio

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "BarraSuperiorUbuntu"; ValueData: """{app}\{#Exe}"""; Tasks: inicio
; la propia barra también puede crear este valor: se quita siempre al desinstalar
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "BarraSuperiorUbuntu"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#Exe}"; Description: "Abrir {#Nombre}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\BarraSuperior"

[Code]
const
  Titulo = 'BarraSuperiorUbuntu';

{ Pide a la barra que se cierre. Al salir, ella misma devuelve la barra de tareas de Windows. }
function CerrarBarra(): Boolean;
var
  Intentos: Integer;
  Ventana: HWND;
begin
  Intentos := 0;
  if CheckForMutexes('Local\' + Titulo) then
  begin
    Ventana := FindWindowByWindowName(Titulo);
    if Ventana <> 0 then
      PostMessage(Ventana, 16, 0, 0);
    while CheckForMutexes('Local\' + Titulo) and (Intentos < 60) do
    begin
      Sleep(250);
      Intentos := Intentos + 1;
    end;
    Sleep(4000);  { el proceso guardián termina justo después }
  end;
  Result := not CheckForMutexes('Local\' + Titulo);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not CerrarBarra() then
    Result := 'La barra superior sigue abierta. Ciérrala desde su icono y vuelve a intentarlo.';
end;

function InitializeUninstall(): Boolean;
begin
  Result := CerrarBarra();
  if not Result then
    MsgBox('La barra superior sigue abierta. Ciérrala desde su icono y vuelve a intentarlo.', mbError, MB_OK);
end;
