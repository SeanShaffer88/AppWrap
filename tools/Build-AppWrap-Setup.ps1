#requires -Version 7.0
<#
.SYNOPSIS
Assemble reviewed source offline and compile Setup using canonical publisher inputs.
.DESCRIPTION
Requires an explicitly verified NSIS compiler. No version override, parallel list generation,
download, installation, signing or release publication. Partial outputs/evidence are retained.
#>
[CmdletBinding(DefaultParameterSetName='Build')]
param(
 [Parameter(Mandatory,ParameterSetName='Build')][string]$Destination,
 [Parameter(Mandatory,ParameterSetName='Build')][string]$SourceArchive,
 [Parameter(Mandatory,ParameterSetName='Build')][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$SourceArchiveSha256,
 [Parameter(Mandatory,ParameterSetName='Build')][string]$SourceArchiveManifest,
 [Parameter(Mandatory,ParameterSetName='Build')][string]$Compiler,
 [Parameter(Mandatory,ParameterSetName='Build')][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$CompilerSha256,
 [Parameter(ParameterSetName='Build')][string]$InstallerPath,
 [Parameter(ParameterSetName='Build')][string]$EvidenceDirectory,
 [Parameter(ParameterSetName='Build')][string]$PackageCache,
 [Parameter(ParameterSetName='Build')][string]$ToolkitRoot,
 [Parameter(Mandatory,ParameterSetName='Helpers')][switch]$LoadFunctionsOnly
)
$ErrorActionPreference='Stop'
$publisher=Join-Path $PSScriptRoot 'Publish-AppWrap.ps1'
$setupBoundParameters=@{};foreach($entry in $PSBoundParameters.GetEnumerator()){$setupBoundParameters[$entry.Key]=$entry.Value}
. $publisher -LoadFunctionsOnly
# Dot-sourcing imports the canonical functions, but its param block shares our
# scope. Restore the wrapper's captured values before deciding/building anything.
foreach($entry in $setupBoundParameters.GetEnumerator()){Set-Variable -Name $entry.Key -Value $entry.Value -Scope Local}
$LoadFunctionsOnly=[bool]$setupBoundParameters.ContainsKey('LoadFunctionsOnly')
function Get-ReviewedSetupCompileArguments([string]$Inputs,[string]$Payload,[string]$OutputFile){
 $Inputs=Assert-ArtifactLocalPath $Inputs;$Payload=Assert-ArtifactLocalPath $Payload;$OutputFile=Assert-ArtifactNsisCompilePath $OutputFile
 if(-not [IO.File]::Exists($Inputs) -or ([IO.FileInfo]::new($Inputs)).Length -gt 1MB){throw 'Canonical setup input record is missing or oversized.'}
 $record=ConvertFrom-Json -AsHashtable -InputObject ([IO.File]::ReadAllText($Inputs))
 $required=@('VERSION','FILEVERSION','PAYLOAD','GUARD','INSTALL_LIST','UNINSTALL_LIST')
 if($record.schemaVersion -ne 1 -or $record.status -ne 'PreparedNotCompiled' -or $record.payload -ne $Payload -or $record.compileDefines -isnot [Collections.IDictionary] -or $record.compileDefines.Count -ne $required.Count){throw 'Invalid canonical setup input record.'}
 foreach($name in $required){if(-not $record.compileDefines.ContainsKey($name)){throw "Missing canonical compile define: $name"}}
 $manifest=Join-Path $Payload 'manifest.json'
 if((Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash -ne $record.payloadManifestSha256){throw 'Payload manifest identity changed.'}
 $metadata=ConvertFrom-Json -AsHashtable -InputObject ([IO.File]::ReadAllText($manifest))
 if($record.compileDefines.PAYLOAD -ne $Payload -or $record.compileDefines.VERSION -ne $metadata.version -or $record.compileDefines.FILEVERSION -ne $metadata.fileVersion){throw 'Compile payload/version differs from the reviewed manifest.'}
 foreach($item in @(@{define='GUARD';path='guard';hash='guardSha256'},@{define='INSTALL_LIST';path='installList';hash='installListSha256'},@{define='UNINSTALL_LIST';path='uninstallList';hash='uninstallListSha256'})){
  $path=Assert-ArtifactNsisCompilePath ([string]$record[$item.path])
  if($record.compileDefines[$item.define] -ne $path -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $record[$item.hash]){throw "Canonical input changed: $($item.define)"}
 }
 $arguments=@('/NOCONFIG','/V2');foreach($name in $required){$arguments+=('/D'+$name+'='+[string]$record.compileDefines[$name])};$arguments+=('/DOUTFILE='+$OutputFile);return $arguments
}
if($LoadFunctionsOnly){return}
$repository=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$Destination=Assert-NewArtifactDirectory $Destination $repository
$SourceArchive=Assert-ArtifactLocalPath $SourceArchive;$SourceArchiveManifest=Assert-ArtifactLocalPath $SourceArchiveManifest
$Compiler=Assert-ArtifactLocalPath $Compiler
if(-not [IO.File]::Exists($Compiler) -or (Get-FileHash -LiteralPath $Compiler -Algorithm SHA256).Hash -ne $CompilerSha256){throw 'Explicit NSIS compiler identity does not match.'}
if(-not $ToolkitRoot){$ToolkitRoot=Join-Path (Split-Path $repository -Parent) 'DevTools'};$ToolkitRoot=Assert-ArtifactLocalPath $ToolkitRoot
$version=Get-ArtifactVersion $repository
if(-not $InstallerPath){$InstallerPath=Join-Path (Split-Path -Parent $Destination) "AppWrap-v$version-x64-Setup.exe"};$InstallerPath=Assert-ArtifactNsisCompilePath $InstallerPath
if((Test-Path -LiteralPath $InstallerPath) -or (Test-ArtifactOverlap $InstallerPath $Destination) -or -not [IO.Directory]::Exists([IO.Path]::GetDirectoryName($InstallerPath))){throw 'Choose a new Setup file outside the payload, with an existing local parent.'}
if(-not $EvidenceDirectory){$EvidenceDirectory=Join-Path (Split-Path -Parent $Destination) ('AppWrap-setup-evidence-'+[guid]::NewGuid().ToString('N'))};$EvidenceDirectory=Assert-NewArtifactDirectory $EvidenceDirectory $repository
$publish=@{Destination=$Destination;SourceArchive=$SourceArchive;SourceArchiveSha256=$SourceArchiveSha256;SourceArchiveManifest=$SourceArchiveManifest;EvidenceDirectory=$EvidenceDirectory;ToolkitRoot=$ToolkitRoot};if($PackageCache){$publish.PackageCache=$PackageCache}
& $publisher @publish
$canonical=Join-Path $EvidenceDirectory 'setup-compile-inputs/setup-compile-inputs.json';$compile=Join-Path $EvidenceDirectory 'setup-compile';$null=[IO.Directory]::CreateDirectory($compile);$temporarySetup=Join-Path $compile 'AppWrap-Setup.exe'
$script=Join-Path $repository 'tools/AppWrap-Setup.nsi'
$sourceManifest=ConvertFrom-Json -AsHashtable -InputObject ([IO.File]::ReadAllText($SourceArchiveManifest));$scriptEntry=@($sourceManifest.files|Where-Object path -eq 'tools/AppWrap-Setup.nsi')
if($scriptEntry.Count -ne 1 -or (Get-FileHash -LiteralPath $script -Algorithm SHA256).Hash -ne $scriptEntry[0].sha256){throw 'Setup script differs from reviewed source.'}
$pins=[Collections.Generic.List[IDisposable]]::new();$priorNsis=$env:NSISDIR
try{
 foreach($path in @($Compiler,$script,$canonical,(Join-Path $Destination 'manifest.json'))){$pins.Add([AppWrapArtifactIO]::Open($path,$false))}
 $record=ConvertFrom-Json -AsHashtable -InputObject ([IO.File]::ReadAllText($canonical));foreach($path in @($record.guard,$record.installList,$record.uninstallList)){$pins.Add([AppWrapArtifactIO]::Open($path,$false))}
 if((Get-FileHash -LiteralPath $Compiler -Algorithm SHA256).Hash -ne $CompilerSha256){throw 'Compiler identity changed.'}
 $arguments=Get-ReviewedSetupCompileArguments $canonical $Destination $temporarySetup;$arguments+=$script
 $env:NSISDIR=Split-Path -Parent $Compiler
 $null=Invoke-ArtifactCommand $Compiler $arguments $repository $EvidenceDirectory 'compile-setup' $ToolkitRoot
 if(-not [IO.File]::Exists($temporarySetup)){throw 'Compiler returned without a Setup artifact.'}
 $pins.Add([AppWrapArtifactIO]::Open([IO.Path]::GetDirectoryName($InstallerPath),$true));[IO.File]::Move($temporarySetup,$InstallerPath,$false)
 @{status='CompiledNotExecuted';installer=$InstallerPath;sha256=(Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash;bytes=([IO.FileInfo]::new($InstallerPath)).Length;canonicalInputs=$canonical;version=$record.compileDefines.VERSION}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $EvidenceDirectory 'setup-result.json')
 Write-Output "Setup compiled: $InstallerPath`nEvidence retained: $EvidenceDirectory"
}finally{$env:NSISDIR=$priorNsis;foreach($pin in $pins){$pin.Dispose()}}
