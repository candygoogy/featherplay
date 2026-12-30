; Per-user installer, built by build-installer.sh with Inno Setup 6.7.4.
; Inno owns the registration, shortcuts and uninstall log. Switch the player
; first so a failed update can never leave a gap at the installed path.

#if Ver != 0x06070400
  #error Build with Inno Setup 6.7.4. The helper call uses its 32-bit script host.
#endif
#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z (build-installer.sh reads it from Cargo).
#endif
#ifndef ExeFile
  #error Pass /DExeFile=<path to the release featherplay.exe>.
#endif
; The folder where apps/featherplay/build.rs put featherplay.ico (the exe's icon) and the
; wizard images installer-{small,panel}{,-light}.png: its OUT_DIR.
#ifndef ArtDir
  #error Pass /DArtDir=<the featherplay build script's OUT_DIR>.
#endif
#ifndef OutputDir
  #define OutputDir "..\..\target\installer"
#endif
#ifndef CleanupFile
  #error Pass /DCleanupFile=<path to the release featherplay-cleanup.exe>.
#endif
#ifdef CredService
  #error This installer cannot redirect sign-out. Use only a disposable Windows account for tests.
#endif
#define StageName "F2D85B2D-D1BB-4404-AA87-B6D35D0F5283.new"
#define PlayerHash GetSHA256OfFile(ExeFile)
#define HelperHash GetSHA256OfFile(CleanupFile)
#define PlayerBytes FileSize(ExeFile)
#define OtherBytes FileSize(CleanupFile) + FileSize("..\..\LICENSE") + FileSize("..\..\THIRD_PARTY.md")

; The exe's architecture: x64 (the default) or arm64. Both setups share the AppId, so either
; one installs over the other in place. The x64 setup also installs on ARM64 Windows 11,
; which runs it under emulation: 0.1.0 users there update through it, and its asset name
; stays featherplay-setup-<version>.exe. The ARM64 setup installs only on ARM64.
#ifndef Arch
  #define Arch "x64"
#endif
#if Arch == "x64"
  #define ArchAllowed "x64compatible"
  #define SetupSuffix ""
#elif Arch == "arm64"
  #define ArchAllowed "arm64"
  #define SetupSuffix "-arm64"
#else
  #error Arch must be x64 or arm64.
#endif

#define AppName "featherplay"
; crates/platform/src/common/identity.rs: AUMID.
#define AppUserModelId "featherplay.featherplay"

[Setup]
; Never change the AppId: upgrades find the installed copy by it.
AppId={{F2D85B2D-D1BB-4404-AA87-B6D35D0F5283}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=candygoogy
AppPublisherURL=https://github.com/candygoogy/featherplay
AppSupportURL=https://github.com/candygoogy/featherplay/issues
AppUpdatesURL=https://github.com/candygoogy/featherplay/releases
AppCopyright=Copyright (c) candygoogy. MIT licence.
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} setup
VersionInfoOriginalFileName=featherplay-setup-{#AppVersion}{#SetupSuffix}.exe

; Per user, no admin prompt, and no way to ask for one.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#AppName}
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchAllowed}
; The program people start is 64-bit, like the player. It only unpacks and starts Setup itself,
; which stays 32-bit, as does the uninstaller: [Code] runs as before. The ARM64 setup keeps the
; 32-bit one, as Windows 10 on ARM runs no x64 programs.
#if Arch == "x64"
UseSetupLdr=x64
#endif
MinVersion=10.0

; A short wizard: the shortcuts choice, the progress, and the finish page with "Launch".
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
; Use the Windows display language even on upgrades from English-only setup.
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
UsePreviousLanguage=no
WizardStyle=modern dynamic
SetupIconFile={#ArtDir}\featherplay.ico
; The light logo (a crimson ring round the play) on a light wizard, the dark one on dark.
WizardSmallImageFile={#ArtDir}\installer-small-light.png
WizardSmallImageFileDynamicDark={#ArtDir}\installer-small.png
WizardImageFile={#ArtDir}\installer-panel-light.png
WizardImageFileDynamicDark={#ArtDir}\installer-panel.png
WizardImageStretch=no

; Only our helper closes the registered player. Never close another copy or
; an unrelated program with a document or shortcut open in this directory.
CloseApplications=no
RestartApplications=no
; The player is extracted by code. Count it for both disk space and Apps.
ExtraDiskSpaceRequired={#PlayerBytes}
UninstallDisplaySize={#PlayerBytes + OtherBytes}
CreateUninstallRegKey=CheckPayload
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\featherplay.exe

OutputDir={#OutputDir}
OutputBaseFilename=featherplay-setup-{#AppVersion}{#SetupSuffix}
Compression=lzma2/max
SolidCompression=yes

[Languages]
; Official wizard translations shipped with the pinned compiler. Keep English
; first for unmatched languages. The player's own catalogues are independent.
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ar"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "hy"; MessagesFile: "compiler:Languages\Armenian.isl"
Name: "ptBR"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "bg"; MessagesFile: "compiler:Languages\Bulgarian.isl"
Name: "ca"; MessagesFile: "compiler:Languages\Catalan.isl"
Name: "co"; MessagesFile: "compiler:Languages\Corsican.isl"
Name: "cs"; MessagesFile: "compiler:Languages\Czech.isl"
Name: "da"; MessagesFile: "compiler:Languages\Danish.isl"
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"
Name: "fi"; MessagesFile: "compiler:Languages\Finnish.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "he"; MessagesFile: "compiler:Languages\Hebrew.isl"
Name: "hu"; MessagesFile: "compiler:Languages\Hungarian.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "nb"; MessagesFile: "compiler:Languages\Norwegian.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "pt"; MessagesFile: "compiler:Languages\Portuguese.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "sk"; MessagesFile: "compiler:Languages\Slovak.isl"
Name: "sl"; MessagesFile: "compiler:Languages\Slovenian.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "sv"; MessagesFile: "compiler:Languages\Swedish.isl"
Name: "ta"; MessagesFile: "compiler:Languages\Tamil.isl"
Name: "th"; MessagesFile: "compiler:Languages\Thai.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#ExeFile}"; DestName: "featherplay.exe"; Flags: dontcopy
Source: "{#CleanupFile}"; DestDir: "{app}"; DestName: "featherplay-cleanup.exe"; Flags: ignoreversion
; Ship featherplay's licence and third-party notices as .txt so a double click opens them.
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\THIRD_PARTY.md"; DestDir: "{app}"; DestName: "THIRD_PARTY.txt"; Flags: ignoreversion

[Icons]
; Directly in the Start menu's Programs folder, where the app itself looks for it
; (identity.rs: SHORTCUT_FILE), so it doesn't make a second one.
Name: "{userprograms}\{#AppName}"; Filename: "{app}\featherplay.exe"; WorkingDir: "{app}"; Comment: "featherplay music player"; AppUserModelID: "{#AppUserModelId}"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\featherplay.exe"; WorkingDir: "{app}"; Comment: "featherplay music player"; AppUserModelID: "{#AppUserModelId}"; Tasks: desktopicon

[Registry]
; The featherplay:// link handler, for this user: a join link a friend sent opens featherplay,
; which asks "Join <host>'s room?" first. uninsdeletekey removes the whole key on uninstall.
Root: HKCU; Subkey: "Software\Classes\featherplay"; ValueType: string; ValueName: ""; ValueData: "URL:featherplay link"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\featherplay"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\featherplay\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\featherplay.exe"",0"
Root: HKCU; Subkey: "Software\Classes\featherplay\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\featherplay.exe"" ""%1"""

[Run]
Filename: "{app}\featherplay.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\featherplay.exe"
Type: files; Name: "{app}\{#StageName}"
Type: dirifempty; Name: "{app}"

[Code]
const
  AppsKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{F2D85B2D-D1BB-4404-AA87-B6D35D0F5283}_is1';
  SetupLock = 'Local\featherplay-setup';
  RemoveLock = 'Local\featherplay-uninstall';

// Setup and uninstall run as 32-bit programs in Inno 6.7.4. Keep a handle
// to the helper we started, so a damaged program cannot hang removal forever.
type
  TStartupInfo = record
    Size: DWORD;
    Reserved: array[1..16] of DWORD;
  end;
  TProcessInfo = record
    Process, Thread: THandle;
    Pid, Tid: DWORD;
  end;

var
  Gate: THandle;

function SetHandleInformation(Handle: THandle; Mask, Flags: DWORD): BOOL;
  external 'SetHandleInformation@kernel32.dll stdcall';
function CreateMutexW(Attrs: THandle; Owner: BOOL; Name: String): THandle;
  external 'CreateMutexW@kernel32.dll stdcall';
function CreateProcessW(Application, Command: String; ProcAttrs, ThreadAttrs: DWORD;
  Inherit: BOOL; Flags, Environment: DWORD; WorkDir: String;
  var Startup: TStartupInfo; var Info: TProcessInfo): BOOL;
  external 'CreateProcessW@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function GetExitCodeProcess(Handle: THandle; var Code: DWORD): BOOL;
  external 'GetExitCodeProcess@kernel32.dll stdcall';
function TerminateProcess(Handle: THandle; Code: UINT): BOOL;
  external 'TerminateProcess@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function CreateFileW(Path: String; Access, Share: DWORD; Attrs: THandle; Creation, Flags: DWORD; Template: THandle): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function MoveFileExW(Source, Dest: String; Flags: DWORD): BOOL;
  external 'MoveFileExW@kernel32.dll stdcall';
function GetFileAttributesW(Path: String): DWORD;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function GetFinalPathNameByHandleW(Handle: THandle; Buffer: String; Capacity, Flags: DWORD): DWORD;
  external 'GetFinalPathNameByHandleW@kernel32.dll stdcall';

function RunHelper(const Helper, Args: String): DWORD;
var
  Startup: TStartupInfo;
  Info: TProcessInfo;
  Code: DWORD;
begin
  Result := 1;
  Startup.Size := SizeOf(Startup);
  // Keep the gate until the helper exits, even if its parent is killed.
  if not SetHandleInformation(Gate, 1, 1) then Exit; // HANDLE_FLAG_INHERIT
  try
    if not CreateProcessW(Helper, '"' + Helper + '" ' + Args, 0, 0, True, 0, 0,
      ExpandConstant('{sys}'), Startup, Info) then Exit;
  finally
    SetHandleInformation(Gate, 1, 0);
  end;
  CloseHandle(Info.Thread);
  try
    if WaitForSingleObject(Info.Process, 120000) <> 0 then begin
      TerminateProcess(Info.Process, 1);
      WaitForSingleObject(Info.Process, 5000);
      Exit;
    end;
    if GetExitCodeProcess(Info.Process, Code) then Result := Code;
  finally
    CloseHandle(Info.Process);
  end;
end;

function Matches(const Path, Hash: String): Boolean;
begin
  Result := FileExists(Path) and ((GetFileAttributesW(Path) and $400) = 0)
    and (CompareText(GetSHA256OfFile(Path), Hash) = 0);
end;

function CheckPayload(): Boolean;
begin
  Result := Matches(ExpandConstant('{app}\featherplay-cleanup.exe'), '{#HelperHash}')
    and Matches(ExpandConstant('{app}\LICENSE.txt'), '{#GetSHA256OfFile("..\..\LICENSE")}')
    and Matches(ExpandConstant('{app}\THIRD_PARTY.txt'), '{#GetSHA256OfFile("..\..\THIRD_PARTY.md")}');
  if not Result then RaiseException(SetupMessage(msgSourceIsCorrupted));
end;

function Relaunch(): Boolean;
var
  I: Integer;
begin
  Result := False;
  if not WizardSilent then
    Exit;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/RELAUNCH') = 0 then begin
      Result := True;
      Exit;
    end;
end;

var
  Previous, Player, Stage: String;
  NewDirectory, Fresh, Staged, Switched, Finished: Boolean;

// Keep the handle open for the life of this process. The local markers
// tell the player and helper which operation is in progress.
function TakeGate(): Boolean;
var
  Name: String;
  Error: Integer;
begin
  Name := 'Global\featherplay-maintenance-' +
    Lowercase(GetSHA256OfUnicodeString(ExpandConstant('{localappdata}')));
  Gate := CreateMutexW(0, False, Name);
  Error := DLLGetLastError;
  Result := (Gate <> 0) and (Error <> 183);
  if Result then begin
    Log('Acquired the featherplay maintenance lock.');
  end else begin
    if Gate <> 0 then CloseHandle(Gate);
    SuppressibleMsgBox(SetupMessage(msgSetupAlreadyRunning), mbError, MB_OK, IDOK);
  end;
end;

function InitializeSetup(): Boolean;
begin
  Result := TakeGate();
  if not Result then Exit;
  CreateMutex(SetupLock);
  RegQueryStringValue(HKCU, AppsKey, 'InstallLocation', Previous);
end;

function InitializeUninstall(): Boolean;
begin
  Result := TakeGate();
end;

procedure RequireSpace(const Dir: String; Bytes: Int64);
var
  Free, Total: Int64;
begin
  if GetSpaceOnDisk64(Dir, Free, Total) and (Free < Bytes) then
    RaiseException(SetupMessage(msgDiskSpaceWarningTitle) + #13#10 + Dir);
end;

procedure RemoveRuntime(const Name: String);
var
  Path: String;
begin
  Path := ExpandConstant('{app}\') + Name;
  if (GetFileAttributesW(Path) and $400) = 0 then DeleteFile(Path);
end;

// Inno replaces the uninstaller and writes its log after creating shortcuts.
// A rollback at that point deletes the new shortcuts, even on an upgrade.
procedure CheckUninstallFile(const Path: String; Access, Share: DWORD);
var
  I, Error: Integer;
  Handle: THandle;
begin
  for I := 0 to 15 do begin
    if not FileExists(Path) then Exit;
    Handle := CreateFileW(Path, Access, Share, 0, 3, 0, 0); // OPEN_EXISTING
    if Handle <> THandle(-1) then begin
      CloseHandle(Handle);
      Exit;
    end;
    Error := DLLGetLastError;
    if I < 15 then Sleep(200);
  end;
  RaiseException(Path + #13#10 + SysErrorMessage(Error));
end;

procedure CheckUninstallFiles();
var
  Path: String;
begin
  if not RegQueryStringValue(HKCU, AppsKey, 'UninstallString', Path) then Exit;
  Path := RemoveQuotes(Path);
  CheckUninstallFile(Path, $10000, 7); // DELETE with full sharing for rename
  CheckUninstallFile(ChangeFileExt(Path, '.dat'), $C0000000, 0); // exclusive read/write
end;

function Within(const Dir, Root: String): Boolean;
begin
  Result := CompareText(Copy(AddBackslash(Dir), 1, Length(Root) + 1), AddBackslash(Root)) = 0;
end;

// Resolve junctions in the existing prefix without creating the destination.
function Resolved(Dir: String): String;
var
  Handle: THandle;
  Error: Integer;
  Count: DWORD;
  Parent, Tail, Buffer: String;
begin
  Tail := '';
  while True do begin
    Handle := CreateFileW(Dir, 0, 7, 0, 3, $02000000, 0); // FILE_FLAG_BACKUP_SEMANTICS
    if Handle <> THandle(-1) then Break;
    Error := DLLGetLastError;
    Parent := ExtractFileDir(Dir);
    if ((Error <> 2) and (Error <> 3)) or (Parent = Dir) or (Parent = '') or
      (GetFileAttributesW(Dir) <> $FFFFFFFF) then
      RaiseException(Dir + #13#10 + SysErrorMessage(Error));
    Tail := '\' + ExtractFileName(Dir) + Tail;
    Dir := Parent;
  end;
  try
    SetLength(Buffer, 32768);
    Count := GetFinalPathNameByHandleW(Handle, Buffer, Length(Buffer), 0);
    if (Count = 0) or (Count >= 32768) then
      RaiseException(Dir + #13#10 + SysErrorMessage(DLLGetLastError));
    Result := RemoveBackslashUnlessRoot(Copy(Buffer, 1, Count)) + Tail;
  finally
    CloseHandle(Handle);
  end;
end;

function InProfile(const App: String): Boolean;
var
  Cache, Settings, Actual: String;
begin
  Cache := ExpandConstant('{localappdata}\featherplay');
  Settings := ExpandConstant('{userappdata}\featherplay');
  Result := Within(App, Cache) or Within(App, Settings);
  if Result then Exit;
  Actual := Resolved(App);
  Result := Within(Actual, Resolved(Cache)) or Within(Actual, Resolved(Settings));
end;

procedure CheckDestination(const App: String);
var
  Path: String;
  I, Error: Integer;
  Names: TArrayOfString;
  Stream: TFileStream;
  Header: AnsiString;
begin
  // Inno 6.7.4 writes a 64-byte ID, then the null-terminated ASCII AppId.
  Path := AddBackslash(App) + 'unins000.dat';
  if FileExists(Path) then begin
    Stream := TFileStream.Create(Path, fmOpenRead or fmShareDenyNone);
    try
      SetLength(Header, 103);
      if (Stream.Read(Header, 103) = 103) and
        (Pos('Inno Setup Uninstall Log (b) 64-bit' + #0, String(Header)) = 1) and
        (Copy(String(Header), 65, 39) = '{F2D85B2D-D1BB-4404-AA87-B6D35D0F5283}' + #0) then Exit;
    finally
      Stream.Free;
    end;
  end;
  if InProfile(App) then
    RaiseException(App + #13#10 + 'Choose a folder outside the featherplay data folders.');
  if CompareText(App, ExpandConstant('{localappdata}\Programs\featherplay')) = 0 then Exit;
  Names := ['featherplay.exe', 'featherplay-cleanup.exe', 'LICENSE.txt', 'THIRD_PARTY.txt'];
  for I := 0 to GetArrayLength(Names) - 1 do begin
    Path := AddBackslash(App) + Names[I];
    if GetFileAttributesW(Path) <> $FFFFFFFF then
      RaiseException(Path + #13#10 + SetupMessage(msgFileExists2) + #13#10 + SetupMessage(msgSetupAborted));
    Error := DLLGetLastError;
    if (Error <> 2) and (Error <> 3) then RaiseException(Path + #13#10 + SysErrorMessage(Error));
  end;
end;

procedure SwitchPlayer();
var
  App, Temp, Source, Helper, VersionText: String;
  Version: Int64;
  Registered, Updating: Boolean;
  I, Error: Integer;
begin
  App := ExpandConstant('{app}');
  Temp := ExpandConstant('{tmp}');
  Player := AddBackslash(App) + 'featherplay.exe';
  Registered := (Previous <> '') and (CompareText(AddBackslash(Previous), AddBackslash(App)) = 0);
  if not Registered then CheckDestination(App);
  // An interrupted update can leave the default player without its Apps key.
  // Never direct the helper at a different copy for a custom /DIR.
  Updating := Registered or ((Previous = '') and FileExists(Player) and
    (CompareText(App, ExpandConstant('{localappdata}\Programs\featherplay')) = 0));
  if Updating then Previous := App;
  Fresh := not Updating and not FileExists(Player);
  RequireSpace(Temp, {#PlayerBytes + FileSize(CleanupFile)});
  ExtractTemporaryFile('featherplay.exe');
  Source := AddBackslash(Temp) + 'featherplay.exe';
  if not Matches(Source, '{#PlayerHash}') then RaiseException(SetupMessage(msgSourceIsCorrupted));
  if Updating then begin
    ExtractTemporaryFile('featherplay-cleanup.exe');
    Helper := AddBackslash(Temp) + 'featherplay-cleanup.exe';
    if not Matches(Helper, '{#HelperHash}') then RaiseException(SetupMessage(msgSourceIsCorrupted));
  end;

  NewDirectory := not DirExists(App);
  if NewDirectory and not ForceDirectories(App) then
    RaiseException(FmtMessage(SetupMessage(msgErrorCreatingDir), [App]));
  Stage := AddBackslash(App) + '{#StageName}';
  // A killed setup may have left this name behind. Never copy through a link.
  if FileExists(Stage) and not DeleteFile(Stage) then
    RaiseException(SetupMessage(msgErrorCopying) + #13#10 + Stage);
  RequireSpace(App, {#PlayerBytes + OtherBytes} + 4194304);
  if not CopyFile(Source, Stage, True) then
    RaiseException(SetupMessage(msgErrorCopying) + #13#10 + Stage);
  Staged := True;
  if not Matches(Stage, '{#PlayerHash}') then RaiseException(SetupMessage(msgSourceIsCorrupted));
  if Registered then CheckUninstallFiles();
  if Updating and (RunHelper(Helper, '--close-installed={#AppVersion}') <> 0) then
    RaiseException(SetupMessage(msgErrorCloseApplications) + #13#10 + SetupMessage(msgSetupAborted));

  // Same directory, REPLACE_EXISTING | WRITE_THROUGH, never COPY_ALLOWED.
  // A sharing violation leaves the installed executable under its old name.
  for I := 0 to 15 do begin
    if I > 0 then Sleep(200);
    if not Matches(Stage, '{#PlayerHash}') then RaiseException(SetupMessage(msgSourceIsCorrupted));
    RequireSpace(App, {#OtherBytes} + 4194304);
    if MoveFileExW(Stage, Player, 9) then begin
      Switched := True;
      Break;
    end;
    Error := DLLGetLastError;
    if (Error <> 5) and (Error <> 32) and (Error <> 33) then Break;
  end;
  if not Switched then RaiseException(Player + #13#10 + SysErrorMessage(Error));
  // Versions 0.1.2 through 0.11.1 installed the VC++ runtime beside the player.
  if Registered and RegQueryStringValue(HKCU, AppsKey, 'DisplayVersion', VersionText)
    and StrToVersion(VersionText, Version)
    and (ComparePackedVersion(Version, PackVersionComponents(0, 1, 2, 0)) >= 0)
    and (ComparePackedVersion(Version, PackVersionComponents(0, 11, 1, 0)) <= 0) then begin
    RemoveRuntime('msvcp140.dll');
    RemoveRuntime('vcruntime140.dll');
    RemoveRuntime('vcruntime140_1.dll');
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // Inno treats an exception here as fatal, before it touches any live file.
  if CurStep = ssInstall then begin
    try
      SwitchPlayer();
    except
      Log(GetExceptionMessage);
      SuppressibleMsgBox(GetExceptionMessage, mbError, MB_OK, IDOK);
      Abort;
    end;
  end;
  if CurStep = ssPostInstall then Finished := True;
end;

procedure DeinitializeSetup();
var
  Code: Integer;
begin
  if Staged and not Switched then DeleteFile(Stage);
  if not Finished and Fresh and Switched and Matches(Player, '{#PlayerHash}') then
    DeleteFile(Player);
  if not Finished and NewDirectory then RemoveDir(ExtractFileDir(Player));
  // One route for successful installs, refusals and late failures. A launch
  // by hand or a plain silent setup never gets a second launch here.
  if Relaunch() and (Finished or (Previous <> '')) then begin
    if not Finished then Player := AddBackslash(Previous) + 'featherplay.exe';
    if FileExists(Player) and not ShellExec('', Player, '', '', SW_SHOWNORMAL, ewNoWait, Code) then
      Log('Starting featherplay failed: ' + SysErrorMessage(Code));
  end;
end;

function Redirected(const Path: String): Boolean;
var
  Attr: DWORD;
begin
  Attr := GetFileAttributesW(Path);
  Result := (Attr <> $FFFFFFFF) and ((Attr and $400) <> 0);
end;

procedure LogRedirect(const Root: String);
begin
  if Redirected(Root) then Log('Keeping the target of the redirected folder ' + Root);
end;

procedure RemoveEmptyParents(const Root: String);
var
  Dir, Parent: String;
begin
  Dir := ExtractFileDir(ExpandConstant('{app}'));
  if not Within(Dir, Root) then Exit;
  // Validate the entire route before deleting even the innermost parent.
  // An unreadable path returns INVALID_FILE_ATTRIBUTES, also with bit $400.
  Parent := Dir;
  while True do begin
    if (GetFileAttributesW(Parent) and $400) <> 0 then Exit;
    if CompareText(Parent, Root) = 0 then Break;
    Parent := ExtractFileDir(Parent);
  end;
  while RemoveDir(Dir) and (CompareText(Dir, Root) <> 0) do
    Dir := ExtractFileDir(Dir);
end;

// Older versions allowed installation inside a data folder. The helper
// preserves that nested program folder, including its unknown neighbours.
procedure ReportLeftovers();
var
  App, Notice: String;
  Entry: TFindRec;
begin
  App := ExpandConstant('{app}');
  if not DirExists(App) or not InProfile(App) then Exit;
  if not FindFirst(AddBackslash(App) + '*', Entry) then Exit;
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
        Notice := 'Files remain in ' + App;
        Log(Notice);
        if not UninstallSilent then SuppressibleMsgBox(Notice, mbInformation, MB_OK, IDOK);
        Exit;
      end;
    until not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
end;

procedure RemoveShortcut(const Link: String);
var
  I: Integer;
begin
  for I := 1 to 10 do begin
    if not FileExists(Link) or DeleteFile(Link) then Break;
    Sleep(200);
  end;
end;

var
  DesktopSelected: Boolean;

procedure CurUninstallStepChanged(CurStep: TUninstallStep);
var
  Helper, Tasks, Reason: String;
  Code: DWORD;
begin
  if CurStep = usUninstall then begin
    CreateMutex(RemoveLock);
    // Remember the optional shortcut before Inno removes the Apps entry.
    DesktopSelected := RegQueryStringValue(HKCU, AppsKey, 'Inno Setup: Selected Tasks', Tasks)
      and (Pos(',desktopicon,', ',' + Lowercase(Tasks) + ',') > 0);
    LogRedirect(ExpandConstant('{localappdata}\featherplay'));
    LogRedirect(ExpandConstant('{userappdata}\featherplay'));
    Helper := ExpandConstant('{app}\featherplay-cleanup.exe');
    // Stable across upgrades. Only this reply confirms removal and sign-out.
    Code := RunHelper(Helper, '--uninstall-cleanup');
    Log('featherplay-cleanup exit code: ' + IntToStr(Code));
    if Code <> 73 then begin
      case Code of
        71: Reason := 'Removal did not start. Close featherplay and any open files, then try again.';
        72: Reason := 'Removal stopped partway. Some files or your sign-in may remain. Try removing featherplay again.';
      else
        Reason := 'Could not confirm removal. Run featherplay setup again to repair it, then try removing it again.';
      end;
      SuppressibleMsgBox(Reason, mbError, MB_OK, IDOK);
      Abort;
    end;
  end else if CurStep = usPostUninstall then begin
    RemoveShortcut(ExpandConstant('{userprograms}\featherplay.lnk'));
    if DesktopSelected then RemoveShortcut(ExpandConstant('{userdesktop}\featherplay.lnk'));
    RemoveEmptyParents(ExpandConstant('{localappdata}\featherplay'));
    RemoveEmptyParents(ExpandConstant('{userappdata}\featherplay'));
  end else if CurStep = usDone then ReportLeftovers();
end;
