; LetsChat per-user Windows installer.
; Build with scripts\package-installer.ps1 so SourceDir always points at the
; already security-validated unified runtime package.

#ifndef SourceDir
  #define SourceDir "..\release\LetsChat-Windows-x64"
#endif
#ifndef OutputDir
  #define OutputDir "..\release"
#endif
#ifndef AppVersion
  #define AppVersion "2.0.1"
#endif
#ifndef Edition
  #define Edition "online"
#endif
#define DisplayName "LetsChat"
#define PackageName "LetsChat-Setup-x64"

[Setup]
; Keep the original AppId so upgrading over LetsChat / LANChat Online replaces in place without losing user data.
AppId={{D8430C8E-C155-4D53-A708-73A98ADA144E}
AppName={#DisplayName}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
VersionInfoProductVersion={#AppVersion}
AppPublisher=LetsChat
DefaultDirName={localappdata}\Programs\{#DisplayName}
DefaultGroupName={#DisplayName}
DisableProgramGroupPage=yes
UninstallDisplayName={#DisplayName}
SetupIconFile={#SourceDir}\LANChat.ico
UninstallDisplayIcon={app}\LANChat.ico
Uninstallable=yes
OutputDir={#OutputDir}
OutputBaseFilename={#PackageName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加快捷方式："; Flags: checkedonce

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#DisplayName}"; Filename: "{app}\LANChat.exe"; WorkingDir: "{app}"; IconFilename: "{app}\LANChat.ico"; Comment: "启动 {#DisplayName}"
Name: "{autoprograms}\{#DisplayName}\卸载 {#DisplayName}"; Filename: "{uninstallexe}"; Comment: "卸载 {#DisplayName}"
Name: "{autodesktop}\{#DisplayName}"; Filename: "{app}\LANChat.exe"; WorkingDir: "{app}"; IconFilename: "{app}\LANChat.ico"; Comment: "启动 {#DisplayName}"; Tasks: desktopicon

; Host data is stored under the current user's LocalAppData, outside the installation.
[Run]
Filename: "{app}\LANChat.exe"; Description: "启动 {#DisplayName}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\LANChat.exe"; WorkingDir: "{app}"; Flags: nowait skipifnotsilent; Check: IsLanChatUpdate

[INI]
Filename: "{app}\lan-chat.install"; Section: "Install"; Key: "Edition"; String: "{#Edition}"; Flags: uninsdeleteentry uninsdeletesectionifempty

[Code]
function IsLanChatUpdate: Boolean;
begin
  Result := ExpandConstant('{param:LANCHATUPDATE|0}') = '1';
end;

function ParseVersionPart(var Text: String): Integer;
var
  P: Integer;
  Part: String;
begin
  P := Pos('.', Text);
  if P = 0 then
  begin
    Part := Text;
    Text := '';
  end
  else
  begin
    Part := Copy(Text, 1, P - 1);
    Delete(Text, 1, P);
  end;
  Result := StrToIntDef(Part, 0);
end;

function CompareVersions(Left, Right: String): Integer;
var
  I, L, R: Integer;
begin
  Result := 0;
  for I := 1 to 3 do
  begin
    L := ParseVersionPart(Left);
    R := ParseVersionPart(Right);
    if L < R then begin Result := -1; Exit; end;
    if L > R then begin Result := 1; Exit; end;
  end;
end;

function InstalledVersion: String;
var
  OnlineVer, LanVer: String;
begin
  Result := '';
  OnlineVer := '';
  LanVer := '';
  RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{D8430C8E-C155-4D53-A708-73A98ADA144E}_is1', 'DisplayVersion', OnlineVer);
  RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{B9E987BA-7785-40E1-9D12-2E3C1AC7E1F8}_is1', 'DisplayVersion', LanVer);
  if (OnlineVer <> '') and (LanVer <> '') then
  begin
    if CompareVersions(OnlineVer, LanVer) >= 0 then
      Result := OnlineVer
    else
      Result := LanVer;
  end
  else if OnlineVer <> '' then
    Result := OnlineVer
  else
    Result := LanVer;
end;

function InitializeSetup: Boolean;
var
  Installed: String;
begin
  Result := True;
  Installed := InstalledVersion;
  if (Installed <> '') and (CompareVersions('{#AppVersion}', Installed) < 0) then
  begin
    if IsLanChatUpdate or WizardSilent then
    begin
      Log('Refusing downgrade from ' + Installed + ' to {#AppVersion}');
      Result := False;
    end
    else
      Result := MsgBox('你要安装的版本（{#AppVersion}）比当前已安装的版本（' + Installed +
        '）旧，旧版可能缺少安全修复。' + #13#10 +
        '请先自行备份聊天数据，再确认是否继续。', mbConfirmation, MB_YESNO) = IDYES;
  end;
end;
