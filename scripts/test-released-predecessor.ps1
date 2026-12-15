param(
    [Parameter(Mandatory = $true)]
    [string]$Executable
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or
    -not [Environment]::Is64BitProcess) {
    throw 'Use the dedicated disposable GitHub-hosted x64 Windows qualification only.'
}

$binary = (Resolve-Path -LiteralPath $Executable).Path
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$work = Join-Path $temp ('appwrap-release-qualification-' + [guid]::NewGuid().ToString('N'))
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($work)) -ne $temp -or (Test-Path -LiteralPath $work)) {
    throw 'Unsafe fixture directory.'
}
[IO.Directory]::CreateDirectory($work) | Out-Null
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap'
$machineRegistration = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap'
$machine32Registration = 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\appwrap'
foreach ($path in @($registration, $machineRegistration, $machine32Registration, (Join-Path $env:ProgramFiles 'appwrap'))) {
    if (Test-Path -LiteralPath $path) { throw "An existing AppWrap install would be affected: $path" }
}

function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }

function Invoke-AppWrap(
    [string]$Image,
    [string[]]$Arguments,
    [string]$Profile,
    [int[]]$ExitCodes = @(0)
) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Image
    $info.WorkingDirectory = $work
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.Environment['LOCALAPPDATA'] = Join-Path $Profile 'Local'
    $info.Environment['APPDATA'] = Join-Path $Profile 'Roaming'
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    foreach ($secret in @('GH_TOKEN', 'GITHUB_TOKEN', 'ACTIONS_RUNTIME_TOKEN')) {
        $info.Environment.Remove($secret) | Out-Null
    }
    $info.ArgumentList.Add('--cli')
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "$([IO.Path]::GetFileName($Image)) $($Arguments[0]) timed out."
        }
        $out = $outTask.GetAwaiter().GetResult()
        $err = $errTask.GetAwaiter().GetResult()
        if ($process.ExitCode -notin $ExitCodes) {
            throw "$([IO.Path]::GetFileName($Image)) $($Arguments[0]) exited $($process.ExitCode) (expected $($ExitCodes -join '/')). $err $out"
        }
        if ($process.ExitCode -eq 0) { return ($out | ConvertFrom-Json) }
        if (-not [string]::IsNullOrWhiteSpace($out)) { throw 'Failed command unexpectedly returned stdout.' }
        return [pscustomobject]@{ exit = $process.ExitCode; error = ($err | ConvertFrom-Json).error }
    }
    finally { $process.Dispose() }
}

function Get-OfficialSetup([string]$Version, [string]$Commit, [string]$Digest) {
    # Both independent sources agree: peeled tag and the release asset digest.
    $tag = "v$Version"
    $ref = git ls-remote --tags origin "refs/tags/$tag^{}"
    if (($ref -split '\s+')[0] -cne $Commit) { throw "Unexpected source tag for $tag." }
    $name = "AppWrap-$tag-x64-Setup.exe"
    $release = gh release view $tag --repo SeanShaffer88/AppWrap --json assets,body | ConvertFrom-Json
    $asset = @($release.assets | Where-Object name -CEQ $name)
    if ($asset.Count -ne 1 -or $asset[0].digest -cne "sha256:$Digest" -or
        -not $release.body.Contains($Digest)) {
        throw "The release digest or release notes for $name do not match the pinned value."
    }
    $file = Join-Path $work $name
    gh release download $tag --repo SeanShaffer88/AppWrap --pattern $name --output $file | Out-Host
    if ((Hash $file) -cne $Digest) { throw "Downloaded Setup digest does not match $tag." }
    Write-Host "Verified official $tag source $Commit and Setup SHA-256 $Digest."
    return $file
}

