<#
.SYNOPSIS
Creates INERT inputs for the separately reviewed pinned PAL reader fixture.
.DESCRIPTION
Never compiles or executes. Requires a new destination and an already reviewed,
patched private PAL clone produced by AppWrap. Does not modify that clone.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PrivateBackend,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
$stage = [IO.Path]::GetFullPath($Destination)
if (Test-Path -LiteralPath $stage) { throw 'The fixture destination must be new.' }
$backend = [IO.Path]::GetFullPath($PrivateBackend)
$source = Join-Path $backend 'Other/Source'
$adapter = Join-Path $source 'AppWrap-IniAdapter'
$manifest = Get-Content -Raw -LiteralPath (Join-Path $adapter 'adapter.json') | ConvertFrom-Json
$original = Join-Path $adapter 'ForEachINIPair.original.nsh'
$patched = Join-Path $source 'ForEachINIPair.nsh'
if ($manifest.schemaVersion -ne 1 -or $manifest.patchVersion -cne 'appwrap-pal-ini-utf16-v1' -or
    $manifest.originalSha256 -cne '477C94F595A316EA03ADC4087EACB037F8906BC09F2AC69E6CA7FAF634EF6E0A' -or
    (Get-FileHash -LiteralPath $original).Hash -cne $manifest.originalSha256 -or
    (Get-FileHash -LiteralPath $patched).Hash -cne $manifest.patchedSha256) { throw 'The private adapter provenance does not match.' }
foreach ($path in @($backend, $source, $adapter, $original, $patched, (Join-Path $source 'TrimWhite.nsh'))) {
    $node = Get-Item -LiteralPath $path
    if ($node.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked fixture inputs are unsupported.' }
}
[IO.Directory]::CreateDirectory((Join-Path $stage 'include')) | Out-Null
Copy-Item -LiteralPath $patched -Destination (Join-Path $stage 'include/ForEachINIPair.nsh')
Copy-Item -LiteralPath (Join-Path $source 'TrimWhite.nsh') -Destination (Join-Path $stage 'include/TrimWhite.nsh')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Reader.nsi') -Destination (Join-Path $stage 'Reader.nsi')
Copy-Item -LiteralPath (Join-Path $adapter 'adapter.json') -Destination (Join-Path $stage 'adapter.json')
Copy-Item -LiteralPath (Join-Path $adapter 'ForEachINIPair.patch') -Destination (Join-Path $stage 'ForEachINIPair.patch')
Copy-Item -LiteralPath (Join-Path $source 'License.txt') -Destination (Join-Path $stage 'PAL-License.txt')
Copy-Item -LiteralPath $original -Destination (Join-Path $stage 'ForEachINIPair.original.nsh')
$utf16 = [Text.UnicodeEncoding]::new($false, $true, $true)
function Write-Canonical([string]$Name, [string]$Text) {
    if ($Text.Contains([char]0) -or ($Text -split "`r`n" | Where-Object Length -gt 1000)) { throw 'Fixture text exceeds its short-line contract.' }
    $bytes = [byte[]]($utf16.GetPreamble() + $utf16.GetBytes($Text))
    [IO.File]::WriteAllBytes((Join-Path $stage $Name), $bytes)
}
$unicodeLines = @('[Launch]', 'ProgramExecutable=Payload\é-Ж-界-🙂.exe', '; ignored comment',
    '[Environment]', 'FIRST=" accented é "', 'DASH=-', 'DASH=-', 'LAST=Ж界🙂',
    '[RegistryKeys]', 'FIRST=HKCU\Software\é', 'LAST=HKCU\Software\Ж界🙂',
    '[DirectoriesMove]', 'FIRST=one-é', 'LAST=last-Ж界🙂', '[Last]', 'END="last🙂"')
$legacyLines = @('[Launch]', 'ProgramExecutable=Payload\example.exe', '; ignored comment',
    '[Environment]', 'FIRST=" ascii "', 'DASH=-', 'DASH=-', 'LAST=last',
    '[RegistryKeys]', 'FIRST=HKCU\Software\first', 'LAST=HKCU\Software\last',
    '[DirectoriesMove]', 'FIRST=one', 'LAST=last', '[Last]', 'END="last"')
Write-Canonical 'canonical.ini' (($unicodeLines -join "`r`n") + "`r`n")
[IO.File]::WriteAllBytes((Join-Path $stage 'legacy.ini'), [Text.Encoding]::ASCII.GetBytes(($legacyLines -join "`r`n") + "`r`n"))
Write-Canonical 'metadata.ini' "[Details]`r`nName=é-Ж-界-🙂 Portable`r`nAppID=OriginalFixturePortable`r`n"
Write-Canonical 'installer.ini' "[DownloadFiles]`r`nDownloadURL=https://invalid.example/é-Ж-界-🙂`r`n"
$expected = [Collections.Generic.List[string]]::new()
function Add-Expected([string]$Prefix, [string]$Exe, [string]$First, [string]$Last, [string]$End, [string]$RegFirst, [string]$RegLast, [string]$MoveFirst, [string]$MoveLast) {
    $expected.Add("$Prefix-scalar|ProgramExecutable|$Exe"); $expected.Add("$Prefix-first|ProgramExecutable|$Exe"); $expected.Add("$Prefix-last|END|$End")
    foreach ($label in @('env1', 'registry', 'moves', 'env2')) {
        if ($label -in @('env1', 'env2')) {
            foreach ($pair in @("FIRST|$First", 'DASH|-', 'DASH|-', "LAST|$Last")) { $expected.Add("$Prefix-$label|$pair") }
        } elseif ($label -eq 'registry') { $expected.Add("$Prefix-$label|FIRST|$RegFirst"); $expected.Add("$Prefix-$label|LAST|$RegLast") }
        else { $expected.Add("$Prefix-$label|FIRST|$MoveFirst"); $expected.Add("$Prefix-$label|LAST|$MoveLast") }
    }
}
Add-Expected unicode 'Payload\é-Ж-界-🙂.exe' ' accented é ' 'Ж界🙂' 'last🙂' 'HKCU\Software\é' 'HKCU\Software\Ж界🙂' 'one-é' 'last-Ж界🙂'
Add-Expected legacy 'Payload\example.exe' ' ascii ' last last 'HKCU\Software\first' 'HKCU\Software\last' one last
$expected.Add('metadata|Name|é-Ж-界-🙂 Portable'); $expected.Add('metadata|AppID|OriginalFixturePortable'); $expected.Add('installer|DownloadURL|https://invalid.example/é-Ж-界-🙂')
[IO.File]::WriteAllText((Join-Path $stage 'expected.private.json'), (ConvertTo-Json -InputObject $expected.ToArray()), [Text.UTF8Encoding]::new($false))
$inventory = Get-ChildItem -LiteralPath $stage -File -Recurse | Sort-Object FullName | ForEach-Object {
    [ordered]@{ path=[IO.Path]::GetRelativePath($stage,$_.FullName); sha256=(Get-FileHash -LiteralPath $_.FullName).Hash; bytes=$_.Length }
}
[ordered]@{schemaVersion=1; purpose='Inert preparation only; no compiler or reader execution'; files=@($inventory); expectedRecordCount=$expected.Count; output='actual.private.txt'; limits='Each input line <=1000 UTF16 units; receipt <=16384 bytes. No long-profile claim.'} |
    ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $stage 'inputs.json') -Encoding utf8
