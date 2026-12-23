param([Parameter(Mandatory = $true)][string]$HexRequest)
$ErrorActionPreference = 'Stop'
$bytes = New-Object byte[] ($HexRequest.Length / 2)
for ($i = 0; $i -lt $bytes.Length; $i++) {
    $bytes[$i] = [Convert]::ToByte($HexRequest.Substring($i * 2, 2), 16)
}
$request = [Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
# CreateShortcut creates a COM object representing an existing link. No .Save.
$shell = New-Object -ComObject WScript.Shell
function Test-ShortcutChoice($item) {
    $link = $shell.CreateShortcut([string]$item.path)
    return ($link.TargetPath -and
        [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($link.TargetPath), [IO.Path]::GetFullPath([string]$item.target)) -and
        [StringComparer]::Ordinal.Equals($link.Arguments, [string]$item.arguments))
}
# One read-only COM session for an already planned set of existing links.
# Use the same target/argument rule as the single-link path; never call Save.
if ($null -ne $request.choices) {
    $verified = @()
    foreach ($item in @($request.choices)) { $verified += [bool](Test-ShortcutChoice $item) }
    ConvertTo-Json -InputObject $verified -Compress
    exit 0
}
# Strict owner removal returns raw Shell properties to Rust. Windows may
# normalize working directories and icon paths to 8.3 aliases. Rust resolves
# those to the same local identities; it never deletes from string matching.
if ($request.strict) {
    $link = $shell.CreateShortcut([string]$request.path)
    @{ target = [string]$link.TargetPath; arguments = [string]$link.Arguments; working_dir = [string]$link.WorkingDirectory; icon = [string]$link.IconLocation } | ConvertTo-Json -Compress
    exit 0
}
if (-not (Test-ShortcutChoice $request)) {
    throw 'Existing shortcut does not match its previous package definition.'
}
Write-Output 'verified'
