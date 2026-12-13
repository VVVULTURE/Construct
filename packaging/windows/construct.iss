; Inno Setup script for Construct (Windows 10/11 x64).
; Built by .github/workflows/release.yml:  iscc /DAppVersion=X.Y.Z /DSourceDir=..\..\target\release construct.iss

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif

[Setup]
AppId={{6B0F3C1E-6A57-4B7E-9E5B-3C0A5D2F7C11}
AppName=Construct
AppVersion={#AppVersion}
AppPublisher=Construct contributors
AppPublisherURL=https://github.com/VVVULTURE/Construct
AppSupportURL=https://github.com/VVVULTURE/Construct/issues
DefaultDirName={autopf}\Construct
DefaultGroupName=Construct
UninstallDisplayIcon={app}\construct-app.exe
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=Construct-{#AppVersion}-windows-x64-setup
SetupIconFile=..\icons\construct.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
PrivilegesRequiredOverridesAllowed=dialog
ChangesAssociations=yes
ChangesEnvironment=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "associate"; Description: "Open .construct files with Construct"; GroupDescription: "File types:"
Name: "addtopath"; Description: "Add the 'construct' command-line tool to PATH"; GroupDescription: "Command line:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\construct-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\construct.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\examples\bracket.json"; DestDir: "{app}\examples"; Flags: ignoreversion

[Icons]
Name: "{group}\Construct"; Filename: "{app}\construct-app.exe"
Name: "{group}\Uninstall Construct"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Construct"; Filename: "{app}\construct-app.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.construct"; ValueType: string; ValueName: ""; ValueData: "Construct.Document"; Flags: uninsdeletevalue; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Construct.Document"; ValueType: string; ValueName: ""; ValueData: "Construct document"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Construct.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\construct-app.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Construct.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\construct-app.exe"" ""%1"""; Tasks: associate

[Run]
Filename: "{app}\construct-app.exe"; Description: "{cm:LaunchProgram,Construct}"; Flags: nowait postinstall skipifsilent

[Code]
const EnvKey = 'Environment';
procedure AddToPath(Dir: string);
var Path: string;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then Path := '';
  if Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') = 0 then
  begin
    if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then Path := Path + ';';
    RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path + Dir);
  end;
end;
procedure RemoveFromPath(Dir: string);
var Path: string; P: Integer;
begin
  if RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then
  begin
    P := Pos(';' + Uppercase(Dir), ';' + Uppercase(Path));
    if P > 0 then
    begin
      Delete(Path, P - 1, Length(Dir) + 1);
      if Copy(Path, 1, 1) = ';' then Delete(Path, 1, 1);
      RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path);
    end;
  end;
end;
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then AddToPath(ExpandConstant('{app}'));
end;
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then RemoveFromPath(ExpandConstant('{app}'));
end;
