#requires -Version 7.0
<#
.SYNOPSIS Run the explicitly trusted development-only harness in a clean child environment.
.NOTES Native process fallback is intentional: Invoke-DevBuild inherits its environment and has no per-child environment-map parameter.
The supported caller timeout is150seconds; the harness also owns a suspended120second supervisor job and per-case jobs.
#>
[CmdletBinding()]
param(
 [Parameter(Mandatory)][switch]$TrustedOwned,[Parameter(Mandatory)][string]$HarnessDirectory,
 [Parameter(Mandatory)][string]$HarnessManifest,[Parameter(Mandatory)][string]$HarnessManifestSha256,
 [Parameter(Mandatory)][string]$CandidateDirectory,[Parameter(Mandatory)][string]$CandidateManifest,[Parameter(Mandatory)][string]$CandidateManifestSha256,
 [Parameter(Mandatory)][string]$FixturesDirectory,[Parameter(Mandatory)][string]$FixturesManifest,[Parameter(Mandatory)][string]$FixturesManifestSha256,
 [Parameter(Mandatory)][string]$Cases,[Parameter(Mandatory)][string]$CasesSha256,[Parameter(Mandatory)][string]$RunDirectory,[Parameter(Mandatory)][string]$SourceRevision)
$ErrorActionPreference='Stop'
if(-not $TrustedOwned){throw 'Explicit trusted-owned acknowledgement required.'}
. (Join-Path $PSScriptRoot '../Publish-AppWrap.ps1') -LoadFunctionsOnly
Initialize-ArtifactFileIO
$RunDirectory=Assert-NewArtifactDirectory $RunDirectory ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')))
$HarnessDirectory=Assert-ArtifactLocalPath $HarnessDirectory
if(Test-ArtifactOverlap $RunDirectory $HarnessDirectory){throw 'Harness and new run must not overlap.'}
$locks=[Collections.Generic.List[IDisposable]]::new();$process=$null;$captureCancel=[Threading.CancellationTokenSource]::new()
try{
 foreach($hash in @($HarnessManifestSha256,$CandidateManifestSha256,$FixturesManifestSha256,$CasesSha256)){if($hash -notmatch '^[A-Fa-f0-9]{64}$'){throw 'Exact reviewed SHA256 inputs are mandatory.'}}
 $manifestStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Assert-ArtifactLocalPath $HarnessManifest),$false),[IO.FileAccess]::Read);$locks.Add($manifestStream)
 if($manifestStream.Length -gt 4MB -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($manifestStream)) -ne $HarnessManifestSha256){throw 'Reviewed harness manifest identity mismatch.'}
 $manifestStream.Position=0;$reader=[IO.StreamReader]::new($manifestStream,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true);try{$manifest=$reader.ReadToEnd()|ConvertFrom-Json}finally{$reader.Dispose()}
 if($manifest.schemaVersion -ne 1 -or @($manifest.files).Count -lt 1 -or @($manifest.files).Count -gt 100){throw 'Expected schema1 small complete harness closure.'}
 $declared=@{};[long]$total=0
 foreach($file in $manifest.files){
  $relative=[string]$file.path
  if($relative -notmatch '^[A-Za-z0-9_.-]+$' -or $relative -in @('.','..') -or $declared.ContainsKey($relative) -or $file.sha256 -notmatch '^[A-Fa-f0-9]{64}$' -or $file.bytes -lt 0 -or ($total+=$file.bytes) -gt 16MB){throw 'Ambiguous/oversized harness closure.'}
  $declared[$relative]=$true;$stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Join-Path $HarnessDirectory $relative),$false),[IO.FileAccess]::Read);$locks.Add($stream)
  if($stream.Length -ne $file.bytes -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) -ne $file.sha256){throw 'A complete harness file does not match its reviewed identity.'}
 }
 $script:ArtifactInventoryEntries=0
 foreach($file in Get-ArtifactFiles $HarnessDirectory){if(-not $declared.ContainsKey([IO.Path]::GetRelativePath($HarnessDirectory,$file.FullName))){throw 'Unlisted harness startup file.'}}
 if(-not $declared.ContainsKey('AppWrap.GuiQualification.exe') -or -not $declared.ContainsKey('AppWrap.GuiQualification.dll')){throw 'Both exact apphost and managed harness are mandatory.'}
 Add-Type -TypeDefinition @"
