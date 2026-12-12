param([Parameter(Mandatory = $true)][string]$Executable)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap') {
    throw 'Use the dedicated disposable GitHub-hosted Windows stock shortcut check only.'
}
$binary = (Resolve-Path -LiteralPath $Executable).Path
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$fixture = Join-Path $temp ('appwrap-production-shortcut-' + [guid]::NewGuid().ToString('N'))
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($fixture)) -ne $temp -or (Test-Path -LiteralPath $fixture)) {
    throw 'Unsafe qualification folder.'
}
$local = Join-Path $fixture 'Local'
$roaming = Join-Path $fixture 'Roaming'
foreach ($dir in @($local, $roaming)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
$arp = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap'
$machine = @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\appwrap')
foreach ($path in @($arp) + $machine + @(Join-Path $env:ProgramFiles 'appwrap')) {
    if (Test-Path -LiteralPath $path) { throw 'An existing AppWrap install would be affected.' }
}
$root = Join-Path $local 'Programs\appwrap'
$state = Join-Path $local 'AppWrap\State\appwrap'
$shortcutPath = Join-Path $roaming 'Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$installedExe = Join-Path $root 'AppWrap.exe'
$userFile = Join-Path $root 'integration.json'
$key = Join-Path $fixture 'fixture-key'

function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }

function Invoke-Cli([string]$Image, [string[]]$Arguments, [int]$Exit = 0) {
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
            throw 'Qualification command exceeded the allowed time.'
        }
        $stdout = $out.GetAwaiter().GetResult()
        $stderr = $err.GetAwaiter().GetResult()
        if ($process.ExitCode -ne $Exit) {
            throw "Command '$($Arguments[0])' returned $($process.ExitCode), expected $Exit. $stderr $stdout"
        }
        if ($Exit -eq 0) { return ($stdout | ConvertFrom-Json) }
        if ($stdout.Trim()) { throw 'A refused rollback reported success.' }
        return ($stderr | ConvertFrom-Json).error
    }
    finally { $process.Dispose() }
}

# Use the same reviewed x64 loader bytes and production package inputs as
# the released-predecessor qualification. Only versions and keys are fixtures.
$loader = Join-Path ([IO.Path]::GetDirectoryName($binary)) 'WebView2Loader.dll'
if (-not (Test-Path -LiteralPath $loader)) {
    $zip = Join-Path $fixture 'Microsoft.Web.WebView2.1.0.2903.40.zip'
    $extract = Join-Path $fixture 'webview2-loader'
    Invoke-WebRequest -Uri 'https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/1.0.2903.40' -OutFile $zip
    Expand-Archive -LiteralPath $zip -DestinationPath $extract
    $loader = Join-Path $extract 'build\native\x64\WebView2Loader.dll'
}
$signature = Get-AuthenticodeSignature -LiteralPath $loader
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation(?:,|$)' -or
    (Hash $loader) -cne '462b36fd1be6ca9f7563466a89e57c41ef4a4def3e0a84fa885d203aea4a3aaf') {
    throw 'Unexpected Microsoft WebView2 x64 loader.'
}
$payload = Join-Path $fixture 'Payload'
$files = [ordered]@{
    'AppWrap.exe' = $binary
    'WebView2Loader.dll' = $loader
    'LICENSE' = 'LICENSE'
    'README.md' = 'README.md'
    'SOURCE-AVAILABILITY.md' = 'SOURCE-AVAILABILITY.md'
    'THIRD-PARTY-NOTICES.md' = 'THIRD-PARTY-NOTICES.md'
}
foreach ($file in (Get-ChildItem -LiteralPath docs -Filter '*.md' -File)) { $files["Docs/$($file.Name)"] = $file.FullName }
foreach ($file in (Get-ChildItem -LiteralPath ui/examples -Filter '*.toml' -File)) { $files["Examples/$($file.Name)"] = $file.FullName }
$entries = foreach ($name in ($files.Keys | Sort-Object -CaseSensitive)) {
    if ($name -notmatch '^[A-Za-z0-9._/-]+$') { throw "Unsafe fixture name $name." }
    $path = Join-Path $payload $name
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path)) | Out-Null
    Copy-Item -LiteralPath $files[$name] -Destination $path
    '[[files]]'
    "source = ""$name"""
    "destination = ""{app}/$name"""
    'component = "core"'
    'executable = ' + ($(if ($name -ceq 'AppWrap.exe') { 'true' } else { 'false' }))
    ''
}
[IO.Directory]::CreateDirectory((Join-Path $payload 'assets')) | Out-Null
Copy-Item -LiteralPath ui/icons/128x128.png -Destination (Join-Path $payload 'assets/icon.png')
$template = Get-Content -Raw -LiteralPath packaging/AppWrap-Installer.toml
if ($template -notmatch '(?s)\[\[install\.shortcuts\]\]\s+name = "AppWrap"\s+target = "\{app\}/AppWrap\.exe"\s+location = "start_menu"\s+default_enabled = true') {
    throw 'The stock production default shortcut has changed.'
}
$signer = (Invoke-Cli $binary @('keygen', $key)).public_key
if ($signer -notmatch '^[0-9a-fA-F]{64}$') { throw 'Unexpected fixture key.' }

