; AppWrap-Setup.nsi — per-user NSIS installer for AppWrap itself.
;
; Build (from the repository root, with the distribution folder assembled
; by tools/Publish-AppWrap.ps1):
;   makensis /DVERSION=<manifest version> /DFILEVERSION=<manifest fileVersion> /DPAYLOAD=<assembled distribution folder> /DOUTFILE=<output Setup.exe> ^
;            /DGUARD=<reviewed native guard> /DINSTALL_LIST=<generated install file list> /DUNINSTALL_LIST=<generated uninstall file list> tools/AppWrap-Setup.nsi
;
; VERSION, FILEVERSION, PAYLOAD, OUTFILE, GUARD, INSTALL_LIST and UNINSTALL_LIST are required.
; Publish-AppWrap.ps1 emits private reviewed install-list.nsh, uninstall-list.nsh and
; setup-compile-inputs.json from the exact distribution manifest. The list
; deletes only literal shipped paths and removes directories non-recursively.
; There is no wildcard or recursive fallback. User-added files survive.
;
; Data handling: AppWrap keeps its runtime state in a Data folder beside
; the executables (portable semantics). The uninstaller NEVER deletes
; $INSTDIR\Data or anything else it did not install; the final RMDir of
; $INSTDIR is non-recursive, so the folder stays in place whenever user
; data or user-added files remain.

Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "Pass /DVERSION from the reviewed distribution manifest (Directory.Build.props version)."
!endif
!ifndef FILEVERSION
  !error "Pass /DFILEVERSION as four numeric components from the reviewed distribution manifest."
!endif
!ifndef PAYLOAD
  !error "Pass /DPAYLOAD as the exact reviewed assembled distribution directory."
!endif
!ifndef OUTFILE
  !error "Pass /DOUTFILE as an explicit new setup output file."
!endif
!ifndef GUARD
  !error "Pass /DGUARD from the publisher reviewed setup-compile-inputs.json."
!endif
!ifndef INSTALL_LIST
  !error "Pass /DINSTALL_LIST from the publisher reviewed setup-compile-inputs.json."
!endif
!ifndef UNINSTALL_LIST
  !error "Pass /DUNINSTALL_LIST from the publisher's reviewed setup-compile-inputs.json."
!endif

Name "AppWrap"
Caption "AppWrap ${VERSION} Setup"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\AppWrap"
InstallDirRegKey HKCU "Software\AppWrap" "InstallDir"

VIProductVersion "${FILEVERSION}"
VIAddVersionKey "ProductName" "AppWrap"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${FILEVERSION}"
VIAddVersionKey "CompanyName" "SeanShaffer88"
VIAddVersionKey "FileDescription" "AppWrap ${VERSION} Setup"
VIAddVersionKey "LegalCopyright" "Copyright (c) Sean Shaffer. MIT License."

!include "MUI2.nsh"
!include "WordFunc.nsh"
!include "FileFunc.nsh"
!insertmacro VersionCompare

; --- Sandboxie-Plus bootstrap pin (pipeline stage 0) ---------------------
; These values mirror the ONE lock: SandboxieLock.Pinned in
; AppWrap.Core/Pipeline/PipelineLocks.cs, documented in docs/PIPELINE.md.
; Keep all three in sync. The x64 SHA-256 is the value independent mirrors
; compute for the file served from the official release; the Sandboxie
; project publishes no hash AppWrap can cite, so the lock marks it
; Unverified — the bootstrap still refuses a download that does not match
; it. No ARM64 hash is pinned, so on ARM64 hosts the bootstrap does NOT
; install automatically (it says so in the log and on the final page).
!define SBIE_VERSION "1.18.8"
!define SBIE_URL_X64 "https://github.com/sandboxie-plus/Sandboxie/releases/download/v1.18.8/Sandboxie-Plus-x64-v1.18.8.exe"
!define SBIE_URL_ARM64 "https://github.com/sandboxie-plus/Sandboxie/releases/download/v1.18.8/Sandboxie-Plus-ARM64-v1.18.8.exe"
!define SBIE_SHA256_X64 "f27078ff74a07906fd51476079e1a7a8f5e20c8bb75a9d2ae86169d47179ae76"
!define SBIE_SILENT_ARGS "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-"

