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
function SetTimer(hWnd, nIDEvent, uElapse, lpTimerFunc: Longword): Longword;
external 'SetTimer@user32.dll stdcall';
function KillTimer(hWnd, nIDEvent: Longword): BOOL;
external 'KillTimer@user32.dll stdcall';

var
  ThemeTimer: Longword;
  ThemeRestartPending: Boolean;
  ResumePage: Integer;
  ResumeDir: String;
  ResumeHasDesktop: Boolean;
  ResumeDesktop: Boolean;
  ResumeAutoNext: Boolean;

function ThemeIsDark: Boolean;
var
  Light: Cardinal;
begin
  if RegQueryDWordValue(
    HKEY_CURRENT_USER,
    'Software\Microsoft\Windows\CurrentVersion\Themes\Personalize',
    'AppsUseLightTheme',
    Light
  ) then
    Result := (Light = 0)
  else
    Result := False;
end;

function InitializeSetup(): Boolean;
var
  P: String;
begin
  Result := True;
  P := ExpandConstant('{param:NSG_PAGE|}');
  if P <> '' then
    ResumePage := StrToIntDef(P, 0);
  ResumeDir := ExpandConstant('{param:NSG_DIR|}');
  P := ExpandConstant('{param:NSG_DESKTOP|}');
  ResumeHasDesktop := (P <> '');
  ResumeDesktop := (P = '1');
  P := ExpandConstant('{param:NSG_AUTONEXT|}');
  ResumeAutoNext := (P = '1');
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (ResumePage > 0) and (PageID <= wpReady) and (PageID < ResumePage);
end;

function DesktopTaskIndex: Integer;
var
  I: Integer;
begin
  Result := -1;
  for I := 0 to WizardForm.TasksList.Items.Count - 1 do
    if WizardForm.TasksList.ItemObject[I] <> nil then begin
      Result := I;
      Exit;
    end;
end;

procedure ThemeTimerProc(Arg1, Arg2, Arg3, Arg4: Longword);
var
  Params: String;
  ResultCode: Integer;
  Page: Integer;
  TargetPage: Integer;
  TaskIndex: Integer;
begin
  if ThemeRestartPending or (WizardForm = nil) or HighContrastActive or WizardSilent then
    Exit;
  if ThemeIsDark = IsWinDark then
    Exit;
  Page := WizardForm.CurPageID;
  if not (Page in [wpWelcome, wpSelectDir, wpSelectTasks, wpReady]) then
    Exit;

  { Inno Setup only reads the Windows light/dark setting once at startup.
    Restart Setup in the new theme on the same page and keep the choices
    made so far. The task list is only populated when its page is shown, so
    wpReady resumes through wpSelectTasks and advances automatically. }
  ThemeRestartPending := True;
  TargetPage := Page;
  if TargetPage = wpReady then
    TargetPage := wpSelectTasks;
  Params := '/LANG=' + ActiveLanguage + ' /NSG_PAGE=' + IntToStr(TargetPage);
  if Page >= wpSelectDir then
    Params := Params + ' /NSG_DIR="' + WizardForm.DirEdit.Text + '"';
  if Page >= wpSelectTasks then begin
    TaskIndex := DesktopTaskIndex;
    if (TaskIndex >= 0) and WizardForm.TasksList.Checked[TaskIndex] then
      Params := Params + ' /NSG_DESKTOP=1'
    else
      Params := Params + ' /NSG_DESKTOP=0';
  end;
  if Page = wpReady then
    Params := Params + ' /NSG_AUTONEXT=1';
  if Pos('/NOSTYLE', Uppercase(GetCmdTail)) > 0 then
    Params := Params + ' /NOSTYLE';
  Log('Restarting Setup for theme change: ' + Params);
  { Exec refuses to launch Setup itself before installation starts, so start
    it through cmd with start, which also gives it its own process. }
  if not Exec(
    ExpandConstant('{cmd}'),
    '/C start "" "' + ExpandConstant('{srcexe}') + '" ' + Params,
    '',
    SW_HIDE,
    ewNoWait,
    ResultCode
  ) then
    Log('Theme restart: could not start Setup: ' + SysErrorMessage(ResultCode));
  WizardForm.Close;
end;

procedure InitializeWizard();
begin
  if (ResumePage >= wpSelectDir) and (ResumeDir <> '') then
    WizardForm.DirEdit.Text := ResumeDir;
  ThemeTimer := SetTimer(0, 0, 800, CreateCallback(@ThemeTimerProc));
end;

procedure CurPageChanged(CurPageID: Integer);
var
  TaskIndex: Integer;
begin
  if (CurPageID = wpSelectTasks) and ResumeHasDesktop then begin
    TaskIndex := DesktopTaskIndex;
    if TaskIndex >= 0 then
      WizardForm.TasksList.Checked[TaskIndex] := ResumeDesktop;
    if ResumeAutoNext then begin
      ResumeAutoNext := False;
      WizardForm.NextButton.OnClick(WizardForm.NextButton);
    end;
  end;
end;

procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if ThemeRestartPending then begin
    Cancel := True;
    Confirm := False;
  end;
end;

procedure DeinitializeSetup();
begin
  if ThemeTimer <> 0 then begin
    KillTimer(0, ThemeTimer);
    ThemeTimer := 0;
  end;
end;

procedure RestartUninstallerForTheme();
var
  BatPath: String;
  Content: AnsiString;
  ResultCode: Integer;
begin
  if UninstallSilent or HighContrastActive then
    Exit;
  if ThemeIsDark = IsWinDark then
    Exit;
  if Pos('/NOSTYLE', Uppercase(GetCmdTail)) > 0 then
    Exit;

  { The uninstaller is a short-lived second phase holding the .dat file
    exclusively, so it cannot launch a second copy of itself directly.
    Abort this instance and let a delayed helper start a silent uninstaller
    once the lock is released; the user already confirmed the uninstall. }
  BatPath := ExpandConstant('{localappdata}\Temp\nsg-uninstall-theme.cmd');
  Content := '@echo off' + #13#10 +
    'ping -n 3 127.0.0.1 >nul' + #13#10 +
    'start "" "' + ExpandConstant('{uninstallexe}') + '" /SILENT' + #13#10 +
    'del "%~f0"' + #13#10;
  if not SaveStringToFile(BatPath, Content, False) then begin
    Log('Theme restart: could not write uninstall helper');
    Exit;
  end;
  Log('Restarting Uninstall for theme change');
  if not Exec(
    ExpandConstant('{cmd}'),
    '/C "' + BatPath + '"',
    '',
    SW_HIDE,
    ewNoWait,
    ResultCode
  ) then begin
    Log('Theme restart: could not start uninstall helper: ' + SysErrorMessage(ResultCode));
    Exit;
  end;
  Abort;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep in [usAppMutexCheck, usUninstall] then
    RestartUninstallerForTheme;
end;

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
end;
