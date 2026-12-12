# Compatible with the Windows PowerShell 5.1 inbox on an unmodified guest.
param(
    [ValidateSet('Verify','LaunchSetup','LaunchStudio','CheckInstall')][string]$Mode = 'Verify',
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedManifestSha256,
    [switch]$ConfirmDisposableGuest
)
$ErrorActionPreference = 'Stop'
$id = 'appwrap-crt-clean-lab-cbcd21b'
$model = (Get-CimInstance -ClassName Win32_ComputerSystem).Model
$os = Get-CimInstance -ClassName Win32_OperatingSystem
if (-not $ConfirmDisposableGuest -or -not [Environment]::Is64BitProcess -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -or
    $model -notmatch '(?i)VirtualBox|Virtual Machine|VMware' -or [int]$os.BuildNumber -lt 22000 -or $os.ProductType -ne 1) {
    throw 'Use this lab only in an expressly confirmed disposable Windows 11 x64 virtual guest.'
}
$volumes = @([IO.DriveInfo]::GetDrives() | Where-Object { $_.DriveType -eq [IO.DriveType]::CDRom -and $_.IsReady -and $_.VolumeLabel -ceq 'APPWRAPCRT' })
if ($volumes.Count -ne 1 -or [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\') -ine $volumes[0].RootDirectory.FullName.TrimEnd('\')) {
    throw 'Run from the root of the one read-only optical volume marked APPWRAPCRT.'
}

function Get-LabHash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
$manifest = Join-Path $PSScriptRoot 'lab-manifest.json'
if ((Get-LabHash $manifest) -cne $ExpectedManifestSha256.ToLowerInvariant()) { throw 'The attached media is not the exact lab.' }
$lab = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
$expected = @('AppWrap-x64-Static-Lab.exe','AppWrap-x64-Static-Lab-cli.exe','AppWrap-StaticCRT-Lab-Setup.exe','pe-imports.json','Test-CleanGuest.ps1')
if ($lab.revision -cne 'cbcd21b81402c03f6187c42d2248379154aa1f5d' -or $lab.provenExperimentRun -ne 49034450232 -or
    $lab.target -cne 'x86_64-pc-windows-msvc' -or $lab.crt -cne 'static' -or $lab.rustc -cne '1.100.1' -or
    $lab.rustflags -cne '-C target-feature=+crt-static' -or $lab.volume -cne 'APPWRAPCRT' -or
    $lab.fixture.id -cne $id -or $lab.fixture.version -cne '1.0.0' -or $lab.fixture.name -cne 'AppWrap Static CRT Lab' -or
    $lab.fixture.keyId -cne 'lab-crt' -or $lab.fixture.publicKey -cnotmatch '^[a-f0-9]{64}$' -or
    $lab.fixture.marker -cne 'proof.txt' -or $lab.fixture.markerSha256 -cnotmatch '^[a-f0-9]{64}$' -or
    $lab.files.Count -ne $expected.Count -or
    (Compare-Object @($expected + 'lab-manifest.json') @(Get-ChildItem -LiteralPath $PSScriptRoot -Force | ForEach-Object Name) -CaseSensitive)) {
    throw 'Unexpected fixture, signature settings, architecture, or contents on the media.'
}
foreach ($item in $expected) {
    $declared = @($lab.files | Where-Object name -CEQ $item)
    $file = Join-Path $PSScriptRoot $item
    if ($declared.Count -ne 1 -or (Get-Item -LiteralPath $file).Length -ne $declared[0].bytes -or
        (Get-LabHash $file) -cne $declared[0].sha256) { throw "Wrong bytes for $item." }
}
$pe = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'pe-imports.json') -Raw | ConvertFrom-Json
for ($i = 0; $i -lt 3; $i++) {
    $image = $pe.images[$i]
    $file = Join-Path $PSScriptRoot $expected[$i]
    $subsystem = if ($i -eq 1) { 3 } else { 2 }
    if ($pe.revision -cne $lab.revision -or $pe.harness -cne $lab.stagingCommit -or $pe.run -ne $lab.stagingRun -or
        -not $pe.checks.stagedSetupHostedHeadlessInstall -or $pe.checks.verifiedPublicKey -cne $lab.fixture.publicKey -or
        $image.architecture -cne 'x64' -or $image.subsystem -ne $subsystem -or $image.sha256 -cne (Get-LabHash $file) -or
        (@($image.direct) + @($image.delayed) -match '^(vcruntime|msvcp|concrt|vcamp|vcomp|msvcr[0-9])')) {
        throw "Unexpected PE architecture, CRT or provenance for $($expected[$i])."
    }
}

$system = [Environment]::SystemDirectory
$redistNames = @('vcruntime140.dll','vcruntime140_1.dll','vcruntime140_threads.dll','msvcp140.dll','msvcp140_1.dll','msvcp140_2.dll','concrt140.dll')
foreach ($folder in @($system, $env:SystemRoot)) {
    foreach ($name in $redistNames) {
        if (Test-Path -LiteralPath (Join-Path $folder $name)) { throw "Not a no-runtime guest: found $name in $folder." }
    }
}
foreach ($key in @('HKLM:\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64','HKLM:\SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x64')) {
    if ((Test-Path -LiteralPath $key) -and (Get-ItemProperty -LiteralPath $key).Installed -eq 1) { throw 'An installed x64 Visual C++ runtime is registered.' }
}

