[CmdletBinding()]
param([switch]$TestRegistry)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if (-not [Environment]::Is64BitProcess -or [Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Windows x64 required.' }
# Catch a truncated or mistyped digest before the kit is built.
$scriptText=[IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Move-AppWrapLegacyAside.ps1'))
$pins=[regex]::Matches($scriptText, '(?:Setup|Runtime)=''([0-9a-f]+)''')
if ($pins.Count -ne 4 -or @($pins | Where-Object { $_.Groups[1].Value.Length -ne 64 }).Count) {
    throw 'Release digests must be full SHA-256 values.'
}
'PASS: two Setup and two runtime pins use full SHA-256 values.'
Add-Type -LiteralPath (Join-Path $PSScriptRoot 'AppWrapLegacyWindows.cs')
$root=Join-Path ([IO.Path]::GetTempPath()) ('AppWrapLegacy-NativeTest-'+[guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($root) | Out-Null
$lock=$null
function Expect-Failure([scriptblock]$Operation,[string]$Label) {
    $didFail=$false
    try { & $Operation } catch { $didFail=$true }
    if (-not $didFail) { throw "Expected refusal: $Label." }
    "PASS: $Label."
}
try {
    $source=Join-Path $root 'app.exe'
    $held=Join-Path $root 'app.exe.hold'
    $other=Join-Path $root 'unrelated.txt'
    [IO.File]::WriteAllText($source,'bound program')
    [IO.File]::WriteAllText($other,'unrelated content must stay')
    $sha=(Get-FileHash -LiteralPath $source).Hash.ToLowerInvariant()
    $unrelated=(Get-FileHash -LiteralPath $other).Hash
    $lock=[AppWrapLegacyMigration.Native]::Open($source,$false,$true)
    if ([AppWrapLegacyMigration.Native]::Hash($lock) -cne $sha) { throw 'Hash mismatch.' }
    Expect-Failure { [AppWrapLegacyMigration.Native]::Move($lock,$other) } 'no overwrite of an existing file'
    Expect-Failure { [IO.File]::WriteAllText($source,'unexpected write') } 'source denies writes while verified'
    [AppWrapLegacyMigration.Native]::Move($lock,$held)
    if (Test-Path -LiteralPath $source) { throw 'The original name is still present.' }
    if ([AppWrapLegacyMigration.Native]::Hash($lock) -cne $sha) { throw 'Renamed object differs.' }
    [AppWrapLegacyMigration.Native]::Move($lock,$source)
    $lock.Dispose()
    $lock=$null
    if ((Get-FileHash -LiteralPath $source).Hash.ToLowerInvariant() -cne $sha -or
        (Get-FileHash -LiteralPath $other).Hash -cne $unrelated) { throw 'Restore changed data.' }
    'PASS: reversible rename keeps the verified program and unrelated file unchanged.'
    $link=Join-Path $root 'hardlink.exe'
    New-Item -ItemType HardLink -Path $link -Target $source | Out-Null
    Expect-Failure { $probe=[AppWrapLegacyMigration.Native]::Open($source,$false,$true); $probe.Dispose() } 'hard-linked program rejected'
    $target=Join-Path $root 'target'
    [IO.Directory]::CreateDirectory($target) | Out-Null
    $junction=Join-Path $root 'junction'
    New-Item -ItemType Junction -Path $junction -Target $target | Out-Null
    Expect-Failure { $probe=[AppWrapLegacyMigration.Native]::Open($junction,$true,$false); $probe.Dispose() } 'linked folder rejected'
} finally {
    if ($lock) { $lock.Dispose() }
    # Remove only the specifically named files and directories created here.
    foreach ($name in 'hardlink.exe','app.exe','app.exe.hold','unrelated.txt','junction','target') {
        $path=Join-Path $root $name
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
    }
    Remove-Item -LiteralPath $root -Force
}


if ($TestRegistry) {
    $user=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::CurrentUser,[Microsoft.Win32.RegistryView]::Registry64)
    $path='Software\AppWrapLegacyNativeTest-'+[guid]::NewGuid().ToString('N')
    $key=$user.CreateSubKey($path)
    try {
        $expected=$key.CreateSubKey('old')
        try { $expected.SetValue('DisplayName','Synthetic AppWrap') } finally { $expected.Dispose() }
        $conflict=$key.CreateSubKey('occupied'); $conflict.Dispose()
        Expect-Failure { [AppWrapLegacyMigration.Native]::RenameKey($key.Handle,'old','occupied') } 'no replacement of a registry entry'
        $source=$key.OpenSubKey('old',$true)
        try { [AppWrapLegacyMigration.Native]::RenameKey($source.Handle,$null,'parked') } finally { $source.Dispose() }
        $entry=$key.OpenSubKey('parked')
        try { if ($entry.GetValue('DisplayName') -cne 'Synthetic AppWrap') { throw 'Registry value changed.' } }
        finally { $entry.Dispose() }
        [AppWrapLegacyMigration.Native]::RenameKey($key.Handle,'parked','old')
        'PASS: registration rename and restore preserve its content.'
    } finally {
        foreach ($child in 'old','parked','occupied') { $key.DeleteSubKey($child,$false) }
        $key.Dispose()
        $user.DeleteSubKey($path,$false)
        $user.Dispose()
    }
}
