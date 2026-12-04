#requires -Version 7.5
$ErrorActionPreference='Stop'
$qualificationRepository=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $qualificationRepository 'tools/Publish-AppWrap.ps1') -LoadFunctionsOnly
Initialize-ArtifactFileIO
$script:QualificationLocks=[Collections.Generic.List[IDisposable]]::new()
function Close-QualificationLocks { foreach($item in $script:QualificationLocks){try{$item.Dispose()}catch{try{[Console]::Error.WriteLine('Secondary read-lock disposal warning: '+$_.Exception.Message)}catch{}}};$script:QualificationLocks.Clear() }
function Read-QualificationBytes([string]$Path,[string]$Sha256,[long]$Maximum=33554432){
 $null=Assert-ArtifactLocalPath $Path
 if($Sha256-notmatch'^[A-Fa-f0-9]{64}$'){throw 'Expected SHA256 required.'}
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Path,$false),[IO.FileAccess]::Read)
 try{if($stream.Length-gt$Maximum){throw 'Reviewed input byte budget exceeded.'};$hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream));if($hash-ne$Sha256){throw 'Reviewed input hash changed.'};$stream.Position=0;$bytes=[byte[]]::new([int]$stream.Length);$stream.ReadExactly($bytes);$script:QualificationLocks.Add($stream);return ,$bytes}catch{$stream.Dispose();throw}
}
function Get-QualificationHash([string]$Path){
 $null=Assert-ArtifactLocalPath $Path
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Path,$false),[IO.FileAccess]::Read)
 try{if($stream.Length-gt4GB){throw 'Reviewed member exceeds4GiB.'};$hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream));$script:QualificationLocks.Add($stream);return $hash}catch{$stream.Dispose();throw}
}
function Write-QualificationBytes([string]$Path,[byte[]]$Bytes){
 $null=Assert-ArtifactLocalPath $Path
 $stream=[IO.FileStream]::new($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
 try{$stream.Write($Bytes);$stream.Flush($true)}finally{$stream.Dispose()}
}
function Write-QualificationJson([string]$Path,$Value){Write-QualificationBytes $Path ([Text.UTF8Encoding]::new($false).GetBytes(($Value|ConvertTo-Json -Depth 30)))}
function Read-QualificationJson([string]$Path,[string]$Sha){return ([Text.UTF8Encoding]::new($false,$true).GetString((Read-QualificationBytes $Path $Sha))|ConvertFrom-Json -DateKind String -Depth 40)}
function Assert-QualificationKeys($Object,[string[]]$Names){
 $actual=@($Object.PSObject.Properties.Name);if(@(Compare-Object $actual $Names).Count){throw 'Unexpected/missing configuration fields.'}
}
function Assert-QualificationReference($Reference){Assert-QualificationKeys $Reference @('path','sha256');$null=Assert-ArtifactLocalPath $Reference.path;if($Reference.sha256-notmatch'^[A-Fa-f0-9]{64}$'){throw 'Reference pin required.'}}
function Get-QualificationPresence([string]$Path){
 try{[void][IO.File]::GetAttributes($Path);return $true}catch [IO.FileNotFoundException]{return $false}catch [IO.DirectoryNotFoundException]{return $false}
}
function Get-QualificationProtectedFileHash([string]$Path){
 $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Path,$false),[IO.FileAccess]::Read)
 try{if($stream.Length-gt4MB){throw 'Protected shortcut budget exceeded.'};return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))}finally{$stream.Dispose()}
}
function Get-QualificationShortcutSemantic([string]$Path){
 $null=Assert-ArtifactLocalPath $Path
 $shell=New-Object -ComObject WScript.Shell;$link=$null
 try{$link=$shell.CreateShortcut($Path);return [ordered]@{target=$link.TargetPath;arguments=$link.Arguments;workingDirectory=$link.WorkingDirectory;iconLocation=$link.IconLocation;description=$link.Description;hotkey=$link.Hotkey;windowStyle=$link.WindowStyle}}
 finally{if($link){[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($link)};[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell)}
}
function Get-QualificationProtectedState {
 # Hash exact existing values/types/names with lengths; never persist values or shortcut bytes.
 $result=[Collections.Generic.List[object]]::new()
 foreach($view in @([Microsoft.Win32.RegistryView]::Registry32,[Microsoft.Win32.RegistryView]::Registry64)){
  foreach($name in @('Software\AppWrap','Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap')){
   $hive=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,$view)
   try{$key=$hive.OpenSubKey($name);if(-not$key){$result.Add(@{kind='Registry';view=$view.ToString();name=$name;present=$false;status='Read'});continue}
    try{
     $memory=[IO.MemoryStream]::new();$writer=[IO.BinaryWriter]::new($memory,[Text.UTF8Encoding]::new($false),$true)
     try{
      $names=@($key.GetValueNames()|Sort-Object -CaseSensitive);$subkeys=@($key.GetSubKeyNames()|Sort-Object -CaseSensitive)
      if($names.Count-gt256-or$subkeys.Count-gt256){throw 'Protected registry budget exceeded.'}
      foreach($valueName in $names){$kind=$key.GetValueKind($valueName).ToString();$value=$key.GetValue($valueName,$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames);$encoded=[Text.UTF8Encoding]::new($false).GetBytes(($value|ConvertTo-Json -Compress -Depth 4));if($encoded.Length-gt1MB){throw 'Protected registry value budget exceeded.'};$writer.Write($valueName);$writer.Write($kind);$writer.Write($encoded.Length);$writer.Write($encoded);if($memory.Length-gt4MB){throw 'Protected registry aggregate budget exceeded.'}}
      foreach($child in $subkeys){$writer.Write($child)};$writer.Flush();$hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($memory.ToArray()))
      $result.Add(@{kind='Registry';view=$view.ToString();name=$name;present=$true;status='Read';valueCount=$names.Count;valueKinds=@($names|ForEach-Object{$key.GetValueKind($_).ToString()}|Sort-Object -Unique);subkeyCount=$subkeys.Count;sha256=$hash;coverage='Exactkeyvalues+childnames; does not recursively read unrelated child contents'})
     }finally{$writer.Dispose();$memory.Dispose()}
    }finally{$key.Dispose()}
   }finally{$hive.Dispose()}
  }
 }
 $programs=[Environment]::GetFolderPath('Programs');$desktop=[Environment]::GetFolderPath('DesktopDirectory')
 foreach($path in @((Join-Path $programs 'AppWrap'),(Join-Path $programs 'AppWrap/AppWrap.lnk'),(Join-Path $programs 'AppWrap/Uninstall AppWrap.lnk'),(Join-Path $desktop 'AppWrap.lnk'))){
  $null=Assert-ArtifactLocalPath $path
  if([IO.File]::Exists($path)){$result.Add(@{kind='Shortcut';path=$path;present=$true;sha256=(Get-QualificationProtectedFileHash $path);status='Read'})}elseif([IO.Directory]::Exists($path)){$result.Add(@{kind='Directory';path=$path;present=$true;status='Read'})}else{if(Get-QualificationPresence $path){throw 'Protected path exists but type/access unknown.'};$result.Add(@{kind='Path';path=$path;present=$false;status='Read'})}
 }
 return ,@($result)
}
function Read-ShippingConfiguration([string]$Path,[string]$Sha){
 $c=Read-QualificationJson $Path $Sha
 Assert-QualificationKeys $c @('schemaVersion','mode','runId','evidenceRoot','ownedRoot','setup','setupSource','setupInputs','payloadManifest','compiler','compileRecord','expectedRegistryViews')
 if($c.schemaVersion-ne1-or$c.mode-cne'ShippingFresh'-or$c.runId-notmatch'^[a-f0-9]{32}$'){throw 'Only explicit schema1 ShippingFresh mode is implemented; no fallback/namespace transform.'}
 foreach($name in @('setup','setupSource','setupInputs','payloadManifest','compiler','compileRecord')){Assert-QualificationReference $c.$name}
 foreach($path in @($c.evidenceRoot,$c.ownedRoot)){$canonical=Assert-ArtifactLocalPath $path;if($path-ine$canonical-or$path.IndexOfAny([char[]]'$%!";`')-ge0-or$path.Length-gt180){throw 'Short canonical regular paths without script-expansion characters required.'}}
 if((Split-Path -Leaf $c.ownedRoot)-cne('AWQ'+$c.runId.Substring(0,12))){throw 'New short owned root must visibly bind AWQ+12hexRunId.'}
 if((Split-Path -Leaf $c.evidenceRoot)-cne('self-setup-shipping-'+$c.runId)){throw 'Evidence root must visibly bind this run.'}
 $reserved=Get-ShippingReservedPaths
 foreach($protected in @($reserved.default,$reserved.menu,$reserved.desktop)){if(Test-ArtifactOverlap $c.ownedRoot $protected){throw 'New owned root overlaps a reserved real-user AppWrap path.'}}
 if(Test-ArtifactOverlap $c.evidenceRoot $c.ownedRoot){throw 'Evidence/install roots overlap.'}
 if(Test-ArtifactOverlap $c.ownedRoot $qualificationRepository){throw 'Install root overlaps source checkout.'}
 $views=@($c.expectedRegistryViews)
 if($views.Count-lt1-or$views.Count-gt2-or@($views|Sort-Object -Unique).Count-ne$views.Count-or@($views|Where-Object{$_-notin@('Registry32','Registry64')}).Count){throw 'Explicit expected registry-view policy required.'}
 return $c
}
function Get-ShippingReservedPaths {
 $programs=[Environment]::GetFolderPath('Programs');$default=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs/AppWrap'
 return @{menu=(Join-Path $programs 'AppWrap');appLink=(Join-Path $programs 'AppWrap/AppWrap.lnk');uninstallLink=(Join-Path $programs 'AppWrap/Uninstall AppWrap.lnk');desktop=(Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'AppWrap.lnk');default=$default;defaultData=(Join-Path $default 'Data')}
}
function Assert-ShippingReservedAbsent {
 $r=Get-ShippingReservedPaths
 foreach($path in @($r.desktop,$r.default,$r.defaultData)){$null=Assert-ArtifactLocalPath $path;if(Get-QualificationPresence $path){throw 'Reserved default/Desktop user path appeared; stop/preserve, never adopt or sweep.'}}
}
function Assert-ShippingFreshAbsent($Config){
 Assert-ShippingReservedAbsent
 $r=Get-ShippingReservedPaths
 foreach($path in @($Config.ownedRoot,$r.menu,$r.appLink,$r.uninstallLink)){$null=Assert-ArtifactLocalPath $path;if(Get-QualificationPresence $path){throw 'Pre-existing test/global object blocks ShippingFresh; no adoption or cleanup.'}}
 foreach($view in @([Microsoft.Win32.RegistryView]::Registry32,[Microsoft.Win32.RegistryView]::Registry64)){$h=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,$view);try{foreach($name in @('Software\AppWrap','Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap')){$k=$h.OpenSubKey($name);if($k){$k.Dispose();throw 'Generic AppWrap namespace is occupied/unknown; stop without touching it.'}}}finally{$h.Dispose()}}
}
function Get-ShippingEphemeralHash([string]$Path){
 $null=Assert-ArtifactLocalPath $Path;$stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($Path,$false),[IO.FileAccess]::Read)
 try{if($stream.Length-gt4GB){throw 'File exceeds4GiB.'};return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))}finally{$stream.Dispose()}
}
function Test-ShippingInputs($Config){
 $source=[Text.UTF8Encoding]::new($false,$true).GetString((Read-QualificationBytes $Config.setupSource.path $Config.setupSource.sha256))
 foreach($literal in @('InstallDirRegKey HKCU "Software\AppWrap" "InstallDir"','WriteRegStr HKCU "Software\AppWrap" "InstallDir" "$INSTDIR"','ReadRegStr $R8 HKCU "Software\AppWrap" "InstallDir"','StrCmpS $R8 $R9 aw_install_memory_done')){if(-not$source.Contains($literal)){throw 'Pinned original shipping source does not have the approved directory-memory contract.'}}
 if((Get-QualificationHash $Config.setup.path)-ne$Config.setup.sha256){throw 'Exact shipping artifact changed.'}
 $inputs=Read-QualificationJson $Config.setupInputs.path $Config.setupInputs.sha256
 $manifest=Read-QualificationJson $Config.payloadManifest.path $Config.payloadManifest.sha256
 $compile=Read-QualificationJson $Config.compileRecord.path $Config.compileRecord.sha256
 if($inputs.schemaVersion-ne1-or$inputs.payloadManifestSha256-ne$Config.payloadManifest.sha256-or$manifest.schemaVersion-ne2-or$compile.schemaVersion-ne1-or$compile.status-cne'CompiledOriginalShippingSource'-or$compile.namespaceMode-cne'ShippingFresh'-or$compile.actualExitCode-ne0-or$compile.sourceTransformed-ne$false-or$compile.sourceSha256-ne$Config.setupSource.sha256-or$compile.setupSha256-ne$Config.setup.sha256-or$compile.setupInputsSha256-ne$Config.setupInputs.sha256-or$compile.compilerSha256-ne$Config.compiler.sha256-or$compile.payloadManifestSha256-ne$Config.payloadManifest.sha256){throw 'Exact source/artifact/compile/payload correspondence receipt differs.'}
 if((Get-QualificationHash $Config.compiler.path)-ne$Config.compiler.sha256){throw 'Compiler identity changed.'}
 $payload=Assert-ArtifactLocalPath $inputs.payload
 if($Config.payloadManifest.path-ine(Join-Path $payload 'manifest.json')-or@($manifest.files).Count-gt10000){throw 'Exact bounded schema2 distribution inventory required.'}
 foreach($path in @($payload,(Split-Path -Parent $Config.setup.path),(Split-Path -Parent $Config.setupSource.path),(Split-Path -Parent $Config.setupInputs.path),(Split-Path -Parent $Config.compiler.path))) {if(Test-ArtifactOverlap $Config.ownedRoot $path){throw 'Owned install root overlaps reviewed inputs/tools.'}}
 foreach($pair in @(@($inputs.installList,$inputs.installListSha256),@($inputs.uninstallList,$inputs.uninstallListSha256),@($inputs.guard,$inputs.guardSha256))){if((Get-QualificationHash $pair[0])-ne$pair[1]){throw 'Reviewed compiler include/guard changed.'}}
 if($compile.installListSha256-ne$inputs.installListSha256-or$compile.uninstallListSha256-ne$inputs.uninstallListSha256-or$compile.guardSha256-ne$inputs.guardSha256){throw 'Compile recipe list/guard identity mismatch.'}
 $map=@{};$bytes=0L;$custom=Join-Path $Config.ownedRoot 'Custom'
 foreach($f in $manifest.files){$null=Assert-ArtifactNsisRelative $f.path;if($map.ContainsKey($f.path)-or$f.sha256-notmatch'^[A-Fa-f0-9]{64}$'){throw 'Invalid/duplicate payload inventory.'};if((Join-Path $custom $f.path).Length-gt240){throw 'Custom installed path exceeds native guard240 limit.'};$map[$f.path]=$f;$bytes+=[long]$f.bytes}
 if($bytes-gt8GB){throw 'Payload exceeds8GiB.'}
 $directoryMap=@{}
 if($null-eq$manifest.directories-or@($manifest.directories).Count-gt10000){throw 'Bounded schema2 directory inventory required.'}
 foreach($directory in $manifest.directories){$null=Assert-ArtifactNsisRelative $directory;if($directoryMap.ContainsKey($directory)){throw 'Duplicate payload directory.'};$directoryMap[$directory]=$true}
 $payloadDirectories=@(Get-ArtifactDirectories $payload)
 if($payloadDirectories.Count-ne$directoryMap.Count){throw 'Payload directory closure changed.'}
 foreach($directory in $payloadDirectories){if(-not$directoryMap.ContainsKey([IO.Path]::GetRelativePath($payload,$directory).Replace('\','/'))){throw 'Unlisted payload directory.'}}
 $actual=@(Get-ArtifactFiles $payload);if($actual.Count-ne$map.Count+1){throw 'Reviewed payload closure changed.'}
 foreach($f in $actual){$rel=[IO.Path]::GetRelativePath($payload,$f.FullName).Replace('\','/');if($rel-eq'manifest.json'){continue};if(-not$map.ContainsKey($rel)-or$f.Length-ne$map[$rel].bytes-or(Get-QualificationHash $f.FullName)-ne$map[$rel].sha256){throw 'Unlisted/changed payload member.'}}
 foreach($required in @('AppWrap.exe','AppWrap.Cli.exe','native/UpgradeGuard/AppWrap.UpgradeGuard.exe','native/UpgradeGuard/UpgradeGuard.cpp')){if(-not$map.ContainsKey($required)){throw 'Required exact receiving application/native guard source missing.'}}
 if($map['native/UpgradeGuard/AppWrap.UpgradeGuard.exe'].sha256-ne$inputs.guardSha256-or$map['native/UpgradeGuard/UpgradeGuard.cpp'].sha256-ne$inputs.guardSourceSha256){throw 'Guard source/binary pair differs from distribution.'}
 $map['manifest.json']=[pscustomobject]@{path='manifest.json';sha256=$Config.payloadManifest.sha256;bytes=(Get-Item -LiteralPath $Config.payloadManifest.path).Length}
 return @{inputs=$inputs;manifest=$manifest;directories=$directoryMap;files=$map;custom=$custom;payload=$payload;version=$inputs.compileDefines.VERSION}
}
function Read-ShippingShortcut([string]$Path,[string]$Target){
 if(-not(Get-QualificationPresence $Path)){throw 'Expected owned shortcut absent.'};$null=Assert-ArtifactLocalPath $Path
 $shell=New-Object -ComObject WScript.Shell;$link=$null
 try{$link=$shell.CreateShortcut($Path);if($link.TargetPath-ine$Target-or$link.Arguments-ne''){throw 'Owned shortcut target/arguments changed; never follow it.'};return @{path=$Path;target=$Target;arguments='';semantic=(Get-QualificationShortcutSemantic $Path);sha256=(Get-ShippingEphemeralHash $Path)}}finally{if($link){[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($link)};[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell)}
}
function Get-ShippingReinstallFingerprint($State){
 $links=@{};foreach($link in $State.links){
  $semantic=[ordered]@{};foreach($key in $link.semantic.Keys){$semantic[$key]=$link.semantic[$key]}
  if([IO.Path]::GetFileName($link.path)-ceq'Uninstall AppWrap.lnk'-and[StringComparer]::OrdinalIgnoreCase.Equals([string]$semantic.target,[string]$link.target)){$semantic.target=$link.target}
  $links[$link.path]=$semantic
 }
 $records=@(foreach($item in $State.registryAndShortcutFingerprint){
  $record=[ordered]@{}
  foreach($name in @($item.Keys|Sort-Object)){if($item.kind-eq'Shortcut'-and$name-eq'sha256'){continue};$record[$name]=$item[$name]}
  if($item.kind-eq'Shortcut'){if(-not$links.ContainsKey($item.path)){throw 'Missing exact shortcut semantics.'};$record.semantic=$links[$item.path]}
  $record
 })
 return ($records|ConvertTo-Json -Depth 15 -Compress)
}
function Assert-ShippingExactRegistry($Key,[hashtable]$Expected){
 # A fingerprint does not grant ownership of unknown values or child keys.
 # Count before enumerating: only1/9 shipping values and zero children are eligible.
 if($Key.ValueCount-ne$Expected.Count-or$Key.SubKeyCount-ne0){throw 'Unknown registry values/children or incomplete registry coverage; preserve and stop.'}
 $allowed=[Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
 foreach($name in $Expected.Keys){[void]$allowed.Add($name)}
 $names=@($Key.GetValueNames())
 if($names.Count-ne$Expected.Count){throw 'Registry value membership changed during validation.'}
 foreach($name in $names){
  if(-not$allowed.Contains($name)){throw 'Non-shipping registry value name; never adopt/delete foreign state.'}
  $entry=$Expected[$name];$kind=$Key.GetValueKind($name)
  if($kind-ne$entry.kind){throw 'Registry value type differs from exact shipping schema.'}
  $value=$Key.GetValue($name,$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
  if($kind-eq[Microsoft.Win32.RegistryValueKind]::String){if($value-isnot[string]-or$value-cne$entry.value){throw 'Registry string differs from exact owned shipping value.'}}
  elseif($kind-eq[Microsoft.Win32.RegistryValueKind]::DWord){if($value-isnot[int]-or$value-ne$entry.value){throw 'Registry DWORD differs from exact shipping value.'}}
  else{throw 'Unsupported/non-shipping registry type.'}
 }
 if($Key.ValueCount-ne$Expected.Count-or$Key.SubKeyCount-ne0){throw 'Registry membership changed while validating; stop without adoption.'}
}
function Assert-ShippingInstalled($Config,$Inputs,[hashtable]$Extras){
 Assert-ShippingReservedAbsent
 $custom=$Inputs.custom;$null=Assert-ArtifactLocalPath $custom
 $expectedDirectories=@{};foreach($directory in $Inputs.directories.Keys){$expectedDirectories[$directory]=$true}
 foreach($relative in $Extras.Keys){$parent=[IO.Path]::GetDirectoryName($relative.Replace('/','\'));while($parent){$expectedDirectories[$parent.Replace('\','/')]=$true;$parent=[IO.Path]::GetDirectoryName($parent)}}
 $directories=@(Get-ArtifactDirectories $custom)
 if($directories.Count-ne$expectedDirectories.Count){throw 'Unexpected/missing installed directory; preserve changed state.'}
 foreach($directory in $directories){if(-not$expectedDirectories.ContainsKey([IO.Path]::GetRelativePath($custom,$directory).Replace('\','/'))){throw 'Foreign installed directory appeared; preserve and stop.'}}
 $actual=@(Get-ArtifactFiles $custom)
 if($actual.Count-ne$Inputs.files.Count+1+$Extras.Count){throw 'Installed closure contains missing/foreign files; preserve ambiguous state.'}
 foreach($f in $actual){$rel=[IO.Path]::GetRelativePath($custom,$f.FullName).Replace('\','/');if($rel-eq'Uninstall.exe'){continue};$expected=if($Extras.ContainsKey($rel)){$Extras[$rel]}elseif($Inputs.files.ContainsKey($rel)){$Inputs.files[$rel].sha256}else{throw 'Untracked unexpected installed file; stop.'};if((Get-ShippingEphemeralHash $f.FullName)-ne$expected){throw 'Installed payload/sentinel hash differs.'}}
 $uninstaller=Join-Path $custom 'Uninstall.exe';if(-not(Get-QualificationPresence $uninstaller)){throw 'Owned uninstaller missing.'}
 foreach($viewName in @('Registry32','Registry64')){$view=[Enum]::Parse([Microsoft.Win32.RegistryView],$viewName);$h=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,$view)
  try{
   $settings=$h.OpenSubKey('Software\AppWrap');$uninstall=$h.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap')
   try{
    $expectedView=$viewName-in@($Config.expectedRegistryViews)
    if(-not$expectedView){if($settings-or$uninstall){throw 'Unexpected generic registry-view state.'};continue}
    if(-not$settings-or-not$uninstall){throw 'Expected generic registration missing.'}
    $string=[Microsoft.Win32.RegistryValueKind]::String;$dword=[Microsoft.Win32.RegistryValueKind]::DWord
    Assert-ShippingExactRegistry $settings @{InstallDir=@{kind=$string;value=$custom}}
    Assert-ShippingExactRegistry $uninstall @{
     DisplayName=@{kind=$string;value='AppWrap'};DisplayVersion=@{kind=$string;value=$Inputs.version};Publisher=@{kind=$string;value='SeanShaffer88'}
     DisplayIcon=@{kind=$string;value=(Join-Path $custom 'AppWrap.exe')};InstallLocation=@{kind=$string;value=$custom}
     UninstallString=@{kind=$string;value=('"'+$uninstaller+'"')};QuietUninstallString=@{kind=$string;value=('"'+$uninstaller+'" /S')}
     NoModify=@{kind=$dword;value=1};NoRepair=@{kind=$dword;value=1}
    }
   }finally{if($settings){$settings.Dispose()};if($uninstall){$uninstall.Dispose()}}
  }finally{$h.Dispose()}
 }
 $reserved=Get-ShippingReservedPaths
 $links=@((Read-ShippingShortcut $reserved.appLink (Join-Path $custom 'AppWrap.exe')),(Read-ShippingShortcut $reserved.uninstallLink $uninstaller))
 $menuFiles=@(Get-ChildItem -LiteralPath $reserved.menu -Force);if($menuFiles.Count-ne2){throw 'Unexpected user/foreign StartMenu entry; preserve and stop.'}
 return @{namespace='OriginalShippingAppWrap';custom=$custom;uninstaller=$uninstaller;uninstallerSha256=(Get-ShippingEphemeralHash $uninstaller);links=$links;registryAndShortcutFingerprint=(Get-QualificationProtectedState);reservedDefaultDesktopAbsent=$true}
}
function Assert-ShippingRemoved($Config,$Inputs,[hashtable]$Extras){
 Assert-ShippingReservedAbsent
 foreach($rel in @($Inputs.files.Keys)+@('Uninstall.exe')){if(Get-QualificationPresence (Join-Path $Inputs.custom $rel)){throw 'Required shipped file/uninstaller retained; removal incomplete.'}}
 foreach($rel in $Extras.Keys){if((Get-ShippingEphemeralHash (Join-Path $Inputs.custom $rel))-ne$Extras[$rel]){throw 'Owned Data/untracked sentinel was not preserved.'}}
 $retainedDirectories=@{};foreach($relative in $Extras.Keys){$parent=[IO.Path]::GetDirectoryName($relative.Replace('/','\'));while($parent){$retainedDirectories[$parent.Replace('\','/')]=$true;$parent=[IO.Path]::GetDirectoryName($parent)}}
 $directories=@(Get-ArtifactDirectories $Inputs.custom)
 if($directories.Count-ne$retainedDirectories.Count){throw 'Unexpected directory retained after uninstall; no complete scoped removal claim.'}
 foreach($directory in $directories){if(-not$retainedDirectories.ContainsKey([IO.Path]::GetRelativePath($Inputs.custom,$directory).Replace('\','/'))){throw 'Unverified directory remains after uninstall.'}}
 $remaining=@(Get-ArtifactFiles $Inputs.custom);if($remaining.Count-ne$Extras.Count){throw 'Unexpected remaining files after uninstall; not a full-cleanup pass.'}
 foreach($view in @([Microsoft.Win32.RegistryView]::Registry32,[Microsoft.Win32.RegistryView]::Registry64)){$h=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,$view);try{foreach($name in @('Software\AppWrap','Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap')){$k=$h.OpenSubKey($name);if($k){$k.Dispose();throw 'Owned generic registry key retained.'}}}finally{$h.Dispose()}}
 $reserved=Get-ShippingReservedPaths;foreach($path in @($reserved.menu,$reserved.appLink,$reserved.uninstallLink)){if(Get-QualificationPresence $path){throw 'Owned StartMenu path retained/foreign addition; do not sweep.'}}
 return @{status='OwnedPayloadAndRegistrationRemovedWithSentinelsPreserved';customRootIntentionallyRetained=$Inputs.custom;remainingFileCount=$remaining.Count;retainedPaths=@($Extras.Keys|ForEach-Object{Join-Path $Inputs.custom $_});reservedDefaultDesktopAbsent=$true}
}
