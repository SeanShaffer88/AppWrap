[CmdletBinding(SupportsShouldProcess, ConfirmImpact='High')]
param(
    [Parameter(Mandatory)][string]$InstallFolder,
    [ValidateSet('Preview','Retire','Restore')][string]$Action='Preview'
)

Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    -not [Environment]::Is64BitProcess -or [Environment]::OSVersion.Version.Build -lt 22000) {
    throw 'Use 64-bit PowerShell on Windows 11 for this migration.'
}
if (-not ('AppWrapLegacyMigration.Native' -as [type])) {
    Add-Type -LiteralPath (Join-Path $PSScriptRoot 'AppWrapLegacyWindows.cs')
}

# Digests of the published Setup and its signature-checked AppWrap.exe payload.
$known=@{
    '1.12.0'=@{ Setup='2ffb9731d23a7ef0f4dd508d19e2c589ad875befda46b0d3182c3a0a80263d62'
                Runtime='bdbfd0c2b9cd843544fac22d59529dbabf1207732de1ffe0b8fb6581c94ea8a7' }
    '1.13.0'=@{ Setup='c97405e34229e6402504354c7c4330a3a615e272c92281d7181ad4b78cc41102'
                Runtime='15ad9c6e45da231adf7e0fe7f8a095eb30b7600faa27e10e8bbf120183492e87' }
}
$parentKey='Software\Microsoft\Windows\CurrentVersion\Uninstall'
$oldKey='appwrap'
$holdKey='AppWrap-Legacy-Migration-Hold'
$leases=New-Object 'System.Collections.Generic.List[System.IDisposable]'

