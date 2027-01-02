# Sourced by run-on-runner.ps1 after its hosted-machine and empty-profile checks.
function Assert-Neighbours([switch]$Only) {
    foreach ($name in $neighbours.Keys) {
        Assert-That (Test-Bytes "$app\$name" $neighbours[$name]) "every byte of $name unchanged"
    }
    if ($Only) {
        $items = @(Get-ChildItem -LiteralPath $app -Force)
        Assert-That ($items.Count -eq $neighbours.Count) 'only the expected neighbours remain'
    }
}

function Test-SharedFolder {
    $neighbours = @{'other.bin' = [byte[]](3, 0, 7, 255)}
    if ($Suite -eq 'shared-stage') {
        $neighbours['featherplay.new'] = [byte[]](0, 10, 13, 22, 255, 0)
    } else {
        foreach ($name in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
            $neighbours[$name] = [Text.Encoding]::Unicode.GetBytes("private $name`0")
        }
    }
    $first = if ($Suite -eq 'shared-update') { Get-ReleaseSetup '0.14.0' } else { $candidate }
    $null = New-Item -ItemType Directory -Path $app
    if ($Suite -eq 'shared-stage') {
        foreach ($name in $neighbours.Keys) { [IO.File]::WriteAllBytes("$app\$name", $neighbours[$name]) }
    }
    Invoke-Setup $first 'install' $manual
    if ($Suite -ne 'shared-stage') {
        foreach ($name in $neighbours.Keys) { [IO.File]::WriteAllBytes("$app\$name", $neighbours[$name]) }
    }
    Set-TestProfile
    if ($Suite -eq 'shared-update') { Invoke-Setup $candidate 'update' }
    Assert-Neighbours
    Assert-Installed $target -Current
    $null = Start-Player $target 'running'
    Assert-Neighbours
    if ($Suite -eq 'shared-stage') {
        Invoke-Setup $candidate 'update' '/RELAUNCH'
        Assert-Relaunch $target
        Assert-Neighbours
    }
    Assert-Kept
    Remove-Player
}

function Test-FirstRefusal {
    $neighbours = @{'other.bin' = [byte[]](1, 0, 255, 34, 128, 13, 10)}
    if ($Suite -like 'stats-*') {
        $neighbours[[IO.Path]::GetFileName($history)] = $historyBytes
    } elseif ($Suite -eq 'collision-player') {
        $neighbours['featherplay.exe'] = (Get-ReferencePayload)['featherplay.exe']
    } else {
        $name = switch ($Suite) {
            'collision-license' { 'LICENSE.txt' }
            'collision-notices' { 'THIRD_PARTY.txt' }
            'collision-helper' { 'featherplay-cleanup.exe' }
            default { throw 'Unknown collision case' }
        }
        $neighbours[$name] = [byte[]](255, 254, 0, 1, 128, 10)
    }
    $null = New-Item -ItemType Directory -Path $app
    foreach ($name in $neighbours.Keys) { [IO.File]::WriteAllBytes("$app\$name", $neighbours[$name]) }
    $destination = $app
    if ($Suite -eq 'stats-link') {
        $destination = "$downloads\Alias"
        $null = New-Item -ItemType Junction -Path $destination -Target $app
    }
    $process = Start-Setup $candidate 'refused' @("/DIR=`"$destination`"", '/TASKS=desktopicon')
    Assert-That ($process.WaitForExit(120000)) 'setup ended'
    Write-Host "First install exit $($process.ExitCode), registered $(Test-Path -LiteralPath $entry)"
    Assert-Neighbours -Only
    Assert-That ($process.ExitCode -eq 3) 'setup refused the destination before installation'
    if ($Suite -eq 'stats-link') {
        Assert-That ((Get-Item -LiteralPath $destination).Target -eq $app) 'junction still points at history'
    }
}

function Test-ExistingStats {
    Invoke-Setup (Get-ReleaseSetup '0.14.0') 'install' $manual
    Assert-Installed '0.14.0'
    Set-TestProfile
    $neighbours = @{'other.bin' = [byte[]](33, 134, 0, 10, 44)}
    [IO.File]::WriteAllBytes("$app\other.bin", $neighbours['other.bin'])
    $neighbours[[IO.Path]::GetFileName($history)] = $historyBytes
    Invoke-Setup $candidate 'update' '/RELAUNCH'
    Assert-Relaunch $target
    Assert-Installed $target -Current
    Assert-Kept
    Assert-Neighbours
    Remove-Player
    Assert-That (Select-String -Quiet -LiteralPath "$logs\uninstall.log" -SimpleMatch "Files remain in $app") 'removal reported the folder it left'
}

function Test-RelaunchDestination {
    if ($Suite -eq 'relaunch-move') {
        $previous = "$downloads\Previous"
        Invoke-Setup (Get-ReleaseSetup '0.14.0') 'install' @("/DIR=`"$previous`"", '/TASKS=desktopicon')
        $original = [IO.File]::ReadAllBytes("$previous\featherplay.exe")
    }
    Set-TestProfile
    Invoke-Setup $candidate 'relaunch' ($manual + '/RELAUNCH')
    Assert-Installed $target -Current
    Wait-Until { Get-Process -Name featherplay -ErrorAction SilentlyContinue } 'a player after successful /RELAUNCH'
    $players = @(Get-Process -Name featherplay)
    Assert-That ($players.Count -eq 1 -and $players[0].Path -eq $exe) 'only the newly registered destination launched'
    Assert-Relaunch $target
    Assert-Kept
    Remove-Player
    if ($Suite -eq 'relaunch-move') {
        Assert-That (Test-Bytes "$previous\featherplay.exe" $original) 'previous player unchanged'
    }
}