function Check-VerifiedPackage([string]$Image, [string]$Version, [string]$Profile) {
    # Only call after binding the exact immutable release bytes to the pinned
    # digest, or after explicitly compiling the candidate in this job.
    $metadata = Invoke-AppWrap $Image @('inspect', $Image) $Profile
    if ($metadata.id -cne 'appwrap' -or $metadata.version -cne $Version -or
        $metadata.publisher -cne 'Sean Shaffer' -or $metadata.key_id -cne 'release' -or
        $metadata.public_key -notmatch '^[a-fA-F0-9]{64}$' -or $metadata.files -lt 24) {
        throw "The verified image has unexpected production package metadata for $Version."
    }
    $proof = Invoke-AppWrap $Image @('verify', $Image, '--trusted-key', $metadata.public_key) $Profile
    if (-not $proof.trusted) { throw 'The embedded payload signature did not verify.' }
    Write-Host "Verified $Version production package and Ed25519 payload ($($metadata.files) files)."
    return $metadata.public_key
}

function Build-ProductionShapeCandidate([string]$Profile, [switch]$FailLaunch) {
    $loader = Join-Path ([IO.Path]::GetDirectoryName($binary)) 'WebView2Loader.dll'
    if (-not (Test-Path -LiteralPath $loader)) {
        # Same pinned Microsoft package as the production release workflow.
        $archive = Join-Path $work 'Microsoft.Web.WebView2.1.0.2903.40.zip'
        $loaderFolder = Join-Path $work 'webview2-loader'
        if (-not (Test-Path -LiteralPath $loaderFolder)) {
            Invoke-WebRequest -Uri 'https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/1.0.2903.40' -OutFile $archive
            Expand-Archive -LiteralPath $archive -DestinationPath $loaderFolder
        }
        $loader = Join-Path $loaderFolder 'build\native\x64\WebView2Loader.dll'
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $loader
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation(?:,|$)') {
        throw 'The candidate WebView2 loader does not have a valid Microsoft signature.'
    }
    Write-Host "Included signed Microsoft WebView2 x64 loader SHA-256 $(Hash $loader)."

    # Matches the actual production Setup inputs in scripts/package_release.py.
    # Does not clone the release-signing key or build/publish PortableApps.
    $files = [ordered]@{
        'AppWrap.exe' = $binary
        'WebView2Loader.dll' = $loader
        'LICENSE' = 'LICENSE'
        'README.md' = 'README.md'
        'SOURCE-AVAILABILITY.md' = 'SOURCE-AVAILABILITY.md'
        'THIRD-PARTY-NOTICES.md' = 'THIRD-PARTY-NOTICES.md'
    }
    foreach ($item in (Get-ChildItem -LiteralPath docs -Filter '*.md' -File | Sort-Object Name)) {
        $files["Docs/$($item.Name)"] = $item.FullName
    }
    foreach ($item in (Get-ChildItem -LiteralPath ui/examples -Filter '*.toml' -File | Sort-Object Name)) {
        $files["Examples/$($item.Name)"] = $item.FullName
    }
    $label = $(if ($FailLaunch) { 'failing' } else { 'candidate' })
    $payload = Join-Path $work "$label-payload"
    $entries = foreach ($name in ($files.Keys | Sort-Object -CaseSensitive)) {
        if ($name -notmatch '^[A-Za-z0-9._/-]+$') { throw "Unsafe staged filename $name." }
        $destination = Join-Path $payload $name
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination)) | Out-Null
        Copy-Item -LiteralPath $files[$name] -Destination $destination
        '[[files]]'
        "source = ""$name"""
        "destination = ""{app}/$name"""
        'component = "core"'
        'executable = ' + ($(if ($name -ceq 'AppWrap.exe') { 'true' } else { 'false' }))
        ''
    }
    [IO.Directory]::CreateDirectory((Join-Path $payload 'assets')) | Out-Null
    Copy-Item -LiteralPath ui/icons/128x128.png -Destination (Join-Path $payload 'assets/icon.png')
    $manifest = Join-Path $work "$label-Installer.toml"
    $template = Get-Content -LiteralPath packaging/AppWrap-Installer.toml -Raw
    if ($FailLaunch) {
        # Inert text: Windows refuses to start it, after files and registration are written.
        [IO.File]::WriteAllText((Join-Path $payload 'not-a-program.exe'), 'Inert text. This is not a program.')
        $entries += @('[[files]]', 'source = "not-a-program.exe"', 'destination = "{app}/not-a-program.exe"', 'component = "core"', 'executable = true', '')
        $template = $template.Replace('main_executable = "AppWrap.exe"', 'main_executable = "not-a-program.exe"')
    }
    $template.Replace('@VERSION@', '1.13.0').Replace('@FILES@', ($entries -join [Environment]::NewLine).TrimEnd()) |
        Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    $key = Join-Path $work "$label-qualification.key"
    $setup = Join-Path $work "AppWrap-v1.13.0-x64-$label.exe"
    $newKey = Invoke-AppWrap $binary @('keygen', $key) $Profile
    $build = Invoke-AppWrap $binary @('compile', $manifest, '--root', $payload,
        '--output', $setup, '--runtime', $binary, '--signing-key', $key, '--key-id', 'release') $Profile
    $digest = Hash $setup
    if ($build.sha256 -cne $digest -or $build.public_key -cne $newKey.public_key) {
        throw 'Candidate Setup differs from the compiler record.'
    }
    Write-Host "Built production-manifest candidate with $($files.Count) files, compiled runtime SHA-256 $(Hash $binary) and test-only Setup SHA-256 $digest."
    return $setup
}

