param(
    [ValidateSet('Prepare','Status','ParkSentinel')][string]$Mode = 'Status',
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedManifestSha256,
    [switch]$ConfirmDisposableGuest,
    [switch]$HostedQualification
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or -not [Environment]::Is64BitProcess) { throw 'Use PowerShell 7 x64 on Windows.' }
if ($HostedQualification) {
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or
        $env:GITHUB_REF -ne 'refs/heads/test/settings-lab-cbcd21b' -or -not $env:RUNNER_TEMP) {
        throw 'The hosted lab cannot run on a local PC.'
    }
    $local = Join-Path $env:RUNNER_TEMP 'appwrap-settings-hosted\Local'
    $roaming = Join-Path $env:RUNNER_TEMP 'appwrap-settings-hosted\Roaming'
} else {
    $model = (Get-CimInstance -ClassName Win32_ComputerSystem).Model
    $os = Get-CimInstance -ClassName Win32_OperatingSystem
    if (-not $ConfirmDisposableGuest -or $model -notmatch '(?i)VirtualBox|Virtual Machine|VMware' -or
        [int]$os.BuildNumber -lt 22000 -or $os.ProductType -ne 1) {
        throw 'Stop. This script requires an explicitly confirmed disposable Windows 11 guest; never run it on the owner PC.'
    }
    $local = $env:LOCALAPPDATA
    $roaming = $env:APPDATA
}
$manifestPath = Join-Path $PSScriptRoot 'lab-manifest.json'
if ((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $ExpectedManifestSha256.ToLowerInvariant()) {
    throw 'The lab manifest digest does not match its trusted handoff.'
}
$lab = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
$required = @('Prepare-SettingsLab.ps1','Lab-Common.ps1','AppWrap-Qualification-CLI.exe','SettingsLab-2.0.0-Setup.exe','SettingsLab-2.0.1-Failing-Setup.exe')
if ($lab.revision -cne 'cbcd21b81402c03f6187c42d2248379154aa1f5d' -or
    $lab.sourceArtifact -ne 16641390510 -or
    $lab.sourceArtifactSha256 -cne '8cb900ba34b4a6bdf11285da994fef04215498667854ab2423e02e04a3d9bee1' -or
    $lab.id -cne 'appwrap-settings-lab-cbcd21b' -or $lab.publicKey -notmatch '^[a-f0-9]{64}$') {
    throw 'The bundle does not identify the expected isolated lab and source revision.'
}
foreach ($name in $required) {
    $declared = @($lab.files | Where-Object name -CEQ $name)
    if ($declared.Count -ne 1 -or (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot $name) -Algorithm SHA256).Hash.ToLowerInvariant() -cne $declared[0].sha256) {
        throw "Unexpected bytes for $name."
    }
}
. (Join-Path $PSScriptRoot 'Lab-Common.ps1')

$id = $lab.id
$root = Join-Path $local "Programs\$id"
$state = Join-Path $local "AppWrap\State\$id"
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$registry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$machine = @("HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id","HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\$id")
$control = Join-Path $local "$id-proof"
$proofPath = Join-Path $control 'expected.json'
$profilePath = Join-Path $control 'profile.json'
$sentinel = Join-Path $root 'User-added-note.txt'
$parked = Join-Path $control 'Parked-user-note.txt'
$first = Join-Path $PSScriptRoot 'SettingsLab-2.0.0-Setup.exe'
$failed = Join-Path $PSScriptRoot 'SettingsLab-2.0.1-Failing-Setup.exe'
$cli = Join-Path $PSScriptRoot 'AppWrap-Qualification-CLI.exe'

function Read-InstalledLab {
    $record = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
    $entry = Get-ItemProperty -LiteralPath $registry
    $journ = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
    $image = [IO.Path]::GetFullPath($record.uninstaller)
    $exactCommand = '"{0}" --cli uninstall --app-id {1} --silent' -f $image,$id
    if ($record.install_root -cne $root -or $record.scope -cne 'per-user' -or $record.app_id -cne $id -or
        $record.version -cne '2.0.0' -or $entry.DisplayVersion -cne '2.0.0' -or
        $entry.DisplayName -cne 'AppWrap Settings Lab' -or $entry.UninstallString -cne $exactCommand -or
        [IO.Path]::GetDirectoryName($image) -cne $state -or
        [IO.Path]::GetFileName($image) -cnotmatch '^uninstall-[0-9a-f]{32}\.exe$' -or
        (Get-LabHash $image) -cne (Get-LabHash $first)) {
        throw 'The current lab receipt, signed image, or Installed Apps identity does not match.'
    }
    foreach ($key in $machine) { if (Test-Path -LiteralPath $key) { throw 'Unexpected machine registration.' } }
    [pscustomobject]@{ image = $image; entry = Read-LabARP $registry; receipt = Get-LabHash $receipt;
        journal = Get-LabHash $journal; stage = $journ.stage; previous = $journ.previous_version; recovery = $journ.recovery }
}

