[Setup]
AppId=zzzgydi.verge
AppName=Verge
AppVersion={#VergeVersion}
AppPublisher=Verge contributors
VersionInfoCompany=Verge contributors
VersionInfoDescription=Verge Setup
VersionInfoProductName=Verge
VersionInfoProductVersion={#VergeNumericVersion}
VersionInfoProductTextVersion={#VergeVersion}
VersionInfoVersion={#VergeNumericVersion}
VersionInfoOriginalFileName={#VergeName}-setup.exe
AppPublisherURL=https://github.com/zzzgydi/verge
DefaultDirName={localappdata}\Programs\Verge
PrivilegesRequired=lowest
ArchitecturesAllowed={#VergeArch}
ArchitecturesInstallIn64BitMode={#VergeArch}
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\verge-gpui.exe
Compression=lzma2
SolidCompression=yes
RestartApplications=no
OutputDir={#VergeDist}
OutputBaseFilename={#VergeName}-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
; The application requests elevation separately if the user enables the helper.
Source: "{#VergeStage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Verge"; Filename: "{app}\verge-gpui.exe"
Name: "{userdesktop}\Verge"; Filename: "{app}\verge-gpui.exe"; Tasks: desktopicon

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command, Exe, QuotedExe: String;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
  if not RegQueryStringValue(HKCU, RunKey, 'Verge', Command) then
    Exit;

  { A portable copy or a different installation can own the same value. }
  Exe := ExpandConstant('{app}\verge-gpui.exe');
  QuotedExe := '"' + Exe + '"';
  Command := Trim(Command);
  if (CompareText(Command, Exe) = 0) or (CompareText(Command, QuotedExe) = 0) or
     (CompareText(Command, Exe + ' --daemon') = 0) or
     (CompareText(Command, QuotedExe + ' --daemon') = 0) then
  begin
    if RegDeleteValue(HKCU, RunKey, 'Verge') then
    begin
      if RegValueExists(HKCU, ApprovedKey, 'Verge') then
        if not RegDeleteValue(HKCU, ApprovedKey, 'Verge') then
          Log('Could not remove Verge startup approval');
    end
    else
      Log('Could not remove Verge startup command');
  end;
end;
