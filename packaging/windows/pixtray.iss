; PixTray per-user installer (P1). Built by the release workflow:
;   ISCC.exe /DAppVersion=0.1.0 /DSourceExe=target\release\pixtray.exe
;            /DOutputDir=dist packaging\windows\pixtray.iss
; No admin rights: installs to %LOCALAPPDATA%\Programs\PixTray. User data
; (%LOCALAPPDATA%\PixTray: captures, settings, logs) is never touched by an
; update and only removed on uninstall when the user asks for it.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\pixtray.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{0F0B2006-FFE0-4AE0-BEEB-3FF93D918F42}
AppName=PixTray
AppVersion={#AppVersion}
AppVerName=PixTray {#AppVersion}
AppPublisher=LasFar
AppPublisherURL=https://github.com/OhLasFar/pixtray
AppSupportURL=https://github.com/OhLasFar/pixtray/issues
AppUpdatesURL=https://github.com/OhLasFar/pixtray/releases
DefaultDirName={localappdata}\Programs\PixTray
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
OutputDir={#OutputDir}
OutputBaseFilename=pixtray-setup-v{#AppVersion}
SetupIconFile=..\..\crates\pixtray-cli\pixtray.ico
UninstallDisplayIcon={app}\pixtray.exe
UninstallDisplayName=PixTray
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\LICENSE
ChangesEnvironment=yes
CloseApplications=no
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[CustomMessages]
en.TaskAutostart=Start PixTray with Windows
fr.TaskAutostart=Lancer PixTray avec Windows
en.TaskPath=Add pixtray to PATH (for "pixtray mcp" in agent configs)
fr.TaskPath=Ajouter pixtray au PATH (pour « pixtray mcp » dans les configs d'agents)
en.TaskDesktop=Desktop shortcut
fr.TaskDesktop=Raccourci sur le bureau
en.LaunchNow=Start PixTray now
fr.LaunchNow=Lancer PixTray maintenant
en.DeleteData=Also delete your captures, settings and logs?%n%n%1%n%nChoose No to keep them (a later install finds them again).
fr.DeleteData=Supprimer aussi tes captures, réglages et journaux ?%n%n%1%n%nChoisis Non pour les garder (une prochaine installation les retrouve).

[Tasks]
Name: "autostart"; Description: "{cm:TaskAutostart}"
Name: "addpath"; Description: "{cm:TaskPath}"
Name: "desktop"; Description: "{cm:TaskDesktop}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\PixTray"; Filename: "{app}\pixtray.exe"
Name: "{userdesktop}\PixTray"; Filename: "{app}\pixtray.exe"; Tasks: desktop

[Registry]
; Same value the app writes from Settings > General > Start with Windows.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "PixTray"; ValueData: """{app}\pixtray.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\pixtray.exe"; Description: "{cm:LaunchNow}"; Flags: nowait postinstall skipifsilent
; Silent update started by PixTray itself (/RELAUNCH=1): start the new version.
Filename: "{app}\pixtray.exe"; Flags: nowait; Check: Relaunch

[UninstallDelete]
Type: files; Name: "{app}\pixtray.exe.old"

[Code]
const
  EnvKey = 'Environment';

{ Stop running PixTray processes started from the install folder so the
  exe can be replaced or removed. }
procedure StopPixTray();
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "Get-Process pixtray -ErrorAction SilentlyContinue | ' +
    'Where-Object { $_.Path -like ''' + ExpandConstant('{app}') + '\*'' } | Stop-Process -Force"',
    '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(500);
end;

function PathHas(Dir: string): Boolean;
var
  Path: string;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then
    Result := False
  else
    Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') > 0;
end;

procedure PathAdd(Dir: string);
var
  Path: string;
begin
  if PathHas(Dir) then exit;
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then Path := '';
  if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then Path := Path + ';';
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path + Dir);
end;

procedure PathRemove(Dir: string);
var
  Path, Low: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then exit;
  Path := ';' + Path + ';';
  Low := ';' + Dir + ';';
  P := Pos(Uppercase(Low), Uppercase(Path));
  if P = 0 then exit;
  Delete(Path, P, Length(Low) - 1);
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path);
end;

function Relaunch(): Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopPixTray();
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addpath') then
    PathAdd(ExpandConstant('{app}'));
end;

function InitializeUninstall(): Boolean;
begin
  StopPixTray();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: string;
begin
  if CurUninstallStep = usUninstall then
    PathRemove(ExpandConstant('{app}'));
  if CurUninstallStep = usPostUninstall then
  begin
    Data := ExpandConstant('{localappdata}\PixTray');
    if DirExists(Data) and not UninstallSilent() then
      if MsgBox(FmtMessage(CustomMessage('DeleteData'), [Data]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(Data, True, True, True);
  end;
end;