function Test-SlowSave {
    Invoke-Setup $candidate 'install' $manual
    Set-TestProfile
    $slow = "$artifact\gate\slow.exe"
    Assert-That ((Get-FileHash $slow).Hash -eq (Get-Content "$artifact\gate\slow.sha256")) 'slow player SHA-256'
    Copy-Item -LiteralPath $slow -Destination $exe -Force
    $marker = "$downloads\saved"
    $first = Start-Process -FilePath $exe -Environment @{ INSTALLER_TEST_SAVE = $marker } -PassThru
    Wait-Player $first $target 'running'
    $tag = (Get-Session).queue_tag
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Invoke-Setup $candidate 'update' '/RELAUNCH'
    Write-Host "Old player exit $($first.ExitCode), final write $([IO.File]::Exists($marker))"
    Assert-That ($first.HasExited -and $first.ExitCode -eq 0 -and $clock.Elapsed.TotalSeconds -ge 11 -and
        [IO.File]::Exists($marker) -and (Get-Session).queue_tag -ne $tag) 'player saved and exited cleanly after the eleven-second delay'
    Assert-Installed $target -Current
    Assert-Relaunch $target
    Assert-Kept
    Remove-Player
}

function Test-Gate {
    $instrumented = "$artifact\gate\setup.exe"
    Assert-That ((Get-FileHash $instrumented).Hash -eq (Get-Content "$artifact\gate\setup.sha256")) 'barrier setup SHA-256'
    Invoke-Setup $instrumented 'install' $manual
    Assert-Installed $target -Current
    Set-TestProfile
    $registration = Get-Registration
    $files = Get-InstallHashes
    $journal = "$app\unins000.dat"
    $before = Get-Item -LiteralPath $journal
    $length = $before.Length
    $modified = $before.LastWriteTimeUtc
    $otherFiles = Get-InstallHashes -Except $journal
    $folder = (New-Item -ItemType Directory -Path "$downloads\Barrier").FullName
    $contenders = @{}
    try {
        foreach ($side in 'left', 'right') {
            $program = if ($side -eq 'right' -and $Suite -eq 'race-uninstall') { Get-Uninstaller } else { $instrumented }
            $options = $silent + "/LOG=`"$logs\$side.log`""
            $contenders[$side] = Start-Process -FilePath $program -ArgumentList $options -PassThru -Environment @{
                INSTALLER_TEST_BARRIER = $folder
                INSTALLER_TEST_SIDE = $side
            }
        }
        Wait-Until { [IO.File]::Exists("$folder\left.ready") -and [IO.File]::Exists("$folder\right.ready") } 'both arrivals at the gate'
        Assert-That (-not $contenders.left.HasExited -and -not $contenders.right.HasExited -and
            -not (Get-ChildItem -LiteralPath $folder -Filter '*.won')) 'both processes together at the gate'
        [IO.File]::WriteAllText("$folder\go", '1')
        Wait-Until {
            ($contenders.left.HasExited -or [IO.File]::Exists("$folder\left.won")) -and
                ($contenders.right.HasExited -or [IO.File]::Exists("$folder\right.won"))
        } 'a refusal or two admissions'
        $admitted = @(Get-ChildItem -LiteralPath $folder -Filter '*.won')
        Assert-That ($admitted.Count -eq 1) "one admission before release (observed $($admitted.Count))"
        $winner = $admitted[0].BaseName
        $loser = if ($winner -eq 'left') { 'right' } else { 'left' }
        $rejected = $contenders[$loser]
        Assert-That ($rejected.HasExited -and $rejected.ExitCode -eq 1 -and -not $contenders[$winner].HasExited) "$loser refused while $winner still owns the gate"
        $removing = $winner -eq 'right' -and $Suite -eq 'race-uninstall'
        $locked = $false
        if ($removing) {
            # The second phase may already have the uninstall log exclusively
            # open. Only a sharing violation permits the metadata check.
            try { [IO.File]::Open($journal, 'Open', 'Read', 'ReadWrite, Delete').Dispose() }
            catch [IO.IOException] {
                if (($_.Exception.HResult -band 65535) -ne 32) { throw }
                $locked = $true
            }
        }
        if ($locked) {
            $current = Get-Item -LiteralPath $journal
            Assert-That ($current.Length -eq $length -and $current.LastWriteTimeUtc -eq $modified) 'locked uninstall log has the original size and write time'
            Assert-That ((Get-InstallHashes -Except $journal) -ceq $otherFiles) 'all other program and shortcut hashes unchanged'
        } else {
            Assert-That ((Get-InstallHashes) -ceq $files) 'all program and shortcut hashes unchanged'
        }
        Assert-That ((Get-Registration) -ceq $registration) 'no changes to Apps before release'
        Assert-Installed $target -Current
        Assert-Kept
        [IO.File]::WriteAllText("$folder\finish", '1')
        $successful = $contenders[$winner]
        if ($removing) {
            Wait-Uninstall $successful
            Assert-That ($successful.ExitCode -eq 0 -and -not (Test-Path -LiteralPath $app)) 'winning uninstall removed the program'
        } else {
            Assert-That ($successful.WaitForExit(120000) -and $successful.ExitCode -eq 0) 'winning setup finished'
            Assert-Installed $target -Current
            Assert-Kept
            Remove-Player
        }
    } finally {
        # If both entered, abort both at the barrier before either can write.
        [IO.File]::WriteAllText("$folder\stop", '1')
    }
}

function Get-StartTarget {
    # Inspect a copy under a new name each time to avoid cached properties.
    $name = [guid]::NewGuid().ToString('N') + '.lnk'
    Copy-Item -LiteralPath $startLink -Destination "$downloads\$name"
    $shell = New-Object -ComObject Shell.Application
    $item = $shell.NameSpace($downloads).ParseName($name)
    Assert-That ($item.ExtendedProperty('System.AppUserModel.ID') -ceq 'featherplay.featherplay') 'Start link carries the installed app ID'
    $item.GetLink.Path
}

function Assert-ShellOwner {
    # The player takes it back in the background.
    Wait-Until { (Get-StartTarget) -eq $exe } 'the installed player to own Start'
    Assert-That ([Linq.Enumerable]::SequenceEqual[byte](
        (Get-ItemPropertyValue -LiteralPath $approved -Name featherplay), $approval)) 'startup approval unchanged'
    Assert-That (Test-Path -LiteralPath $identity) 'installed app identity remains registered'
    Assert-Installed $target -Current
    Assert-Kept
}

function Test-LooseCopy {
    $loose = "$downloads\featherplay.exe"
    $old = $Suite -eq 'loose-old'
    $version = if ($old) { '0.14.0' } else { $target }
    $first = if ($old) { Get-ReleaseSetup $version } else { $candidate }
    Invoke-Setup $first 'install' $manual
    $original = [IO.File]::ReadAllBytes($exe)
    [IO.File]::WriteAllBytes($loose, $original)
    if ($old) { Invoke-Setup $candidate 'update' }
    Set-TestProfile
    $approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
    $approval = [byte[]](3, 0, 0, 0, 11, 12, 13, 14, 15, 16, 17, 1)
    if (-not (Test-Path -LiteralPath $approved)) { $null = New-Item -Path $approved -Force }
    Set-ItemProperty -LiteralPath $approved -Name featherplay -Value $approval -Type Binary
    $identity = 'HKCU:\Software\Classes\AppUserModelId\featherplay.featherplay'
    # Establish the installed registration, then close through a normal silent update.
    $installed = Start-Player $target 'running'
    Invoke-Setup $candidate 'close'
    Assert-That ($installed.HasExited -and $installed.ExitCode -eq 0) 'installed player closed cleanly'
    Assert-ShellOwner
    Assert-That (-not (Test-Path Env:FEATHERPLAY_HOME)) 'both copies use the default profile'
    if ($Suite -eq 'loose-unregister') {
        $process = Start-Process -FilePath $loose -ArgumentList '--unregister' -PassThru
        Assert-That ($process.WaitForExit(30000) -and $process.ExitCode -eq 0) 'loose unregister finished'
        Assert-ShellOwner
    } else {
        $copy = Start-Process -FilePath $loose -PassThru
        try {
            Wait-Player $copy $version 'running'
            if ($old) {
                $changed = (Get-StartTarget) -eq $loose
                $redirected = (Get-ItemPropertyValue -LiteralPath $run -Name featherplay) -eq "`"$loose`" --autostart"
                Write-Host "Loose 0.14.0 redirected Start $changed, sign-in startup $redirected"
                "| Loose 0.14.0 | redirected Start $changed, sign-in startup $redirected |" >> $summary
            } else {
                Assert-ShellOwner
            }
            $before = Get-InstallHashes
            $registration = Get-Registration
            $attempt = Start-Uninstall 'in-use'
            Wait-Uninstall $attempt
            Assert-That ($attempt.ExitCode -eq 1 -and -not $copy.HasExited -and
                $before -ceq (Get-InstallHashes) -and $registration -ceq (Get-Registration)) 'removal refused while the loose copy owns the profile'
            Assert-Credentials
            if (-not $old) { Assert-ShellOwner }
        } finally {
            if (-not $copy.HasExited) { $copy.Kill() }
            Assert-That ($copy.WaitForExit(5000)) 'loose test player stopped'
        }
    }
    $null = Start-Player $target 'running'
    Assert-ShellOwner
    Remove-Player
    Assert-That (Test-Bytes $loose $original) 'every byte of the loose player unchanged'
}

