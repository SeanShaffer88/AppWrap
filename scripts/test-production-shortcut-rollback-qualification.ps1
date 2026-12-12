param([Parameter(Mandatory = $true)][string]$Executable)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or
    $env:GITHUB_REF -ne 'refs/heads/test/shortcuts-rollback-combined') {
    throw 'Use the dedicated disposable GitHub-hosted Windows combination check only.'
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
$flags = @('--scope', 'user', '--silent', '--no-launch', '--trusted-key', $signer)
$shell = New-Object -ComObject WScript.Shell
$first = Invoke-Cli $v1 (@('install', $v1) + $flags)
if ($first.version -ne '1.13.0' -or $first.isDryRun -or $first.installRoot -ne $root -or
    -not (Test-Path -LiteralPath $shortcutPath -PathType Leaf) -or $shell.CreateShortcut($shortcutPath).TargetPath -ne $installedExe) {
    throw 'First production-shaped default-shortcut install did not complete.'
}
Write-Output "Fresh stock-manifest install wrote the real AppWrap Start Menu link targeting the installed executable ($($first.installedFiles) files)."
[IO.File]::WriteAllText($userFile, '{"qualification":"ordinary user data"}')
$userHash = Hash $userFile
$new = Invoke-Cli $v2 (@('install', $v2) + $flags)
$record = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$progress = Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json
$newEntry = Get-ItemProperty -LiteralPath $arp
$proof = Get-Content -Raw -LiteralPath (Join-Path $state 'Versions\1.13.0.integration\snapshot.json') | ConvertFrom-Json
if ($new.isDryRun -or $new.version -ne '1.13.1' -or $new.previousVersion -ne '1.13.0' -or
    $record.version -ne '1.13.1' -or $progress.stage -ne 'complete' -or $progress.version -ne '1.13.1' -or
    $newEntry.DisplayVersion -ne '1.13.1' -or (Hash $record.uninstaller) -cne (Hash $v2) -or
    (Hash $installedExe) -cne (Hash $binary) -or (Hash $userFile) -cne $userHash -or
    $shell.CreateShortcut($shortcutPath).TargetPath -ne $installedExe -or
    -not $proof.predecessor -or $proof.snapshot.arp.app_id -ne 'appwrap' -or
    $proof.snapshot.arp.version -ne '1.13.0' -or $proof.snapshot.shortcuts.Count -ne 1 -or
    $proof.snapshot.shortcuts[0].definition.name -ne 'AppWrap') {
    throw 'Upgrade, default shortcut, or predecessor evidence did not verify.'
}
Write-Output 'Stock-manifest upgrade succeeded with its default shortcut enabled, retained user bytes, and recorded the prior image, receipt, and named shortcut.'

$observedPaths = @($installedExe, $userFile, $shortcutPath, $record.uninstaller, $receipt, $journal)
$before = $observedPaths | ForEach-Object { Hash $_ }
$refused = Invoke-Cli $v2 @('rollback', 'to', $v2, '1.13.0', '--trusted-key', $signer) 1
$after = $observedPaths | ForEach-Object { Hash $_ }
$afterEntry = Get-ItemProperty -LiteralPath $arp
if ($refused.message -notlike '*previous receipt or Windows integration cannot be verified*did not start rollback*' -or
    (Compare-Object $before $after -SyncWindow 0) -or $afterEntry.DisplayVersion -ne $newEntry.DisplayVersion -or
    $afterEntry.DisplayName -ne $newEntry.DisplayName -or $afterEntry.Publisher -ne $newEntry.Publisher -or
    $afterEntry.InstallLocation -ne $newEntry.InstallLocation -or $afterEntry.EstimatedSize -ne $newEntry.EstimatedSize -or
    $afterEntry.UninstallString -ne $newEntry.UninstallString -or
    (Get-ChildItem -LiteralPath $state -Directory -Filter 'ManualRollback-*')) {
    throw "The expected safe refusal did not preserve the active installation: $($refused.message)"
}
Write-Output "Production shortcut rollback explicitly refused: $($refused.message)"
Write-Output 'Refusal left the app executable, ordinary user file, default shortcut, registered signed image, receipt, journal and Installed Apps unchanged. No rollback staging was created.'
Write-Output 'Test-only builds from the stock production manifest; no application, shortcut target, or uninstaller was launched.'
