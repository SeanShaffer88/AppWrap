#requires -Version 7.0
<# .SYNOPSIS Prepare unique lifecycle fixture source/configuration only. Does not compile/run any fixture or installer. #>
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
$fixtureRequestedDestination=$Destination
$repository=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $repository 'tools/Publish-AppWrap.ps1') -LoadFunctionsOnly
$runRoot=Assert-NewArtifactDirectory $fixtureRequestedDestination $repository
if($runRoot.Length -gt 1000 -or $runRoot.IndexOfAny([char[]]'%!') -ge 0){throw 'Use fixture paths without command expansion characters.'}
$runId=[Guid]::NewGuid().ToString('N')
$appName='AppWrapLifecycle-'+$runId
$letters= -join @($appName.ToCharArray()|Where-Object{[char]::IsAsciiLetterOrDigit($_)})
if($letters.Length -gt 50){$letters=$letters.Substring(0,50)}
$safeId=$letters+'-'+[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($appName))).Substring(0,12)
$standardRoot=Join-Path $env:LOCALAPPDATA "Programs/$safeId"
$packageId=$safeId.Replace('-','')+'Portable'
$exeName='AwProbe'+$runId.Substring(0,12)+'.exe'
$uninstallKey="Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap-$safeId`_is1"
$desktopShortcut=Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) ($appName+'.lnk')
$startMenuShortcut=Join-Path ([Environment]::GetFolderPath('Programs')) ($appName+'.lnk')
foreach($path in @($standardRoot,$desktopShortcut,$startMenuShortcut)){if(Test-Path -LiteralPath $path){throw 'A chosen lifecycle identity already exists; select a new run.'};$null=Assert-ArtifactLocalPath $path}
foreach($view in @([Microsoft.Win32.RegistryView]::Registry32,[Microsoft.Win32.RegistryView]::Registry64)){
 $hive=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,$view)
 try{$key=$hive.OpenSubKey($uninstallKey);if($key){$key.Dispose();throw 'The exact lifecycle uninstall identity already exists; choose a new run.'}}finally{$hive.Dispose()}
}
$null=[IO.Directory]::CreateDirectory($runRoot)
foreach($folder in @('native','evidence','artifacts','portable-parent','relocated-parent','unrelated','build/v1','build/v2','v1-source/bin','v2-source/bin')){$null=[IO.Directory]::CreateDirectory((Join-Path $runRoot $folder))}
foreach($file in @('Probe.cpp','Probe.rc','Build-PreparedNative.ps1')){[IO.File]::Copy((Join-Path $PSScriptRoot $file),(Join-Path $runRoot "native/$file"),$false)}
function ConvertTo-FixtureCppLiteral([string]$Text){return $Text.Replace('\','\\').Replace('"','\"')}
foreach($version in @('v1','v2')){
 $number=if($version -eq 'v1'){1}else{2}
 $config="#pragma once`r`ninline constexpr wchar_t kRunRoot[] = L`"$(ConvertTo-FixtureCppLiteral $runRoot)`";`r`ninline constexpr wchar_t kStandardRoot[] = L`"$(ConvertTo-FixtureCppLiteral $standardRoot)`";`r`ninline constexpr wchar_t kRunId[] = L`"$runId`";`r`ninline constexpr wchar_t kFixtureVersion[] = L`"$version`";`r`ninline constexpr wchar_t kWindowClass[] = L`"AppWrapFixture-$runId`";`r`ninline constexpr wchar_t kWindowTitle[] = L`"$appName $version owned fixture`";`r`n"
 [IO.File]::WriteAllText((Join-Path $runRoot "build/$version/Config.h"),$config,[Text.UTF8Encoding]::new($false))
 [IO.File]::WriteAllText((Join-Path $runRoot "build/$version/Version.rcinc"),"#define FIXTURE_VERSION_COMMA $number,0,0,0`r`n#define FIXTURE_VERSION_TEXT `"$number.0.0.0\0`"`r`n#define FIXTURE_PRODUCT_NAME `"$appName\0`"`r`n",[Text.UTF8Encoding]::new($false))
 [IO.File]::WriteAllText((Join-Path $runRoot "$version-source/resource-root.txt"),"$version-root`n",[Text.UTF8Encoding]::new($false))
 [IO.File]::WriteAllText((Join-Path $runRoot "$version-source/bin/resource-sibling.txt"),"$version-sibling`n",[Text.UTF8Encoding]::new($false))
 $rsp=@('/nologo','/utf-8','/std:c++20','/W4','/WX','/O2','/MT','/EHsc','/GS','/DUNICODE','/D_UNICODE',('/I"'+(Join-Path $runRoot "build/$version")+'"'),('"'+(Join-Path $runRoot 'native/Probe.cpp')+'"'),('"'+(Join-Path $runRoot "build/$version/Probe.res")+'"'),('/Fo"'+(Join-Path $runRoot "build/$version/Probe.obj")+'"'),('/Fe"'+(Join-Path $runRoot "$version-source/bin/$exeName")+'"'),'/link','/SUBSYSTEM:WINDOWS','/DYNAMICBASE','/NXCOMPAT','user32.lib','shell32.lib','bcrypt.lib')
 [IO.File]::WriteAllLines((Join-Path $runRoot "build/$version/probe.rsp"),$rsp,[Text.UTF8Encoding]::new($false))
}
[IO.File]::WriteAllText((Join-Path $runRoot 'v1-source/obsolete-v1.txt'),'Tracked only in v1. Observe its actual upgrade behavior; do not assume deletion.')
$identity=[ordered]@{schemaVersion=1;runId=$runId;runRoot=$runRoot;appName=$appName;exeName=$exeName;mainExecutable="bin/$exeName";standardSafeId=$safeId;standardAppId="AppWrap-$safeId";standardRoot=$standardRoot;standardUninstallKey=$uninstallKey;packageAppId=$packageId;portableParent=(Join-Path $runRoot 'portable-parent');portableRoot=(Join-Path $runRoot "portable-parent/$packageId");desktopShortcut=$desktopShortcut;startMenuShortcut=$startMenuShortcut;allowedWriteRoots=@($runRoot,$standardRoot);settingsStandard=(Join-Path $runRoot 'standard-user-data/fixture-user-settings.txt');settingsPortableRelative='Data/fixture-user-settings.txt';msvcVersion='14.44.35207';windowsSdkVersion='10.0.26100.0';phase='PreparedSourceOnly';buildExitCodes=$null;runtimeResults=$null}
$identity|ConvertTo-Json -Depth 6|Set-Content -LiteralPath (Join-Path $runRoot 'identity.json')
$sourceHashes=@(@(Get-ChildItem -LiteralPath (Join-Path $runRoot 'native'),(Join-Path $runRoot 'build'),(Join-Path $runRoot 'v1-source'),(Join-Path $runRoot 'v2-source') -File -Recurse;Get-Item -LiteralPath (Join-Path $runRoot 'identity.json'))|ForEach-Object{[pscustomobject]@{path=[IO.Path]::GetRelativePath($runRoot,$_.FullName).Replace('\','/');sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}})
@{schemaVersion=1;files=$sourceHashes}|ConvertTo-Json -Depth 5|Set-Content -LiteralPath (Join-Path $runRoot 'reviewed-source-manifest.json')
$reviewedManifestHash=(Get-FileHash -LiteralPath (Join-Path $runRoot 'reviewed-source-manifest.json') -Algorithm SHA256).Hash
$artifactPaths=@{standardV1=(Join-Path $runRoot "artifacts/$appName-1.0-Setup.exe");portableV1=(Join-Path $runRoot "artifacts/$appName-Portable-1.0.paf.exe");standardV2=(Join-Path $runRoot "artifacts/$appName-2.0-Setup.exe");portableV2=(Join-Path $runRoot "artifacts/$appName-Portable-2.0.paf.exe")}
$sequence=@(
 @{phase='Build';status='NotRun';script=(Join-Path $runRoot 'native/Build-PreparedNative.ps1');arguments=@('-RunRoot',$runRoot,'-ReviewedManifestSha256',$reviewedManifestHash,'-Execute')},
 @{phase='BuildPackages';status='NotRun';interface='Actual AppWrap public shared build plan';v1Source=(Join-Path $runRoot 'v1-source');v2Source=(Join-Path $runRoot 'v2-source');mainExecutable=$identity.mainExecutable;appName=$appName;outputs=$artifactPaths;v1Version='1.0';v2Version='2.0';requireBothShortcuts=$true},
 @{phase='StandardFresh';status='NotRun';installer=$artifactPaths.standardV1;destination=$standardRoot;setupArguments=@('/VERYSILENT','/SUPPRESSMSGBOXES','/SP-','/NORESTART',('/LOG='+ (Join-Path $runRoot 'evidence/standard-v1-install.log')))},
 @{phase='StandardHoldAndUpgrade';status='NotRun';upgradeInstaller=$artifactPaths.standardV2;executable=(Join-Path $standardRoot $identity.mainExecutable);arguments=@('--hold','--hold-seconds=180','--standard','argument with spaces','embedded "quotes"');requireExactPidCreationAndImage=$true},
 @{phase='StandardUninstall';status='NotRun';exactUninstaller='Read exact owned installed uninstaller path, never execute a registry command string';arguments=@('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART');retainUserMarkerEvidence=$true},
 @{phase='PortableFresh';status='NotRun';installer=$artifactPaths.portableV1;installerArguments=@(('/DESTINATION='+$identity.portableParent+'\'));interactive=$true;destination=$identity.portableRoot},
 @{phase='PortableHoldUpgrade';status='NotRun';upgradeInstaller=$artifactPaths.portableV2;launcher=(Join-Path $identity.portableRoot ($packageId+'.exe'));arguments=@('--hold','--hold-seconds=180','--portable','argument with spaces','embedded "quotes"');requireShimAndPayloadClosure=$true},
 @{phase='PortableRefusal';status='NotRun';arguments=@('--hold','--refuse-close','--hold-seconds=180','--portable');expected='Upgrade refusal before mutation; exact retained hashes/data'},
 @{phase='UnrelatedSameName';status='NotRun';newRoot=(Join-Path $runRoot 'unrelated');expected='Same filename outside exact owned installed image must not be closed by upgrade'},
 @{phase='RelocationAndRemoval';status='NotRun';newParent=(Join-Path $runRoot 'relocated-parent');expected='Closed package relocation, retained Data, then explicit owned directory removal; no fictional portable uninstaller'},
 @{phase='InteractiveChoicesAndBranding';status='NotRun';expected='Use separate newly prepared identity; inspect actual startup/website defaults, embedded icons and rendered artwork'}
)
@{schemaVersion=1;identity='identity.json';allExecutionDeferred=$true;steps=$sequence}|ConvertTo-Json -Depth 9|Set-Content -LiteralPath (Join-Path $runRoot 'run-sequence.json')
Write-Output "Prepared source/configuration only: $runRoot`nReview identity.json and reviewed-source-manifest.json before any compilation."
