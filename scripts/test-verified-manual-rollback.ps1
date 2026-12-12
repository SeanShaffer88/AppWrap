param([Parameter(Mandatory = $true)][string]$Executable)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap') {
    throw 'Use the dedicated disposable GitHub-hosted Windows rollback fixture only.'
}
$binary = (Resolve-Path -LiteralPath $Executable).Path
function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }

$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$id = 'aw-rollback-' + [guid]::NewGuid().ToString('N')
$fixture = Join-Path $temp $id
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($fixture)) -ne $temp -or (Test-Path -LiteralPath $fixture)) {
    throw 'Unsafe fixture directory.'
}
$local = Join-Path $fixture 'Local'
$roaming = Join-Path $fixture 'Roaming'
[IO.Directory]::CreateDirectory($local) | Out-Null
[IO.Directory]::CreateDirectory($roaming) | Out-Null
$root = Join-Path $local "Programs\$id"
$state = Join-Path $local "AppWrap\State\$id"
$registration = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$machineKeys = @("HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id", "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\$id")
foreach ($path in @($registration) + $machineKeys) {
    if (Test-Path -LiteralPath $path) { throw 'A fixture registration already exists.' }
}
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$payload = Join-Path $root 'version.txt'
$marker = Join-Path $root 'integration.json'
$key = Join-Path $fixture 'fixture.key'

function Invoke-Cli([string]$Image, [string[]]$Arguments, [int[]]$ExitCodes = @(0)) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Image
    $info.WorkingDirectory = $fixture
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.Environment['LOCALAPPDATA'] = $local
    $info.Environment['APPDATA'] = $roaming
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    foreach ($secret in @('GH_TOKEN', 'GITHUB_TOKEN', 'ACTIONS_RUNTIME_TOKEN')) { $info.Environment.Remove($secret) | Out-Null }
    $info.ArgumentList.Add('--cli')
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "Fixture command '$($Arguments[0])' timed out."
        }
        $output = $out.GetAwaiter().GetResult()
        $diagnostic = $err.GetAwaiter().GetResult()
        if ($process.ExitCode -notin $ExitCodes) {
            throw "Fixture command '$($Arguments[0])' returned $($process.ExitCode), expected $($ExitCodes -join '/'). $diagnostic $output"
        }
        if ($process.ExitCode -eq 0) { return ($output | ConvertFrom-Json) }
        if (-not [string]::IsNullOrWhiteSpace($output)) { throw 'A failed command reported successful output.' }
        return [pscustomobject]@{ exit = $process.ExitCode; error = ($diagnostic | ConvertFrom-Json).error }
    }
    finally { $process.Dispose() }
}

function Package([int]$Major, [string]$Component) {
    $version = "$Major.0.0"
    $source = Join-Path $fixture "Source-$Major"
    [IO.Directory]::CreateDirectory($source) | Out-Null
    [IO.File]::WriteAllText((Join-Path $source 'version.txt'), "Payload $version")
    $extra = "component-$Major.txt"
    [IO.File]::WriteAllText((Join-Path $source $extra), ('x' * (4096 * $Major)))
    $manifest = @{
        schema_version = 1
        package = @{ id = $id; name = "Rollback Test Version $Major"; publisher = "Rollback Test Publisher $Major"; version = $version }
        install = @{ default_scope = 'per_user'; default_dir = '{localappdata}\Programs\{app.id}'; architectures = @('x64'); launch_after_install = $false }
        components = @(@{ id = 'core'; name = 'Core'; required = $true; default = $true }, @{ id = $Component; name = $Component; required = $false; default = $true })
        files = @(@{ source = 'version.txt'; destination = '{app}/version.txt'; component = 'core' }, @{ source = $extra; destination = "{app}/$extra"; component = $Component })
    }
    $file = Join-Path $fixture "Version-$Major.json"
    $image = Join-Path $fixture "Version-$Major-Setup.exe"
    $manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $file -Encoding utf8NoBOM
    $null = Invoke-Cli $binary @('compile', $file, '--root', $source, '--output', $image, '--runtime', $binary, '--signing-key', $key)
    return $image
}

function Read-Installed([int]$Major, [string]$Component, [string]$Image) {
    $expected = "$Major.0.0"
    $record = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
    $entry = Get-ItemProperty -LiteralPath $registration
    $progress = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
    foreach ($key in $machineKeys) {
        if (Test-Path -LiteralPath $key) { throw 'Unexpected machine registration.' }
    }
    if ($record.app_id -ne $id -or $record.scope -ne 'per-user' -or $record.install_root -ne $root -or
        $record.version -ne $expected -or $progress.stage -ne 'complete' -or $progress.version -ne $expected -or
        $record.name -ne $entry.DisplayName -or $record.publisher -ne $entry.Publisher -or $entry.DisplayVersion -ne $expected -or
        $entry.InstallLocation -ne $root -or $record.component_ids.Count -ne 2 -or $record.component_ids -notcontains $Component -or
        (Hash $record.uninstaller) -cne (Hash $Image) -or [IO.File]::ReadAllText($payload) -ne "Payload $expected" -or
        -not (Test-Path -LiteralPath (Join-Path $root "component-$Major.txt") -PathType Leaf)) {
        throw "Version $expected did not produce the intended installation identity."
    }
    return $record
}

