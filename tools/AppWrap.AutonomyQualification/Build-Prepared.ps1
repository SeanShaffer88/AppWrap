#requires -Version 7.0
<#
.SYNOPSIS
Compile reviewed original fixture inputs. Never installs or launches a payload.
.DESCRIPTION
Explicit Execute, exact source-manifest hash and an independently reviewed tool-manifest hash required.
Tool manifest schema1: tools [{role,path,sha256}], roles vcvars/cl/rc/iscc/makensis/makecab/pwsh, plus buildHelperSha256.
No dependency discovery, download, signing or automatic tool installation.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PreparedRoot,
 [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$SourceManifestSha256,
 [Parameter(Mandatory)][string]$ToolManifest,
 [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ToolManifestSha256,
 [string]$ToolkitRoot=([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../DevTools'))),[switch]$Execute)
$ErrorActionPreference='Stop'
if(-not $Execute){'Not executed. Requires complete implementation/source gate and explicit Execute.';return}
# Dot-sourced helper parameters share this scope; retain the explicitly bound fixture argument.
$fixtureImportToolkitRoot=$ToolkitRoot
. (Join-Path $PSScriptRoot '../Publish-AppWrap.ps1') -LoadFunctionsOnly
$ToolkitRoot=$fixtureImportToolkitRoot
# Prepared copies may live outside the repository: use the explicitly supplied trusted toolkit.
if(-not (Test-Path -LiteralPath (Join-Path $ToolkitRoot 'Invoke-DevBuild.ps1'))){throw 'Explicit toolkit build helper is missing.'}
$PreparedRoot=Assert-ArtifactLocalPath $PreparedRoot
$sourceManifest=Join-Path $PreparedRoot 'source-manifest.json'
if((Get-FileHash -LiteralPath $sourceManifest).Hash -ne $SourceManifestSha256 -or (Get-FileHash -LiteralPath $ToolManifest).Hash -ne $ToolManifestSha256){throw 'Reviewed source/tool manifest mismatch.'}
Initialize-ArtifactFileIO
$locks=[Collections.Generic.List[IDisposable]]::new()
function Lock-Exact([string]$Path,[string]$Hash,[long]$Maximum){
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Assert-ArtifactLocalPath $Path),$false),[IO.FileAccess]::Read)
 try{if($stream.Length -gt $Maximum -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) -ne $Hash){throw 'Exact reviewed input changed.'};$locks.Add($stream)}catch{$stream.Dispose();throw}
}
try{
 Lock-Exact $sourceManifest $SourceManifestSha256 128KB
 Lock-Exact $ToolManifest $ToolManifestSha256 128KB
 $source=Get-Content -LiteralPath $sourceManifest -Raw|ConvertFrom-Json
 $required=@('Probe.cpp','New-Msi.ps1','FixtureIdentity.h','Fixture.rc','resource.txt','negative-writes.enabled','fixture.iss','fixture.nsi','recipe.json','native-guide.md','native-recipe.json','native-ignored-recipe.json','fixture.json')
 if($source.schemaVersion -ne 1 -or $source.files.Count -ne $required.Count -or @($source.files.path|Sort-Object -Unique).Count -ne $required.Count -or @($source.files.path|Where-Object{$_ -cnotin $required}).Count){throw 'Need the complete exact original fixture source closure.'}
 $actual=@(Get-ArtifactFiles $PreparedRoot|ForEach-Object{[IO.Path]::GetRelativePath($PreparedRoot,$_.FullName)})
 if($actual.Count -ne ($required.Count+1) -or @($actual|Where-Object{$_ -cnotin ($required+@('source-manifest.json'))}).Count){throw 'Unexpected or missing prepared source member.'}
 foreach($file in $source.files){if($file.path -match '[/\\:]' -or $file.path -in '.','..'){throw 'Fixture source members must be flat.'};Lock-Exact (Join-Path $PreparedRoot $file.path) $file.sha256 1MB}
 $toolSpec=Get-Content -LiteralPath $ToolManifest -Raw|ConvertFrom-Json
 if($toolSpec.schemaVersion -ne 1 -or $toolSpec.tools.Count -ne 7){throw 'Need exact seven-tool identity manifest.'}
 $tools=@{};foreach($tool in $toolSpec.tools){if($tools.ContainsKey($tool.role) -or $tool.role -notin @('vcvars','cl','rc','iscc','makensis','makecab','pwsh')){throw 'Unknown/duplicate tool role.'};Lock-Exact $tool.path $tool.sha256 64MB;if($tool.path.IndexOfAny([char[]]'%!"') -ge 0){throw 'Tool command expansion characters refused.'};$tools[$tool.role]=$tool.path}
 $id=Get-Content -LiteralPath (Join-Path $PreparedRoot 'fixture.json') -Raw|ConvertFrom-Json
 if($id.appName -notmatch '^AWAutonomy[a-f0-9]{32}$' -or $id.runId -notmatch '^[a-fA-F0-9]{32}$'){throw 'Invalid original identity.'}
 if($PreparedRoot.IndexOfAny([char[]]'%!"') -ge 0 -or $PreparedRoot.Length -gt 130){throw 'Use a short explicit local fixture root without shell expansion characters.'}
 $output=Join-Path $PreparedRoot 'payload/bin';if(Test-Path -LiteralPath (Join-Path $PreparedRoot 'payload')){throw 'Prepared output already exists; use a fresh capture.'};$null=[IO.Directory]::CreateDirectory($output)
 $helper=Assert-ArtifactLocalPath (Join-Path $ToolkitRoot 'Invoke-DevBuild.ps1')
 if($toolSpec.buildHelperSha256 -notmatch '^[A-Fa-f0-9]{64}$'){throw 'Reviewed tool manifest must pin the build helper too.'}
 Lock-Exact $helper $toolSpec.buildHelperSha256 1MB
 $windows=Assert-ArtifactLocalPath ([Environment]::GetFolderPath('Windows'))
 $system=Assert-ArtifactLocalPath ([Environment]::GetFolderPath('System'))
 $cmd=Join-Path $system 'cmd.exe'
 $vsRoot=Assert-ArtifactLocalPath 'C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools'
 $vcRoot=Assert-ArtifactLocalPath (Join-Path $vsRoot 'VC/Tools/MSVC/14.44.35207')
 $sdkRoot=Assert-ArtifactLocalPath 'C:/Program Files (x86)/Windows Kits/10'
 if($tools.cl -ne (Join-Path $vcRoot 'bin/Hostx64/x64/cl.exe') -or $tools.rc -ne (Join-Path $sdkRoot 'bin/10.0.26100.0/x64/rc.exe') -or $tools.vcvars -ne (Join-Path $vsRoot 'VC/Auxiliary/Build/vcvars64.bat')){throw 'Selected compiler roots changed; review this explicit recipe before changing versions.'}
 $toolTemp=Join-Path $PreparedRoot 'tool-temp';$toolProfile=Join-Path $PreparedRoot 'tool-profile'
 foreach($directory in @($toolTemp,$toolProfile,(Join-Path $toolProfile 'AppData/Roaming'),(Join-Path $toolProfile 'AppData/Local'))){$null=[IO.Directory]::CreateDirectory($directory)}
 $systemPath=(@($system,$windows,(Join-Path $system 'Wbem'),(Join-Path $system 'WindowsPowerShell/v1.0')) -join ';')
 $cleanEnvironment=@{
  SystemRoot=$windows;windir=$windows;SystemDrive=([IO.Path]::GetPathRoot($windows).TrimEnd('\'));ComSpec=$cmd;
  ProgramFiles=([Environment]::GetFolderPath('ProgramFiles'));'ProgramFiles(x86)'=([Environment]::GetFolderPath('ProgramFilesX86'));ProgramW6432=([Environment]::GetFolderPath('ProgramFiles'));ProgramData=([Environment]::GetFolderPath('CommonApplicationData'));
  PATH=$systemPath;TEMP=$toolTemp;TMP=$toolTemp;USERPROFILE=$toolProfile;APPDATA=(Join-Path $toolProfile 'AppData/Roaming');LOCALAPPDATA=(Join-Path $toolProfile 'AppData/Local');USERNAME='AppWrapFixture';
  PROCESSOR_ARCHITECTURE='AMD64';NUMBER_OF_PROCESSORS=([Environment]::ProcessorCount.ToString());VSCMD_SKIP_SENDTELEMETRY='1';VSCMD_SKIP_LOCAL_SCRIPTS='1';POWERSHELL_TELEMETRY_OPTOUT='1';DOTNET_CLI_TELEMETRY_OPTOUT='1';DOTNET_SKIP_FIRST_TIME_EXPERIENCE='1'
 }
 $trustedEnvironment=@{
  INCLUDE=(@((Join-Path $vcRoot 'include'),(Join-Path $sdkRoot 'Include/10.0.26100.0/ucrt'),(Join-Path $sdkRoot 'Include/10.0.26100.0/shared'),(Join-Path $sdkRoot 'Include/10.0.26100.0/um'),(Join-Path $sdkRoot 'Include/10.0.26100.0/winrt'),(Join-Path $sdkRoot 'Include/10.0.26100.0/cppwinrt')) -join ';');
  LIB=(@((Join-Path $vcRoot 'lib/x64'),(Join-Path $sdkRoot 'Lib/10.0.26100.0/ucrt/x64'),(Join-Path $sdkRoot 'Lib/10.0.26100.0/um/x64')) -join ';');
  LIBPATH=(Join-Path $vcRoot 'lib/x64');PATH=(@((Join-Path $vcRoot 'bin/Hostx64/x64'),(Join-Path $sdkRoot 'bin/10.0.26100.0/x64'),$systemPath) -join ';')
 }
 foreach($value in $trustedEnvironment.Values){foreach($directory in $value.Split(';')){$null=Assert-ArtifactLocalPath $directory}}
 $receipts=[Collections.Generic.List[object]]::new()
 function Build-Step([string]$Exe,[string[]]$Arguments,[string[]]$Artifacts){
  $step=Join-Path $PreparedRoot ('build-step-'+$receipts.Count);$null=[IO.Directory]::CreateDirectory($step)
  $spec=Join-Path $step 'invocation.json';$resultPath=Join-Path $step 'result.json';$proof=Join-Path $step 'clean-environment.json';$worker=Join-Path $step 'invoke-clean.ps1'
  @{helper=$helper;project=$PreparedRoot;executable=$Exe;arguments=$Arguments;artifacts=$Artifacts;result=$resultPath;proof=$proof}|ConvertTo-Json -Depth 5|Set-Content -LiteralPath $spec
  $workerText=@'
param([string]$Spec)
$ErrorActionPreference='Stop'
$request=Get-Content -LiteralPath $Spec -Raw|ConvertFrom-Json
$forbidden=@('CL','_CL_','LINK','_LINK_','RC','INCLUDE','LIB','LIBPATH','APPWRAP_FIXTURE_FORBIDDEN_SENTINEL')
foreach($name in $forbidden){if([Environment]::GetEnvironmentVariable($name,'Process')){throw 'Forbidden inherited compiler/vendor environment survived isolation.'}}
@{status='ForbiddenEnvironmentAbsentBeforeTool';sentinelAbsent=$true;forbiddenNames=$forbidden;environmentKeys=@([Environment]::GetEnvironmentVariables('Process').Keys|Sort-Object)}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath $request.proof
function Select-FixtureBuildResult([object[]]$Values){
 $records=@();foreach($value in $Values){
  if($null -ne $value -and $value.GetType().FullName -eq 'System.Threading.Tasks.VoidTaskResult'){continue}
  if($value -isnot [Management.Automation.PSCustomObject] -or -not $value.PSObject.Properties['schemaVersion'] -or $value.schemaVersion -ne 1 -or -not $value.PSObject.Properties['runnerExitCode'] -or -not $value.PSObject.Properties['processExitCode'] -or -not $value.PSObject.Properties['status'] -or -not $value.PSObject.Properties['runDirectory']){throw 'Unexpected build helper output; no fixture result accepted.'}
  $records+=,$value
 };if($records.Count -ne 1){throw 'Exactly one schema1 build helper result is required.'};return $records[0]
}
$emitted=@(& $request.helper -ProjectPath $request.project -Executable $request.executable -ArgumentList ([string[]]$request.arguments) -ArtifactPath ([string[]]$request.artifacts) -TimeoutSeconds 180)
$code=$LASTEXITCODE
$record=Select-FixtureBuildResult $emitted
$record|ConvertTo-Json -Depth 10|Set-Content -LiteralPath $request.result
exit $code
'@
  [IO.File]::WriteAllText($worker,$workerText,[Text.UTF8Encoding]::new($false))
  foreach($inputFile in @($spec,$worker)){$sha=(Get-FileHash -LiteralPath $inputFile).Hash;Lock-Exact $inputFile $sha 128KB}
  $start=[Diagnostics.ProcessStartInfo]::new($tools.pwsh);$start.UseShellExecute=$false;$start.CreateNoWindow=$true;$start.WorkingDirectory=$PreparedRoot;$start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true
  # Original poison sentinel must be removed; the child refuses BEFORE tools if it survives.
  $start.Environment['APPWRAP_FIXTURE_FORBIDDEN_SENTINEL']='must-not-reach-child'
  $start.Environment.Clear()
  foreach($key in $cleanEnvironment.Keys){$start.Environment[$key]=[string]$cleanEnvironment[$key]}
  foreach($argument in @('-NoProfile','-NonInteractive','-File',$worker,'-Spec',$spec)){$start.ArgumentList.Add($argument)}
  $process=[Diagnostics.Process]::new();$process.StartInfo=$start
  $stdout=[IO.FileStream]::new((Join-Path $step 'clean-host.stdout.log'),[IO.FileMode]::CreateNew);$stderr=[IO.FileStream]::new((Join-Path $step 'clean-host.stderr.log'),[IO.FileMode]::CreateNew)
  try{
   if(-not $process.Start()){throw 'Clean fixture helper host could not start.'}
   $outTask=$process.StandardOutput.BaseStream.CopyToAsync($stdout);$errorTask=$process.StandardError.BaseStream.CopyToAsync($stderr)
   $all=[Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(),$outTask,$errorTask))
   if(-not $all.Wait([TimeSpan]::FromSeconds(240))){if(-not $process.HasExited){$process.Kill($true)};throw 'Owned clean fixture helper exceeded its bounded deadline; raw logs retained.'}
   $all.GetAwaiter().GetResult();$actual=$process.ExitCode
  }catch{try{if(-not $process.HasExited){$process.Kill($true)}}catch{};throw}
  finally{try{$process.StandardOutput.Dispose();$process.StandardError.Dispose()}catch{};$process.Dispose();$stdout.Dispose();$stderr.Dispose()}
  $record=if([IO.File]::Exists($resultPath)){Get-Content -LiteralPath $resultPath -Raw|ConvertFrom-Json}else{$null}
  $receipts.Add(@{exitCode=$actual;result=$record;host=$tools.pwsh;hostSha256=($toolSpec.tools|Where-Object role -eq 'pwsh').sha256;helperSha256=$toolSpec.buildHelperSha256;workerSha256=(Get-FileHash -LiteralPath $worker).Hash;invocationSha256=(Get-FileHash -LiteralPath $spec).Hash;environmentProof=$proof;cleanEnvironmentKeys=@($cleanEnvironment.Keys|Sort-Object)})
  if($actual -ne 0 -or -not $record -or $record.runnerExitCode -ne 0 -or $record.processExitCode -ne 0 -or $record.status -ne 'Succeeded' -or -not [IO.File]::Exists($proof)){throw "Actual clean fixture build failed $actual; raw helper logs retained."}
 }
 $batch=Join-Path $PreparedRoot 'compile-native.cmd'
 if(Test-Path -LiteralPath $batch){throw 'Native command output already exists.'}
 $lines=@('@echo off','set "CL="','set "_CL_="','set "LINK="','set "_LINK_="','set "RC="','set "INCLUDE="','set "LIB="','set "LIBPATH="',('call "'+$tools.vcvars+'" 10.0.26100.0 -vcvars_ver=14.44.35207 >nul'),'if errorlevel 1 exit /b %errorlevel%',
  'if not "%VCToolsVersion:\=%"=="14.44.35207" exit /b 125','if not "%WindowsSDKVersion:\=%"=="10.0.26100.0" exit /b 125','set "CL="','set "_CL_="','set "LINK="','set "_LINK_="','set "RC="')
 foreach($key in @('INCLUDE','LIB','LIBPATH','PATH')){$lines+=('set "'+$key+'='+$trustedEnvironment[$key]+'"');$lines+=('if not "%'+$key+'%"=="'+$trustedEnvironment[$key]+'" exit /b 125')}
 $lines+=@(('"'+$tools.rc+'" /nologo /fo Fixture.res Fixture.rc'),'if errorlevel 1 exit /b %errorlevel%',('"'+$tools.cl+'" /nologo /std:c++20 /W4 /WX /O2 /MT /EHsc /GS /DUNICODE /D_UNICODE Probe.cpp Fixture.res /FoProbe.obj /Fe"payload\bin\'+$id.appName+'.exe" user32.lib shell32.lib advapi32.lib /link /SUBSYSTEM:WINDOWS /DYNAMICBASE /NXCOMPAT'),'exit /b %errorlevel%')
 [IO.File]::WriteAllLines($batch,$lines,[Text.UTF8Encoding]::new($false))
 Build-Step $cmd @('/d','/c',$batch) @("payload/bin/$($id.appName).exe")
 Copy-ArtifactFile (Join-Path $PreparedRoot 'resource.txt') (Join-Path $output 'resource.txt')
 Build-Step $tools.iscc @('/Qp','fixture.iss') @('fixture-inno.exe')
 Build-Step $tools.makensis @('/NOCONFIG','/V2','fixture.nsi') @('fixture-nsis.exe')
 Add-Type -AssemblyName System.IO.Compression
 [IO.Compression.ZipFile]::CreateFromDirectory((Join-Path $PreparedRoot 'payload'),(Join-Path $PreparedRoot 'fixture.zip'))
 # Separate immutable negative input: never mutate the four positive fixture payloads.
 $negative=Join-Path $PreparedRoot 'negative-payload/bin';$null=[IO.Directory]::CreateDirectory($negative)
 Copy-ArtifactFile (Join-Path $output ($id.appName+'.exe')) (Join-Path $negative ($id.appName+'.exe'))
 Copy-ArtifactFile (Join-Path $output 'resource.txt') (Join-Path $negative 'resource.txt')
 Copy-ArtifactFile (Join-Path $PreparedRoot 'negative-writes.enabled') (Join-Path $negative 'negative-writes.enabled')
 [IO.Compression.ZipFile]::CreateFromDirectory((Join-Path $PreparedRoot 'negative-payload'),(Join-Path $PreparedRoot 'fixture-negative.zip'))
 $ddf=@('.OPTION EXPLICIT','.Set CabinetNameTemplate=fixture.cab','.Set DiskDirectoryTemplate=.','.Set CompressionType=MSZIP','.Set Cabinet=on','.Set Compress=on',('"payload\bin\'+$id.appName+'.exe" Probe'),'"payload\bin\resource.txt" Resource')
 [IO.File]::WriteAllLines((Join-Path $PreparedRoot 'fixture.ddf'),$ddf,[Text.UTF8Encoding]::new($false))
 Build-Step $tools.makecab @('/F','fixture.ddf') @('fixture.cab')
 Build-Step $tools.pwsh @('-NoProfile','-NonInteractive','-File',(Join-Path $PreparedRoot 'New-Msi.ps1'),'-PreparedRoot',$PreparedRoot) @('fixture.msi')
 $files=@(Get-ArtifactFiles $PreparedRoot|ForEach-Object{@{path=[IO.Path]::GetRelativePath($PreparedRoot,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}})
 @{schemaVersion=1;status='BuiltNotExecuted';runId=$id.runId;appName=$id.appName;sourceManifestSha256=$SourceManifestSha256;toolManifestSha256=$ToolManifestSha256;trustedCompilerRoots=$trustedEnvironment;steps=$receipts;files=$files}|ConvertTo-Json -Depth 14|Set-Content -LiteralPath (Join-Path $PreparedRoot 'build-receipt.json')
}finally{foreach($lock in $locks){$lock.Dispose()}}
