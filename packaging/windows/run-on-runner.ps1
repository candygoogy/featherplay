#Requires -Version 7.4
<#
.SYNOPSIS
Test the per-user installer on a fresh GitHub-hosted Windows runner only.

.DESCRIPTION
This removes the installed player, its data and its saved sign-in. Refuse even
on a runner if a copy or data already exists. Use only dummy credentials and
a paused, local queue. No Google account, device playback or signing keys.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[0-9a-z.-]+$')]
    [string]$Suite
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not $IsWindows -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:GITHUB_REPOSITORY -ne 'candygoogy/featherplay' -or $env:GITHUB_WORKFLOW -ne 'Windows installer' -or
    $env:RUNNER_ARCH -notin 'X64', 'ARM64' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or
    (Test-Path Env:FEATHERPLAY_HOME)) {
    Write-Host 'Refusing to install or remove featherplay outside the hosted installer workflow.'
    exit 2
}

$arch = $env:RUNNER_ARCH
# The setup digests from each release's SHA256SUMS.txt, also in its winget manifest.
$pins = [ordered]@{
    '0.11.1' = @{
        X64 = '846097128e8fcece2b1ae21c8716ed4a2fc08d99771049ffedcff1397680c8d4'
        ARM64 = '0bd36e401b30f143630f1545e26de0a1905d0150c55e03f056de10fa8c35fa3c'
    }
    '0.12.0' = @{
        X64 = '8a46ea363df07854cf6ee0880240a6ff33c4485bb1fa4aa63c663eea6baf5c6a'
        ARM64 = '9c37cf9a90c2adf796c56c7aa6b746c915d3eaece9b6c751e0e603b67a51fd20'
    }
    '0.13.0' = @{
        X64 = 'b84fdf1bd92436c45c733e11a50983042cf1baec74d7de59e373f8982f507390'
        ARM64 = 'cc74d9bf5a202cfde043dbf75ab5179a298755a98a2af72913fdcf5e16f4e766'
    }
    '0.14.0' = @{
        X64 = '8b507fd7eb1b8821e1f51a29fd81ada033a275d0497cf6c48f30d6fce3c6dede'
        ARM64 = 'eb2ebac1b42768bba5db03710eeb6148aef59cde68985b87bbfa9be4b3cdd459'
    }
}
$check = Join-Path $PSScriptRoot 'check-uninstalled.ps1'
$logs = Join-Path $env:RUNNER_TEMP "installer-logs-$Suite"
$summary = $env:GITHUB_STEP_SUMMARY
$account = 'Essai été'

function Assert-That([bool]$Ok, [string]$What) {
    if (-not $Ok) { throw $What }
    Write-Host "  ok  $What"
}

function Assert-Clean {
    $creds = cmdkey.exe /list
    Assert-That ($LASTEXITCODE -eq 0) 'Credential Manager readable'
    Assert-That (-not ($creds -match '\.featherplay\s*$')) 'no featherplay credentials'
    Assert-That (-not (Test-Path -LiteralPath "$env:USERPROFILE\Desktop\featherplay.lnk")) 'no desktop shortcut'
    & $check | Out-Host
    Assert-That ($LASTEXITCODE -eq 0) 'all removal checks passed'
    Assert-That (-not (Get-Process -Name featherplay -ErrorAction SilentlyContinue)) 'no player left'
}

# Start-Process inherits the caller's environment, including its profile paths.
# Use the new user's own profile for the player, Inno and check-uninstalled.
if ($Suite -eq 'standard') {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    if ([Security.Principal.WindowsPrincipal]::new($id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Assert-Clean
        $null = New-Item -ItemType Directory -Path $logs
        $password = ConvertTo-SecureString ("Aa1!" + [guid]::NewGuid().ToString('N')) -AsPlainText -Force
        $user = New-LocalUser -Name $account -Password $password
        try {
            Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $user
            $credentials = [pscredential]::new(".\$account", $password)
            $child = Start-Process -FilePath (Join-Path $PSHOME 'pwsh.exe') -Credential $credentials `
                -LoadUserProfile -ArgumentList "-NoProfile -File `"$PSCommandPath`" -Suite standard" `
                -RedirectStandardOutput "$logs\standard.log" -RedirectStandardError "$logs\errors.log" -PassThru
            if (-not $child.WaitForExit(360000)) { throw 'Standard user test timed out' }
            Get-Content -LiteralPath "$logs\standard.log", "$logs\errors.log"
            $profileKey = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$($user.SID)"
            $profilePath = Get-ItemPropertyValue -LiteralPath $profileKey -Name ProfileImagePath
            Copy-Item -Path "$profilePath\installer-logs\*.log" -Destination $logs
            Get-Content -LiteralPath "$profilePath\installer-logs\summary.md" >> $summary
            exit $child.ExitCode
        } finally {
            Remove-LocalUser -SID $user.SID
        }
    }
    if ($id.Name -ne "$env:COMPUTERNAME\$account") { throw 'Expected the disposable standard account' }
    $profileKey = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$($id.User)"
    $env:USERPROFILE = Get-ItemPropertyValue -LiteralPath $profileKey -Name ProfileImagePath
    if (-not $env:USERPROFILE.EndsWith("\$account")) { throw 'Unexpected profile folder' }
    $env:LOCALAPPDATA = Join-Path $env:USERPROFILE 'AppData\Local'
    $env:APPDATA = Join-Path $env:USERPROFILE 'AppData\Roaming'
    # A new profile started without Explorer may not have a Desktop yet.
    $null = New-Item -ItemType Directory -Force -Path "$env:USERPROFILE\Desktop"
    $null = [Environment]::GetFolderPath('Programs', 'Create')
    $env:TEMP = $env:TMP = (New-Item -ItemType Directory -Force -Path "$env:LOCALAPPDATA\Temp").FullName
    $logs = Join-Path $env:USERPROFILE 'installer-logs'
    $summary = Join-Path $logs 'summary.md'
}

$defaultApp = Join-Path $env:LOCALAPPDATA 'Programs\featherplay'
$app = $defaultApp
if ($Suite -eq 'long-unicode-shortcut') {
    # Leave space for Inno 6's temporary names.
    $app = Join-Path $env:LOCALAPPDATA ("Programs\" + ('音楽 abcdef\' * 14) + 'featherplay')
}
if ($Suite -eq 'nested') { $app = Join-Path $env:LOCALAPPDATA 'featherplay\installed' }
if ($Suite -eq 'profile-root') { $app = Join-Path $env:LOCALAPPDATA 'featherplay' }
if ($Suite -eq 'unlisted-custom') { $app = Join-Path $env:LOCALAPPDATA 'Programs\Elsewhere\featherplay' }
if ($Suite -eq 'path-225') {
    $base = "$env:LOCALAPPDATA\Programs\"
    $app = $base + ('a' * (225 - $base.Length))
    Assert-That ($app.Length -eq 225) 'destination is exactly 225 UTF-16 code units'
}
if ($Suite -like 'disk-*') {
    # Separate disposable volumes even when the two cases share a runner.
    $letter = if ($Suite -eq 'disk-before') { 'W' } else { 'V' }
    $app = "$($letter):\featherplay"
}
$startLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'featherplay.lnk'
$desktopLink = "$env:USERPROFILE\Desktop\featherplay.lnk"
$exe = "$app\featherplay.exe"
$settings = Join-Path $env:APPDATA 'featherplay'
$cache = Join-Path $env:LOCALAPPDATA 'featherplay'
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{F2D85B2D-D1BB-4404-AA87-B6D35D0F5283}_is1'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$command = 'HKCU:\Software\Classes\featherplay\shell\open\command'
if ($Suite -in 'repair', 'lock-stage') {
    if ((Get-Content -Raw -LiteralPath "$PSScriptRoot\featherplay.iss") -notmatch '(?m)^#define StageName "([a-zA-Z0-9-]+\.new)"') {
        throw 'Missing reserved staging filename'
    }
    $stageName = $Matches[1]
}
$history = "$settings\stats\plays-2023-11.jsonl"
$record = '{"v":1,"id":"test0000002","start":1700000000,"title":"Été","artists":[],"duration":180,"heard":137}'
$historyBytes = [Text.Encoding]::UTF8.GetBytes($record + "`n")
# crates/controller/src/updates/install.rs: SETUP_ARGS adds /RELAUNCH to these.
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'

function Wait-Until([scriptblock]$Done, [string]$What, [int]$Seconds = 20, [int]$PollMs = 200) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (-not (& $Done)) {
        if ($timer.Elapsed.TotalSeconds -ge $Seconds) { throw "Timed out waiting for $What" }
        Start-Sleep -Milliseconds $PollMs
    }
}

$null = New-Item -ItemType Directory -Path $logs
$downloads = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP "Install test 音楽 $Suite")).FullName
"| Test ($arch) | Result |`n|---|---|" >> $summary

