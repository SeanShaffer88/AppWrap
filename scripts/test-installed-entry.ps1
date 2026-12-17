param(
    [Parameter(Mandatory = $true)]
    [string]$Executable
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP) {
    throw 'This real install test is only for a disposable GitHub-hosted Windows runner.'
}
$binary = (Resolve-Path -LiteralPath $Executable).Path
$runnerTemp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$id = 'appwrap-installed-entry-' + [guid]::NewGuid().ToString('N')
$fixture = Join-Path $runnerTemp $id
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($fixture)) -ne $runnerTemp) {
    throw 'Fixture is not directly under the temporary runner directory.'
}
$source = Join-Path $fixture 'payload'
$local = Join-Path $fixture 'local'
$install = Join-Path $local "Programs\$id"
$state = Join-Path $local "AppWrap\State\$id"
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
if ((Test-Path -LiteralPath $fixture) -or (Test-Path -LiteralPath $uninstallKey)) {
    throw 'Fixture path or app registration already exists.'
}
[IO.Directory]::CreateDirectory($source) | Out-Null
[IO.Directory]::CreateDirectory($local) | Out-Null
[IO.File]::WriteAllText((Join-Path $source 'proof.txt'), 'AppWrap lifecycle fixture')
$unrelated = Join-Path $fixture 'unrelated.txt'
[IO.File]::WriteAllText($unrelated, 'Keep this separate file.')
$manifest = Join-Path $fixture 'package.json'
$key = Join-Path $fixture 'fixture.key'
$setup = Join-Path $fixture 'Fixture Setup.exe'
@{
    schema_version = 1
    package = @{ id = $id; name = 'AppWrap lifecycle fixture'; version = '1.0.0'; publisher = 'AppWrap CI' }
    install = @{ default_scope = 'per_user'; default_dir = '{localappdata}\Programs\{app.id}'; architectures = @('x64'); launch_after_install = $false }
    components = @(@{ id = 'core'; name = 'Core'; required = $true; default = $true })
    files = @(@{ source = 'proof.txt'; destination = '{app}\proof.txt'; component = 'core' })
} | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $manifest -Encoding utf8

function Invoke-FixtureCli([string]$BinaryPath, [string[]]$Arguments, [string]$ExpectedRefusal, [string]$ExpectedCode = "validation") {
    # The shipped app is a Windows-subsystem executable. Piping it through
    # PowerShell does not reliably wait or populate LASTEXITCODE.
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $BinaryPath
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.ArgumentList.Add('--cli')
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "Fixture command '$($Arguments[0])' timed out."
        }
        $output = $stdout.GetAwaiter().GetResult()
        $diagnostic = $stderr.GetAwaiter().GetResult()
        if ($ExpectedRefusal) {
            if ($process.ExitCode -ne 1 -or -not [string]::IsNullOrWhiteSpace($output)) {
                throw "Fixture command '$($Arguments[0])' did not fail closed (exit $($process.ExitCode)): $output $diagnostic"
            }
            $refusal = $diagnostic | ConvertFrom-Json
            if ($refusal.error.code -ne $ExpectedCode -or $refusal.error.exitCode -ne 1 -or $refusal.error.message -notlike $ExpectedRefusal) {
                throw "Fixture command '$($Arguments[0])' returned the wrong refusal: $diagnostic"
            }
            return $refusal
        }
        if ($process.ExitCode -ne 0) {
            throw "Fixture command '$($Arguments[0])' returned $($process.ExitCode): $diagnostic"
        }
        if ([string]::IsNullOrWhiteSpace($output)) {
            throw "Fixture command '$($Arguments[0])' did not return its JSON result: $diagnostic"
        }
        return ($output | ConvertFrom-Json)
    }
    finally {
        $process.Dispose()
    }
}

