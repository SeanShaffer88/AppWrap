$ErrorActionPreference = 'Stop'
function Get-LabHash([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Invoke-LabAppWrap([string]$Image, [string[]]$Arguments, [string]$FixtureLocal, [string]$FixtureRoaming, [int[]]$Exits = @(0)) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = (Resolve-Path -LiteralPath $Image).Path
    $info.WorkingDirectory = [IO.Path]::GetDirectoryName($info.FileName)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $info.Environment['LOCALAPPDATA'] = $FixtureLocal
    $info.Environment['APPDATA'] = $FixtureRoaming
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    foreach ($secret in @('GH_TOKEN','GITHUB_TOKEN','ACTIONS_RUNTIME_TOKEN')) { $info.Environment.Remove($secret) | Out-Null }
    $info.ArgumentList.Add('--cli')
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    $info.ArgumentList.Add('--json')
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "Lab command '$($Arguments[0])' timed out."
        }
        $output = $stdout.GetAwaiter().GetResult()
        $diagnostic = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -notin $Exits) {
            throw "Lab command '$($Arguments[0])' returned $($process.ExitCode), expected $($Exits -join '/'). stdout: $output stderr: $diagnostic"
        }
        if ($process.ExitCode -eq 0) { return ($output | ConvertFrom-Json) }
        if (-not [string]::IsNullOrWhiteSpace($output)) { throw 'Failed command reported successful stdout.' }
        [pscustomobject]@{ exit = $process.ExitCode; error = ($diagnostic | ConvertFrom-Json).error }
    }
    finally { $process.Dispose() }
}

function Read-LabTree([string]$Root) {
    if (-not (Test-Path -LiteralPath $Root -PathType Container)) { return @() }
    $entries = @(Get-ChildItem -LiteralPath $Root -Recurse -Force | Sort-Object FullName)
    foreach ($item in $entries) {
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Unexpected reparse point in the isolated lab: $($item.FullName)"
        }
        $name = $item.FullName.Substring($Root.Length)
        if ($item.PSIsContainer) { "dir $name" } else { "file $name $(Get-LabHash $item.FullName)" }
    }
}

function Read-LabARP([string]$Key) {
    $r = Get-ItemProperty -LiteralPath $Key
    [ordered]@{
        DisplayName = $r.DisplayName
        DisplayVersion = $r.DisplayVersion
        InstallLocation = $r.InstallLocation
        Publisher = $r.Publisher
        EstimatedSize = $r.EstimatedSize
        UninstallString = $r.UninstallString
        QuietUninstallString = $r.QuietUninstallString
    } | ConvertTo-Json -Compress
}
