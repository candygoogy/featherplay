; A real uninstall log with an unrelated AppId and a licence of its own.
; Used only in the hosted test of an already occupied custom destination.
[Setup]
AppId=installer-test-neighbour
AppName=Installer test neighbour
AppVersion=1.0
DefaultDirName={localappdata}\Programs\Installer test neighbour
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible or arm64
ArchitecturesInstallIn64BitMode=x64compatible or arm64
CreateUninstallRegKey=no
OutputDir=..\..\target\installer\gate
OutputBaseFilename=other

[Files]
Source: "other-program.iss"; DestDir: "{app}"; DestName: "LICENSE.txt"
