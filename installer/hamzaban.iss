; Inno Setup script for Hamzaban-Setup.exe.
;
;   cargo build --release
;   ISCC.exe /DAppVersion=0.1.0 installer\hamzaban.iss
;
; or simply run tools\package.ps1, which takes the version from Cargo.toml.
; Installs per user, so it never asks for administrator rights.

#ifndef AppVersion
  #error Pass the version: ISCC.exe /DAppVersion=x.y.z installer\hamzaban.iss
#endif
#ifndef AppGuid
  #define AppGuid "7232B1E7-F905-449A-869E-B928A8BBCB8F"
#endif
; Name of the value under HKCU\...\Run (APP_NAME in src/autostart.rs).
#ifndef RunValue
  #define RunValue "Hamzaban"
#endif
; Window class of the running app's hidden window (CLASS_NAME in src/app.rs).
#ifndef WindowClass
  #define WindowClass "HamzabanMain"
#endif
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define AppUrl "https://github.com/HB2102/Hamzaban"

[Setup]
AppId={{{#AppGuid}}
AppName=Hamzaban
AppVersion={#AppVersion}
AppVerName=Hamzaban {#AppVersion}
AppPublisher=HB2102
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Hamzaban
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile=..\LICENSE
SetupIconFile=..\assets\hamzaban.ico
UninstallDisplayIcon={app}\hamzaban.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=no
OutputDir=..\dist
OutputBaseFilename=Hamzaban-Setup

[Tasks]
; Only offered on a fresh install: later, the tray menu is in charge.
Name: autostart; Description: "Start Hamzaban with Windows"; Check: IsFreshInstall

[Files]
Source: "..\target\release\hamzaban.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hamzaban"; Filename: "{app}\hamzaban.exe"

[Registry]
; Same value the tray menu's "Start with Windows" item reads and writes.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "{#RunValue}"; ValueData: """{app}\hamzaban.exe"""; Tasks: autostart; Flags: uninsdeletevalue
Root: HKCU; Subkey: "{#RunKey}"; ValueType: none; ValueName: "{#RunValue}"; Tasks: not autostart; Check: IsFreshInstall; Flags: deletevalue uninsdeletevalue

[Run]
Filename: "{app}\hamzaban.exe"; Parameters: "--no-autostart"; Description: "Start Hamzaban now"; Flags: nowait postinstall

[Code]
const
  WM_CLOSE = $0010;

var
  FreshInstall: Boolean;

function InitializeSetup(): Boolean;
begin
  FreshInstall := not RegKeyExists(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1');
  Result := True;
end;

function IsFreshInstall(): Boolean;
begin
  Result := FreshInstall;
end;

{ Asks a running Hamzaban to exit, like the tray menu's Exit item. }
function CloseHamzaban(): Boolean;
var
  Wnd: HWND;
  I: Integer;
begin
  Wnd := FindWindowByClassName('{#WindowClass}');
  if Wnd <> 0 then
    PostMessage(Wnd, WM_CLOSE, 0, 0);
  for I := 1 to 50 do
  begin
    if FindWindowByClassName('{#WindowClass}') = 0 then
      Break;
    Sleep(100);
  end;
  Result := FindWindowByClassName('{#WindowClass}') = 0;
  if Result and (Wnd <> 0) then
    Sleep(300); { let the process release its exe file }
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not CloseHamzaban() then
    Result := 'Hamzaban is still running. Right-click its tray icon, choose Exit, and try again.';
end;

function InitializeUninstall(): Boolean;
begin
  Result := CloseHamzaban();
  if not Result then
    SuppressibleMsgBox('Hamzaban is still running. Right-click its tray icon, choose Exit, and try again.',
      mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  DataDir := ExpandConstant('{userappdata}\Hamzaban');
  if DirExists(DataDir) then
    if SuppressibleMsgBox('Also delete your Hamzaban settings, saved API keys and log?',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
      DelTree(DataDir, True, True, True);
end;