Var SandboxieNote

!define MUI_ICON "..\AppWrap.Gui\Assets\AppWrap.ico"
!define MUI_UNICON "..\AppWrap.Gui\Assets\AppWrap.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\AppWrap.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open AppWrap"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_SHOW AppWrapFinishShow
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Check the entire absolute local ancestor chain before each intended write/removal.
; Installer allows only ERROR_FILE_NOT_FOUND/PATH_NOT_FOUND; all other uncertainty fails.
; Expected target type is in $R7 (0=file,16=directory,-1=either).
; This does not protect against a malicious concurrent administrator changing the chain.
!macro AppWrapPathCheck PREFIX MISSING_OK
Function ${PREFIX}AppWrapPathUnlinked
  Exch $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  StrCpy $4 "unsafe"
  StrLen $5 $0
  IntCmp $5 3 aw_path_done aw_path_done 0
  IntCmp $5 1000 0 0 aw_path_done
  StrCpy $1 $0 1 1
  StrCmp $1 ":" 0 aw_path_done
  StrCpy $1 $0 1 2
  StrCmp $1 "\" 0 aw_path_done
  ; Exact canonical form rejects relative/dot-component and doubled-separator spellings.
  System::Call 'kernel32::GetFullPathNameW(w r0,i 1024,w .r1,p 0)i .r2'
  IntCmp $2 0 aw_path_done aw_path_done 0
  IntCmp $2 1000 0 0 aw_path_done
  StrCmp $0 $1 0 aw_path_done
  StrCpy $1 $0 3
  System::Call 'kernel32::GetDriveTypeW(w r1)i .r2'
  IntCmp $2 2 aw_path_start 0 0
  IntCmp $2 3 0 aw_path_done aw_path_done
aw_path_start:
  ; Every component must avoid Win32 trailing-dot/space normalization.
  StrCpy $6 3
aw_component:
  StrCpy $1 $0 1 $6
  StrCmp $1 "" aw_component_end
  StrCmp $1 ":" aw_path_done
  StrCmp $1 "/" aw_path_done
  StrCmp $1 "?" aw_path_done
  StrCmp $1 "*" aw_path_done
  StrCmp $1 "<" aw_path_done
  StrCmp $1 ">" aw_path_done
  StrCmp $1 "|" aw_path_done
  StrCmp $1 "\" aw_component_end
  IntOp $6 $6 + 1
  Goto aw_component
aw_component_end:
  IntOp $2 $6 - 1
  StrCpy $3 $0 1 $2
  StrCmp $3 "\" aw_path_done
  StrCmp $3 "." aw_path_done
  StrCmp $3 " " aw_path_done
  StrCmp $1 "" aw_path_attrs_start
  IntOp $6 $6 + 1
  Goto aw_component
aw_path_attrs_start:
  StrCpy $1 $0
aw_path_attrs:
  System::Call 'kernel32::GetFileAttributesW(w r1)i .r2 ?e'
  Pop $3
  IntCmp $2 -1 aw_path_missing 0 0
  IntOp $3 $2 & 0x400
  IntCmp $3 0 0 aw_path_done aw_path_done
  IntOp $3 $2 & 0x10
  StrCmp $1 $0 0 aw_path_parent_type
  IntCmp $R7 -1 aw_path_next 0 0
  IntCmp $3 $R7 aw_path_next aw_path_done aw_path_done
aw_path_parent_type:
  IntCmp $3 16 aw_path_next aw_path_done aw_path_done
aw_path_missing:
!if ${MISSING_OK} = 1
  IntCmp $3 2 aw_path_next 0 0
  IntCmp $3 3 aw_path_next aw_path_done aw_path_done