$signer = (Invoke-Cli $binary @('keygen', $key)).public_key
if ($signer -notmatch '^[0-9a-fA-F]{64}$') { throw 'Unexpected public key.' }
$flags = @('--scope', 'user', '--silent', '--no-launch', '--trusted-key', $signer)
$v1 = Package 1 'first-component'
$v2 = Package 2 'second-component'
$v3 = Package 3 'third-component'
foreach ($candidate in @($v1, $v2, $v3)) {
    $verified = Invoke-Cli $candidate @('verify', $candidate, '--trusted-key', $signer)
    if (-not $verified.trusted -or $verified.id -ne $id) { throw 'Fixture package verification failed.' }
}
$null = Invoke-Cli $v1 (@('install', $v1) + $flags)
$old = Read-Installed 1 'first-component' $v1
$oldReceipt = Hash $receipt
$oldBinary = Hash $old.uninstaller
[IO.File]::WriteAllText($marker, '{"fixture":"original user marker"}')
$markerHash = Hash $marker
$extraOne = Join-Path $root 'component-1.txt'
$extraTwo = Join-Path $root 'component-2.txt'
$payload1 = Hash $payload
$component1 = Hash $extraOne

$null = Invoke-Cli $v2 (@('install', $v2) + $flags)
$newer = Read-Installed 2 'second-component' $v2
$currentJournalHash = Hash $journal
$versions = Invoke-Cli $v2 @('rollback', 'list', $v2, '--trusted-key', $signer)
if ($versions -notcontains '1.0.0') { throw 'The live preceding backup was not listed.' }
$versionKey = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('1.0.0'))).ToLowerInvariant()
$backup = Join-Path $state "Versions\verified-v2\$versionKey\0000000000000001\payload"
$sidecar = Get-Content -Raw -LiteralPath (Join-Path "$backup.integration" 'snapshot.json') | ConvertFrom-Json
$prior = $sidecar.snapshot.arp
if ($prior.app_id -ne $id -or $prior.version -ne '1.0.0' -or $prior.publisher -ne $old.publisher -or
    $prior.component_ids -notcontains 'first-component' -or $prior.estimated_size -ne $old.estimated_size -or
    (Hash (Join-Path $backup 'version.txt')) -cne $payload1 -or (Hash (Join-Path $backup 'integration.json')) -cne $markerHash) {
    throw 'The preceding snapshot did not preserve the first package identity and data; no manual result can be qualified.'
}
Write-Output 'Installed 1.0.0 and upgraded to 2.0.0 with different component sets, app names, publishers, file sizes and signed images. Backup contains the 1.0.0 identity and actual old files.'

