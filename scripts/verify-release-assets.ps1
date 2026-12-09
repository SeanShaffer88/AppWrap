<#
.SYNOPSIS
    Verifies that a published AppWrap release contains exactly the two expected
    assets, that their SHA-256 hashes match the values recorded at publish
    time, and (optionally) that they carry a valid Authenticode signature.

.EXAMPLE
    ./scripts/verify-release-assets.ps1 -ReleaseTag v1.8.0 `
      -ExpectedSetupSha256 696a668c5c2ce91fc391560c37d2e837f2284bc774723310d52bd63a47799d7b `
      -ExpectedPortableSha256 19d8243d24fe348a859afa32b4898d283291b90e805b4989ea47a498a03d2a33

.EXAMPLE
    # Fail unless both assets are validly Authenticode-signed with the expected subject.
    ./scripts/verify-release-assets.ps1 -ReleaseTag v1.4.0 `
      -ExpectedSetupSha256 <hash> -ExpectedPortableSha256 <hash> `
      -RequireAuthenticode -ExpectedSubject 'CN=Example Corp, O=Example Corp'
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReleaseTag,
    [Parameter(Mandatory)][string]$ExpectedSetupSha256,
    [Parameter(Mandatory)][string]$ExpectedPortableSha256,
    [switch]$RequireAuthenticode,
    [string]$ExpectedSubject
)

$ErrorActionPreference = 'Stop'
# GitHub Release asset file names retain the tag's leading 'v'
# (e.g. AppWrap-v1.4.0-x64-Setup.exe), so the tag is used verbatim.

$setupName = "AppWrap-$ReleaseTag-x64-Setup.exe"
$portableName = "AppWrap-$ReleaseTag-x64-Portable.paf.exe"
$expected = @{ $setupName = $ExpectedSetupSha256.ToLowerInvariant(); $portableName = $ExpectedPortableSha256.ToLowerInvariant() }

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
    $required = @($setupName, $portableName | Sort-Object)
    if ((Compare-Object $required $names) -or $names.Count -ne 2) {
        throw "Release $ReleaseTag does not contain exactly the expected two assets. Found: $($names -join ', ')"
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