!else
  Goto aw_path_done
!endif
aw_path_next:
  StrLen $2 $1
  IntCmp $2 3 aw_path_safe aw_path_done 0
aw_path_scan:
  IntOp $2 $2 - 1
  StrCpy $3 $1 1 $2
  StrCmp $3 "\" aw_path_parent aw_path_scan
aw_path_parent:
  IntCmp $2 2 0 0 +3
    StrCpy $1 $1 3
    Goto aw_path_attrs
  StrCpy $1 $1 $2
  Goto aw_path_attrs
aw_path_safe:
  StrCpy $4 "safe"
aw_path_done:
  StrCmp $4 "safe" +2
    DetailPrint "Unverified or linked filesystem path: $0"
  StrCpy $0 $4
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Exch $0
FunctionEnd
!macroend
!insertmacro AppWrapPathCheck "" 1
!insertmacro AppWrapPathCheck "un." 0

!macro AppWrapRequirePath PATH TYPE
  StrCpy $R7 ${TYPE}
  Push "${PATH}"
  Call AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" +4
    DetailPrint "Refused linked, nonlocal or unverified setup destination: ${PATH}"
    MessageBox MB_OK|MB_ICONSTOP "Setup refused an unsafe or unreadable destination: ${PATH}. Choose a regular local folder, remove junctions/links from intended paths, and retry. No automatic cleanup was attempted." /SD IDOK
    Abort
!macroend

!macro AppWrapRequireRelative RELATIVE TYPE LENGTH
  StrLen $R8 "$INSTDIR"
  IntOp $R9 999 - ${LENGTH}
  IntCmp $R8 $R9 +3 +3 0
    MessageBox MB_OK|MB_ICONSTOP "Selected installation path is too long for this payload. Choose a shorter local path." /SD IDOK
    Abort
  !insertmacro AppWrapRequirePath "$INSTDIR\${RELATIVE}" ${TYPE}
!macroend

Function AppWrapFinishShow
  ${If} $SandboxieNote != ""
    SendMessage $mui.FinishPage.Text ${WM_SETTEXT} 0 "STR:$SandboxieNote"
  ${EndIf}
FunctionEnd

; Writes one line to the install log (DetailPrint) and to
; $INSTDIR\Data\sandboxie-bootstrap.log. Expects the line in $SandboxieNote
; when it should also land on the final page; this function takes the line
; in $0 and preserves $SandboxieNote.
Function SbieLog
  ; The primary status stays visible even if the optional local log is unavailable.
  DetailPrint "$0"
  StrCpy $R7 16
  Push "$INSTDIR\Data"
  Call AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 aw_sbie_log_unavailable
  ClearErrors
  CreateDirectory "$INSTDIR\Data"
  IfErrors aw_sbie_log_unavailable
  StrCpy $R7 0
  Push "$INSTDIR\Data\sandboxie-bootstrap.log"
  Call AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 aw_sbie_log_unavailable
  ClearErrors
  FileOpen $9 "$INSTDIR\Data\sandboxie-bootstrap.log" a
  IfErrors aw_sbie_log_unavailable
  FileSeek $9 0 END
  IfErrors aw_sbie_log_close_failed
  FileWrite $9 "$0$\r$\n"
  IfErrors aw_sbie_log_close_failed
  FileClose $9
  IfErrors aw_sbie_log_unavailable
  Return
aw_sbie_log_close_failed:
  ; Closing is best effort and cannot replace the already displayed primary status.
  FileClose $9
aw_sbie_log_unavailable:
  DetailPrint "Optional bootstrap log is unavailable (linked, unreadable or unwritable Data path). The preceding result remains the primary status."
FunctionEnd

