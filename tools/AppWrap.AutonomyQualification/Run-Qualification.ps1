#requires -Version 7.0
<#
.SYNOPSIS
Run the explicitly trusted original four-family fixtures through the actual CLI coordinator.
.DESCRIPTION
No host installer actions. Candidate closure is copied to a new owned run before execution.
Requires independently reviewed candidate and built-fixture manifest hashes; never discovers a box.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][switch]$TrustedOwned,
 [Parameter(Mandatory)][string]$CandidateDirectory,[Parameter(Mandatory)][string]$CandidateManifest,
 [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$CandidateManifestSha256,
 [Parameter(Mandatory)][string]$PreparedRoot,
 [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$BuildReceiptSha256,
 [Parameter(Mandatory)][string]$RunDirectory,
 [string]$ToolkitRoot=([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../DevTools'))))
$ErrorActionPreference='Stop'
if(-not $TrustedOwned){throw 'Explicit original fixture/candidate execution acknowledgement required.'}
# Dot-sourced helper parameters share this scope; retain the explicitly bound fixture argument.
$fixtureImportToolkitRoot=$ToolkitRoot
. (Join-Path $PSScriptRoot '../Publish-AppWrap.ps1') -LoadFunctionsOnly
$ToolkitRoot=$fixtureImportToolkitRoot
$RunDirectory=Assert-NewArtifactDirectory $RunDirectory ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')))
function Select-FixtureBuildResult([object[]]$Values){
 $records=@();foreach($value in $Values){
  if($null -ne $value -and $value.GetType().FullName -eq 'System.Threading.Tasks.VoidTaskResult'){continue}
  if($value -isnot [Management.Automation.PSCustomObject] -or -not $value.PSObject.Properties['schemaVersion'] -or $value.schemaVersion -ne 1 -or -not $value.PSObject.Properties['runnerExitCode'] -or -not $value.PSObject.Properties['processExitCode'] -or -not $value.PSObject.Properties['status'] -or -not $value.PSObject.Properties['runDirectory']){throw 'Unexpected build helper output; no fixture result accepted.'}
  $records+=,$value
 };if($records.Count -ne 1){throw 'Exactly one schema1 build helper result is required.'};return $records[0]
}
$CandidateDirectory=Assert-ArtifactLocalPath $CandidateDirectory;$PreparedRoot=Assert-ArtifactLocalPath $PreparedRoot
if((Get-FileHash -LiteralPath $CandidateManifest).Hash -ne $CandidateManifestSha256 -or (Get-FileHash -LiteralPath (Join-Path $PreparedRoot 'build-receipt.json')).Hash -ne $BuildReceiptSha256){throw 'Reviewed execution input hashes changed.'}
$candidate=Get-Content -LiteralPath $CandidateManifest -Raw|ConvertFrom-Json
$built=Get-Content -LiteralPath (Join-Path $PreparedRoot 'build-receipt.json') -Raw|ConvertFrom-Json
if($candidate.schemaVersion -ne 1 -or $candidate.files.Count -lt 1 -or $candidate.files.Count -gt 20000 -or $built.status -ne 'BuiltNotExecuted' -or $built.files.Count -gt 100){throw 'Execution closure/receipt is unsupported.'}
$null=[IO.Directory]::CreateDirectory($RunDirectory);$hostCopy=Join-Path $RunDirectory 'candidate';$null=[IO.Directory]::CreateDirectory($hostCopy)
Initialize-ArtifactFileIO
$locks=[Collections.Generic.List[IDisposable]]::new();$results=[Collections.Generic.List[object]]::new();$terminal='Incomplete'
$hostTempRoots=@((Assert-ArtifactLocalPath $env:TEMP),(Assert-ArtifactLocalPath ([IO.Path]::GetTempPath())))|Sort-Object -Unique
function Lock-File([string]$Path,[string]$Sha,[long]$Maximum){
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Assert-ArtifactLocalPath $Path),$false),[IO.FileAccess]::Read)
 try{if($stream.Length -gt $Maximum -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) -ne $Sha){throw 'Execution input identity changed.'};$locks.Add($stream);return ,$stream}catch{$stream.Dispose();throw}
}
function Relative([string]$Path){if(-not $Path -or [IO.Path]::IsPathRooted($Path) -or $Path.Split([char[]]@('/','\')) -contains '..' -or $Path.Contains(':')){throw 'Escaping execution member.'};return $Path}
function Read-BoundedHelperLog([string]$Path){
 # Pin the regular no-follow file before inspecting its length. The same handle supplies every byte.
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Assert-ArtifactLocalPath $Path),$false),[IO.FileAccess]::Read)
 try{
  $maximum=4MB
  if($stream.Length -gt $maximum){throw 'CLI result exceeded4MiB before reading; raw log retained.'}
  $buffer=[byte[]]::new(8192);$captured=[IO.MemoryStream]::new();$total=0L
  try{
   while(($count=$stream.Read($buffer,0,$buffer.Length)) -gt 0){$total+=$count;if($total -gt $maximum){throw 'CLI result grew beyond4MiB; raw log retained.'};$captured.Write($buffer,0,$count)}
   $captured.Position=0;$reader=[IO.StreamReader]::new($captured,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true)
   try{return $reader.ReadToEnd()}finally{$reader.Dispose()}
  }finally{$captured.Dispose()}
 }finally{$stream.Dispose()}
}
function Host-Empty([string]$App){
 $paths=@((Join-Path $env:APPDATA $App),(Join-Path $env:LOCALAPPDATA $App),(Join-Path $env:LOCALAPPDATA "Programs/$App"),(Join-Path $env:USERPROFILE "Documents/$App.txt"))
 foreach($tempRoot in $hostTempRoots){$paths+=Join-Path $tempRoot ($App+'.tmp');$paths+=Join-Path $tempRoot ($App+'.receipt.txt');$paths+=Join-Path $tempRoot ($App+'.child.receipt.txt')}
 foreach($path in $paths){if(Test-Path -LiteralPath $path){throw 'Unique fixture namespace exists on host; retain and review, never delete.'}}
 foreach($key in @("HKCU:/Software/$App","HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/$App","HKCU:/Software/Classes/$App")){if(Test-Path -LiteralPath $key){throw 'Unique fixture registry namespace exists on host; no host cleanup attempted.'}}
 $runKey=Get-Item -LiteralPath 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Run' -ErrorAction SilentlyContinue
 try{if($runKey -and $runKey.GetValueNames() -contains $App){throw 'Unique fixture startup value exists on host; no host cleanup attempted.'}}finally{if($runKey){$runKey.Dispose()}}
}
function Assert-PortableRules([string]$PortableRoot,[string]$App){
 $launcher=@(Get-ChildItem -LiteralPath (Join-Path $PortableRoot 'App/AppInfo/Launcher') -File -Filter '*.ini')
 if($launcher.Count -ne 1){throw 'Need one actual generated launcher configuration.'}
 $text=[IO.File]::ReadAllText($launcher[0].FullName)
 if($text -notmatch [regex]::Escape('HKCU\Software\'+$App) -or $text -match 'CurrentVersion\\(Uninstall|Run)|Software\\Classes|%DOCUMENTS%|%TEMP%|cache\.tmp|fixture-receipt|\.receipt\.txt'){throw 'Positive registry rule missing or excluded noise became a portable rule.'}
 $seeds=@(Get-ChildItem -LiteralPath (Join-Path $PortableRoot 'App/DefaultData') -Recurse -File)
 if($seeds.Count -lt 1 -or $seeds.Count -gt 32){throw 'Expected finite positively approved DefaultData preferences.'}
 foreach($seed in $seeds){if($seed.Length -gt 16384 -or $seed.Extension -ne '.ini' -or [IO.File]::ReadAllText($seed.FullName) -notmatch 'Theme=dark'){throw 'Unexpected or unapproved preference seed.'}}
}
try{
 $null=Lock-File $CandidateManifest $CandidateManifestSha256 16MB
 $null=Lock-File (Join-Path $PreparedRoot 'build-receipt.json') $BuildReceiptSha256 4MB
 $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase);$total=0L
 foreach($file in $candidate.files){$relative=Relative $file.path;if(-not $seen.Add($relative) -or $relative -match '^(Data|\.git)([/\\]|$)'){throw 'Duplicate/state candidate member refused.'};$source=Lock-File (Join-Path $CandidateDirectory $relative) $file.sha256 256MB;$total+=$source.Length;if($total -gt 2GB){throw 'Candidate closure exceeds2GiB.'};$target=Join-Path $hostCopy $relative;$null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target));$source.Position=0;$output=[IO.FileStream]::new($target,[IO.FileMode]::CreateNew);try{$source.CopyTo($output);$output.Flush($true)}finally{$output.Dispose()}}
 $actual=@(Get-ArtifactFiles $CandidateDirectory|ForEach-Object{[IO.Path]::GetRelativePath($CandidateDirectory,$_.FullName).Replace('\','/')})
 if($actual.Count -ne $seen.Count -or @($actual|Where-Object{-not $seen.Contains($_)}).Count){throw 'Candidate manifest must describe the complete fresh closure.'}
 foreach($file in $built.files){$null=Lock-File (Join-Path $PreparedRoot (Relative $file.path)) $file.sha256 64MB}
 $id=Get-Content -LiteralPath (Join-Path $PreparedRoot 'fixture.json') -Raw|ConvertFrom-Json
 if($id.appName -notmatch '^AWAutonomy[a-f0-9]{32}$' -or $id.runId -notmatch '^[a-fA-F0-9]{32}$'){throw 'Fixture identity is invalid.'}
 Host-Empty $id.appName
 $helper=Join-Path $ToolkitRoot 'Invoke-DevBuild.ps1';$cli=Join-Path $hostCopy 'AppWrap.Cli.exe'
 if(-not (Test-Path -LiteralPath $cli)){throw 'Reviewed candidate lacks its actual CLI entrypoint.'}
 # Original negative guard check: this one payload invocation on host MUST refuse before writes.
 $negative=& $helper -ProjectPath $RunDirectory -Executable (Join-Path $PreparedRoot "payload/bin/$($id.appName).exe") -ArgumentList @('--fixture-run',$id.runId) -TimeoutSeconds 10
 $negativeExit=$LASTEXITCODE;$negative=Select-FixtureBuildResult @($negative)
 if($negativeExit -ne 4 -or $negative.runnerExitCode -ne 4 -or $negative.processExitCode -ne 4){throw 'Original native fixture did not refuse unboxed execution with exit4.'};Host-Empty $id.appName
 $results.Add(@{case='unboxed-native-refusal';expectedExit=4;actual=$negative})
 # Original owned fixtures finish state/child work before their window; only this qualification budget is 12s.
 foreach($family in @('inno','nsis','msi','zip')){
  $sourceName=switch($family){'inno'{'fixture-inno.exe'}'nsis'{'fixture-nsis.exe'}'msi'{'fixture.msi'}'zip'{'fixture.zip'}}
  $destination=Join-Path $RunDirectory ($family+'-portable')
  $cliArguments=@('portabilize',(Join-Path $PreparedRoot $sourceName),'--output',$destination,'--recipe',(Join-Path $PreparedRoot 'recipe.json'),'--exercise-timeout','12','--execute-isolated','--json')
  $receipt=& $helper -ProjectPath $hostCopy -Executable $cli -ArgumentList $cliArguments -TimeoutSeconds 1500
  $code=$LASTEXITCODE;$receipt=Select-FixtureBuildResult @($receipt);Host-Empty $id.appName
  $record=@{family=$family;exitCode=$code;helper=$receipt;expectedAppName=$id.appName;hostUniqueNamespaces='ExactRoamingLocalProgramsDocumentsTempAndRegistryNamespacesAbsentBeforeAndAfter';hostTempIdentities=$hostTempRoots};$results.Add($record)
  if($code -ne 0 -or $receipt.runnerExitCode -ne 0 -or $receipt.processExitCode -ne 0 -or $receipt.status -ne 'Succeeded'){throw "Actual $family conversion did not complete; raw helper logs/partial outputs retained."}
  $raw=Read-BoundedHelperLog (Join-Path $receipt.runDirectory 'stdout.log')
  $envelope=$raw|ConvertFrom-Json;$result=$envelope.result.result
  if($result.Stage -ne 11 -or $result.Validation -ne 2 -or $result.Metadata.AppName -ne $id.appName -or -not $result.ProjectPath){throw 'Actual terminal/metadata/fresh-box validation contract is incomplete.'}
  $projectPath=Assert-ArtifactLocalPath $result.ProjectPath
  if(-not $projectPath.StartsWith($destination+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Returned project escaped the owned destination.'}
  $portable=@($result.Artifacts|Where-Object{$_.Kind -eq 'PortableFolder'})
  if($portable.Count -ne 1){throw 'Actual portable folder artifact missing.'}
  $portableRoot=Assert-ArtifactLocalPath $portable[0].Path
  if(-not $portableRoot.StartsWith($destination+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Portable artifact escaped owned destination.'}
  foreach($scope in @('FreshBoxLaunch','SettingsPersistence','SyntheticStateRestoration','Relocation')){if(@($result.Coverage|Where-Object{$_.Scope -eq $scope -and $_.State -eq 2}).Count -ne 1){throw "Missing actual verified declared scenario: $scope"}}
  Assert-PortableRules $portableRoot $id.appName
  $record.projectSha256=(Get-FileHash -LiteralPath $projectPath).Hash;$record.validation=$result.Validation;$record.cleanup=$result.Cleanup
 }
 # The persistent adjacent marker enables the SAME native app's explicit excluded-write scenario.
 # Expected exit4 is accepted ONLY with the exact unmapped-validation evidence, never an arbitrary failure.
 $negativeDestination=Join-Path $RunDirectory 'negative-portable'
 $negativeArguments=@('portabilize',(Join-Path $PreparedRoot 'fixture-negative.zip'),'--output',$negativeDestination,'--recipe',(Join-Path $PreparedRoot 'recipe.json'),'--exercise-timeout','12','--execute-isolated','--json')
 $negativeReceipt=& $helper -ProjectPath $hostCopy -Executable $cli -ArgumentList $negativeArguments -TimeoutSeconds 1500
 $negativeCode=$LASTEXITCODE;$negativeReceipt=Select-FixtureBuildResult @($negativeReceipt);Host-Empty $id.appName
 $negativeEnvelope=(Read-BoundedHelperLog (Join-Path $negativeReceipt.runDirectory 'stdout.log'))|ConvertFrom-Json
 $negativeResult=$negativeEnvelope.result.result
 $negativeRecord=@{case='explicit-excluded-writes';exitCode=$negativeCode;helper=$negativeReceipt;expected='Incomplete with UnmappedRuntimeWrites; never portability PASS';hostUniqueNamespaces='ExactKnownFixtureNamespacesAbsentBeforeAndAfter'};$results.Add($negativeRecord)
 if($negativeCode -ne 4 -or $negativeReceipt.runnerExitCode -ne 4 -or $negativeReceipt.processExitCode -ne 4 -or $negativeResult.Stage -ne 13 -or $negativeResult.Validation -ne 3 -or
  @($negativeResult.Coverage|Where-Object{$_.Scope -eq 'UnmappedRuntimeWrites' -and $_.State -eq 3}).Count -ne 1){throw 'Explicit excluded-write case did not return the precise incomplete unmapped-runtime outcome.'}
 $negativeArtifacts=@($negativeResult.Artifacts|Where-Object{$_.Kind -eq 'PortableFolder'})
 if($negativeArtifacts.Count -ne 1){throw 'Negative scenario never reached actual portable validation.'}
 $negativePortable=Assert-ArtifactLocalPath $negativeArtifacts[0].Path
 if(-not $negativePortable.StartsWith($negativeDestination+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Negative artifact escaped its owned destination.'}
 $markers=@(Get-ChildItem -LiteralPath (Join-Path $negativePortable 'App/Payload') -Recurse -File -Filter 'negative-writes.enabled')
 if($markers.Count -ne 1){throw 'Explicit negative marker was not preserved through generated payload.'}
 Assert-PortableRules $negativePortable $id.appName
 $negativeRecord.validation=$negativeResult.Validation;$negativeRecord.coverage=$negativeResult.Coverage;$negativeRecord.cleanup=$negativeResult.Cleanup
 foreach($nativeCase in @('supported','ignored')){
  $nativeDestination=Join-Path $RunDirectory ('native-'+$nativeCase+'-portable')
  $nativeRecipe=if($nativeCase -eq 'supported'){'native-recipe.json'}else{'native-ignored-recipe.json'}
  $nativeCandidate=if($nativeCase -eq 'supported'){'original-native-'+$id.runId}else{'original-ignored-'+$id.runId}
  $nativeArguments=@('portabilize',(Join-Path $PreparedRoot 'fixture.zip'),'--output',$nativeDestination,'--recipe',(Join-Path $PreparedRoot $nativeRecipe),'--exercise-timeout','12','--execute-isolated','--json')
  $nativeReceipt=& $helper -ProjectPath $hostCopy -Executable $cli -ArgumentList $nativeArguments -TimeoutSeconds 1500
  $nativeCode=$LASTEXITCODE;$nativeReceipt=Select-FixtureBuildResult @($nativeReceipt);Host-Empty $id.appName
  $nativeEnvelope=(Read-BoundedHelperLog (Join-Path $nativeReceipt.runDirectory 'stdout.log'))|ConvertFrom-Json
  $nativeResult=$nativeEnvelope.result.result
  $nativeRecord=@{case=('native-'+$nativeCase);exitCode=$nativeCode;helper=$nativeReceipt;candidate=$nativeCandidate;hostUniqueNamespaces='ExactKnownFixtureNamespacesAbsentBeforeAndAfter'};$results.Add($nativeRecord)
  if($nativeCode -ne 0 -or $nativeReceipt.runnerExitCode -ne 0 -or $nativeReceipt.processExitCode -ne 0 -or $nativeReceipt.status -ne 'Succeeded' -or $nativeResult.Stage -ne 11 -or $nativeResult.Validation -ne 2 -or $nativeResult.Metadata.AppName -ne $id.appName){throw 'Actual native selection/fallback did not complete its declared validation.'}
  foreach($scope in @('FreshBoxLaunch','SettingsPersistence','SyntheticStateRestoration','Relocation')){if(@($nativeResult.Coverage|Where-Object{$_.Scope -eq $scope -and $_.State -eq 2}).Count -ne 1){throw "Missing actual native/fallback verified scenario: $scope"}}
  $nativeArtifacts=@($nativeResult.Artifacts|Where-Object{$_.Kind -eq 'PortableFolder'})
  if($nativeArtifacts.Count -ne 1){throw 'Native case has no actual PortableFolder.'}
  $nativePortable=Assert-ArtifactLocalPath $nativeArtifacts[0].Path
  if(-not $nativePortable.StartsWith($nativeDestination+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Native artifact escaped its owned destination.'}
  if($nativeCase -eq 'supported'){
   if($nativeResult.Strategy -ne 2 -or @($nativeResult.NativeEvidence|Where-Object{$_.CandidateId -eq $nativeCandidate -and $_.State -eq 2}).Count -ne 1 -or
    @($nativeResult.Coverage|Where-Object{$_.Scope -eq 'NativeConfigurationAB' -and $_.State -eq 2}).Count -ne 1){throw 'Documented native option was not actually verified/selected.'}
   $ini=@(Get-ChildItem -LiteralPath (Join-Path $nativePortable 'App/AppInfo/Launcher') -File -Filter '*.ini')
   if($ini.Count -ne 1){throw 'Native launcher configuration missing.'}
   $text=[IO.File]::ReadAllText($ini[0].FullName)
   if($text -notmatch 'APPWRAP_AUTONOMY_CONFIG=' -or -not $text.Contains('%PAL:DataDir%')){throw 'Native selected configuration did not preserve its exact data/environment contract.'}
   $section='';foreach($line in $text.Split("`n")){$trim=$line.Trim();if($trim -match '^\[([^\]]+)\]$'){$section=$Matches[1]}elseif($trim.Contains('=') -and -not $trim.StartsWith(';') -and $section -in @('RegistryKeys','DirectoriesMove')){throw 'Verified native configuration unexpectedly uses fallback redirection rules.'}}
  }else{
   if($nativeResult.Strategy -ne 1 -or @($nativeResult.NativeEvidence|Where-Object{$_.CandidateId -eq $nativeCandidate -and $_.State -eq 3}).Count -ne 1 -or
    @($nativeResult.Decisions|Where-Object{$_.Code -eq 'NativeCandidateFallback'}).Count -ne 1){throw 'Ignored native option did not explicitly fall back to actual declarative PAL.'}
   Assert-PortableRules $nativePortable $id.appName
  }
  $nativeRecord.strategy=$nativeResult.Strategy;$nativeRecord.nativeEvidence=$nativeResult.NativeEvidence;$nativeRecord.validation=$nativeResult.Validation;$nativeRecord.cleanup=$nativeResult.Cleanup
 }
 $terminal='PassedDeclaredOriginalFixtures'
}finally{
 foreach($lock in $locks){$lock.Dispose()}
 @{schemaVersion=1;status=$terminal;candidateManifestSha256=$CandidateManifestSha256;buildReceiptSha256=$BuildReceiptSha256;results=$results;retained=$RunDirectory;limits='Only original declared input families and exercised preference scenarios; no universal portability claim.'}|ConvertTo-Json -Depth 18|Set-Content -LiteralPath (Join-Path $RunDirectory 'qualification-result.json')
}
