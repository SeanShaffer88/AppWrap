param(
    [Parameter(Mandatory = $true)]
    [string]$Executable
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP) {
    throw 'The real upgrade fixture requires a disposable GitHub-hosted Windows runner.'
}
$binary = (Resolve-Path -LiteralPath $Executable).Path
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$id = 'appwrap-upgrade-fixture-' + [guid]::NewGuid().ToString('N')
$fixture = Join-Path $temp $id
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($fixture)) -ne $temp -or (Test-Path -LiteralPath $fixture)) {
    throw 'Unexpected fixture directory.'
}
$local = Join-Path $fixture 'local'
$root = Join-Path $local "Programs\$id"
$state = Join-Path $local "AppWrap\State\$id"
$registration = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$machineRegistration = "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
if ((Test-Path -LiteralPath $registration) -or (Test-Path -LiteralPath $machineRegistration)) {
    throw 'A fixture registration already exists.'
}
[IO.Directory]::CreateDirectory($local) | Out-Null
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$payload = Join-Path $root 'proof.txt'
$userFile = Join-Path $root 'user-note.txt'
$userIntegrationFile = Join-Path $root 'integration.json'
$key = Join-Path $fixture 'fixture.key'
$useSetupImage = $false

function Invoke-Cli([string[]]$Arguments, [int]$ExpectedExit = 0) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = if ($useSetupImage -and $Arguments[0] -eq 'install') {
        $Arguments[1]
    } elseif ($useSetupImage -and $Arguments[0] -eq 'rollback') {
        $Arguments[2]
    } else {
        $binary
    }
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.Environment['LOCALAPPDATA'] = $local
    $info.Environment['APPWRAP_HEADLESS'] = '1'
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
        if ($process.ExitCode -ne $ExpectedExit) {
            throw "Fixture command '$($Arguments[0])' returned $($process.ExitCode), expected $ExpectedExit. $diagnostic $output"
        }
        if ($ExpectedExit -eq 0) {
            return ($output | ConvertFrom-Json)
        }
        if (-not [string]::IsNullOrWhiteSpace($output)) {
            throw 'A failed command reported successful output.'
        }
        return ($diagnostic | ConvertFrom-Json).error
    }
    finally {
        $process.Dispose()
    }
}

function Package([string]$Name, [string]$Version, [switch]$FailLaunch, [switch]$FinishRollback) {
    $source = Join-Path $fixture "$Name-source"
    [IO.Directory]::CreateDirectory($source) | Out-Null
    [IO.File]::WriteAllText((Join-Path $source 'proof.txt'), "Fixture $Version")
    $manifest = @{
        schema_version = 1
        package = @{ id = $id; name = 'AppWrap synthetic upgrade'; version = $Version; publisher = 'AppWrap CI' }
        install = @{ default_scope = 'per_user'; default_dir = '{localappdata}\Programs\{app.id}'; architectures = @('x64'); launch_after_install = $FailLaunch.IsPresent }
        components = @(@{ id = 'core'; name = 'Core'; required = $true; default = $true })
        files = @(@{ source = 'proof.txt'; destination = '{app}\proof.txt'; component = 'core' })
    }
    if ($FinishRollback) {
        $manifest.finish = @(@{ type = 'rollback'; description = 'Roll back' })
    }
    if ($FailLaunch) {
        # Deliberately not a PE. Windows refuses to launch it; no test program
        # runs, and the failure is after the new receipt and registration.
        $manifest.package.main_executable = 'not-an-executable.exe'
        [IO.File]::WriteAllText((Join-Path $source 'not-an-executable.exe'), 'Inert text. This is not a program.')
        $manifest.files += @{ source = 'not-an-executable.exe'; destination = '{app}\not-an-executable.exe'; component = 'core' }
    }
    $file = Join-Path $fixture "$Name.json"
    $installer = Join-Path $fixture "$Name Setup.exe"
    $manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $file -Encoding utf8
    $null = Invoke-Cli @('compile', $file, '--root', $source, '--output', $installer, '--runtime', $binary, '--signing-key', $key)
    return $installer
}