function Package([string]$Version) {
    $manifest = Join-Path $fixture "Production-$Version.toml"
    $setup = Join-Path $fixture "Test-Production-$Version-Setup.exe"
    $template.Replace('@VERSION@', $Version).Replace('@FILES@', ($entries -join [Environment]::NewLine).TrimEnd()) |
        Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    $build = Invoke-Cli $binary @('compile', $manifest, '--root', $payload, '--output', $setup, '--runtime', $binary, '--signing-key', $key, '--key-id', 'release')
    $proof = Invoke-Cli $setup @('verify', $setup, '--trusted-key', $signer)
    if ((Hash $setup) -cne $build.sha256 -or -not $proof.trusted -or $proof.id -ne 'appwrap' -or
        $proof.version -ne $Version -or $proof.files -ne $files.Count) {
        throw 'Production manifest output is not the intended signed test package.'
    }
    return $setup
}

$v1 = Package '1.13.0'
$v2 = Package '1.13.1'
$v3 = Package '1.13.2'
$flags = @('--scope', 'user', '--silent', '--no-launch', '--trusted-key', $signer)
$shell = New-Object -ComObject WScript.Shell
function Check-DefaultLink {
    if (-not (Test-Path -LiteralPath $shortcutPath -PathType Leaf)) { throw 'Default AppWrap Start Menu link is missing.' }
    $actual = $shell.CreateShortcut($shortcutPath)
    if ($actual.TargetPath -ne $installedExe -or $actual.WorkingDirectory -ne $root -or $actual.Arguments -cne '') {
        throw 'Default AppWrap shortcut target, arguments or working folder does not match the stock manifest.'
    }
}
$first = Invoke-Cli $v1 (@('install', $v1) + $flags)
if ($first.version -ne '1.13.0' -or $first.isDryRun -or $first.installRoot -ne $root) {
    throw 'First production-shaped default-shortcut install did not complete.'
}
Check-DefaultLink
$oldLink = Hash $shortcutPath
$oldReceipt = Hash $receipt
$oldEntry = Get-ItemProperty -LiteralPath $arp
Write-Output "Fresh stock-manifest install wrote the real AppWrap Start Menu link targeting the installed executable ($($first.installedFiles) files)."
[IO.File]::WriteAllText($userFile, '{"qualification":"ordinary user data"}')
$userHash = Hash $userFile
$new = Invoke-Cli $v2 (@('install', $v2) + $flags)
$record = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$progress = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$newEntry = Get-ItemProperty -LiteralPath $arp
$versionKey = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('1.13.0'))).ToLowerInvariant()
$savedFolder = Join-Path $state "Versions\verified-v2\$versionKey\0000000000000001\payload.integration"
$savedLink = Join-Path $savedFolder 'prior-AppWrap.lnk'
$proof = Get-Content -Raw -LiteralPath (Join-Path $savedFolder 'snapshot.json') | ConvertFrom-Json
if ($new.isDryRun -or $new.version -ne '1.13.1' -or $new.previousVersion -ne '1.13.0' -or
    $record.version -ne '1.13.1' -or $progress.stage -ne 'complete' -or $progress.version -ne '1.13.1' -or
    $newEntry.DisplayVersion -ne '1.13.1' -or (Hash $record.uninstaller) -cne (Hash $v2) -or
    (Hash $installedExe) -cne (Hash $binary) -or (Hash $userFile) -cne $userHash -or
    -not $proof.predecessor.shortcut -or (Hash $savedLink) -cne $oldLink -or $proof.snapshot.arp.app_id -ne 'appwrap' -or
    $proof.snapshot.arp.version -ne '1.13.0' -or $proof.snapshot.shortcuts.Count -ne 1 -or
    $proof.snapshot.shortcuts[0].definition.name -ne 'AppWrap') {
    throw 'Upgrade, default shortcut, or predecessor evidence did not verify.'
}
Check-DefaultLink
Write-Output 'Stock-manifest upgrade succeeded with its default shortcut enabled, retained user bytes, and recorded the prior image, receipt, and named shortcut.'

