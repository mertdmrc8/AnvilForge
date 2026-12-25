; Anvil Forge Windows Kurulum Betiği (Inno Setup 6)
; Varsayılan kurulum yeri: C:\Program Files\AnvilForge (kullanıcı değiştirebilir)

#ifndef MyAppVersion
  #define MyAppVersion "1.10.3"
#endif

#define MyAppName "Anvil Forge"
#define MyAppPublisher "mertdmrc8"
#define MyAppURL "https://github.com/mertdmrc8/AnvilForge"
#define MyAppExeName "AnvilForge.exe"

[Setup]
AppId={{C6D2A819-4F31-4E8B-9A72-5E1B8C40D2F6}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\AnvilForge
DisableDirPage=no
UsePreviousAppDir=yes
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=AnvilForge-Setup-v{#MyAppVersion}
SetupIconFile=anvilforge.ico
UninstallDisplayIcon={app}\anvilforge.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes

[Languages]
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Masaüstünde kısayol oluştur"; GroupDescription: "Ek simgeler:"

[InstallDelete]
Type: files; Name: "{app}\icons\*.ico"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "anvilforge.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "anvilforge.ico"; DestDir: "{app}\icons"; DestName: "anvilforge_v{#MyAppVersion}.ico"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icons\anvilforge_v{#MyAppVersion}.ico"
Name: "{group}\Anvil Forge Kaldır"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icons\anvilforge_v{#MyAppVersion}.ico"; Tasks: desktopicon

[Run]
Filename: "{sys}\ie4uinit.exe"; Parameters: "-ClearIconCache"; Flags: runhidden nowait
Filename: "{sys}\ie4uinit.exe"; Parameters: "-show"; Flags: runhidden nowait
Filename: "{win}\explorer.exe"; Parameters: """{app}\{#MyAppExeName}"""; Description: "{#MyAppName} uygulamasını şimdi başlat"; Flags: nowait postinstall skipifsilent
Filename: "{win}\explorer.exe"; Parameters: """{app}\{#MyAppExeName}"""; Flags: nowait skipifnotsilent; Check: ShouldAutoStart

[Code]
function ShouldAutoStart: Boolean;
var
  I: Integer;
begin
  Result := True;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), '/NOAUTOSTART') = 0 then
    begin
      Result := False;
      Exit;
    end;
  end;
end;
