# Original AppWrap MIT helper. Import defines this pure selector only; it starts no work.
function Select-AppWrapVerificationResult([object[]]$Values) {
    $records=@()
    foreach($value in $Values){
        if($null -ne $value -and $value.GetType().FullName -eq 'System.Threading.Tasks.VoidTaskResult'){continue}
        if($value -isnot [Management.Automation.PSCustomObject] -or -not $value.PSObject.Properties['schemaVersion'] -or $value.schemaVersion -ne 1 -or -not $value.PSObject.Properties['runnerExitCode'] -or -not $value.PSObject.Properties['processExitCode'] -or -not $value.PSObject.Properties['status'] -or -not $value.PSObject.Properties['runDirectory']){throw 'Unexpected verification helper output.'}
        if(($value.schemaVersion -isnot [int] -and $value.schemaVersion -isnot [long]) -or ($value.runnerExitCode -isnot [int] -and $value.runnerExitCode -isnot [long]) -or ($null -ne $value.processExitCode -and $value.processExitCode -isnot [int] -and $value.processExitCode -isnot [long]) -or $value.status -cnotin @('SetupFailed','StartFailed','EvidenceFailed','Succeeded','CommandFailed','ArtifactVerificationFailed','TimedOut') -or $value.runDirectory -isnot [string] -or $value.runDirectory.Length -gt 4096 -or [string]::IsNullOrWhiteSpace($value.runDirectory)){throw 'Verification helper record has invalid typed fields.'}
        $records+=,$value
    }
    if($records.Count -ne 1){throw 'Exactly one documented schema1 verification helper result is required.'}
    return $records[0]
}
Export-ModuleMember -Function Select-AppWrapVerificationResult