function Check-Installed([string]$Version) {
    $record = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
    $arp = Get-ItemProperty -LiteralPath $registration
    if ($record.app_id -ne $id -or $record.version -cne $Version -or $record.install_root -ne $root -or
        $record.scope -ne 'per-user' -or $arp.DisplayVersion -cne $Version -or $arp.InstallLocation -ne $root -or
        [IO.File]::ReadAllText($payload) -ne "Fixture $Version" -or
        [IO.File]::ReadAllText($userFile) -ne 'Preserve this user file.' -or (Test-Path -LiteralPath $machineRegistration)) {
        throw "The installed files, receipt, and single registration disagree. Expected $Version; receipt $($record.version); registration $($arp.DisplayVersion)."
    }
}

$keyResult = Invoke-Cli @('keygen', $key)
if ($keyResult.public_key -notmatch '^[a-fA-F0-9]{64}$') { throw 'Unexpected fixture public key.' }
$flags = @('--scope', 'user', '--silent', '--trusted-key', $keyResult.public_key)
$v1 = Package 'Version 1' '1.0.0'
$v2 = Package 'Version 2' '2.0.0'
$failedV2 = Package 'Failed version 2' '2.0.0' -FailLaunch
$first = Invoke-Cli (@('install', $v1, '--no-launch') + $flags)
if ($first.isDryRun -or $first.version -ne '1.0.0' -or $first.installRoot -ne $root) {
    throw 'The previous package did not install in the fixture.'
}
[IO.File]::WriteAllText($userFile, 'Preserve this user file.')
[IO.File]::WriteAllText($userIntegrationFile, '{"fixture_user_data":"Keep this integration file."}')
$userIntegrationHash = (Get-FileHash -LiteralPath $userIntegrationFile -Algorithm SHA256).Hash
Check-Installed '1.0.0'
$oldReceipt = (Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash
$oldJournal = (Get-FileHash -LiteralPath $journal -Algorithm SHA256).Hash
$oldCommand = (Get-ItemProperty -LiteralPath $registration).UninstallString
if ((Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json).stage -ne 'complete') { throw 'Expected a completed predecessor.' }

$repeat = Invoke-Cli (@('install', $v1, '--no-launch') + $flags) 1
$resume = Invoke-Cli (@('install', $v1, '--resume', '--no-launch') + $flags) 1
if ($repeat.message -notlike '*this version is already installed*' -or $resume.message -notlike '*last install has finished*' -or
    (Get-FileHash -LiteralPath $journal -Algorithm SHA256).Hash -ne $oldJournal -or
    (Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash -ne $oldReceipt) {
    throw 'The refusal changed the completed journal or receipt.'
}

# Force a refusal before any install payload or registration can change.
# The previous install has no rollback directory yet; use an inert file
# in just this fixture to make backup preparation fail deterministically.
$preflightObstacle = Join-Path $state 'Versions\verified-v2'
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($preflightObstacle)) | Out-Null
if (Test-Path -LiteralPath $preflightObstacle) { throw 'Unexpected preflight obstacle.' }
[IO.File]::WriteAllText($preflightObstacle, 'Keep this fixture file.')
$prepare = Invoke-Cli (@('install', $v2, '--no-launch') + $flags) 1
if ($prepare.message -notlike '*Versions*verified-v2*' -or
    [IO.File]::ReadAllText($preflightObstacle) -ne 'Keep this fixture file.' -or
    (Get-FileHash -LiteralPath $journal -Algorithm SHA256).Hash -ne $oldJournal -or
    (Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash -ne $oldReceipt -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -ne $oldCommand) {
    throw 'Backup preparation did not preserve the completed journal, receipt, and registration.'
}
Check-Installed '1.0.0'
[IO.File]::Delete($preflightObstacle)
Write-Output 'Backup preparation refusal left the previous installation and its journal unchanged.'

$failed = Invoke-Cli (@('install', $failedV2, '--launch') + $flags) 1
if ($failed.message -notlike '*not-an-executable.exe*') { throw "The candidate failed before its intended launch: $($failed.message)" }
$afterFailure = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
if ($afterFailure.stage -ne 'rolled_back' -or ($null -ne $afterFailure.recovery) -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -ne $oldCommand -or
    (Test-Path -LiteralPath (Join-Path $root 'not-an-executable.exe'))) {
    throw 'The failed upgrade did not return to the previous test installation.'
}
Check-Installed '1.0.0'
if ((Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash -ne $oldReceipt) {
    throw 'The failed upgrade did not restore the exact preceding receipt.'
}
Write-Output 'Late launch failure restored the old payload, user file, exact receipt, and one registration.'
if ((Get-FileHash -LiteralPath $userIntegrationFile -Algorithm SHA256).Hash -ne $userIntegrationHash) {
    throw 'Rollback replaced the fixture user file integration.json with installer backup metadata.'
}
Write-Output 'Rollback preserved the existing integration.json user file byte for byte.'

$upgraded = Invoke-Cli (@('install', $v2, '--no-launch') + $flags)
if ($upgraded.isDryRun -or $upgraded.version -ne '2.0.0' -or $upgraded.previousVersion -ne '1.0.0' -or
    (Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json).stage -ne 'complete') {
    throw 'The retry did not finish a verified upgrade.'
}
Check-Installed '2.0.0'
if ((Get-FileHash -LiteralPath $userIntegrationFile -Algorithm SHA256).Hash -ne $userIntegrationHash) {
    throw 'The upgrade changed the fixture user file integration.json.'
}
$versionKey = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('1.0.0'))).ToLowerInvariant()
$bucket = Join-Path $state "Versions\verified-v2\$versionKey"
$attempts = @(Get-ChildItem -LiteralPath $bucket -Directory)
$ready = @($attempts | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'complete') -PathType Leaf })
# The standalone compiler now registers the exact selected signed Setup,
# not its own bytes. Only the successful retry publishes the old copy.
if ($attempts.Count -ne 2 -or $ready.Count -ne 1) {
    throw 'The failed update was published or the verified backup was not published.'
}
$versionFolder = Join-Path $bucket '0000000000000002\payload'
$metadataPath = Join-Path "$versionFolder.integration" 'snapshot.json'
$metadata = Get-Content -Raw -LiteralPath $metadataPath | ConvertFrom-Json
if ($metadata.schema_version -ne 1 -or $metadata.snapshot.arp.version -ne '1.0.0' -or
    (Get-FileHash -LiteralPath (Join-Path $versionFolder 'integration.json') -Algorithm SHA256).Hash -ne $userIntegrationHash) {
    throw 'Completed backup metadata was not stored separately from the old user file.'
}
Write-Output 'Same-app per-user upgrade retry succeeded without removing the user file.'