$vc = foreach ($filename in @('VCRUNTIME140.dll', 'VCRUNTIME140_1.dll')) {
    $library = Get-Item -LiteralPath (Join-Path "$env:SystemRoot\System32" $filename)
    "$filename $($library.VersionInfo.FileVersion)"
}
Write-Output "Hosted Windows $([Environment]::OSVersion.Version), x64, with $($vc -join ', '). This is not a no-redistributable test."

$results = [Collections.Generic.List[string]]::new()
function Require([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Scenario([string]$Name, [scriptblock]$Body) {
    try { $detail = & $Body; $line = "PASS | $Name | $detail" }
    catch { $line = "FAIL | $Name | $($_.Exception.Message)" }
    $line = $line -replace "[\r\n]+", ' '
    $results.Add($line)
    Write-Host "::notice::$($line.Replace('%', '%25'))"
}

function New-Profile([string]$Name) {
    # The registry key is shared by every profile; only this script's own
    # fixture install can be there (checked before the first scenario).
    if (Test-Path -LiteralPath $registration) { Remove-Item -LiteralPath $registration -Recurse }
    $p = Join-Path $work $Name
    foreach ($dir in @('Local', 'Roaming')) { [IO.Directory]::CreateDirectory((Join-Path $p $dir)) | Out-Null }
    $state = Join-Path $p 'Local\AppWrap\State\appwrap'
    $root = Join-Path $p 'Local\Programs\appwrap'
    [pscustomobject]@{
        Path = $p; Root = $root; State = $state
        Exe = Join-Path $root 'AppWrap.exe'
        Marker = Join-Path $root 'integration.json'
        Receipt = Join-Path $state 'install-receipt.json'
        Journal = Join-Path $state 'install-journal.json'
        Shortcut = Join-Path $p 'Roaming\Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'
        # Synthetic settings outside the install folder.
        Settings = @((Join-Path $p 'Roaming\AppWrap\settings.json'), (Join-Path $p 'Local\com.appwrap.studio\EBWebView\sentinel.txt'))
    }
}

function Install-Predecessor($P) {
    $first = Invoke-AppWrap $old (@('install', $old, '--trusted-key', $oldKey, '--shortcut', 'AppWrap=off') + $flags) $P.Path
    Require ($first.version -eq '1.12.0') 'The 1.12.0 install did not finish.'
    [IO.File]::WriteAllText($P.Marker, '{"appwrap_qualification":"user data survives"}')
    foreach ($file in $P.Settings) {
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file)) | Out-Null
        [IO.File]::WriteAllText($file, 'synthetic setting')
    }
}