function Get-VerifiedFile($Url, $Path, $Hash) {
    if (-not (Test-Path -LiteralPath $Path)) {
        Invoke-WebRequest -Uri $Url -OutFile $Path -MaximumRetryCount 2 -ConnectionTimeoutSeconds 30 -OperationTimeoutSeconds 90
    }
    Assert-That ((Get-FileHash -LiteralPath $Path).Hash -eq $Hash) "SHA-256 of $([IO.Path]::GetFileName($Path))"
    $Path
}

$artifact = Join-Path $PSScriptRoot 'candidate'
$suffix = if ($arch -eq 'ARM64') { '-arm64' } else { '' }
$setup = @(Get-ChildItem -LiteralPath $artifact -Filter '*.exe')
if ($setup.Count -ne 1 -or $setup[0].Name -notmatch "^featherplay-setup-(\d+\.\d+\.\d+)$suffix\.exe$") {
    throw 'Expected one setup for this architecture'
}
$target = $Matches[1]
$candidate = $setup[0].FullName
$playerBytes = [long](Get-Content "$artifact\player.bytes")
$playerHash = Get-Content "$artifact\player.sha256"
Assert-That ((Get-FileHash $candidate).Hash -eq (Get-Content "$artifact\setup.sha256")) 'setup SHA-256'

function Start-Setup($File, $Step, [string[]]$Options = @()) {
    $all = $silent + $Options + "/LOG=`"$logs\$Step.log`""
    # -Wait would wait for the player started by /RELAUNCH too.
    Start-Process -FilePath $File -ArgumentList $all -PassThru
}

function Invoke-Setup($File, $Step, [string[]]$Options = @()) {
    $process = Start-Setup $File $Step $Options
    Assert-That ($process.WaitForExit(120000) -and $process.ExitCode -eq 0) "$Step succeeded"
}

function Get-Uninstaller {
    $path = (Get-ItemPropertyValue -LiteralPath $entry -Name UninstallString).Trim('"')
    # Inno can allocate a new slot when a previous log is unusable.
    if ([IO.Path]::GetDirectoryName($path) -ne $app -or
        [IO.Path]::GetFileName($path) -notmatch '^unins[0-9]{3}\.exe$') {
        throw 'Unexpected uninstaller path'
    }
    $path
}

function Assert-Installed($Version, [switch]$Current, [switch]$DeferVersion) {
    $info = Get-ItemProperty -LiteralPath $entry
    Write-Host "Apps reports $($info.DisplayVersion) in $($info.InstallLocation)"
    if ($DeferVersion) {
        # Keep the observation, then test removal even on older builds which
        # do not repair the displayed version. Assert it at the end.
        $script:versionAfterCut = $info.DisplayVersion
        $entries = @(Get-ChildItem -LiteralPath (Split-Path -Parent $entry) |
            Where-Object { $_.GetValue('DisplayName') -eq 'featherplay' })
        Assert-That ($entries.Count -eq 1 -and $entries[0].PSPath -eq $info.PSPath) 'exactly one featherplay entry in Apps'
    } else {
        Assert-That ($info.DisplayVersion -eq $Version) "Apps version $Version"
    }
    Assert-That ($info.InstallLocation.TrimEnd('\') -eq $app) 'per-user install location'
    $uninstaller = Get-Uninstaller
    Assert-That ((Test-Path -LiteralPath $uninstaller -PathType Leaf) -and
        (Test-Path -LiteralPath ([IO.Path]::ChangeExtension($uninstaller, 'dat')) -PathType Leaf)) "registered uninstaller and log at $uninstaller"
    Assert-That ((Get-Item -LiteralPath $command).GetValue('') -eq "`"$exe`" `"%1`"") 'join link handler'
    if ($Current) {
        Assert-That ((Get-FileHash -LiteralPath $exe).Hash -eq $playerHash) 'installed the built player'
        Assert-That ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -eq $Version) 'player version'
        $expected = if ($arch -eq 'ARM64') { 0xaa64 } else { 0x8664 }
        $bytes = [IO.File]::ReadAllBytes($exe)
        $pe = [BitConverter]::ToUInt32($bytes, 60)
        Assert-That ([BitConverter]::ToUInt16($bytes, $pe + 4) -eq $expected) "native $arch player"
        if ($Suite -notin 'shared-start', 'shared-update') {
            foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
                Assert-That (-not (Test-Path -LiteralPath "$app\$dll")) "no old $dll"
            }
        }
    }
    $shell = New-Object -ComObject Shell.Application
    foreach ($folder in 'Programs', 'DesktopDirectory') {
        $dir = [Environment]::GetFolderPath($folder)
        if (-not $dir -and $folder -eq 'DesktopDirectory') { $dir = "$env:USERPROFILE\Desktop" }
        $link = Join-Path $dir 'featherplay.lnk'
        if ($folder -eq 'DesktopDirectory' -and $Suite -eq 'owner-desktop') { continue }
        if ($folder -eq 'DesktopDirectory' -and $Suite -eq 'fresh') {
            Assert-That (-not (Test-Path -LiteralPath $link)) 'no desktop shortcut by default'
            continue
        }
        # WScript.Shell can return short names for Unicode paths. The test
        # account may not have Explorer's virtual desktop, so use a copy.
        Copy-Item -LiteralPath $link -Destination "$downloads\$folder.lnk" -Force
        Assert-That ($shell.NameSpace($downloads).ParseName("$folder.lnk").GetLink.Path -eq $exe) "$folder shortcut target"
    }
}

function Get-Installed {
    Get-Process -Name featherplay -ErrorAction SilentlyContinue | Where-Object Path -EQ $exe
}

function Assert-Credentials {
    Assert-That ([InstallerTest.TestProfile]::Intact()) 'all dummy sign-in bytes intact, including both tails'
}

function Test-LegacyRemoval {
    # A downgrade or an interrupted upgrade can leave the published
    # uninstaller in charge. The player's displayed version cannot prove it.
    $log = Get-Content -LiteralPath "$logs\uninstall.log"
    $deleted = @($log -match 'Deleted credential ')
    $gate = $log -match 'Acquired the featherplay maintenance lock\.'
    $helper = $log -match 'featherplay-cleanup exit code:'
    if ($gate -or $helper) {
        Assert-That ($gate -and ($helper -match 'exit code: 73\s*$') -and $deleted.Count -eq 0) 'current uninstaller confirmed, no legacy allowance'
        return
    }

    $setupLog = if ($Suite -eq 'downgrade') { 'downgrade' } else { 'install' }
    $path = [regex]::Escape($file)
    Assert-That ($pins.Contains($from) -and (Get-FileHash -LiteralPath $file).Hash -eq $pins[$from][$arch] -and
        (Select-String -Quiet -LiteralPath "$logs\$setupLog.log" -Pattern "Original Setup EXE: $path\s*$")) "published $from setup confirmed"
    $names = 'yt-cookies.featherplay', 'yt-cookies#1.featherplay', 'yt-cookies#63.featherplay', 'lastfm-api-key.featherplay'
    Assert-That ($deleted.Count -eq $names.Count -and ($log -match 'Uninstallation process succeeded\.')) 'published uninstall completed with four deletion records'
    foreach ($name in $names) {
        if (-not ($deleted -cmatch ('Deleted credential ' + [regex]::Escape($name) + '\s*$'))) {
            throw 'Unrecognised uninstall log'
        }
    }
    # That script stops at #63. Remove only our verified synthetic tail so
    # the normal independent zero-left check can still run without exceptions.
    $creds = cmdkey.exe /list
    $remaining = @($creds -match '\.featherplay\s*$')
    Assert-That ($LASTEXITCODE -eq 0 -and $remaining.Count -eq 1 -and
        $remaining[0] -cmatch 'target=yt-cookies#70\.featherplay\s*$' -and
        [InstallerTest.TestProfile]::LegacyTailIntact()) 'only the unchanged legacy dummy tail remains'
    cmdkey.exe '/delete:yt-cookies#70.featherplay' | Out-Null
    Assert-That ($LASTEXITCODE -eq 0) 'removed the verified test tail'
}