Function BootstrapSandboxie
  ; Detection: the official installer's uninstall key (AppId
  ; "Sandboxie-Plus"), the SbieSvc service key, and Start.exe on disk.
  ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Sandboxie-Plus_is1" "DisplayVersion"
  ReadRegStr $1 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Sandboxie-Plus_is1" "Inno Setup: App Path"
  ReadRegStr $2 HKLM "SYSTEM\CurrentControlSet\Services\SbieSvc" "ImagePath"
  ${If} $1 == ""
    StrCpy $1 "$PROGRAMFILES64\Sandboxie-Plus"
  ${EndIf}
  StrCpy $4 "absent" ; start.exe state
  ${If} ${FileExists} "$1\Start.exe"
    StrCpy $4 "present"
  ${EndIf}

  ${If} $2 != ""
  ${AndIf} $4 == "present"
    ${If} $0 == ""
      StrCpy $SandboxieNote "Sandboxie-Plus is installed (version unreadable; left as-is). Sandboxed profiling is available."
      StrCpy $0 "$SandboxieNote"
      Call SbieLog
      Return
    ${EndIf}
    ${VersionCompare} "$0" "${SBIE_VERSION}" $R0
    ${If} $R0 != 2
      StrCpy $SandboxieNote "Sandboxie-Plus $0 is installed and meets the pinned minimum ${SBIE_VERSION}. Sandboxed profiling is available."
      StrCpy $0 "$SandboxieNote"
      Call SbieLog
      Return
    ${EndIf}
    StrCpy $0 "Sandboxie-Plus $0 is older than the pinned ${SBIE_VERSION}; upgrading it for sandboxed profiling."
    Call SbieLog
  ${Else}
    StrCpy $0 "Sandboxie-Plus is not installed; installing the pinned ${SBIE_VERSION} for sandboxed profiling."
    Call SbieLog
  ${EndIf}

  ; Architecture: Sandboxie must match the host, not this installer.
  ReadRegStr $3 HKLM "SYSTEM\CurrentControlSet\Control\Session Manager\Environment" "PROCESSOR_ARCHITECTURE"
  ${If} $3 == "ARM64"
    StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed automatically: no ARM64 installer hash is pinned yet. AppWrap works without it; install Sandboxie-Plus ${SBIE_VERSION} (ARM64) manually to enable sandboxed profiling."
    StrCpy $0 "$SandboxieNote"
    Call SbieLog
    Return
  ${EndIf}

  ; Download + verify + silent-install via a small PowerShell script
  ; (PowerShell ships with every supported Windows). Exit codes:
  ; 0 installed, 10 download failed, 11 hash mismatch, 12 installer failed.
  ClearErrors
  InitPluginsDir
  IfErrors aw_sbie_script_failed
  ClearErrors
  FileOpen $9 "$PLUGINSDIR\sbie-bootstrap.ps1" w
  IfErrors aw_sbie_script_failed
  FileWrite $9 "$$ErrorActionPreference='Stop'$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "$$vendorInstaller=Join-Path -Path $$PSScriptRoot -ChildPath 'Sandboxie-Plus-x64-v${SBIE_VERSION}.exe'$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "try { Invoke-WebRequest -Uri '${SBIE_URL_X64}' -OutFile $$vendorInstaller -UseBasicParsing } catch { exit 10 }$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "$$h=(Get-FileHash -Algorithm SHA256 -LiteralPath $$vendorInstaller).Hash.ToLowerInvariant()$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "if($$h -ne '${SBIE_SHA256_X64}'){ exit 11 }$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "$$p=Start-Process -FilePath $$vendorInstaller -ArgumentList '${SBIE_SILENT_ARGS}' -WindowStyle Hidden -Wait -PassThru$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "if($$p.ExitCode -ne 0){ exit 12 }$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileWrite $9 "exit 0$\r$\n"
  IfErrors aw_sbie_script_close_failed
  FileClose $9
  IfErrors aw_sbie_script_failed
  ClearErrors
  StrCpy $R1 -1
  ExecWait '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\sbie-bootstrap.ps1"' $R1
  IfErrors aw_sbie_interpreter_failed
  ${If} $R1 == 0
    StrCpy $SandboxieNote "Sandboxie-Plus ${SBIE_VERSION} was installed for sandboxed profiling (download verified against its pinned SHA-256)."
  ${ElseIf} $R1 == 10
    StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: the download from the official release failed. AppWrap works without it; sandboxed profiling is unavailable until Sandboxie-Plus is installed."
  ${ElseIf} $R1 == 11
    StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: the downloaded installer's SHA-256 did not match the pinned value, so it was refused. AppWrap works without it; sandboxed profiling is unavailable."
  ${ElseIf} $R1 == 12
    StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: its installer reported a failure. AppWrap works without it; sandboxed profiling is unavailable until Sandboxie-Plus is installed."
  ${Else}
    StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: the bootstrap step failed (exit $R1). AppWrap works without it; sandboxed profiling is unavailable until Sandboxie-Plus is installed."
  ${EndIf}
  Goto aw_sbie_report
