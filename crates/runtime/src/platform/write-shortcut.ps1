param([Parameter(Mandatory = $true)][string]$HexRequest)
$ErrorActionPreference = 'Stop'

$bytes = New-Object byte[] ($HexRequest.Length / 2)
for ($i = 0; $i -lt $bytes.Length; $i++) {
    $bytes[$i] = [Convert]::ToByte($HexRequest.Substring($i * 2, 2), 16)
}
$request = [Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
$shell = New-Object -ComObject WScript.Shell
$target = [IO.Path]::GetFullPath($request.target)

if ($request.existing) {
    $existing = $shell.CreateShortcut([string]$request.existing)
    if (-not $existing.TargetPath -or
        -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($existing.TargetPath), $target)) {
        throw 'A shortcut with this name already points to a different target. The existing shortcut was not replaced.'
    }
}

$shortcut = $shell.CreateShortcut([string]$request.pending)
$shortcut.TargetPath = $target
$shortcut.Arguments = [string]$request.arguments
$shortcut.WorkingDirectory = [string]$request.working_dir
$shortcut.IconLocation = [string]$request.icon
$shortcut.Save()
if (-not (Test-Path -LiteralPath $request.pending -PathType Leaf)) {
    throw 'Windows did not create the planned shortcut.'
}
$written = $shell.CreateShortcut([string]$request.pending)
if (-not $written.TargetPath -or
    -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($written.TargetPath), $target)) {
    throw 'Windows did not save the shortcut with the planned target.'
}