if ($Mode -eq 'Prepare') {
    foreach ($path in @($root,$state,$control,$registry) + $machine) {
        if (Test-Path -LiteralPath $path) { throw "Lab state already exists: $path. Use a clean disposable snapshot, not an existing installation." }
    }
    foreach ($dir in @($local,$roaming)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
    $flags = @('--scope','user','--silent','--trusted-key',$lab.publicKey)
    $firstProof = Invoke-LabAppWrap $cli @('verify',$first,'--trusted-key',$lab.publicKey) $local $roaming
    $failedProof = Invoke-LabAppWrap $cli @('verify',$failed,'--trusted-key',$lab.publicKey) $local $roaming
    if (-not $firstProof.trusted -or -not $failedProof.trusted -or $firstProof.id -cne $id -or $failedProof.id -cne $id) {
        throw 'The lab Setup signatures do not match the expected disposable app.'
    }
    $null = Invoke-LabAppWrap $first (@('install',$first,'--no-launch')+$flags) $local $roaming
    $before = Read-InstalledLab
    $beforeTree = @(Read-LabTree $root)
    $failure = Invoke-LabAppWrap $failed (@('install',$failed,'--launch')+$flags) $local $roaming @(1)
    $after = Read-InstalledLab
    if ($failure.error.message -notlike '*will-not-launch.exe*' -or $after.stage -cne 'rolled_back' -or $after.previous -cne '2.0.0' -or
        $null -ne $after.recovery -or $after.receipt -cne $before.receipt -or $after.entry -cne $before.entry -or
        $after.image -cne $before.image -or (Compare-Object $beforeTree @(Read-LabTree $root) -SyncWindow 0) -or
        (Test-Path -LiteralPath (Join-Path $state 'Staging'))) {
        throw 'The late failure did not recover the exact prepared signed fixture.'
    }
    $candidateCopies = @(Get-ChildItem -LiteralPath $state -File -Filter 'uninstall-*.exe' | Where-Object {
        $_.FullName -cne $after.image -and (Get-LabHash $_.FullName) -ceq (Get-LabHash $failed)
    })
    if ($candidateCopies.Count -ne 1) { throw 'The failed signed Setup did not reach its distinct registered image.' }
    [IO.Directory]::CreateDirectory($control) | Out-Null
    [IO.File]::WriteAllText($profilePath, '{"fixture":"keep profile outside app root"}')
    [IO.File]::WriteAllText($sentinel, 'User-added data. Setup did not install this file.')
    [ordered]@{
        manifest_sha256 = $ExpectedManifestSha256.ToLowerInvariant()
        original = $after
        stock_tree = $beforeTree
        app_tree_with_sentinel = @(Read-LabTree $root)
        profile_hash = Get-LabHash $profilePath
        sentinel_hash = Get-LabHash $sentinel
        failed_image = $candidateCopies[0].FullName
        failed_image_hash = Get-LabHash $candidateCopies[0].FullName
        observed_failure = $failure.error.message
    } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $proofPath -Encoding utf8NoBOM
    Write-Output 'Prepared exact recovered lab with one recorded installed image, absent Staging, user-added file, and separate profile. Nothing was uninstalled.'
}
$expected = Get-Content -Raw -LiteralPath $proofPath | ConvertFrom-Json
if ($expected.manifest_sha256 -cne $ExpectedManifestSha256.ToLowerInvariant() -or (Get-LabHash $profilePath) -cne $expected.profile_hash -or
    (Get-LabHash $expected.failed_image) -cne $expected.failed_image_hash) { throw 'The preserved profile or failed image did not match the prepared lab.' }
if ((-not (Test-Path -LiteralPath $root)) -and (-not (Test-Path -LiteralPath $registry))) {
    if ($Mode -ne 'Status' -or (Test-Path -LiteralPath $receipt) -or (Test-Path -LiteralPath $journal) -or
        (Get-LabHash $parked) -cne $expected.sentinel_hash) { throw 'Removal is not fully verified.' }
    [pscustomobject]@{ result = 'RemovedOnlyApp'; profile = $profilePath; preservedNote = $parked; registration = 'absent'; receipt = 'absent'; journal = 'absent' } | ConvertTo-Json
    exit 0
}
$now = Read-InstalledLab
if ($now.entry -cne $expected.original.entry -or $now.receipt -cne $expected.original.receipt -or $now.journal -cne $expected.original.journal -or
    $now.image -cne $expected.original.image -or (Test-Path -LiteralPath (Join-Path $state 'Staging'))) {
    throw 'The live recovered lab no longer matches its expected state.'
}
if ($Mode -eq 'ParkSentinel') {
    if ((Test-Path -LiteralPath $parked) -or (Get-LabHash $sentinel) -cne $expected.sentinel_hash -or
        (Compare-Object @($expected.app_tree_with_sentinel) @(Read-LabTree $root) -SyncWindow 0)) {
        throw 'The known fixture sentinel or app changed; no file was moved.'
    }
    Move-Item -LiteralPath $sentinel -Destination $parked
}
$parkedNow = Test-Path -LiteralPath $parked -PathType Leaf
$expectedTree = if ($parkedNow) { @($expected.stock_tree) } else { @($expected.app_tree_with_sentinel) }
if ((Compare-Object $expectedTree @(Read-LabTree $root) -SyncWindow 0) -or ($parkedNow -and (Get-LabHash $parked) -cne $expected.sentinel_hash)) {
    throw 'The lab app or parked note does not match its baseline.'
}
$result = if ($parkedNow) { 'ReadyForCleanRetry' } else { 'ReadyForExpectedRefusal' }
[pscustomobject]@{ result = $result; app = 'AppWrap Settings Lab'; registration = $registry; uninstaller = $now.image;
    receiptSha256 = $now.receipt; journalSha256 = $now.journal; separateProfile = $profilePath; note = $(if ($parkedNow) {$parked} else {$sentinel}) } | ConvertTo-Json