function Snapshot($P) {
    $entry = Get-ItemProperty -LiteralPath $registration
    @(@($P.Exe, $P.Marker, $P.Receipt) + $P.Settings | ForEach-Object { Hash $_ }) +
        @($entry.DisplayVersion, $entry.UninstallString)
}
function Same($A, $B) { ($A -join '|') -ceq ($B -join '|') }
function Settings-Intact($P) {
    foreach ($file in $P.Settings) {
        if (-not (Test-Path -LiteralPath $file) -or [IO.File]::ReadAllText($file) -cne 'synthetic setting') { return $false }
    }
    return $true
}
function Upgrade($P) {
    Invoke-AppWrap $candidate (@('install', $candidate, '--trusted-key', $candidateKey) + $flags) $P.Path
}

$old = Get-OfficialSetup '1.12.0' 'a2660a84d55d8f367fe8529394bc48ca0135c202' '2ffb9731d23a7ef0f4dd508d19e2c589ad875befda46b0d3182c3a0a80263d62'
$released = Get-OfficialSetup '1.13.0' '57d9cb3641e4b01c5fbd58a5e19c1cdb56ef38c4' 'c97405e34229e6402504354c7c4330a3a615e272c92281d7181ad4b78cc41102'
$build = New-Profile 'build'
$candidate = Build-ProductionShapeCandidate $build.Path
$failing = Build-ProductionShapeCandidate $build.Path -FailLaunch
$oldKey = Check-VerifiedPackage $old '1.12.0' $build.Path
$releasedKey = Check-VerifiedPackage $released '1.13.0' $build.Path
$candidateKey = Check-VerifiedPackage $candidate '1.13.0' $build.Path
$failingKey = Check-VerifiedPackage $failing '1.13.0' $build.Path
$flags = @('--scope', 'user', '--silent', '--no-launch')

Scenario 'clean preview with default shortcut' {
    $p = New-Profile 'preview'
    $r = Invoke-AppWrap $candidate (@('install', $candidate, '--trusted-key', $candidateKey, '--dry-run') + $flags) $p.Path
    Require ($r.isDryRun -and -not (Test-Path -LiteralPath $p.Root) -and -not (Test-Path -LiteralPath $registration)) 'Preview wrote to disk.'
    'nothing written'
}

Scenario 'published 1.13.0 refuses 1.12.0 (reproduction)' {
    $p = New-Profile 'repro'; Install-Predecessor $p; $before = Snapshot $p
    $r = Invoke-AppWrap $released (@('install', $released, '--trusted-key', $releasedKey, '--shortcut', 'AppWrap=off') + $flags) $p.Path @(1)
    Require (Same $before (Snapshot $p)) 'The refusal changed files.'
    "refused, nothing changed: $($r.error.message)"
}

Scenario 'candidate upgrades 1.12.0, keeps settings' {
    $p = New-Profile 'upgrade'; Install-Predecessor $p
    $marker = Hash $p.Marker
    $r = Upgrade $p
    $entry = Get-ItemProperty -LiteralPath $registration
    Require ($r.version -eq '1.13.0' -and $r.previousVersion -eq '1.12.0') 'Wrong versions.'
    Require ($entry.DisplayVersion -eq '1.13.0' -and (Hash $p.Exe) -ceq (Hash $binary)) 'Registration or executable not updated.'
    Require ((Get-Content -Raw -LiteralPath $p.Journal | ConvertFrom-Json).stage -eq 'complete') 'Journal not complete.'
    Require ((Settings-Intact $p) -and (Hash $p.Marker) -ceq $marker) 'Settings or user file changed.'
    Require (Test-Path -LiteralPath $p.Shortcut) 'No Start Menu shortcut.'
    "one HKCU entry at 1.13.0, shortcut present, synthetic settings unchanged"
}

