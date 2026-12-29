; Built by build.ps1, which gives AppVersion and Programs.
[Setup]
AppId={{5B0B6E0C-3C1C-4E0B-9D55-0B8B0C7A9B51}
AppName=Shellgate
AppVersion={#AppVersion}
AppPublisher=Shellgate
DefaultDirName={autopf}\Shellgate
DisableProgramGroupPage=yes
DisableDirPage=auto
; Only for this user, so it needs no administrator.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
ChangesEnvironment=yes
CloseApplications=yes
WizardStyle=modern dynamic
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\shellgate-app.exe
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\target\installer
OutputBaseFilename=shellgate-{#AppVersion}-setup

[Languages]
Name: en; MessagesFile: compiler:Default.isl
Name: it; MessagesFile: compiler:Languages\Italian.isl

[CustomMessages]
en.AddToPath=Use the command "shellgate" in any terminal
it.AddToPath=Usa il comando "shellgate" in ogni terminale

[Tasks]
Name: path; Description: {cm:AddToPath}
Name: desktopicon; Description: {cm:CreateDesktopIcon}; Flags: unchecked

[Files]
Source: {#Programs}\shellgate.exe; DestDir: {app}; Flags: ignoreversion
Source: {#Programs}\shellgate-app.exe; DestDir: {app}; Flags: ignoreversion

[Icons]
Name: {autoprograms}\Shellgate; Filename: {app}\shellgate-app.exe
Name: {autodesktop}\Shellgate; Filename: {app}\shellgate-app.exe; Tasks: desktopicon

[Run]
Filename: {app}\shellgate-app.exe; Description: {cm:LaunchProgram,Shellgate}; Flags: nowait postinstall skipifsilent

[UninstallRun]
; WSL would keep starting a program that is gone.
Filename: {app}\shellgate.exe; Parameters: wsl-agent --remove; Flags: runhidden; RunOnceId: WslAgent

[Code]
const
  Environment = 'Environment';

{ Touches only the folder of the program, and keeps variables such as %USERPROFILE%. }
procedure ChangePath(Add: Boolean);
var
  Path, App: String;
  Place: Integer;
begin
  App := ExpandConstant('{app}');
  if not RegQueryStringValue(HKCU, Environment, 'Path', Path) then
    Path := '';
  Place := Pos(';' + Uppercase(App) + ';', ';' + Uppercase(Path) + ';');
  if Add = (Place > 0) then
    Exit;
  if not Add then
  begin
    Path := ';' + Path;
    Delete(Path, Place, Length(App) + 1);
    Delete(Path, 1, 1);
  end
  else if (Path = '') or (Path[Length(Path)] = ';') then
    Path := Path + App
  else
    Path := Path + ';' + App;
  RegWriteExpandStringValue(HKCU, Environment, 'Path', Path);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    ChangePath(WizardIsTaskSelected('path'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    ChangePath(False);
end;