$previousLocal = $env:LOCALAPPDATA
$previousHeadless = $env:APPWRAP_HEADLESS
try {
    $env:LOCALAPPDATA = $local
    $env:APPWRAP_HEADLESS = '1'
    $keyResult = Invoke-FixtureCli $binary @('keygen', $key)
    if ($keyResult.public_key -notmatch '^[a-fA-F0-9]{64}$') { throw 'The fixture signing key has an unexpected format.' }
    $null = Invoke-FixtureCli $binary @('compile', $manifest, '--root', $source, '--output', $setup, '--runtime', $binary, '--signing-key', $key)
    function Planned-Uninstaller([string]$SelectedPackage) {
        $plan = Invoke-FixtureCli $binary @('install', $SelectedPackage, '--scope', 'user', '--silent', '--no-launch', '--trusted-key', $keyResult.public_key, '--dry-run')
        $copies = @($plan.plannedActions | Where-Object { $_.operation -eq 'copy_file' -and $_.target -match 'uninstall-[a-f0-9]{32}\.exe$' })
        if (-not $plan.isDryRun -or $copies.Count -ne 1 -or (Test-Path -LiteralPath $copies[0].target)) {
            throw 'The dry-run did not identify exactly one uninstaller without writing it.'
        }
        return $copies[0].target
    }
    $firstPlan = Planned-Uninstaller $setup
    if ((Planned-Uninstaller $setup) -ne $firstPlan) { throw 'The same signed package did not reuse its uninstaller path.' }
    $rebuilt = Join-Path $fixture 'Rebuilt Fixture Setup.exe'
    [IO.File]::WriteAllText((Join-Path $source 'proof.txt'), 'Different bytes, same fixture version')
    $null = Invoke-FixtureCli $binary @('compile', $manifest, '--root', $source, '--output', $rebuilt, '--runtime', $binary, '--signing-key', $key)
    if ((Planned-Uninstaller $rebuilt) -eq $firstPlan) { throw 'A different signed package of the same version would replace the first uninstaller.' }
    [IO.File]::WriteAllText((Join-Path $source 'proof.txt'), 'AppWrap lifecycle fixture')

    $result = Invoke-FixtureCli $setup @('install', $setup, '--scope', 'user', '--silent', '--no-launch', '--trusted-key', $keyResult.public_key)
    if ($result.appId -ne $id -or $result.version -ne '1.0.0' -or $result.isDryRun -or [IO.Path]::GetFullPath($result.installRoot) -ne $install) {
        throw 'The real install did not finish with the expected identity, fixture location, and version.'
    }
    $payload = Join-Path $install 'proof.txt'
    if ([IO.File]::ReadAllText($payload) -ne 'AppWrap lifecycle fixture') { throw 'The installed fixture does not match its source.' }
    $registration = Get-ItemProperty -LiteralPath $uninstallKey
    $receiptPath = Join-Path $state 'install-receipt.json'
    $receipt = Get-Content -Raw -LiteralPath $receiptPath | ConvertFrom-Json
    $expectedUninstaller = [IO.Path]::GetFullPath($receipt.uninstaller)
    if ([IO.Path]::GetDirectoryName($expectedUninstaller) -ne $state -or [IO.Path]::GetFileName($expectedUninstaller) -notmatch '^uninstall-[a-f0-9]{32}\.exe$') {
        throw 'The registered uninstaller is not a verified package image in the fixture state folder.'
    }
    if ($receipt.app_id -ne $id -or $receipt.version -ne '1.0.0' -or [IO.Path]::GetFullPath($receipt.install_root) -ne $install -or $registration.InstallLocation -ne $install -or $registration.DisplayVersion -ne '1.0.0') {
        throw 'The generated receipt or Installed Apps entry does not point to the test fixture.'
    }
    $expectedCommand = '"{0}" --cli uninstall --app-id {1} --silent' -f $expectedUninstaller,$id
    if ($registration.UninstallString -ne $expectedCommand) { throw 'Installed Apps did not register the fixture uninstaller.' }
    if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash) {
        throw 'The registered uninstaller differs from the signed package selected for installation.'
    }
    $identityRefusal = '*not the recorded uninstaller for this installation*No files were removed*'
    $installedBefore = (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash
    $receiptIdentityBefore = (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash
    $registeredHash = (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash
    # A Setup download is not the installed removal entry. Check normal
    # misplaced commands with the same package and a same-version rebuild.
    foreach ($package in @($setup, $rebuilt)) {
        $null = Invoke-FixtureCli $package @('uninstall', '--app-id', $id, '--scope', 'user', '--silent') -ExpectedRefusal $identityRefusal
        if ((Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash -ne $installedBefore -or (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash -ne $receiptIdentityBefore -or (Get-ItemProperty -LiteralPath $uninstallKey).UninstallString -ne $expectedCommand -or (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash -ne $registeredHash) {
            throw 'A refused removal changed a file, receipt or Installed Apps entry.'
        }
    }
    Write-Output 'Hosted Windows package identity passed: only the recorded removal entry can remove this install.'

    # Keep a profile outside the application root. Removing the recovered
    # installation must not alter it, regardless of the staging directory.
    $profileDirectory = Join-Path $local "$id-profile"
    [IO.Directory]::CreateDirectory($profileDirectory) | Out-Null
    $profileData = Join-Path $profileDirectory 'profile.json'
    [IO.File]::WriteAllText($profileData, '{"keep":"User profile data outside the app folder."}')
    $profileHash = (Get-FileHash -LiteralPath $profileData -Algorithm SHA256).Hash

    $failedSetup = Join-Path $fixture 'Failing signed Setup.exe'
    $failedManifest = Join-Path $fixture 'failed-package.json'
    $failedSpec = Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json -AsHashtable
    $failedSpec.package.version = '1.0.1'
    $failedSpec.package.main_executable = 'will-not-launch.exe'
    $failedSpec.install.launch_after_install = $true
    $failedSpec.files += @{ source = 'will-not-launch.exe'; destination = '{app}/will-not-launch.exe'; component = 'core' }
    $failedSpec | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $failedManifest -Encoding utf8NoBOM
    [IO.File]::WriteAllText((Join-Path $source 'proof.txt'), 'Different data from the failed update.')
    [IO.File]::WriteAllText((Join-Path $source 'will-not-launch.exe'), 'Inert text, not a Windows program.')
    $null = Invoke-FixtureCli $binary @('compile', $failedManifest, '--root', $source, '--output', $failedSetup, '--runtime', $binary, '--signing-key', $key)
    $failedSlot = Planned-Uninstaller $failedSetup
    if ($failedSlot -ceq $expectedUninstaller) { throw 'The failed Setup would use the older image slot.' }
    $nil = Invoke-FixtureCli $failedSetup @('install', $failedSetup, '--silent', '--launch', '--trusted-key', $keyResult.public_key) '*will-not-launch.exe*' 'io'
    $journalPath = Join-Path $state 'install-journal.json'
    $rolled = Get-Content -Raw -LiteralPath $journalPath | ConvertFrom-Json
    $oldEntry = Get-ItemProperty -LiteralPath $uninstallKey
    $arpCount = @(Get-ChildItem -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' | Where-Object PSChildName -CEQ $id).Count
    if ($rolled.stage -cne 'rolled_back' -or $rolled.previous_version -cne '1.0.0' -or $null -ne $rolled.recovery -or
        (Test-Path -LiteralPath (Join-Path $state 'Staging')) -or $arpCount -ne 1 -or $oldEntry.DisplayVersion -cne '1.0.0' -or
        $oldEntry.UninstallString -cne $expectedCommand -or
        (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash -cne $receiptIdentityBefore -or
        (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash -cne $registeredHash -or
        (Get-FileHash -LiteralPath $failedSlot -Algorithm SHA256).Hash -cne (Get-FileHash -LiteralPath $failedSetup -Algorithm SHA256).Hash -or
        (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash -cne $installedBefore -or
        (Test-Path -LiteralPath (Join-Path $install 'will-not-launch.exe'))) {
        throw 'Automatic recovery after the candidate image was registered did not converge on the exact prior install.'
    }
    Write-Output 'Two real signed Setup packages used different immutable image paths. After the late launch failure, the original app, receipt, image, and sole registered command all matched; Staging was absent.'

    # Isolate the recovery-state gate with an otherwise exact app directory
    # (no missing or unexpected app files yet). Change only this fixture's
    # journal for each case, and put its original bytes back before removal.
    $recoveredJournal = [IO.File]::ReadAllBytes($journalPath)
    $watch = @($payload, $profileData, $receiptPath, $expectedUninstaller, $failedSlot)
    $watchedHashes = @($watch | ForEach-Object { (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash })
    foreach ($stage in @('failed','integrating')) {
        try {
            $record = Get-Content -Raw -LiteralPath $journalPath | ConvertFrom-Json -AsHashtable
            $record.stage = $stage
            if ($stage -ceq 'failed') {
                $record.recovery = @{ reason = 'Disposable recovery-gate fixture'; backup_path = $null; failed_steps = @('inert fixture') }
            }
            $record | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $journalPath -Encoding utf8NoBOM
            $fixtureJournal = (Get-FileHash -LiteralPath $journalPath -Algorithm SHA256).Hash
            $null = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--silent') -ExpectedRefusal '*recovery is not settled*No files were removed*'
            $afterHashes = @($watch | ForEach-Object { (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash })
            if ((Compare-Object $watchedHashes $afterHashes -SyncWindow 0) -or
                (Get-FileHash -LiteralPath $journalPath -Algorithm SHA256).Hash -cne $fixtureJournal -or
                (Get-ItemProperty -LiteralPath $uninstallKey).UninstallString -cne $expectedCommand -or
                (Test-Path -LiteralPath (Join-Path $state 'Staging'))) {
                throw "The registered uninstall made changes during a synthetic $stage state."
            }
        } finally {
            [IO.File]::WriteAllBytes($journalPath, $recoveredJournal)
        }
    }
    Write-Output 'The recovered registered command refused both failed and unfinished journal states without changing files, journal, profile, either image, or Installed Apps.'
    $userFile = Join-Path $install 'user-notes.txt'
    [IO.File]::WriteAllText($userFile, 'This file did not come from the package.')
    $receiptBefore = (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash
    try {
        $null = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--scope', 'user', '--silent')
        throw 'Uninstall did not stop for the unrelated file.'
    }
    catch {
        if ($_.Exception.Message -notlike '*user-notes.txt*not listed in the signed package*') { throw }
    }
    if ([IO.File]::ReadAllText($userFile) -ne 'This file did not come from the package.' -or [IO.File]::ReadAllText($payload) -ne 'AppWrap lifecycle fixture' -or (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash -ne $receiptBefore -or (Get-ItemProperty -LiteralPath $uninstallKey).UninstallString -ne $expectedCommand) {
        throw 'A blocked uninstall changed an installed file, user data, receipt, or registration.'
    }

    # Move only this test's unrelated file into its own scratch location.
    # Repeating uninstall after that must not modify the preserved file.
    $kept = Join-Path $fixture 'preserved-user-notes.txt'
    Move-Item -LiteralPath $userFile -Destination $kept
    $original = [IO.File]::ReadAllBytes($payload)
    $edited = [Text.Encoding]::UTF8.GetBytes(('X' * $original.Length))
    [IO.File]::WriteAllBytes($payload, $edited)
    $editedHash = (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash
    try {
        $null = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--scope', 'user', '--silent')
        throw 'Uninstall did not stop for the edited package file.'
    }
    catch {
        if ($_.Exception.Message -notlike '*proof.txt*does not match*original package file*') { throw }
    }
    if ((Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash -ne $editedHash -or (Get-ItemProperty -LiteralPath $uninstallKey).UninstallString -ne $expectedCommand) {
        throw 'A blocked uninstall changed an edited file or its registration.'
    }
    [IO.File]::WriteAllBytes($payload, $original)
    $removed = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--scope', 'user', '--silent')
    if ($removed.app_id -ne $id -or $removed.is_dry_run -or (Test-Path -LiteralPath $install) -or (Test-Path -LiteralPath $uninstallKey)) {
        throw 'Uninstall did not remove the package and its Installed Apps entry.'
    }
    if ([IO.File]::ReadAllText($unrelated) -ne 'Keep this separate file.') { throw 'Uninstall changed a file outside the fixture install directory.' }
    if ([IO.File]::ReadAllText($kept) -ne 'This file did not come from the package.') {
        throw 'The preserved user file changed.'
    }
    if ((Get-FileHash -LiteralPath $profileData -Algorithm SHA256).Hash -cne $profileHash) {
        throw 'The recovered registered uninstall modified the separate user profile.'
    }
    Write-Output 'After real recovery and with no Staging directory, the registered command refused an unknown file, then removed only signed app files and registration while keeping the separate profile.'

    # Reuse the proven inert package, but install it in an explicit directory
    # with spaces. The custom target is not supported by this uninstall draft.
    $custom = Join-Path $fixture 'Custom install'
    $customPayload = Join-Path $custom 'proof.txt'
    if (Test-Path -LiteralPath $custom) { throw 'The custom fixture path already exists.' }
    $customResult = Invoke-FixtureCli $binary @('install', $setup, '--scope', 'user', '--dir', $custom, '--silent', '--no-launch', '--trusted-key', $keyResult.public_key)
    if ($customResult.appId -ne $id -or $customResult.version -ne '1.0.0' -or $customResult.isDryRun -or [IO.Path]::GetFullPath($customResult.installRoot) -ne $custom -or (Test-Path -LiteralPath $install)) {
        throw 'The custom fixture was not installed at the explicit location.'
    }
    if ([IO.File]::ReadAllText($customPayload) -ne 'AppWrap lifecycle fixture') { throw 'The custom fixture did not install the signed payload.' }
    $customReceiptHash = (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash
    $customPayloadHash = (Get-FileHash -LiteralPath $customPayload -Algorithm SHA256).Hash
    $customReceipt = Get-Content -Raw -LiteralPath $receiptPath | ConvertFrom-Json
    $customRegistration = Get-ItemProperty -LiteralPath $uninstallKey
    $packageHash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
    if ($customReceipt.app_id -ne $id -or $customReceipt.version -ne '1.0.0' -or [IO.Path]::GetFullPath($customReceipt.install_root) -ne $custom -or $customReceipt.uninstaller -ne $expectedUninstaller -or $customRegistration.InstallLocation -ne $custom -or $customRegistration.UninstallString -ne $expectedCommand -or (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash -ne $packageHash) {
        throw 'The custom fixture receipt or Installed Apps entry does not point to its signed package.'
    }
    # Run the registered executable with its registered arguments, plus JSON
    # for assertions. Do not open Windows Settings or execute arbitrary ARP text.
    $null = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--silent') -ExpectedRefusal '*cannot prove uninstall file ownership for this install location or scope. No files were removed.*'
    $afterRegistration = Get-ItemProperty -LiteralPath $uninstallKey
    if ((Get-FileHash -LiteralPath $customPayload -Algorithm SHA256).Hash -ne $customPayloadHash -or (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash -ne $customReceiptHash -or (Get-FileHash -LiteralPath $expectedUninstaller -Algorithm SHA256).Hash -ne $packageHash -or $afterRegistration.UninstallString -ne $customRegistration.UninstallString -or $afterRegistration.InstallLocation -ne $customRegistration.InstallLocation -or $afterRegistration.DisplayVersion -ne $customRegistration.DisplayVersion -or (Test-Path -LiteralPath $install)) {
        throw 'The refused custom uninstall changed the payload, receipt, registered executable, or Installed Apps entry.'
    }
    Write-Output 'Hosted Windows custom per-user fixture passed: structured refusal preserved the payload, receipt, and Installed Apps entry.'
}
finally {
    $env:LOCALAPPDATA = $previousLocal
    $env:APPWRAP_HEADLESS = $previousHeadless
    # The hosted runner discards its temporary directory and HKCU after the job.
    # Do not remove a directory on a failure, since its state is evidence.
}
