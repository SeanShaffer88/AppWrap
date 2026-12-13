[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Destination,
    [string]$Version = '3.9.26',
    [string]$ExpectedSha256 = '819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa',
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$expected = $ExpectedSha256.ToLowerInvariant()
$destinationPath = [System.IO.Path]::GetFullPath($Destination)
$receiptPath = Join-Path $destinationPath 'paf-tool-receipt.json'

function Read-PortableIni([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) {
        return [System.Text.Encoding]::Unicode.GetString($bytes)
    }
    $looksUtf16 = $bytes.Length -gt 1
    for ($index = 1; $index -lt $bytes.Length; $index += 2) {
        if ($bytes[$index] -ne 0) { $looksUtf16 = $false; break }
    }
    if ($looksUtf16) { return [System.Text.Encoding]::Unicode.GetString($bytes) }
    return [System.Text.Encoding]::UTF8.GetString($bytes)
}

function Get-IniValue([string]$Text, [string]$Section, [string]$Key) {
    $current = ''
    foreach ($line in ($Text -split "`r?`n")) {
        if ($line -match '^\s*\[([^\]]+)\]\s*$') { $current = $Matches[1]; continue }
        if ($current -eq $Section -and $line -match "^\s*$([regex]::Escape($Key))=(.*)$") {
            return $Matches[1].Trim()
        }
    }
    return ''
}

function Find-SevenZip {
    $command = Get-Command 7z.exe -ErrorAction SilentlyContinue
    if ($null -ne $command) { return $command.Source }
    foreach ($candidate in @(
        (Join-Path $env:ProgramFiles '7-Zip/7z.exe'),
        (Join-Path ${env:ProgramFiles(x86)} '7-Zip/7z.exe')
    )) {
        if (Test-Path $candidate) { return $candidate }
    }
    throw '7-Zip is required to inspect the official PAF without executing its installer bootstrap.'
}

function Test-ToolReceipt {
    if (-not (Test-Path $receiptPath)) { return $false }
    try {
        $receipt = Get-Content -LiteralPath $receiptPath -Raw | ConvertFrom-Json
        return $receipt.schemaVersion -eq 1 -and
            $receipt.version -eq $Version -and
            $receipt.packageSha256 -eq $expected -and
            (Test-Path (Join-Path $destinationPath 'PortableApps.comInstaller.exe')) -and
            (Test-Path (Join-Path $destinationPath 'App/installer/PortableApps.comInstaller.nsi')) -and
            (Test-Path (Join-Path $destinationPath 'App/nsis/makensis.exe'))
    } catch { return $false }
}

if ((Test-Path $destinationPath) -and -not $Force) {
    if (Test-ToolReceipt) {
        Write-Host "Using verified PortableApps.com Installer $Version at $destinationPath"
        if ($env:GITHUB_OUTPUT) {
            "PAF_TOOL=$destinationPath" | Out-File -FilePath $env:GITHUB_OUTPUT -Append -Encoding utf8
            "PAF_RECEIPT=$receiptPath" | Out-File -FilePath $env:GITHUB_OUTPUT -Append -Encoding utf8
        }
        return
    }
    Remove-Item -LiteralPath $destinationPath -Recurse -Force
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('appwrap-paf-tool-' + [guid]::NewGuid().ToString('N'))
$package = Join-Path $work "PortableApps.comInstaller_$Version.paf.exe"
$extracted = Join-Path $work 'extracted'
New-Item -ItemType Directory -Path $work -Force | Out-Null
$urls = @(
    "https://downloads.portableapps.com/PortableApps.com%20Installer/PortableApps.comInstaller_$Version.paf.exe",
    'https://portableapps.com/redir2/?a=PortableApps.comInstaller&s=s&d=pa&f=PortableApps.comInstaller_3.9.26.paf.exe',
    "https://downloads.sourceforge.net/project/portableapps/PortableApps.com%20Installer/PortableApps.comInstaller_$Version.paf.exe"
)
$downloadErrors = @()
$downloaded = $false
foreach ($url in $urls) {
    try {
        Write-Host "Downloading official PortableApps.com Installer $Version"
        Invoke-WebRequest -Uri $url -OutFile $package -UseBasicParsing -TimeoutSec 180
        $actual = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $expected) {
            throw "SHA-256 mismatch: expected $expected, received $actual"
        }
        $downloaded = $true
        break
    } catch {
        $message = $_.Exception.Message.Replace("`r", ' ').Replace("`n", ' ')
        $downloadErrors += "$url : $message"
        Write-Warning "Official download attempt failed: $message"
        Remove-Item -LiteralPath $package -Force -ErrorAction SilentlyContinue
    }
}
if (-not $downloaded) {
    throw "Unable to download the official PortableApps.com Installer.`n$($downloadErrors -join "`n")"
}

$sevenZip = Find-SevenZip
& $sevenZip x -y "-o$extracted" $package | Out-Host
if ($LASTEXITCODE -ne 0) { throw "7-Zip extraction failed with exit code $LASTEXITCODE." }
$tool = Join-Path $extracted 'PortableApps.comInstaller.exe'
if (-not (Test-Path $tool)) {
    $tool = Get-ChildItem -LiteralPath $extracted -Filter 'PortableApps.comInstaller.exe' -Recurse -File |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $tool) { throw 'The official PAF did not contain PortableApps.comInstaller.exe.' }
$toolRoot = Split-Path $tool -Parent
$appInfo = Read-PortableIni (Join-Path $toolRoot 'App/AppInfo/appinfo.ini')
$displayVersion = Get-IniValue $appInfo 'Version' 'DisplayVersion'
$packageVersion = Get-IniValue $appInfo 'Version' 'PackageVersion'
if ($displayVersion -ne $Version -or $packageVersion -ne "$Version.0") {
    throw "Unexpected official installer version: display=$displayVersion package=$packageVersion"
}
foreach ($required in @(
    'App/installer/PortableApps.comInstaller.nsi',
    'App/installer/PortableApps.comInstaller.bmp',
    'App/installer/PortableApps.comInstaller.ico',
    'App/default_bits/PortableApps.comInstallerHeader.bmp',
    'App/nsis/makensis.exe'
)) {
    if (-not (Test-Path (Join-Path $toolRoot $required))) { throw "Official installer is missing $required." }
}

New-Item -ItemType Directory -Path (Split-Path $destinationPath -Parent) -Force | Out-Null
if (Test-Path $destinationPath) { Remove-Item -LiteralPath $destinationPath -Recurse -Force }
Copy-Item -LiteralPath $toolRoot -Destination $destinationPath -Recurse
$fileCount = @(Get-ChildItem -LiteralPath $destinationPath -Recurse -File).Count
$receipt = [ordered]@{
    schemaVersion = 1
    version = $Version
    packageFilename = [System.IO.Path]::GetFileName($package)
    packageSha256 = $expected
    packageBytes = (Get-Item -LiteralPath $package).Length
    downloadUrl = $url
    extraction = 'inert 7-Zip extraction; installer bootstrap was not executed'
    sevenZip = $sevenZip
    sevenZipVersion = (& $sevenZip | Select-String -Pattern '7-Zip' | Select-Object -First 1).ToString().Trim()
    extractedFileCount = $fileCount
    toolSha256 = (Get-FileHash -LiteralPath (Join-Path $destinationPath 'PortableApps.comInstaller.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
    originalBannerSha256 = (Get-FileHash -LiteralPath (Join-Path $destinationPath 'App/installer/PortableApps.comInstaller.bmp') -Algorithm SHA256).Hash.ToLowerInvariant()
}
$receipt | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $receiptPath -Encoding utf8
Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "Verified PortableApps.com Installer $Version ($fileCount files) at $destinationPath"
if ($env:GITHUB_OUTPUT) {
    "PAF_TOOL=$destinationPath" | Out-File -FilePath $env:GITHUB_OUTPUT -Append -Encoding utf8
    "PAF_RECEIPT=$receiptPath" | Out-File -FilePath $env:GITHUB_OUTPUT -Append -Encoding utf8
}