function Test-Bytes($Path, [byte[]]$Expected) {
    [IO.File]::Exists($Path) -and [Linq.Enumerable]::SequenceEqual[byte]([IO.File]::ReadAllBytes($Path), $Expected)
}

function Set-TestProfile {
    $null = New-Item -ItemType Directory -Path $settings -Force
    if (-not (Test-Path -LiteralPath $cache)) { $null = New-Item -ItemType Directory -Path $cache }
    Set-Content -LiteralPath "$cache\000-ready.txt" -Value 'ready'
    # Give the player an offline proxy while it restores this queue.
    @'
renderer = "software"
proxy = "http://127.0.0.1:1"
volume = 0.25
check_for_updates = false
start_in_tray = true
tray_notice_shown = true
find_speakers = false
'@ | Set-Content -LiteralPath "$settings\settings.toml"
    if ($Suite -eq 'desktop-lyrics') {
        "lyrics = true`n[desktop_lyrics]`non = true" | Add-Content -LiteralPath "$settings\settings.toml"
    }
    @'
{"queue":[
 {"id":"test0000001","title":"First","artists":[],"duration":{"secs":172,"nanos":0},"video_type":"Song","like":"Indifferent"},
 {"id":"test0000002","title":"Été","artists":[],"duration":{"secs":180,"nanos":0},"video_type":"Song","like":"Indifferent"},
 {"id":"test0000003","title":"音楽","artists":[],"duration":{"secs":205,"nanos":0},"video_type":"Song","like":"Indifferent"}
 ],"index":1,"position_ms":42000,
 "radio":false,"shuffle":false,"repeat":"Off","queue_tag":7}
'@ | Set-Content -LiteralPath "$settings\session.json"
    $null = New-Item -ItemType Directory -Force -Path "$settings\stats"
    [IO.File]::WriteAllBytes($history, $historyBytes)
    # A new machine may still be starting its sign-in entries. It would start this one too,
    # and the test's own start would hand over to that player and end. The ARM64 machines
    # never start any, and the standard account has no desktop that could.
    if ($arch -eq 'X64' -and $Suite -ne 'standard') {
        Wait-Until {
            $explorer = Get-Process -Name explorer -ErrorAction SilentlyContinue | Select-Object -First 1
            $explorer -and (Get-WinEvent -ErrorAction SilentlyContinue -FilterHashtable @{
                LogName = 'Microsoft-Windows-Shell-Core/Operational'; Id = 9706; StartTime = $explorer.StartTime
            } | Where-Object { $_.Properties[0].Value -eq 'Software\Microsoft\Windows\CurrentVersion\Run' })
        } 'Windows to finish its sign-in entries' 120
    }
    if (-not (Test-Path -LiteralPath $run)) { $null = New-Item -Path $run }
    Set-ItemProperty -LiteralPath $run -Name featherplay -Value "`"$exe`" --autostart"
    if (-not ('InstallerTest.TestProfile' -as [type])) { Add-Type -Path "$PSScriptRoot\TestProfile.cs" }
    [InstallerTest.TestProfile]::Seed()
    Assert-Kept
}

function Get-Session {
    try { Get-Content -LiteralPath "$settings\session.json" -Raw | ConvertFrom-Json }
    catch { throw 'Unreadable saved session' }
}

function Assert-Kept {
    Assert-That ((Get-ItemPropertyValue -LiteralPath $run -Name featherplay) -eq "`"$exe`" --autostart") 'start at sign-in'
    Assert-That (Select-String -Quiet -LiteralPath "$settings\settings.toml" -Pattern '^volume = 0\.25\s*$') 'volume setting'
    $saved = Get-Session
    Assert-That ($saved.queue.Count -eq 3 -and $saved.index -eq 1 -and $saved.position_ms -eq 42000 -and
        ($saved.queue.id -join ',') -ceq 'test0000001,test0000002,test0000003' -and
        ($saved.queue.title -join ',') -ceq 'First,Été,音楽' -and
        ($saved.queue.duration.secs -join ',') -ceq '172,180,205') 'queue order, titles, durations, index and position'
    Assert-That (Test-Bytes $history $historyBytes) 'monthly history unchanged'
    Assert-Credentials
}

function Wait-Player($Player, $Version, $Mode) {
    # Old versions used featherplay.log. Newer versions name it after startup time.
    Wait-Until {
        $log = Get-ChildItem -LiteralPath "$cache\logs" -Filter '*.log' -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if ($Player.HasExited) {
            Write-Host "Started $($Player.StartTime.ToString('o')), exited $($Player.ExitTime.ToString('o')). Last log: $($log.FullName)"
            if ($log) { Get-Content -LiteralPath $log.FullName -Tail 40 | Write-Host }
            throw "Player exited early ($($Player.ExitCode))"
        }
        # A reinstall can have the same version. Ignore the previous run's log.
        if (-not $log -or $log.LastWriteTimeUtc -lt $Player.StartTime.ToUniversalTime()) { return $false }
        $content = Get-Content -LiteralPath $log.FullName -Raw
        $content -like "*featherplay $Version on *" -and $content -like '*restoring 3 tracks at index 1*'
    } "the $Version player to restore the saved queue"
    Start-Sleep -Seconds 2
    $Player.Refresh()
    Assert-That (-not $Player.HasExited) "$Version still running"
    if (-not ('InstallerTest.Window' -as [type])) {
        Add-Type -Namespace InstallerTest -Name Window -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
private static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, IntPtr cls, string title);
[DllImport("user32.dll")]
private static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
[DllImport("user32.dll")]
private static extern bool IsWindowVisible(IntPtr window);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
private static extern int GetWindowText(IntPtr window, System.Text.StringBuilder text, int length);
public static string[] Visible(int pid) {
    var titles = new System.Collections.Generic.List<string>();
    var h = IntPtr.Zero;
    while ((h = FindWindowEx(IntPtr.Zero, h, IntPtr.Zero, null)) != IntPtr.Zero) {
        GetWindowThreadProcessId(h, out int owner);
        if (owner != pid || !IsWindowVisible(h)) continue;
        var title = new System.Text.StringBuilder(256);
        GetWindowText(h, title, title.Capacity);
        titles.Add(title.ToString());
    }
    return titles.ToArray();
}
'@
    }
    if ($Mode -eq 'tray') {
        # MainWindowHandle also finds the event loop's message target.
        # The player window is titled "featherplay" in both toolkits.
        $windows = [InstallerTest.Window]::Visible($Player.Id)
        $log = Get-ChildItem -LiteralPath "$cache\logs" -Filter '*.log' |
            Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        $fallback = Select-String -Quiet -LiteralPath $log.FullName -SimpleMatch 'no tray to start in'
        Assert-That (-not $fallback -and $windows -notcontains 'featherplay') 'hidden at sign-in'
    } else {
        Wait-Until { [InstallerTest.Window]::Visible($Player.Id) -contains 'featherplay' } 'visible player window'
    }
    if ($Mode -eq 'lyrics') {
        Wait-Until {
            [InstallerTest.Window]::Visible($Player.Id) -contains 'featherplay desktop lyrics'
        } 'visible desktop lyrics owned by the player'
    }
}

