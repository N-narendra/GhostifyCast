; GhostifyCast Windows Installer Script (Inno Setup 6)
#define MyAppName "GhostifyCast"
#define MyAppVersion "1.6.13"
#define MyAppPublisher "GhostifyCast"
#define MyAppURL "https://github.com/N-narendra/GhostifyCast"
#define MyAppExeName "ghostifycast.exe"

[Setup]
AppId={{8F5E3B2A-7C91-4E6D-9B3A-1D2E4F5A6B7C}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=releases
OutputBaseFilename=GhostifyCast-Setup-v{#MyAppVersion}
SetupIconFile=GhostifyCast\ui\assets\ghostify-icon.ico
UninstallDisplayIcon={app}\ui\assets\ghostify-icon.ico
LicenseFile=docs\TERMS_AND_PRIVACY.txt
InfoBeforeFile=docs\OPEN_SOURCE_NOTICES.txt
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
DirExistsWarning=no
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "GhostifyCast-Rust\target\release\ghostifycast.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "GhostifyCast\ui\*"; DestDir: "{app}\ui"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "GhostifyCast\tools\*"; DestDir: "{app}\tools"; Excludes: "virtualcam\*"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "GhostifyCast\tools\virtualcam\*"; DestDir: "{app}\tools\virtualcam"; Flags: ignoreversion onlyifdoesntexist
Source: "GhostifyCast\Install GhostifyCast Camera.bat"; DestDir: "{app}"; Flags: ignoreversion
Source: "GhostifyCast\Uninstall GhostifyCast Camera.bat"; DestDir: "{app}"; Flags: ignoreversion
Source: "GhostifyCast-v1.3.7-debug.apk"; DestDir: "{app}"; Flags: ignoreversion
Source: "docs\TERMS_AND_PRIVACY.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "docs\OPEN_SOURCE_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\ui\assets\ghostify-icon.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\ui\assets\ghostify-icon.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait; Check: WizardSilent

[Code]
function InitializeSetup(): Boolean;
var
  ResultCode: Integer;
begin
  // IMPORTANT: Do NOT pass /T (kill tree)! When launched as an in-app update,
  // Setup itself is a child of ghostifycast.exe — /T would kill Setup itself!
  Exec('taskkill.exe', '/F /IM {#MyAppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM scrcpy.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM adb.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(600);
  Result := True;
end;

[UninstallDelete]
Type: filesandordirs; Name: "{app}\captures"
Type: files; Name: "{app}\settings.json"
Type: filesandordirs; Name: "{app}"
