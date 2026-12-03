#requires -Version 7.0
<#
.SYNOPSIS Validate or execute one explicit offline AppWrap verification plan.
.DESCRIPTION Without Execute, reads and validates only: no child process, execution workspace or receipt.
Explicit acknowledgements are command-line authority, never imported JSON. This is not a sandbox for repositories.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PlanPath,[Parameter(Mandatory)][ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$PlanSha256,
      [switch]$Execute,[switch]$TrustedOwnedSource,[switch]$AllowOwnedExecution)
$ErrorActionPreference='Stop'
$ownTools=$PSScriptRoot
$kinds=@('PowerShellSyntax','SolutionRestore','SolutionBuild','DefaultRegression','PackedModules','GuiQualification','AutonomyQualification','OwnedRecoveryPrepare','OwnedRecoveryRun')
$ownedKinds=@('GuiQualification','AutonomyQualification','OwnedRecoveryPrepare','OwnedRecoveryRun')
$context=$null;$receipt=$null;$exitCode=125;$priorEnvironment=@{}
function Local-Path([string]$Value,[string]$Kind='Any'){
    if([string]::IsNullOrWhiteSpace($Value) -or $Value.Length -gt 4096 -or $Value -notmatch '^[A-Za-z]:[\\/]' -or $Value.StartsWith('\\') -or $Value.Substring(2).Contains(':') -or $Value.IndexOfAny([char[]]'*?<>|"') -ge 0 -or $Value.ToCharArray().Where({[char]::IsControl($_)}).Count){throw 'Use a bounded absolute regular local drive path.'}
    $full=[IO.Path]::GetFullPath($Value).TrimEnd('\','/')
    if($full.Length -lt 4 -or @($Value.Substring(3).Split([char[]]@('/','\'))|Where-Object{$_ -in @('','.','..') -or $_.EndsWith('.') -or $_.EndsWith(' ')}).Count){throw 'Ambiguous/root path refused.'}
    if(([IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))).DriveType -notin @([IO.DriveType]::Fixed,[IO.DriveType]::Removable,[IO.DriveType]::Ram)){throw 'Only existing local fixed/removable volumes are supported.'}
    $exists=$false;$attributes=$null
    for($part=$full;$part;$part=[IO.Path]::GetDirectoryName($part)){
        try{$attr=[IO.File]::GetAttributes($part);if($attr -band [IO.FileAttributes]::ReparsePoint){throw 'Linked paths are unsupported.'};if($part -eq $full){$exists=$true;$attributes=$attr}}
        catch [IO.FileNotFoundException]{} catch [IO.DirectoryNotFoundException]{}
    }
    if($Kind -in @('File','Directory') -and -not $exists){throw [IO.FileNotFoundException]::new('Required local verification input is missing.')}
    if($Kind -eq 'File' -and ($attributes -band [IO.FileAttributes]::Directory)){throw 'Expected a regular file.'}
    if($Kind -eq 'Directory' -and -not ($attributes -band [IO.FileAttributes]::Directory)){throw 'Expected an existing directory.'}
    if($Kind -eq 'NewDirectory'){
        if($exists){throw 'Use a NEW verification destination; existing paths are never adopted.'}
        $null=Local-Path ([IO.Path]::GetDirectoryName($full)) 'Directory'
    }
    return $full
}
function Inside([string]$Path,[string]$Root){return $Path.Equals($Root,[StringComparison]::OrdinalIgnoreCase) -or $Path.StartsWith($Root.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)}
function Overlap([string]$A,[string]$B){return (Inside $A $B) -or (Inside $B $A)}
function Relative-Path([string]$Root,[string]$Relative){
    if(-not $Relative -or $Relative.Length -gt 4096 -or [IO.Path]::IsPathRooted($Relative) -or $Relative.Contains(':') -or @($Relative.Split([char[]]@('/','\'))|Where-Object{$_ -in @('','.','..')}).Count){throw 'Unsafe relative verification input.'}
    $full=Local-Path (Join-Path $Root $Relative)
    if(-not (Inside $full $Root) -or $full -eq $Root){throw 'Relative verification input escaped its root.'}
    return $full
}
function Read-Stable([string]$Path,[long]$Maximum,[switch]$Content){
    $selected=Local-Path $Path 'File'
    # Only an IN-PROCESS local scope. The fixed sibling helper imports definitions, never selected repository code.
    return & {
        param($SelectedFile,$ByteLimit,$WantContent,$OwnPublisher)
        . $OwnPublisher -LoadFunctionsOnly
        Initialize-ArtifactFileIO
        $stream=[IO.FileStream]::new([AppWrapArtifactIO]::Open($SelectedFile,$false),[IO.FileAccess]::Read)
        $hash=[Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
        $memory=if($WantContent){[IO.MemoryStream]::new()}else{$null}
        try{
            $length=$stream.Length;if($length -gt $ByteLimit){throw 'Verification input exceeds its byte bound.'}
            $buffer=[byte[]]::new(65536);$total=0L
            while(($count=$stream.Read($buffer,0,$buffer.Length)) -gt 0){$total+=$count;if($total -gt $ByteLimit -or $total -gt $length){throw 'Verification input grew during capture.'};$hash.AppendData($buffer,0,$count);if($memory){$memory.Write($buffer,0,$count)}}
            if($total -ne $length -or $stream.Length -ne $length){throw 'Verification input changed during capture.'}
            [pscustomobject]@{Path=$SelectedFile;Sha256=[Convert]::ToHexString($hash.GetHashAndReset());Bytes=$length;Content=if($memory){$memory.ToArray()}else{$null}}
        }finally{if($memory){$memory.Dispose()};$hash.Dispose();$stream.Dispose()}
    } $selected $Maximum ([bool]$Content) (Join-Path $ownTools 'Publish-AppWrap.ps1')
}
function Convert-JsonValue($Element,[ref]$Nodes){
    $Nodes.Value++;if($Nodes.Value -gt 100000){throw 'JSON node budget exceeded.'}
    switch($Element.ValueKind.ToString()){
        'Object'{$map=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase);foreach($p in $Element.EnumerateObject()){if($map.ContainsKey($p.Name)){throw 'Duplicate case-insensitive JSON property.'};$map.Add($p.Name,(Convert-JsonValue $p.Value $Nodes))};return ,$map}
        'Array'{$items=[Collections.Generic.List[object]]::new();foreach($value in $Element.EnumerateArray()){$items.Add((Convert-JsonValue $value $Nodes))};return ,$items.ToArray()}
        'String'{return $Element.GetString()}
        'Number'{$number=0L;if($Element.TryGetInt64([ref]$number)){return $number};return $Element.GetDouble()}
        'True'{return $true} 'False'{return $false} 'Null'{return $null}
        default{throw 'Unsupported JSON value.'}
    }
}
function Read-Json([string]$Path,[string]$Expected,[long]$Maximum=1048576){
    $captured=Read-Stable $Path $Maximum -Content
    if($Expected -and ($Expected -notmatch '^[A-Fa-f0-9]{64}$' -or $captured.Sha256 -ne $Expected)){throw 'Reviewed verification input SHA256 changed.'}
    $bytes=$captured.Content
    if($bytes.Length -ge 3 -and $bytes[0] -eq 239 -and $bytes[1] -eq 187 -and $bytes[2] -eq 191){$bytes=if($bytes.Length -eq 3){[byte[]]::new(0)}else{$bytes[3..($bytes.Length-1)]}}
    $options=[Text.Json.JsonDocumentOptions]::new();$options.MaxDepth=32
    $doc=[Text.Json.JsonDocument]::Parse([ReadOnlyMemory[byte]]::new([byte[]]$bytes),$options)
    try{$nodes=0;return [pscustomobject]@{Value=(Convert-JsonValue $doc.RootElement ([ref]$nodes));Identity=$captured}}finally{$doc.Dispose()}
}
function Keys($Map,[string[]]$Required){
    if($Map -isnot [Collections.Generic.Dictionary[string,object]] -or $Map.Count -ne $Required.Count -or @($Map.Keys|Where-Object{$_ -notin $Required}).Count){throw 'Unknown, missing or invalid verification fields.'}
}
function Text($Value){if($Value -isnot [string] -or $Value.Length -gt 4096 -or $Value.ToCharArray().Where({[char]::IsControl($_)}).Count){throw 'Expected a bounded verification string.'};return $Value}
function Integer($Value,[long]$Minimum,[long]$Maximum){if($Value -isnot [long] -or $Value -lt $Minimum -or $Value -gt $Maximum){throw 'Expected a bounded integer.'};return $Value}
function Hash-Text($Value){$text=Text $Value;if($text -notmatch '^[A-Fa-f0-9]{64}$'){throw 'An exact64hex reviewed SHA256 is required.'};return $text.ToUpperInvariant()}
function Pin($Ctx,[string]$Path,[string]$Expected=$null,[long]$Maximum=536870912){
    $file=Read-Stable $Path $Maximum
    if($Expected -and ($Expected -notmatch '^[A-Fa-f0-9]{64}$' -or $file.Sha256 -ne $Expected)){throw 'Reviewed selected input identity changed.'}
    if($Ctx.Pins.ContainsKey($file.Path) -and $Ctx.Pins[$file.Path].Sha256 -ne $file.Sha256){throw 'Selected input changed during preflight.'}
    $Ctx.Pins[$file.Path]=@{Path=$file.Path;Sha256=$file.Sha256;Bytes=$file.Bytes;Maximum=$Maximum}
    return $file.Path
}
function Manifest($Ctx,[string]$Root,[string]$Path,[string]$Expected){
    $Expected=Hash-Text $Expected;$rootPath=Local-Path $Root 'Directory';$json=Read-Json $Path $Expected 4194304;$null=Pin $Ctx $Path $Expected 4194304
    $manifest=$json.Value
    if($manifest -isnot [Collections.Generic.Dictionary[string,object]] -or $manifest.schemaVersion -ne 1 -or $manifest.files -isnot [object[]] -or $manifest.files.Count -lt 1 -or $manifest.files.Count -gt 20000){throw 'A complete bounded schema1 closure is required.'}
    $declared=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase);$total=0L
    foreach($file in $manifest.files){
        if($file -isnot [Collections.Generic.Dictionary[string,object]]){throw 'Invalid closure entry.'}
        $relative=Text $file.path;$member=Relative-Path $rootPath $relative
        if(-not $declared.Add($member)){throw 'Duplicate closure path.'}
        $length=Integer $file.bytes 0 536870912;$total+=$length;if($total -gt 4294967296){throw 'Closure exceeds aggregate byte bound.'}
        $null=Pin $Ctx $member (Hash-Text $file.sha256)
        if($Ctx.Pins[$member].Bytes -ne $length){throw 'Closure member length changed.'}
    }
    $pending=[Collections.Generic.Stack[object]]::new();$pending.Push(@($rootPath,0));$count=0
    while($pending.Count){$item=$pending.Pop();if($item[1] -gt 64){throw 'Closure depth exceeded.'};foreach($entry in [IO.Directory]::EnumerateFileSystemEntries($item[0])){
        if(++$count -gt 50000){throw 'Closure entry budget exceeded.'};$checked=Local-Path $entry
        if([IO.File]::GetAttributes($checked) -band [IO.FileAttributes]::Directory){$pending.Push(@($checked,$item[1]+1))}elseif(-not $declared.Contains($checked) -and -not $checked.Equals($json.Identity.Path,[StringComparison]::OrdinalIgnoreCase)){throw 'Unlisted startup/input file in selected closure.'}
    }}
    $Ctx.InputRoots.Add($rootPath);return $rootPath
}
function Verify-OwnedTree($Ctx,$Tree){
    Keys $Tree @('root','files');$root=Local-Path (Text $Tree.root) 'Directory'
    if($Tree.files -isnot [object[]] -or $Tree.files.Count -lt 1 -or $Tree.files.Count -gt 10000){throw 'Canonical owned source tree is missing/beyond its entry cap.'}
    $total=0L;$seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach($file in $Tree.files){Keys $file @('path','sha256','bytes');$path=Relative-Path $root (Text $file.path);if(-not $seen.Add($path)){throw 'Duplicate owned source member.'};$bytes=Integer $file.bytes 0 67108864;$total+=$bytes;if($total -gt 536870912){throw 'Owned source bytes exceed their canonical bound.'};$null=Pin $Ctx $path (Hash-Text $file.sha256) 67108864;if($Ctx.Pins[$path].Bytes -ne $bytes){throw 'Owned source byte length changed.'}}
    $pending=[Collections.Generic.Stack[object]]::new();$pending.Push(@($root,0));$count=0
    while($pending.Count){$item=$pending.Pop();if($item[1] -gt 40){throw 'Owned source depth exceeded.'};foreach($entry in [IO.Directory]::EnumerateFileSystemEntries($item[0])){if(++$count -gt 20000){throw 'Owned source entry budget exceeded.'};$entry=Local-Path $entry;if([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::Directory){$pending.Push(@($entry,$item[1]+1))}elseif(-not $seen.Contains($entry)){throw 'Unlisted canonical owned source member.'}}}
    $Ctx.InputRoots.Add($root)
}
function Validate-OwnedInputs($Ctx,$Cfg,[string]$TestsDirectory,[bool]$Preparing){
    if($Cfg.assemblyPins -isnot [Collections.Generic.Dictionary[string,object]] -or $Cfg.assemblyPins.Count -ne 4){throw 'Pin the canonical four owned modules.'}
    foreach($name in @('AppWrap.Tests','AppWrap.Build','AppWrap.Core','AppWrap.Generators')){$null=Pin $Ctx (Join-Path $TestsDirectory ($name+'.dll')) (Hash-Text $Cfg.assemblyPins[$name]) 33554432}
    if($Cfg.systemTools -isnot [Collections.Generic.Dictionary[string,object]] -or $Cfg.systemTools.Count -ne 2 -or $Cfg.nativeTools -isnot [object[]] -or $Cfg.nativeTools.Count -lt 1 -or $Cfg.nativeTools.Count -gt 16){throw 'Canonical owned system/native tool pins are required.'}
    foreach($name in @('reg.exe','cmd.exe')){$pin=$Cfg.systemTools[$name];Keys $pin @('path','sha256');if((Local-Path (Text $pin.path) 'File') -ne (Join-Path ([Environment]::SystemDirectory) $name)){throw 'Owned tests require the exact Windows system tool path.'};$null=Pin $Ctx $pin.path (Hash-Text $pin.sha256) 1048576}
    $native=Local-Path (Text $Cfg.nativeInstallationDirectory) 'Directory';$Ctx.InputRoots.Add($native)
    foreach($pin in $Cfg.nativeTools){Keys $pin @('path','sha256');$null=Pin $Ctx (Text $pin.path) (Hash-Text $pin.sha256) 67108864}
    if($Preparing){foreach($key in @('valueProducerSource','parentProducerSource','compositionSource')){$pin=$Cfg[$key];Keys $pin @('path','sha256');$null=Pin $Ctx (Text $pin.path) (Hash-Text $pin.sha256) 1048576};Verify-OwnedTree $Ctx $Cfg.package;Verify-OwnedTree $Ctx $Cfg.palBackend}
}
function Verify-OwnedPrepared($Ctx,[string]$Root,$Prepared,[string]$ManifestPath){
    if($Prepared.schemaVersion -ne 1 -or $Prepared.cases -isnot [object[]] -or $Prepared.cases.Count -ne 31 -or $Prepared.files -isnot [object[]] -or $Prepared.files.Count -lt 1 -or $Prepared.files.Count -gt 20000){throw 'The canonical31-case prepared closure is required.'}
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase);$total=0L
    foreach($file in $Prepared.files){Keys $file @('path','sha256','bytes');$path=Relative-Path $Root (Text $file.path);if(-not $seen.Add($path)){throw 'Duplicate prepared case file.'};$bytes=Integer $file.bytes 0 67108864;$total+=$bytes;if($total -gt 4294967296){throw 'Prepared closure exceeds4GiB.'};$null=Pin $Ctx $path (Hash-Text $file.sha256) 67108864;if($Ctx.Pins[$path].Bytes -ne $bytes){throw 'Prepared case length changed.'}}
    $pending=[Collections.Generic.Stack[object]]::new();$pending.Push(@($Root,0));$count=0
    while($pending.Count){$item=$pending.Pop();if($item[1] -gt 40){throw 'Prepared case depth exceeded.'};foreach($entry in [IO.Directory]::EnumerateFileSystemEntries($item[0])){if(++$count -gt 20000){throw 'Prepared case entry budget exceeded.'};$entry=Local-Path $entry;if([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::Directory){$pending.Push(@($entry,$item[1]+1))}elseif(-not $seen.Contains($entry) -and $entry -ne $ManifestPath){throw 'Unlisted/stale execution file in prepared closure.'}}}
}
function Validate-Plan {
    $json=Read-Json $PlanPath $PlanSha256;$p=$json.Value
    Keys $p @('schemaVersion','repository','evidenceDirectory','packageCache','tools','stages');$null=Integer $p.schemaVersion 1 1
    $ctx=@{Plan=$p;PlanIdentity=$json.Identity;Pins=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase);InputRoots=[Collections.Generic.List[string]]::new();NewRoots=[Collections.Generic.List[string]]::new();Stages=[Collections.Generic.List[object]]::new()}
    $ctx.FixedStageInputs=[Collections.Generic.List[string]]::new()
    foreach($leaf in @('Invoke-AppWrapVerification.ps1','AppWrap.Verification.psm1','Publish-AppWrap.ps1')){$ctx.FixedStageInputs.Add((Pin $ctx (Join-Path $ownTools $leaf) $null 4194304))}
    $ctx.Repository=Local-Path (Text $p.repository) 'Directory';$ctx.Evidence=Local-Path (Text $p.evidenceDirectory) 'NewDirectory';$ctx.Cache=Local-Path (Text $p.packageCache) 'Directory'
    Keys $p.tools @('dotnetPath','dotnetSha256','powerShellPath','powerShellSha256','toolkitRoot','devBuildSha256')
    $ctx.Dotnet=Pin $ctx (Text $p.tools.dotnetPath) (Hash-Text $p.tools.dotnetSha256);$ctx.PowerShell=Pin $ctx (Text $p.tools.powerShellPath) (Hash-Text $p.tools.powerShellSha256)
    $ctx.Toolkit=Local-Path (Text $p.tools.toolkitRoot) 'Directory';$ctx.Helper=Pin $ctx (Join-Path $ctx.Toolkit 'Invoke-DevBuild.ps1') (Hash-Text $p.tools.devBuildSha256) 1048576
    $globalPath=Join-Path $ctx.Repository 'global.json';$global=Read-Json $globalPath $null
    if($global.Value.sdk.version -ne '10.0.404' -or $global.Value.sdk.rollForward -ne 'disable'){throw 'AppWrap verification requires declared SDK10.0.404 without roll-forward.'}
    foreach($path in @($globalPath,(Join-Path $ctx.Repository 'AppWrap.sln'),(Join-Path $ctx.Repository 'Directory.Build.props'))){$ctx.FixedStageInputs.Add((Pin $ctx $path $null 4194304))}
    foreach($module in @('Core','Build','Generators','Imaging','Gui','Cli','Tests')){$ctx.FixedStageInputs.Add((Pin $ctx (Join-Path $ctx.Repository ('AppWrap.'+$module+'/AppWrap.'+$module+'.csproj')) $null 4194304))}
    $sdk=Local-Path (Join-Path ([IO.Path]::GetDirectoryName($ctx.Dotnet)) 'sdk/10.0.404/dotnet.dll') 'File';$ctx.FixedStageInputs.Add((Pin $ctx $sdk))
    $ctx.NewRoots.Add($ctx.Evidence);foreach($root in @($ctx.Repository,$ctx.Cache,$ctx.Toolkit)){$ctx.InputRoots.Add($root)}
    if($p.stages -isnot [object[]] -or $p.stages.Count -lt 1 -or $p.stages.Count -gt 16){throw 'Select1..16 explicit verification stages.'}
    $seen=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase);$syntaxPaths=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase);$neededScripts=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $neededScripts.Add((Join-Path $ctx.Repository 'tools/Invoke-AppWrapVerification.ps1'))|Out-Null;$neededScripts.Add((Join-Path $ctx.Repository 'tools/AppWrap.Verification.psm1'))|Out-Null;$neededScripts.Add((Join-Path $ctx.Repository 'tools/Publish-AppWrap.ps1'))|Out-Null
    foreach($stage in $p.stages){
        Keys $stage @('id','kind','dependsOn','timeoutSeconds','parameters');$id=Text $stage.id;$kind=Text $stage.kind
        if($id -notmatch '^[A-Za-z][A-Za-z0-9_-]{0,63}$' -or $seen.ContainsKey($id) -or $kind -cnotin $kinds){throw 'Unknown/duplicate stage identity or kind.'}
        $null=Integer $stage.timeoutSeconds 1 3600
        if($stage.dependsOn -isnot [object[]]){throw 'Explicit dependency array required.'}
        $deps=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase);$ancestors=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach($dep in $stage.dependsOn){$name=Text $dep;if(-not $deps.Add($name) -or -not $seen.ContainsKey($name)){throw 'Dependencies must name distinct earlier stage IDs.'};$ancestors.Add($seen[$name].kind)|Out-Null;foreach($ancestor in $seen[$name].Ancestors){$ancestors.Add($ancestor)|Out-Null}}
        $s=@{Id=$id;Kind=$kind;Parameters=$stage.parameters;Timeout=[int]$stage.timeoutSeconds;Dependencies=@($stage.dependsOn);Ancestors=$ancestors;Executable=$null;Arguments=@();Artifacts=@();ReceiptPath=$null}
        $q=$s.Parameters
        switch($kind){
            'PowerShellSyntax'{Keys $q @('scripts');if($q.scripts -isnot [object[]] -or $q.scripts.Count -lt 1 -or $q.scripts.Count -gt 512){throw 'Select1..512 syntax sources.'};foreach($entry in $q.scripts){$relative=Text $entry;$path=Relative-Path $ctx.Repository $relative;if(-not (Inside $path (Join-Path $ctx.Repository 'tools')) -or [IO.Path]::GetExtension($path) -notin @('.ps1','.psm1') -or -not $syntaxPaths.Add($path)){throw 'Syntax paths must be distinct tools PowerShell sources.'};$null=Pin $ctx $path $null 4194304};$s.Scripts=@($syntaxPaths)}
            'SolutionRestore'{Keys $q @();$s.Executable=$ctx.Dotnet;$s.Arguments=@('restore','AppWrap.sln','--configfile',(Join-Path $ctx.Evidence 'Offline.Config'),'--packages',$ctx.Cache,'-p:NuGetAudit=false','--disable-parallel')}
            'SolutionBuild'{Keys $q @();$s.Executable=$ctx.Dotnet;$s.Arguments=@('build','AppWrap.sln','-c','Release','--no-restore','-p:NuGetAudit=false','--disable-build-servers');$s.Artifacts=@('AppWrap.Gui/bin/Release/net10.0-windows/AppWrap.dll','AppWrap.Tests/bin/Release/net10.0-windows/AppWrap.Tests.dll','AppWrap.Cli/bin/Release/net10.0-windows/AppWrap.Cli.dll')}
            'DefaultRegression'{Keys $q @();$s.Executable=Join-Path $ctx.Repository 'AppWrap.Tests/bin/Release/net10.0-windows/AppWrap.Tests.exe';$s.Arguments=@($ctx.Repository)}
            'PackedModules'{Keys $q @('packageOutputDirectory','consumerDirectory');foreach($key in @('packageOutputDirectory','consumerDirectory')){$q[$key]=Local-Path (Text $q[$key]) 'NewDirectory';$ctx.NewRoots.Add($q[$key])};$script=Pin $ctx (Join-Path $ctx.Repository 'tools/Test-PackedModules.ps1') $null 4194304;$neededScripts.Add($script)|Out-Null;$s.Executable=$ctx.PowerShell;$s.Arguments=@('-NoProfile','-NonInteractive','-File',$script,'-PackageOutputDirectory',$q.packageOutputDirectory,'-ConsumerDirectory',$q.consumerDirectory,'-PackageCache',$ctx.Cache,'-ToolkitRoot',$ctx.Toolkit);$s.ReceiptPath=Join-Path $q.consumerDirectory 'result.json'}
            'GuiQualification'{
                Keys $q @('harnessDirectory','harnessManifest','harnessManifestSha256','candidateDirectory','candidateManifest','candidateManifestSha256','fixturesDirectory','fixturesManifest','fixturesManifestSha256','cases','casesSha256','runDirectory','sourceRevision','scriptSha256')
                foreach($prefix in @('harness','candidate','fixtures')){$q[$prefix+'Directory']=Manifest $ctx (Text $q[$prefix+'Directory']) (Text $q[$prefix+'Manifest']) (Text $q[$prefix+'ManifestSha256'])}
                $null=Pin $ctx (Text $q.cases) (Hash-Text $q.casesSha256) 4194304;$null=Text $q.sourceRevision;$q.runDirectory=Local-Path (Text $q.runDirectory) 'NewDirectory';$ctx.NewRoots.Add($q.runDirectory)
                $script=Pin $ctx (Join-Path $ctx.Repository 'tools/AppWrap.GuiQualification/Run-Qualification.ps1') (Hash-Text $q.scriptSha256) 4194304;$neededScripts.Add($script)|Out-Null;$s.Executable=$ctx.PowerShell;$stageArguments=@('-NoProfile','-NonInteractive','-File',$script,'-TrustedOwned');foreach($key in @('harnessDirectory','harnessManifest','harnessManifestSha256','candidateDirectory','candidateManifest','candidateManifestSha256','fixturesDirectory','fixturesManifest','fixturesManifestSha256','cases','casesSha256','runDirectory','sourceRevision')){$stageArguments+=@('-'+$key,[string]$q[$key])};$s.Arguments=$stageArguments;$s.ReceiptPath=Join-Path $q.runDirectory 'summary.json'
            }
            'AutonomyQualification'{
                Keys $q @('candidateDirectory','candidateManifest','candidateManifestSha256','preparedRoot','buildReceiptSha256','runDirectory','scriptSha256');$q.candidateDirectory=Manifest $ctx (Text $q.candidateDirectory) (Text $q.candidateManifest) (Text $q.candidateManifestSha256)
                $q.preparedRoot=Local-Path (Text $q.preparedRoot) 'Directory';$built=Read-Json (Join-Path $q.preparedRoot 'build-receipt.json') (Hash-Text $q.buildReceiptSha256) 4194304
                if($built.Value.status -ne 'BuiltNotExecuted'){throw 'A canonical built original fixture receipt is required.'}
                $null=Manifest $ctx $q.preparedRoot (Join-Path $q.preparedRoot 'build-receipt.json') (Hash-Text $q.buildReceiptSha256)
                $q.runDirectory=Local-Path (Text $q.runDirectory) 'NewDirectory';$ctx.NewRoots.Add($q.runDirectory);$script=Pin $ctx (Join-Path $ctx.Repository 'tools/AppWrap.AutonomyQualification/Run-Qualification.ps1') (Hash-Text $q.scriptSha256) 4194304;$neededScripts.Add($script)|Out-Null
                $s.Executable=$ctx.PowerShell;$stageArguments=@('-NoProfile','-NonInteractive','-File',$script,'-TrustedOwned');foreach($key in @('candidateDirectory','candidateManifest','candidateManifestSha256','preparedRoot','buildReceiptSha256','runDirectory')){$stageArguments+=@('-'+$key,[string]$q[$key])};$stageArguments+=@('-ToolkitRoot',$ctx.Toolkit);$s.Arguments=$stageArguments;$s.ReceiptPath=Join-Path $q.runDirectory 'qualification-result.json'
            }
            {$_ -in @('OwnedRecoveryPrepare','OwnedRecoveryRun')}{
                Keys $q @('testsDirectory','testsManifest','testsManifestSha256','configPath','configSha256');$q.testsDirectory=Manifest $ctx (Text $q.testsDirectory) (Text $q.testsManifest) (Text $q.testsManifestSha256);$config=Read-Json (Text $q.configPath) (Hash-Text $q.configSha256) 16777216;$null=Pin $ctx (Text $q.configPath) (Hash-Text $q.configSha256) 16777216
                foreach($leaf in @('AppWrap.Tests.exe','AppWrap.Tests.dll','AppWrap.Tests.deps.json','AppWrap.Tests.runtimeconfig.json','AppWrap.Build.dll','AppWrap.Core.dll','AppWrap.Generators.dll')){$null=Local-Path (Join-Path $q.testsDirectory $leaf) 'File'}
                $s.Executable=Pin $ctx (Join-Path $q.testsDirectory 'AppWrap.Tests.exe');$flag=if($kind -eq 'OwnedRecoveryPrepare'){'--prepare-owned-portabilization'}else{'--run-owned-portabilization'};$s.Arguments=@($flag,(Local-Path (Text $q.configPath) 'File'),[string]$q.configSha256,'--trusted-owned')
                $cfg=if($kind -eq 'OwnedRecoveryRun'){$config.Value.configuration}else{$config.Value};if($cfg -isnot [Collections.Generic.Dictionary[string,object]] -or $cfg.schemaVersion -ne 1){throw 'Expected canonical owned scenario configuration.'}
                Validate-OwnedInputs $ctx $cfg $q.testsDirectory ($kind -eq 'OwnedRecoveryPrepare')
                if($kind -eq 'OwnedRecoveryPrepare'){$prepared=Local-Path (Text $cfg.preparedRoot) 'NewDirectory';$ctx.NewRoots.Add($prepared);$s.ReceiptPath=Join-Path $prepared 'prepared.json'}else{$prepared=Local-Path (Text $cfg.preparedRoot) 'Directory';$ctx.InputRoots.Add($prepared);if((Local-Path $q.configPath 'File') -ne (Join-Path $prepared 'prepared.json')){throw 'Owned run requires its exact canonical prepared manifest path.'};Verify-OwnedPrepared $ctx $prepared $config.Value (Local-Path $q.configPath 'File');$s.ReceiptPath=Join-Path $prepared 'owned-results.private.json'}
            }
        }
        $seen.Add($id,$s);$ctx.Stages.Add($s)
    }
    if($ctx.Stages.Where({$_.Kind -eq 'OwnedRecoveryPrepare'}).Count -and $ctx.Stages.Where({$_.Kind -eq 'OwnedRecoveryRun'}).Count){throw 'Owned prepare and run require SEPARATE reviewed plans.'}
    if(@($ctx.Stages|Where-Object{$_.Kind -eq 'PowerShellSyntax'}).Count -ne 1 -or $ctx.Stages[0].Kind -ne 'PowerShellSyntax'){throw 'Schema1 requires one first syntax stage for all selected wrappers.'}
    # These stages share mutable bin/obj outputs: one ordered chain prevents packaging a later untested build.
    $sharedOutputOrder=@('SolutionRestore','SolutionBuild','DefaultRegression','PackedModules');$lastSharedOutput=-1
    foreach($s in $ctx.Stages){
        $rank=[Array]::IndexOf($sharedOutputOrder,$s.Kind)
        if($rank -ge 0){if($rank -le $lastSharedOutput){throw 'Shared-output stages must occur once in restore/build/regression/packed order.'};$lastSharedOutput=$rank}
        if($s.Kind -ne 'PowerShellSyntax' -and ($ctx.Stages[0].Kind -ne 'PowerShellSyntax' -or -not $s.Ancestors.Contains('PowerShellSyntax'))){throw 'Executable stages require an explicit dependency on the first syntax stage.'}
        $required=switch($s.Kind){'SolutionBuild'{@('SolutionRestore')};'DefaultRegression'{@('SolutionBuild')};'PackedModules'{@('SolutionBuild','DefaultRegression')};default{@()}}
        foreach($kind in $required){if(-not $s.Ancestors.Contains($kind)){throw 'Missing required build/regression dependency.'}}
    }
    foreach($script in $neededScripts){if(-not $syntaxPaths.Contains($script)){throw 'The syntax stage must include all selected first-party wrappers and verifier sources.'}}
    for($i=0;$i -lt $ctx.NewRoots.Count;$i++){foreach($inputRoot in $ctx.InputRoots){if(Overlap $ctx.NewRoots[$i] $inputRoot){throw 'A new verification destination overlaps selected source/cache/tool/input roots.'}};for($j=0;$j -lt $i;$j++){if(Overlap $ctx.NewRoots[$i] $ctx.NewRoots[$j]){throw 'New verification destinations must be mutually disjoint.'}}}
    foreach($pin in $ctx.Pins.Values){foreach($destination in $ctx.NewRoots){if(Inside $pin.Path $destination){throw 'A selected input lies inside a new output destination.'}}}
    return $ctx
}
function Recheck-Pins($Ctx){foreach($pin in $Ctx.Pins.Values){$now=Read-Stable $pin.Path $pin.Maximum;if($now.Sha256 -ne $pin.Sha256 -or $now.Bytes -ne $pin.Bytes){throw 'A prevalidated verification input changed.'}}}
function Recheck-StagePins($Ctx,$Stage){
    # Full closure hashes were checked before stage1. Canonical wrappers revalidate their complete closures.
    # Rehash the actual tool/script/config/declaration arguments here, avoiding N full tree scans per plan.
    $selected=@($Ctx.Dotnet,$Ctx.PowerShell,$Ctx.Helper,(Join-Path $Ctx.Repository 'global.json'),(Join-Path $Ctx.Repository 'Directory.Build.props'),(Join-Path $Ctx.Repository 'AppWrap.sln'),$Stage.Executable)+@($Stage.Arguments)+@($Ctx.FixedStageInputs.ToArray())
    foreach($path in $selected){if($path -and $Ctx.Pins.ContainsKey([string]$path)){$pin=$Ctx.Pins[[string]$path];$now=Read-Stable $pin.Path $pin.Maximum;if($now.Sha256 -ne $pin.Sha256 -or $now.Bytes -ne $pin.Bytes){throw 'Selected stage input changed after preflight.'}}}
}
function Write-PrivateReceipt($Ctx,$Value){
    $path=Join-Path $Ctx.Evidence 'receipt.json';$pending=Join-Path $Ctx.Evidence ('.receipt-'+[guid]::NewGuid().ToString('N')+'.tmp')
    $owner=Read-Stable (Join-Path $Ctx.Evidence '.verification-owner') 1024 -Content
    if([Text.Encoding]::UTF8.GetString($owner.Content) -ne $Ctx.Owner){throw 'Evidence ownership changed; receipt was not replaced.'}
    $text=$Value|ConvertTo-Json -Depth 32 -Compress;$bytes=[Text.Encoding]::UTF8.GetBytes($text)
    if($bytes.Length -gt 4194304){throw 'Private receipt exceeds4MiB; prior receipt and raw evidence retained.'}
    $stream=[IO.FileStream]::new($pending,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
    try{$stream.Write($bytes);$stream.Flush($true)}finally{$stream.Dispose()}
    if([IO.File]::Exists($path)){
        $actual=Read-Stable $path 4194304
        if(-not $Ctx.LastReceiptSha256 -or $actual.Sha256 -ne $Ctx.LastReceiptSha256){throw 'Receipt changed externally; prior and pending records retained.'}
        [IO.File]::Move($pending,$path,$true)
    }else{[IO.File]::Move($pending,$path)}
    $Ctx.LastReceiptSha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
}
function New-Evidence($Ctx){
    $null=Local-Path $Ctx.Evidence 'NewDirectory'
    if(-not ('AppWrapVerificationDirectoryV1' -as [type])){
        Add-Type -TypeDefinition @"
using System;using System.IO;using System.Runtime.InteropServices;
public static class AppWrapVerificationDirectoryV1{
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern bool CreateDirectoryW(string path,IntPtr security);
 public static void CreateNew(string path){if(!CreateDirectoryW(path,IntPtr.Zero))throw new IOException("New verification directory was not created; existing/uncertain path preserved.");}
}
"@
    }
    [AppWrapVerificationDirectoryV1]::CreateNew($Ctx.Evidence);$null=Local-Path $Ctx.Evidence 'Directory'
    $Ctx.Owner='AppWrapVerification:1:'+([guid]::NewGuid().ToString('N'))+':'+$Ctx.PlanIdentity.Sha256
    $stream=[IO.FileStream]::new((Join-Path $Ctx.Evidence '.verification-owner'),[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
    try{$bytes=[Text.Encoding]::UTF8.GetBytes($Ctx.Owner);$stream.Write($bytes);$stream.Flush($true)}finally{$stream.Dispose()}
}
function Syntax-Stage($Ctx,$Stage){
    $errors=[Collections.Generic.List[object]]::new();$budget=[Diagnostics.Stopwatch]::StartNew()
    foreach($path in $Stage.Scripts){
        if($budget.Elapsed.TotalSeconds -ge $Stage.Timeout){throw [TimeoutException]::new('Syntax stage exceeded its selected budget.')};$pin=$Ctx.Pins[$path];$before=Read-Stable $path 4194304
        if($before.Sha256 -ne $pin.Sha256){throw 'Syntax source changed.'}
        $tokens=$null;$syntaxErrors=$null;$null=[Management.Automation.Language.Parser]::ParseFile($path,[ref]$tokens,[ref]$syntaxErrors)
        foreach($syntaxIssue in $syntaxErrors){if($errors.Count -ge 512){throw 'Syntax error reporting budget exceeded.'};$message=$syntaxIssue.Message;if($message.Length -gt 512){$message=$message.Substring(0,512)};$errors.Add(@{Path=$path;Line=$syntaxIssue.Extent.StartLineNumber;Code=$syntaxIssue.ErrorId;Message=$message})}
        $after=Read-Stable $path 4194304;if($after.Sha256 -ne $pin.Sha256){throw 'Syntax source changed during parsing.'}
    }
    return @($errors.ToArray())
}
function Canonical-Receipt($Ctx,$Stage,$Run){
    $q=$Stage.Parameters;$observations=@{};$outputs=[Collections.Generic.List[object]]::new()
    switch($Stage.Kind){
        'SolutionRestore'{
            $config=Read-Stable (Join-Path $Ctx.Evidence 'Offline.Config') 65536
            if($config.Sha256 -ne $Ctx.OfflineConfigSha256){throw 'Explicit offline restore config changed.'}
            $observations.offlineConfigSha256=$config.Sha256
        }
        'SolutionBuild'{foreach($relative in $Stage.Artifacts){$identity=Read-Stable (Join-Path $Ctx.Repository $relative) 536870912;$outputs.Add(@{Path=$identity.Path;Sha256=$identity.Sha256;Bytes=$identity.Bytes})}}
        'DefaultRegression'{
            $out=Read-Stable (Join-Path $Run.runDirectory 'stdout.log') 4194304 -Content;$text=[Text.Encoding]::UTF8.GetString($out.Content)
            $terminalLines=[regex]::Matches($text,'(?m)^RESULT: ([0-9]+) checks passed\. Evidence: ([^\r\n]+)\r?$')
            if($terminalLines.Count -ne 1){throw 'Default suite produced no unique canonical terminal result.'}
            $directory=Local-Path $terminalLines[0].Groups[2].Value 'Directory';$boundary=Join-Path ([IO.Path]::GetDirectoryName($Ctx.Repository)) 'AppWrap-verification'
            if(-not (Inside $directory $boundary) -or [IO.Path]::GetFileName($directory) -notmatch '^\d{8}T\d{6}-[A-Fa-f0-9]{6}$'){throw 'Default suite result is outside its declared unique sibling boundary.'}
            $result=Read-Json (Join-Path $directory 'results.json') $null 4194304;$value=$result.Value
            if($value.passed -le 0 -or $value.passed -ne [long]::Parse($terminalLines[0].Groups[1].Value) -or $value.checks.Count -ne $value.passed -or $value.installersExecuted -ne $false -or (Local-Path $value.evidence 'Directory') -ne $directory){throw 'Default regression terminal receipt is incomplete.'}
            $observations=@{Count=$value.passed;Evidence=$directory;ReceiptSha256=$result.Identity.Sha256;DeclaredBoundary=$boundary;InstallersExecuted=$false}
        }
        'PackedModules'{
            $result=Read-Json $Stage.ReceiptPath $null 4194304;$v=$result.Value
            if($v.Passed -ne $true -or $v.Packages.Count -ne 4 -or $v.Steps.Count -ne 11 -or @($v.Steps|Where-Object{$_.exitCode -ne 0}).Count){throw 'Actual four-module packed consumer receipt is incomplete.'}
            $names=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach($package in $v.Packages){$path=Local-Path $package.Path 'File';$packageNameMatch=[regex]::Match([IO.Path]::GetFileName($path),'^AppWrap\.(Core|Generators|Imaging|Build)\..+\.nupkg$');if(-not (Inside $path $q.packageOutputDirectory) -or -not $packageNameMatch.Success -or -not $names.Add($packageNameMatch.Groups[1].Value)){throw 'Unexpected packed module receipt member.'};$file=Read-Stable $path 536870912;if($file.Sha256 -ne $package.Sha256){throw 'Packed module receipt hash changed.'};$outputs.Add(@{Path=$path;Sha256=$file.Sha256;Bytes=$file.Bytes})}
            $observations=@{ReceiptSha256=$result.Identity.Sha256;ActualModulePackages=4;ActualCanonicalSteps=$v.Steps.Count;Passed=$true}
        }
        'GuiQualification'{
            $result=Read-Json $Stage.ReceiptPath $null 4194304;$caller=Read-Json (Join-Path $q.runDirectory 'caller-result.json') $null 4194304;$cases=Read-Json $q.cases $q.casesSha256 4194304
            if($result.Value.status -ne 'DeclaredAssertionsPassed' -or $caller.Value.callerExitCode -ne 0 -or $caller.Value.exitCode -ne 0 -or $caller.Value.timedOut -ne $false -or $caller.Value.pipeFailure -or $result.Value.cases.Count -ne $cases.Value.cases.Count -or @($result.Value.cases|Where-Object{$_.outcome.exitCode -ne 0 -or $_.outcome.status -ne 'Passed' -or $_.outcome.timeoutOrOutputBudget -ne $false}).Count){throw 'Controlled GUI canonical receipts are incomplete.'}
            $expected=@($cases.Value.cases|ForEach-Object{$_.id}|Sort-Object);$actual=@($result.Value.cases|ForEach-Object{$_.id}|Sort-Object)
            if(($expected -join "`0") -ne ($actual -join "`0")){throw 'GUI selected case membership differs.'}
            $observations=@{ReceiptSha256=$result.Identity.Sha256;CallerReceiptSha256=$caller.Identity.Sha256;Cases=$actual;Scope='Detached controlled rendering only; not accessibility/native desktop certification.'}
        }
        'AutonomyQualification'{
            $result=Read-Json $Stage.ReceiptPath $null 4194304;$v=$result.Value
            if($v.status -ne 'PassedDeclaredOriginalFixtures' -or $v.results.Count -ne 8){throw 'Original isolated fixture batch is incomplete.'}
            foreach($family in @('inno','nsis','msi','zip')){$entry=@($v.results|Where-Object{$_.family -eq $family});if($entry.Count -ne 1 -or $entry[0].exitCode -ne 0 -or $entry[0].validation -ne 2){throw 'Original fixture family did not satisfy canonical completion.'}}
            $negative=@($v.results|Where-Object{$_.case -eq 'explicit-excluded-writes'})
            if($negative.Count -ne 1 -or $negative[0].exitCode -ne 4 -or $negative[0].validation -ne 3 -or @($negative[0].coverage|Where-Object{$_.Scope -eq 'UnmappedRuntimeWrites' -and $_.State -eq 3}).Count -ne 1){throw 'Expected negative was not proved by the canonical harness.'}
            $observations=@{ReceiptSha256=$result.Identity.Sha256;DeclaredCases=8;ExpectedNegativePassed=@('explicit-excluded-writes');Scope='Only original exercised offline owned-box scenarios.'}
        }
        'OwnedRecoveryPrepare'{
            $prepared=Read-Json $Stage.ReceiptPath $null 16777216;$config=Read-Json $q.configPath $q.configSha256 16777216
            if($prepared.Value.schemaVersion -ne 1 -or $prepared.Value.cases.Count -ne 31 -or $prepared.Value.configuration.owner -ne $config.Value.owner -or $prepared.Value.configuration.preparedRoot -ne $config.Value.preparedRoot){throw 'Owned preparation receipt is incomplete.'}
            $observations=@{PreparedManifestSha256=$prepared.Identity.Sha256;Cases=31;Execution='NotRun; generated PAL clones require a separate reviewed run plan.'}
        }
        'OwnedRecoveryRun'{
            $result=Read-Json $Stage.ReceiptPath $null 16777216
            if($result.Value.status -ne 'PassedDeclaredOwnedScenarios' -or $result.Value.failures -ne 0 -or $result.Value.cases.Count -ne 31 -or @($result.Value.cases|Where-Object{$_.status -eq 'FailedOrIncomplete'}).Count){throw 'Owned recovery qualification is incomplete.'}
            $observations=@{ReceiptSha256=$result.Identity.Sha256;DeclaredCases=31;Scope='Only original typed values/parents and reviewed phase boundaries.'}
        }
    }
    return @{Observations=$observations;Outputs=@($outputs.ToArray())}
}
function Invoke-SelectedStage($Ctx,$Stage){
    if($Stage.Kind -eq 'PowerShellSyntax'){
        $syntax=@(Syntax-Stage $Ctx $Stage)
        if($syntax.Count){return @{State='Failed';ExitCode=2;SyntaxErrors=$syntax}}
        return @{State='Passed';ExitCode=0;SyntaxFiles=$Stage.Scripts.Count;ChildStarted=$false}
    }
    $null=Local-Path $Stage.Executable 'File';$executableIdentity=Read-Stable $Stage.Executable 536870912;$startupIdentities=[Collections.Generic.List[object]]::new()
    if($Stage.Kind -eq 'DefaultRegression'){
        foreach($leaf in @('AppWrap.Tests.exe','AppWrap.Tests.dll','AppWrap.Tests.deps.json','AppWrap.Tests.runtimeconfig.json','AppWrap.Build.dll','AppWrap.Core.dll','AppWrap.Generators.dll')){$identity=Read-Stable (Join-Path ([IO.Path]::GetDirectoryName($Stage.Executable)) $leaf) 536870912;$startupIdentities.Add(@{Path=$identity.Path;Sha256=$identity.Sha256;Bytes=$identity.Bytes})}
    }
    $emitted=@(& $Ctx.Helper -ProjectPath $Ctx.Repository -Executable $Stage.Executable -ArgumentList ([string[]]$Stage.Arguments) -ArtifactPath ([string[]]$Stage.Artifacts) -TimeoutSeconds $Stage.Timeout)
    $actual=$LASTEXITCODE
    try{$run=Select-AppWrapVerificationResult $emitted}
    catch{$_.Exception.Data['ActualHelperExit']=$actual;$_.Exception.Data['EmittedTypes']=@($emitted|ForEach-Object{if($null -eq $_){'Null'}else{$_.GetType().FullName}});$_.Exception.Data['DeclaredRawLogsBoundary']=(Join-Path $Ctx.Toolkit 'runs');throw}
    $directory=Local-Path $run.runDirectory 'Directory'
    if(-not (Inside $directory (Join-Path $Ctx.Toolkit 'runs'))){throw 'Helper result is outside its declared evidence root.'}
    $onDisk=Read-Json (Join-Path $directory 'result.json') $null 4194304
    if($onDisk.Value.runnerExitCode -ne $run.runnerExitCode -or $onDisk.Value.processExitCode -ne $run.processExitCode -or $onDisk.Value.status -ne $run.status){throw 'Specific helper object and its durable receipt disagree.'}
    $base=@{Executable=$Stage.Executable;ExecutableSha256=$executableIdentity.Sha256;ExecutableBytes=$executableIdentity.Bytes;GeneratedStartupIdentities=@($startupIdentities.ToArray());Arguments=$Stage.Arguments;WorkingDirectory=$Ctx.Repository;HelperExitCode=$actual;RunnerExitCode=$run.runnerExitCode;ChildExitCode=$run.processExitCode;HelperStatus=$run.status;HelperReceiptSha256=$onDisk.Identity.Sha256;Stdout=(Join-Path $directory 'stdout.log');Stderr=(Join-Path $directory 'stderr.log');RawRunDirectory=$directory;ExitCode=2;State='Failed'}
    if($actual -eq 124 -or $run.runnerExitCode -eq 124 -or $run.status -eq 'TimedOut'){$base.State='TimedOut';$base.ExitCode=124;return $base}
    if($actual -eq 125 -or $null -eq $run.processExitCode){$base.State='Incomplete';$base.ExitCode=3;return $base}
    if($actual -ne 0 -or $run.runnerExitCode -ne 0 -or $run.processExitCode -ne 0 -or $run.status -ne 'Succeeded'){return $base}
    try{$canonical=Canonical-Receipt $Ctx $Stage $run;$base.Canonical=$canonical;$base.State='Passed';$base.ExitCode=0}
    catch{$base.State='Incomplete';$base.ExitCode=3;$base.CanonicalError=$_.Exception.Message}
    return $base
}
try{
    if(-not $IsWindows){throw 'This verifier requires PowerShell7 on Windows.'}
    Import-Module (Join-Path $ownTools 'AppWrap.Verification.psm1') -Force
    $context=Validate-Plan
    $selected=@($context.Stages|ForEach-Object{$_.Kind});$unselected=@($kinds|Where-Object{$_ -notin $selected}|ForEach-Object{@{Kind=$_;State='NotSelected'}})
    if(-not $Execute){[pscustomobject]@{SchemaVersion=1;State='Planned';PlanFileSha256=$context.PlanIdentity.Sha256;SelectedKinds=$selected;Unselected=$unselected;ChildProcessesStarted=0;ExecutionWorkspaceCreated=$false;Meaning='Valid plan only; no execution PASS.'}|ConvertTo-Json -Depth 8;exit 0}
    if(@($context.Stages|Where-Object{$_.Kind -ne 'PowerShellSyntax'}).Count -and -not $TrustedOwnedSource){throw 'Execute requires explicit command-line TrustedOwnedSource.'}
    if(@($context.Stages|Where-Object{$_.Kind -in $ownedKinds}).Count -and -not $AllowOwnedExecution){throw 'Owned execution requires explicit command-line AllowOwnedExecution.'}
    Recheck-Pins $context
    foreach($path in $context.NewRoots){$null=Local-Path $path 'NewDirectory'}
    $stageRecords=@($context.Stages|ForEach-Object{@{Id=$_.Id;Kind=$_.Kind;State='Planned';Dependencies=$_.Dependencies;TimeoutSeconds=$_.Timeout}})
    $receipt=@{SchemaVersion=1;State='Running';PlanFileSha256=$context.PlanIdentity.Sha256;PlanPathSha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($context.PlanIdentity.Path)));Repository=$context.Repository;SourceReference=@{Meaning='Explicit trusted checkout; declaration/script/input hashes are references, not a complete source-tree proof.';Declarations=@($context.Pins.Values|Where-Object{$_.Path -in @((Join-Path $context.Repository 'global.json'),(Join-Path $context.Repository 'Directory.Build.props'),(Join-Path $context.Repository 'AppWrap.sln'))})};StartedUtc=[DateTime]::UtcNow.ToString('o');FinishedUtc=$null;Selected=$stageRecords;Unselected=$unselected;InputIdentities=@($context.Pins.Values);RetainedPaths=@($context.Evidence);DeclaredWrites=@{Evidence=$context.Evidence;DevBuildRuns=(Join-Path $context.Toolkit 'runs');BuildOutputs='Selected checkout bin/obj only through canonical trusted commands';DefaultRegressionSibling=(Join-Path ([IO.Path]::GetDirectoryName($context.Repository)) 'AppWrap-verification');SelectedDestinations=@($context.NewRoots)};Limitations='No universal portability, accessibility, lifecycle or hostile-host confinement claim.'}
    if([Text.Encoding]::UTF8.GetByteCount(($receipt|ConvertTo-Json -Depth 32 -Compress)) -gt 4194304){throw 'Planned receipt exceeds its byte budget before workspace creation.'}
    New-Evidence $context;Write-PrivateReceipt $context $receipt
    if('SolutionRestore' -in $selected){
    $offline=Join-Path $context.Evidence 'Offline.Config';$feed=Join-Path $context.Evidence 'empty-feed';$null=[IO.Directory]::CreateDirectory($feed)
    $configText='<?xml version="1.0" encoding="utf-8"?><configuration><packageSources><clear/><add key="local-empty" value="'+[Security.SecurityElement]::Escape($feed)+'"/></packageSources><auditSources><clear/></auditSources></configuration>'
    $stream=[IO.FileStream]::new($offline,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
    try{$bytes=[Text.Encoding]::UTF8.GetBytes($configText);$stream.Write($bytes);$stream.Flush($true)}finally{$stream.Dispose()}
    $context.OfflineConfigSha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    }
    $settings=@{DOTNET_CLI_TELEMETRY_OPTOUT='1';DOTNET_SKIP_FIRST_TIME_EXPERIENCE='1';DOTNET_NOLOGO='1';DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE='1';MSBuildEnableWorkloadResolver='false';DOTNET_ADD_GLOBAL_TOOLS_TO_PATH='false';DOTNET_GENERATE_ASPNET_CERTIFICATE='false';NUGET_CERT_REVOCATION_MODE='offline';NuGetAudit='false';DOTNET_CLI_HOME=(Join-Path $context.Evidence 'sdk-home');NUGET_PACKAGES=$context.Cache;PATH=([IO.Path]::GetDirectoryName($context.Dotnet)+';'+[IO.Path]::GetDirectoryName($context.PowerShell)+';'+[Environment]::SystemDirectory+';'+[Environment]::GetFolderPath('Windows'))}
    foreach($key in $settings.Keys){$priorEnvironment[$key]=[Environment]::GetEnvironmentVariable($key,'Process');[Environment]::SetEnvironmentVariable($key,$settings[$key],'Process')}
    $exitCode=0;$failed=$false
    for($i=0;$i -lt $context.Stages.Count;$i++){
        $stage=$context.Stages[$i];$record=$stageRecords[$i]
        if($failed){$record.State='Blocked';continue}
        $record.State='Running';$record.StartedUtc=[DateTime]::UtcNow.ToString('o');Write-PrivateReceipt $context $receipt
        $watch=[Diagnostics.Stopwatch]::StartNew()
        try{Recheck-StagePins $context $stage;$outcome=Invoke-SelectedStage $context $stage;foreach($key in $outcome.Keys){$record[$key]=$outcome[$key]};if($outcome.State -ne 'Passed'){$failed=$true;$exitCode=$outcome.ExitCode}}
        catch [TimeoutException]{$record.State='TimedOut';$record.PrimaryError=$_.Exception.ToString();$exitCode=124;$failed=$true}
        catch [OperationCanceledException]{$record.State='Cancelled';$record.PrimaryError=$_.Exception.ToString();$exitCode=130;$failed=$true}
        catch [Management.Automation.PipelineStoppedException]{$record.State='Cancelled';$record.PrimaryError=$_.Exception.ToString();$exitCode=130;$failed=$true}
        catch{$record.State='Incomplete';$record.PrimaryError=$_.Exception.ToString();$record.ErrorData=@($_.Exception.Data.GetEnumerator()|ForEach-Object{@{Key=[string]$_.Key;Value=$_.Value}});$exitCode=3;$failed=$true}
        finally{$watch.Stop();$record.ElapsedMilliseconds=$watch.ElapsedMilliseconds;$record.FinishedUtc=[DateTime]::UtcNow.ToString('o');Write-PrivateReceipt $context $receipt}
    }
    $receipt.State=if($exitCode -eq 0){'Passed'}elseif($exitCode -eq 130){'Cancelled'}elseif($exitCode -eq 124){'TimedOut'}elseif($exitCode -eq 3){'Incomplete'}else{'Failed'}
    $receipt.FinishedUtc=[DateTime]::UtcNow.ToString('o');Write-PrivateReceipt $context $receipt
    [pscustomobject]@{SchemaVersion=1;State=$receipt.State;SelectedStages=$context.Stages.Count;UnselectedKinds=$unselected.Count;Meaning='Selected stages only; private receipts/raw logs retain precise limits.'}|ConvertTo-Json
}catch{
    $primary=$_
    if($receipt -and $context -and $context.Owner){
        $receipt.State='Incomplete';$receipt.PrimaryError=$primary.Exception.ToString();$receipt.FinishedUtc=[DateTime]::UtcNow.ToString('o')
        try{Write-PrivateReceipt $context $receipt}catch{[Console]::Error.WriteLine('Private receipt update failed; prior receipt, pending files and raw stage logs are retained. No cleanup attempted.')}
        [Console]::Error.WriteLine('PRIVATE retained evidence directory: '+$context.Evidence)
        $exitCode=3
    }else{$exitCode=if($primary.Exception -is [IO.FileNotFoundException] -or $primary.Exception -is [IO.DirectoryNotFoundException]){3}else{125}}
    [Console]::Error.WriteLine('Verification refused or incomplete. Existing evidence and outputs were preserved; no PASS is implied.')
}finally{foreach($entry in $priorEnvironment.GetEnumerator()){[Environment]::SetEnvironmentVariable($entry.Key,$entry.Value,'Process')}}
exit $exitCode
