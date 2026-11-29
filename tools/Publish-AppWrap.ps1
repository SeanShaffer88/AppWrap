#requires -Version 7.0
<#
.SYNOPSIS
Assemble AppWrap/SDK offline into a new explicit destination from reviewed source.
.DESCRIPTION
SourceArchiveManifest is schemaVersion=1, files=[{path,bytes,sha256}], with root-layout ZIP paths.
No download/install/sign/tag/remote publication. Build evidence stays outside the distribution.
LoadFunctionsOnly imports helpers without filesystem/process/environment side effects.
#>
[CmdletBinding(DefaultParameterSetName='Publish')]
param(
 [Parameter(Mandatory,ParameterSetName='Publish')][string]$Destination,
 [Parameter(Mandatory,ParameterSetName='Publish')][string]$SourceArchive,
 [Parameter(Mandatory,ParameterSetName='Publish')][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$SourceArchiveSha256,
 [Parameter(Mandatory,ParameterSetName='Publish')][string]$SourceArchiveManifest,
 [Parameter(ParameterSetName='Publish')][string]$EvidenceDirectory,
 [Parameter(ParameterSetName='Publish')][string]$PackageCache,
 [Parameter(ParameterSetName='Publish')][string]$ToolkitRoot,
 [Parameter(Mandatory,ParameterSetName='Helpers')][switch]$LoadFunctionsOnly
)
$ErrorActionPreference='Stop'
function Assert-ArtifactLocalPath([string]$Path) {
 if(-not [IO.Path]::IsPathFullyQualified($Path) -or $Path.StartsWith('\\') -or $Path.IndexOfAny([char[]]"`r`n") -ge 0){throw 'Use an explicit absolute local path.'}
 $full=[IO.Path]::GetFullPath($Path).TrimEnd('\','/')
 $drive=[IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))
 if($drive.DriveType -in @([IO.DriveType]::Network,[IO.DriveType]::Unknown,[IO.DriveType]::NoRootDirectory)){throw 'Network/unavailable volumes are not local artifact paths.'}
 if($full.Length -lt 4 -or $full.Substring(2).Contains(':')){throw "Refused root/alternate-stream path: $full"}
 for($current=$full;$current;$current=[IO.Path]::GetDirectoryName($current)){
  if(([IO.File]::Exists($current) -or [IO.Directory]::Exists($current)) -and ([IO.File]::GetAttributes($current) -band [IO.FileAttributes]::ReparsePoint)){throw "Linked path refused: $current"}
 }
 return $full
}
function Test-ArtifactOverlap([string]$First,[string]$Second){
 $a=[IO.Path]::GetFullPath($First).TrimEnd('\','/');$b=[IO.Path]::GetFullPath($Second).TrimEnd('\','/')
 return $a.Equals($b,[StringComparison]::OrdinalIgnoreCase) -or $a.StartsWith($b+'\',[StringComparison]::OrdinalIgnoreCase) -or $b.StartsWith($a+'\',[StringComparison]::OrdinalIgnoreCase)
}
function Assert-NewArtifactDirectory([string]$Path,[string]$Repository){
 $full=Assert-ArtifactLocalPath $Path
 if(Test-Path -LiteralPath $full){throw "Destination must be new: $full"}
 if(Test-ArtifactOverlap $full $Repository){throw 'Artifact destinations must be outside and must not contain the repository.'}
 if(-not [IO.Directory]::Exists([IO.Path]::GetDirectoryName($full))){throw 'Choose an existing local parent directory.'}
 return $full
}
function Get-ArtifactVersion([string]$Repository){
 [xml]$props=[IO.File]::ReadAllText((Join-Path $Repository 'Directory.Build.props'))
 $versions=@($props.Project.PropertyGroup.Version|Where-Object{$_})
 if($versions.Count -ne 1 -or $versions[0] -notmatch '^\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?$'){throw 'Declare one explicit package version in Directory.Build.props.'}
 return [string]$versions[0]
}
function Get-ArtifactFileVersion([string]$DisplayVersion){
 if($DisplayVersion -notmatch '^([0-9]+)[.]([0-9]+)[.]([0-9]+)(?:-[A-Za-z0-9.-]+)?$'){throw 'Unsupported display version.'}
 $parts=@([int]$Matches[1],[int]$Matches[2],[int]$Matches[3],0)
 if(@($parts|Where-Object{$_ -gt 65535}).Count){throw 'PE file version component exceeds 65535.'}
 return $parts -join '.'
}
function Initialize-ArtifactFileIO {
 if('AppWrapArtifactIO' -as [type]){return}
 Add-Type -TypeDefinition @"
using System; using System.ComponentModel; using System.IO; using System.Runtime.InteropServices; using System.Text; using Microsoft.Win32.SafeHandles;
public static class AppWrapArtifactIO {
 [StructLayout(LayoutKind.Sequential)] struct TagInfo { public uint Attributes, Tag; }
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern SafeFileHandle CreateFileW(string p,uint a,uint s,IntPtr sec,uint d,uint f,IntPtr t);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetFileInformationByHandleEx(SafeFileHandle h,int k,out TagInfo i,uint n);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern uint GetFinalPathNameByHandleW(SafeFileHandle h,StringBuilder p,uint n,uint f);
 public static SafeFileHandle Open(string path,bool directory) {
  var h=CreateFileW(path,0x80000000,directory?3u:1u,IntPtr.Zero,3,0x00200000u|(directory?0x02000000u:0),IntPtr.Zero);
  try { if(h.IsInvalid)throw new Win32Exception(Marshal.GetLastWin32Error()); TagInfo info;
   if(!GetFileInformationByHandleEx(h,9,out info,8))throw new Win32Exception(Marshal.GetLastWin32Error());
   if((info.Attributes&0x400)!=0||((info.Attributes&0x10)!=0)!=directory)throw new IOException("Linked path or changed source type.");
   var b=new StringBuilder(32768);var n=GetFinalPathNameByHandleW(h,b,(uint)b.Capacity,0);if(n==0||n>=b.Capacity)throw new Win32Exception(Marshal.GetLastWin32Error());
   var final=b.ToString();if(final.StartsWith(@"\\?\"))final=final.Substring(4);
   if(!Path.GetFullPath(path).TrimEnd('\\').Equals(final.TrimEnd('\\'),StringComparison.OrdinalIgnoreCase))throw new IOException("Resolved path changed."); return h;
  }catch{h.Dispose();throw;}
 }
}
"@
}
function Copy-ArtifactFile([string]$From,[string]$To){
 $From=Assert-ArtifactLocalPath $From;$To=Assert-ArtifactLocalPath $To
 $reader=[IO.FileStream]::new([AppWrapArtifactIO]::Open($From,$false),[IO.FileAccess]::Read)
 try{
  if($reader.Length -gt 4GB){throw "File exceeds 4 GiB: $From"}
  $writer=[IO.FileStream]::new($To,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
  try{$reader.CopyTo($writer);$writer.Flush($true)}finally{$writer.Dispose()}
  $script:ArtifactCopyBytes+=$reader.Length;$script:ArtifactCopyCount++
  if($script:ArtifactCopyBytes -gt 16GB -or $script:ArtifactCopyCount -gt 100000){throw 'Artifact copy exceeds its byte/entry budgets.'}
 }finally{$reader.Dispose()}
}
function Get-ArtifactFiles([string]$Root,[bool]$OmitBuildState=$false,[int]$Depth=0){
 if($Depth -gt 64){throw 'Inventory exceeds directory depth budget.'}
 $Root=Assert-ArtifactLocalPath $Root;$directoryLock=[AppWrapArtifactIO]::Open($Root,$true)
 try{foreach($entry in [IO.Directory]::EnumerateFileSystemEntries($Root)){
  $script:ArtifactInventoryEntries++;if($script:ArtifactInventoryEntries -gt 500000){throw 'Artifact inventory total entry budget exceeded.'}
  $null=Assert-ArtifactLocalPath $entry;$name=[IO.Path]::GetFileName($entry)
  if($OmitBuildState -and $name -in @('.git','bin','obj','Data','cache','outputs','artifacts','runs','logs')){continue}
  if(([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::Directory) -ne 0){Get-ArtifactFiles $entry $OmitBuildState ($Depth+1)}else{[IO.FileInfo]::new($entry)}
 }}finally{$directoryLock.Dispose()}
}
function Copy-ArtifactTree([string]$From,[string]$To,[int]$Depth=0,[bool]$OmitBuildState=$false){
 if($Depth -gt 64){throw 'Artifact source exceeds 64 directory levels.'}
 $From=Assert-ArtifactLocalPath $From;$To=Assert-ArtifactLocalPath $To
 $sourceLock=[AppWrapArtifactIO]::Open($From,$true)
 try{
  if(-not [IO.Directory]::Exists($To)){$null=[IO.Directory]::CreateDirectory($To)}
  $targetLock=[AppWrapArtifactIO]::Open($To,$true)
  try{foreach($entry in [IO.Directory]::EnumerateFileSystemEntries($From)){
   $null=Assert-ArtifactLocalPath $entry;$entryName=[IO.Path]::GetFileName($entry)
   if($OmitBuildState -and ($entryName -in @('.git','bin','obj','Data','cache','outputs','artifacts','runs','logs') -or [IO.Path]::GetExtension($entryName) -in @('.obj','.log','.pdb','.ilk','.tlog'))){continue}
   $target=Join-Path $To $entryName
   if(([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::Directory) -ne 0){Copy-ArtifactTree $entry $target ($Depth+1) $OmitBuildState}else{Copy-ArtifactFile $entry $target}
  }}finally{$targetLock.Dispose()}
 }finally{$sourceLock.Dispose()}
}
function Set-ArtifactOfflineEnvironment([string]$SdkHome,[string]$Cache){
 $values=@{DOTNET_CLI_HOME=$SdkHome;NUGET_PACKAGES=$Cache;DOTNET_CLI_TELEMETRY_OPTOUT='1';DOTNET_SKIP_FIRST_TIME_EXPERIENCE='1';DOTNET_NOLOGO='1';DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE='1';MSBuildEnableWorkloadResolver='false';DOTNET_ADD_GLOBAL_TOOLS_TO_PATH='false';DOTNET_GENERATE_ASPNET_CERTIFICATE='false';NUGET_CERT_REVOCATION_MODE='offline';NuGetAudit='false'};$prior=@{}
 foreach($name in $values.Keys){$prior[$name]=[Environment]::GetEnvironmentVariable($name,'Process');[Environment]::SetEnvironmentVariable($name,$values[$name],'Process')};return $prior
}
function Restore-ArtifactEnvironment([hashtable]$Prior){foreach($name in $Prior.Keys){[Environment]::SetEnvironmentVariable($name,$Prior[$name],'Process')}}
function Invoke-ArtifactCommand([string]$Executable,[string[]]$Arguments,[string]$WorkingDirectory,[string]$Evidence,[string]$Label,[string]$Toolkit,[int]$TimeoutSeconds=600){
 $record=[ordered]@{label=$Label;executable=$Executable;arguments=$Arguments;exitCode=$null;stdout=$null;stderr=$null;runner='native'}
 $helper=if($Toolkit){Join-Path $Toolkit 'Invoke-DevBuild.ps1'}else{$null}
 if($helper -and [IO.File]::Exists($helper) -and [IO.File]::Exists((Join-Path $Toolkit 'toolkit.json'))){
  $index=[IO.File]::ReadAllText((Join-Path $Toolkit 'toolkit.json'))|ConvertFrom-Json
  if($index.helpers.path -notcontains 'Invoke-DevBuild.ps1'){throw 'Toolkit does not declare the selected helper.'}
  Get-Help $helper -Full|Out-String|Set-Content -LiteralPath (Join-Path $Evidence "$Label-helper-help.txt")
  $result=& $helper -ProjectPath $WorkingDirectory -Executable $Executable -ArgumentList $Arguments -TimeoutSeconds $TimeoutSeconds
  $record.exitCode=$LASTEXITCODE;$record.runner='DevTools';$record.stdout=Join-Path $result.runDirectory 'stdout.log';$record.stderr=Join-Path $result.runDirectory 'stderr.log'
 }else{
  $start=[Diagnostics.ProcessStartInfo]::new($Executable);$start.WorkingDirectory=$WorkingDirectory;$start.UseShellExecute=$false;$start.CreateNoWindow=$true;$start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true
  foreach($argument in $Arguments){$start.ArgumentList.Add($argument)}
  $process=[Diagnostics.Process]::new();$process.StartInfo=$start
  $record.stdout=Join-Path $Evidence "$Label.stdout.log";$record.stderr=Join-Path $Evidence "$Label.stderr.log"
  $outFile=[IO.FileStream]::new($record.stdout,[IO.FileMode]::CreateNew);$errorFile=[IO.FileStream]::new($record.stderr,[IO.FileMode]::CreateNew)
  try{
   if(-not $process.Start()){throw 'Process did not start.'}
   $outTask=$process.StandardOutput.BaseStream.CopyToAsync($outFile);$errorTask=$process.StandardError.BaseStream.CopyToAsync($errorFile)
   $all=[Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(),$outTask,$errorTask))
   if(-not $all.Wait([TimeSpan]::FromSeconds($TimeoutSeconds))){$record.exitCode=124;if(-not $process.HasExited){$process.Kill($true)}else{$record.cleanup='Unknown: root exited while inherited output handles remained open.'};$process.StandardOutput.Dispose();$process.StandardError.Dispose();$record.exitCode=124}
   else{$all.GetAwaiter().GetResult();$record.exitCode=$process.ExitCode}
  }catch{if($null -eq $record.exitCode){$record.exitCode=125};try{if(-not $process.HasExited){$process.Kill($true)}}catch{};$record.error=$_.Exception.Message}
  finally{$process.Dispose();$outFile.Dispose();$errorFile.Dispose()}
 }
 $record|ConvertTo-Json -Depth 5|Set-Content -LiteralPath (Join-Path $Evidence "$Label.result.json")
 if($record.exitCode -ne 0){throw "$Label failed (exit $($record.exitCode)); raw logs: $($record.stdout), $($record.stderr)"};return [pscustomobject]$record
}
function Write-ArtifactNuGetConfig([string]$Path,[string[]]$Feeds){
 $sources=($Feeds|ForEach-Object{'<add key="local-'+[Guid]::NewGuid().ToString('N')+'" value="'+[Security.SecurityElement]::Escape($_)+'" />'})-join ''
 [IO.File]::WriteAllText($Path,"<configuration><packageSources><clear/>$sources</packageSources><auditSources><clear/></auditSources></configuration>")
}
function Get-ArtifactDirectories([string]$Root,[int]$Depth=0){
 if($Depth -gt 64){throw 'Distribution directory inventory exceeds depth budget.'}
 $Root=Assert-ArtifactLocalPath $Root;$guard=[AppWrapArtifactIO]::Open($Root,$true)
 try{foreach($entry in [IO.Directory]::EnumerateDirectories($Root)){
  $script:ArtifactInventoryEntries++;if($script:ArtifactInventoryEntries -gt 500000){throw 'Distribution directory inventory entry budget exceeded.'}
  $full=Assert-ArtifactLocalPath $entry;$childGuard=[AppWrapArtifactIO]::Open($full,$true)
  try{Write-Output $full;Get-ArtifactDirectories $full ($Depth+1)}finally{$childGuard.Dispose()}
 }}finally{$guard.Dispose()}
}
function Assert-ArtifactNsisRelative([string]$Relative){
 if([string]::IsNullOrWhiteSpace($Relative) -or $Relative.Length -gt 512 -or $Relative.StartsWith('/') -or $Relative.Contains('\')){throw 'Uninstall manifest paths must be bounded forward-slash relative paths.'}
 if($Relative.IndexOfAny([char[]]@('$','`','"','!', '#','{','}','%','*','?','<','>','|',':')) -ge 0 -or @($Relative.ToCharArray()|Where-Object{[char]::IsControl($_)}).Count -ne 0){throw "NSIS expansion/control/wildcard characters are forbidden in uninstall paths: $Relative"}
 $parts=$Relative.Split('/')
 foreach($part in $parts){if($part.Length -eq 0 -or $part -in @('.','..') -or $part.EndsWith('.') -or $part.EndsWith(' ') -or $part -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])([.]|$)'){throw 'Uninstall manifest contains an ambiguous Windows path.'}}
 if($parts[0] -ieq 'Data'){throw 'Runtime Data must not be shipped or included in AppWrap uninstall inputs.'}
 return $Relative.Replace('/','\')
}
function Assert-ArtifactNsisCompilePath([string]$Path){
 $full=Assert-ArtifactLocalPath $Path
 if($full.IndexOfAny([char[]]@('$','`','"','!','#','{','}','%','*','?')) -ge 0){throw 'Choose setup payload/private-input paths without NSIS expansion characters.'}
 return $full
}
function Write-ArtifactUninstallInputs([string]$Payload,[string]$Manifest,[string]$PrivateDirectory,[string]$FinalPayload,[string]$Version,[string]$FileVersion){
 $Payload=Assert-ArtifactNsisCompilePath $Payload;$Manifest=Assert-ArtifactLocalPath $Manifest;$PrivateDirectory=Assert-ArtifactNsisCompilePath $PrivateDirectory;$FinalPayload=Assert-ArtifactNsisCompilePath $FinalPayload
 if($Manifest -ne (Join-Path $Payload 'manifest.json')){throw 'Setup manifest must be the exact manifest.json inside the captured payload.'}
 if(Test-ArtifactOverlap $Payload $PrivateDirectory){throw 'Private compile inputs must be outside the shipped payload.'}
 if(Test-Path -LiteralPath $PrivateDirectory){throw 'Private setup compile inputs must use a new directory.'}
 $manifestStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Manifest,$false),[IO.FileAccess]::Read)
 try{
  if($manifestStream.Length -gt 32MB){throw 'Distribution manifest exceeds 32 MiB.'}
  $manifestHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($manifestStream));$manifestStream.Position=0
  $reader=[IO.StreamReader]::new($manifestStream,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true)
  try{$record=$reader.ReadToEnd()|ConvertFrom-Json}finally{$reader.Dispose()}
  if($record.schemaVersion -ne 2 -or @($record.files).Count -gt 100000 -or @($record.directories).Count -gt 100000 -or $null -eq $record.directories){throw 'Setup compile inputs need the exact schema2 file/directory distribution inventory.'}
  $files=@{};$directories=@{}
  foreach($file in $record.files){
   if($file.path -isnot [string] -or $file.sha256 -isnot [string] -or $file.sha256 -notmatch '^[A-Fa-f0-9]{64}$' -or $files.ContainsKey($file.path)){throw 'Invalid/duplicate distribution file inventory.'}
   $null=Assert-ArtifactNsisRelative $file.path;$files[$file.path]=$file
  }
  if($files.ContainsKey('Uninstall.exe')){throw 'Uninstall.exe is reserved for the setup generated uninstaller.'}
  if($files.ContainsKey('manifest.json')){throw 'Distribution manifest cannot hash itself as a payload member.'}
  foreach($directory in $record.directories){if($directory -isnot [string] -or $directories.ContainsKey($directory)){throw 'Invalid/duplicate distribution directory inventory.'};$null=Assert-ArtifactNsisRelative $directory;$directories[$directory]=$true}
  $actualFiles=@(Get-ArtifactFiles $Payload)
  if($actualFiles.Count -ne $files.Count+1){throw 'Distribution changed after manifest capture; regenerate setup compile inputs.'}
  foreach($file in $actualFiles){
   $relative=[IO.Path]::GetRelativePath($Payload,$file.FullName).Replace('\','/');$null=Assert-ArtifactNsisRelative $relative
   if($relative -eq 'manifest.json'){continue}
   if(-not $files.ContainsKey($relative)){throw 'Unlisted file appeared in the reviewed setup payload.'}
   $source=[IO.FileStream]::new([AppWrapArtifactIO]::Open($file.FullName,$false),[IO.FileAccess]::Read)
   try{if($source.Length -ne $files[$relative].bytes -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($source)) -ne $files[$relative].sha256){throw "Setup payload identity changed: $relative"}}finally{$source.Dispose()}
  }
  $actualDirectories=@(Get-ArtifactDirectories $Payload)
  if($actualDirectories.Count -ne $directories.Count){throw 'Distribution directory inventory changed.'}
  foreach($directory in $actualDirectories){$relative=[IO.Path]::GetRelativePath($Payload,$directory).Replace('\','/');if(-not $directories.ContainsKey($relative)){throw 'Unlisted directory appeared in setup payload.'}}
  $null=[IO.Directory]::CreateDirectory($PrivateDirectory);$privateGuard=[AppWrapArtifactIO]::Open($PrivateDirectory,$true)
  try{
   # The own-setup helper must be the reviewed current binary/source pair, never an old ABI.
   $guardRelative='native/UpgradeGuard/AppWrap.UpgradeGuard.exe';$guardSourceRelative='native/UpgradeGuard/UpgradeGuard.cpp';$guardProvenanceRelative='native/UpgradeGuard/provenance.json'
   foreach($required in @($guardRelative,$guardSourceRelative,$guardProvenanceRelative)){if(-not $files.ContainsKey($required)){throw 'Own setup requires captured native UpgradeGuard binary, source and provenance.'}}
   $provenanceStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open((Join-Path $Payload $guardProvenanceRelative),$false),[IO.FileAccess]::Read)
   try{
    if($provenanceStream.Length -gt 1MB -or [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($provenanceStream)) -ne $files[$guardProvenanceRelative].sha256){throw 'Captured native guard provenance changed.'}
    $provenanceStream.Position=0;$reader=[IO.StreamReader]::new($provenanceStream,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true)
    try{$guardProvenance=$reader.ReadToEnd()|ConvertFrom-Json}finally{$reader.Dispose()}
   }finally{$provenanceStream.Dispose()}
   if($guardProvenance.sourceSha256 -ne $files[$guardSourceRelative].sha256 -or $guardProvenance.binarySha256 -ne $files[$guardRelative].sha256){throw 'Native UpgradeGuard source/binary provenance is stale; rebuild/review the current helper after the source gate.'}
   $guardPath=Join-Path $PrivateDirectory 'AppWrap.UpgradeGuard.exe';Copy-ArtifactFile (Join-Path $Payload $guardRelative) $guardPath
   $guardStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($guardPath,$false),[IO.FileAccess]::Read)
   try{$guardHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($guardStream));if($guardHash -ne $files[$guardRelative].sha256){throw 'Exact captured native guard bytes changed.'}}finally{$guardStream.Dispose()}
   $lines=[Collections.Generic.List[string]]::new();$lines.Add('; Exact AppWrap payload removal. No wildcard Delete or recursive RMDir.');$ordinal=0
   $deletePaths=@($files.Keys)+@('manifest.json')|Sort-Object
   foreach($kind in @('file','directory')){
    $paths=if($kind -eq 'file'){$deletePaths}else{@($directories.Keys|Sort-Object @{Expression={$_.Split('/').Count};Descending=$true},@{Expression={$_};Descending=$true})}
    foreach($relative in $paths){
     $native=Assert-ArtifactNsisRelative $relative;$ordinal++;$label='aw_payload_'+$ordinal.ToString('D6');$maximumRoot=1022-$native.Length
     $lines.Add('StrLen $R8 "$INSTDIR"');$lines.Add('IntCmp $R8 '+$maximumRoot+' '+$label+'_check '+$label+'_check '+$label+'_skip');$lines.Add($label+'_check:')
     $lines.Add('Push "$INSTDIR\'+$native+'"');$lines.Add('Call un.AppWrapPathUnlinked');$lines.Add('Pop $R9');$lines.Add('StrCmp $R9 "safe" 0 '+$label+'_skip')
     $instruction=if($kind -eq 'file'){'Delete'}else{'RMDir'};$lines.Add($instruction+' "$INSTDIR\'+$native+'"');$lines.Add($label+'_skip:')
    }
   }
   $listPath=Join-Path $PrivateDirectory 'uninstall-list.nsh';$stream=[IO.FileStream]::new($listPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
   $writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false),4096,$true)
   try{foreach($line in $lines){$writer.WriteLine($line);if($stream.Position -gt 32MB){throw 'Generated uninstall include exceeds 32 MiB.'}};$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose();$stream.Dispose()}
   $listStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($listPath,$false),[IO.FileAccess]::Read)
   try{$listHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($listStream))}finally{$listStream.Dispose()}
   $installLines=[Collections.Generic.List[string]]::new()
   $installLines.Add('; Exact payload preflight, then guarded literal writes. No recursive File discovery.')
   $ascendingDirectories=@($directories.Keys|Sort-Object @{Expression={$_.Split('/').Count};Descending=$false},@{Expression={$_};Descending=$false})
   $installLines.Add('!insertmacro AppWrapRequirePath "$INSTDIR" 16')
   $installLines.Add('!insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap" 16')
   $installLines.Add('!insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap\AppWrap.lnk" 0')
   $installLines.Add('!insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap\Uninstall AppWrap.lnk" 0')
   $installLines.Add('!insertmacro AppWrapRequireRelative "Uninstall.exe" 0 13')
   foreach($relative in $ascendingDirectories){$native=Assert-ArtifactNsisRelative $relative;$installLines.Add('!insertmacro AppWrapRequireRelative "'+$native+'" 16 '+$native.Length)}
   foreach($relative in $deletePaths){$native=Assert-ArtifactNsisRelative $relative;$installLines.Add('!insertmacro AppWrapRequireRelative "'+$native+'" 0 '+$native.Length)}
   $installLines.Add('!insertmacro AppWrapRequirePath "$INSTDIR" 16');$installLines.Add('SetOutPath "$INSTDIR"')
   foreach($relative in $ascendingDirectories){$native=Assert-ArtifactNsisRelative $relative;$installLines.Add('!insertmacro AppWrapRequireRelative "'+$native+'" 16 '+$native.Length);$installLines.Add('CreateDirectory "$INSTDIR\'+$native+'"')}
   foreach($relative in $deletePaths){
    $native=Assert-ArtifactNsisRelative $relative;$parent=[IO.Path]::GetDirectoryName($native);$leaf=[IO.Path]::GetFileName($native)
    $parentTarget=if($parent){'$INSTDIR\'+$parent}else{'$INSTDIR'}
    $installLines.Add('!insertmacro AppWrapRequirePath "'+$parentTarget+'" 16')
    $installLines.Add('SetOutPath "'+$parentTarget+'"')
    $installLines.Add('!insertmacro AppWrapRequireRelative "'+$native+'" 0 '+$native.Length)
    $installLines.Add('File "/oname='+$leaf+'" "${PAYLOAD}\'+$native+'"')
   }
   $installPath=Join-Path $PrivateDirectory 'install-list.nsh';$stream=[IO.FileStream]::new($installPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);$writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false),4096,$true)
   try{foreach($line in $installLines){$writer.WriteLine($line);if($stream.Position -gt 32MB){throw 'Generated install include exceeds 32 MiB.'}};$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose();$stream.Dispose()}
   $installStream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($installPath,$false),[IO.FileAccess]::Read)
   try{$installHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($installStream))}finally{$installStream.Dispose()}
   $inputs=@{schemaVersion=1;status='PreparedNotCompiled';payload=$FinalPayload;payloadManifestSha256=$manifestHash;guard=$guardPath;guardSha256=$guardHash;guardSourceSha256=$guardProvenance.sourceSha256;guardProvenanceSha256=$files[$guardProvenanceRelative].sha256;guardMode='root-relative exact AppWrap.exe + AppWrap.Cli.exe';installList=$installPath;installListSha256=$installHash;uninstallList=$listPath;uninstallListSha256=$listHash;uninstallFileCount=$deletePaths.Count;uninstallDirectoryCount=$directories.Count;compileDefines=@{VERSION=$Version;FILEVERSION=$FileVersion;PAYLOAD=$FinalPayload;GUARD=$guardPath;INSTALL_LIST=$installPath;UNINSTALL_LIST=$listPath};requiredNextInput='Explicit verified NSIS executable and new OUTFILE; verify payload/list identities before compiling.';upgradeObsoleteTrackedFiles='Retained unless a separate exact prior-manifest cleanup is explicitly reviewed; no wildcard/history inference.'}
   $privateRecord=Join-Path $PrivateDirectory 'setup-compile-inputs.json';$stream=[IO.FileStream]::new($privateRecord,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);$writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false))
   try{$writer.Write(($inputs|ConvertTo-Json -Depth 7));$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}
   return $inputs
  }finally{$privateGuard.Dispose()}
 }finally{$manifestStream.Dispose()}
}
function Expand-ArtifactSourceArchive([string]$Archive,[string]$Target,[string]$Expected){
 $null=[IO.Directory]::CreateDirectory($Target);$targetLock=[AppWrapArtifactIO]::Open($Target,$true)
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Archive,$false),[IO.FileAccess]::Read)
 try{if([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) -ne $Expected){throw 'The exact opened archive bytes do not match the reviewed SHA-256.'};$stream.Position=0;$zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Read,$false)}catch{$stream.Dispose();throw}
 try{
  [long]$total=0
  if($zip.Entries.Count -gt 100000){throw 'ZIP total directory/file entry budget exceeded.'}
  foreach($entry in $zip.Entries){
   if($entry.FullName.EndsWith('/')){continue}
   $output=Assert-ArtifactLocalPath (Join-Path $Target $entry.FullName)
   if(-not $output.StartsWith($Target+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Source ZIP entry escaped capture.'}
   $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($output))
   $writer=[IO.FileStream]::new($output,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None);$reader=$entry.Open()
   try{
    $buffer=[byte[]]::new(65536);[long]$copied=0
    while(($count=$reader.Read($buffer,0,$buffer.Length)) -gt 0){$copied+=$count;$total+=$count;if($copied -gt 4GB -or $total -gt 8GB){throw 'Source ZIP exceeds extraction budgets.'};$writer.Write($buffer,0,$count)}
    if($copied -ne $entry.Length){throw 'Source ZIP entry changed length.'}
   }finally{$reader.Dispose();$writer.Dispose()}
  }
 }finally{$zip.Dispose();$targetLock.Dispose()}
}
function Assert-ReviewedSourceArchive([string]$Archive,[string]$Expected,[string]$Manifest,[string]$Repository){
 $Archive=Assert-ArtifactLocalPath $Archive;$Manifest=Assert-ArtifactLocalPath $Manifest
 if((Get-Item -LiteralPath $Manifest).Length -gt 32MB){throw 'Source manifest exceeds 32 MiB.'}
 $data=[IO.File]::ReadAllText($Manifest)|ConvertFrom-Json
 if($data.schemaVersion -ne 1 -or @($data.files).Count -gt 100000){throw 'Unsupported source manifest.'}
 $expectedFiles=@{}
 foreach($file in $data.files){if($file.path -match '(^/|\\|:|(^|/)[.][.]?(/|$)|[ .](/|$))' -or $file.sha256 -notmatch '^[A-Fa-f0-9]{64}$' -or $expectedFiles.ContainsKey($file.path)){throw 'Unsafe/duplicate source manifest entry.'};$expectedFiles[$file.path]=$file}
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Archive,$false),[IO.FileAccess]::Read)
 try{if([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) -ne $Expected){throw 'The exact opened archive bytes do not match the reviewed SHA-256.'};$stream.Position=0;$zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Read,$false)}catch{$stream.Dispose();throw}
 try{
  $seen=@{};[long]$total=0
  if($zip.Entries.Count -gt 100000){throw 'ZIP total directory/file entry budget exceeded.'}
  foreach($entry in $zip.Entries){
   if($entry.FullName.EndsWith('/')){continue};$name=$entry.FullName
   if(-not $expectedFiles.ContainsKey($name) -or $seen.ContainsKey($name)){throw "Unexpected/duplicate ZIP entry: $name"}
   $total+=$entry.Length;if($entry.Length -gt 4GB -or $total -gt 8GB){throw 'Source archive exceeds byte budgets.'}
   $reader=$entry.Open();$hasher=[Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
   try{
    $buffer=[byte[]]::new(65536);[long]$readBytes=0
    while(($read=$reader.Read($buffer,0,$buffer.Length)) -gt 0){$readBytes+=$read;if($readBytes -gt $entry.Length -or $readBytes -gt 4GB){throw 'ZIP expanded bytes exceeded declared limits.'};$hasher.AppendData($buffer,0,$read)}
    $hash=[Convert]::ToHexString($hasher.GetHashAndReset());if($readBytes -ne $entry.Length){throw 'ZIP entry length mismatch.'}
   }finally{$reader.Dispose();$hasher.Dispose()}
   if($hash -ne $expectedFiles[$name].sha256 -or $entry.Length -ne $expectedFiles[$name].bytes){throw "ZIP manifest mismatch: $name"};$seen[$name]=$true
   $local=Join-Path $Repository $name
   if(($name -match '^(AppWrap\.[^/]+/|docs/|tools/|native/|tests/|third_party/)' -or $name -in @('Directory.Build.props','global.json','LICENSE','THIRD-PARTY-NOTICES.md')) -and $name -notmatch '^AppWrap[.][^/]+/(bin|obj)/'){
    if(-not [IO.File]::Exists($local)){throw "Reviewed ZIP retains a source/tool file deleted from the current checkout: $name"}
    $null=Assert-ArtifactLocalPath $local;if((Get-FileHash -LiteralPath $local -Algorithm SHA256).Hash -ne $hash){throw "Reviewed source differs from build checkout: $name"}
   }
  }
  if($seen.Count -ne $expectedFiles.Count){throw 'ZIP omits source manifest entries.'}
  foreach($backend in @('innosetup','portableapps','pal','engines','sources')){
   foreach($file in Get-ArtifactFiles (Join-Path $Repository "third_party/$backend") $false){
    $relative=[IO.Path]::GetRelativePath($Repository,$file.FullName).Replace('\','/')
    if($relative -match '^third_party/[^/]+/(Data|cache|logs|Temp)/'){continue}
    if(-not $seen.ContainsKey($relative)){throw "Reviewed ZIP omits prepared backend inventory: $relative"}
   }
  }
  foreach($required in @('LICENSE','THIRD-PARTY-NOTICES.md','Directory.Build.props','global.json','native/AppWrapCliShim.c','native/UpgradeGuard/UpgradeGuard.cpp','AppWrap.Core/AppWrap.Core.csproj','AppWrap.Build/AppWrap.Build.csproj','AppWrap.Gui/AppWrap.Gui.csproj')){if(-not $seen.ContainsKey($required)){throw "Full source ZIP missing: $required"}}
  foreach($folder in @('AppWrap.Core','AppWrap.Build','AppWrap.Generators','AppWrap.Imaging','AppWrap.Cli','AppWrap.Gui','AppWrap.Tests','docs','tools','native','tests')){
   foreach($file in Get-ArtifactFiles (Join-Path $Repository $folder) $true){
    $relative=[IO.Path]::GetRelativePath($Repository,$file.FullName).Replace('\','/');if($relative -match '/(bin|obj|Data|cache|outputs|artifacts)/'){continue}
    if($file.Extension -in @('.cs','.csproj','.xaml','.c','.cpp','.h','.rc','.cmd','.ps1','.nsi','.nsh','.json','.md','.patch','.ico','.manifest') -and -not $seen.ContainsKey($relative)){throw "Reviewed source ZIP incomplete: $relative"}
   }
  }
 }finally{$zip.Dispose()}
}
if($LoadFunctionsOnly){return}
if(-not $IsWindows){throw 'PowerShell 7 on Windows is required.'}
$repository=Assert-ArtifactLocalPath ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..')))
$Destination=Assert-NewArtifactDirectory $Destination $repository
if(-not $EvidenceDirectory){$EvidenceDirectory=$Destination+'.build-evidence'}
$EvidenceDirectory=Assert-NewArtifactDirectory $EvidenceDirectory $repository
if(Test-ArtifactOverlap $Destination $EvidenceDirectory){throw 'Distribution and private evidence must have separate paths.'}
if(-not $PackageCache){$PackageCache=if($env:NUGET_PACKAGES){$env:NUGET_PACKAGES}else{Join-Path $env:USERPROFILE '.nuget/packages'}}
$PackageCache=Assert-ArtifactLocalPath $PackageCache
if(-not [IO.Directory]::Exists($PackageCache)){throw 'An existing offline NuGet cache is required; no network fallback.'}
if((Test-ArtifactOverlap $Destination $PackageCache) -or (Test-ArtifactOverlap $EvidenceDirectory $PackageCache)){throw 'Artifact/evidence paths must not overlap the developer package cache.'}
if(-not $ToolkitRoot){$ToolkitRoot=Join-Path (Split-Path $repository -Parent) 'DevTools'}
$version=Get-ArtifactVersion $repository;$fileVersion=Get-ArtifactFileVersion $version
Initialize-ArtifactFileIO
$parentLock=$null;$evidenceParentLock=$null;$prior=@{}
$work=Join-Path $EvidenceDirectory 'work';$stage=Join-Path $work 'distribution'
$script:ArtifactCopyBytes=0L;$script:ArtifactCopyCount=0;$script:ArtifactInventoryEntries=0
try{
 $parentLock=[AppWrapArtifactIO]::Open([IO.Path]::GetDirectoryName($Destination),$true)
 $evidenceParentLock=[AppWrapArtifactIO]::Open([IO.Path]::GetDirectoryName($EvidenceDirectory),$true)
 $null=[IO.Directory]::CreateDirectory($EvidenceDirectory);$null=[IO.Directory]::CreateDirectory($work)
 $owner=[Guid]::NewGuid().ToString('N');$marker=Join-Path $work '.appwrap-publish-owner';[IO.File]::WriteAllText($marker,$owner)
 $null=[IO.Directory]::CreateDirectory($stage)
 $capturedInputs=Join-Path $work 'reviewed-inputs';$null=[IO.Directory]::CreateDirectory($capturedInputs)
 $capturedArchive=Join-Path $capturedInputs 'source.zip';$capturedManifest=Join-Path $capturedInputs 'source-manifest.json'
 Copy-ArtifactFile $SourceArchive $capturedArchive;Copy-ArtifactFile $SourceArchiveManifest $capturedManifest
 Assert-ReviewedSourceArchive $capturedArchive $SourceArchiveSha256 $capturedManifest $repository
 $buildRepository=Join-Path $work 'reviewed-source'
 Expand-ArtifactSourceArchive $capturedArchive $buildRepository $SourceArchiveSha256
 Assert-ReviewedSourceArchive $capturedArchive $SourceArchiveSha256 $capturedManifest $buildRepository
 if((Get-ArtifactVersion $buildRepository) -ne $version){throw 'Captured source version differs from reviewed checkout.'}
 foreach($pin in @(
  @{path='third_party/innosetup/ISCC.exe';hash='E0F9F1DC32032650C6629F6DEE41EB6D20BA140E4E3C07C25D8A24F9BA781644'},
  @{path='third_party/pal/App/NSIS/makensis.exe';hash='47CD625D2D90F0CFDFF411BA18C39C88AB7E9B28730FC81E5E14ED66EAD6FB21'},
  @{path='third_party/portableapps/App/installer/PortableApps.comInstaller.nsi';hash='99899863B0AAD9F6856650A96CF102B8D0BD9197E5D15882BCF7E1EC8B103EAF'}
 )){if((Get-FileHash -LiteralPath (Join-Path $buildRepository $pin.path) -Algorithm SHA256).Hash -ne $pin.hash){throw "Captured pinned backend identity mismatch: $($pin.path)"}}
 $guardProvenance=[IO.File]::ReadAllText((Join-Path $buildRepository 'native/UpgradeGuard/provenance.json'))|ConvertFrom-Json
 if((Get-FileHash -LiteralPath (Join-Path $buildRepository 'native/UpgradeGuard/AppWrap.UpgradeGuard.exe') -Algorithm SHA256).Hash -ne $guardProvenance.binarySha256 -or
    (Get-FileHash -LiteralPath (Join-Path $buildRepository 'native/UpgradeGuard/UpgradeGuard.cpp') -Algorithm SHA256).Hash -ne $guardProvenance.sourceSha256){throw 'Native UpgradeGuard binary/source provenance is stale; rebuild and review it before source archive assembly.'}
 $prior=Set-ArtifactOfflineEnvironment (Join-Path $work 'sdk-home') $PackageCache
 $emptyFeed=Join-Path $work 'empty-feed';$null=[IO.Directory]::CreateDirectory($emptyFeed)
 $config=Join-Path $work 'NuGet.Config';Write-ArtifactNuGetConfig $config @($emptyFeed)
 $dotnet=(Get-Command dotnet.exe -CommandType Application -ErrorAction Stop).Source;$project=Join-Path $buildRepository 'AppWrap.Gui/AppWrap.Gui.csproj';$artifacts=Join-Path $work 'artifacts'
 $properties=@('-p:NuGetAudit=false','-p:UseArtifactsOutput=true',"-p:ArtifactsPath=$artifacts")
 $null=Invoke-ArtifactCommand $dotnet @('--version') $buildRepository $EvidenceDirectory 'sdk-version' $ToolkitRoot
 $null=Invoke-ArtifactCommand $dotnet (@('restore',$project,'--configfile',$config,'--packages',$PackageCache,'-r','win-x64','-p:SelfContained=true')+$properties) $buildRepository $EvidenceDirectory 'restore-offline' $ToolkitRoot
 $null=Invoke-ArtifactCommand $dotnet (@('publish',$project,'-c','Release','-r','win-x64','--self-contained','true','--no-restore','-p:PublishSingleFile=true','-p:IncludeNativeLibrariesForSelfExtract=false','-o',$stage)+$properties) $buildRepository $EvidenceDirectory 'publish-offline' $ToolkitRoot
 if(-not [IO.File]::Exists((Join-Path $stage 'AppWrap.exe'))){throw 'Publish did not produce AppWrap.exe.'}
 Copy-ArtifactFile (Join-Path $buildRepository 'native/AppWrap.Cli.exe') (Join-Path $stage 'AppWrap.Cli.exe')
 foreach($backend in @('innosetup','portableapps','pal','engines')){Copy-ArtifactTree (Join-Path $buildRepository "third_party/$backend") (Join-Path $stage "third_party/$backend")}
 foreach($file in @('README.md','LICENSE','THIRD-PARTY-NOTICES.md','SOURCE-AVAILABILITY.md')){Copy-ArtifactFile (Join-Path $buildRepository $file) (Join-Path $stage $file)}
 foreach($folder in @('docs','tools','native')){Copy-ArtifactTree (Join-Path $buildRepository $folder) (Join-Path $stage $folder) 0 $true}
 $sdkPackages=Join-Path $stage 'sdk/packages';$null=[IO.Directory]::CreateDirectory($sdkPackages)
 foreach($module in @('Core','Generators','Imaging','Build')){
  $moduleProject=Join-Path $buildRepository "AppWrap.$module/AppWrap.$module.csproj"
  $null=Invoke-ArtifactCommand $dotnet (@('pack',$moduleProject,'-c','Release','--no-restore','-o',$sdkPackages)+$properties) $buildRepository $EvidenceDirectory "pack-$module" $ToolkitRoot
  if(-not [IO.File]::Exists((Join-Path $sdkPackages "AppWrap.$module.$version.nupkg"))){throw "Missing dynamic-version SDK package: AppWrap.$module.$version.nupkg"}
 }
 $runtimeVersions=@{}
 foreach($assetFile in Get-ChildItem -LiteralPath $artifacts -Filter project.assets.json -File -Recurse){
  $asset=[IO.File]::ReadAllText($assetFile.FullName)|ConvertFrom-Json
  foreach($framework in $asset.project.frameworks.PSObject.Properties.Value){
   foreach($download in $framework.downloadDependencies){
    if($download.name -match '^Microsoft[.](NETCore|WindowsDesktop)[.]App[.]Runtime[.]win-x64$'){
     $runtimeKey=$download.name.ToLowerInvariant();$range=[string]$download.version
     if($range -notmatch '^\[([^,\]]+)(?:,\s*\1)?\]$'){throw "Runtime download dependency is not an exact pinned version: $range"}
     $runtimeVersion=$Matches[1]
     if($runtimeVersions.ContainsKey($runtimeKey) -and $runtimeVersions[$runtimeKey] -ne $runtimeVersion){throw "Conflicting runtime pin: $runtimeKey"};$runtimeVersions[$runtimeKey]=$runtimeVersion
    }
   }
  }
  foreach($library in $asset.libraries.PSObject.Properties.Name){if($library -match '^(Microsoft\.(?:NETCore|WindowsDesktop)\.App\.Runtime\.win-x64)/(.+)$'){$runtimeKey=$Matches[1].ToLowerInvariant();$runtimeVersion=$Matches[2];if($runtimeVersions.ContainsKey($runtimeKey) -and $runtimeVersions[$runtimeKey] -ne $runtimeVersion){throw "Conflicting resolved runtime pack versions: $runtimeKey"};$runtimeVersions[$runtimeKey]=$runtimeVersion}}
 }
 foreach($runtime in @('microsoft.netcore.app.runtime.win-x64','microsoft.windowsdesktop.app.runtime.win-x64')){
  if(-not $runtimeVersions.ContainsKey($runtime)){throw "Exact resolved runtime pack version missing: $runtime"}
  $licenseTarget=Join-Path $stage "licenses/$runtime";$null=[IO.Directory]::CreateDirectory($licenseTarget);$found=0
  foreach($name in @('LICENSE','LICENSE.TXT','THIRD-PARTY-NOTICES.TXT')){$candidate=Join-Path $PackageCache "$runtime/$($runtimeVersions[$runtime])/$name";if([IO.File]::Exists($candidate)){Copy-ArtifactFile $candidate (Join-Path $licenseTarget $name);$found++}}
  if($found -eq 0){throw "Exact runtime license missing: $runtime/$($runtimeVersions[$runtime])"}
 }
 $sourceTarget=Join-Path $stage 'source';$null=[IO.Directory]::CreateDirectory($sourceTarget)
 Copy-ArtifactFile $capturedArchive (Join-Path $sourceTarget "AppWrap-$version-source.zip");Copy-ArtifactFile $capturedManifest (Join-Path $sourceTarget 'source-manifest.json')
 $files=@(Get-ArtifactFiles $stage|ForEach-Object{[pscustomobject]@{path=[IO.Path]::GetRelativePath($stage,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}})
 $directories=@(Get-ArtifactDirectories $stage|ForEach-Object{[IO.Path]::GetRelativePath($stage,$_).Replace('\','/')}|Sort-Object)
 @{schemaVersion=2;platform='win-x64';version=$version;fileVersion=$fileVersion;directories=$directories;setupCompileDefines=@{VERSION=$version;FILEVERSION=$fileVersion};sourceArchiveSha256=$SourceArchiveSha256;runtimePacks=$runtimeVersions;offlineBuild=$true;files=$files}|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $stage 'manifest.json')
 Assert-ReviewedSourceArchive (Join-Path $sourceTarget "AppWrap-$version-source.zip") $SourceArchiveSha256 (Join-Path $sourceTarget 'source-manifest.json') $repository
 $setupInputs=Write-ArtifactUninstallInputs $stage (Join-Path $stage 'manifest.json') (Join-Path $EvidenceDirectory 'setup-compile-inputs') $Destination $version $fileVersion
 $null=Assert-NewArtifactDirectory $Destination $repository;[IO.Directory]::Move($stage,$Destination)
 @{status='Assembled';version=$version;destination=$Destination;privateEvidence=$EvidenceDirectory;setupCompileInputs=(Join-Path $EvidenceDirectory 'setup-compile-inputs/setup-compile-inputs.json');uninstallListSha256=$setupInputs.uninstallListSha256;bytes=($files|Measure-Object bytes -Sum).Sum;sourceArchiveSha256=$SourceArchiveSha256}|ConvertTo-Json -Depth 5|Set-Content -LiteralPath (Join-Path $EvidenceDirectory 'result.json')
 Write-Output "Assembled: $Destination`nPrivate build evidence: $EvidenceDirectory"
}catch{
 $primaryFailure=$_
 try{if([IO.Directory]::Exists($EvidenceDirectory)){@{status='Failed';error=$primaryFailure.Exception.Message;retainedWorkspace=$work;destination=$Destination}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $EvidenceDirectory 'result.json')}}catch{}
 throw $primaryFailure
}finally{
 Restore-ArtifactEnvironment $prior;if($parentLock){$parentLock.Dispose()};if($evidenceParentLock){$evidenceParentLock.Dispose()}
 # Explicit evidence/work retention supports audit/recovery; developer state is never copied into the distribution.
}