function Start-Player($Version, $Mode) {
    $player = if ($Mode -eq 'tray') {
        Start-Process -FilePath $exe -ArgumentList '--autostart' -PassThru
    } elseif ($Suite -eq 'long-unicode-shortcut') {
        $link = Join-Path ([Environment]::GetFolderPath('Programs')) 'featherplay.lnk'
        Start-Process -FilePath $link
        Wait-Until { Get-Installed } 'Start menu shortcut to launch the installed exe'
        Get-Installed | Select-Object -First 1
    } else {
        Start-Process -FilePath $exe -PassThru
    }
    # Get-Process (shortcut case) needs an open handle to read the exit
    # code after setup replaces the process.
    $null = $player.SafeHandle
    Wait-Player $player $Version $Mode
    $player
}

function Assert-Relaunch($Version) {
    Wait-Until { Get-Installed | Where-Object MainWindowHandle -NE ([IntPtr]::Zero) } 'relaunch'
    $players = @(Get-Installed | Where-Object MainWindowHandle -NE ([IntPtr]::Zero))
    Assert-That ($players.Count -eq 1) 'one relaunched player'
    Wait-Player $players[0] $Version 'running'
    Assert-That (@(Get-Installed).Count -eq 1) 'only one installed process after startup'
}

# These two real programs read until EOF. Holding their input open gives us
# a reproducible file lock without a timeout race or suspending other processes.
function Start-Blocked($File, $Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($File, $Arguments)
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $process = [Diagnostics.Process]::Start($info)
    Assert-That (-not $process.WaitForExit(1000)) "blocked in $([IO.Path]::GetFileName($File))"
    $process
}

