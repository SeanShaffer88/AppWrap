#requires -Version 7.5
param([Parameter(Mandatory)][string]$Configuration,[Parameter(Mandatory)][string]$ConfigurationSha256)
. (Join-Path $PSScriptRoot 'Common.ps1')
$ownedEvidence=$null
try{
 $c=Read-ShippingConfiguration $Configuration $ConfigurationSha256
 Assert-ShippingFreshAbsent $c
 $inputs=Test-ShippingInputs $c
 if(Get-QualificationPresence $c.evidenceRoot){throw 'Preparation evidence root must be new.'}
 $null=[IO.Directory]::CreateDirectory($c.evidenceRoot);$ownedEvidence=$c.evidenceRoot
 Write-QualificationJson (Join-Path $ownedEvidence 'ownership.json') @{schemaVersion=1;mode='ShippingFresh';runId=$c.runId;configurationSha256=$ConfigurationSha256;createdBy='Prepare-ShippingScope';ownedInstallRootCreated=$false}
 Write-QualificationJson (Join-Path $ownedEvidence 'prepared-scope.json') @{schemaVersion=1;status='PreparedNotExecuted';mode='ShippingFresh';runId=$c.runId;configuration=$Configuration;configurationSha256=$ConfigurationSha256;setupSha256=$c.setup.sha256;shippingSourceSha256=$c.setupSource.sha256;payloadManifestSha256=$c.payloadManifest.sha256;guardSha256=$inputs.inputs.guardSha256;customRoot=$inputs.custom;ownedTemp=(Join-Path $c.ownedRoot 'ProcessTemp');reservedDefault=(Get-ShippingReservedPaths).default;reservedDefaultIsNotOwned=$true;freshAllAbsent=$true;protectedFingerprint=(Get-QualificationProtectedState);scenario='SameArtifactReinstallAndRememberedDirectory';crossVersionUpgrade=$false;hostExecuted=$false;requiresNext='Independent C2 actual configuration/fresh-scope/driver-source approval receipt before Run-ShippingLifecycle.'}
 Write-Output ('Prepared scoped hashes/absence only: '+$ownedEvidence)
}catch{$primary=$_;try{if($ownedEvidence){Write-QualificationJson (Join-Path $ownedEvidence 'preparation-failure.json') @{status='Incomplete';error=$primary.Exception.Message;retained=$ownedEvidence;cleanup='NotAttempted';hostExecuted=$false}}}catch{$primary.Exception.Data['SecondaryEvidenceWriteFailure']=$_.Exception.Message};[Runtime.ExceptionServices.ExceptionDispatchInfo]::Capture($primary.Exception).Throw()}finally{Close-QualificationLocks}