function Current-Hashes {
    @($payload, $marker, $receipt, $journal, $newer.uninstaller) | ForEach-Object { Hash $_ }
}
$priorImage = Join-Path "$backup.integration" 'prior-installer.exe'
$priorImageHash = Hash $priorImage
if ($priorImageHash -cne $oldBinary) { throw 'The previous registered image was not saved.' }
$versionTwo = Current-Hashes
$versionTwoEntry = Get-ItemProperty -LiteralPath $registration
$rollback = @('rollback', 'to', $v2, '1.0.0', '--trusted-key', $signer)
$preview = Invoke-Cli $v2 ($rollback + @('--dry-run'))
if (-not $preview.dry_run -or $preview.planned_rollback -ne '1.0.0' -or
    (Compare-Object $versionTwo (Current-Hashes) -SyncWindow 0) -or
    (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
    throw 'A rollback preview changed the existing install.'
}
Write-Output 'Verified rollback preview did not modify the current install, uninstaller, receipt or journal.'

$hiddenImage = "$priorImage.temporary-test"
Move-Item -LiteralPath $priorImage -Destination $hiddenImage
$refusedProof = Invoke-Cli $v2 $rollback @(1)
Move-Item -LiteralPath $hiddenImage -Destination $priorImage
if (-not $refusedProof.error.message -or (Hash $priorImage) -cne $priorImageHash -or
    (Compare-Object $versionTwo (Current-Hashes) -SyncWindow 0) -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -cne $versionTwoEntry.UninstallString -or
    (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
    throw 'Unavailable previous installer identity changed the live install.'
}
Write-Output 'Unavailable previous signed image refused before creating a rollback stage or changing the live install.'

$userAdded = Join-Path $root 'new-user-file.txt'
[IO.File]::WriteAllText($userAdded, 'A new file added after version two was installed.')
$userHash = Hash $userAdded
$refusedUser = Invoke-Cli $v2 $rollback @(1)
if ($refusedUser.error.message -notlike '*outside the verified installer payload*' -or (Hash $userAdded) -cne $userHash -or
    (Compare-Object $versionTwo (Current-Hashes) -SyncWindow 0) -or
    (Get-ItemProperty -LiteralPath $registration).Publisher -cne $versionTwoEntry.Publisher -or
    (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
    throw 'Unproved user file changed the live install or was not retained.'
}
[IO.File]::Delete($userAdded)
Write-Output 'An unproved user file added after upgrade refused before any rollback mutation and retained its exact bytes.'

# The user-facing Setup entry point loads its own overlay during rollback.
# The standalone compiler exe would fail earlier for lack of an overlay.
$rolled = Invoke-Cli $v2 $rollback
if ($rolled.rolled_back -ne '1.0.0') { throw 'The rollback entry point did not report completion.' }
$after = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$afterJournal = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$arp = Get-ItemProperty -LiteralPath $registration
$inventoryOk = (Hash $payload) -ceq $payload1 -and (Hash $marker) -ceq $markerHash -and
    (Hash $extraOne) -ceq $component1 -and -not (Test-Path -LiteralPath $extraTwo)
$arpCount = @(Get-ChildItem -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' | Where-Object PSChildName -EQ $id).Count
foreach ($key in $machineKeys) { if (Test-Path -LiteralPath $key) { $arpCount++ } }
$identity = Invoke-Cli $binary @('verify', $after.uninstaller, '--trusted-key', $signer)
$receiptOk = (Hash $receipt) -ceq $oldReceipt -and $after.component_ids -contains 'first-component' -and $after.publisher -ceq $old.publisher
$arpOk = $arpCount -eq 1 -and $arp.DisplayVersion -eq '1.0.0' -and $arp.DisplayName -ceq $old.name -and
    $arp.Publisher -ceq $old.publisher -and $arp.InstallLocation -eq $root -and $arp.EstimatedSize -eq [math]::Floor($old.estimated_size / 1024)
$journalOk = ($afterJournal.stage -eq 'complete' -and $afterJournal.version -eq '1.0.0') -or
    ($afterJournal.stage -eq 'rolled_back' -and $afterJournal.previous_version -eq '1.0.0')
$imageOk = $identity.trusted -and $identity.version -eq '1.0.0' -and (Hash $after.uninstaller) -ceq $oldBinary
Write-Output "Manual rollback returned success. Older payload/components/ordinary integration.json restored byte for byte: $inventoryOk."
Write-Output "Receipt agrees with prior bytes and identity: $receiptOk. Reported $($after.version), publisher '$($after.publisher)', components $($after.component_ids -join ', '), size $($after.estimated_size); expected publisher '$($prior.publisher)', components $($prior.component_ids -join ', '), size $($prior.estimated_size)."
Write-Output "Installed Apps count: $arpCount. Registry identity agrees with prior: $arpOk. It reports $($arp.DisplayVersion), '$($arp.DisplayName)', '$($arp.Publisher)'."
Write-Output "Journal agrees with restored predecessor: $journalOk. Recorded $($afterJournal.stage) for $($afterJournal.version); unchanged from the 2.0.0 install: $((Hash $journal) -ceq $currentJournalHash)."
Write-Output "Registered uninstall image agrees with prior: $imageOk. Signed recorded image reports $($identity.version); expected 1.0.0. It was not executed."

$beforeRetry = @($payload, $marker, $extraOne, $receipt, $journal, $after.uninstaller) | ForEach-Object { Hash $_ }
$retry = Invoke-Cli $v3 (@('install', $v3) + $flags) @(0, 1)
$nextOk = $retry.exit -ne 1
if ($nextOk) {
    $later = Read-Installed 3 'third-component' $v3
    if ($later.previous_version -ne '1.0.0' -or (Hash $marker) -cne $markerHash) { throw 'Version 3.0.0 did not use the restored app as its predecessor.' }
    Write-Output 'A subsequent 3.0.0 upgrade used the 1.0.0 predecessor.'
} else {
    $afterRetry = @($payload, $marker, $extraOne, $receipt, $journal, $after.uninstaller) | ForEach-Object { Hash $_ }
    $registrationAfter = Get-ItemProperty -LiteralPath $registration
    $unchanged = -not (Compare-Object -ReferenceObject $beforeRetry -DifferenceObject $afterRetry -SyncWindow 0) -and
        $registrationAfter.DisplayVersion -eq $arp.DisplayVersion -and $registrationAfter.Publisher -ceq $arp.Publisher -and
        $registrationAfter.UninstallString -ceq $arp.UninstallString
    Write-Output "Subsequent 3.0.0 upgrade refused: $($retry.error.message). Did not change app, receipt, journal, or registration: $unchanged."
    if (-not $unchanged -or $retry.error.message -notlike '*journal, receipt, and install folder do not agree*') { throw 'Unexpected later-upgrade failure.' }
}
if (-not ($inventoryOk -and $receiptOk -and $arpOk -and $journalOk -and $imageOk -and $nextOk)) {
    throw 'Manual rollback consistency is not qualified. See independently reported results above.'
}