Scenario 'failed upgrade from 1.12.0 rolls back automatically' {
    $p = New-Profile 'autorollback'; Install-Predecessor $p; $before = Snapshot $p
    $r = Invoke-AppWrap $failing @('install', $failing, '--trusted-key', $failingKey, '--scope', 'user', '--silent', '--launch') $p.Path @(1)
    Require ($r.error.message -like '*not-a-program.exe*') "Failed for another reason: $($r.error.message)"
    Require (Same $before (Snapshot $p)) "Predecessor not restored exactly. Before: $($before -join ',') After: $((Snapshot $p) -join ',')"
    'exe, user file, receipt, settings and registration restored'
}

Scenario 'manual rollback to 1.12.0' {
    $p = New-Profile 'manualrollback'; Install-Predecessor $p; $before = Snapshot $p
    Upgrade $p | Out-Null
    Invoke-AppWrap $candidate @('rollback', 'to', $candidate, '1.12.0', '--trusted-key', $candidateKey) $p.Path | Out-Null
    $after = Snapshot $p
    Require ($after[0] -ceq $before[0] -and $after[1] -ceq $before[1] -and (Settings-Intact $p)) 'Old executable or settings not restored.'
    $entry = Get-ItemProperty -LiteralPath $registration
    $receipt = Get-Content -Raw -LiteralPath $p.Receipt | ConvertFrom-Json
    $stage = Get-Content -Raw -LiteralPath $p.Journal | ConvertFrom-Json
    $note = "DisplayVersion=$($entry.DisplayVersion); receipt=$($receipt.version); journal=$($stage.stage)/$($stage.version); uninstall image restored=$($after[-1] -ceq $before[-1])"
    Require ($entry.DisplayVersion -eq '1.12.0' -and $receipt.version -eq '1.12.0' -and $after[-1] -ceq $before[-1]) "Mixed state: $note"
    Require ($stage.version -eq '1.12.0' -and $stage.stage -eq 'complete') "Journal not restored: $note"
    $again = Upgrade $p
    Require ($again.version -eq '1.13.0' -and (Settings-Intact $p)) 'Upgrade after rollback failed.'
    "$note; upgrade after rollback succeeded"
}

Scenario 'registered uninstall after upgrade' {
    $p = New-Profile 'uninstall'; Install-Predecessor $p; Upgrade $p | Out-Null
    $command = (Get-ItemProperty -LiteralPath $registration).UninstallString
    Require ($command -match '^"([^"]+)" --cli uninstall --app-id appwrap --silent$') "Unexpected command: $command"
    $image = $Matches[1]
    $arguments = @('uninstall', '--app-id', 'appwrap', '--silent')
    $before = Snapshot $p
    $r = Invoke-AppWrap $image $arguments $p.Path @(1)
    Require (Same $before (Snapshot $p)) 'A refused uninstall changed files.'
    $kept = Join-Path $p.Path 'kept-integration.json'
    [IO.File]::Move($p.Marker, $kept)
    Invoke-AppWrap $image $arguments $p.Path | Out-Null
    Require (-not (Test-Path -LiteralPath $registration)) 'Installed Apps entry remains.'
    Require (-not (Test-Path -LiteralPath $p.Exe)) 'Executable remains.'
    Require (-not (Test-Path -LiteralPath $p.Shortcut)) 'Shortcut remains.'
    Require (Settings-Intact $p) 'Uninstall removed settings.'
    "refused while an unknown file was present ($($r.error.message)); clean retry removed app, entry, shortcut; settings kept"
}

if (Test-Path -LiteralPath $registration) { Remove-Item -LiteralPath $registration -Recurse }
$report = @("Hosted $((Get-CimInstance Win32_OperatingSystem).Caption) x64 (not Windows 11)") + $results
$report | Write-Output
if ($env:GITHUB_STEP_SUMMARY) { $report | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY }
if ($results | Where-Object { $_ -like 'FAIL*' }) { exit 1 }
