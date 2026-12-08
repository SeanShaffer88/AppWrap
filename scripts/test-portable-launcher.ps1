param(
    [Parameter(Mandatory = $true)]
    [string]$Launcher,
    [Parameter(Mandatory = $true)]
    [string]$Application,
    [string]$JobFixture
)

$ErrorActionPreference = 'Stop'
$launcherPath = (Resolve-Path $Launcher).Path
$applicationPath = (Resolve-Path $Application).Path
$root = Join-Path ([System.IO.Path]::GetTempPath()) ('AppWrap Portable Test ' + [guid]::NewGuid().ToString('N'))
$app = Join-Path $root 'App'
New-Item -ItemType Directory -Path $app -Force | Out-Null
Copy-Item $launcherPath (Join-Path $root 'AppWrapPortable.exe')
Copy-Item $applicationPath (Join-Path $app 'AppWrap.exe')
$portable = Join-Path $root 'AppWrapPortable.exe'

function Get-NormalizedPath([string]$Path) {
    $full = [System.IO.Path]::GetFullPath($Path)
    if ($full.StartsWith('\\?\UNC\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $full.Substring(8)
    }
    if ($full.StartsWith('\\?\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return $full.Substring(4)
    }
    return $full
}

Add-Type -AssemblyName System.Drawing
$version = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($portable)
if ($version.ProductName -ne 'AppWrap Portable') {
    $resources = Get-ChildItem 'target/release/build/appwrap-portable-launcher-*/out/*' -Recurse -ErrorAction SilentlyContinue |
        Select-Object FullName, Length
    $resourceText = $resources | Out-String
    throw "Portable launcher icon/version resource is missing: $($version.ProductName). Resources: $resourceText"
}
$icon = [System.Drawing.Icon]::ExtractAssociatedIcon($portable)
if ($null -eq $icon) { throw 'Portable launcher has no embedded icon.' }
$icon.Dispose()

function Invoke-PortableCli([string]$Arguments) {
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $portable
    $info.Arguments = $Arguments
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    $process = [System.Diagnostics.Process]::Start($info)
    $stdout = $process.StandardOutput.ReadToEnd()
    $stderr = $process.StandardError.ReadToEnd()
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "Portable launcher failed: $stderr" }
    return $stdout.Trim()
}

try {
    # Simulate an interrupted prior session and abandoned temporary state.
    $sessions = Join-Path $root 'Data/portable-sessions'
    New-Item -ItemType Directory -Path $sessions -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $sessions 'stale.session') -Value "pid=4294967295`ncreated=1`nstarted=2"
    foreach ($relative in @('Data/Temp', 'Data/WebView2', 'Data/AppData/Local/Temp')) {
        $directory = Join-Path $root $relative
        New-Item -ItemType Directory -Path $directory -Force | Out-Null
        Set-Content -LiteralPath (Join-Path $directory 'stale.tmp') -Value 'discard'
    }

    $output = Invoke-PortableCli '--cli log path --json'
    $logPath = ($output | ConvertFrom-Json).path
    $normalizedLogPath = Get-NormalizedPath $logPath
    $expectedRoot = Get-NormalizedPath (Join-Path $root 'Data/AppData/Local/AppWrap/Logs')
    if (-not $normalizedLogPath.StartsWith($expectedRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Portable log escaped Data: $logPath"
    }
    if (-not (Test-Path -LiteralPath $normalizedLogPath)) { throw "Portable run.log was not created: $logPath" }

    foreach ($relative in @('Data/Temp', 'Data/WebView2', 'Data/AppData/Local/Temp')) {
        if (Test-Path (Join-Path $root $relative)) { throw "Portable cleanup left $relative behind." }
    }
    if (Get-ChildItem $sessions -Filter '*.session' -File) { throw 'Portable cleanup left a session marker behind.' }
    if (-not (Test-Path -LiteralPath $normalizedLogPath)) { throw 'Portable cleanup removed persistent diagnostics.' }

    # Exercise the MCP stdio transport through the portable launcher as well.
    & (Join-Path $PSScriptRoot 'test-cli-mcp.ps1') -Executable $portable -RuntimeTemplate $applicationPath
    if (Get-ChildItem $sessions -Filter '*.session' -File) { throw 'Portable MCP left a session marker behind.' }
    if (Test-Path (Join-Path $root 'Data/Temp')) { throw 'Portable MCP left temporary state behind.' }

    # A parent that exits while a descendant remains must not leak that child.
    $jobRoot = Join-Path $root 'JobFixture'
    $jobApp = Join-Path $jobRoot 'App'
    New-Item -ItemType Directory -Path $jobApp -Force | Out-Null
    Copy-Item $launcherPath (Join-Path $jobRoot 'AppWrapPortable.exe')
    $childPidFile = Join-Path $root 'job-child.pid'
    if ($JobFixture) {
        Copy-Item (Resolve-Path $JobFixture).Path (Join-Path $jobApp 'AppWrap.exe')
        $jobArguments = "--parent `"$childPidFile`""
    }
    else {
        $fixturePowerShell = Join-Path $env:WINDIR 'System32/WindowsPowerShell/v1.0/powershell.exe'
        Copy-Item $fixturePowerShell (Join-Path $jobApp 'AppWrap.exe')
        Copy-Item "$fixturePowerShell.config" (Join-Path $jobApp 'AppWrap.exe.config')
        $childScript = @"
`$start = [System.Diagnostics.ProcessStartInfo]::new()
`$start.FileName = (Get-Process -Id `$PID).Path
`$start.Arguments = '-NoProfile -Command "Start-Sleep -Seconds 60"'
`$start.UseShellExecute = `$false
`$child = [System.Diagnostics.Process]::Start(`$start)
Set-Content -LiteralPath '$($childPidFile.Replace("'", "''"))' -Value `$child.Id
Set-Content -LiteralPath (Join-Path `$env:TEMP 'child.tmp') -Value 'temporary'
"@
        $encodedChild = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($childScript))
        $jobArguments = "-NoProfile -EncodedCommand $encodedChild"
    }
    $jobInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $jobInfo.FileName = Join-Path $jobRoot 'AppWrapPortable.exe'
    $jobInfo.Arguments = $jobArguments
    $jobInfo.UseShellExecute = $false
    $jobInfo.CreateNoWindow = $true
    $jobInfo.RedirectStandardOutput = $true
    $jobInfo.RedirectStandardError = $true
    $jobProcess = [System.Diagnostics.Process]::Start($jobInfo)
    $jobOutput = $jobProcess.StandardOutput.ReadToEnd()
    $jobError = $jobProcess.StandardError.ReadToEnd()
    if (-not $jobProcess.WaitForExit(20000)) {
        $jobProcess.Kill($true)
        throw 'Portable launcher did not stop after its parent application exited.'
    }
    if ($jobProcess.ExitCode -ne 0) {
        throw "Portable job fixture failed: $($jobProcess.ExitCode). Output: $jobOutput Error: $jobError"
    }
    if (-not (Test-Path $childPidFile)) { throw 'Portable job fixture did not create its descendant.' }
    $childId = [int](Get-Content -LiteralPath $childPidFile -Raw)
    $descendantRunning = $true
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        $descendantRunning = $null -ne (Get-Process -Id $childId -ErrorAction SilentlyContinue)
        if (-not $descendantRunning) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($descendantRunning) {
        Stop-Process -Id $childId -Force -ErrorAction SilentlyContinue
        throw 'Portable cleanup job leaked a descendant process.'
    }
    if (Test-Path (Join-Path $jobRoot 'Data/Temp')) { throw 'Portable job cleanup left temporary state behind.' }
    if (Get-ChildItem (Join-Path $jobRoot 'Data/portable-sessions') -Filter '*.session' -File) { throw 'Portable job cleanup left a session marker behind.' }
    Write-Host 'Portable launcher icon, argument forwarding, state redirection, stale recovery, descendant cleanup, and MCP stdio passed.'
}
finally {
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