function Start-Sidecar {
    # Use the same release and checksum as the app.
    $source = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\..\crates\streams\src\sidecars.rs"
    $platform = if ($arch -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
    $pattern = 'deno_url:\s*"([^"]+/deno-' + $platform + '-pc-windows-msvc\.zip)",\s*deno_sha256:\s*"([0-9a-f]{64})"'
    if ($source -notmatch $pattern) { throw 'No pinned Deno for this platform' }
    $zip = Get-VerifiedFile $Matches[1] "$downloads\deno.zip" $Matches[2]
    Expand-Archive -LiteralPath $zip -DestinationPath "$cache\sidecars"
    Start-Blocked "$cache\sidecars\deno.exe" 'run -'
}

function Start-OtherCopy($Folder) {
    $null = New-Item -ItemType Directory -Path "$Folder\config"
    Copy-Item -LiteralPath $exe -Destination "$Folder\featherplay.exe"
    Copy-Item -LiteralPath "$settings\settings.toml" -Destination "$Folder\config"
    $copy = Start-Process -FilePath "$Folder\featherplay.exe" -Environment @{ FEATHERPLAY_HOME = $Folder } -PassThru
    Wait-Until { $copy.Refresh(); $copy.MainWindowHandle -ne [IntPtr]::Zero } 'other copy in its own home'
    $copy
}

function Start-Uninstall($Step) {
    $all = $silent + "/LOG=`"$logs\$Step.log`""
    Start-Process -FilePath (Get-Uninstaller) -ArgumentList $all -PassThru
}

function New-TestJunction($Link, $Folder) {
    # Both ends belong to this disposable job. Never repurpose an existing path.
    $null = New-Item -ItemType Directory -Path $Folder
    Set-Content -LiteralPath "$Folder\canary.txt" -Value 'outside the cache'
    $junction = New-Item -ItemType Junction -Path $Link -Target $Folder
    Assert-That ($junction.LinkType -eq 'Junction' -and
        (Get-Content -LiteralPath "$Link\canary.txt") -eq 'outside the cache') 'canary visible through junction'
}

function Assert-JunctionRemoved {
    $canary = "$outside\canary.txt"
    Assert-That ([IO.File]::Exists($canary) -and
        (Get-Content -LiteralPath $canary) -eq 'outside the cache') 'junction target and canary untouched'
    if ($Suite -eq 'junction-root') {
        Assert-That ((Get-Content -LiteralPath "$outside\000-ready.txt") -eq 'ready') 'redirected cache file untouched'
    }
    Assert-That (-not (Test-Path -LiteralPath $junctionPath)) 'junction removed'
}

function Wait-Uninstall($First) {
    Assert-That ($First.WaitForExit(90000)) 'first phase of uninstall ended'
    # Keep any lock through the temporary second phase, even on failure.
    Wait-Until {
        -not (Get-Process -Name '_unins*', 'unins???' -ErrorAction SilentlyContinue)
    } 'end of uninstall' 60
    Write-Host "Uninstall exit $($First.ExitCode), registered $(Test-Path -LiteralPath $entry), player $(Test-Path -LiteralPath $exe)"
}

function Test-RefusedUninstall {
    $path = switch ($Suite) {
        'held-player' { $exe }
        'held-cache' { "$cache\000-ready.txt" }
        'held-settings' { "$settings\settings.toml" }
        'held-history' { $history }
        'missing-helper' { "$app\featherplay-cleanup.exe" }
    }
    $held = $null
    if ($Suite -eq 'missing-helper') {
        Remove-Item -LiteralPath $path
    } else {
        $held = [IO.File]::Open($path, 'Open', 'Read', 'Read')
    }
    try {
        $first = Start-Uninstall 'refused'
        Wait-Uninstall $first
    } finally { if ($held) { $held.Dispose() } }
    $saved = cmdkey.exe /list
    $count = @($saved -match '\.featherplay\s*$').Count
    Write-Host "After refusal, file present $(Test-Path -LiteralPath $path), $count dummy credentials"
    Assert-That ($first.ExitCode -ne 0) 'reported an incomplete uninstall as a failure'
    if ($Suite -eq 'held-history') {
        Assert-That ($first.ExitCode -eq 1 -and (Select-String -Quiet -LiteralPath "$logs\refused.log" -SimpleMatch 'featherplay-cleanup exit code: 71')) 'refused before deleting data'
    }
    Assert-Installed $target -Current
    Assert-Kept
    Assert-That ((Get-Content -LiteralPath "$cache\000-ready.txt") -eq 'ready') 'cache intact for retry'
    if ($Suite -eq 'missing-helper') {
        Invoke-Setup $candidate 'repair'
        Assert-That (Test-Path -LiteralPath $path -PathType Leaf) 'setup restored the cleanup program'
        Assert-Installed $target -Current
        Assert-Kept
    }
    # The common uninstall step now retries from the registered entry.
}

function Remove-Player([switch]$Reference) {
    $held = $null
    if ($Suite -eq 'busy') { $held = [IO.File]::Open("$cache\held.bin", 'CreateNew', 'ReadWrite', 'None') }
    if ($Suite -eq 'start-retry') { $held = [IO.File]::Open($startLink, 'Open', 'Read', 'Read') }
    if ($Suite -eq 'desktop-retry') { $held = [IO.File]::Open($desktopLink, 'Open', 'Read', 'ReadWrite') }
    if ($Suite -eq 'uninstaller-tail') { $held = [IO.File]::Open("$app\unins000.exe", 'Open', 'Read', 'Read') }
    if ($Suite -eq 'late-player') {
        $marker = "$cache\000-ready.txt"
        Assert-That ([IO.File]::Exists($marker)) 'cache marker present before deletion'
        # Leave more work after the first deletion so the observer can run.
        foreach ($index in 1..512) { [IO.File]::WriteAllText("$cache\z$index.bin", 'test') }
    }
    try {
        $step = if ($Reference) { 'reference-uninstall' } else { 'uninstall' }
        $first = Start-Uninstall $step
        if ($Suite -eq 'desktop-retry') {
            # Keep the shortcut readable. Deny deletion until one second
            # after Inno encounters the sharing violation at this exact path.
            $attempt = 'Deleting file: ' + [regex]::Escape($desktopLink) + '\r?\n[^\r\n]*Failed to delete the file;[^\r\n]*\(32\)'
            Wait-Until {
                # It can end right after the attempt. Look at it first, then at the log.
                $ended = $first.HasExited
                if ((Get-Content -Raw -LiteralPath "$logs\uninstall.log" -ErrorAction SilentlyContinue) -match $attempt) { return $true }
                if ($ended) { throw 'Uninstall ended before the desktop lock was observed' }
            } 'a blocked desktop shortcut deletion' 45 25
            Start-Sleep -Milliseconds 1000
            $held.Dispose()
            Write-Host 'Released the desktop shortcut one second after the sharing violation'
        }
        if ($Suite -in 'busy', 'start-retry') {
            # A preflight check can wait for the lock before touching any data.
            Wait-Until { Test-Path -LiteralPath "$logs\uninstall.log" } 'uninstall log'
            Start-Sleep -Milliseconds 1800
            $held.Dispose()
        }
        if ($Suite -eq 'late-player') {
            Wait-Until { -not [IO.File]::Exists($marker) } 'first cache deletion' 45 5
            try {
                $held = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
            } catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] {
                Write-Host 'Player already removed at first cache deletion'
            }
        }
        Wait-Uninstall $first
        if ($Suite -eq 'late-player') {
            Assert-That ($null -eq $held) 'player removed before cache deletion'
        }
    } finally { if ($held) { $held.Dispose() } }
    Assert-That ($first.ExitCode -eq 0) 'uninstaller returned success'
    Wait-Until { -not (Test-Path -LiteralPath $entry) } 'Apps entry removal'
    if ($Suite -like 'shared-*' -or $Suite -eq 'stats-existing') {
        Assert-Neighbours -Only
    } elseif ($Suite -like 'kill-after*' -and -not $Reference) {
        Assert-CutRemainder
    } elseif ($Suite -eq 'uninstaller-tail') {
        # Only the inert uninstaller may be left behind under this lock.
        $remaining = @(Get-ChildItem -LiteralPath $app -Force -ErrorAction SilentlyContinue)
        Assert-That ($remaining.Count -eq 0 -or
            ($remaining.Count -eq 1 -and $remaining[0].Name -eq 'unins000.exe')) 'no functional files left'
    } elseif ($Suite -in 'log-missing', 'log-damaged') {
        # A broken original log can leave slot 000 outside the new uninstall
        # log. Only unchanged files from that slot can survive in this folder.
        $left = @(if (Test-Path -LiteralPath $app) { Get-ChildItem -LiteralPath $app -Force })
        Write-Host "Files after removing the registered copy [$(($left | ForEach-Object Name) -join ', ')]"
        foreach ($file in $left) {
            Assert-That (-not $file.PSIsContainer -and $originalSlot.ContainsKey($file.Name) -and
                (Get-FileHash -LiteralPath $file.FullName).Hash -eq $originalSlot[$file.Name]) "unchanged old $($file.Name)"
        }
    } else {
        Wait-Until { -not (Test-Path -LiteralPath $app) } 'program directory removal'
    }
    Assert-That (-not (Get-Installed)) 'installed player closed'
}

# Only the disposable test volume may run out of space. The profile, logs
# and setup's temporary folder stay on the runner's ordinary drive.
function New-TestVolume {
    if (Get-PSDrive -Name $letter -ErrorAction SilentlyContinue) { throw "$letter already in use" }
    $label = 'fp' + [guid]::NewGuid().ToString('N').Substring(0, 12)
    $vhd = Join-Path $env:RUNNER_TEMP "$label.vhd"
    $scriptFile = Join-Path $env:RUNNER_TEMP "$label.txt"
    @"
create vdisk file="$vhd" maximum=256 type=expandable
attach vdisk
create partition primary
format fs=ntfs quick label=$label
assign letter=$letter
"@ | Set-Content -LiteralPath $scriptFile -Encoding ascii
    diskpart.exe /s $scriptFile | Out-Host
    Assert-That ($LASTEXITCODE -eq 0) 'created the disposable volume'
    $drive = [IO.DriveInfo]::new($letter)
    Assert-That ($drive.VolumeLabel -eq $label -and $drive.TotalSize -le 256MB -and
        $drive.DriveFormat -eq 'NTFS') 'test volume identity, size and format'
    $drive
}

function Reserve-Space([long]$Leave) {
    $reserve = [IO.File]::Open((Join-Path $volume.RootDirectory.FullName 'reserve.bin'), 'CreateNew', 'Write', 'None')
    try {
        $available = $volume.AvailableFreeSpace
        $requested = $available - $Leave
        Write-Host "Before reserve: $available bytes free, $requested requested, target $Leave"
        if ($available -le $Leave + 4KB) {
            throw "Already too full before reserve: $available free, target $Leave plus 4096 bytes"
        }
        try { $reserve.SetLength($requested) }
        catch {
            throw "Could not reserve $requested bytes: $available free before, $($volume.AvailableFreeSpace) now, target $Leave. $($_.Exception.Message)"
        }
        $free = $volume.AvailableFreeSpace
        Assert-That ($free -le $Leave + 4KB) "$free bytes free on test volume"
        return $reserve
    } catch {
        $reserve.Dispose()
        throw
    }
}

function Get-ReleaseSetup($Version) {
    $name = "featherplay-setup-$Version$suffix.exe"
    Get-VerifiedFile "https://github.com/candygoogy/featherplay/releases/download/v$Version/$name" `
        (Join-Path $downloads $name) $pins[$Version][$arch]
}

function Test-Repair {
    # Use known bad values even when the candidate and the release report
    # the same version. Leave a value that the player must not overwrite.
    Set-ItemProperty -LiteralPath $entry -Name DisplayVersion -Value '0.0.0'
    Set-ItemProperty -LiteralPath $entry -Name EstimatedSize -Value 1 -Type DWord
    Set-ItemProperty -LiteralPath $command -Name TestValue -Value ([byte[]](3, 0, 7)) -Type Binary
    Set-Item -LiteralPath $command -Value '"missing.exe" "%1"'
    Remove-Item -LiteralPath $startLink
    Set-Content -LiteralPath "$app\$stageName" -Value 'partial'
    $copy = Start-OtherCopy (Join-Path $downloads 'Portable')
    try {
        Start-Sleep -Seconds 2
        Assert-That ((Get-ItemPropertyValue -LiteralPath $entry -Name DisplayVersion) -eq '0.0.0' -and
            (Get-Item -LiteralPath $command).GetValue('') -eq '"missing.exe" "%1"' -and
            (Test-Path -LiteralPath "$app\$stageName")) 'portable copy left installed state alone'
    } finally {
        if (-not $copy.HasExited) { $copy.Kill() }
        Assert-That ($copy.WaitForExit(5000)) 'portable copy stopped'
    }
    $null = Start-Player $target 'running'
    Assert-Installed $target -Current
    Assert-That ((Get-ItemPropertyValue -LiteralPath $entry -Name EstimatedSize) -ge
        [Math]::Floor($playerBytes / 1KB)) 'estimated size covers the player'
    $handler = Get-Item -LiteralPath $command
    Assert-That ($handler.GetValueKind('TestValue') -eq 'Binary' -and
        ($handler.GetValue('TestValue') -join ',') -eq '3,0,7') 'unrelated protocol value unchanged'
    Assert-That (-not (Test-Path -LiteralPath "$app\$stageName")) 'discarded incomplete copy'
    Assert-Kept
}

function Get-Registration {
    $key = Get-Item -LiteralPath $entry
    $key.GetValueNames() | Sort-Object | ForEach-Object {
        [pscustomobject]@{ Name = $_; Type = $key.GetValueKind($_); Value = $key.GetValue($_) }
    } | ConvertTo-Json -Compress
}

function Get-InstallHashes($Except = $null) {
    $files = @((Get-ChildItem -LiteralPath $app -Force -File).FullName -ne $Except) + @($startLink, $desktopLink)
    ($files | Sort-Object | Get-FileHash | Select-Object Path, Hash) | ConvertTo-Json -Compress
}

function Test-Unlisted {
    # A previous setup could leave a working copy without an Apps entry.
    Remove-Item -LiteralPath $entry
    Assert-That (-not (Test-Path -LiteralPath $entry)) 'removed the test Apps entry'
    $manual = @("/DIR=`"$app`"", '/TASKS=desktopicon')
    if ($Suite -eq 'unlisted-custom') {
        $player = Start-Player $from 'running'
        $before = Get-InstallHashes
        $process = Start-Setup $candidate 'refused' $manual
        Assert-That ($process.WaitForExit(120000)) 'setup ended with the unregistered player open'
        Write-Host "Setup exit $($process.ExitCode), registered $(Test-Path -LiteralPath $entry), player exited $($player.HasExited)"
        Assert-That ($process.ExitCode -ne 0) 'setup refused the open unregistered copy'
        Assert-That (-not $player.HasExited -and -not (Test-Path -LiteralPath $entry)) 'original player still running and unregistered'
        Assert-That ((Get-InstallHashes) -ceq $before) 'all installed files and shortcuts unchanged'
        Assert-That ((Get-Item -LiteralPath $command).GetValue('') -eq "`"$exe`" `"%1`"") 'protocol unchanged'
        Assert-Kept
        $player.Kill()
        Assert-That ($player.WaitForExit(5000)) 'test player stopped for the manual retry'
    }
    if ($Suite -eq 'unlisted-open') { $player = Start-Player $from 'running' }
    Invoke-Setup $candidate 'repair' $manual
    if ($Suite -eq 'unlisted-open') {
        Assert-That $player.HasExited 'setup closed the unregistered player at its default location'
    }
    Assert-That (-not (Get-Installed)) 'manual repair left the player closed'
    Assert-Installed $target -Current
    $info = Get-ItemProperty -LiteralPath $entry
    Assert-That ($info.DisplayName -eq 'featherplay' -and $info.EstimatedSize -gt 0 -and
        $info.QuietUninstallString.Contains((Get-Uninstaller))) 'Apps has name, size and silent uninstall command'
    Assert-Kept
    $null = Start-Player $target 'running'
}

