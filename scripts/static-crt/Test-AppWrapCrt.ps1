param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][string]$Evidence,
    [Parameter(Mandatory)][ValidateSet('dynamic','static')][string]$Crt,
    [string]$Bundle
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$revision = 'cbcd21b81402c03f6187c42d2248379154aa1f5d'
$target = 'x86_64-pc-windows-msvc'
$staging = -not [string]::IsNullOrWhiteSpace($Bundle)
$branch = if ($staging) { 'refs/heads/test/static-crt-clean-guest-cbcd21b' } else { 'refs/heads/test/static-crt-cbcd21b' }
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or
    $env:GITHUB_REF -ne $branch -or ($staging -and $Crt -cne 'static') -or -not $env:RUNNER_TEMP -or
    -not [Environment]::Is64BitProcess) { throw 'This install lab is only for its disposable hosted x64 Windows job.' }
$sourceDir = (Resolve-Path -LiteralPath $Source).Path
if ((git -C $sourceDir rev-parse HEAD).Trim() -cne $revision -or (git -C $sourceDir status --porcelain)) {
    throw 'Wrong or modified AppWrap source; the experiment must use the exact #93 tree.'
}
$evidenceDir = [IO.Path]::GetFullPath($Evidence)
$bundleDir = if ($staging) { [IO.Path]::GetFullPath($Bundle) }
[IO.Directory]::CreateDirectory($evidenceDir) | Out-Null
$work = Join-Path $env:RUNNER_TEMP ('appwrap-static-crt-' + [guid]::NewGuid().ToString('N'))
$local = Join-Path $work 'Local'
$roaming = Join-Path $work 'Roaming'
$src = Join-Path $work 'payload'
foreach ($dir in @($local,$roaming,$src)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }

function Invoke-ExperimentImage([string]$Image, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Image
    $info.WorkingDirectory = $work
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.Environment['LOCALAPPDATA'] = $local
    $info.Environment['APPDATA'] = $roaming
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    foreach ($secret in @('GH_TOKEN','GITHUB_TOKEN','ACTIONS_RUNTIME_TOKEN')) { $info.Environment.Remove($secret) | Out-Null }
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) { $process.Kill($true); throw 'AppWrap experiment process timed out.' }
        $stdout = $out.GetAwaiter().GetResult()
        $stderr = $err.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0 -or -not $stdout.Trim()) {
            throw "AppWrap process did not return JSON (exit $($process.ExitCode)): $stdout $stderr"
        }
        $stdout | ConvertFrom-Json
    } finally { $process.Dispose() }
}

$record = [ordered]@{
    revision=$revision; harness=$env:GITHUB_SHA; run=$env:GITHUB_RUN_ID; crt=$Crt; target=$target
    toolchain=(rustc +1.100.1 -Vv | Out-String).Trim()
    image=$env:ImageVersion
    hostedRuntime=@(foreach ($name in @('vcruntime140.dll','vcruntime140_1.dll')) {
        $location = Join-Path $env:SystemRoot "System32\$name"
        @{name=$name; installed=(Test-Path -LiteralPath $location); version=(Get-Item -LiteralPath $location -ErrorAction SilentlyContinue).VersionInfo.FileVersion}
    })
    checks=[ordered]@{}; images=@()
}
function Save-Evidence {
    $record | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $evidenceDir "$Crt.json") -Encoding utf8NoBOM
}
Save-Evidence

