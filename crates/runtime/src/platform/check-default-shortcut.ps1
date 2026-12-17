param([Parameter(Mandatory = $true)][string]$HexRequest)
$ErrorActionPreference = 'Stop'

$bytes = New-Object byte[] ($HexRequest.Length / 2)
for ($i = 0; $i -lt $bytes.Length; $i++) {
    $bytes[$i] = [Convert]::ToByte($HexRequest.Substring($i * 2, 2), 16)
}
$request = [Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
if (-not (Test-Path -LiteralPath $request.link -PathType Leaf)) { throw 'The expected shortcut is missing.' }
$link = (New-Object -ComObject WScript.Shell).CreateShortcut([string]$request.link)
if (-not $link.TargetPath -or -not $link.WorkingDirectory -or
    -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($link.TargetPath), [IO.Path]::GetFullPath($request.target)) -or
    -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($link.WorkingDirectory), [IO.Path]::GetFullPath($request.working_dir)) -or
    [string]$link.Arguments -cne [string]$request.arguments) {
    throw 'The saved shortcut does not point to the exact target with its expected arguments and working folder.'
}
