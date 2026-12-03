#requires -Version 7.0
<# .SYNOPSIS Author original per-user MSI database from an already built fixture and cabinet. Never installs it. #>
param([Parameter(Mandatory)][string]$PreparedRoot)
$ErrorActionPreference='Stop'
# Called only after Build-Prepared has pinned the complete flat source closure.
if(-not [IO.Path]::IsPathFullyQualified($PreparedRoot) -or $PreparedRoot.StartsWith('\\')){throw 'Use an exact local prepared root.'}
$PreparedRoot=[IO.Path]::GetFullPath($PreparedRoot)
for($parent=$PreparedRoot;$parent;$parent=[IO.Path]::GetDirectoryName($parent)){if(([IO.File]::GetAttributes($parent) -band [IO.FileAttributes]::ReparsePoint)){throw 'Linked prepared root refused.'}}
$identity=Get-Content -LiteralPath (Join-Path $PreparedRoot 'fixture.json') -Raw|ConvertFrom-Json
if($identity.appName -notmatch '^AWAutonomy[a-f0-9]{32}$'){throw 'Invalid original fixture identity.'}
$app=$identity.appName;$msi=Join-Path $PreparedRoot 'fixture.msi'
if(Test-Path -LiteralPath $msi){throw 'MSI output already exists.'}
$installer=New-Object -ComObject WindowsInstaller.Installer
$database=$null
try{
 $database=$installer.OpenDatabase($msi,3)
 function Sql([string]$Statement){$view=$database.OpenView($Statement);try{$view.Execute()}finally{$view.Close();[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)}}
 Sql 'CREATE TABLE `Property` (`Property` CHAR(72) NOT NULL, `Value` CHAR(0) LOCALIZABLE PRIMARY KEY `Property`)'
 Sql 'CREATE TABLE `Directory` (`Directory` CHAR(72) NOT NULL, `Directory_Parent` CHAR(72), `DefaultDir` CHAR(255) NOT NULL LOCALIZABLE PRIMARY KEY `Directory`)'
 Sql 'CREATE TABLE `Component` (`Component` CHAR(72) NOT NULL, `ComponentId` CHAR(38), `Directory_` CHAR(72) NOT NULL, `Attributes` SHORT NOT NULL, `Condition` CHAR(255), `KeyPath` CHAR(72) PRIMARY KEY `Component`)'
 Sql 'CREATE TABLE `Feature` (`Feature` CHAR(38) NOT NULL, `Feature_Parent` CHAR(38), `Title` CHAR(64) LOCALIZABLE, `Description` CHAR(255) LOCALIZABLE, `Display` SHORT, `Level` SHORT NOT NULL, `Directory_` CHAR(72), `Attributes` SHORT NOT NULL PRIMARY KEY `Feature`)'
 Sql 'CREATE TABLE `FeatureComponents` (`Feature_` CHAR(38) NOT NULL, `Component_` CHAR(72) NOT NULL PRIMARY KEY `Feature_`, `Component_`)'
 Sql 'CREATE TABLE `File` (`File` CHAR(72) NOT NULL, `Component_` CHAR(72) NOT NULL, `FileName` CHAR(255) NOT NULL LOCALIZABLE, `FileSize` LONG NOT NULL, `Version` CHAR(72), `Language` CHAR(20), `Attributes` SHORT, `Sequence` SHORT NOT NULL PRIMARY KEY `File`)'
 Sql 'CREATE TABLE `Media` (`DiskId` SHORT NOT NULL, `LastSequence` SHORT NOT NULL, `DiskPrompt` CHAR(64) LOCALIZABLE, `Cabinet` CHAR(255), `VolumeLabel` CHAR(32), `Source` CHAR(72) PRIMARY KEY `DiskId`)'
 Sql 'CREATE TABLE `InstallExecuteSequence` (`Action` CHAR(72) NOT NULL, `Condition` CHAR(255), `Sequence` SHORT PRIMARY KEY `Action`)'
 foreach($p in @{ProductCode=('{'+[guid]::NewGuid().ToString().ToUpperInvariant()+'}');UpgradeCode=('{'+[guid]::NewGuid().ToString().ToUpperInvariant()+'}');ProductName=$app;ProductVersion='1.0.0';ProductLanguage='1033';Manufacturer='AppWrap Original Qualification Fixture';INSTALLLEVEL='1';ALLUSERS='2';MSIINSTALLPERUSER='1'}.GetEnumerator()){Sql ('INSERT INTO `Property` (`Property`,`Value`) VALUES ('''+$p.Key+''','''+$p.Value+''')')}
 foreach($row in @(@('TARGETDIR',$null,'SourceDir'),@('LocalAppDataFolder','TARGETDIR','.'),@('Programs','LocalAppDataFolder','Programs'),@('INSTALLDIR','Programs',('AWAPP|'+$app)),@('BIN','INSTALLDIR','bin'))){$parent=if($row[1]){"'"+$row[1]+"'"}else{'NULL'};Sql ('INSERT INTO `Directory` (`Directory`,`Directory_Parent`,`DefaultDir`) VALUES ('''+$row[0]+''','+$parent+','''+$row[2]+''')')}
 $component='{'+[guid]::NewGuid().ToString().ToUpperInvariant()+'}'
 Sql ('INSERT INTO `Component` (`Component`,`ComponentId`,`Directory_`,`Attributes`,`KeyPath`) VALUES (''Main'','''+$component+''',''BIN'',256,''Probe'')')
 Sql 'INSERT INTO `Feature` (`Feature`,`Title`,`Level`,`Attributes`) VALUES (''Main'',''Owned fixture'',1,0)'
 Sql 'INSERT INTO `FeatureComponents` (`Feature_`,`Component_`) VALUES (''Main'',''Main'')'
 $exe=Get-Item -LiteralPath (Join-Path $PreparedRoot "payload/bin/$app.exe");$resource=Get-Item (Join-Path $PreparedRoot 'payload/bin/resource.txt')
 Sql ('INSERT INTO `File` (`File`,`Component_`,`FileName`,`FileSize`,`Version`,`Attributes`,`Sequence`) VALUES (''Probe'',''Main'',''probe.exe|'+$app+'.exe'','+$exe.Length+',''1.0.0.0'',512,1)')
 Sql ('INSERT INTO `File` (`File`,`Component_`,`FileName`,`FileSize`,`Attributes`,`Sequence`) VALUES (''Resource'',''Main'',''resource.txt'','+$resource.Length+',512,2)')
 Sql 'INSERT INTO `Media` (`DiskId`,`LastSequence`,`Cabinet`) VALUES (1,2,''#fixture.cab'')'
 foreach($action in @{ValidateProductID=700;CostInitialize=800;FileCost=900;CostFinalize=1000;InstallValidate=1400;InstallInitialize=1500;ProcessComponents=1600;UnpublishFeatures=1800;RemoveFiles=3500;InstallFiles=4000;RegisterProduct=6100;PublishFeatures=6300;PublishProduct=6400;InstallFinalize=6600}.GetEnumerator()){Sql ('INSERT INTO `InstallExecuteSequence` (`Action`,`Sequence`) VALUES ('''+$action.Key+''','+$action.Value+')')}
 $record=$installer.CreateRecord(2);$record.StringData(1)='fixture.cab';$record.SetStream(2,(Join-Path $PreparedRoot 'fixture.cab'))
 $view=$database.OpenView('INSERT INTO `_Streams` (`Name`,`Data`) VALUES (?,?)');try{$view.Execute($record)}finally{$view.Close();[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view);[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($record)}
 $summary=$database.SummaryInformation(20);try{$summary.Property(2)='Original AppWrap qualification fixture';$summary.Property(7)='x64;1033';$summary.Property(9)='{'+[guid]::NewGuid().ToString().ToUpperInvariant()+'}';$summary.Property(14)=200;$summary.Property(15)=2;$summary.Persist()}finally{[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($summary)}
 $database.Commit()
}finally{if($database){[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($database)};[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($installer)}
