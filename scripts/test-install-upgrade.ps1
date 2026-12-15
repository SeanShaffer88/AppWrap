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

function Invoke-Cli([string[]]$Arguments, [int]$ExpectedExit = 0) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $binary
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

function Package([string]$Name, [string]$Version, [switch]$FailLaunch) {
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
    if ($record.app_id -ne $id -or $record.version -ne $Version -or $record.install_root -ne $root -or
        $record.scope -ne 'per-user' -or $arp.DisplayVersion -ne $Version -or $arp.InstallLocation -ne $root -or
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
$preflightObstacle = Join-Path $state 'Versions\1.0.0'
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($preflightObstacle)) | Out-Null
if (Test-Path -LiteralPath $preflightObstacle) { throw 'Unexpected preflight obstacle.' }
[IO.File]::WriteAllText($preflightObstacle, 'Keep this fixture file.')
$prepare = Invoke-Cli (@('install', $v2, '--no-launch') + $flags) 1
if ($prepare.message -notlike '*Versions*1.0.0*' -or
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
$versionFolder = Join-Path $state 'Versions\1.0.0'
$metadataPath = Join-Path "$versionFolder.integration" 'snapshot.json'
$metadata = Get-Content -Raw -LiteralPath $metadataPath | ConvertFrom-Json
if ($metadata.schema_version -ne 1 -or $metadata.snapshot.arp.version -ne '1.0.0' -or
    (Get-FileHash -LiteralPath (Join-Path $versionFolder 'integration.json') -Algorithm SHA256).Hash -ne $userIntegrationHash) {
    throw 'Completed backup metadata was not stored separately from the old user file.'
}
Write-Output 'Same-app per-user upgrade retry succeeded without removing the user file.'