function Is-AtOrBelow([string]$Candidate,[string]$Parent) {
    $base=$Parent.TrimEnd('\')
    return $Candidate -ieq $base -or $Candidate.StartsWith(($base+'\'),[StringComparison]::OrdinalIgnoreCase)
}
function Check-LocalPath([string]$Value) {
    if ($Value -notmatch '^[A-Za-z]:\\[^\\]' -or $Value.Substring(2).Contains(':') -or
        $Value -match '[*?"<>|/]' -or ($Value.Split('\') | Where-Object { $_ -match '[. ]$' })) {
        throw 'Select a normal, absolute path on a fixed local drive.'
    }
    $full=[IO.Path]::GetFullPath($Value).TrimEnd('\')
    if ($full -ine $Value.TrimEnd('\') -or
        ([IO.DriveInfo]::new($full.Substring(0,3))).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'Select the exact path on a fixed local drive.'
    }
    return $full
}
function Hold-Directory([string]$Path) {
    $drive=[IO.Path]::GetPathRoot($Path)
    $ancestor=$drive
    $leases.Add([AppWrapLegacyMigration.Native]::Open($ancestor,$true,$false))
    foreach ($part in $Path.Substring($drive.Length).Split('\')) {
        if ($part) {
            $ancestor=[IO.Path]::Combine($ancestor,$part)
            $leases.Add([AppWrapLegacyMigration.Native]::Open($ancestor,$true,$false))
        }
    }
}
function Read-Registration($Key) {
    if (-not $Key -or $Key.SubKeyCount -ne 0) { throw 'Missing or unexpected AppWrap registry entry.' }
    $data=[ordered]@{}
    foreach ($field in 'DisplayName','DisplayVersion','Publisher','InstallLocation','UninstallString','QuietUninstallString','SystemComponent') {
        $data[$field]=$Key.GetValue($field,$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    }
    return $data
}
function Rename-Registration($Registry,[string]$From,[string]$To,[string]$Fingerprint) {
    $key=$Registry.OpenSubKey($From,$true)
    try {
        if ((Read-Registration $key | ConvertTo-Json -Compress) -cne $Fingerprint) {
            throw 'AppWrap changed while the migration was open.'
        }
        # Rename the verified open key itself, not a second name lookup.
        [AppWrapLegacyMigration.Native]::RenameKey($key.Handle,$null,$To)
    } finally { if ($key) { $key.Dispose() } }
}

$local=[Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
$default=[IO.Path]::Combine($local,'Programs','appwrap')
$state=[IO.Path]::Combine($local,'AppWrap','State','appwrap')
$root=Check-LocalPath $InstallFolder
$protected=@($env:windir,$env:ProgramFiles,[Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86),$env:ProgramData,$state)
foreach ($path in $protected | Where-Object { $_ }) {
    if ((Is-AtOrBelow $root $path) -or (Is-AtOrBelow $path $root)) {
        throw 'The selected folder overlaps a system folder or AppWrap state.'
    }
}
if ((Is-AtOrBelow $root $default) -or (Is-AtOrBelow $default $root) -or
    (Is-AtOrBelow $env:USERPROFILE $root)) {
    throw 'Select a separate custom AppWrap installation folder, not a parent or the standard folder.'
}
$profiles=Split-Path -Parent $env:USERPROFILE
if ((Is-AtOrBelow $root $profiles) -and -not (Is-AtOrBelow $root $env:USERPROFILE)) {
    throw 'Do not use another Windows account folder.'
}

$sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$mutex=New-Object System.Threading.Mutex($false,('Local\AppWrapLegacyMigration.'+$sid))
$held=$false
$registry=$null
$baseUser=$null
try {
    try { $held=$mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $held=$true }
    if (-not $held) { throw 'Another AppWrap migration is running.' }
    foreach ($view in [Microsoft.Win32.RegistryView]::Registry64,[Microsoft.Win32.RegistryView]::Registry32) {
        $machine=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine,$view)
        try {
            $entry=$machine.OpenSubKey(($parentKey+'\'+$oldKey),$false)
            if ($entry) { $entry.Dispose(); throw 'An all-users AppWrap entry is present. No migration was done.' }
        } finally { $machine.Dispose() }
    }
    if (Test-Path -LiteralPath ([IO.Path]::Combine($default,'AppWrap.exe'))) {
        throw 'An AppWrap program already exists at the standard installation path.'
    }
    Hold-Directory $root
    Hold-Directory $state
    $baseUser=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,[Microsoft.Win32.RegistryView]::Registry64)
    $registry=$baseUser.OpenSubKey($parentKey,($Action -ne 'Preview'))
    if (-not $registry) { throw 'Cannot open the current-user installed apps list.' }
    $active=$registry.OpenSubKey($oldKey,$false)
    $parked=$registry.OpenSubKey($holdKey,$false)
    try {
        if (($active -and $parked) -or (-not $active -and -not $parked)) {
            throw 'The legacy entry is missing or another AppWrap installation is present.'
        }
        $isParked=[bool]$parked
        $registration=Read-Registration $(if ($active) {$active} else {$parked})
    } finally {
        if ($active) { $active.Dispose() }
        if ($parked) { $parked.Dispose() }
    }
    if ($registration.DisplayName -cne 'AppWrap' -or $registration.Publisher -cne 'Sean Shaffer' -or
        $registration.DisplayVersion -notin $known.Keys -or $registration.InstallLocation -ine $root -or
        (-not $isParked -and $null -ne $registration.SystemComponent) -or
        ($isParked -and $null -ne $registration.SystemComponent -and $registration.SystemComponent -ne 1)) {
        throw 'The selected folder or registration does not match a supported old AppWrap release.'
    }
    $pin=$known[$registration.DisplayVersion]
    if ($registration.UninstallString -notmatch '^"([^"]+)" --cli uninstall --app-id appwrap --silent$' -or
        $registration.QuietUninstallString -cne $registration.UninstallString) {
        throw 'Unexpected legacy uninstall command. It will not be run.'
    }
    $image=Check-LocalPath $Matches[1]
    if ([IO.Path]::GetDirectoryName($image) -ine $state -or [IO.Path]::GetExtension($image) -ine '.exe') {
        throw 'The old setup image is not in the expected AppWrap state folder.'
    }
    $imageHandle=[AppWrapLegacyMigration.Native]::Open($image,$false,$false)
    $leases.Add($imageHandle)
    if ([AppWrapLegacyMigration.Native]::Hash($imageHandle) -cne $pin.Setup) {
        throw 'The old setup image does not match the published release.'
    }
    $receiptPath=[IO.Path]::Combine($state,'install-receipt.json')
    $receiptHandle=[AppWrapLegacyMigration.Native]::Open($receiptPath,$false,$false)
    $leases.Add($receiptHandle)
    if ((Get-Item -LiteralPath $receiptPath).Length -gt 65536) { throw 'Unexpected legacy receipt size.' }
    $receipt=Get-Content -LiteralPath $receiptPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($receipt.app_id -cne 'appwrap' -or $receipt.name -cne 'AppWrap' -or
        $receipt.scope -cne 'per-user' -or $receipt.version -cne $registration.DisplayVersion -or
        $receipt.publisher -cne 'Sean Shaffer' -or $receipt.install_root -ine $root -or $receipt.uninstaller -ine $image) {
        throw 'The old receipt disagrees with the selected folder or verified release.'
    }

    $activePath=[IO.Path]::Combine($root,'AppWrap.exe')
    $holdPath=[IO.Path]::Combine($root,'AppWrap.exe.appwrap-legacy-hold')
    $hasApp=Test-Path -LiteralPath $activePath
    $hasHold=Test-Path -LiteralPath $holdPath
    if ($hasApp -eq $hasHold -or ($isParked -and $hasApp)) {
        throw 'The legacy program is missing or conflicts with a second copy. No changes were made.'
    }
    $current=if ($hasApp) {$activePath} else {$holdPath}
    $move=($Action -eq 'Retire' -and $hasApp) -or ($Action -eq 'Restore' -and $hasHold)
    if ($move) {
        foreach ($process in @(Get-Process -Name AppWrap -ErrorAction SilentlyContinue)) {
            if (-not $process.Path -or $process.Path -ieq $activePath) {
                throw 'Close the old AppWrap window before you continue.'
            }
        }
    }
    $program=[AppWrapLegacyMigration.Native]::Open($current,$false,$move)
    $leases.Add($program)
    if ([AppWrapLegacyMigration.Native]::Hash($program) -cne $pin.Runtime) {
        throw 'The old AppWrap.exe differs from the verified release. No changes were made.'
    }
    $fingerprint=$registration | ConvertTo-Json -Compress
    if ($Action -eq 'Preview') {
        $status=if ($isParked -and $registration.SystemComponent -eq 1) {'Retired'} elseif ($hasHold) {'Interrupted'} else {'Ready'}
        [pscustomobject]@{ Status=$status; Version=$registration.DisplayVersion; Folder=$root
            Preserves='All other files and settings. The program and installed-app entry can be restored.' }
        return
    }

    $operation=if ($Action -eq 'Retire') {'Move the old AppWrap executable and registration aside'}
        else {'Restore the old AppWrap executable and registration'}
    if (-not $PSCmdlet.ShouldProcess($root,$operation)) { return }

    if ($Action -eq 'Retire') {
        if (-not $isParked) {
            if ($hasApp) { [AppWrapLegacyMigration.Native]::Move($program,$holdPath) }
            try {
                Rename-Registration $registry $oldKey $holdKey $fingerprint
            } catch {
                if ($hasApp) {
                    try { [AppWrapLegacyMigration.Native]::Move($program,$activePath) } catch {
                        throw 'The entry could not move. The program is preserved under its hold name. Run Restore.'
                    }
                }
                throw
            }
        }
        if (-not $isParked -or $registration.SystemComponent -ne 1) {
            $key=$registry.OpenSubKey($holdKey,$true)
            try { $key.SetValue('SystemComponent',1,[Microsoft.Win32.RegistryValueKind]::DWord) }
            finally { $key.Dispose() }
        }
        [pscustomobject]@{ Status='Retired'; Version=$registration.DisplayVersion; Folder=$root
            Next='Run the verified new Setup at its standard location. The old custom folder and data remain in place.' }
        return
    }

    if ($isParked) {
        $key=$registry.OpenSubKey($holdKey,$true)
        try {
            # The supported old installations do not set SystemComponent.
            $key.DeleteValue('SystemComponent',$false)
            $fingerprint=Read-Registration $key | ConvertTo-Json -Compress
        } finally { $key.Dispose() }
        Rename-Registration $registry $holdKey $oldKey $fingerprint
    }
    if ($hasHold) { [AppWrapLegacyMigration.Native]::Move($program,$activePath) }
    [pscustomobject]@{ Status='Restored'; Version=$registration.DisplayVersion; Folder=$root }
} finally {
    if ($registry) { $registry.Dispose() }
    if ($baseUser) { $baseUser.Dispose() }
    for ($i=$leases.Count-1; $i -ge 0; $i--) { $leases[$i].Dispose() }
    if ($held) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}