function Test-UninstallerLock {
    $log = $Suite -like '*-log'
    $temporary = $Suite -like 'retry-*'
    $path = if ($log) { "$app\unins000.dat" } else { "$app\unins000.exe" }
    $original = Get-Registration
    $oldHash = (Get-FileHash -LiteralPath $exe).Hash
    $held = [IO.File]::Open($path, 'Open', 'Read', 'Read')
    try {
        $process = Start-Setup $candidate 'fault' @('/RELAUNCH', '/NOCLOSEAPPLICATIONS')
        if ($temporary) {
            Wait-Until { Test-Path -LiteralPath "$logs\fault.log" } 'start of setup'
            Start-Sleep -Seconds 2
            $held.Dispose()
        }
        Assert-That ($process.WaitForExit(120000)) 'setup ended'
        Write-Host "Setup exit $($process.ExitCode), registered $(Test-Path -LiteralPath $entry), old player $((Get-FileHash -LiteralPath $exe).Hash -eq $oldHash)"
    } finally { $held.Dispose() }
    if ($temporary) {
        Assert-That ($process.ExitCode -eq 0) 'update survived a two-second lock'
    } elseif ($log -or $process.ExitCode -ne 0) {
        Assert-That ($process.ExitCode -ne 0) 'setup reported a blocked update'
        if ($log -or (Get-FileHash -LiteralPath $exe).Hash -eq $oldHash) {
            Assert-That ((Get-FileHash -LiteralPath $exe).Hash -eq $oldHash) 'old player unchanged'
            Assert-That ((Get-Registration) -ceq $original) 'complete Apps entry unchanged'
            Assert-Relaunch $from
            Assert-Installed $from
        } else {
            # Inno can discover the locked uninstaller after the switch.
            Assert-Relaunch $target
            Assert-Installed $target -Current
        }
        Assert-Kept
        Invoke-Setup $candidate 'retry' '/RELAUNCH'
    }
    Assert-Relaunch $target
    Assert-Installed $target -Current
    Assert-Kept
}

