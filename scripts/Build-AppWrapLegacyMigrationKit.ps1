[CmdletBinding()]
param([Parameter(Mandatory)][string]$Output)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$repo=Split-Path -Parent $PSScriptRoot
$full=[IO.Path]::GetFullPath($Output)
if ([IO.Path]::GetExtension($full) -ine '.zip') { throw 'Output must name a new ZIP file.' }
if (-not (Test-Path -LiteralPath (Split-Path -Parent $full) -PathType Container)) {
    throw 'Create the staging directory first.'
}
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$inputs=[ordered]@{
    'Move-AppWrapLegacyAside.ps1'=(Join-Path $PSScriptRoot 'Move-AppWrapLegacyAside.ps1')
    'AppWrapLegacyWindows.cs'=(Join-Path $PSScriptRoot 'AppWrapLegacyWindows.cs')
    'README.md'=(Join-Path $repo 'docs\LEGACY-CUSTOM-MIGRATION.md')
}
$stream=[IO.File]::Open($full,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
try {
    $zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create,$true)
    try {
        $sums=foreach($name in $inputs.Keys) {
            $source=$inputs[$name]
            if ($name -eq 'README.md') {
                $md=[IO.File]::ReadAllText($source)
                $md=$md.Replace('../scripts/','')
                $entry=$zip.CreateEntry($name)
                $w=[IO.StreamWriter]::new($entry.Open(),[Text.UTF8Encoding]::new($false))
                try { $w.Write($md) } finally { $w.Dispose() }
                $sha=[Security.Cryptography.SHA256]::Create()
                try { $digest=([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($md)))).Replace('-','').ToLowerInvariant() }
                finally { $sha.Dispose() }
            } else {
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$source,$name)
                $digest=(Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
            }
            "$digest  $name"
        }
        $entry=$zip.CreateEntry('SHA256SUMS.txt')
        $w=[IO.StreamWriter]::new($entry.Open(),[Text.UTF8Encoding]::new($false))
        try { foreach($line in $sums) { $w.WriteLine($line) } } finally { $w.Dispose() }
    } finally { $zip.Dispose() }
} finally { $stream.Dispose() }
[pscustomobject]@{Path=$full;SHA256=(Get-FileHash -LiteralPath $full -Algorithm SHA256).Hash.ToLowerInvariant()}

