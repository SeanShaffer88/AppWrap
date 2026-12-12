param([Parameter(Mandatory)][string]$ExactCheckout,[Parameter(Mandatory)][string]$Bundle,[Parameter(Mandatory)][string]$Evidence)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or $env:GITHUB_REF -ne 'refs/heads/test/settings-lab-cbcd21b' -or -not $env:RUNNER_TEMP) {
    throw 'Official Setup can be run only in the dedicated hosted qualification.'
}
. (Join-Path $PSScriptRoot 'Lab-Common.ps1')
$work = Join-Path $env:RUNNER_TEMP ('appwrap-v113-legacy-' + [guid]::NewGuid().ToString('N'))
foreach ($dir in @($work,$Evidence)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
$local = Join-Path $work 'Local'
$roaming = Join-Path $work 'Roaming'
$probeLocal = Join-Path $work 'ProbeLocal'
$probeRoaming = Join-Path $work 'ProbeRoaming'
foreach ($dir in @($local,$roaming,$probeLocal,$probeRoaming)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
$binary = Join-Path $Bundle 'AppWrap-Qualification-CLI.exe'
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap'
$machine = @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\appwrap','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\appwrap')
foreach ($path in @($registration,(Join-Path $env:ProgramFiles 'appwrap'),(Join-Path $env:LOCALAPPDATA 'Programs\appwrap'),(Join-Path $env:LOCALAPPDATA 'AppWrap\State\appwrap')) + $machine) {
    if (Test-Path -LiteralPath $path) { throw "An installed AppWrap copy or registration already exists: $path" }
}
$releasedHash = 'c97405e34229e6402504354c7c4330a3a615e272c92281d7181ad4b78cc41102'
$releasedCommit = '57d9cb3641e4b01c5fbd58a5e19c1cdb56ef38c4'
$asset = 'AppWrap-v1.13.0-x64-Setup.exe'
$base = 'repos/SeanShaffer88/AppWrap'
$tag = gh api "$base/git/ref/tags/v1.13.0" | ConvertFrom-Json
$peeled = gh api "$base/git/tags/$($tag.object.sha)" | ConvertFrom-Json
$release = gh api "$base/releases/tags/v1.13.0" | ConvertFrom-Json
$assetMeta = @($release.assets | Where-Object name -CEQ $asset)
if ($peeled.object.sha -cne $releasedCommit -or $release.draft -or $release.prerelease -or
    $assetMeta.Count -ne 1 -or $assetMeta[0].id -ne 858401057 -or $assetMeta[0].digest -cne "sha256:$releasedHash" -or
    -not $release.body.Contains($releasedHash)) { throw 'Official tag, release asset, or notes no longer match the pinned source.' }
$old = Join-Path $work $asset
gh release download v1.13.0 --repo SeanShaffer88/AppWrap --pattern $asset --output $old
if ((Get-LabHash $old) -cne $releasedHash -or (Get-Item -LiteralPath $old).Length -ne 14532395) {
    throw 'Official Setup bytes do not match the published asset.'
}
$oldMetadata = Invoke-LabAppWrap $binary @('inspect',$old) $local $roaming
if ($oldMetadata.id -cne 'appwrap' -or $oldMetadata.version -cne '1.13.0' -or
    $oldMetadata.publisher -cne 'Sean Shaffer' -or $oldMetadata.key_id -cne 'release' -or
    $oldMetadata.public_key -notmatch '^[a-fA-F0-9]{64}$') { throw 'Unexpected official package identity.' }
$oldKey = $oldMetadata.public_key
if (-not (Invoke-LabAppWrap $binary @('verify',$old,'--trusted-key',$oldKey) $local $roaming).trusted) {
    throw 'The official embedded Ed25519 payload did not verify.'
}
$vc = @(foreach ($dll in @('VCRUNTIME140.dll','VCRUNTIME140_1.dll')) {
    $loc = Join-Path "$env:SystemRoot\System32" $dll
    if (Test-Path -LiteralPath $loc) { "$dll $((Get-Item -LiteralPath $loc).VersionInfo.FileVersion)" } else { "$dll missing" }
})
Write-Output "Actual official package SHA256: $releasedHash, peeled tag $releasedCommit, signed $($oldMetadata.files) files. Hosted prerequisites: $($vc -join ', ')."
$flags = @('--scope','user','--silent','--no-launch')
$first = Invoke-LabAppWrap $old (@('install',$old,'--trusted-key',$oldKey) + $flags) $probeLocal $probeRoaming @(0,1)
$firstResult = $null
if ($first.exit -eq 1) {
    # This is still the actual official 1.13.0, not a conclusion from 1.12.0.
    if ($first.error.message -notlike '*AppWrap.exe*' -or (Test-Path -LiteralPath $registration) -or
        (Test-Path -LiteralPath (Join-Path $probeLocal 'Programs\appwrap')) -or
        (Test-Path -LiteralPath (Join-Path $probeRoaming 'Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'))) {
        throw "Official default installation failed at an unexpected boundary: $($first.error.message)"
    }
    $firstResult = $first.error.message
    Write-Output "Official 1.13.0 default shortcut blocked a clean installation: $firstResult"
    $first = Invoke-LabAppWrap $old (@('install',$old,'--trusted-key',$oldKey,'--shortcut','AppWrap=off') + $flags) $local $roaming
    $oldShortcutMode = 'off after separate default refusal'
} else {
    $local = $probeLocal
    $roaming = $probeRoaming
    $oldShortcutMode = 'default'
}
$root = Join-Path $local 'Programs\appwrap'
$state = Join-Path $local 'AppWrap\State\appwrap'
$receipt = Join-Path $state 'install-receipt.json'
$journal = Join-Path $state 'install-journal.json'
$shortcut = Join-Path $roaming 'Microsoft\Windows\Start Menu\Programs\AppWrap.lnk'
$marker = Join-Path $root 'integration.json'
[IO.File]::WriteAllText($marker,'{"fixture":"Preserve the old official user data."}')
$previous = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json
$oldImage = $previous.uninstaller
if ($first.version -cne '1.13.0' -or $first.installRoot -cne $root -or $previous.version -cne '1.13.0' -or
    $oldImage -cne (Join-Path $state 'uninstall.exe') -or (Get-LabHash $oldImage) -cne $releasedHash -or
    (Get-Content -Raw -LiteralPath $journal | ConvertFrom-Json).stage -cne 'complete' -or
    (Get-ItemProperty -LiteralPath $registration).DisplayVersion -cne '1.13.0') {
    throw 'Actual official 1.13.0 did not create the expected fixed-name predecessor. No candidate was run.'
}

$loaderZip = Join-Path $work 'WebView2.zip'
$loaderDir = Join-Path $work 'WebView2'
Invoke-WebRequest -Uri 'https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/1.0.2903.40' -OutFile $loaderZip
Expand-Archive -LiteralPath $loaderZip -DestinationPath $loaderDir
$loader = Join-Path $loaderDir 'build\native\x64\WebView2Loader.dll'
$signature = Get-AuthenticodeSignature -LiteralPath $loader
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation(?:,|$)' -or
    (Get-LabHash $loader) -cne '462b36fd1be6ca9f7563466a89e57c41ef4a4def3e0a84fa885d203aea4a3aaf') {
    throw 'The official Microsoft loader does not match the pinned x64 reference.'
}
$files = [ordered]@{'AppWrap.exe'=$binary;'WebView2Loader.dll'=$loader}
foreach ($name in @('LICENSE','README.md','SOURCE-AVAILABILITY.md','THIRD-PARTY-NOTICES.md')) { $files[$name] = Join-Path $ExactCheckout $name }
foreach ($item in (Get-ChildItem -LiteralPath (Join-Path $ExactCheckout 'docs') -Filter '*.md' -File)) { $files["Docs/$($item.Name)"] = $item.FullName }
foreach ($item in (Get-ChildItem -LiteralPath (Join-Path $ExactCheckout 'ui/examples') -Filter '*.toml' -File)) { $files["Examples/$($item.Name)"] = $item.FullName }
$payload = Join-Path $work 'candidate'
$entries = foreach ($name in ($files.Keys | Sort-Object -CaseSensitive)) {
    if ($name -notmatch '^[A-Za-z0-9._/-]+$') { throw 'Unsafe candidate source name.' }
    $target = Join-Path $payload $name
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target)) | Out-Null
    Copy-Item -LiteralPath $files[$name] -Destination $target
    '[[files]]'
    "source = ""$name"""
    "destination = ""{app}/$name"""
    'component = "core"'
    'executable = ' + ($(if ($name -ceq 'AppWrap.exe') { 'true' } else { 'false' }))
    ''
}
[IO.Directory]::CreateDirectory((Join-Path $payload 'assets')) | Out-Null
Copy-Item -LiteralPath (Join-Path $ExactCheckout 'ui/icons/128x128.png') -Destination (Join-Path $payload 'assets/icon.png')
$spec = Join-Path $work 'candidate.toml'
$template = Get-Content -Raw -LiteralPath (Join-Path $ExactCheckout 'packaging/AppWrap-Installer.toml')
$template.Replace('@VERSION@','1.13.1').Replace('@FILES@',($entries -join [Environment]::NewLine).TrimEnd()) | Set-Content -LiteralPath $spec -Encoding utf8NoBOM
$key = Join-Path $work 'candidate-ephemeral.key'
$newKey = (Invoke-LabAppWrap $binary @('keygen',$key) $local $roaming).public_key
$candidate = Join-Path $work 'Signed-Production-Manifest-Candidate.exe'
$build = Invoke-LabAppWrap $binary @('compile',$spec,'--root',$payload,'--output',$candidate,'--runtime',$binary,'--signing-key',$key,'--key-id','legacy-qualification') $local $roaming
$proof = Invoke-LabAppWrap $binary @('verify',$candidate,'--trusted-key',$newKey) $local $roaming
if ($build.sha256 -cne (Get-LabHash $candidate) -or -not $proof.trusted -or $proof.id -cne 'appwrap' -or $proof.version -ne '1.13.1' -or
    $proof.files -ne $files.Count) { throw 'The exact #93 test candidate does not match its production inputs.' }