function Get-ReferencePayload {
    # A clean install of this exact setup supplies even the generated,
    # language-specific uninstaller. Check removal before installing the old release.
    Invoke-Setup $candidate 'reference' @("/DIR=`"$app`"", '/TASKS=desktopicon')
    Assert-Installed $target -Current
    $files = @{}
    foreach ($name in 'featherplay.exe', 'unins000.exe', 'LICENSE.txt', 'THIRD_PARTY.txt', 'featherplay-cleanup.exe') {
        if ($name -eq 'featherplay-cleanup.exe' -and -not [IO.File]::Exists("$app\$name")) { continue }
        $files[$name] = [IO.File]::ReadAllBytes("$app\$name")
        Write-Host "Reference $name $($files[$name].Length) bytes"
    }
    Remove-Player -Reference
    Assert-Clean
    $files
}

function Get-CutListing($Step) {
    $files = @{}
    if (Test-Path -LiteralPath $app) {
        foreach ($file in Get-ChildItem -LiteralPath $app -Force) {
            if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Unexpected directory or link $($file.Name) at $Step"
            }
            $hash = (Get-FileHash -LiteralPath $file.FullName).Hash
            Write-Host "$Step $($file.Name) $($file.Length) bytes SHA256 $hash"
            $files[$file.Name] = @{ Length = $file.Length; Hash = $hash }
        }
    }
    Write-Host "$Step file count $($files.Count)"
    $files
}

function Assert-CutRemainder {
    $left = Get-CutListing 'End'
    $stagedUninstaller = $false
    $inFlight = 0
    foreach ($name in $left.Keys) {
        $file = $left[$name]
        Assert-That (-not $beforeCut.ContainsKey($name) -and $atCut.ContainsKey($name) -and
            $atCut[$name].Length -eq $file.Length -and $atCut[$name].Hash -eq $file.Hash) "$name appeared during setup and is unchanged"
        # SetupLdrAndSetup.InstFunc.pas, GenerateUniqueName in Inno 6.7.4.
        $temporary = $name -cmatch '^is-[0-9A-Z]{10}\.tmp$'
        if ($temporary) {
            if ($file.Length -eq 0) {
                Write-Host "$name empty at interruption and removal"
                $inFlight++
                continue
            }
            $allowed = $referenceFiles.Keys
        } elseif ($Suite -eq 'kill-after' -and $name -ceq 'featherplay-cleanup.exe') {
            $allowed = @($name)
        } else {
            throw "Unexpected file after interrupted update and removal: $name"
        }
        $match = $null
        foreach ($payload in $allowed) {
            $bytes = $referenceFiles[$payload]
            if (-not $bytes -or $file.Length -eq 0 -or $file.Length -gt $bytes.Length) { continue }
            $prefix = [IO.MemoryStream]::new($bytes, 0, $file.Length, $false)
            try {
                if ((Get-FileHash -InputStream $prefix).Hash -eq $file.Hash) {
                    $match = $payload
                    break
                }
            } finally { $prefix.Dispose() }
        }
        Assert-That ($null -ne $match) "$name matches the first $($file.Length) bytes of $match"
        if ($temporary) {
            # Setup.Install.pas keeps one completed uninstaller aside while
            # processing the remaining file entries one at a time.
            if ($match -eq 'unins000.exe' -and $file.Length -eq $referenceFiles[$match].Length) {
                Assert-That (-not $stagedUninstaller) 'only one staged uninstaller'
                $stagedUninstaller = $true
            } else {
                $inFlight++
            }
        }
    }
    Assert-That ($inFlight -le 1) 'at most one temporary file being written'
}

function Test-InterruptedSetup {
    $fresh = $Suite -eq 'failed-first'
    $before = $Suite -like '*-before' -or $Suite -eq 'lock-stage'
    $kill = $Suite -like 'kill-*'
    $oldFiles = @{}
    if ($fresh) {
        $null = New-Item -ItemType Directory -Path $app
        Set-Content -LiteralPath "$app\THIRD_PARTY.txt" -Value 'held'
    } elseif ($before) {
        foreach ($file in Get-ChildItem -LiteralPath $app -File) {
            if ($file.Name -in 'featherplay.exe', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
                $oldFiles[$file.FullName] = (Get-FileHash -LiteralPath $file.FullName).Hash
            }
        }
        Assert-That ($oldFiles.Count -ge 3) 'old player and runtime present'
    }
    $path = switch ($Suite) {
        'disk-before' { $null }
        'lock-stage' {
            Set-Content -LiteralPath "$app\$stageName" -Value 'partial'
            "$app\$stageName"
        }
        'disk-after' { "$app\LICENSE.txt" }
        { $_ -in 'lock-before', 'kill-before', 'lock-switch' } { $exe }
        default { "$app\THIRD_PARTY.txt" }
    }
    $held = $reserve = $null
    try {
        # Allow reads, including relaunch, but deny replacement and deletion.
        if ($path) { $held = [IO.File]::Open($path, 'Open', 'Read', 'Read') }
        if ($Suite -eq 'disk-before') { $reserve = Reserve-Space 6MB }
        $options = @('/NOCLOSEAPPLICATIONS')
        if ($fresh) { $options += "/DIR=`"$app`"" } else { $options += '/RELAUNCH' }
        if ($Suite -like 'kill-after*') { $script:beforeCut = Get-CutListing 'Before' }
        $process = Start-Setup $candidate 'fault' $options
        if ($Suite -in 'kill-before', 'lock-switch') {
            # Inno uses a temporary name. Either implementation must have
            # finished the sibling while the old player is still locked.
            Wait-Until {
                if ($process.HasExited) { throw 'Setup ended before staging was observed' }
                Get-ChildItem -LiteralPath $app -Force -File |
                    Where-Object { $_.FullName -ne $exe -and $_.Length -eq $playerBytes }
            } 'a complete sibling of the locked player' 60 20
            if ($Suite -eq 'lock-switch') {
                Start-Sleep -Milliseconds 350
                Assert-That (-not $process.HasExited) 'setup still retrying replacement'
                $held.Dispose()
            }
        } elseif (-not $before) {
            # Hold a later file so the switch can be observed independently
            # of the eventual exit status and any rollback.
            Wait-Until {
                if ($process.HasExited) { throw "Setup exited $($process.ExitCode) before the switch was observed" }
                $file = Get-Item -LiteralPath $exe -ErrorAction SilentlyContinue
                if (-not $file -or $file.Length -ne $playerBytes) { return $false }
                $hash = Get-FileHash -LiteralPath $exe -ErrorAction SilentlyContinue
                $hash -and $hash.Hash -eq $playerHash
            } 'new player at its final path' 60 20
            Write-Host 'Observed the new player before setup finished'
            if ($Suite -eq 'disk-after') {
                # The rename can precede a large temporary uninstaller and
                # helper. Take the space measurement only while Inno is
                # blocked on the licence, before it copies the notices.
                $blockedAt = '(?s)Dest filename: ' + [regex]::Escape($path) +
                    '\r?\n.*?DeleteFile: The existing file appears to be in use \(32\)\. Retrying\.'
                Wait-Until {
                    if ($process.HasExited) { throw "Setup ended before the licence retry, $($volume.AvailableFreeSpace) bytes free" }
                    (Get-Content -Raw -LiteralPath "$logs\fault.log") -match $blockedAt
                } 'setup retrying the held licence' 60 20
                Assert-That ([IO.File]::Exists("$app\featherplay-cleanup.exe") -and
                    (Select-String -Quiet -LiteralPath "$logs\fault.log" -SimpleMatch 'Leaving temporary file in place for now.')) 'temporary uninstaller written and helper installed'
                $reserve = Reserve-Space 64KB
                $held.Dispose()
            }
        }
        if ($kill) {
            Assert-That (-not $process.HasExited) 'setup alive at interruption'
            $process.Kill($true)
        }
        Assert-That ($process.WaitForExit(120000)) 'setup ended'
        Write-Host "Setup exit $($process.ExitCode), registered $(Test-Path -LiteralPath $entry), player $(Test-Path -LiteralPath $exe)"
    } finally {
        if ($held) { $held.Dispose() }
        if ($reserve) { $reserve.SetLength(0); $reserve.Dispose() }
    }
    if ($Suite -like 'kill-after*') { $script:atCut = Get-CutListing 'Cut' }
    Assert-That (($process.ExitCode -eq 0) -eq ($Suite -eq 'lock-switch')) 'only the transient lock allowed success'
    if ($Suite -eq 'disk-after') {
        $copy = '(?s)Dest filename: ' + [regex]::Escape("$app\THIRD_PARTY.txt") + '\r?\n.*?There is not enough space on the disk\.'
        Assert-That ($process.ExitCode -eq 5 -and (Get-Content -Raw -LiteralPath "$logs\fault.log") -match $copy) 'disk full while copying notices after the switch'
    }
    if ($fresh) {
        Assert-That (-not (Test-Path -LiteralPath $exe)) 'failed first install took the player away'
        $left = @(Get-ChildItem -LiteralPath $app -Force)
        Write-Host "Remaining files $($left.Name -join ', ')"
        Assert-That ($left.Count -eq 1 -and $left[0].Name -eq 'THIRD_PARTY.txt' -and
            (Test-Bytes $left[0].FullName ([Text.Encoding]::UTF8.GetBytes("held`r`n")))) 'only the original locked file remains'
        # The custom-folder collision check would refuse before the switch.
        # Move the checked fixture out of the default location for Assert-Clean.
        Move-Item -LiteralPath $app -Destination "$downloads\Original"
        return
    }
    $version = if ($before) { $from } else { $target }
    if ($before) {
        foreach ($path in $oldFiles.Keys) {
            Assert-That ([IO.File]::Exists($path) -and (Get-FileHash -LiteralPath $path).Hash -eq $oldFiles[$path]) "unchanged $path"
        }
    } else {
        Assert-That ([IO.File]::Exists($exe) -and (Get-FileHash -LiteralPath $exe).Hash -eq $playerHash) 'new player survived'
    }
    if ($kill) { $null = Start-Player $version 'running' } else { Assert-Relaunch $version }
    Assert-Installed $version -Current:(-not $before) -DeferVersion:($Suite -like 'kill-after*')
    Assert-Kept
    if ($before -or $Suite -eq 'kill-after-retry') {
        # A player predating staged installs cannot discard an interrupted
        # copy itself. The next update must handle that file.
        Invoke-Setup $candidate 'retry' '/RELAUNCH'
        Assert-Relaunch $target
        Assert-Installed $target -Current
        Assert-Kept
    }
}

# Every case must start clean, even when an earlier case used this runner.
Assert-Clean
if ($Suite -like 'disk-*') { $volume = New-TestVolume }
if ($Suite -in 'uninstaller-tail', 'log-missing', 'log-damaged' -or $Suite -like 'kill-after*') {
    $app = Join-Path $downloads 'Installed'
    $exe = Join-Path $app 'featherplay.exe'
}
if (Test-Path -LiteralPath $app) { throw 'Install folder already exists' }
. "$PSScriptRoot\installer-cases.ps1"
$from = '0.13.0'
$mode = switch -Regex ($Suite) {
    '^([0-9.]+)-(running|tray|stopped)$' { $from = $Matches[1]; $Matches[2] }
    '^(long-unicode-shortcut|standard|two-copies)$' { 'running' }
    '^desktop-lyrics$' { 'lyrics' }
    '^silent-italian$' { 'silent-italian' }
    '^blocked-stdin-update$' { 'blocked' }
    '^legacy-missing$' { $from = '0.11.1'; 'stopped' }
    '^reinstall$' { $from = $null; 'running' }
    '^(nested|profile-root|owner-desktop|downgrade)$' { $from = '0.14.0'; 'stopped' }
    '^path-225$' { $from = '0.14.0'; 'running' }
    '^unlisted-(closed|open|custom)$' { $from = '0.14.0'; 'unlisted' }
    '^junction-(root|child)$' { $from = $null; 'install' }
    '^(lock-before|kill-before|disk-before|lock-stage)$' { $from = '0.11.1'; 'fault' }
    '^(lock-switch|lock-after|kill-after|kill-after-retry|disk-after)$' { 'fault' }
    '^(lock|retry)-(log|uninstaller)$' { 'uninstaller-lock' }
    '^log-(missing|damaged)$' { 'stopped' }
    '^failed-first$' { $from = $null; 'fault' }
    '^(held-player|held-settings|held-cache|held-history|missing-helper|late-player|start-retry|desktop-retry|uninstaller-tail|repair)$' { $from = $null; 'install' }
    '^(shared-|stats-|race-|collision-|relaunch-|loose-|slow-save$|profile$)' { 'special' }
    '^(foreign-log|surviving-helper)$' { 'special' }
    '^(fresh|busy|missing|damaged|blocked-stdin-uninstall|deno|readonly-settings)$' { $from = $null; 'install' }
    default { throw "Unknown case $Suite" }
}

