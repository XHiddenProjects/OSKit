; Windows setup program (.exe). Build:
;   ISCC.exe /DVersion=0.6.0 /DSourceDir=<folder with oskit.exe and base\> /DOutDir=<output folder> /DIconFile=<oskit.ico> oskit.iss
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{B7C0A2D4-5E1F-4A6B-8C39-1D2E3F405A61}
AppName=OSKit
AppVersion={#Version}
AppPublisher=XHiddenProjects
AppPublisherURL=https://github.com/XHiddenProjects/OSKit
AppSupportURL=https://github.com/XHiddenProjects/OSKit/blob/HEAD/SUPPORT.md
DefaultDirName={autopf}\OSKit
DefaultGroupName=OSKit
DisableProgramGroupPage=yes
OutputDir={#OutDir}
OutputBaseFilename=OSKit-{#Version}-windows-x64-setup
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\oskit.exe
LicenseFile={#SourceDir}\LICENSE
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequiredOverridesAllowed=dialog
WizardStyle=modern

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: tools; Description: "Download and install QEMU (virtual machine), LLVM/clang, Go, Zig, Rust and Tor (for the privacy relay) with winget (needs internet, can take several minutes)"

[Files]
Source: "{#SourceDir}\oskit.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; The Linux base files must stay next to oskit.exe.
Source: "{#SourceDir}\base\*"; DestDir: "{app}\base"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{group}\OSKit"; Filename: "{app}\oskit.exe"
Name: "{autodesktop}\OSKit"; Filename: "{app}\oskit.exe"; Tasks: desktopicon

[Run]
; Optional and visible. OSKit itself installs the missing programs with winget and remembers which ones,
; so the uninstaller can remove exactly those again.
Filename: "{app}\oskit.exe"; Parameters: "install-tools"; StatusMsg: "Installing QEMU, LLVM, Go, Zig, Rust and Tor (this can take several minutes)..."; Flags: runhidden waituntilterminated; Tasks: tools
Filename: "{app}\oskit.exe"; Description: "Start OSKit"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\oskit.exe"; Parameters: "remove-tools"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveTools"; Check: RemoveToolsToo

[Code]
var
  RemoveTools: Boolean;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  RemoveTools := False;
  if FileExists(ExpandConstant('{userappdata}\OSKit\installed-tools.txt')) then
    RemoveTools := MsgBox('OSKit installed QEMU and compilers on this computer.' + #13#10 + 'Remove those programs too?', mbConfirmation, MB_YESNO) = IDYES;
end;

function RemoveToolsToo(): Boolean;
begin
  Result := RemoveTools;
end;