$root = Join-Path $env:LOCALAPPDATA "Programs\$id"
$state = Join-Path $env:LOCALAPPDATA "AppWrap\State\$id"
$arp = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
foreach ($key in @("HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id","HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\$id")) {
    if (Test-Path -LiteralPath $key) { throw 'Unexpected machine-wide registration for the lab.' }
}
if ($Mode -in 'LaunchSetup','LaunchStudio') {
    foreach ($existing in @($root,$state,$arp)) { if (Test-Path -LiteralPath $existing) { throw 'Use a fresh, empty fixture state.' } }
}

function Invoke-LabProcess([string]$Path, [string]$Arguments, [switch]$Graphical) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $Path
    $info.Arguments = $Arguments
    $info.WorkingDirectory = $PSScriptRoot
    $info.UseShellExecute = $false
    $info.CreateNoWindow = -not $Graphical
    # Exclude ambient toolchain and app bins that could supply unrelated CRT DLLs.
    $info.EnvironmentVariables['Path'] = "$system;$env:SystemRoot"
    $info.EnvironmentVariables.Remove('APPWRAP_HEADLESS')
    $info.RedirectStandardError = -not $Graphical
    $info.RedirectStandardOutput = -not $Graphical
    $process = [Diagnostics.Process]::Start($info)
    try {
        if ($Graphical) {
            if ($process.WaitForExit(1500)) { throw ('Graphical launch exited with code 0x{0:X8}.' -f $process.ExitCode) }
            Write-Output "Launched process $($process.Id). Observe the window; a process ID alone does not prove the UI rendered."
        } else {
            $out = $process.StandardOutput.ReadToEndAsync()
            $err = $process.StandardError.ReadToEndAsync()
            if (-not $process.WaitForExit(45000)) { $process.Kill(); throw 'Fixture verification timed out.' }
            $stdout = $out.GetAwaiter().GetResult()
            $diagnostic = $err.GetAwaiter().GetResult()
            if ($process.ExitCode -ne 0 -or -not $stdout.Trim()) {
                throw ('Fixture verification returned code 0x{0:X8}. {1}' -f $process.ExitCode,$diagnostic)
            }
            $stdout | ConvertFrom-Json
        }
    } finally { $process.Dispose() }
}

$studio = Join-Path $PSScriptRoot $expected[0]
$cli = Join-Path $PSScriptRoot $expected[1]
$setup = Join-Path $PSScriptRoot $expected[2]
$verify = ('verify "{0}" --trusted-key {1} --json' -f $setup,$lab.fixture.publicKey)
foreach ($check in @(@{path=$cli;args=$verify},@{path=$studio;args="--cli $verify"},@{path=$setup;args="--cli $verify"})) {
    $proof = Invoke-LabProcess $check.path $check.args
    if ($proof.id -cne $id -or $proof.version -cne '1.0.0' -or $proof.files -ne 1 -or -not $proof.trusted) {
        throw 'AppWrap did not verify the exact trusted fixture.'
    }
}
Write-Output "All three signed-fixture verification entry points started on Windows build $($os.BuildNumber), with no separately installed x64 CRT found and only Windows system paths in PATH."

if ($Mode -eq 'LaunchSetup') { Invoke-LabProcess $setup '' -Graphical }
if ($Mode -eq 'LaunchStudio') { Invoke-LabProcess $studio '' -Graphical }
if ($Mode -eq 'CheckInstall') {
    $receipt = Get-Content -LiteralPath (Join-Path $state 'install-receipt.json') -Raw | ConvertFrom-Json
    $journal = Get-Content -LiteralPath (Join-Path $state 'install-journal.json') -Raw | ConvertFrom-Json
    $entry = Get-ItemProperty -LiteralPath $arp
    $image = [IO.Path]::GetFullPath($receipt.uninstaller)
    if ($receipt.app_id -cne $id -or $receipt.version -cne '1.0.0' -or $receipt.scope -cne 'per-user' -or $receipt.install_root -ne $root -or
        $journal.stage -cne 'complete' -or $journal.version -cne '1.0.0' -or
        $entry.DisplayName -cne $lab.fixture.name -or $entry.DisplayVersion -cne '1.0.0' -or $entry.InstallLocation -ne $root -or
        [IO.Path]::GetDirectoryName($image) -ne $state -or [IO.Path]::GetFileName($image) -cnotmatch '^uninstall-[0-9a-f]{32}\.exe$' -or
        $entry.UninstallString -cne ('"{0}" --cli uninstall --app-id {1} --silent' -f $image,$id) -or
        (Get-LabHash $image) -cne (Get-LabHash $setup) -or
        (Get-LabHash (Join-Path $root $lab.fixture.marker)) -cne $lab.fixture.markerSha256) {
        throw 'The per-user receipt, marker, registered image or installed identity does not match.'
    }
    Write-Output 'The exact signed text file, per-user registration, uninstall image, receipt and Complete journal verify. No app was launched or removed by this check.'
}