function Test-ForeignLog {
    # Even an empty log must not turn a first installation into a repair.
    $empty = "$downloads\Empty log"
    $null = New-Item -ItemType Directory -Path $empty
    $licence = [byte[]](9, 0, 223, 12, 0, 255)
    [IO.File]::WriteAllBytes("$empty\LICENSE.txt", $licence)
    [IO.File]::WriteAllBytes("$empty\unins000.dat", [byte[]]::new(0))
    $attempt = Start-Setup $candidate 'empty-log' @("/DIR=`"$empty`"")
    Assert-That ($attempt.WaitForExit(120000) -and $attempt.ExitCode -eq 3) 'empty log did not allow overwriting the licence'
    Assert-That ((Test-Bytes "$empty\LICENSE.txt" $licence) -and (Test-Bytes "$empty\unins000.dat" ([byte[]]::new(0))) -and
        @(Get-ChildItem -LiteralPath $empty -Force).Count -eq 2) 'unchanged licence and empty log only'
    Assert-Clean
    $foreign = "$artifact\gate\other.exe"
    Assert-That ((Get-FileHash $foreign).Hash -eq (Get-Content "$artifact\gate\other.sha256")) 'neighbour installer SHA-256'
    Invoke-Setup $foreign 'neighbour' @("/DIR=`"$app`"")
    $neighbours = @{}
    foreach ($file in Get-ChildItem -LiteralPath $app -Force -File) {
        $neighbours[$file.Name] = [IO.File]::ReadAllBytes($file.FullName)
    }
    Assert-That ($neighbours.ContainsKey('unins000.dat') -and $neighbours['unins000.dat'].Length -gt 0 -and
        $neighbours.ContainsKey('unins000.exe') -and $neighbours.ContainsKey('LICENSE.txt') -and
        -not (Test-Path -LiteralPath $entry)) 'unrelated installation with a real uninstall log and licence'
    $attempt = Start-Setup $candidate 'refused' $manual
    Assert-That ($attempt.WaitForExit(120000)) 'setup ended in the occupied destination'
    Assert-Neighbours -Only
    Assert-That ($attempt.ExitCode -eq 3) 'a different uninstall log did not allow overwriting the licence'
}

function Test-SurvivingHelper {
    Invoke-Setup $candidate 'install' $manual
    Assert-Installed $target -Current
    Set-TestProfile
    $program = "$app\featherplay-cleanup.exe"
    $instrumented = "$artifact\gate\helper.exe"
    Assert-That ((Get-FileHash $instrumented).Hash -eq (Get-Content "$artifact\gate\helper.sha256")) 'paused helper SHA-256'
    Copy-Item -LiteralPath $instrumented -Destination $program -Force
    $folder = (New-Item -ItemType Directory -Path "$downloads\Removal").FullName
    $first = Start-Process -FilePath (Get-Uninstaller) -ArgumentList ($silent + "/LOG=`"$logs\parent.log`"") `
        -Environment @{ INSTALLER_TEST_REMOVAL = $folder } -PassThru
    try {
        Wait-Until { [IO.File]::Exists("$folder\ready") -and (Get-Item -LiteralPath "$folder\ready").Length -gt 0 } 'helper past preflight'
        $helperId = [int](Get-Content -LiteralPath "$folder\ready")
        $helper = Get-Process -Id $helperId
        $null = $helper.SafeHandle
        $child = Get-CimInstance Win32_Process -Filter "ProcessId=$helperId"
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($child.ParentProcessId)"
        Assert-That ($helper.Path -eq $program -and $child.CommandLine.Contains('--uninstall-cleanup') -and
            ($parent.ProcessId -eq $first.Id -or $parent.ParentProcessId -eq $first.Id)) 'helper belongs to this test uninstall'
        $owner = Get-Process -Id $parent.ProcessId
        $owner.Kill()
        Assert-That ($owner.WaitForExit(5000) -and $first.WaitForExit(10000) -and -not $helper.HasExited) 'only the helper is still running'
        $attempt = Start-Setup $candidate 'during-removal' $manual
        Assert-That ($attempt.WaitForExit(20000) -and $attempt.ExitCode -eq 1 -and -not $helper.HasExited) 'setup refused while the surviving helper owns the gate'
        Assert-Installed $target -Current
        Assert-Kept
    } finally {
        [IO.File]::WriteAllText("$folder\finish", '1')
    }
    Assert-That ($helper.WaitForExit(60000) -and $helper.ExitCode -eq 73 -and
        -not (Test-Path -LiteralPath $exe) -and -not (Test-Path -LiteralPath $settings) -and
        -not (Test-Path -LiteralPath $cache)) 'surviving helper finished removing the player and profile'
    $stored = cmdkey.exe /list
    Assert-That ($LASTEXITCODE -eq 0 -and -not ($stored -match '\.featherplay\s*$')) 'no dummy credentials left before repair'
    Invoke-Setup $candidate 'repair' $manual
    Assert-Installed $target -Current
    Set-TestProfile
    $null = Start-Player $target 'running'
    Assert-Kept
    Remove-Player
}

function Test-ProfileRoundTrip($SetupFile, $Version) {
    Invoke-Setup (Get-ReleaseSetup '0.14.0') 'install' $manual
    Set-TestProfile
    $previous = Start-Player '0.14.0' 'running'
    Invoke-Setup $SetupFile 'update' '/RELAUNCH'
    Assert-That $previous.HasExited 'original player closed'
    Assert-Relaunch $Version
    Assert-Installed $Version -Current:($SetupFile -eq $candidate)
    Assert-Kept
    Remove-Player
    Assert-That (-not [InstallerTest.TestProfile]::LegacyTailIntact()) 'removed the legacy tail above 63'
}

function Invoke-InstallerCase {
    $app = if ($Suite -like 'stats-*') { "$settings\stats" } else { "$downloads\Installed" }
    if (Test-Path -LiteralPath $app) { throw 'Expected an unused destination' }
    $exe = "$app\featherplay.exe"
    $manual = @("/DIR=`"$app`"", '/TASKS=desktopicon')
    switch -Regex ($Suite) {
        '^shared-(start|update|stage)$' { Test-SharedFolder }
        '^(stats-(first|link)|collision-(player|helper|license|notices))$' { Test-FirstRefusal }
        '^stats-existing$' { Test-ExistingStats }
        '^relaunch-(first|move)$' { Test-RelaunchDestination }
        '^slow-save$' { Test-SlowSave }
        '^profile$' { Test-ProfileRoundTrip $candidate $target }
        '^foreign-log$' { Test-ForeignLog }
        '^surviving-helper$' { Test-SurvivingHelper }
        '^race-(setup|uninstall)$' { Test-Gate }
        '^loose-(current|old|unregister)$' { Test-LooseCopy }
        default { throw "Unknown case $Suite" }
    }
    if ($Suite -like 'stats-*') {
        # Only the checked neighbours may remain. Keep that fixture outside
        # the profile so Assert-Clean still checks the entire data tree.
        Move-Item -LiteralPath $app -Destination "$downloads\Original"
        [IO.Directory]::Delete($settings, $false)
    }
}
