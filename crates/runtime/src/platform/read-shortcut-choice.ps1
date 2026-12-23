param([Parameter(Mandatory = $true)][string]$HexRequest)
$ErrorActionPreference = 'Stop'
$bytes = New-Object byte[] ($HexRequest.Length / 2)
for ($i = 0; $i -lt $bytes.Length; $i++) {
    $bytes[$i] = [Convert]::ToByte($HexRequest.Substring($i * 2, 2), 16)
}
$request = [Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
# CreateShortcut creates a COM object representing an existing link. No .Save.
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut([string]$request.path)
# Strict owner removal returns raw Shell properties to Rust. Windows may
# normalize working directories and icon paths to 8.3 aliases. Rust resolves
# those to the same local identities; it never deletes from string matching.
if ($request.strict) {
    @{ target = [string]$link.TargetPath; arguments = [string]$link.Arguments; working_dir = [string]$link.WorkingDirectory; icon = [string]$link.IconLocation } | ConvertTo-Json -Compress
    exit 0
}
if (-not $link.TargetPath -or
    -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($link.TargetPath), [IO.Path]::GetFullPath([string]$request.target)) -or
    -not [StringComparer]::Ordinal.Equals($link.Arguments, [string]$request.arguments)) {
    throw 'Existing shortcut does not match its previous package definition.'
}
Write-Output 'verified'