aw_sbie_script_close_failed:
  ; Preserve script-write failure even when this best-effort close also fails.
  FileClose $9
aw_sbie_script_failed:
  StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: its local bootstrap script could not be completely created or closed. Check TEMP permissions and free space, then retry the explicitly selected component. No script was executed. AppWrap remains installed; isolated execution needs a separately installed Sandboxie-Plus."
  Goto aw_sbie_report
aw_sbie_interpreter_failed:
  StrCpy $SandboxieNote "Sandboxie-Plus was NOT installed: the declared Windows PowerShell interpreter could not start. Check access to WindowsPowerShell/v1.0/powershell.exe and retry the explicitly selected component. No child exit code was received. AppWrap remains installed; isolated execution needs a separately installed Sandboxie-Plus."
aw_sbie_report:
  StrCpy $0 "$SandboxieNote"
  Call SbieLog
FunctionEnd


Function AppWrapPrepareSelectedRoot
  ; No destination mutation: extract only the reviewed native helper to private TEMP.
  !insertmacro AppWrapRequirePath "$INSTDIR" 16
  InitPluginsDir
  File "/oname=$PLUGINSDIR\AppWrap.UpgradeGuard.exe" "${GUARD}"
  ClearErrors
  StrCpy $R1 -1
  ExecWait '"$PLUGINSDIR\AppWrap.UpgradeGuard.exe" "$INSTDIR" "AppWrap.exe" "AppWrap.Cli.exe" root-relative' $R1
  IfErrors aw_own_guard_failed
  StrCmp $R1 0 aw_own_guard_done
aw_own_guard_failed:
  DetailPrint "Selected AppWrap destination preflight/close refused (code $R1)."
  MessageBox MB_OK|MB_ICONSTOP "AppWrap setup could not safely prepare the selected destination (code $R1). Save or cancel any open work in that copy, resolve destination links/access, then retry. Codes 2/3: path, identity or process access; 4: bounded inspection/close deadline; 5: inspection/resource failure. No installed payload files have been replaced. Setup never force-stops applications or closes copies elsewhere." /SD IDOK
  Abort
aw_own_guard_done:
FunctionEnd

