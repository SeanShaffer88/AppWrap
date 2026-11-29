#requires -Version 7.0
<#
.SYNOPSIS
Create a reviewable source ZIP and per-file manifest in a new local directory.
.DESCRIPTION
Captures current tracked and unignored source, including uncommitted edits,
and the explicitly prepared backend trees. No build, restore or network calls.
Backend inclusion records available files; it does not certify license compliance
or assert that an upstream binary package contains all corresponding source.
.PARAMETER Destination
New absolute local directory outside the repository. Existing paths are refused.
.PARAMETER BackendDirectories
Repository-relative prepared backend directories to include, even when ignored.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string[]]$BackendDirectories = @('third_party/innosetup', 'third_party/portableapps', 'third_party/pal', 'third_party/engines', 'third_party/sources', 'native')
)
$ErrorActionPreference = 'Stop'
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$archiveRequestedDestination = $Destination
# Reuse the distribution's path/ownership and no-follow I/O contract.
. (Join-Path $PSScriptRoot 'Publish-AppWrap.ps1') -LoadFunctionsOnly
Initialize-ArtifactFileIO
$destinationPath = Assert-ArtifactLocalPath $archiveRequestedDestination
if (Test-ArtifactOverlap $destinationPath $repository) { throw 'Source archive destination must be outside the repository.' }
if ([IO.File]::Exists($destinationPath) -or [IO.Directory]::Exists($destinationPath)) { throw 'Source archive destination must be new.' }

