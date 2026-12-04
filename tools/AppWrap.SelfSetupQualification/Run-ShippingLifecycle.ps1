#requires -Version 7.5
param(
 [Parameter(Mandatory)][ValidateSet('ShippingFresh')][string]$Mode,
 [Parameter(Mandatory)][string]$Configuration,
 [Parameter(Mandatory)][string]$ConfigurationSha256,
 [Parameter(Mandatory)][string]$DriverManifest,
 [Parameter(Mandatory)][string]$DriverManifestSha256,
 [Parameter(Mandatory)][string]$Approval,
 [Parameter(Mandatory)][string]$ApprovalSha256,
 [Parameter(Mandatory)][switch]$TrustedOwned
)
$ErrorActionPreference='Stop'
if(-not$TrustedOwned){throw 'Explicit trusted-owned acknowledgement required.'}
# Bootstrap only this fixed reviewed source closure; no arbitrary script/module member loading.
$bootstrapLocks=[Collections.Generic.List[IDisposable]]::new()
function Lock-BootstrapFile([string]$Path,[string]$Hash){
 if(-not[IO.Path]::IsPathFullyQualified($Path)-or$Path.StartsWith('\\')){throw 'Explicit local bootstrap path required.'}
 $full=[IO.Path]::GetFullPath($Path)
 if($full.Length-lt4-or$full[1]-ne':'-or$full.Substring(2).Contains(':')-or([IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))).DriveType-notin@([IO.DriveType]::Fixed,[IO.DriveType]::Removable)){throw 'Device/stream/network bootstrap path refused.'}
 for($part=$full;$part;$part=[IO.Path]::GetDirectoryName($part)){if(([IO.File]::GetAttributes($part)-band[IO.FileAttributes]::ReparsePoint)-ne0){throw 'Bootstrap source reparse path refused.'}}
 $stream=[IO.FileStream]::new($full,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
 try{if($stream.Length-gt4MB-or[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))-ne$Hash){throw 'Reviewed bootstrap source identity differs.'};$bootstrapLocks.Add($stream)}catch{$stream.Dispose();throw}
}
try{
if($DriverManifestSha256-notmatch'^[A-Fa-f0-9]{64}$'){throw 'Driver manifest pin required.'}
Lock-BootstrapFile $DriverManifest $DriverManifestSha256
$driver=Get-Content -LiteralPath $DriverManifest -Raw|ConvertFrom-Json -DateKind String
if($driver.schemaVersion-ne1-or@($driver.files).Count-ne4){throw 'Exact four-member driver manifest required.'}
$required=@('Common.ps1','OwnedJob.cs','Prepare-ShippingScope.ps1','Run-ShippingLifecycle.ps1');$seen=@{}
foreach($f in $driver.files){if($f.path-notin$required-or$seen.ContainsKey($f.path)-or$f.sha256-notmatch'^[A-Fa-f0-9]{64}$'){throw 'Unexpected/duplicate driver source.'};$seen[$f.path]=$true;Lock-BootstrapFile (Join-Path $PSScriptRoot $f.path) $f.sha256}
$publisher=Join-Path ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))) 'tools/Publish-AppWrap.ps1';Lock-BootstrapFile $publisher $driver.publisherSha256
. (Join-Path $PSScriptRoot 'Common.ps1')
$c=$null;$stage='ValidateInputs';$results=[Collections.Generic.List[object]]::new();$extras=@{};$started=$false
function Invoke-ShippingPhase([string]$Phase,[string]$Executable,[string]$ExpectedSha256,$Config,$Inputs){
 $phaseRoot=Join-Path $Config.evidenceRoot $Phase
 if(Get-QualificationPresence $phaseRoot){throw 'Phase evidence must be new; no replay of partly completed run.'};$null=[IO.Directory]::CreateDirectory($phaseRoot)
 Write-QualificationJson (Join-Path $phaseRoot 'started.json') @{phase=$Phase;executable=$Executable;sha256=(Get-ShippingEphemeralHash $Executable);customRoot=$Inputs.custom;rawArguments=if($Phase-eq'InstallCustom'){'/S /D='+$Inputs.custom}else{'/S'};optionalSandboxie=$false;finishLaunch=$false;ownTemp=(Join-Path $Config.ownedRoot 'ProcessTemp');timeoutSeconds=90;status='StartedNotCompleted'}
 if((Get-ShippingEphemeralHash $Executable)-ne$ExpectedSha256){throw 'Host action image changed before launch.'}
 $outcome=[SelfSetupOwnedJob]::Run($Executable,$Phase,$Inputs.custom,(Join-Path $Config.ownedRoot 'ProcessTemp'),$ExpectedSha256,90)
 Write-QualificationJson (Join-Path $phaseRoot 'outcome.json') @{phase=$Phase;outcome=$outcome;installerDetailPrintLog='Unavailable in silent NSIS build; native process/job and scoped state receipts retained';handoff='Complete only if owned jobActive0 and root joined; root exit alone insufficient'}
 if($outcome.TimedOut-or-not$outcome.LifetimeComplete-or$outcome.ExitCode-ne0){throw "Owned setup phase failed/incomplete: $Phase; retain operation/cleanup evidence."}
 return $outcome
}
try{
 $c=Read-ShippingConfiguration $Configuration $ConfigurationSha256
 $approvalRecord=Read-QualificationJson $Approval $ApprovalSha256
 if($approvalRecord.schemaVersion-ne1-or$approvalRecord.status-cne'ApprovedForShippingFresh'-or$approvalRecord.runId-cne$c.runId-or$approvalRecord.configurationSha256-ne$ConfigurationSha256-or$approvalRecord.driverManifestSha256-ne$DriverManifestSha256-or$approvalRecord.setupSha256-ne$c.setup.sha256-or$approvalRecord.shippingSourceSha256-ne$c.setupSource.sha256){throw 'Independent actual-config/source/closure approval receipt does not bind this exact run.'}
 $ownerPath=Join-Path $c.evidenceRoot 'ownership.json';$null=Assert-ArtifactLocalPath $ownerPath
 $owner=Get-Content -LiteralPath $ownerPath -Raw|ConvertFrom-Json -DateKind String
 if($owner.runId-cne$c.runId-or$owner.mode-cne'ShippingFresh'-or$owner.configurationSha256-ne$ConfigurationSha256-or$owner.createdBy-cne'Prepare-ShippingScope'){throw 'Preparation ownership receipt differs.'}
 foreach($file in @('result.json','failure.json','InstallCustom','Reinstall','Uninstall')){if(Get-QualificationPresence (Join-Path $c.evidenceRoot $file)){throw 'No retry/adoption of a completed or partial lifecycle; new reviewed configuration required.'}}
 $inputs=Test-ShippingInputs $c
 Assert-ShippingFreshAbsent $c
 Write-QualificationJson (Join-Path $c.evidenceRoot 'execution-before.json') @{mode='ShippingFresh';runId=$c.runId;observedUtc=[DateTime]::UtcNow.ToString('o');freshAllAbsent=$true;protectedFingerprint=(Get-QualificationProtectedState);setupSha256=$c.setup.sha256;sourceSha256=$c.setupSource.sha256;approvalSha256=$ApprovalSha256;driverManifestSha256=$DriverManifestSha256;crossVersionUpgrade=$false}
 $null=[IO.Directory]::CreateDirectory($c.ownedRoot)
 Write-QualificationJson (Join-Path $c.ownedRoot 'ownership.json') @{runId=$c.runId;mode='ShippingFresh';configurationSha256=$ConfigurationSha256;purpose='Explicit new test root; no old default adoption'}
 $null=[IO.Directory]::CreateDirectory((Join-Path $c.ownedRoot 'ProcessTemp'))
 if('SelfSetupOwnedJob'-as[type]){throw 'Fresh PowerShell child required; do not reuse a preloaded native runner type.'}
 Add-Type -Path (Join-Path $PSScriptRoot 'OwnedJob.cs')
 $started=$true;$stage='InstallCustom'
 $results.Add((Invoke-ShippingPhase 'InstallCustom' $c.setup.path $c.setup.sha256 $c $inputs))
 $state1=Assert-ShippingInstalled $c $inputs @{}
 Write-QualificationJson (Join-Path $c.evidenceRoot 'phase1-owned-state.json') $state1
 $stage='AddInertSentinels'
 $data=Join-Path $inputs.custom 'Data';$null=[IO.Directory]::CreateDirectory($data)
 $dataRel='Data/qualification-'+$c.runId+'.txt';$untrackedRel='qualification-untracked-'+$c.runId+'.txt'
 foreach($rel in @($dataRel,$untrackedRel)){$path=Join-Path $inputs.custom $rel;Write-QualificationBytes $path ([Text.UTF8Encoding]::new($false).GetBytes('Inert owned self-setup sentinel '+$c.runId));$extras[$rel]=Get-ShippingEphemeralHash $path}
 Write-QualificationJson (Join-Path $c.evidenceRoot 'sentinel-hashes.json') $extras
 $stage='ValidateBeforeReinstall'
 $before2=Assert-ShippingInstalled $c $inputs $extras
 if(($before2.registryAndShortcutFingerprint|ConvertTo-Json -Depth 15 -Compress)-cne($state1.registryAndShortcutFingerprint|ConvertTo-Json -Depth 15 -Compress)){throw 'Generic state changed after ownership receipt; stop without restoration.'}
 $stage='Reinstall'
 $results.Add((Invoke-ShippingPhase 'Reinstall' $c.setup.path $c.setup.sha256 $c $inputs))
 $state2=Assert-ShippingInstalled $c $inputs $extras
 if((Get-ShippingReinstallFingerprint $state2)-cne(Get-ShippingReinstallFingerprint $state1)-or$state2.uninstallerSha256-ne$state1.uninstallerSha256){throw 'Same-artifact reinstall changed phase1-bound registry/shortcut semantics or uninstaller; do not adopt it or uninstall.'}
 Write-QualificationJson (Join-Path $c.evidenceRoot 'phase2-owned-state.json') $state2
 $stage='ValidateBeforeUninstall'
 $before3=Assert-ShippingInstalled $c $inputs $extras
 if(($before3.registryAndShortcutFingerprint|ConvertTo-Json -Depth 15 -Compress)-cne($state2.registryAndShortcutFingerprint|ConvertTo-Json -Depth 15 -Compress)-or$before3.uninstallerSha256-ne$state2.uninstallerSha256){throw 'Owned registration/links/uninstaller changed before removal; preserve and stop.'}
 $stage='Uninstall'
 $results.Add((Invoke-ShippingPhase 'Uninstall' $state2.uninstaller $state2.uninstallerSha256 $c $inputs))
 $stage='VerifyRemoval'
 $removed=Assert-ShippingRemoved $c $inputs $extras
 $afterHash=Get-ShippingEphemeralHash $c.setup.path;if($afterHash-ne$c.setup.sha256){throw 'Host-executed original shipping artifact changed.'}
 Write-QualificationJson (Join-Path $c.evidenceRoot 'result.json') @{status='DeclaredShippingFreshLifecyclePassed';mode='ShippingFresh';runId=$c.runId;scenario='ReinstallAndRememberedDirectory';crossVersionUpgrade=$false;unmodifiedShippingSource=$true;hostExecutedArtifactSha256=$afterHash;customDirectoryRemembered=$true;reservedDefaultNeverAdopted=$true;outcomes=@($results);removal=$removed;retainedTestRoot=$c.ownedRoot;retainedSentinels=$extras;automaticCleanup='NotAttempted; intentionally preserved inert Data/untracked files and evidence';readbackFailureBranchRuntime='Unrun; source-checked only, no user registry ACL modification';wholeHostFootprint='NotMeasured; exact scoped keys/links/payload/default/Desktop checked'}
}catch{
 $primary=$_
 try{if($c-and(Get-QualificationPresence $c.evidenceRoot)){$cleanupWarnings=@();$chain=$primary.Exception;$depth=0;while($chain-and$depth-lt8){if($chain.Data.Contains('OwnedCleanupWarnings')){$cleanupWarnings+=@($chain.Data['OwnedCleanupWarnings'])};$chain=$chain.InnerException;$depth++};Write-QualificationJson (Join-Path $c.evidenceRoot 'failure.json') @{status='FailedOrIncomplete';stage=$stage;errorType=$primary.Exception.GetType().FullName;error=$primary.Exception.Message;hostStarted=$started;outcomes=@($results);retainedPaths=@($c.evidenceRoot,$c.ownedRoot);cleanupWarnings=$cleanupWarnings;cleanup='No registry/file restoration or deletion attempted; preserve ambiguous/new user changes';partialInstallPossible=$started;defaultRootNotOwned=$true}}}
 catch{$primary.Exception.Data['SecondaryEvidenceWriteFailure']=$_.Exception.Message;try{[Console]::Error.WriteLine('Secondary evidence write failure; original operation error preserved: '+$_.Exception.Message)}catch{}}
 [Runtime.ExceptionServices.ExceptionDispatchInfo]::Capture($primary.Exception).Throw()
 }finally{Close-QualificationLocks}
}finally{foreach($lock in $bootstrapLocks){try{$lock.Dispose()}catch{try{[Console]::Error.WriteLine('Secondary bootstrap-lock disposal warning: '+$_.Exception.Message)}catch{}}}}