Section "AppWrap" SecMain
  SectionIn RO

  Call AppWrapPrepareSelectedRoot
  ; Generated include preflights every exact destination before the first mutation,
  ; then checks each entry immediately before writing.
  !include "${INSTALL_LIST}"

  ; Start Menu shortcuts.
  !insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap" 16
  CreateDirectory "$SMPROGRAMS\AppWrap"
  !insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap\AppWrap.lnk" 0
  CreateShortcut "$SMPROGRAMS\AppWrap\AppWrap.lnk" "$INSTDIR\AppWrap.exe" "" "$INSTDIR\AppWrap.exe" 0
  !insertmacro AppWrapRequirePath "$SMPROGRAMS\AppWrap\Uninstall AppWrap.lnk" 0
  CreateShortcut "$SMPROGRAMS\AppWrap\Uninstall AppWrap.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\Uninstall.exe" 0

  !insertmacro AppWrapRequirePath "$INSTDIR\Uninstall.exe" 0
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  !insertmacro AppWrapRequirePath "$INSTDIR" 16
  ; Persist exactly the directory read by InstallDirRegKey on the next setup.
  ; A failure here is partial installation: payload/uninstaller may already exist.
  StrCpy $R6 "write remembered directory"
  ClearErrors
  WriteRegStr HKCU "Software\AppWrap" "InstallDir" "$INSTDIR"
  IfErrors aw_install_memory_failed
  StrCpy $R6 "read back remembered directory"
  ClearErrors
  ReadRegStr $R8 HKCU "Software\AppWrap" "InstallDir"
  IfErrors aw_install_memory_failed
  StrCpy $R6 "normalize remembered directory"
  ClearErrors
  GetFullPathName $R8 "$R8"
  IfErrors aw_install_memory_failed
  StrCpy $R6 "normalize selected directory"
  ClearErrors
  GetFullPathName $R9 "$INSTDIR"
  IfErrors aw_install_memory_failed
  StrCpy $R6 "compare remembered directory with selected directory"
  StrCmpS $R8 $R9 aw_install_memory_done
aw_install_memory_failed:
  DetailPrint "AppWrap setup could not $R6 for selected path $INSTDIR. Files may already have been installed; no rollback is claimed."
  MessageBox MB_OK|MB_ICONSTOP "AppWrap setup could not $R6. The selected directory was $INSTDIR. Files may already be installed there, but setup could not verify its remembered location. Resolve current-user registry access and retry. No rollback is claimed." /SD IDOK
  SetErrorLevel 13
  Abort
aw_install_memory_done:
  ; Per-user Add/Remove Programs registration.
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "DisplayName" "AppWrap"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "Publisher" "SeanShaffer88"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "DisplayIcon" "$INSTDIR\AppWrap.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap" "NoRepair" 1
SectionEnd

Section /o "Optional Sandboxie-Plus (download, driver, administrator approval)" SecSandboxie

  ; Explicit optional component. AppWrap's default installation and all builds stay offline.
  ; Selecting this component authorizes a network download and the vendor's driver/admin setup.
  Call BootstrapSandboxie
SectionEnd

Section "Uninstall"
  StrCpy $R7 -1
  ; Shortcuts and registration go first.
  Push "$SMPROGRAMS\AppWrap\AppWrap.lnk"
  Call un.AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 +2
    Delete "$SMPROGRAMS\AppWrap\AppWrap.lnk"
  Push "$SMPROGRAMS\AppWrap\Uninstall AppWrap.lnk"
  Call un.AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 +2
    Delete "$SMPROGRAMS\AppWrap\Uninstall AppWrap.lnk"
  Push "$SMPROGRAMS\AppWrap"
  Call un.AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 +2
    RMDir "$SMPROGRAMS\AppWrap"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AppWrap"
  DeleteRegKey HKCU "Software\AppWrap"

  ; The mandatory generated include contains only reviewed literal payload paths.
  ; Runtime checks preserve linked/unverified paths instead of following them.
  !include "${UNINSTALL_LIST}"

  Push "$INSTDIR\Uninstall.exe"
  Call un.AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 +2
    Delete "$INSTDIR\Uninstall.exe"
  Push "$INSTDIR"
  Call un.AppWrapPathUnlinked
  Pop $R9
  StrCmp $R9 "safe" 0 +2
    RMDir "$INSTDIR" ; Non-recursive: Data and all untracked files keep the directory.
SectionEnd

; Optional driver installation is off for interactive and unattended defaults.
; Unattended administrators may explicitly pass /INSTALLSANDBOXIE.
Function .onInit
  StrCpy $SandboxieNote "AppWrap installed offline. Optional isolated execution needs an existing Sandboxie-Plus installation; it never falls back to host execution."
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/INSTALLSANDBOXIE" $R1
  IfErrors +2
    SectionSetFlags ${SecSandboxie} 1
FunctionEnd