$observedPaths = @($installedExe, $userFile, $shortcutPath, $record.uninstaller, $receipt, $journal)
$rollback = @('rollback', 'to', $v2, '1.13.0', '--trusted-key', $signer)

function Assert-Refusal([string]$Reason) {
    $before = $observedPaths | ForEach-Object { if (Test-Path -LiteralPath $_) { Hash $_ } else { 'absent' } }
    $refused = Invoke-Cli $v2 $rollback 1
    $after = $observedPaths | ForEach-Object { if (Test-Path -LiteralPath $_) { Hash $_ } else { 'absent' } }
    $afterEntry = Get-ItemProperty -LiteralPath $arp
    if ($refused.message -notlike "*$Reason*did not start rollback*" -or
        (Compare-Object $before $after -SyncWindow 0) -or $afterEntry.DisplayVersion -ne $newEntry.DisplayVersion -or
        $afterEntry.DisplayName -ne $newEntry.DisplayName -or $afterEntry.Publisher -ne $newEntry.Publisher -or
        $afterEntry.InstallLocation -ne $newEntry.InstallLocation -or $afterEntry.EstimatedSize -ne $newEntry.EstimatedSize -or
        $afterEntry.UninstallString -ne $newEntry.UninstallString -or
        (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
        throw "The expected safe refusal did not preserve the active state: $($refused.message)"
    }
    Write-Output "No-write refusal: $($refused.message)"
}

$exactSaved = [IO.File]::ReadAllBytes($savedLink)
$exactCurrent = [IO.File]::ReadAllBytes($shortcutPath)
[IO.File]::Delete($savedLink)
Assert-Refusal 'saved AppWrap Start Menu shortcut is missing'
[IO.File]::WriteAllBytes($savedLink, [byte[]]($exactSaved + [byte]32))
Assert-Refusal 'saved AppWrap Start Menu shortcut does not match'
[IO.File]::WriteAllBytes($savedLink, $exactSaved)
[IO.File]::Delete($shortcutPath)
Assert-Refusal 'installed AppWrap Start Menu shortcut is missing'
[IO.File]::WriteAllBytes($shortcutPath, $exactCurrent)

$foreign = $shell.CreateShortcut($shortcutPath)
$foreign.TargetPath = $v1
$foreign.Save()
if ($shell.CreateShortcut($shortcutPath).TargetPath -ne $v1) { throw 'Foreign-target link setup did not work.' }
Assert-Refusal 'installed AppWrap Start Menu shortcut is not the exact installer-owned copy'
[IO.File]::WriteAllBytes($shortcutPath, $exactCurrent)

$custom = $shell.CreateShortcut($shortcutPath)
$custom.Arguments = '--my-customization'
$custom.Save()
$checkCustom = $shell.CreateShortcut($shortcutPath)
if ($checkCustom.TargetPath -ne $installedExe -or $checkCustom.Arguments -ne '--my-customization') {
    throw 'Same-target customization fixture did not work.'
}
Assert-Refusal 'installed AppWrap Start Menu shortcut is not the exact installer-owned copy'
[IO.File]::WriteAllBytes($shortcutPath, $exactCurrent)

$beforePreview = $observedPaths | ForEach-Object { Hash $_ }
$preview = Invoke-Cli $v2 ($rollback + @('--dry-run'))
if (-not $preview.dry_run -or $preview.planned_rollback -ne '1.13.0' -or
    (Compare-Object $beforePreview ($observedPaths | ForEach-Object { Hash $_ }) -SyncWindow 0) -or
    (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
    throw 'The real stock-link rollback preview modified active state.'
}
Write-Output 'Stock-link rollback preview changed no app, shortcut, receipt, journal, registration or staging.'

$rolled = Invoke-Cli $v2 $rollback
$restored = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$restoredJournal = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$restoredEntry = Get-ItemProperty -LiteralPath $arp
$restoredImage = Invoke-Cli $binary @('verify', $restored.uninstaller, '--trusted-key', $signer)
$arpCount = @(Get-ChildItem -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' | Where-Object PSChildName -CEQ 'appwrap').Count
foreach ($path in $machine) { if (Test-Path -LiteralPath $path) { $arpCount++ } }
Check-DefaultLink
if ($rolled.rolled_back -ne '1.13.0' -or (Hash $receipt) -cne $oldReceipt -or (Hash $shortcutPath) -cne $oldLink -or
    (Hash $userFile) -cne $userHash -or (Hash $installedExe) -cne (Hash $binary) -or
    $restoredJournal.stage -ne 'complete' -or $restoredJournal.version -ne '1.13.0' -or
    $arpCount -ne 1 -or $restoredEntry.DisplayVersion -ne '1.13.0' -or $restoredEntry.DisplayName -ne $oldEntry.DisplayName -or
    $restoredEntry.Publisher -ne $oldEntry.Publisher -or $restoredEntry.InstallLocation -ne $oldEntry.InstallLocation -or
    $restoredEntry.EstimatedSize -ne $oldEntry.EstimatedSize -or $restoredEntry.UninstallString -ne $oldEntry.UninstallString -or
    (Hash $restored.uninstaller) -cne (Hash $v1) -or -not $restoredImage.trusted -or $restoredImage.version -ne '1.13.0') {
    throw 'Manual rollback did not restore the exact prior shortcut, native receipt, image, files and registration.'
}
Write-Output 'Stock-manifest rollback restored byte-exact predecessor link, receipt, signed image and user marker, one matching registration, and a Complete journal. Link target, working folder and arguments verified without launching.'

$next = Invoke-Cli $v3 (@('install', $v3) + $flags)
$nextReceipt = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$nextJournal = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$nextEntry = Get-ItemProperty -LiteralPath $arp
Check-DefaultLink
if ($next.isDryRun -or $next.version -ne '1.13.2' -or $next.previousVersion -ne '1.13.0' -or
    $nextReceipt.version -ne '1.13.2' -or $nextJournal.version -ne '1.13.2' -or $nextJournal.stage -ne 'complete' -or
    $nextEntry.DisplayVersion -ne '1.13.2' -or (Hash $nextReceipt.uninstaller) -cne (Hash $v3) -or
    (Hash $userFile) -cne $userHash) {
    throw 'The upgrade after stock shortcut rollback did not use the restored version.'
}
Write-Output 'The subsequent stock-manifest upgrade used the restored predecessor and kept the default shortcut working.'
Write-Output 'Test-only builds from the stock production manifest; no application, shortcut target, or uninstaller was launched.'

# The next Setup carries an inert text file under the ordinary application
# name. It cannot execute; Windows refuses the optional launch only after
# Setup has copied files and the new registered image, written the new
# receipt, and recorded ownership of the newly created default shortcut.
$fixtureExe = Join-Path $payload 'AppWrap.exe'
[IO.File]::WriteAllText($fixtureExe, 'Inert text; this is not a Windows executable.')
$failedV4 = Package '1.13.3'
Copy-Item -LiteralPath $binary -Destination $fixtureExe -Force
$v5 = Package '1.13.4'
$expectedImage = Hash $v3
$replacementImage = Hash $failedV4
if ($expectedImage -ceq $replacementImage -or (Hash $v5) -cin @($expectedImage, $replacementImage)) {
    throw 'The old, failed, and later signed Setup images must be different.'
}
$oldReceiptHash = Hash $receipt
$oldMarker = Join-Path $state "stock-shortcut-$oldReceiptHash.json"
$expectedOldMarker = Hash $oldMarker
$expectedLink = Hash $shortcutPath
function App-Hashes {
    @(Get-ChildItem -LiteralPath $root -Recurse -File | Sort-Object FullName | ForEach-Object {
        "$($_.FullName.Substring($root.Length)) $(Hash $_.FullName)"
    })
}
$expectedApp = @(App-Hashes)
$expectedEntry = Get-ItemProperty -LiteralPath $arp
$failed = Invoke-Cli $failedV4 @('install', $failedV4, '--scope', 'user', '--silent', '--launch', '--trusted-key', $signer) 1
if ($failed.message -notlike '*AppWrap.exe*') { throw "Expected the late optional launch failure: $($failed.message)" }

$rolledRecord = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$rolledProgress = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$rolledEntry = Get-ItemProperty -LiteralPath $arp
$rolledCount = @(Get-ChildItem -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' | Where-Object PSChildName -CEQ 'appwrap').Count
foreach ($path in $machine) { if (Test-Path -LiteralPath $path) { $rolledCount++ } }
$actualImage = Hash $rolledRecord.uninstaller
$recordedImage = Invoke-Cli $binary @('verify', $rolledRecord.uninstaller, '--trusted-key', $signer)
$activeMarker = Join-Path $state "stock-shortcut-$(Hash $receipt).json"
$failedMarkerFound = @(Get-ChildItem -LiteralPath $state -File -Filter 'stock-shortcut-*.json' | ForEach-Object {
    $identity = Get-Content -Raw -LiteralPath $_.FullName | ConvertFrom-Json
    [Convert]::ToHexString([byte[]]$identity.package_sha256).ToLowerInvariant()
}) -ccontains $replacementImage
$oldAppOk = -not (Compare-Object $expectedApp @(App-Hashes) -SyncWindow 0) -and (Hash $userFile) -ceq $userHash
$oldReceiptOk = (Hash $receipt) -ceq $oldReceiptHash -and $rolledRecord.version -ceq '1.13.2'
$oldLinkOk = (Hash $shortcutPath) -ceq $expectedLink
$oldMarkerOk = $activeMarker -ceq $oldMarker -and (Hash $activeMarker) -ceq $expectedOldMarker
$oldArpOk = $rolledCount -eq 1 -and $rolledEntry.DisplayVersion -ceq '1.13.2' -and
    -not (@('DisplayName', 'Publisher', 'InstallLocation', 'EstimatedSize', 'UninstallString', 'QuietUninstallString') |
        Where-Object { $expectedEntry.$_ -cne $rolledEntry.$_ })
$journalOk = $rolledProgress.stage -ceq 'rolled_back' -and $rolledProgress.version -ceq '1.13.3' -and
    $rolledProgress.previous_version -ceq '1.13.2' -and $null -eq $rolledProgress.recovery
$imageOk = $actualImage -ceq $expectedImage -and $recordedImage.trusted -and $recordedImage.version -ceq '1.13.2'
$separateFailedImage = @(Get-ChildItem -LiteralPath $state -File -Filter 'uninstall-*.exe' | Where-Object {
    $_.FullName -cne $rolledRecord.uninstaller -and (Hash $_.FullName) -ceq $replacementImage
}).Count -eq 1
Write-Output "Post-copy launch failure left a separate named candidate image=$separateFailedImage and its unused stock marker=$failedMarkerFound."
Write-Output "Automatic recovery: app and user bytes=$oldAppOk; exact receipt=$oldReceiptOk; original link=$oldLinkOk; active shortcut marker=$oldMarkerOk; one original registration=$oldArpOk; terminal journal=$journalOk."
Write-Output "Registered image after failure: verified version $($recordedImage.version); exact original image=$imageOk; exact failed candidate image=$($actualImage -ceq $replacementImage)."
Check-DefaultLink

if (-not ($separateFailedImage -and $failedMarkerFound -and $oldAppOk -and $oldReceiptOk -and $oldLinkOk -and $oldMarkerOk -and $oldArpOk -and $journalOk -and $imageOk)) {
    throw 'Automatic recovery did not restore the complete prior signed installation. See independent assertions above.'
}

$later = Invoke-Cli $v5 (@('install', $v5) + $flags)
$laterReceipt = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$laterJournal = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$laterEntry = Get-ItemProperty -LiteralPath $arp
$previewRestored = Invoke-Cli $v5 @('rollback', 'to', $v5, '1.13.2', '--dry-run', '--trusted-key', $signer)
Check-DefaultLink
if ($later.version -cne '1.13.4' -or $later.previousVersion -cne '1.13.2' -or
    $laterReceipt.version -cne '1.13.4' -or (Hash $laterReceipt.uninstaller) -cne (Hash $v5) -or
    $laterJournal.stage -cne 'complete' -or $laterJournal.version -cne '1.13.4' -or
    $laterEntry.DisplayVersion -cne '1.13.4' -or (Hash $userFile) -cne $userHash -or
    $previewRestored.planned_rollback -cne '1.13.2' -or -not $previewRestored.dry_run) {
    throw 'A later upgrade did not retain a verifiable exact predecessor after automatic recovery.'
}
Write-Output 'The later upgrade used recovered 1.13.2 as its exact verified predecessor, and its stock rollback preview succeeded.'

# An earlier registered image that cannot be proved must not become the
# rollback source. Do not stop or replace the fixture app, even if the next
# Setup is trusted. The inert file is never run.
$v6 = Package '1.13.5'
$registered = $laterReceipt.uninstaller
$heldOriginal = Join-Path $fixture 'held-original-image.exe'
$priorJournalHash = Hash $journal
$priorReceiptHash = Hash $receipt
$priorStockPath = Join-Path $state "stock-shortcut-$priorReceiptHash.json"
$priorStockHash = Hash $priorStockPath
$priorLinkHash = Hash $shortcutPath
$beforeUnproved = @(App-Hashes)
Move-Item -LiteralPath $registered -Destination $heldOriginal
[IO.File]::WriteAllText($registered, 'Inert marker with no signed installer identity.')
try {
    $foreignHash = Hash $registered
    $refusal = Invoke-Cli $v6 (@('install', $v6) + $flags) 1
    if ($refusal.message -notlike '*cannot prove it can restore the original registered installer*' -or
        (Hash $registered) -cne $foreignHash -or (Hash $receipt) -cne $priorReceiptHash -or
        (Hash $journal) -cne $priorJournalHash -or (Hash $shortcutPath) -cne $priorLinkHash -or
        (Hash $priorStockPath) -cne $priorStockHash -or (Compare-Object $beforeUnproved @(App-Hashes) -SyncWindow 0) -or
        (Get-ItemProperty -LiteralPath $arp).DisplayVersion -cne '1.13.4') {
        throw 'Unproved predecessor did not keep the installed files and records byte-for-byte unchanged.'
    }
} finally {
    Move-Item -LiteralPath $heldOriginal -Destination $registered -Force
}
Write-Output 'Unproved previous registered image refused before changing the app, original receipt/journal, link or its record, and Installed Apps entry.'
