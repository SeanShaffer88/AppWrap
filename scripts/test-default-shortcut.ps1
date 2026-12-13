param([Parameter(Mandatory = $true)][string]$Executable)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not $env:RUNNER_TEMP) {
    throw 'The shortcut fixture requires a disposable GitHub-hosted Windows runner.'
}
$binary = (Resolve-Path -LiteralPath $Executable).Path
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$fixture = Join-Path $temp ('aw-shortcuts-' + [guid]::NewGuid().ToString('N'))
if ([IO.Path]::GetDirectoryName($fixture) -ne $temp -or (Test-Path -LiteralPath $fixture)) {
    throw 'Unsafe fixture directory.'
}
$local = Join-Path $fixture 'Local'
$roaming = Join-Path $fixture 'Roaming'
$start = Join-Path $roaming 'Microsoft\Windows\Start Menu\Programs'
$key = Join-Path $fixture 'fixture.key'
$source = Join-Path $fixture 'source'
[IO.Directory]::CreateDirectory($local) | Out-Null
[IO.Directory]::CreateDirectory($roaming) | Out-Null
[IO.Directory]::CreateDirectory($source) | Out-Null
$exe = 'AppWrap Example.exe'
Copy-Item -LiteralPath $binary -Destination (Join-Path $source $exe)
$wantedHash = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
$title = "Example's App"
$arguments = '--title "literal $message and ''quotes''"'
$active = Join-Path $start "$title.lnk"
$foreign = Join-Path $start 'Other fixture.lnk'
$hive = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$machine = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall'

function Invoke-Cli([string[]]$Arguments, [int]$Exit = 0) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $binary
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.Environment['LOCALAPPDATA'] = $local
    $info.Environment['APPDATA'] = $roaming
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    $info.ArgumentList.Add('--cli')
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $errorOutput = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "Fixture command '$($Arguments[0])' timed out."
        }
        $stdout = $output.GetAwaiter().GetResult()
        $stderr = $errorOutput.GetAwaiter().GetResult()
        if ($process.ExitCode -ne $Exit) { throw "Fixture command '$($Arguments[0])' returned $($process.ExitCode) rather than $($Exit). $stderr $stdout" }
        if ($Exit -eq 0) { return ($stdout | ConvertFrom-Json) }
        if ($stdout.Trim()) { throw 'A failed shortcut command reported success.' }
        return ($stderr | ConvertFrom-Json).error
    }
    finally { $process.Dispose() }
}

function Package([string]$Id, [string]$Title, [string]$Target) {
    foreach ($registry in @($hive, $machine)) {
        if (Test-Path -LiteralPath (Join-Path $registry $Id)) { throw 'An installed app would be affected.' }
    }
    $manifest = @{
        schema_version = 1
        package = @{ id = $Id; name = 'AppWrap shortcut fixture'; version = '1.0.0'; publisher = 'AppWrap CI'; main_executable = $exe }
        install = @{
            default_scope = 'per_user'; default_dir = '{localappdata}\Programs\{app.id}'; architectures = @('x64'); launch_after_install = $false
            shortcuts = @(@{ name = $Title; location = 'start_menu'; target = $Target; arguments = $arguments; default_enabled = $true })
        }
        components = @(@{ id = 'core'; name = 'Core'; required = $true; default = $true })
        files = @(@{ source = $exe; destination = "{app}/$exe"; component = 'core'; executable = $true })
    }
    $file = Join-Path $fixture "$Id.json"
    $setup = Join-Path $fixture "$Id.exe"
    $manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $file -Encoding utf8NoBOM
    $null = Invoke-Cli @('compile', $file, '--output', $setup, '--root', $source, '--runtime', $binary, '--signing-key', $key)
    return $setup
}

$result = Invoke-Cli @('keygen', $key)
$flags = @('--scope', 'user', '--silent', '--no-launch', '--trusted-key', $result.public_key)
$id = 'appwrap-sc-' + [guid]::NewGuid().ToString('N')
$root = Join-Path $local "Programs\$id"
$installer = Package $id $title "{app}/$exe"

$preview = Invoke-Cli (@('preview', $installer) + $flags)
if (-not $preview.isDryRun -or -not ($preview.plannedActions | Where-Object operation -eq 'create_shortcut') -or
    (Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $start) -or
    (Test-Path -LiteralPath (Join-Path $local "AppWrap\State\$id")) -or
    (Test-Path -LiteralPath (Join-Path $hive $id))) {
    throw 'Preview must plan the selected shortcut without creating files or registration.'
}
Write-Output 'A default Start Menu shortcut can be previewed before the target exists. Nothing was written.'

$install = Invoke-Cli (@('install', $installer) + $flags)
$installed = Join-Path $root $exe
if ($install.isDryRun -or (Get-FileHash -LiteralPath $installed -Algorithm SHA256).Hash -ne $wantedHash -or
    -not (Test-Path -LiteralPath $active -PathType Leaf)) {
    throw 'The real install did not create its app and default shortcut.'
}
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($active)
if ($link.TargetPath -ne $installed -or $link.Arguments -cne $arguments -or $link.WorkingDirectory -ne $root) {
    throw 'The saved shortcut does not point to the exact installed binary with literal arguments.'
}
Write-Output 'A real default Start Menu link points to the hash-verified installed executable, with literal arguments and the correct working directory.'

$other = $shell.CreateShortcut($foreign)
$other.TargetPath = Join-Path $source $exe
$other.Save()
$before = (Get-FileHash -LiteralPath $foreign -Algorithm SHA256).Hash
$otherId = "$id-other"
$otherInstaller = Package $otherId 'Other fixture' "{app}/$exe"
$failed = Invoke-Cli (@('install', $otherInstaller) + $flags) 1
if ($failed.message -notlike '*different target*' -or (Get-FileHash -LiteralPath $foreign -Algorithm SHA256).Hash -ne $before -or
    (Test-Path -LiteralPath (Join-Path $local "Programs\$otherId")) -or (Test-Path -LiteralPath (Join-Path $hive $otherId)) -or
    (Get-ChildItem -LiteralPath $start -Directory -Filter '.appwrap-shortcut-*' -Force)) {
    throw 'A shortcut creation failure affected an unrelated link, staged directory, or registration.'
}
Write-Output 'An unrelated link with the same name blocks installation, keeps its original bytes, and leaves no app, registration, or scratch shortcut directory.'

$missingId = "$id-failed"
$missing = Package $missingId 'Missing target' '{app}/Not in the package.exe'
$missingFailure = Invoke-Cli (@('install', $missing) + $flags) 1
if ($missingFailure.message -notlike '*Not in the package.exe*' -or
    (Test-Path -LiteralPath (Join-Path $start 'Missing target.lnk')) -or
    (Test-Path -LiteralPath (Join-Path $local "Programs\$missingId")) -or (Test-Path -LiteralPath (Join-Path $hive $missingId))) {
    throw 'The real installer must refuse a missing target and not leave a half install.'
}
Write-Output 'A missing target still fails live validation. No partial app, link, or registration remains.'
