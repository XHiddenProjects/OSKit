; Windows setup program (.exe). Build:
;   ISCC.exe /DVersion=0.2.0 /DSourceDir=<folder with oskit.exe and base\> /DOutDir=<output folder> /DIconFile=<oskit.ico> oskit.iss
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
Filename: "{app}\oskit.exe"; Description: "Start OSKit"; Flags: nowait postinstall skipifsilent
