# Prepare disposable copies in the hosted build checkout after packaging the
# unmodified installer. The release workflow never calls this script.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_WORKFLOW -ne 'Windows installer' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or $env:GITHUB_REPOSITORY -ne 'candygoogy/featherplay') {
    throw 'Only the disposable Windows installer build may instrument the sources'
}

function Replace-Once([string]$Source, [string]$Anchor, [string]$Replacement) {
    $pos = $Source.IndexOf($Anchor, [StringComparison]::Ordinal)
    if ($pos -lt 0 -or $pos -ne $Source.LastIndexOf($Anchor, [StringComparison]::Ordinal)) {
        throw "Expected one test insertion point at $Anchor"
    }
    $Source.Replace($Anchor, $Replacement)
}

# Both contenders stop at the acquire instruction. Every admitted process
# then stays inside the critical section until the test permits it to leave.
$barrier = @'
procedure TestBarrier(const Marker, Release: String);
var
  Folder, Side: String;
  I: Integer;
begin
  Folder := GetEnv('INSTALLER_TEST_BARRIER');
  if Folder = '' then Exit;
  Folder := AddBackslash(Folder);
  Side := GetEnv('INSTALLER_TEST_SIDE');
  if not SaveStringToFile(Folder + Side + Marker, '1', False) then Abort;
  for I := 1 to 3000 do begin
    if FileExists(Folder + 'stop') then Abort;
    if FileExists(Folder + Release) then Exit;
    Sleep(20);
  end;
  Abort;
end;

'@
$scriptPath = Join-Path $PSScriptRoot 'featherplay.iss'
$scriptText = [IO.File]::ReadAllText($scriptPath).Replace("`r`n", "`n")
$ready = "TestBarrier('.ready', 'go');"
$won = "TestBarrier('.won', 'finish');"
if ($scriptText.Contains('Gate := CreateMutexW')) {
    $anchor = 'function TakeGate'
    $scriptText = Replace-Once $scriptText $anchor ($barrier + $anchor)
    $anchor = '  Gate := CreateMutexW(0, False, Name);'
    $scriptText = Replace-Once $scriptText $anchor "  $ready`n$anchor"
    $anchor = "  Result := (Gate <> 0) and (Error <> 183);`n  if Result then begin"
    $scriptText = Replace-Once $scriptText $anchor "$anchor`n    $won"
} else {
    # The split check and creation in the previous installer are separate
    # instructions. Pause after the check to reproduce the lost race.
    $anchor = 'function InitializeSetup()'
    $scriptText = Replace-Once $scriptText $anchor ($barrier + $anchor)
    $anchor = '  if Result then CreateMutex(SetupLock);'
    $scriptText = Replace-Once $scriptText $anchor "  if Result then begin`n    $ready`n    CreateMutex(SetupLock);`n    $won`n  end;"
    $anchor = '    CreateMutex(RemoveLock);'
    $scriptText = Replace-Once $scriptText $anchor "    $ready`n$anchor`n    $won"
}
[IO.File]::WriteAllText($scriptPath, $scriptText, [Text.UTF8Encoding]::new($true))

# Exercise the real session write, window and exit status. Only the player
# started with the marker path delays its final save.
$controller = Join-Path $PSScriptRoot '..\..\crates\controller\src\controller.rs'
$source = [IO.File]::ReadAllText($controller).Replace("`r`n", "`n")
$anchor = "        self.together_fill_last(left_by).await;`n        self.persist_now();"
$delayed = @'
        self.together_fill_last(left_by).await;
        if let Some(marker) = std::env::var_os("INSTALLER_TEST_SAVE") {
            std::thread::sleep(std::time::Duration::from_secs(11));
            self.persist_now();
            std::fs::write(marker, b"saved").unwrap();
        } else {
            self.persist_now();
        }
'@
[IO.File]::WriteAllText($controller, (Replace-Once $source $anchor $delayed))

# Stop after the real removal preflight and before the first deletion. Keep
# the helper alive while the test ends only the process that launched it.
$cleanup = Join-Path $PSScriptRoot '..\..\crates\platform\src\windows\installer\cleanup.rs'
$source = [IO.File]::ReadAllText($cleanup).Replace("`r`n", "`n")
$anchor = '    *failure = UninstallError::Partial;'
$pause = @'
    if let Some(dir) = std::env::var_os("INSTALLER_TEST_REMOVAL") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("pid"), std::process::id().to_string()).unwrap();
        std::fs::rename(dir.join("pid"), dir.join("ready")).unwrap();
        let finish = dir.join("finish");
        for _ in 0..3000 {
            if finish.exists() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !finish.exists() { return Err("test barrier timed out".into()); }
    }
    *failure = UninstallError::Partial;
'@
[IO.File]::WriteAllText($cleanup, (Replace-Once $source $anchor $pause))
