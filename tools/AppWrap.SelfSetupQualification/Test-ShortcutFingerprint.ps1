#requires -Version 7.5
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'Common.ps1')
$passed=0
function Check([bool]$condition,[string]$name){if(-not$condition){throw $name};$script:passed++;Write-Output ('PASS '+$name)}
function State([string]$binaryHash){return @{links=@(@{path='owned.lnk';semantic=[ordered]@{target='owned.exe';arguments='';workingDirectory='owned';iconLocation='owned.exe,0';description='Owned';hotkey='';windowStyle=1}});registryAndShortcutFingerprint=@(@{kind='Registry';sha256='registry';view='Registry32'},@{kind='Shortcut';path='owned.lnk';sha256=$binaryHash;present=$true})}}
try{
 $a=State 'before';$b=State 'after'
 Check ((Get-ShippingReinstallFingerprint $a)-ceq(Get-ShippingReinstallFingerprint $b)) 'recreated link bytes preserve identical semantics'
 foreach($field in @('target','arguments','workingDirectory','iconLocation','description','hotkey','windowStyle')){$changed=State 'after';$changed.links[0].semantic[$field]='changed';Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $changed)) ('changed '+$field+' refused')}
 $changed=State 'after';$changed.registryAndShortcutFingerprint[0].sha256='changed';Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $changed)) 'changed registry bytes refused'
 $changed=State 'after';$changed.registryAndShortcutFingerprint+=@{kind='Path';path='foreign';present=$true};Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $changed)) 'changed membership refused'
 $a=State 'before';$b=State 'after'
 foreach($state in @($a,$b)){$state.links[0].path='Uninstall AppWrap.lnk';$state.registryAndShortcutFingerprint[1].path='Uninstall AppWrap.lnk';$state.links[0].target='C:\Temp\Owned\Uninstall.exe';$state.links[0].semantic.target='C:\Temp\Owned\Uninstall.exe'}
 $b.links[0].semantic.target='C:\temp\Owned\Uninstall.exe'
 Check ((Get-ShippingReinstallFingerprint $a)-ceq(Get-ShippingReinstallFingerprint $b)) 'uninstall target path casing is ordinal-ignore-case'
 $b.links[0].semantic.arguments='Changed';Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $b)) 'uninstall arguments remain exact';$b.links[0].semantic.arguments=''
 $b.links[0].semantic.description='owned';Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $b)) 'uninstall description remains case-sensitive';$b.links[0].semantic.description='Owned'
 $b.links[0].semantic.target='C:\Temp\Foreign\Uninstall.exe';Check ((Get-ShippingReinstallFingerprint $a)-cne(Get-ShippingReinstallFingerprint $b)) 'different uninstall target remains refused'
 Write-Output ('RESULT '+$passed+' checks passed; no installer or shortcut execution')
}finally{Close-QualificationLocks}
