#requires -Version 7.0
<# Source-authored regression; run only after the root all-source gate. No installer execution.
   Creates and retains a new explicitly selected local fixture directory for inspection. #>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$RegressionRoot,[Parameter(Mandatory)][switch]$Execute)
if(-not $Execute){throw 'Explicit -Execute acknowledgement required after the all-source gate.'}
$requestedRoot=$RegressionRoot
. (Join-Path $PSScriptRoot '../../tools/Publish-AppWrap.ps1') -LoadFunctionsOnly
$RegressionRoot=Assert-NewArtifactDirectory $requestedRoot ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')))
Initialize-ArtifactFileIO
$script:ArtifactInventoryEntries=0;$script:ArtifactCopyBytes=0L;$script:ArtifactCopyCount=0
$null=[IO.Directory]::CreateDirectory($RegressionRoot)
function Assert-Case([bool]$Condition,[string]$Message){if(-not $Condition){throw $Message}}
function Expect-Refused([scriptblock]$Action,[string]$Message){$refused=$false;try{& $Action|Out-Null}catch{$refused=$true};Assert-Case $refused $Message}
function New-Payload([string]$Name){
 $payload=Join-Path $RegressionRoot $Name;$null=[IO.Directory]::CreateDirectory((Join-Path $payload 'docs/nested'));$null=[IO.Directory]::CreateDirectory((Join-Path $payload 'tools'))
 $null=[IO.Directory]::CreateDirectory((Join-Path $payload 'native/UpgradeGuard'))
 # Inert bytes model receipt binding only. They are never a usable/approved compiled guard.
 [IO.File]::WriteAllText((Join-Path $payload 'native/UpgradeGuard/AppWrap.UpgradeGuard.exe'),'inert guard fixture bytes')
 [IO.File]::WriteAllText((Join-Path $payload 'native/UpgradeGuard/UpgradeGuard.cpp'),'inert source fixture bytes')
 @{sourceSha256=(Get-FileHash -LiteralPath (Join-Path $payload 'native/UpgradeGuard/UpgradeGuard.cpp')).Hash;binarySha256=(Get-FileHash -LiteralPath (Join-Path $payload 'native/UpgradeGuard/AppWrap.UpgradeGuard.exe')).Hash}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $payload 'native/UpgradeGuard/provenance.json')
 foreach($relative in @('AppWrap.exe','docs/nested/guide.txt','tools/helper file.ps1')){[IO.File]::WriteAllText((Join-Path $payload $relative),'inert fixture bytes')}
 $files=@(Get-ArtifactFiles $payload|ForEach-Object{@{path=[IO.Path]::GetRelativePath($payload,$_.FullName).Replace('\','/');bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}})
 @{schemaVersion=2;files=$files;directories=@('docs','docs/nested','tools','native','native/UpgradeGuard')}|ConvertTo-Json -Depth 7|Set-Content -LiteralPath (Join-Path $payload 'manifest.json')
 return $payload
}
$payload=New-Payload 'valid-payload'
$result=Write-ArtifactUninstallInputs $payload (Join-Path $payload 'manifest.json') (Join-Path $RegressionRoot 'valid-inputs') (Join-Path $RegressionRoot 'final-payload') '0.3.0-beta.1' '0.3.0.0'
Assert-Case ($result.guardSha256 -eq (Get-FileHash -LiteralPath $result.guard).Hash -and $result.compileDefines.GUARD -eq $result.guard) 'Exact captured own-setup guard identity must be recorded.'
$install=[IO.File]::ReadAllText($result.installList);$uninstall=[IO.File]::ReadAllText($result.uninstallList)
Assert-Case ($result.compileDefines.INSTALL_LIST -eq $result.installList -and $result.compileDefines.UNINSTALL_LIST -eq $result.uninstallList) 'Exact private include paths must be recorded.'
Assert-Case ($result.installListSha256 -eq (Get-FileHash -LiteralPath $result.installList).Hash -and $result.uninstallListSha256 -eq (Get-FileHash -LiteralPath $result.uninstallList).Hash) 'Generated include hashes must match exact bytes.'
Assert-Case ($uninstall.Contains('Delete "$INSTDIR\docs\nested\guide.txt"') -and $uninstall.Contains('Delete "$INSTDIR\manifest.json"')) 'Exact shipped file removal is required.'
Assert-Case ($uninstall.IndexOf('RMDir "$INSTDIR\docs\nested"') -lt $uninstall.IndexOf('RMDir "$INSTDIR\docs"')) 'Directory removal must be deepest first.'
Assert-Case ($uninstall -notmatch '(?m)^\s*(Delete[^\r\n]*[*?]|RMDir\s+/r\b)') 'Uninstall must never include wildcard or recursive deletion.'
Assert-Case ($install.Contains('File "/oname=helper file.ps1" "${PAYLOAD}\tools\helper file.ps1"')) 'A space in a literal filename must remain quoted.'
Assert-Case ($install.IndexOf('AppWrapRequireRelative "docs\nested\guide.txt"') -lt $install.IndexOf('SetOutPath')) 'All exact targets must be preflighted before first mutation.'
Assert-Case ($install -notmatch '(?m)^\s*File\s+/r\b') 'Install must use exact source members.'
foreach($unsafe in @('Data/settings.json','docs/../escape','docs/$evil.txt','tools/*.dll','docs/bad`name','docs/CON.txt','docs/file:stream','docs/space ','docs/trailing.')){Expect-Refused {Assert-ArtifactNsisRelative $unsafe} "Unsafe path was accepted: $unsafe"}
Expect-Refused {Write-ArtifactUninstallInputs $payload (Join-Path $payload 'manifest.json') (Join-Path $RegressionRoot 'valid-inputs') (Join-Path $RegressionRoot 'final-payload') '0.3.0-beta.1' '0.3.0.0'} 'Existing private input destination must be rejected.'
$changed=New-Payload 'changed-payload';[IO.File]::WriteAllText((Join-Path $changed 'AppWrap.exe'),'modified bytes')
Expect-Refused {Write-ArtifactUninstallInputs $changed (Join-Path $changed 'manifest.json') (Join-Path $RegressionRoot 'changed-inputs') (Join-Path $RegressionRoot 'changed-final') '0.3.0-beta.1' '0.3.0.0'} 'Changed payload hash must be rejected.'
$extra=New-Payload 'extra-payload';[IO.File]::WriteAllText((Join-Path $extra 'docs/user-added.txt'),'unlisted')
Expect-Refused {Write-ArtifactUninstallInputs $extra (Join-Path $extra 'manifest.json') (Join-Path $RegressionRoot 'extra-inputs') (Join-Path $RegressionRoot 'extra-final') '0.3.0-beta.1' '0.3.0.0'} 'Unlisted shipped files must be rejected during preparation.'
$deleted=New-Payload 'deleted-payload';[IO.File]::Delete((Join-Path $deleted 'AppWrap.exe'))
Expect-Refused {Write-ArtifactUninstallInputs $deleted (Join-Path $deleted 'manifest.json') (Join-Path $RegressionRoot 'deleted-inputs') (Join-Path $RegressionRoot 'deleted-final') '0.3.0-beta.1' '0.3.0.0'} 'Deleted manifest members must be rejected.'

$stale=New-Payload 'stale-native-payload'
$provenancePath=Join-Path $stale 'native/UpgradeGuard/provenance.json';$provenance=[IO.File]::ReadAllText($provenancePath)|ConvertFrom-Json
$provenance.sourceSha256=('0'*64);$provenance|ConvertTo-Json|Set-Content -LiteralPath $provenancePath
$manifestPath=Join-Path $stale 'manifest.json';$manifest=[IO.File]::ReadAllText($manifestPath)|ConvertFrom-Json
$entry=$manifest.files|Where-Object path -eq 'native/UpgradeGuard/provenance.json';$entry.bytes=([IO.FileInfo]::new($provenancePath)).Length;$entry.sha256=(Get-FileHash -LiteralPath $provenancePath).Hash
$manifest|ConvertTo-Json -Depth 7|Set-Content -LiteralPath $manifestPath
Expect-Refused {Write-ArtifactUninstallInputs $stale $manifestPath (Join-Path $RegressionRoot 'stale-native-inputs') (Join-Path $RegressionRoot 'stale-native-final') '0.3.0-beta.1' '0.3.0.0'} 'Manifest-consistent stale native source/binary provenance must still be rejected.'

# Source contracts complement, but do not execute, the deferred actual GUI/CLI/NSIS cases.
$setupSource=[IO.File]::ReadAllText((Join-Path $PSScriptRoot '../../tools/AppWrap-Setup.nsi'))
Assert-Case ($setupSource.Contains('"$INSTDIR" "AppWrap.exe" "AppWrap.Cli.exe" root-relative')) 'Own upgrade must declare only the selected exact GUI and CLI paths.'
Assert-Case ($setupSource.IndexOf('Call AppWrapPrepareSelectedRoot') -lt $setupSource.IndexOf('!include "${INSTALL_LIST}"')) 'Graceful selected-root closure must precede payload mutation.'
Assert-Case ($setupSource.Contains('File "/oname=$PLUGINSDIR\AppWrap.UpgradeGuard.exe" "${GUARD}"')) 'The reviewed helper must be extracted outside the installed destination.'
Assert-Case ($setupSource.Contains('"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"') -and -not $setupSource.Contains("ExecWait 'powershell.exe")) 'Bootstrap must select the declared Windows interpreter by absolute path.'
Assert-Case ($setupSource.Contains('$$vendorInstaller=Join-Path -Path $$PSScriptRoot') -and -not $setupSource.Contains(('-FilePath ' + [char]39 + '$PLUGINSDIR')) -and -not $setupSource.Contains(('-LiteralPath ' + [char]39 + '$PLUGINSDIR')) -and -not $setupSource.Contains(('-OutFile ' + [char]39 + '$PLUGINSDIR'))) 'Runtime TEMP/user text must never be interpolated into PowerShell source.'

$bootstrap=$setupSource.Substring($setupSource.IndexOf('Function BootstrapSandboxie'),$setupSource.IndexOf('Function AppWrapPrepareSelectedRoot')-$setupSource.IndexOf('Function BootstrapSandboxie'))
Assert-Case ($bootstrap -match '(?s)ClearErrors\s+StrCpy \$R1 -1\s+ExecWait[^\r\n]+\r?\n\s+IfErrors aw_sbie_interpreter_failed\s+\$\{If\} \$R1 == 0') 'A launch failure must branch before any stale result can reach success.'
foreach($line in $bootstrap.Split([char]10)){
 if($line.TrimStart().StartsWith('FileWrite $9 ')){
  $after=$bootstrap.Substring($bootstrap.IndexOf($line)+$line.Length).TrimStart([char]13,[char]10,' ')
  Assert-Case ($after.StartsWith('IfErrors aw_sbie_script_close_failed')) 'Every bootstrap script write must be checked before execution.'
 }
}
Assert-Case ($bootstrap -match '(?s)FileOpen \$9[^\r\n]+\r?\n\s+IfErrors aw_sbie_script_failed' -and $bootstrap -match '(?s)FileClose \$9\s+IfErrors aw_sbie_script_failed') 'Bootstrap open and close errors must refuse execution.'
Assert-Case ($bootstrap.Contains('No script was executed.') -and $bootstrap.Contains('No child exit code was received.')) 'Distinct script creation and interpreter launch failures must remain explicit.'
Write-Output "Source-input regressions passed; runtime installer/GUI/CLI and apostrophe/shadow-interpreter cases remain unperformed. Evidence: $RegressionRoot"
