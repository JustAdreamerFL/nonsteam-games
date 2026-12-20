#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#ifndef StagingDir
  #define StagingDir "..\dist\win-installable"
#endif
#ifndef InstallerOutputDir
  #define InstallerOutputDir "..\dist"
#endif
#ifndef IconFile
  #define IconFile "..\crates\app\icons\nonsteam-games-installer.ico"
#endif

[Setup]
AppId={{7C1E3A9B-6F4D-4A2B-9C8E-3D5F7A1B2C44}
AppName=nonsteam games
AppVersion={#MyAppVersion}
AppVerName=nonsteam games {#MyAppVersion}
AppPublisher=nonsteam games
; FOLDERID_UserProgramFiles default path is %LOCALAPPDATA%\Programs.
DefaultDirName={localappdata}\Programs\nonsteam games
DefaultGroupName=nonsteam games
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#InstallerOutputDir}
OutputBaseFilename=NonSteamGames-{#MyAppVersion}-win64-x86_64-installable
Compression=lzma2
SolidCompression=yes
WizardStyle=modern dynamic
SetupLogging=yes
CloseApplications=yes
UninstallDisplayIcon={app}\launcher.exe
SetupIconFile={#IconFile}
VersionInfoCompany=nonsteam games
VersionInfoDescription=nonsteam games installer
VersionInfoProductName=nonsteam games
VersionInfoProductVersion={#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "slovak"; MessagesFile: "compiler:Languages\Slovak.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StagingDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\nonsteam games"; Filename: "{app}\launcher.exe"; IconFilename: "{app}\nonsteam-games.ico"; Parameters: "--root ""{app}"" --updater ""{app}\updater.exe"""; WorkingDir: "{app}"
Name: "{autoprograms}\Uninstall nonsteam games"; Filename: "{uninstallexe}"; IconFilename: "{app}\nonsteam-games.ico"
Name: "{autodesktop}\nonsteam games"; Filename: "{app}\launcher.exe"; IconFilename: "{app}\nonsteam-games.ico"; Parameters: "--root ""{app}"" --updater ""{app}\updater.exe"""; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\launcher.exe"; Parameters: "--root ""{app}"" --updater ""{app}\updater.exe"""; Description: "{cm:LaunchProgram,nonsteam games}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\versions"
Type: filesandordirs; Name: "{app}\staging"
Type: filesandordirs; Name: "{app}\state"
Type: files; Name: "{app}\current.txt"
Type: files; Name: "{app}\update.json"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Result := '';
  { Close the running app before replacing files. Stopping nonsteam-games.exe
    also lets its launcher exit the relaunch loop instead of holding the old
    build open. }
  Exec(
    'taskkill.exe',
    '/F /IM nonsteam-games.exe /T',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
  Sleep(600);
end.
