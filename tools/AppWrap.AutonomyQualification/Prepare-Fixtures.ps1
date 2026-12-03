#requires -Version 7.0
<#
.SYNOPSIS
Prepare original inert native/Inno/NSIS/MSI/ZIP fixture source in a NEW directory.
.DESCRIPTION
Does not compile or execute anything. Build-Prepared.ps1 requires separate reviewed source/tool pins.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination,[Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{32}$')][string]$RunId)
$ErrorActionPreference='Stop'
# Dot-sourced helper parameters share this scope; retain the explicitly bound fixture argument.
$fixtureImportDestination=$Destination
. (Join-Path $PSScriptRoot '../Publish-AppWrap.ps1') -LoadFunctionsOnly
$Destination=$fixtureImportDestination
$Destination=Assert-NewArtifactDirectory $Destination ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')))
$null=[IO.Directory]::CreateDirectory($Destination)
Initialize-ArtifactFileIO
function New-Text([string]$Name,[string]$Text){
 $path=Join-Path $Destination $Name
 $stream=[IO.FileStream]::new($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
 $writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false));try{$writer.Write($Text);$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}
}
$app='AWAutonomy'+$RunId.ToLowerInvariant()
Copy-ArtifactFile (Join-Path $PSScriptRoot 'Probe.cpp') (Join-Path $Destination 'Probe.cpp')
Copy-ArtifactFile (Join-Path $PSScriptRoot 'New-Msi.ps1') (Join-Path $Destination 'New-Msi.ps1')
New-Text 'FixtureIdentity.h' "#define FIXTURE_RUN_ID L`"$RunId`"`r`n#define FIXTURE_APP_NAME L`"$app`"`r`n"
New-Text 'Fixture.rc' (@'
#include <windows.h>
1 VERSIONINFO
FILEVERSION 1,0,0,0
PRODUCTVERSION 1,0,0,0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904b0"
  BEGIN
   VALUE "CompanyName", "AppWrap Original Qualification Fixture\0"
   VALUE "FileDescription", "@@APP@@\0"
   VALUE "ProductName", "@@APP@@\0"
   VALUE "FileVersion", "1.0.0.0\0"
   VALUE "ProductVersion", "1.0.0.0\0"
   VALUE "OriginalFilename", "@@APP@@.exe\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
'@).Replace('@@APP@@',$app)
New-Text 'resource.txt' "Original owned AppWrap fixture resource $RunId`n"
New-Text 'negative-writes.enabled' "Explicit negative fixture only $RunId`n"
New-Text 'fixture.iss' (@'
[Setup]
AppId=@@APP@@
AppName=@@APP@@
AppVersion=1.0.0
AppPublisher=AppWrap Original Qualification Fixture
DefaultDirName={localappdata}\Programs\@@APP@@
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
Uninstallable=no
OutputDir=.
OutputBaseFilename=fixture-inno
Compression=lzma2
[Files]
Source: "payload\bin\@@APP@@.exe"; DestDir: "{app}\bin"
Source: "payload\bin\resource.txt"; DestDir: "{app}\bin"
[Code]
function GetModuleHandle(lpModuleName: string): THandle;
 external 'GetModuleHandleW@kernel32.dll stdcall';
function InitializeSetup(): Boolean;
begin
 Result := GetModuleHandle('SbieDll.dll') <> 0;
end;
'@).Replace('@@APP@@',$app)
New-Text 'fixture.nsi' (@'
Unicode true
Name "@@APP@@"
OutFile "fixture-nsis.exe"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\@@APP@@"
SilentInstall silent
Section
 System::Call 'kernel32::GetModuleHandleW(w "SbieDll.dll") p.r0'
 IntCmp $0 0 refuse
 SetOutPath "$INSTDIR\bin"
 File "payload\bin\@@APP@@.exe"
 File "payload\bin\resource.txt"
 Goto done
 refuse:
 SetErrorLevel 4
 Abort
 done:
SectionEnd
'@).Replace('@@APP@@',$app)
New-Text 'recipe.json' (@{schemaVersion=1;exerciseArguments=@('--fixture-run',$RunId);launchExecutable="bin/$app.exe"}|ConvertTo-Json -Depth 4)
New-Text 'native-guide.md' ("# Original $app 1.0.0.0 native configuration`n`nAPPWRAP_AUTONOMY_CONFIG selects an absolute Data/settings/settings.ini file. The original guarded app writes General Theme, ShowTips and an incrementing LaunchCount there, preserving existing companions, and skips default Roaming/HKCU settings. Its same-executable child inherits this environment value and emits an owned TEMP receipt. Without this option, normal Roaming/HKCU app settings are used. This is original fixture documentation, not evidence of a successful run.`n")
$native=@{id=('original-native-'+$RunId);productName=$app;productVersion='1.0.0.0';documentationReference=(Join-Path $Destination 'native-guide.md');documentationSha256=(Get-FileHash -LiteralPath (Join-Path $Destination 'native-guide.md')).Hash;environment=@(@{name='APPWRAP_AUTONOMY_CONFIG';value='%PAL:DataDir%\settings\settings.ini'});arguments=@();expectedConfigPaths=@('settings/settings.ini')}
New-Text 'native-recipe.json' (@{schemaVersion=1;exerciseArguments=@('--fixture-run',$RunId);launchExecutable="bin/$app.exe";nativeOverride=$native}|ConvertTo-Json -Depth 8)
$ignored=@{};foreach($key in $native.Keys){$ignored[$key]=$native[$key]};$ignored.id='original-ignored-'+$RunId
$ignored.environment=@(@{name='APPWRAP_UNSUPPORTED_CONFIG';value='%PAL:DataDir%\settings\settings.ini'})
New-Text 'native-ignored-recipe.json' (@{schemaVersion=1;exerciseArguments=@('--fixture-run',$RunId);launchExecutable="bin/$app.exe";nativeOverride=$ignored}|ConvertTo-Json -Depth 8)
New-Text 'fixture.json' (@{schemaVersion=1;runId=$RunId;appName=$app;version='1.0.0';exe="bin/$app.exe";hostWritesForbidden=$true;boxNamePattern='AW_[29hex]';sourceOnly=$true;positiveDefault=$true;negativeArchive='fixture-negative.zip';negativeMarker='bin/negative-writes.enabled';nativeRecipe='native-recipe.json';nativeConfig='Data/settings/settings.ini'}|ConvertTo-Json)
$files=@(Get-ArtifactFiles $Destination|ForEach-Object{@{path=[IO.Path]::GetRelativePath($Destination,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}})
New-Text 'source-manifest.json' (@{schemaVersion=1;status='PreparedNotCompiledOrExecuted';files=$files}|ConvertTo-Json -Depth 5)
@{status='PreparedNotCompiledOrExecuted';root=$Destination;manifestSha256=(Get-FileHash (Join-Path $Destination 'source-manifest.json')).Hash}|ConvertTo-Json
