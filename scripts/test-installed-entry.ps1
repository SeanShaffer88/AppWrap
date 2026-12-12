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

function Invoke-FixtureCli([string]$BinaryPath, [string[]]$Arguments) {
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

    $result = Invoke-FixtureCli $binary @('install', $setup, '--scope', 'user', '--silent', '--no-launch', '--trusted-key', $keyResult.public_key)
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
    $removed = Invoke-FixtureCli $expectedUninstaller @('uninstall', '--app-id', $id, '--scope', 'user', '--silent')
    if ($removed.app_id -ne $id -or $removed.is_dry_run -or (Test-Path -LiteralPath $install) -or (Test-Path -LiteralPath $uninstallKey)) {
        throw 'Uninstall did not remove the package and its Installed Apps entry.'
    }
    if ([IO.File]::ReadAllText($unrelated) -ne 'Keep this separate file.') { throw 'Uninstall changed a file outside the fixture install directory.' }
    Write-Output 'Hosted Windows fresh install and registered uninstaller passed (per-user, signed inert fixture).'
}
finally {
    $env:LOCALAPPDATA = $previousLocal
    $env:APPWRAP_HEADLESS = $previousHeadless
    # The hosted runner discards its temporary directory and HKCU after the job.
    # Do not remove a directory on a failure, since its state is evidence.
}
