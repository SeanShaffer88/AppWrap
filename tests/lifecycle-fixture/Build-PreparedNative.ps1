#requires -Version 7.0
<#
.SYNOPSIS
Compile the complete exact reviewed fixture capture, never a payload or installer.
.NOTES
Execute and independently reviewed manifest SHA are both required. No work runs without Execute.
#>
param(
 [Parameter(Mandatory)][string]$RunRoot,
 [string]$ToolkitRoot=([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../DevTools'))),
 [string]$VcVars='C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/VC/Auxiliary/Build/vcvars64.bat',
 [string]$ClPath='C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/VC/Tools/MSVC/14.44.35207/bin/Hostx64/x64/cl.exe',
 [string]$RcPath='C:/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/rc.exe',
 [ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$ReviewedManifestSha256,
 [switch]$Execute
)
$ErrorActionPreference='Stop'
if(-not $Execute){Write-Output 'Source-only build plan: complete reviewed 15-file fixture manifest; immutable no-follow capture; explicit MSVC14.44.35207/SDK10.0.26100.0 tools. Execute plus the independently reviewed manifest SHA is required after the implementation gate.';return}
if(-not $IsWindows -or -not $ReviewedManifestSha256){throw 'Windows and an independently reviewed manifest SHA-256 are required.'}
function Assert-FixtureLocal([string]$Path){
 if(-not [IO.Path]::IsPathFullyQualified($Path) -or $Path.StartsWith('\\') -or $Path.IndexOfAny([char[]]'%!"') -ge 0){throw 'Use an exact local path without command expansion characters.'}
 $full=[IO.Path]::GetFullPath($Path).TrimEnd('\','/')
 if($full.Length -lt 4 -or $full.Substring(2).Contains(':')){throw 'Root/alternate-stream path refused.'}
 foreach($part in $full.Substring(3).Split('\')){if($part -in @('.','..') -or $part.EndsWith('.') -or $part.EndsWith(' ')){throw 'Ambiguous fixture path refused.'}}
 for($parent=$full;$parent;$parent=[IO.Path]::GetDirectoryName($parent)){if(([IO.File]::Exists($parent) -or [IO.Directory]::Exists($parent)) -and ([IO.File]::GetAttributes($parent) -band [IO.FileAttributes]::ReparsePoint)){throw 'Fixture path must not be linked.'}}
 return $full
}
$RunRoot=Assert-FixtureLocal $RunRoot;$ClPath=Assert-FixtureLocal $ClPath;$RcPath=Assert-FixtureLocal $RcPath;$VcVars=Assert-FixtureLocal $VcVars
if(-not ('AppWrapFixtureBuildIO' -as [type])){
 Add-Type -TypeDefinition @"
using System;using System.ComponentModel;using System.IO;using System.Runtime.InteropServices;using System.Text;using Microsoft.Win32.SafeHandles;
public static class AppWrapFixtureBuildIO{
 [StructLayout(LayoutKind.Sequential)]struct Info{public uint Attributes,Tag;}
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern SafeFileHandle CreateFileW(string p,uint a,uint s,IntPtr sec,uint d,uint f,IntPtr t);
 [DllImport("kernel32.dll",SetLastError=true)]static extern bool GetFileInformationByHandleEx(SafeFileHandle h,int k,out Info i,uint n);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern uint GetFinalPathNameByHandleW(SafeFileHandle h,StringBuilder p,uint n,uint f);
 public static SafeFileHandle Open(string path,bool directory){
  var h=CreateFileW(path,0x80000000,1,IntPtr.Zero,3,0x00200000u|(directory?0x02000000u:0),IntPtr.Zero);
  try{if(h.IsInvalid)throw new Win32Exception(Marshal.GetLastWin32Error());Info info;
   if(!GetFileInformationByHandleEx(h,9,out info,8)||(info.Attributes&0x400)!=0||((info.Attributes&0x10)!=0)!=directory)throw new IOException("Linked or changed fixture file type.");
   var name=new StringBuilder(32768);uint n=GetFinalPathNameByHandleW(h,name,(uint)name.Capacity,0);if(n==0||n>=name.Capacity)throw new Win32Exception(Marshal.GetLastWin32Error());
   string actual=name.ToString();if(actual.StartsWith(@"\\?\"))actual=actual.Substring(4);
   if(!Path.GetFullPath(path).TrimEnd('\\').Equals(actual.TrimEnd('\\'),StringComparison.OrdinalIgnoreCase))throw new IOException("Fixture opened identity/path changed.");return h;
  }catch{h.Dispose();throw;}
 }
}
"@
}
$locks=[Collections.Generic.List[IDisposable]]::new()
function Open-FixtureRead([string]$Path,[long]$Maximum=131072){
 $full=Assert-FixtureLocal $Path
 if($full.StartsWith($RunRoot+'\',[StringComparison]::OrdinalIgnoreCase)){$parentLock=[AppWrapFixtureBuildIO]::Open([IO.Path]::GetDirectoryName($full),$true);$locks.Add($parentLock)}
 $stream=[IO.FileStream]::new([AppWrapFixtureBuildIO]::Open($full,$false),[IO.FileAccess]::Read)
 if($stream.Length -gt $Maximum){$stream.Dispose();throw 'Fixture input exceeds its bounded size.'}
 $locks.Add($stream);return ,$stream
}
function Read-FixtureText([IO.FileStream]$Stream){
 $Stream.Position=0;$reader=[IO.StreamReader]::new($Stream,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true)
 try{$text=$reader.ReadToEnd()}finally{$reader.Dispose();$Stream.Position=0};return $text
}
function Write-FixtureLines([string]$Path,[string[]]$Lines){
 $full=Assert-FixtureLocal $Path
 if(-not $full.StartsWith($RunRoot+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Fixture output escaped the prepared root.'}
 $parentLock=[AppWrapFixtureBuildIO]::Open([IO.Path]::GetDirectoryName($full),$true);$locks.Add($parentLock)
 $stream=[IO.FileStream]::new($full,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
 $writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false),4096,$true)
 try{foreach($line in $Lines){$writer.WriteLine($line)};$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose();$stream.Dispose()}
}
function Invoke-FixtureCleanHelper([string]$Helper,[string]$Project,[string]$Cmd,[string]$Command,[string]$Artifact,[string]$Build,[hashtable]$EnvironmentMap){
 $wrapper=Join-Path $Build 'invoke-clean-helper.ps1';$resultPath=Join-Path $Build 'clean-helper-result.json'
 $wrapperLines=@(
  'param([string]$Helper,[string]$Project,[string]$Cmd,[string]$Command,[string]$Artifact,[string]$Result)',
  '$ErrorActionPreference=''Stop''',
  'function New-Result([object]$Value,[string]$Path){$stream=[IO.FileStream]::new($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);$writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false));try{$writer.Write(($Value|ConvertTo-Json -Depth 8));$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}}',
  'try{$record=& $Helper -ProjectPath $Project -Executable $Cmd -ArgumentList @(''/d'',''/c'',$Command) -ArtifactPath @($Artifact) -TimeoutSeconds 120;$code=$LASTEXITCODE;New-Result $record $Result;exit $code}catch{try{New-Result @{status=''CleanHelperFailed'';error=$_.Exception.Message} ($Result+''.error.json'')}catch{};exit 125}'
 )
 Write-FixtureLines $wrapper $wrapperLines;$wrapperLock=Open-FixtureRead $wrapper
 $hostPath=Assert-FixtureLocal (Join-Path $PSHOME 'pwsh.exe')
 $hostLock=Open-FixtureRead $hostPath 64MB
 $start=[Diagnostics.ProcessStartInfo]::new($hostPath);$start.UseShellExecute=$false;$start.CreateNoWindow=$true;$start.WorkingDirectory=$Project;$start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true
 $start.Environment.Clear() # No inherited VC_*, VSCMD_DEBUG, MSBuild, user flags, tokens or profile/module overrides.
 foreach($key in $EnvironmentMap.Keys){$start.Environment[$key]=[string]$EnvironmentMap[$key]}
 foreach($argument in @('-NoProfile','-NonInteractive','-File',$wrapper,'-Helper',$Helper,'-Project',$Project,'-Cmd',$Cmd,'-Command',$Command,'-Artifact',$Artifact,'-Result',$resultPath)){$start.ArgumentList.Add($argument)}
 $process=[Diagnostics.Process]::new();$process.StartInfo=$start
 $stdout=[IO.FileStream]::new((Join-Path $Build 'clean-helper.stdout.log'),[IO.FileMode]::CreateNew);$stderr=[IO.FileStream]::new((Join-Path $Build 'clean-helper.stderr.log'),[IO.FileMode]::CreateNew)
 try{
  if(-not $process.Start()){throw 'Clean helper host could not start.'}
  $outTask=$process.StandardOutput.BaseStream.CopyToAsync($stdout);$errorTask=$process.StandardError.BaseStream.CopyToAsync($stderr)
  $all=[Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(),$outTask,$errorTask))
  if(-not $all.Wait([TimeSpan]::FromSeconds(180))){try{if(-not $process.HasExited){$process.Kill($true)}}catch{};throw 'Clean helper host exceeded its bounded process/output deadline; owned capture and partial logs retained.'}
  $all.GetAwaiter().GetResult();$exitCode=$process.ExitCode
  if($exitCode -ne 0){throw "Clean helper host failed with actual exit $exitCode; stdout/stderr remain in $Build"}
 }catch{try{if(-not $process.HasExited){$process.Kill($true)}}catch{};throw}
 finally{try{$process.StandardOutput.Dispose();$process.StandardError.Dispose()}catch{};$process.Dispose();$stdout.Dispose();$stderr.Dispose()}
 $resultStream=Open-FixtureRead $resultPath
 $records=@(Read-FixtureText $resultStream|ConvertFrom-Json)
 $matchingRecords=@($records|Where-Object{$_.PSObject.Properties['runDirectory'] -and $_.PSObject.Properties['runnerExitCode'] -and $_.PSObject.Properties['processExitCode']})
 if($matchingRecords.Count -ne 1){throw 'Clean helper evidence must contain exactly one complete result record.'}
 $record=$matchingRecords[0]
 if($record.runnerExitCode -ne $exitCode -or $record.processExitCode -ne 0){throw 'Clean helper exit evidence disagrees with the successful child host.'}
 return [pscustomobject]@{Record=$record;ExitCode=$exitCode;HostPath=$hostPath;HostSha256=(Fixture-Hash $hostLock);WrapperSha256=(Fixture-Hash $wrapperLock);EnvironmentKeys=@($EnvironmentMap.Keys|Sort-Object)}
}
function Fixture-Hash([IO.FileStream]$Stream){$Stream.Position=0;$hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Stream));$Stream.Position=0;return $hash}
$required=@(
 'native/Probe.cpp','native/Probe.rc','native/Build-PreparedNative.ps1','identity.json',
 'build/v1/Config.h','build/v1/Version.rcinc','build/v1/probe.rsp','build/v2/Config.h','build/v2/Version.rcinc','build/v2/probe.rsp',
 'v1-source/resource-root.txt','v1-source/bin/resource-sibling.txt','v1-source/obsolete-v1.txt','v2-source/resource-root.txt','v2-source/bin/resource-sibling.txt'
)
$capture=$null
try{
 $rootLock=[AppWrapFixtureBuildIO]::Open($RunRoot,$true);$locks.Add($rootLock)
 $manifestStream=Open-FixtureRead (Join-Path $RunRoot 'reviewed-source-manifest.json')
 if((Fixture-Hash $manifestStream) -ne $ReviewedManifestSha256){throw 'Reviewed fixture manifest identity changed.'}
 $manifest=Read-FixtureText $manifestStream|ConvertFrom-Json
 if(($manifest.schemaVersion -isnot [int] -and $manifest.schemaVersion -isnot [long]) -or $manifest.schemaVersion -ne 1 -or @($manifest.files).Count -ne $required.Count){throw 'Fixture manifest must use schema1 and contain the exact complete 15-file prepared input set.'}
 $rows=@{};$requiredSet=[Collections.Generic.HashSet[string]]::new([string[]]$required,[StringComparer]::OrdinalIgnoreCase)
 foreach($row in $manifest.files){
  if($row.path -isnot [string] -or -not $requiredSet.Contains($row.path) -or $rows.ContainsKey($row.path) -or $row.sha256 -isnot [string] -or $row.sha256 -notmatch '^[A-Fa-f0-9]{64}$'){throw 'Fixture manifest has an unsafe, duplicate, extra or invalid compiler-input member.'}
  $rows.Add($row.path,$row)
 }
 foreach($relative in $required){if(-not $rows.ContainsKey($relative)){throw "Required reviewed fixture input omitted: $relative"}}
 $evidenceLock=[AppWrapFixtureBuildIO]::Open((Join-Path $RunRoot 'evidence'),$true);$locks.Add($evidenceLock)
 $capture=Join-Path $RunRoot ('evidence/native-capture-'+[Guid]::NewGuid().ToString('N'))
 if(Test-Path -LiteralPath $capture){throw 'Fixture input capture must be new.'};$null=[IO.Directory]::CreateDirectory($capture)
 $captureLock=[AppWrapFixtureBuildIO]::Open($capture,$true);$locks.Add($captureLock)
 $captured=@{};[long]$total=0
 foreach($relative in $required){
  $original=Open-FixtureRead (Join-Path $RunRoot $relative);$total+=$original.Length;if($total -gt 2MB){throw 'Complete fixture input set exceeds 2 MiB.'}
  $target=Join-Path $capture $relative;$null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
  $writer=[IO.FileStream]::new($target,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
  try{$original.CopyTo($writer);$writer.Flush($true);$original.Position=0}finally{$writer.Dispose()}
  $frozen=Open-FixtureRead $target
  if((Fixture-Hash $frozen) -ne $rows[$relative].sha256){throw "Opened captured fixture source differs from reviewed bytes: $relative"}
  $captured[$relative]=$frozen # Read-only non-follow handles deny writes/renames through the whole compilation.
 }
 $identity=Read-FixtureText $captured['identity.json']|ConvertFrom-Json
 if($identity.runRoot -isnot [string] -or $identity.exeName -isnot [string] -or $identity.runId -isnot [string] -or $identity.schemaVersion -ne 1 -or $identity.runRoot -ne $RunRoot -or $identity.allowedWriteRoots.Count -ne 2 -or $identity.exeName -notmatch '^AwProbe[0-9a-f]{12}[.]exe$' -or $identity.runId -notmatch '^[0-9a-f]{32}$'){throw 'Captured fixture identity is invalid.'}
 $tools=@{}
 foreach($tool in @(@{name='cl';path=$ClPath},@{name='rc';path=$RcPath},@{name='vcvars';path=$VcVars})){
  $stream=Open-FixtureRead $tool.path 64MB;$tools[$tool.name]=@{path=$tool.path;sha256=(Fixture-Hash $stream)}
 }
 $helper=Assert-FixtureLocal (Join-Path $ToolkitRoot 'Invoke-DevBuild.ps1')
 if(-not [IO.File]::Exists($helper)){throw 'Declared DevTools helper is missing; no installation or inferred tool fallback.'}
 $helperLock=Open-FixtureRead $helper 1MB;$tools['buildHelper']=@{path=$helper;sha256=(Fixture-Hash $helperLock)}
 Get-Help $helper -Full|Out-String|Set-Content -LiteralPath (Join-Path $capture 'build-helper-help.txt')
 $windows=Assert-FixtureLocal ([Environment]::GetFolderPath('Windows'))
 $system=Assert-FixtureLocal ([Environment]::GetFolderPath('System'))
 $commandProcessor=Join-Path $system 'cmd.exe'
 $vsRoot=Assert-FixtureLocal 'C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools'
 $vcRoot=Assert-FixtureLocal (Join-Path $vsRoot 'VC/Tools/MSVC/14.44.35207')
 $sdkRoot=Assert-FixtureLocal 'C:/Program Files (x86)/Windows Kits/10'
 if($ClPath -ne (Join-Path $vcRoot 'bin/Hostx64/x64/cl.exe') -or $RcPath -ne (Join-Path $sdkRoot 'bin/10.0.26100.0/x64/rc.exe') -or $VcVars -ne (Join-Path $vsRoot 'VC/Auxiliary/Build/vcvars64.bat')){throw 'Configured installed tool roots changed; review the explicit recipe before selecting another toolchain.'}
 $toolTemp=Join-Path $capture 'tool-temp';$toolProfile=Join-Path $capture 'tool-profile'
 foreach($directory in @($toolTemp,$toolProfile,(Join-Path $toolProfile 'AppData/Roaming'),(Join-Path $toolProfile 'AppData/Local'))){$null=[IO.Directory]::CreateDirectory($directory)}
 $systemPath=(@($system,$windows,(Join-Path $system 'Wbem'),(Join-Path $system 'WindowsPowerShell/v1.0')) -join ';')
 $cleanEnvironment=@{
  SystemRoot=$windows;windir=$windows;SystemDrive=([IO.Path]::GetPathRoot($windows).TrimEnd('\'));ComSpec=$commandProcessor;
  ProgramFiles=([Environment]::GetFolderPath('ProgramFiles'));'ProgramFiles(x86)'=([Environment]::GetFolderPath('ProgramFilesX86'));ProgramW6432=([Environment]::GetFolderPath('ProgramFiles'));ProgramData=([Environment]::GetFolderPath('CommonApplicationData'));
  PATH=$systemPath;TEMP=$toolTemp;TMP=$toolTemp;USERPROFILE=$toolProfile;APPDATA=(Join-Path $toolProfile 'AppData/Roaming');LOCALAPPDATA=(Join-Path $toolProfile 'AppData/Local');USERNAME='AppWrapFixture';
  PROCESSOR_ARCHITECTURE='AMD64';NUMBER_OF_PROCESSORS=([Environment]::ProcessorCount.ToString());VSCMD_SKIP_SENDTELEMETRY='1';VSCMD_SKIP_LOCAL_SCRIPTS='1';POWERSHELL_TELEMETRY_OPTOUT='1';DOTNET_CLI_TELEMETRY_OPTOUT='1';DOTNET_SKIP_FIRST_TIME_EXPERIENCE='1'
 }
 $trustedEnvironment=@{
  INCLUDE=(@((Join-Path $vcRoot 'include'),(Join-Path $sdkRoot 'Include/10.0.26100.0/ucrt'),(Join-Path $sdkRoot 'Include/10.0.26100.0/shared'),(Join-Path $sdkRoot 'Include/10.0.26100.0/um'),(Join-Path $sdkRoot 'Include/10.0.26100.0/winrt'),(Join-Path $sdkRoot 'Include/10.0.26100.0/cppwinrt')) -join ';');
  LIB=(@((Join-Path $vcRoot 'lib/x64'),(Join-Path $sdkRoot 'Lib/10.0.26100.0/ucrt/x64'),(Join-Path $sdkRoot 'Lib/10.0.26100.0/um/x64')) -join ';');
  LIBPATH=(Join-Path $vcRoot 'lib/x64');PATH=(@((Join-Path $vcRoot 'bin/Hostx64/x64'),(Join-Path $sdkRoot 'bin/10.0.26100.0/x64'),$systemPath) -join ';')
 }
 foreach($value in $trustedEnvironment.Values){foreach($directory in $value.Split(';')){$null=Assert-FixtureLocal $directory}}
 foreach($version in @('v1','v2')){
  $output=Assert-FixtureLocal (Join-Path $RunRoot "$version-source/bin/$($identity.exeName)")
  if(Test-Path -LiteralPath $output){throw 'Native fixture output must be new.'}
  $fixed=@('/nologo','/utf-8','/std:c++20','/W4','/WX','/O2','/MT','/EHsc','/GS','/DUNICODE','/D_UNICODE')
  $tail=@('/link','/SUBSYSTEM:WINDOWS','/DYNAMICBASE','/NXCOMPAT','user32.lib','shell32.lib','bcrypt.lib')
  $originalExpected=$fixed+@(('/I"'+(Join-Path $RunRoot "build/$version")+'"'),('"'+(Join-Path $RunRoot 'native/Probe.cpp')+'"'),('"'+(Join-Path $RunRoot "build/$version/Probe.res")+'"'),('/Fo"'+(Join-Path $RunRoot "build/$version/Probe.obj")+'"'),('/Fe"'+$output+'"'))+$tail
  $reviewedLines=(Read-FixtureText $captured["build/$version/probe.rsp"]).Replace("`r`n","`n").TrimEnd("`n").Split("`n")
  if(($reviewedLines -join "`n") -cne ($originalExpected -join "`n")){throw 'Reviewed response file differs from the exact declared source/include/output/flag contract.'}
  $build=Join-Path $capture "build/$version";$resourceOutput=Join-Path $build 'Probe.res';$objectOutput=Join-Path $build 'Probe.obj'
  $response=Join-Path $build 'compile-captured.rsp'
  $effective=$fixed+@(('/I"'+$build+'"'),('"'+(Join-Path $capture 'native/Probe.cpp')+'"'),('"'+$resourceOutput+'"'),('/Fo"'+$objectOutput+'"'),('/Fe"'+$output+'"'))+$tail
  Write-FixtureLines $response $effective;$responseLock=Open-FixtureRead $response
  $resource=Join-Path $capture 'native/Probe.rc';$command=Join-Path $build 'build-captured.cmd'
  $lines=@('@echo off','chcp 65001 >nul','set "CL="','set "_CL_="','set "LINK="','set "_LINK_="','set "RC="','set "INCLUDE="','set "LIB="','set "LIBPATH="',('set "COMSPEC='+$commandProcessor+'"'),('call "'+$VcVars+'" -vcvars_ver=14.44.35207 10.0.26100.0'),'if errorlevel 1 exit /b %errorlevel%',
   'if not "%VCToolsVersion:\=%"=="14.44.35207" exit /b 125','if not "%WindowsSDKVersion:\=%"=="10.0.26100.0" exit /b 125',
   'set "CL="','set "_CL_="','set "LINK="','set "_LINK_="','set "RC="',
   ('"'+$RcPath+'" /nologo /i"'+$build+'" /fo"'+$resourceOutput+'" "'+$resource+'"'),'if errorlevel 1 exit /b %errorlevel%',('"'+$ClPath+'" @"'+$response+'"'),'exit /b %errorlevel%')
  # Pin all compiler subprocess/header/library lookup roots after vendor initialization.
  $compileStart=$lines.Count-4
  $rootChecks=@()
  foreach($key in @('INCLUDE','LIB','LIBPATH','PATH')){$rootChecks+=('set "'+$key+'='+$trustedEnvironment[$key]+'"');$rootChecks+=('if not "%'+$key+'%"=="'+$trustedEnvironment[$key]+'" exit /b 125')}
  $lines=@($lines[0..($compileStart-1)])+$rootChecks+@($lines[$compileStart..($lines.Count-1)])
  Write-FixtureLines $command $lines;$commandLock=Open-FixtureRead $command
  $invocation=Invoke-FixtureCleanHelper $helper $capture $commandProcessor $command $output $build $cleanEnvironment
  $result=$invocation.Record;$exitCode=$invocation.ExitCode
  $binary=Open-FixtureRead $output 8MB
  $record=@{version=$version;exitCode=$exitCode;executable=$output;sha256=(Fixture-Hash $binary);sourceManifestSha256=$ReviewedManifestSha256;capturedSources=$capture;effectiveResponseSha256=(Fixture-Hash $responseLock);commandSha256=(Fixture-Hash $commandLock);tools=$tools;helperRun=$result.runDirectory;cleanHost=@{path=$invocation.HostPath;sha256=$invocation.HostSha256;wrapperSha256=$invocation.WrapperSha256};cleanEnvironmentKeys=$invocation.EnvironmentKeys;trustedCompilerRoots=$trustedEnvironment;runIdentity=$identity.runId;qualifiedRuntime=$false}|ConvertTo-Json -Depth 7
  Write-FixtureLines (Join-Path $RunRoot "evidence/$version-native-build.json") @($record)
 }
}catch{
 if($capture -and [IO.Directory]::Exists($capture)){
  try{$failure=@{status='Failed';error=$_.Exception.Message;retainedCapture=$capture;manifestSha256=$ReviewedManifestSha256}|ConvertTo-Json;Write-FixtureLines (Join-Path $capture 'failure.json') @($failure)}catch{}
 }
 throw
}finally{
 for($i=$locks.Count-1;$i -ge 0;$i--){$locks[$i].Dispose()}
}
