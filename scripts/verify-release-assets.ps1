<#
.SYNOPSIS
    Verifies that a published AppWrap release contains exactly the expected
    assets (two for v1.9.0 and earlier; three for v1.10.0 and later, which adds
    the Sample demonstration installer), that their SHA-256 hashes match the
    values recorded at publish time, and (optionally) that they carry a valid
    Authenticode signature.

.EXAMPLE
    ./scripts/verify-release-assets.ps1 -ReleaseTag v1.13.0 `
      -ExpectedSetupSha256 <hash> -ExpectedPortableSha256 <hash> `
      -ExpectedSampleSha256 <hash>

.EXAMPLE
    # v1.9.0 and earlier: exactly two assets.
    ./scripts/verify-release-assets.ps1 -ReleaseTag v1.8.0 `
      -ExpectedSetupSha256 696a668c5c2ce91fc391560c37d2e837f2284bc774723310d52bd63a47799d7b `
      -ExpectedPortableSha256 19d8243d24fe348a859afa32b4898d283291b90e805b4989ea47a498a03d2a33

.EXAMPLE
    # Fail unless all assets are validly Authenticode-signed with the expected subject.
    ./scripts/verify-release-assets.ps1 -ReleaseTag v1.4.0 `
      -ExpectedSetupSha256 <hash> -ExpectedPortableSha256 <hash> `
      -RequireAuthenticode -ExpectedSubject 'CN=Example Corp, O=Example Corp'
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReleaseTag,
    [Parameter(Mandatory)][string]$ExpectedSetupSha256,
    [Parameter(Mandatory)][string]$ExpectedPortableSha256,
    # Required when verifying v1.10.0 and later releases (exactly three assets).
    [string]$ExpectedSampleSha256,
    [switch]$RequireAuthenticode,
    [string]$ExpectedSubject
)

$ErrorActionPreference = 'Stop'
# GitHub Release asset file names retain the tag's leading 'v'
# (e.g. AppWrap-v1.4.0-x64-Setup.exe), so the tag is used verbatim.

if ($ReleaseTag -cnotmatch '^v(?<numeric>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})$') {
    throw 'Use a stable AppWrap tag such as v1.14.0.'
}
$extension = if ([version]$Matches.numeric -ge [version]'1.14.0') { 'msi' } else { 'exe' }
$setupName = "AppWrap-$ReleaseTag-x64-Setup.$extension"
$portableName = "AppWrap-$ReleaseTag-x64-Portable.paf.exe"
$sampleName = "AppWrap-$ReleaseTag-x64-Sample-Setup.exe"
$expected = @{ $setupName = $ExpectedSetupSha256.ToLowerInvariant(); $portableName = $ExpectedPortableSha256.ToLowerInvariant() }
if ($ExpectedSampleSha256) {
    $expected[$sampleName] = $ExpectedSampleSha256.ToLowerInvariant()
}
$assetCount = $expected.Count

function Get-AuthenticodeSummary([string]$Path) {
    $signature = Get-AuthenticodeSignature -FilePath $Path
    $subject = if ($signature.SignerCertificate) { $signature.SignerCertificate.Subject } else { $null }
    return [pscustomobject]@{ Status = $signature.Status; Subject = $subject }
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("appwrap-verify-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $release = gh release view $ReleaseTag --json assets | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "gh release view failed (exit $LASTEXITCODE)" }
    $names = @($release.assets | ForEach-Object { $_.name } | Sort-Object)
    $required = @($expected.Keys | Sort-Object)
    if ((Compare-Object $required $names) -or $names.Count -ne $assetCount) {
        throw "Release $ReleaseTag does not contain exactly the expected $assetCount asset(s). Found: $($names -join ', ')"
    }

    gh release download $ReleaseTag -D $work --clobber
    if ($LASTEXITCODE -ne 0) { throw "gh release download failed (exit $LASTEXITCODE)" }

    foreach ($entry in $expected.GetEnumerator()) {
        $file = Join-Path $work $entry.Key
        if (-not (Test-Path -LiteralPath $file)) { throw "Downloaded asset is missing: $($entry.Key)" }
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($hash -ne $entry.Value) {
            throw "SHA-256 mismatch for $($entry.Key)`n  expected: $($entry.Value)`n  actual:   $hash"
        }
        Write-Host "SHA-256 OK  $($entry.Key)"
        $summary = Get-AuthenticodeSummary $file
        Write-Host "Authenticode $($summary.Status)  $($entry.Key)$(if ($summary.Subject) { "  subject: $($summary.Subject)" })"
        if ($RequireAuthenticode) {
            if ($summary.Status -ne 'Valid') { throw "Authenticode signature for $($entry.Key) is not valid: $($summary.Status)" }
            if ($ExpectedSubject -and $summary.Subject -ne $ExpectedSubject) {
                throw "Authenticode subject for $($entry.Key) does not match '$ExpectedSubject' (got '$($summary.Subject)')"
            }
        }
    }
    Write-Host "Release $ReleaseTag verified."
}
finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