# Model the former fixed-name ABI with the signed fixture bytes, but
# never run the old entry. A valid image alone cannot prove its identity
# at that retired path. Preserve the synthetic state exactly on refusal.
$useSetupImage = $true
$unsignedReceipt = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$fixed = Join-Path $state 'uninstall.exe'
Copy-Item -LiteralPath $unsignedReceipt.uninstaller -Destination $fixed
$unsignedReceipt.uninstaller = $fixed
$unsignedReceipt | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $receipt -Encoding utf8NoBOM
$fixedCommand = '"{0}" --cli uninstall --app-id {1} --silent' -f $fixed,$id
Set-ItemProperty -LiteralPath $registration -Name UninstallString -Value $fixedCommand
Set-ItemProperty -LiteralPath $registration -Name QuietUninstallString -Value $fixedCommand
$fixedReceiptHash = (Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash
$fixedJournalHash = (Get-FileHash -LiteralPath $journal -Algorithm SHA256).Hash
$fixedImageHash = (Get-FileHash -LiteralPath $fixed -Algorithm SHA256).Hash
$signedTarget = Package 'Signed over fixed ABI' '2.1.0'
$fixedRefusal = Invoke-Cli (@('install', $signedTarget, '--no-launch') + $flags) 1
if ($fixedRefusal.message -notlike '*cannot prove it can restore the original registered installer*' -or
    (Get-FileHash -LiteralPath $receipt -Algorithm SHA256).Hash -cne $fixedReceiptHash -or
    (Get-FileHash -LiteralPath $journal -Algorithm SHA256).Hash -cne $fixedJournalHash -or
    (Get-FileHash -LiteralPath $fixed -Algorithm SHA256).Hash -cne $fixedImageHash -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -cne $fixedCommand) {
    throw 'A signed update did not preserve the unsupported fixed-name predecessor unchanged.'
}
Check-Installed '2.0.0'
Write-Output 'A signed Setup refused to adopt the fixed-name registration, even with the exact old signed image at that path.'

$id = 'aw-exact-version-' + [guid]::NewGuid().ToString('N')
$root = Join-Path $local "Programs\$id"
$state = Join-Path $local "AppWrap\State\$id"
$registration = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$machineRegistration = "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $state) -or
    (Test-Path -LiteralPath $registration) -or (Test-Path -LiteralPath $machineRegistration)) {
    throw 'The exact-version fixture identity already exists.'
}
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$payload = Join-Path $root 'proof.txt'
$userFile = Join-Path $root 'user-note.txt'
$userIntegrationFile = Join-Path $root 'integration.json'
# Exact text is not SemVer precedence. These releases include punctuation
# aliases in the old layout and two different build labels that tie.
$pre = '2.2.3-rc.1'
$lower = '2.2.3+rc.1'
$upper = '2.2.3+RC.1'
$head = '2.2.4'
$preImage = Package 'Exact pre' $pre
$lowerImage = Package 'Exact lower' $lower
$upperImage = Package 'Exact upper' $upper
$headImage = Package 'Exact head' $head -FinishRollback