$before = [ordered]@{
    tree = @(Read-LabTree $root); state = @(Read-LabTree $state); arp = Read-LabARP $registration
    receipt = Get-LabHash $receipt; journal = Get-LabHash $journal; image = Get-LabHash $oldImage
    shortcut = $(if (Test-Path -LiteralPath $shortcut) { Get-LabHash $shortcut } else { 'absent' })
}
$result = Invoke-LabAppWrap $candidate (@('install',$candidate,'--trusted-key',$newKey,'--trusted-key',$oldKey)+$flags) $local $roaming @(0,1)
$after = [ordered]@{
    tree = @(Read-LabTree $root); state = @(Read-LabTree $state); arp = Read-LabARP $registration
    receipt = Get-LabHash $receipt; journal = Get-LabHash $journal; image = Get-LabHash $oldImage
    shortcut = $(if (Test-Path -LiteralPath $shortcut) { Get-LabHash $shortcut } else { 'absent' })
}
$removedState = @($before.state | Where-Object { $_ -cnotin $after.state })
$newState = @($after.state | Where-Object { $_ -cnotin $before.state })
$unexpected = @($newState | Where-Object { $_ -cnotmatch '^(dir |file )\\Versions(?:\\verified-v2(?:\\[a-f0-9]{64}(?:\\[a-f0-9]{16}(?:\\(?:version\.json|payload\.integration(?:\\snapshot\.json)?))?)?)?)?(?: [a-f0-9]{64})?$' })
$proofRecord = [ordered]@{
    revision='cbcd21b81402c03f6187c42d2248379154aa1f5d'; officialCommit=$releasedCommit; officialSetupSha256=$releasedHash
    officialKey=$oldKey; officialDefaultOutcome=$firstResult; installShortcutMode=$oldShortcutMode; candidateSha256=Get-LabHash $candidate
    candidateRuntimeSha256=Get-LabHash $binary; candidateKey=$newKey; installedFiles=$first.installedFiles; candidateFiles=$files.Count
    candidateResult=$result; before=$before; after=$after; removedState=$removedState; newState=$newState; unexpectedScratch=$unexpected
    hostedPrerequisites=$vc; oldUninstallerExecuted=$false
}
$proofRecord | ConvertTo-Json -Depth 14 | Set-Content -LiteralPath (Join-Path $Evidence 'official-v1.13.0-proof.json') -Encoding utf8NoBOM
if ($result.exit -ne 1 -or $result.error.message -notlike '*cannot prove it can restore the original registered installer*' -or
    (Compare-Object $before.tree $after.tree -SyncWindow 0) -or $before.arp -cne $after.arp -or
    $before.receipt -cne $after.receipt -or $before.journal -cne $after.journal -or
    $before.image -cne $after.image -or $before.shortcut -cne $after.shortcut -or $removedState.Count -ne 0 -or
    $unexpected.Count -ne 0 -or @($machine | Where-Object {Test-Path -LiteralPath $_}).Count -ne 0) {
    throw 'Official legacy outcome differed from a safe fixed-name refusal. Preserve the evidence; no uninstaller was run.'
}
Write-Output "Exact #93 production-manifest candidate refused the official 1.13.0 fixed-name predecessor. Original app files, user marker, receipt, completed journal, old signed image and Installed Apps entry stayed exact. New scratch only: $($newState -join '; ')."
