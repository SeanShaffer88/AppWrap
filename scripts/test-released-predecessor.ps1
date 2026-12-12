param(
    [Parameter(Mandatory = $true)]
    [string]$Executable
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or
    $env:GITHUB_REF -ne 'refs/heads/test/released-predecessor-qualification' -or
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

function Build-ProductionShapeCandidate([string]$Profile) {
    $loader = Join-Path ([IO.Path]::GetDirectoryName($binary)) 'WebView2Loader.dll'
    if (-not (Test-Path -LiteralPath $loader)) {
        # Same pinned Microsoft package as the production release workflow.
        $archive = Join-Path $work 'Microsoft.Web.WebView2.1.0.2903.40.zip'
        $loaderFolder = Join-Path $work 'webview2-loader'
        Invoke-WebRequest -Uri 'https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/1.0.2903.40' -OutFile $archive
        Expand-Archive -LiteralPath $archive -DestinationPath $loaderFolder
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
    $payload = Join-Path $work 'candidate-payload'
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
    $manifest = Join-Path $work 'Candidate-Installer.toml'
    $template = Get-Content -LiteralPath packaging/AppWrap-Installer.toml -Raw
    $template.Replace('@VERSION@', '1.13.0').Replace('@FILES@', ($entries -join [Environment]::NewLine).TrimEnd()) |
        Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    $key = Join-Path $work 'candidate-qualification.key'
    $setup = Join-Path $work 'AppWrap-v1.13.0-x64-Candidate.exe'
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

$fixture = Join-Path $work 'upgrade'
$clean = Join-Path $work 'fresh-preview'
foreach ($profile in @($fixture, $clean)) {
    foreach ($dir in @('Local', 'Roaming')) { [IO.Directory]::CreateDirectory((Join-Path $profile $dir)) | Out-Null }
}
$root = Join-Path $fixture 'Local\Programs\appwrap'
$state = Join-Path $fixture 'Local\AppWrap\State\appwrap'
$journal = Join-Path $state 'install-journal.json'
$receipt = Join-Path $state 'install-receipt.json'
$payloadExecutable = Join-Path $root 'AppWrap.exe'
$marker = Join-Path $root 'integration.json'
$shortcut = Join-Path $fixture 'Roaming\Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'

$old = Get-OfficialSetup '1.12.0' 'a2660a84d55d8f367fe8529394bc48ca0135c202' '2ffb9731d23a7ef0f4dd508d19e2c589ad875befda46b0d3182c3a0a80263d62'
$released = Get-OfficialSetup '1.13.0' '57d9cb3641e4b01c5fbd58a5e19c1cdb56ef38c4' 'c97405e34229e6402504354c7c4330a3a615e272c92281d7181ad4b78cc41102'
$candidate = Build-ProductionShapeCandidate $clean
$oldKey = Check-VerifiedPackage $old '1.12.0' $fixture
$releasedKey = Check-VerifiedPackage $released '1.13.0' $fixture
$candidateKey = Check-VerifiedPackage $candidate '1.13.0' $clean
$flags = @('--scope', 'user', '--silent', '--no-launch')

# Separate clean preview: leave the default enabled. Do not ignore unexpected
# failures, and ensure neither the app directory nor registration is written.
$fresh = Invoke-AppWrap $candidate (@('install', $candidate, '--trusted-key', $candidateKey, '--dry-run') + $flags) $clean @(0, 1)
$freshRoot = Join-Path $clean 'Local\Programs\appwrap'
$freshShortcut = Join-Path $clean 'Roaming\Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'
if ((Test-Path -LiteralPath $freshRoot) -or (Test-Path -LiteralPath $freshShortcut) -or (Test-Path -LiteralPath $registration)) {
    throw 'Clean preview wrote payload files, the default shortcut, or a registration.'
}
if ($fresh.exit -eq 1) {
    if ($fresh.error.message -notlike '*AppWrap.exe*') { throw "Unexpected preview failure: $($fresh.error.message)" }
    Write-Output "CLEAN PREVIEW BLOCKED: the default shortcut still expects the missing AppWrap.exe: $($fresh.error.message)"
} else {
    if (-not $fresh.isDryRun -or $fresh.installedFiles -lt 24) { throw 'Clean preview did not return a full dry-run plan.' }
    Write-Output 'CLEAN PREVIEW PASSED: the default shortcut preview left the app and registration absent.'
}

# Mirror the qualifying Windows 11 scenario: the old fresh install needs the
# shortcut off, because it fails before copying the default target otherwise.
$first = Invoke-AppWrap $old (@('install', $old, '--trusted-key', $oldKey, '--shortcut', 'AppWrap=off') + $flags) $fixture
if ($first.isDryRun -or $first.version -ne '1.12.0' -or $first.installRoot -ne $root -or
    (Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json).stage -ne 'complete' -or
    (Get-ItemProperty -LiteralPath $registration).DisplayVersion -ne '1.12.0' -or
    (Test-Path -LiteralPath $shortcut)) {
    throw 'The exact predecessor did not leave the expected completed per-user install.'
}
[IO.File]::WriteAllText($marker, '{"appwrap_qualification":"user data survives"}')
$oldState = @($payloadExecutable, $marker, $receipt, $journal) | ForEach-Object { Hash $_ }
$oldCommand = (Get-ItemProperty -LiteralPath $registration).UninstallString
Write-Output "Official 1.12.0 installed $($first.installedFiles) files at default per-user location; predecessor journal complete."

$control = Invoke-AppWrap $released (@('install', $released, '--trusted-key', $releasedKey, '--shortcut', 'AppWrap=off') + $flags) $fixture @(1)
$afterControl = @($payloadExecutable, $marker, $receipt, $journal) | ForEach-Object { Hash $_ }
if ($control.error.message -notlike '*interrupted installation*' -or
    (Compare-Object -ReferenceObject $oldState -DifferenceObject $afterControl -SyncWindow 0) -or
    (Get-ItemProperty -LiteralPath $registration).UninstallString -ne $oldCommand) {
    throw "Official 1.13.0 did not reproduce the expected no-write refusal: $($control.error.message)"
}
Write-Output 'Published 1.13.0 reproduced interrupted-install refusal; old payload, marker, receipt, journal, and registration unchanged.'

# Same install, same app identity, new key recorded for this candidate only,
# and no shortcut override. The stock manifest enables the Start Menu entry.
$result = Invoke-AppWrap $candidate (@('install', $candidate, '--trusted-key', $candidateKey) + $flags) $fixture @(0, 1)
if ($result.exit -eq 1) {
    $afterCandidate = @($payloadExecutable, $marker, $receipt, $journal) | ForEach-Object { Hash $_ }
    $unchanged = -not (Compare-Object -ReferenceObject $oldState -DifferenceObject $afterCandidate -SyncWindow 0)
    throw "CANDIDATE UPGRADE BLOCKED: $($result.error.message). Old payload/marker/receipt/journal unchanged: $unchanged."
}
$installed = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$stateAfter = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$installedEntry = Get-ItemProperty -LiteralPath $registration
if ($result.isDryRun -or $result.version -ne '1.13.0' -or $result.previousVersion -ne '1.12.0' -or $result.installRoot -ne $root -or
    $installed.app_id -ne 'appwrap' -or $installed.version -ne '1.13.0' -or $installed.previous_version -ne '1.12.0' -or
    $installed.install_root -ne $root -or $installed.scope -ne 'per-user' -or $stateAfter.stage -ne 'complete' -or
    $installedEntry.DisplayVersion -ne '1.13.0' -or $installedEntry.InstallLocation -ne $root -or
    (Hash $payloadExecutable) -cne (Hash $binary) -or (Hash $marker) -cne $oldState[1] -or
    (Test-Path -LiteralPath $machineRegistration) -or (Test-Path -LiteralPath $machine32Registration)) {
    throw 'CANDIDATE UPGRADE accounts disagree, or the old marker was not retained.'
}
Write-Output "CANDIDATE UPGRADE PASSED: installed $($result.installedFiles) files, replaced the executable, preserved user data, and confirmed one per-user registration with matching receipt and completed journal."
$backup = Join-Path $state 'Versions\1.12.0'
$sidecar = Join-Path "$backup.integration" 'snapshot.json'
if ((Hash (Join-Path $backup 'AppWrap.exe')) -cne $oldState[0] -or
    (Hash (Join-Path $backup 'integration.json')) -cne $oldState[1] -or
    (Get-Content -Raw -LiteralPath $sidecar | ConvertFrom-Json).snapshot.arp.version -ne '1.12.0') {
    throw 'The retained rollback folder does not contain the original executable, marker, and separate prior metadata.'
}
Write-Output 'Previous executable and ordinary integration.json still match in the backup; separate metadata identifies 1.12.0.'
if (Test-Path -LiteralPath $shortcut -PathType Leaf) {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    if ($link.TargetPath -ne $payloadExecutable) { throw 'Default shortcut targets the wrong executable.' }
    Write-Output 'UPGRADE SHORTCUT PASSED: default Start Menu link points at the updated executable.'
} else {
    $folderExists = Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($shortcut)) -PathType Container
    Write-Output "UPGRADE SHORTCUT BLOCKED: default Start Menu link is absent after a successful upgrade. Parent folder exists: $folderExists."
    # Side-by-side WScript probes only in the fixture, using the actual
    # installed file, to distinguish standard and verbatim target paths.
    $probes = Join-Path $work 'shortcut-probes'
    [IO.Directory]::CreateDirectory($probes) | Out-Null
    $sh = New-Object -ComObject WScript.Shell
    foreach ($probe in @(@{name='standard'; target=$payloadExecutable}, @{name='verbatim'; target="\\?\$payloadExecutable"})) {
        $linkPath = Join-Path $probes "$($probe.name).lnk"
        $working = [IO.Path]::GetDirectoryName($probe.target)
        try {
            $test = $sh.CreateShortcut($linkPath)
            $test.TargetPath = $probe.target
            $test.WorkingDirectory = $working
            $test.IconLocation = $probe.target
            $test.Save()
            Write-Output "WScript $($probe.name) target produced a .lnk: $(Test-Path -LiteralPath $linkPath -PathType Leaf)."
        } catch {
            Write-Output "WScript $($probe.name) target refused shortcut: $($_.Exception.Message)"
        }
    }
}
Write-Output 'Desktop launch, user-invoked rollback, Windows Settings uninstall, all-users install, and no-prerequisite startup were not tested.'