Push-Location $sourceDir
try {
    Write-Output "AppWrap source $revision; toolchain $($record.toolchain); CRT experiment: $Crt."
    # An explicit Cargo target confines RUSTFLAGS to target crates (including native
    # target build flags such as zstd), without changing host-side proc macros.
    # This intentionally does not touch Cargo configuration or the PAF launcher.
    $priorFlags = $env:RUSTFLAGS
    $priorTarget = $env:CARGO_TARGET_DIR
    try {
        if ($env:CARGO_ENCODED_RUSTFLAGS -or $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS) {
            throw 'An inherited flag would obscure the CRT setting.'
        }
        $env:RUSTFLAGS = if ($Crt -ceq 'static') { '-C target-feature=+crt-static' } else { '' }
        $env:CARGO_TARGET_DIR = Join-Path $work 'target'
        cargo +1.100.1 build --locked --release --target $target -p appwrap -p appwrap-cli
        $out = Join-Path $env:CARGO_TARGET_DIR "$target/release"
    } finally {
        $env:RUSTFLAGS = $priorFlags
        $env:CARGO_TARGET_DIR = $priorTarget
    }
    $desktop = Join-Path $out 'appwrap.exe'
    $console = Join-Path $out 'appwrap-cli.exe'
    $id = if ($staging) { 'appwrap-crt-clean-lab-cbcd21b' } else { 'appwrap-crt-proof-' + ([Guid]::NewGuid().ToString('N')) }
    $name = if ($staging) { 'AppWrap Static CRT Lab' } else { 'AppWrap CRT Fixture' }
    $manifest = Join-Path $work 'Fixture.json'
    $setup = Join-Path $work 'Signed Fixture Setup.exe'
    $key = Join-Path $work 'private-key'
    $inspect = Join-Path $PSScriptRoot 'inspect-pe-imports.py'
    # Inspect builds before executing them, then compare the generated Setup independently.
    $record.images = @(python $inspect $desktop $console | Out-String | ConvertFrom-Json)
    Save-Evidence
    $proofFile = Join-Path $src 'proof.txt'
    [IO.File]::WriteAllText($proofFile, 'AppWrap CRT qualification; no application code.')
    $keyResult = Invoke-ExperimentImage $desktop @('--cli','keygen',$key)
    if ($keyResult.public_key -notmatch '^[a-f0-9]{64}$') { throw 'Unexpected signing key.' }
    $spec = @{
        schema_version=1
        package=@{id=$id;name=$name;publisher='AppWrap CI';version='1.0.0'}
        install=@{default_scope='per_user';default_dir='{localappdata}\Programs\{app.id}';architectures=@('x64');launch_after_install=$false}
        components=@(@{id='core';name='Core';required=$true;default=$true})
        files=@(@{source='proof.txt';destination='{app}/proof.txt';component='core'})
    }
    if ($staging) {
        # Permit the normal graphical Setup path for this ephemeral *test* signer
        # without --allow-untrusted; the guest still independently checks the
        # known manifest and file hashes and the signer out of band before launch.
        $spec.security = @{require_payload_signature=$true;trusted_public_keys=@($keyResult.public_key)}
    }
    $spec | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    $written = Invoke-ExperimentImage $desktop @('--cli','compile',$manifest,'--root',$src,'--output',$setup,'--runtime',$desktop,'--signing-key',$key,'--key-id','lab-crt')
    $record.images = @(python $inspect $desktop $console $setup | Out-String | ConvertFrom-Json)
    Save-Evidence
    foreach ($image in $record.images) {
        $names = @($image.direct) + @($image.delayed)
        Write-Output "$($image.name): $($image.bytes) bytes; SHA-256 $($image.sha256); direct $($image.direct -join ' '); delay $($image.delayed -join ' ')"
        if ($Crt -ceq 'static' -and @($names | Where-Object { $_ -match '^(vcruntime|msvcp|concrt|vcamp|vcomp|msvcr[0-9])' }).Count) {
            throw 'Static CRT candidate still imports a redistributable VC library.'
        }
    }
    $buildImports,$cliImports,$setupImports = $record.images
    if ($buildImports.subsystem -ne 2 -or $cliImports.subsystem -ne 3 -or $setupImports.subsystem -ne 2 -or
        ($buildImports.direct -join ',') -cne ($setupImports.direct -join ',') -or
        ($buildImports.delayed -join ',') -cne ($setupImports.delayed -join ',') -or
        ($Crt -ceq 'dynamic' -and ($setupImports.direct -notcontains 'vcruntime140.dll' -or $setupImports.direct -notcontains 'vcruntime140_1.dll'))) {
        throw 'The generated Setup did not match the expected runtime import/subsystem control.'
    }
    $consoleProof = Invoke-ExperimentImage $console @('verify',$setup,'--trusted-key',$keyResult.public_key)
    $setupProof = Invoke-ExperimentImage $setup @('--cli','verify',$setup,'--trusted-key',$keyResult.public_key)
    foreach ($proof in @($consoleProof,$setupProof)) {
        if ($proof.id -cne $id -or $proof.version -cne '1.0.0' -or $proof.files -ne 1 -or -not $proof.trusted -or
            $written.sha256 -cne $setupImports.sha256) { throw 'Package identity, content, signature or build-file hash changed.' }
    }
    $record.checks['signedOverlayVerifiedByBothEntryPoints'] = $true
    $record.checks['verifiedPublicKey'] = $keyResult.public_key
    Save-Evidence
    if ($staging) {
        $arp = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
        $installRoot = Join-Path $local "Programs\$id"
        if ((Test-Path -LiteralPath $arp) -or (Test-Path -LiteralPath $installRoot)) { throw 'The disposable fixture is not fresh.' }
        # Use the GUI-capable Setup with its built-in command and manifest pin.
        # No external pin/exemption is needed for this specific lab signature.
        $installed = Invoke-ExperimentImage $setup @('--cli','install',$setup,'--scope','user','--silent','--no-launch')
        $proofHash = (Get-FileHash -LiteralPath $proofFile -Algorithm SHA256).Hash.ToLowerInvariant()
        $installedHash = (Get-FileHash -LiteralPath (Join-Path $installRoot 'proof.txt') -Algorithm SHA256).Hash.ToLowerInvariant()
        $app = Get-ItemProperty -LiteralPath $arp
        if ($installed.appId -cne $id -or $installed.version -cne '1.0.0' -or $installed.isDryRun -or
            $installed.installRoot -ne $installRoot -or $proofHash -cne $installedHash -or $app.DisplayName -cne $name) {
            throw 'The actual static test Setup did not write the one expected signed fixture.'
        }
        $record.checks['stagedSetupHostedHeadlessInstall'] = $true
        Save-Evidence
        if (Test-Path -LiteralPath $bundleDir) { throw 'Refuse to stage over an existing folder.' }
        [IO.Directory]::CreateDirectory($bundleDir) | Out-Null
        Copy-Item -LiteralPath $desktop -Destination (Join-Path $bundleDir 'AppWrap-x64-Static-Lab.exe')
        Copy-Item -LiteralPath $console -Destination (Join-Path $bundleDir 'AppWrap-x64-Static-Lab-cli.exe')
        Copy-Item -LiteralPath $setup -Destination (Join-Path $bundleDir 'AppWrap-StaticCRT-Lab-Setup.exe')
        Copy-Item -LiteralPath (Join-Path $evidenceDir "$Crt.json") -Destination (Join-Path $bundleDir 'pe-imports.json')
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Test-CleanGuest.ps1') -Destination (Join-Path $bundleDir 'Test-CleanGuest.ps1')
        $attestation = [ordered]@{
            revision=$revision; sourceBranch='fix/qualify-recovered-registered-uninstall'
            provenExperimentRun=49034450232; provenExperimentJob=150825862092
            stagingRun=$env:GITHUB_RUN_ID; stagingCommit=$env:GITHUB_SHA
            target=$target; crt='static'; rustc='1.100.1'; rustflags='-C target-feature=+crt-static'; volume='APPWRAPCRT'
            fixture=@{id=$id;name=$name;version='1.0.0';publicKey=$keyResult.public_key;keyId='lab-crt';marker='proof.txt';markerSha256=$proofHash}
            files=@(Get-ChildItem -LiteralPath $bundleDir -File | Sort-Object Name | ForEach-Object {
                [ordered]@{name=$_.Name;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
            })
        }
        $attestationPath = Join-Path $bundleDir 'lab-manifest.json'
        $attestation | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $attestationPath -Encoding utf8NoBOM
        Write-Output "Static guest lab manifest SHA-256: $((Get-FileHash -LiteralPath $attestationPath -Algorithm SHA256).Hash.ToLowerInvariant())"
        foreach ($file in $attestation.files) { Write-Output "Stage $($file.name) $($file.bytes) $($file.sha256)" }
        return
    }
    & ./scripts/test-cli-mcp.ps1 -Executable $desktop
    $record.checks['cliAndMcp'] = $true
    Save-Evidence
    & ./scripts/test-installed-entry.ps1 -Executable $desktop
    $record.checks['signedSetupInstallUpgradeFailureRecoveredRegisteredUninstall'] = $true
    Save-Evidence
    # Only the candidate needs a repeat of the longer production-manifest link
    # path. This downloads a pinned Microsoft loader solely into CI test data if
    # needed; nothing in the product or any generated installer downloads it.
    if ($Crt -ceq 'static') {
        & ./scripts/test-stock-shortcut-rollback.ps1 -Executable $desktop
        $record.checks['productionDefaultShortcutRollbackAndRetry'] = $true
        Save-Evidence
    }
} finally { Pop-Location; Save-Evidence }