function Bucket([string]$Version) {
    $keyHex = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Version))).ToLowerInvariant()
    Join-Path $state "Versions\verified-v2\$keyHex"
}
function Listed([string]$Image) {
    Invoke-Cli @('rollback', 'list', $Image, '--trusted-key', $keyResult.public_key)
}
function Restore([string]$Image, [string]$Version, [switch]$Preview, [int]$ExpectedExit = 0) {
    $cliArgs = @('rollback', 'to', $Image, $Version, '--trusted-key', $keyResult.public_key)
    if ($Preview) { $cliArgs += '--dry-run' }
    Invoke-Cli $cliArgs $ExpectedExit
}
function Tree-Hashes([string]$Folder) {
    @(Get-ChildItem -LiteralPath $Folder -Recurse -File | Sort-Object FullName | ForEach-Object {
        "$($_.FullName.Substring($Folder.Length)) $((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
    })
}
function Active-Hashes {
    $installed = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
    @($receipt, $journal, $payload, $userFile, $userIntegrationFile, $installed.uninstaller) | ForEach-Object {
        (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash
    }
}
$null = Invoke-Cli (@('install', $preImage, '--no-launch') + $flags)
[IO.File]::WriteAllText($userFile, 'Preserve this user file.')
[IO.File]::WriteAllText($userIntegrationFile, '{"fixture_user_data":"Keep this integration file."}')
foreach ($image in @($lowerImage, $upperImage)) {
    $null = Invoke-Cli (@('install', $image, '--no-launch') + $flags)
}
$equalPrecedence = @(Listed $upperImage)
if ($equalPrecedence -cnotcontains $pre -or $equalPrecedence -cnotcontains $lower -or $equalPrecedence -ccontains $upper) {
    throw 'Rollback list confused equivalent precedence with exact installed version.'
}
$null = Invoke-Cli (@('install', $headImage, '--no-launch') + $flags)
Check-Installed $head
$all = @(Listed $headImage)
foreach ($version in @($pre, $lower, $upper)) {
    if (@($all | Where-Object { $_ -ceq $version }).Count -ne 1) {
        throw "Expected one exact rollback version $version, got $all."
    }
}
$uniqueBuckets = @( @($pre, $lower, $upper) | ForEach-Object { Bucket $_ } | Select-Object -Unique )
if ($uniqueBuckets.Count -ne 3) { throw 'Different exact versions used the same Windows directory.' }
$oldHashes = @(Active-Hashes)
$ambiguousFinish = Invoke-Cli @('finish', $headImage, '0', '--dry-run', '--trusted-key', $keyResult.public_key) 1
if ($ambiguousFinish.message -notlike '*Select the exact version*did not start rollback*' -or
    (Compare-Object $oldHashes @(Active-Hashes) -SyncWindow 0)) {
    throw 'The implicit rollback finish action guessed a version or changed the install.'
}
foreach ($version in @($pre, $lower, $upper)) {
    $dry = Restore $headImage $version -Preview
    if ($dry.planned_rollback -cne $version -or -not $dry.dry_run) {
        throw "The rollback preview did not select the exact previous image for $version."
    }
}
if (Compare-Object $oldHashes @(Active-Hashes) -SyncWindow 0) { throw 'Preview changed the live test install.' }
Write-Output 'Exact prerelease, build, and differently cased build versions each have a separate Windows backup and selectable no-write preview.'

# Proved legacy record: the collapsed folder name could represent either
# pre or build. Hide only modern fixture generations temporarily, and check
# that the saved receipt proves exactly one spelling without path guesses.
$preBucket = Bucket $pre
$lowerBucket = Bucket $lower
$preParked = Join-Path $fixture 'test-pre-bucket'
$lowerParked = Join-Path $fixture 'test-lower-bucket'
Move-Item -LiteralPath $preBucket -Destination $preParked
Move-Item -LiteralPath $lowerBucket -Destination $lowerParked
$legacy = Join-Path $state 'Versions\2.2.3_rc.1'
$existingLower = Join-Path $lowerParked '0000000000000001\payload'
Copy-Item -LiteralPath $existingLower -Destination $legacy -Recurse
Copy-Item -LiteralPath "$existingLower.integration" -Destination "$legacy.integration" -Recurse
[IO.Directory]::CreateDirectory((Join-Path $state 'Versions\1.0.5')) | Out-Null
[IO.Directory]::CreateDirectory((Join-Path $state 'Versions\1.0.6_rc.1')) | Out-Null
$legacyShown = @(Listed $headImage)
if ($legacyShown -cnotcontains $lower -or $legacyShown -ccontains $pre -or $legacyShown -contains '1.0.5' -or $legacyShown -contains '1.0.6-rc.1') {
    throw "A legacy or incomplete folder was guessed as a version: $legacyShown."
}
if ((Restore $headImage $lower -Preview).planned_rollback -cne $lower) { throw 'Proved legacy identity could not be read.' }
$wrongLegacy = Restore $headImage $pre -ExpectedExit 1
if ($wrongLegacy.message -notlike '*exact requested version*did not start rollback*' -or (Compare-Object $oldHashes @(Active-Hashes) -SyncWindow 0)) {
    throw 'A legacy version alias changed the active install.'
}
Move-Item -LiteralPath $preParked -Destination $preBucket
Move-Item -LiteralPath $lowerParked -Destination $lowerBucket
Write-Output 'A legacy exact receipt identifies its real version; ambiguous names and empty folders are not rollback choices.'

$restored = Restore $headImage $upper
if ($restored.rolled_back -cne $upper) { throw 'Expected actual rollback to the exact upper-case build.' }
Check-Installed $upper
$oldFiles = @(Active-Hashes)
$oldUninstall = (Get-ItemProperty -LiteralPath $registration).UninstallString
$upperBucket = Bucket $upper
$firstAttempt = Join-Path $upperBucket '0000000000000001'
$verifiedHashes = @(Tree-Hashes $firstAttempt)
if ($verifiedHashes.Count -lt 6 -or -not (Test-Path -LiteralPath (Join-Path $firstAttempt 'complete'))) { throw 'Expected a verified predecessor generation.' }
# Deterministic interruption during copy. The sharing error is scoped to
# a disposable marker; the prior completed generation already exists.
$locked = [IO.File]::Open($userFile, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
try { $copyRefused = Invoke-Cli (@('install', $headImage, '--no-launch') + $flags) 1 }
finally { $locked.Dispose() }
$pending = Join-Path $upperBucket '0000000000000002'
if ($copyRefused.message -notlike '*user-note.txt*' -or -not (Test-Path -LiteralPath (Join-Path $pending 'payload.integration\snapshot.json')) -or
    (Test-Path -LiteralPath (Join-Path $pending 'complete')) -or
    (Compare-Object $oldFiles @(Active-Hashes) -SyncWindow 0) -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -cne $oldUninstall -or
    (Compare-Object $verifiedHashes @(Tree-Hashes $firstAttempt) -SyncWindow 0) -or
    (Listed $headImage) -cnotcontains $upper) {
    throw 'Interrupted replacement changed or hid the earlier verified state.'
}
Write-Output 'The replacement copy failed with an open-file error. Its pending generation was not selected; the prior backup, active app, receipt, journal, and registration were unchanged.'

$null = Invoke-Cli (@('install', $headImage, '--no-launch') + $flags)
Check-Installed $head
$later = Join-Path $upperBucket '0000000000000003'
if (-not (Test-Path -LiteralPath (Join-Path $later 'complete')) -or
    -not (Test-Path -LiteralPath $pending) -or
    (Compare-Object $verifiedHashes @(Tree-Hashes $firstAttempt) -SyncWindow 0) -or
    (Restore $headImage $upper -Preview).planned_rollback -cne $upper) {
    throw 'Successful retry did not preserve all generations and select the new verified copy.'
}
Write-Output 'The successful retry added a third generation and retained both earlier generations. Rollback preview still selects the exact build.'
