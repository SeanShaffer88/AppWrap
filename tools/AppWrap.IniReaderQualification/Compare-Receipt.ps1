<# .SYNOPSIS
Read-only exact comparison of a separately reviewed reader invocation's bounded private result.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$FixtureDirectory)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($FixtureDirectory)
$actualPath = Join-Path $root 'actual.private.txt'
$item = Get-Item -LiteralPath $actualPath
if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint -or $item.Length -gt 16384 -or $item.Length -lt 2) { throw 'Reader output type or size is invalid.' }
$bytes = [IO.File]::ReadAllBytes($actualPath)
if ($bytes[0] -ne 255 -or $bytes[1] -ne 254 -or ($bytes.Length % 2) -ne 0) { throw 'Reader output is not complete UTF16LE BOM.' }
$text = [Text.UnicodeEncoding]::new($false,$false,$true).GetString($bytes,2,$bytes.Length-2)
if (-not $text.EndsWith("`r`n")) { throw 'Reader output is not complete CRLF records.' }
$actual = $text.Substring(0,$text.Length-2).Split("`r`n",[StringSplitOptions]::None)
$expected = @(Get-Content -Raw -LiteralPath (Join-Path $root 'expected.private.json') | ConvertFrom-Json)
if ($actual.Count -ne $expected.Count) { throw "Reader record count mismatch: actual=$($actual.Count), expected=$($expected.Count)." }
for ($index=0; $index -lt $expected.Count; $index++) {
    if (-not [string]::Equals($actual[$index],$expected[$index],[StringComparison]::Ordinal)) { throw "Reader record mismatch at index $index. Exact values remain private." }
}
[ordered]@{status='ExactRecordsMatched'; records=$actual.Count; outputSha256=(Get-FileHash -LiteralPath $actualPath).Hash; outputBytes=$bytes.Length; scope='Scalar and pinned enumerator short fixtures only; not application portability or arbitrary-length qualification.'} | ConvertTo-Json
