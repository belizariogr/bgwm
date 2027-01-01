; BGWM — Better Windows Workspaces Manager
; Requires Inno Setup 6: https://jrsoftware.org/isinfo.php

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#define MyAppName "BGWM"
#define MyAppPublisher "belizariogr"
#define MyAppURL "https://github.com/belizariogr/bgwm"
#define MyAppExeName "bgwm.exe"
#define MyAppDescription "Better Windows Workspaces Manager"
#define ReleaseBinary AddBackslash(SourcePath) + "..\target\release\" + MyAppExeName
#define ExplorerHook AddBackslash(SourcePath) + "..\target\release\bgwm_explorer_hook.dll"

#if FileExists(ReleaseBinary) && FileExists(ExplorerHook)
#else
  #error "Release binary not found. Run: cargo build --release (or installer\build-installer.ps1)"
#endif

[Setup]
AppId={{A7E4C9B2-3F18-4D6A-9C0E-1B5F8D2A6E43}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
AppCopyright=Copyright (C) {#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=bgwm-setup-{#MyAppVersion}
SetupIconFile=..\assets\icon\bgwm.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=force
CloseApplicationsFilter={#MyAppExeName}
; The running app is force-closed (and, for silent updates, relaunched) by the
; [Code]/[Run] logic below, so let Setup not try to restart it itself.
RestartApplications=no
; Makes Explorer drop the icon it cached for the previous executable, which can be blank.
ChangesAssociations=yes
MinVersion=10.0

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
; Explorer lets go of it as soon as BGWM is closed.
Source: "..\target\release\bgwm_explorer_hook.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\tray\ref\*"; DestDir: "{app}\assets\tray\ref"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDescription}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon; Comment: "{#MyAppDescription}"

[Run]
; Interactive installs: offer a "Launch BGWM" checkbox on the Finished page.
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
; Silent updates: always relaunch BGWM once the new version is in place,
; without requiring any user interaction.
Filename: "{app}\{#MyAppExeName}"; Flags: nowait; Check: WizardSilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\assets"

[UninstallRun]
; Gives the keys used by BGWM back to Explorer.
Filename: "{app}\{#MyAppExeName}"; Parameters: "--release-hotkeys"; Flags: runhidden; RunOnceId: "ReleaseHotkeys"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  LegacyStartupApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  StartupValueName = 'BGWM';

function HasAdminTask(): Boolean;
var
  ResultCode: Integer;
begin
  Result := Exec(ExpandConstant('{sys}\schtasks.exe'), '/query /tn BGWM', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
end;

{ Without administrator rights, a BGWM that has them can only be closed through its task. }
procedure EndAdminTask();
var
  ResultCode: Integer;
begin
  if HasAdminTask() then
  begin
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/end /tn BGWM', '', SW_HIDE,
      ewWaitUntilTerminated, ResultCode);
    Sleep(1000);
  end;
end;

{ Force-close every running BGWM instance (regardless of where it was launched
  from) before files are replaced. Runs without prompting the user. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  NeedsRestart := False;
  { Kill by image name only (no /T): the installer was launched by a bgwm.exe
    process, so terminating the process tree would kill the installer itself. }
  Exec(
    ExpandConstant('{sys}\taskkill.exe'),
    '/F /IM "{#MyAppExeName}"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode);
  { Only if access was denied: ending the task would also close a setup started by BGWM. }
  if ResultCode = 1 then
    EndAdminTask();
  Result := '';
end;

procedure RemoveStartupRegistrationIfInstalled();
var
  Command: String;
begin
  if RegQueryStringValue(HKCU, RunKey, StartupValueName, Command) then
  begin
    if Pos(LowerCase(ExpandConstant('{app}')), LowerCase(Command)) > 0 then
      RegDeleteValue(HKCU, RunKey, StartupValueName);
  end;

  if RegValueExists(HKCU, LegacyStartupApprovedKey, StartupValueName) then
    RegDeleteValue(HKCU, LegacyStartupApprovedKey, StartupValueName);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ResultCode: Integer;
begin
  if (CurUninstallStep = usUninstall) and HasAdminTask() then
  begin
    EndAdminTask();
    { Windows asks for permission to delete the task. }
    ShellExec('runas', ExpandConstant('{app}\{#MyAppExeName}'), '--remove-admin-task', '',
      SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
  if CurUninstallStep = usPostUninstall then
    RemoveStartupRegistrationIfInstalled();
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpFinished then
  begin
    if WizardForm.RunList.Items.Count > 0 then
      WizardForm.RunList.Checked[0] := True;
  end;
end;
