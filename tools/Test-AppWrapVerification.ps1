#requires -Version 7.0
<# .SYNOPSIS Original inert verifier checks. No requested compiler, vendor, installer or box is executed.
.NOTES Run only after the complete source gate. Fake helper stages are labelled inert and never execute Executable. #>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$EvidenceDirectory,[Parameter(Mandatory)][string]$DotnetPath,
      [Parameter(Mandatory)][string]$PowerShellPath,[Parameter(Mandatory)][string]$ToolkitRoot,
      [Parameter(Mandatory)][string]$PackageCache,[switch]$TrustedOwned)
$ErrorActionPreference='Stop'
if(-not $TrustedOwned){throw 'Explicit original inert-test acknowledgement required.'}
$repository=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if(-not [IO.Path]::IsPathFullyQualified($EvidenceDirectory) -or [IO.File]::Exists($EvidenceDirectory) -or [IO.Directory]::Exists($EvidenceDirectory)){throw 'Choose a NEW absolute owned test evidence directory.'}
$EvidenceDirectory=& {param($SelectedDestination,$SelectedRepository,$OwnHelper) . $OwnHelper -LoadFunctionsOnly; Assert-NewArtifactDirectory $SelectedDestination $SelectedRepository} $EvidenceDirectory $repository (Join-Path $PSScriptRoot 'Publish-AppWrap.ps1')
foreach($inputRoot in @($PackageCache,$ToolkitRoot)){$fullInput=[IO.Path]::GetFullPath($inputRoot).TrimEnd('\');if($EvidenceDirectory.Equals($fullInput,[StringComparison]::OrdinalIgnoreCase) -or $EvidenceDirectory.StartsWith($fullInput+'\',[StringComparison]::OrdinalIgnoreCase) -or $fullInput.StartsWith($EvidenceDirectory.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Inert test output must be separate from supplied cache/toolkit inputs.'}}
$null=[IO.Directory]::CreateDirectory($EvidenceDirectory)
Import-Module (Join-Path $PSScriptRoot 'AppWrap.Verification.psm1') -Force
$passed=[Collections.Generic.List[string]]::new();$calls=[Collections.Generic.List[object]]::new()
function Check([string]$Name,[bool]$Value){if(-not $Value){throw ('Inert verification check failed: '+$Name)};$passed.Add($Name);Write-Output ('PASS '+$Name)}
function Write-New([string]$Path,[string]$Text){$stream=[IO.FileStream]::new($Path,[IO.FileMode]::CreateNew);try{$bytes=[Text.Encoding]::UTF8.GetBytes($Text);$stream.Write($bytes);$stream.Flush($true)}finally{$stream.Dispose()}}
function Hash([string]$Path){return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash}
function Plan([string]$Name){
 return @{schemaVersion=1;repository=$repository;evidenceDirectory=(Join-Path $EvidenceDirectory ($Name+'-execution'));packageCache=$PackageCache;tools=@{dotnetPath=$DotnetPath;dotnetSha256=(Hash $DotnetPath);powerShellPath=$PowerShellPath;powerShellSha256=(Hash $PowerShellPath);toolkitRoot=$ToolkitRoot;devBuildSha256=(Hash (Join-Path $ToolkitRoot 'Invoke-DevBuild.ps1'))};stages=@(@{id='syntax';kind='PowerShellSyntax';dependsOn=@();timeoutSeconds=60;parameters=@{scripts=@('tools/Invoke-AppWrapVerification.ps1','tools/AppWrap.Verification.psm1','tools/Publish-AppWrap.ps1')}})}
}
function Invoke-Plan([string]$Name,[string]$Json,[switch]$ExecutePlan,[switch]$OmitSourceAck){
 $planPath=Join-Path $EvidenceDirectory ($Name+'.json');Write-New $planPath $Json
 $stdout=Join-Path $EvidenceDirectory ($Name+'.stdout.log');$stderr=Join-Path $EvidenceDirectory ($Name+'.stderr.log')
 $start=[Diagnostics.ProcessStartInfo]::new($PowerShellPath);$start.UseShellExecute=$false;$start.CreateNoWindow=$true;$start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true;$start.WorkingDirectory=$repository
 foreach($arg in @('-NoProfile','-NonInteractive','-File',(Join-Path $PSScriptRoot 'Invoke-AppWrapVerification.ps1'),'-PlanPath',$planPath,'-PlanSha256',(Hash $planPath))){$start.ArgumentList.Add($arg)}
 if($ExecutePlan){$start.ArgumentList.Add('-Execute');if(-not $OmitSourceAck){$start.ArgumentList.Add('-TrustedOwnedSource')}}
 $process=[Diagnostics.Process]::new();$process.StartInfo=$start
 try{
  if(-not $process.Start()){throw 'Original verifier test child could not start.'}
  $outFile=[IO.FileStream]::new($stdout,[IO.FileMode]::CreateNew);$errFile=[IO.FileStream]::new($stderr,[IO.FileMode]::CreateNew)
  try{$out=$process.StandardOutput.BaseStream.CopyToAsync($outFile);$err=$process.StandardError.BaseStream.CopyToAsync($errFile);$all=[Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(),$out,$err));if(-not $all.Wait([TimeSpan]::FromSeconds(120))){if(-not $process.HasExited){$process.Kill($true)};throw 'Owned inert verification child exceeded120s.'};$null=$all.GetAwaiter().GetResult()}finally{$outFile.Dispose();$errFile.Dispose()}
  $result=@{ExitCode=$process.ExitCode;Stdout=$stdout;Stderr=$stderr;Plan=$planPath};$calls.Add($result);return $result
 }finally{if(-not $process.HasExited){$process.Kill($true);$null=$process.WaitForExit(5000)};$process.Dispose()}
}
try{
 $record=[pscustomobject]@{schemaVersion=1;runnerExitCode=0;processExitCode=0;status='Succeeded';runDirectory='C:\original-inert-only'}
 $voidType=[Threading.Tasks.Task].Assembly.GetType('System.Threading.Tasks.VoidTaskResult',$true);$void=[Activator]::CreateInstance($voidType)
 Check 'one real-shape record plus known void results selected' ((Select-AppWrapVerificationResult @($void,$void,$record)).runnerExitCode -eq 0)
 foreach($bad in @(@($record,$record),@($record,'unknown'),@($void),@($record,$null))){$rejected=$false;try{$null=Select-AppWrapVerificationResult $bad}catch{$rejected=$true};Check 'duplicate unknown missing helper outputs refuse' $rejected}
 $p=Plan 'readonly';$result=Invoke-Plan 'readonly' ($p|ConvertTo-Json -Depth 12)
 $summary=Get-Content -LiteralPath $result.Stdout -Raw|ConvertFrom-Json
 Check 'plan-only validates without workspace or stages' ($result.ExitCode -eq 0 -and $summary.State -eq 'Planned' -and $summary.ChildProcessesStarted -eq 0 -and -not [IO.Directory]::Exists($p.evidenceDirectory))
 $json=$p|ConvertTo-Json -Depth 12
 $duplicate=$json.Replace('"schemaVersion": 1','"schemaVersion": 1, "SCHEMAVERSION": 1')
 Check 'case-insensitive duplicate plan key refuses' ((Invoke-Plan 'duplicate' $duplicate).ExitCode -eq 125)
 $p=Plan 'extra';$p.allowOwnedExecution=$true
 Check 'imported execution acknowledgement refuses' ((Invoke-Plan 'extra' ($p|ConvertTo-Json -Depth 12)).ExitCode -eq 125)
 $p=Plan 'argv';$p.stages[0].parameters.arguments=@('not-allowed')
 Check 'arbitrary command arguments refuse' ((Invoke-Plan 'argv' ($p|ConvertTo-Json -Depth 12)).ExitCode -eq 125)
 $p=Plan 'dependency';$p.stages+=@{id='build';kind='SolutionBuild';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{}}
 Check 'missing restore dependency refuses before workspace' ((Invoke-Plan 'dependency' ($p|ConvertTo-Json -Depth 12)).ExitCode -eq 125 -and -not [IO.Directory]::Exists($p.evidenceDirectory))
 $p=Plan 'later-untested-build';$p.stages[0].parameters.scripts+=@('tools/Test-PackedModules.ps1')
 $p.stages+=@{id='restore';kind='SolutionRestore';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{}}
 $p.stages+=@{id='build1';kind='SolutionBuild';dependsOn=@('restore');timeoutSeconds=10;parameters=@{}}
 $p.stages+=@{id='regression';kind='DefaultRegression';dependsOn=@('build1');timeoutSeconds=10;parameters=@{}}
 $p.stages+=@{id='build2';kind='SolutionBuild';dependsOn=@('restore');timeoutSeconds=10;parameters=@{}}
 $packages=Join-Path $EvidenceDirectory 'never-created-later-build-packages';$consumer=Join-Path $EvidenceDirectory 'never-created-later-build-consumer'
 $p.stages+=@{id='modules';kind='PackedModules';dependsOn=@('regression');timeoutSeconds=10;parameters=@{packageOutputDirectory=$packages;consumerDirectory=$consumer}}
 $laterBuild=Invoke-Plan 'later-untested-build' ($p|ConvertTo-Json -Depth 12)
 Check 'plan-only refuses duplicate build after regression without workspace or output writes' ($laterBuild.ExitCode -eq 125 -and -not [IO.Directory]::Exists($p.evidenceDirectory) -and -not [IO.Directory]::Exists($packages) -and -not [IO.Directory]::Exists($consumer))
 $p=Plan 'path';$p.evidenceDirectory='C:\outside\..\ambiguous'
 Check 'ambiguous output path refuses' ((Invoke-Plan 'path' ($p|ConvertTo-Json -Depth 12)).ExitCode -eq 125)
 $p=Plan 'source-ack';$p.stages+=@{id='restore';kind='SolutionRestore';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{}}
 Check 'missing source acknowledgement refuses before workspace' ((Invoke-Plan 'source-ack' ($p|ConvertTo-Json -Depth 12) -ExecutePlan -OmitSourceAck).ExitCode -eq 125 -and -not [IO.Directory]::Exists($p.evidenceDirectory))
 # Metadata-only inert closure. No file in it is executable; missing owned acknowledgement MUST stop before launch.
 $metadata=Join-Path $EvidenceDirectory 'original-owned-metadata';$null=[IO.Directory]::CreateDirectory($metadata);$testRoot=Join-Path $metadata 'tests';$null=[IO.Directory]::CreateDirectory($testRoot)
 $members=@();foreach($leaf in @('AppWrap.Tests.exe','AppWrap.Tests.dll','AppWrap.Tests.deps.json','AppWrap.Tests.runtimeconfig.json','AppWrap.Build.dll','AppWrap.Core.dll','AppWrap.Generators.dll')){$path=Join-Path $testRoot $leaf;Write-New $path ('Original inert metadata '+$leaf);$members+=@{path=$leaf;bytes=([IO.FileInfo]::new($path)).Length;sha256=(Hash $path)}}
 $testManifest=Join-Path $metadata 'tests-manifest.json';Write-New $testManifest (@{schemaVersion=1;files=$members}|ConvertTo-Json -Depth 6)
 $modulePins=@{};foreach($name in @('AppWrap.Tests','AppWrap.Build','AppWrap.Core','AppWrap.Generators')){$modulePins[$name]=Hash (Join-Path $testRoot ($name+'.dll'))}
 $systemPins=@{};foreach($name in @('reg.exe','cmd.exe')){$path=Join-Path ([Environment]::SystemDirectory) $name;$systemPins[$name]=@{path=$path;sha256=(Hash $path)}}
 $nativeFile=Join-Path $metadata 'SbieDll.dll';Write-New $nativeFile 'Original inert native metadata, never loaded.'
 function Tiny-Tree([string]$Name){$root=Join-Path $metadata $Name;$null=[IO.Directory]::CreateDirectory($root);$file=Join-Path $root 'original.txt';Write-New $file 'Original inert tree.';return @{root=$root;files=@(@{path='original.txt';bytes=([IO.FileInfo]::new($file)).Length;sha256=(Hash $file)})}}
 $producer=@{path=(Join-Path $repository 'AppWrap.Build/Audit/PortabilizationValueRecipe.cs');sha256=(Hash (Join-Path $repository 'AppWrap.Build/Audit/PortabilizationValueRecipe.cs'))}
 $owner=[guid]::NewGuid().ToString('N');$fixtureRun=[guid]::NewGuid().ToString('N');$app='AWAutonomy'+$fixtureRun
 $ownedConfig=@{schemaVersion=1;owner=$owner;preparedRoot=(Join-Path ([IO.Path]::GetTempPath()) ('aw-owned-'+$owner));nativeInstallationDirectory=$metadata;appName=$app;fixtureRunId=$fixtureRun;mainExecutable=('App/Payload/bin/'+$app+'.exe');package=(Tiny-Tree 'package');palBackend=(Tiny-Tree 'pal');assemblyPins=$modulePins;systemTools=$systemPins;nativeTools=@(@{path=$nativeFile;sha256=(Hash $nativeFile)});valueProducerSource=$producer;parentProducerSource=$producer;compositionSource=$producer}
 $ownedConfigPath=Join-Path $metadata 'config.json';Write-New $ownedConfigPath ($ownedConfig|ConvertTo-Json -Depth 10)
 $p=Plan 'owned-ack';$p.stages+=@{id='owned';kind='OwnedRecoveryPrepare';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{testsDirectory=$testRoot;testsManifest=$testManifest;testsManifestSha256=(Hash $testManifest);configPath=$ownedConfigPath;configSha256=(Hash $ownedConfigPath)}}
 Check 'inert owned metadata plan validates without execution authority' ((Invoke-Plan 'owned-plan' ($p|ConvertTo-Json -Depth 14)).ExitCode -eq 0)
 Check 'missing owned acknowledgement refuses before fake apphost or workspace' ((Invoke-Plan 'owned-ack' ($p|ConvertTo-Json -Depth 14) -ExecutePlan).ExitCode -eq 125 -and -not [IO.Directory]::Exists($p.evidenceDirectory) -and -not [IO.Directory]::Exists($ownedConfig.preparedRoot))
 $mini=Join-Path $EvidenceDirectory 'original-syntax-only-checkout';$null=[IO.Directory]::CreateDirectory((Join-Path $mini 'tools'))
 foreach($leaf in @('global.json','Directory.Build.props','AppWrap.sln')){[IO.File]::Copy((Join-Path $repository $leaf),(Join-Path $mini $leaf))}
 foreach($module in @('Core','Build','Generators','Imaging','Gui','Cli','Tests')){$folder=Join-Path $mini ('AppWrap.'+$module);$null=[IO.Directory]::CreateDirectory($folder);[IO.File]::Copy((Join-Path $repository ('AppWrap.'+$module+'/AppWrap.'+$module+'.csproj')),(Join-Path $folder ('AppWrap.'+$module+'.csproj')))}
 foreach($leaf in @('Invoke-AppWrapVerification.ps1','AppWrap.Verification.psm1','Publish-AppWrap.ps1')){[IO.File]::Copy((Join-Path $PSScriptRoot $leaf),(Join-Path $mini ('tools/'+$leaf)))}
 Write-New (Join-Path $mini 'tools/original-unclosed-fixture.ps1') 'function OriginalUnclosed {'
 $p=Plan 'syntax-failure';$p.repository=$mini;$p.stages[0].parameters.scripts+=@('tools/original-unclosed-fixture.ps1');$p.stages+=@{id='restore';kind='SolutionRestore';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{}}
 $syntaxFailure=Invoke-Plan 'syntax-failure' ($p|ConvertTo-Json -Depth 12) -ExecutePlan
 $syntaxReceipt=Get-Content (Join-Path $p.evidenceDirectory 'receipt.json') -Raw|ConvertFrom-Json
 Check 'AST failure blocks tools before long build' ($syntaxFailure.ExitCode -eq 2 -and $syntaxReceipt.Selected[0].State -eq 'Failed' -and $syntaxReceipt.Selected[0].SyntaxErrors.Count -gt 0 -and $syntaxReceipt.Selected[1].State -eq 'Blocked')
 foreach($behavior in @('Failure','Timeout','Cancel','ReceiptConflict')){
  $fakeToolkit=Join-Path $EvidenceDirectory ('inert-toolkit-'+$behavior);$null=[IO.Directory]::CreateDirectory($fakeToolkit)
  # ORIGINAL inert helper: never invokes Executable. Fixed requested args/private logs are evidence only.
  $fake=@'
param([string]$ProjectPath,[string]$Executable,[string[]]$ArgumentList,[string[]]$ArtifactPath,[int]$TimeoutSeconds)
$ErrorActionPreference='Stop'
$root=$PSScriptRoot;$run=Join-Path $root ('runs/'+[guid]::NewGuid().ToString('N'));$null=[IO.Directory]::CreateDirectory($run)
[IO.File]::WriteAllText((Join-Path $root 'invoked.json'),(@{originalInertFixture=$true;requestedExecutable=$Executable;requestedArguments=$ArgumentList;requestedTimeout=$TimeoutSeconds;executableWasStarted=$false}|ConvertTo-Json -Depth 5))
if('@@BEHAVIOR@@' -eq 'Cancel'){throw [OperationCanceledException]::new('Original inert cancellation; no requested executable was started.')}
$code=if('@@BEHAVIOR@@' -eq 'Timeout'){124}elseif('@@BEHAVIOR@@' -eq 'ReceiptConflict'){0}else{7}
$status=if($code -eq 124){'TimedOut'}elseif($code -eq 0){'Succeeded'}else{'CommandFailed'}
[IO.File]::WriteAllText((Join-Path $run 'stdout.log'),'Original inert helper; requested executable NOT started.')
[IO.File]::WriteAllText((Join-Path $run 'stderr.log'),'Original inert evidence only.')
$record=[pscustomobject]@{schemaVersion=1;runnerExitCode=$code;processExitCode=if($code -eq 124){$null}else{$code};status=$status;runDirectory=$run}
[IO.File]::WriteAllText((Join-Path $run 'result.json'),($record|ConvertTo-Json))
if('@@BEHAVIOR@@' -eq 'ReceiptConflict'){$index=[Array]::IndexOf($ArgumentList,'--configfile');$evidence=[IO.Path]::GetDirectoryName($ArgumentList[$index+1]);[IO.File]::Copy((Join-Path $evidence 'receipt.json'),(Join-Path $root 'prior-running-receipt.json'));[IO.File]::WriteAllText((Join-Path $evidence 'receipt.json'),'Original inert external receipt change')}
$record
exit $code
'@
  $fake=$fake.Replace('@@BEHAVIOR@@',$behavior);Write-New (Join-Path $fakeToolkit 'Invoke-DevBuild.ps1') $fake
  $p=Plan ('inert-'+$behavior);$p.tools.toolkitRoot=$fakeToolkit;$p.tools.devBuildSha256=Hash (Join-Path $fakeToolkit 'Invoke-DevBuild.ps1')
  $p.stages+=@{id='restore';kind='SolutionRestore';dependsOn=@('syntax');timeoutSeconds=10;parameters=@{}}
  $p.stages+=@{id='build';kind='SolutionBuild';dependsOn=@('restore');timeoutSeconds=10;parameters=@{}}
  $result=Invoke-Plan ('inert-'+$behavior) ($p|ConvertTo-Json -Depth 12) -ExecutePlan
  $expected=switch($behavior){'Failure'{2};'Timeout'{124};'Cancel'{130};'ReceiptConflict'{3}}
  Check ('inert '+$behavior+' maps explicit terminal code') ($result.ExitCode -eq $expected)
  $invocation=Get-Content (Join-Path $fakeToolkit 'invoked.json') -Raw|ConvertFrom-Json
  Check ('inert '+$behavior+' never executes a compiler') ($invocation.executableWasStarted -eq $false -and $invocation.requestedArguments[0] -eq 'restore')
  if($behavior -ne 'ReceiptConflict'){
   $receipt=Get-Content (Join-Path $p.evidenceDirectory 'receipt.json') -Raw|ConvertFrom-Json
   Check ('inert '+$behavior+' preserves partial receipt and blocks dependent') ($receipt.Selected[2].State -eq 'Blocked' -and $receipt.Selected[1].State -ne 'Passed' -and $receipt.Unselected.Count -gt 0)
  }else{Check 'external receipt conflict retains previous running copy and pending evidence' ([IO.File]::Exists((Join-Path $fakeToolkit 'prior-running-receipt.json')) -and @(Get-ChildItem -LiteralPath $p.evidenceDirectory -Filter '.receipt-*.tmp' -File).Count -gt 0)}
 }
 @{schemaVersion=1;status='OriginalInertVerificationChecksPassed';checks=@($passed);calls=@($calls);actualCompilersExecuted=$false;vendorOrSandboxExecution=$false;limits='Only original planner/receipt fixtures; not a real AppWrap build/default-suite/module qualification.'}|ConvertTo-Json -Depth 10|Set-Content -LiteralPath (Join-Path $EvidenceDirectory 'result.json')
}finally{Write-Output ('Original inert evidence retained: '+$EvidenceDirectory)}
