#requires -Version 7.0
<# .SYNOPSIS Copy one explicitly trusted inert native fixture and original saved-project descriptors; never executes it. #>
[CmdletBinding()]
param([Parameter(Mandatory)][switch]$TrustedOwned,[Parameter(Mandatory)][string]$NativeFixture,[Parameter(Mandatory)][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$NativeFixtureSha256,[Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
if(-not $TrustedOwned){throw 'Explicit trusted-owned fixture acknowledgement required.'}
$requested=$Destination
. (Join-Path $PSScriptRoot '../Publish-AppWrap.ps1') -LoadFunctionsOnly
$Destination=Assert-NewArtifactDirectory $requested ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')))
Initialize-ArtifactFileIO
$script:ArtifactInventoryEntries=0;$script:ArtifactCopyBytes=0L;$script:ArtifactCopyCount=0
$source=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Assert-ArtifactLocalPath $NativeFixture),$false),[IO.FileAccess]::Read)
try{
 if($source.Length -gt 8MB -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($source)) -ne $NativeFixtureSha256){throw 'Exact trusted native fixture bytes mismatch.'}
 $null=[IO.Directory]::CreateDirectory($Destination)
 foreach($folder in @('native-source','three-targets/source','legacy-standard-only/source','unfinished-setup/source')){
  $bin=Join-Path $Destination ($folder+'/bin');$null=[IO.Directory]::CreateDirectory($bin);$target=Join-Path $bin 'OwnedFixture.exe';$source.Position=0
  $output=[IO.FileStream]::new($target,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);try{$source.CopyTo($output);$output.Flush($true)}finally{$output.Dispose()}
 }
 foreach($name in @('three-targets','legacy-standard-only','unfinished-setup')){Copy-ArtifactFile (Join-Path $PSScriptRoot ('fixtures/'+$name+'.project.json')) (Join-Path $Destination ($name+'/appwrap.project.json'))}
 $files=@(Get-ArtifactFiles $Destination|ForEach-Object{@{path=[IO.Path]::GetRelativePath($Destination,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}})
 $manifest=$Destination+'.manifest.json';if(Test-Path -LiteralPath $manifest){throw 'Fixture manifest destination already exists.'}
 $stream=[IO.FileStream]::new($manifest,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);$writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false));try{$writer.Write((@{schemaVersion=1;files=$files}|ConvertTo-Json -Depth 6));$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}
 [ordered]@{status='PreparedNotExecuted';root=$Destination;manifest=$manifest;manifestSha256=(Get-FileHash -LiteralPath $manifest).Hash;nativeFixtureSha256=$NativeFixtureSha256}|ConvertTo-Json
}finally{$source.Dispose()}