$blocked = $other = $null
try {
    if ($mode -eq 'special') {
        Invoke-InstallerCase
        Assert-Clean
        "| $Suite | PASS |" >> $summary
        return
    }
    if ($Suite -eq 'failed-first') {
        Test-InterruptedSetup
        Assert-Clean
        "| $Suite | PASS |" >> $summary
        return
    }
    if ($Suite -like 'kill-after*') { $referenceFiles = Get-ReferencePayload }
    $file = if ($from) { Get-ReleaseSetup $from } else { $candidate }
    $options = @()
    if ($Suite -notin 'fresh', 'owner-desktop') { $options += '/TASKS=desktopicon' }
    if ($app -ne $defaultApp) {
        $options += "/DIR=`"$app`""
    }
    Invoke-Setup $file 'install' $options
    Assert-That (-not (Get-Installed)) 'plain silent setup did not launch the player'
    if ($from) { Assert-Installed $from } else { Assert-Installed $target -Current }
    if ($Suite -like 'junction-*') {
        $outside = Join-Path $downloads 'Outside'
        $junctionPath = $cache
        if ($Suite -eq 'junction-child') {
            $null = New-Item -ItemType Directory -Path "$cache\subfolder"
            $junctionPath = "$cache\subfolder\redirected"
        }
        New-TestJunction $junctionPath $outside
    }
    Set-TestProfile

    switch ($Suite) {
        { $_ -in 'missing', 'legacy-missing' } { Remove-Item -LiteralPath $exe }
        'repair' { Test-Repair }
        'readonly-settings' {
            $config = Get-Item -LiteralPath "$settings\settings.toml"
            $config.IsReadOnly = $true
            Assert-That ((Get-Item -LiteralPath $config.FullName).IsReadOnly) 'settings file is read-only'
        }
        'downgrade' { $releaseHash = (Get-FileHash -LiteralPath $exe).Hash }
        'owner-desktop' {
            Assert-That (-not (Test-Path -LiteralPath $desktopLink)) 'desktop task was off'
            $link = (New-Object -ComObject WScript.Shell).CreateShortcut($desktopLink)
            $link.TargetPath = $candidate
            $link.Description = 'My own shortcut'
            $link.Save()
            (Get-Item -LiteralPath $desktopLink).IsReadOnly = $true
            $linkBytes = [IO.File]::ReadAllBytes($desktopLink)
        }
        'damaged' { [IO.File]::WriteAllText($exe, 'damaged') }
        'log-missing' { Remove-Item -LiteralPath "$app\unins000.dat" }
        'log-damaged' { [IO.File]::WriteAllText("$app\unins000.dat", 'damaged') }
        'busy' { $null = Start-Player $target 'running' }
        'deno' { $blocked = Start-Sidecar }
        'two-copies' {
            $homeDir = Join-Path $downloads 'Other copy'
            $other = Start-OtherCopy $homeDir
        }
    }
    if ($Suite -like 'blocked-stdin-*') { $blocked = Start-Blocked $exe '--preprocess-player' }
    if ($Suite -in 'log-missing', 'log-damaged') {
        $originalSlot = @{}
        foreach ($name in 'unins000.exe', 'unins000.dat') {
            if (Test-Path -LiteralPath "$app\$name") {
                $originalSlot[$name] = (Get-FileHash -LiteralPath "$app\$name").Hash
            }
        }
    }
    if ($Suite -eq 'reinstall') { $from = $target }

    if ($mode -eq 'unlisted') {
        Test-Unlisted
    } elseif ($mode -eq 'uninstaller-lock') {
        Test-UninstallerLock
    } elseif ($mode -eq 'fault') {
        Test-InterruptedSetup
    } elseif ($from) {
        $running = $mode -notin 'stopped', 'blocked'
        if ($running) {
            $first = Start-Player $from $mode
            $tag = (Get-Session).queue_tag
        }
        $options = if ($mode -eq 'silent-italian') { '/LANG=it' } else { '/RELAUNCH' }
        Invoke-Setup $candidate 'update' $options
        if ($running) {
            Assert-That ($first.HasExited -and $first.ExitCode -eq 0) 'old player exited cleanly'
            Assert-That ((Get-Session).queue_tag -ne $tag) 'old player saved the session on exit'
        }
        if ($blocked) { Assert-That $blocked.HasExited 'blocked process ended on update' }
        if ($other) { Assert-That (-not $other.HasExited) 'update left the other copy running' }
        Assert-Installed $target -Current
        if ($mode -eq 'silent-italian') {
            Assert-That (-not (Get-Installed)) 'silent update without /RELAUNCH stayed closed'
            Assert-That ((Get-ItemPropertyValue -LiteralPath $entry -Name 'Inno Setup: Language') -eq 'it') 'Italian setup language'
            $null = Start-Player $target 'running'
        } else {
            Assert-Relaunch $target
        }
        Assert-Kept
        if ($Suite -eq 'downgrade') {
            Invoke-Setup $file 'downgrade' '/RELAUNCH'
            Assert-Installed $from
            Assert-That ((Get-FileHash -LiteralPath $exe).Hash -eq $releaseHash) 'restored the published player'
            Assert-Relaunch $from
            Assert-Kept
        }
        if ($Suite -eq 'owner-desktop') {
            Assert-That ((Get-Item -LiteralPath $desktopLink).IsReadOnly -and
                (Test-Bytes $desktopLink $linkBytes)) 'update left the user shortcut unchanged'
        }
    }

    # Uninstall is a test step. On an earlier failure preserve its evidence
    # and let GitHub discard this machine.
    if ($Suite -like 'held-*' -or $Suite -eq 'missing-helper') { Test-RefusedUninstall }
    Remove-Player
    if ($Suite -like 'junction-*') { Assert-JunctionRemoved }
    if ($Suite -eq 'owner-desktop') {
        Assert-That ((Get-Item -LiteralPath $desktopLink).IsReadOnly -and
            (Test-Bytes $desktopLink $linkBytes)) 'uninstall left the user shortcut unchanged'
        Remove-Item -LiteralPath $desktopLink -Force
    }
    if ($blocked) { Assert-That $blocked.HasExited 'no blocked process after uninstall' }
    if ($other) {
        Assert-That (-not $other.HasExited) 'uninstall left the other copy running'
        Assert-That (Test-Path -LiteralPath "$homeDir\config\settings.toml") 'other settings left alone'
    }
} finally {
    if ($blocked) { $blocked.StandardInput.Dispose() }
    if ($other -and -not $other.HasExited) {
        $other.Kill()
        Assert-That ($other.WaitForExit(5000)) 'test copy stopped'
    }
}
if ($Suite -in 'downgrade', 'kill-after', 'lock-after', 'disk-after') { Test-LegacyRemoval }
Assert-Clean
if ($Suite -like 'kill-after*') {
    Assert-That ($versionAfterCut -eq $target) "Apps reported $target on first launch after interruption"
}
"| $Suite | PASS |" >> $summary