using System;using System.IO;using System.Threading;using System.Threading.Tasks;
public static class AppWrapQualificationPipes{
 public static async Task<byte[]> Capture(Stream input,CancellationToken token){using var memory=new MemoryStream();var buffer=new byte[8192];while(true){int n=await input.ReadAsync(buffer.AsMemory(),token);if(n==0)break;if(memory.Length+n>2097152)throw new IOException("Owned supervisor pipe exceeded2MiB.");memory.Write(buffer,0,n);}return memory.ToArray();}
}
"@
 $exe=Join-Path $HarnessDirectory 'AppWrap.GuiQualification.exe';$start=[Diagnostics.ProcessStartInfo]::new($exe);$start.WorkingDirectory=$HarnessDirectory;$start.UseShellExecute=$false;$start.CreateNoWindow=$true;$start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true;$start.Environment.Clear()
 $windows=[Environment]::GetFolderPath('Windows');$system=[Environment]::GetFolderPath('System')
 $environmentMap=@{SystemRoot=$windows;WINDIR=$windows;ComSpec=(Join-Path $system 'cmd.exe');PATH=($system+';'+$windows);ProgramFiles=([Environment]::GetFolderPath('ProgramFiles'));'ProgramFiles(x86)'=([Environment]::GetFolderPath('ProgramFilesX86'));TEMP=(Join-Path $RunDirectory 'bootstrap-temp');TMP=(Join-Path $RunDirectory 'bootstrap-temp');USERPROFILE=(Join-Path $RunDirectory 'bootstrap-profile');APPDATA=(Join-Path $RunDirectory 'bootstrap-profile/AppData/Roaming');LOCALAPPDATA=(Join-Path $RunDirectory 'bootstrap-profile/AppData/Local');DOTNET_CLI_TELEMETRY_OPTOUT='1';DOTNET_NOLOGO='1'}
 foreach($key in $environmentMap.Keys){$start.Environment[$key]=[string]$environmentMap[$key]}
 $arguments=@('--trusted-owned','--candidate',$CandidateDirectory,'--manifest',$CandidateManifest,'--manifest-sha256',$CandidateManifestSha256,'--fixtures',$FixturesDirectory,'--fixture-manifest',$FixturesManifest,'--fixture-manifest-sha256',$FixturesManifestSha256,'--harness',$HarnessDirectory,'--harness-manifest',$HarnessManifest,'--harness-manifest-sha256',$HarnessManifestSha256,'--cases',$Cases,'--cases-sha256',$CasesSha256,'--run',$RunDirectory,'--source-revision',$SourceRevision)
 foreach($argument in $arguments){$start.ArgumentList.Add($argument)}
 $process=[Diagnostics.Process]::new();$process.StartInfo=$start
 if(-not $process.Start()){throw 'Explicit trusted harness failed to start.'}
 $ownedPid=$process.Id;$creationUtc=$process.StartTime.ToUniversalTime().ToString('o')
 $stdout=[AppWrapQualificationPipes]::Capture($process.StandardOutput.BaseStream,$captureCancel.Token);$stderr=[AppWrapQualificationPipes]::Capture($process.StandardError.BaseStream,$captureCancel.Token)
 $all=[Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(),$stdout,$stderr));$timedOut=$false;$pipeFailure=$null
 try{$all.WaitAsync([TimeSpan]::FromSeconds(150)).GetAwaiter().GetResult()}catch{$timedOut=$_.Exception -is [TimeoutException];$pipeFailure=$_.Exception.Message;if(-not $process.HasExited){$process.Kill($true)};$captureCancel.Cancel();$null=$process.WaitForExit(5000)}
 $actualExit=if($process.HasExited){$process.ExitCode}else{$null};$code=if($timedOut -or $pipeFailure -or $null -eq $actualExit){124}else{$actualExit}
 if([IO.Directory]::Exists($RunDirectory)){
  $owner=Join-Path $RunDirectory '.qualification-owner';if(-not [IO.File]::Exists($owner)){throw 'Run ownership marker missing; no evidence writes attempted.'}
  $outPath=Join-Path $RunDirectory 'caller.stdout.log';$errPath=Join-Path $RunDirectory 'caller.stderr.log'
  foreach($pair in @(@($outPath,$stdout),@($errPath,$stderr))){if($pair[1].IsCompletedSuccessfully){$bytes=$pair[1].Result;$stream=[IO.FileStream]::new($pair[0],[IO.FileMode]::CreateNew);try{$stream.Write($bytes);$stream.Flush($true)}finally{$stream.Dispose()}}}
  $report=@{schemaVersion=1;ownedPid=$ownedPid;creationUtc=$creationUtc;exitCode=$actualExit;callerExitCode=$code;timedOut=$timedOut;pipeFailure=$pipeFailure;arguments=$arguments;harnessManifestSha256=$HarnessManifestSha256;nativeFallbackReason='Per-child clean environment is unavailable in Invoke-DevBuild';cleanup='Evidence retained; no directory cleanup attempted'}|ConvertTo-Json -Depth 7
  $reportPath=Join-Path $RunDirectory 'caller-result.json';$stream=[IO.FileStream]::new($reportPath,[IO.FileMode]::CreateNew);$writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false));try{$writer.Write($report);$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}
 }
 Write-Output "Owned controlled-render caller exit $code; evidence: $RunDirectory";exit $code
}finally{$captureCancel.Cancel();$captureCancel.Dispose();if($process){try{if(-not $process.HasExited){$process.Kill($true);$null=$process.WaitForExit(5000)}}catch{Write-Warning ("Owned caller cleanup incomplete: "+$_.Exception.Message)};$process.Dispose()};for($i=$locks.Count-1;$i -ge 0;$i--){$locks[$i].Dispose()}}
