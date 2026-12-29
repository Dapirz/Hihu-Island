; Hihu Island's installer (Inno Setup 6.7+). Build it with tools\installer.ps1,
; which passes AppVersion from Cargo.toml:
;   dist\Hihu-Setup.exe
;
; Per-user: no admin rights, no UAC. The app goes to %LOCALAPPDATA%\Programs\Hihu
; (where tools\install.ps1 puts it too). Settings and data are kept on uninstall
; unless the person says otherwise.
;
; /DTestInstall builds a copy with its own id, folder and names, which never
; touches a real Hihu: for testing the installer itself.

#ifndef AppVersion
  #error Build this with tools\installer.ps1 (it passes AppVersion)
#endif
#ifdef TestInstall
  #define AppName "Hihu Installer Test"
  #define AppDir "HihuInstallerTest"
  #define AppGuid "{{B0B2A9D5-6E0F-4C55-9A53-2F2D7C1E8A10}"
  #define OutName "Hihu-Setup-test"
  #define IslandClass "Hihu.InstallerTest"
#else
  #define AppName "Hihu Island"
  #define AppDir "Hihu"
  ; Never change it: upgrades and the uninstaller find the install by it.
  #define AppGuid "{{3E7C5D14-92AB-4F0E-8C61-D4A7F1B26E93}"
  #define OutName "Hihu-Setup"
  ; The island's window class (crates/poni/src/window.rs).
  #define IslandClass "Hihu.Island"
#endif

[Setup]
AppId={#AppGuid}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Dapirz
AppPublisherURL=https://github.com/Dapirz/Hihu-Island
AppUpdatesURL=https://github.com/Dapirz/Hihu-Island/releases
VersionInfoVersion={#AppVersion}
VersionInfoDescription={#AppName} Setup
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#AppDir}
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename={#OutName}
SetupIconFile=..\crates\poni\res\hihu.ico
UninstallDisplayIcon={app}\hihu.exe
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; Hihu is asked to quit below. Restart Manager could end it by force, and
; Windows' own banners and volume bar would then stay hidden.
CloseApplications=no

[Tasks]
Name: "autostart"; Description: "Start with Windows"

[Files]
Source: "..\target\release\hihu.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
; Prayer times' files (poni_core::addons, SHOLAT): with them here the add-on
; switches on without a download. The app checks them like a download.
Source: "..\addons\sholat\places.json"; DestDir: "{app}\addons\addon-sholat-3"; Flags: ignoreversion
Source: "..\addons\sholat\adzan.m4a"; DestDir: "{app}\addons\addon-sholat-3"; Flags: ignoreversion
Source: "..\addons\sholat\NOTICE.txt"; DestDir: "{app}\addons\addon-sholat-3"; Flags: ignoreversion
; What tools\identity.ps1 needs to set Notifications up, laid out as in the repo.
Source: "..\tools\identity.ps1"; DestDir: "{app}\setup\tools"; Flags: ignoreversion
Source: "..\tools\notifications.ps1"; DestDir: "{app}\setup\tools"; Flags: ignoreversion
Source: "identity\AppxManifest.xml"; DestDir: "{app}\setup\installer\identity"; Flags: ignoreversion
Source: "..\design\hihu\hihu-1024.png"; DestDir: "{app}\setup\design\hihu"; Flags: ignoreversion
Source: "..\target\identity\resources.pri"; DestDir: "{app}\setup\target\identity"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\hihu.exe"
Name: "{autoprograms}\{#AppName} - set up Notifications"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\setup\tools\notifications.ps1"""; IconFilename: "{app}\hihu.exe"

[Registry]
; The value the app's own Start with Windows switch writes (autostart.rs).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppDir}"; ValueData: """{app}\hihu.exe"""; Tasks: autostart

[Run]
Filename: "{app}\hihu.exe"; Description: "Start {#AppName}"; Flags: nowait postinstall skipifsilent
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\setup\tools\notifications.ps1"""; Description: "Set up Notifications (needs Windows' Developer Mode; can be done later from the Start menu)"; Flags: nowait postinstall skipifsilent unchecked

[UninstallDelete]
; Made by tools\identity.ps1, not by this installer.
Type: filesandordirs; Name: "{app}\setup"
Type: filesandordirs; Name: "{app}\Assets"
Type: files; Name: "{app}\resources.pri"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  WM_CLOSE = $0010;
  StillRunning = 'Hihu Island is still running. Right-click its icon in the tray, choose Quit, then try again.';

{ Ask a running Hihu to quit, as its tray's Quit does: it saves its data and
  gives Windows' banners and volume bar back. Never by force. }
function QuitHihu(): Boolean;
var
  I: Integer;
  W: HWND;
begin
  W := FindWindowByClassName('{#IslandClass}');
  Result := W = 0;
  if Result then
    Exit;
  PostMessage(W, WM_CLOSE, 0, 0);
  for I := 1 to 100 do
  begin
    Sleep(100);
    if FindWindowByClassName('{#IslandClass}') = 0 then
    begin
      { The window goes a moment before the process lets go of the exe. }
      Sleep(1000);
      Result := True;
      Exit;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not QuitHihu() then
    Result := StillRunning;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  { Unticked on a reinstall: off, even if the app's own switch had it on. }
  if (CurStep = ssPostInstall) and not WizardIsTaskSelected('autostart') then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, '{#AppDir}');
end;

function InitializeUninstall(): Boolean;
begin
  Result := QuitHihu();
  if not Result then
    SuppressibleMsgBox(StillRunning, mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, '{#AppDir}');
#ifndef TestInstall
    { A copy ended by force left Windows' banners and volume bar hidden: the
      exe gives them back while it and its note are still there. Not in the
      test install, whose note would be the real copy's. }
    if FileExists(ExpandConstant('{app}\hihu.exe')) then
      Exec(ExpandConstant('{app}\hihu.exe'), '--restore', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{app}\setup\tools\identity.ps1') + '" unregister -ExeDir "' + ExpandConstant('{app}') + '"',
      '', SW_HIDE, ewWaitUntilTerminated, Code);
#endif
  end;
  if CurUninstallStep = usPostUninstall then
    { No is the default, and a silent uninstall's answer. }
    if SuppressibleMsgBox('Also delete your Hihu Island settings and data (tasks, events, clipboard history)?' + #13#10#13#10 +
      'This can''t be undone. Backups in Documents\Hihu Island are kept.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    begin
      DelTree(ExpandConstant('{userappdata}\{#AppDir}'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\{#AppDir}'), True, True, True);
    end;
end;
