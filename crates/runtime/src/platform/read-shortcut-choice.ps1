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
if (-not $link.TargetPath -or
    -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($link.TargetPath), [IO.Path]::GetFullPath([string]$request.target)) -or
    -not [StringComparer]::Ordinal.Equals($link.Arguments, [string]$request.arguments)) {
    throw 'Existing shortcut does not match its previous package definition.'
}
Write-Output 'verified'