function Invoke-SourceGit([string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new('git')
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = $repository
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::new()
    $stdoutBytes = [IO.MemoryStream]::new()
    $stderrBytes = [IO.MemoryStream]::new()
    try {
        $process.StartInfo = $start
        if (-not $process.Start()) { throw 'Could not start source inventory Git command.' }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $buffers = @([byte[]]::new(8192), [byte[]]::new(8192))
        $streams = @($process.StandardOutput.BaseStream, $process.StandardError.BaseStream)
        $captures = @($stdoutBytes, $stderrBytes)
        $limits = @(32MB, 64KB)
        $pending = @($streams[0].ReadAsync($buffers[0],0,8192), $streams[1].ReadAsync($buffers[1],0,8192))
        while ($null -ne $pending[0] -or $null -ne $pending[1]) {
            $remaining = 30000 - [int]$clock.ElapsedMilliseconds
            $active = @($pending | Where-Object { $null -ne $_ })
            if ($remaining -le 0 -or [Threading.Tasks.Task]::WaitAny([Threading.Tasks.Task[]]$active, $remaining) -lt 0) {
                throw 'Source inventory Git output/EOF deadline exceeded; descendant cleanup is not established if the root already exited.'
            }
            for ($index=0; $index -lt 2; $index++) {
                if ($null -eq $pending[$index] -or -not $pending[$index].IsCompleted) { continue }
                $count = $pending[$index].GetAwaiter().GetResult()
                if ($count -eq 0) { $pending[$index] = $null; continue }
                if ($captures[$index].Length + $count -gt $limits[$index]) { throw 'Source inventory Git output exceeded its bounded capture.' }
                $captures[$index].Write($buffers[$index],0,$count)
                $pending[$index] = $streams[$index].ReadAsync($buffers[$index],0,8192)
            }
        }
        $remaining = 30000 - [int]$clock.ElapsedMilliseconds
        if ($remaining -le 0 -or -not $process.WaitForExit($remaining)) { throw 'Source inventory Git exit deadline exceeded.' }
        $encoding = [Text.UTF8Encoding]::new($false, $true)
        $output = $encoding.GetString($stdoutBytes.ToArray())
        $errorText = $encoding.GetString($stderrBytes.ToArray())
        if ($process.ExitCode -ne 0) { throw "Git source inventory failed ($($process.ExitCode)): $errorText" }
        return $output
    } finally {
        try { if (-not $process.HasExited) { $process.Kill($true); $null=$process.WaitForExit(5000) } } catch { }
        $process.Dispose(); $stdoutBytes.Dispose(); $stderrBytes.Dispose()
    }
}

$files = [Collections.Generic.SortedDictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
$totalBytes = [long]0
$directoryEntries = 0
function Add-SourceFile([string]$FullPath) {
    $resolved = Assert-ArtifactLocalPath $FullPath
    $relative = [IO.Path]::GetRelativePath($repository, $resolved).Replace('\','/')
    if ($relative.StartsWith('../') -or $relative -eq '..' -or [IO.Path]::IsPathFullyQualified($relative)) { throw 'Source inventory escaped repository.' }
    if ($relative -match '(^|/)(\.git|\.vs)(/|$)' -or ($relative -notmatch '^third_party/' -and $relative -match '(^|/)(bin|obj)(/|$)') -or $relative -match '^(Data|cache|runs|artifacts|outputs|work)/' -or $relative -match '^third_party/[^/]+/(Data|cache|logs|Temp)/') { return }
    if ($relative -match '^native/.+\.(obj|ilk|exp|log|pdb)$') { return }
    if (-not [IO.File]::Exists($resolved)) { throw "Source inventory file disappeared: $relative" }
    if ($files.ContainsKey($relative)) {
        if ($files[$relative] -cne $resolved) { throw "Case-colliding source paths: $relative" }
        return
    }
    if ($files.Count -ge 100000) { throw 'Source inventory exceeds 100,000 files.' }
    $length = [IO.FileInfo]::new($resolved).Length
    if ($length -gt 4GB -or $script:totalBytes + $length -gt 8GB) { throw 'Source inventory exceeds byte budgets.' }
    $script:totalBytes += $length
    $files.Add($relative, $resolved)
}
function Add-SourceDirectory([string]$Path, [int]$Depth = 0) {
    if ($Depth -gt 40) { throw 'Source inventory exceeds directory depth budget.' }
    $resolved = Assert-ArtifactLocalPath $Path
    $directoryLock = [AppWrapArtifactIO]::Open($resolved, $true)
    try { foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($resolved)) {
        $script:directoryEntries++
        if ($script:directoryEntries -gt 200000) { throw 'Source directory inventory exceeds total entry budget.' }
        $entryPath = Assert-ArtifactLocalPath $entry
        if ([IO.Directory]::Exists($entryPath)) { Add-SourceDirectory $entryPath ($Depth + 1) }
        else { Add-SourceFile $entryPath }
    } } finally { $directoryLock.Dispose() }
}

$head = (Invoke-SourceGit @('rev-parse', '--verify', 'HEAD')).Trim()
$gitFiles = Invoke-SourceGit @('-c', 'core.quotePath=false', 'ls-files', '--cached', '--others', '--exclude-standard', '-z')
foreach ($relative in $gitFiles.Split([char]0, [StringSplitOptions]::RemoveEmptyEntries)) {
    $path = Join-Path $repository $relative
    # A tracked deletion is represented by its absence in this working snapshot.
    if ([IO.File]::Exists($path)) { Add-SourceFile $path }
    elseif ([IO.Directory]::Exists($path)) { throw "Submodule/directory needs an explicit source policy: $relative" }
}
foreach ($relative in $BackendDirectories) {
    if ([IO.Path]::IsPathFullyQualified($relative) -or $relative -match '(^|[\\/])\.\.([\\/]|$)' -or $relative.Contains(':')) { throw 'Backend directory must be repository-relative.' }
    $backend = Assert-ArtifactLocalPath (Join-Path $repository $relative)
    if (-not $backend.StartsWith($repository + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Backend directory escaped repository.' }
    if (-not [IO.Directory]::Exists($backend)) { throw "Required prepared backend directory is missing: $relative" }
    Add-SourceDirectory $backend
}
if ($files.Count -eq 0) { throw 'Source inventory is empty.' }
if (-not $files.ContainsKey('LICENSE')) { throw 'Source archive requires repository LICENSE.' }

# Refuse existing files throughout; failures retain the new owned directory for
# diagnosis rather than deleting an uncertain or partially written destination.
[IO.Directory]::CreateDirectory($destinationPath) | Out-Null
$archivePath = Join-Path $destinationPath 'AppWrap-source.zip'
$manifestPath = Join-Path $destinationPath 'source-manifest.json'
$rows = [Collections.Generic.List[object]]::new()
$capturedBytes = [long]0
$outputStream = [IO.FileStream]::new($archivePath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
try {
    $zip = [IO.Compression.ZipArchive]::new($outputStream, [IO.Compression.ZipArchiveMode]::Create, $true)
    try {
        foreach ($pair in $files.GetEnumerator()) {
            # Hash exactly the bytes copied, holding the source read-only and
            # denying writers for the entire capture of this file.
            $source = [IO.FileStream]::new([AppWrapArtifactIO]::Open($pair.Value, $false), [IO.FileAccess]::Read)
            try {
                $entry = $zip.CreateEntry($pair.Key, [IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime = [DateTimeOffset]::new(2000,1,1,0,0,0,[TimeSpan]::Zero)
                $target = $entry.Open()
                $hash = [Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
                try {
                    $buffer = [byte[]]::new(65536)
                    $copied = [long]0
                    while (($count = $source.Read($buffer, 0, $buffer.Length)) -gt 0) {
                        $copied += $count
                        $capturedBytes += $count
                        if ($copied -gt 4GB -or $capturedBytes -gt 8GB) { throw 'Source capture grew beyond byte budgets.' }
                        $target.Write($buffer, 0, $count)
                        $hash.AppendData($buffer, 0, $count)
                    }
                    $rows.Add([ordered]@{ path=$pair.Key; bytes=$copied; sha256=[Convert]::ToHexString($hash.GetHashAndReset()) })
                } finally { $hash.Dispose(); $target.Dispose() }
            } finally { $source.Dispose() }
        }
    } finally { $zip.Dispose() }
    $outputStream.Flush($true)
} finally { $outputStream.Dispose() }
$manifest = [ordered]@{
    schemaVersion=1
    baselineCommit=$head
    snapshot='working-tree-bytes; uncommitted edits included'
    correspondingSourceStatus='Available source and notices included; upstream completeness is not certified.'
    files=$rows.ToArray()
}
$manifestStream = [IO.FileStream]::new($manifestPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
try {
    $encoded = [Text.UTF8Encoding]::new($false).GetBytes(($manifest | ConvertTo-Json -Depth 8))
    if ($encoded.Length -gt 32MB) { throw 'Source manifest exceeds 32 MiB.' }
    $manifestStream.Write($encoded, 0, $encoded.Length)
    $manifestStream.Flush($true)
} finally { $manifestStream.Dispose() }
$archiveHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash
[pscustomobject]@{ SourceArchive=$archivePath; SourceArchiveSha256=$archiveHash; SourceArchiveManifest=$manifestPath; FileCount=$rows.Count; CapturedBytes=($rows | Measure-Object -Property bytes -Sum).Sum }
