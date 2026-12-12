param([Parameter(Mandatory)][string]$ExactCheckout,[Parameter(Mandatory)][string]$Bundle)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:GITHUB_REPOSITORY -ne 'SeanShaffer88/AppWrap' -or $env:GITHUB_REF -ne 'refs/heads/test/settings-lab-cbcd21b' -or
    -not $env:RUNNER_TEMP -or -not [Environment]::Is64BitProcess) { throw 'Dedicated disposable hosted Windows only.' }
. (Join-Path $PSScriptRoot 'Lab-Common.ps1')
$revision = 'cbcd21b81402c03f6187c42d2248379154aa1f5d'
$runID = 49030061533
$artifactID = 16641390510
$zipHash = '8cb900ba34b4a6bdf11285da994fef04215498667854ab2423e02e04a3d9bee1'
if ((git -C $ExactCheckout rev-parse HEAD).Trim() -cne $revision) { throw 'Wrong exact AppWrap checkout.' }
$run = gh api "repos/SeanShaffer88/AppWrap/actions/runs/$runID" | ConvertFrom-Json
$artifact = gh api "repos/SeanShaffer88/AppWrap/actions/artifacts/$artifactID" | ConvertFrom-Json
if ($run.head_sha -cne $revision -or $run.conclusion -cne 'success' -or $run.event -cne 'push' -or
    $artifact.workflow_run.id -ne $runID -or $artifact.workflow_run.head_sha -cne $revision -or
    $artifact.digest -cne "sha256:$zipHash" -or $artifact.expired) { throw 'Runtime artifact provenance does not match.' }
$work = Join-Path $env:RUNNER_TEMP 'appwrap-settings-build'
$local = Join-Path $work 'Local'
$roaming = Join-Path $work 'Roaming'
foreach ($dir in @($local,$roaming,$Bundle)) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
$archive = Join-Path $work 'exact-runtime.zip'
$uri = "https://api.github.com/repos/SeanShaffer88/AppWrap/actions/artifacts/$artifactID/zip"
curl.exe --fail --silent --show-error --location --proto '=https' --proto-redir '=https' -H "Authorization: Bearer $env:GH_TOKEN" -H 'Accept: application/vnd.github+json' -o $archive $uri
if ((Get-LabHash $archive) -cne $zipHash) { throw 'The exact runtime ZIP digest does not match its successful job.' }
$unzip = Join-Path $work 'runtime'
Expand-Archive -LiteralPath $archive -DestinationPath $unzip
$candidates = @(Get-ChildItem -LiteralPath $unzip -Filter 'appwrap.exe' -File -Recurse)
if ($candidates.Count -ne 1) { throw 'The exact artifact does not contain one standalone AppWrap runtime.' }
$binary = Join-Path $Bundle 'AppWrap-Qualification-CLI.exe'
Copy-Item -LiteralPath $candidates[0].FullName -Destination $binary
$id = 'appwrap-settings-lab-cbcd21b'
$keyfile = Join-Path $work 'ephemeral.key'
$signer = (Invoke-LabAppWrap $binary @('keygen',$keyfile) $local $roaming).public_key
if ($signer -notmatch '^[a-f0-9]{64}$') { throw 'Unexpected ephemeral signing key.' }
foreach ($version in @('2.0.0','2.0.1')) {
    $src = Join-Path $work "payload-$version"
    [IO.Directory]::CreateDirectory($src) | Out-Null
    [IO.File]::WriteAllText((Join-Path $src 'proof.txt'), "Signed disposable fixture $version")
    $setupName = if ($version -ceq '2.0.0') {'SettingsLab-2.0.0-Setup.exe'} else {'SettingsLab-2.0.1-Failing-Setup.exe'}
    $package = @{
        schema_version = 1
        package = @{ id=$id; name='AppWrap Settings Lab'; publisher='AppWrap Qualification'; version=$version }
        install = @{ default_scope='per_user'; default_dir='{localappdata}\Programs\{app.id}'; architectures=@('x64'); launch_after_install=$false }
        components = @(@{id='core';name='Core';required=$true;default=$true})
        files = @(@{source='proof.txt';destination='{app}/proof.txt';component='core'})
    }
    if ($version -ceq '2.0.1') {
        [IO.File]::WriteAllText((Join-Path $src 'will-not-launch.exe'),'Inert text; not a Windows executable.')
        $package.package.main_executable = 'will-not-launch.exe'
        $package.install.launch_after_install = $true
        $package.files += @{ source='will-not-launch.exe'; destination='{app}/will-not-launch.exe'; component='core' }
    }
    $spec = Join-Path $work "$version.json"
    $package | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $spec -Encoding utf8NoBOM
    $setup = Join-Path $Bundle $setupName
    $result = Invoke-LabAppWrap $binary @('compile',$spec,'--root',$src,'--output',$setup,'--runtime',$binary,'--signing-key',$keyfile,'--key-id','settings-lab') $local $roaming
    $proof = Invoke-LabAppWrap $binary @('verify',$setup,'--trusted-key',$signer) $local $roaming
    if ($proof.id -cne $id -or $proof.version -cne $version -or -not $proof.trusted -or $result.sha256 -cne (Get-LabHash $setup)) {
        throw 'Generated fixture did not verify.'
    }
}
foreach ($script in @('Lab-Common.ps1','Prepare-SettingsLab.ps1','README.md')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $script) -Destination (Join-Path $Bundle $script)
}
$manifest = [ordered]@{
    revision=$revision; sourceRun=$runID; sourceArtifact=$artifactID; sourceArtifactSha256=$zipHash
    buildRun=$env:GITHUB_RUN_ID; buildCommit=$env:GITHUB_SHA; id=$id; publicKey=$signer
    files=@(Get-ChildItem -LiteralPath $Bundle -File | Sort-Object Name | ForEach-Object {
        [ordered]@{name=$_.Name;bytes=$_.Length;sha256=(Get-LabHash $_.FullName)}
    })
}
$manifestPath = Join-Path $Bundle 'lab-manifest.json'
$manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath -Encoding utf8NoBOM
$manifestHash = Get-LabHash $manifestPath
Write-Output "Settings lab manifest SHA256: $manifestHash"
$manifest.files | ForEach-Object { Write-Output "Settings lab $($_.name) $($_.bytes) $($_.sha256)" }
& (Join-Path $Bundle 'Prepare-SettingsLab.ps1') -Mode Prepare -ExpectedManifestSha256 $manifestHash -HostedQualification
