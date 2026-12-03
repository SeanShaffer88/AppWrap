!ifndef APPWRAP_FIXTURE_ROOT
!error "APPWRAP_FIXTURE_ROOT must be the exact reviewed private fixture directory."
!endif
; Original read-only consumer fixture. Compile/run requires separate exact-input review.
Name "AppWrap INI Reader Qualification"
OutFile "${APPWRAP_FIXTURE_ROOT}\reader-fixture.exe"
RequestExecutionLevel user
SilentInstall silent
AutoCloseWindow true
!include LogicLib.nsh
!include FileFunc.nsh
!include TextFunc.nsh
!include WordFunc.nsh
!addincludedir "${APPWRAP_FIXTURE_ROOT}\include"
!include ForEachINIPair.nsh
!if ${NSIS_MAX_STRLEN} < 1024
!error "This short fixture requires at least 1024 UTF16 units."
!endif
Var LauncherFile
Var Receipt
Var PairKey
Var PairValue
Var Scalar
Var Records
Var Diagnostic
Var DiagnosticStep
Var DiagnosticError
Var DiagnosticLine
Var DiagnosticUnits
Var DiagnosticBytes
Var DiagnosticRecords

; Original bounded private branch evidence; restore the error flag being observed.
!macro Diagnostic STEP
    StrCpy $DiagnosticStep "${STEP}"
    StrCpy $DiagnosticError 0
    ${If} ${Errors}
        StrCpy $DiagnosticError 1
    ${EndIf}
    StrCpy $DiagnosticLine "$DiagnosticStep|error=$DiagnosticError|records=$Records|scalar=$Scalar|key=$PairKey|value=$PairValue$\r$\n" 1023
    StrLen $DiagnosticUnits $DiagnosticLine
    IntOp $DiagnosticUnits $DiagnosticUnits * 2
    IntOp $DiagnosticBytes $DiagnosticBytes + $DiagnosticUnits
    IntOp $DiagnosticRecords $DiagnosticRecords + 1
    ${If} $DiagnosticBytes > 32768
    ${OrIf} $DiagnosticRecords > 128
        SetErrorLevel 6
        Goto diagnostic_failed
    ${EndIf}
    ClearErrors
    FileWriteUTF16LE $Diagnostic $DiagnosticLine
    IfErrors diagnostic_failed
    ${If} $DiagnosticError == 1
        SetErrors
    ${Else}
        ClearErrors
    ${EndIf}
!macroend

!macro Pairs LABEL SECTION
    !insertmacro Diagnostic "${LABEL}-enumerate-${SECTION}"
    ${ForEachINIPair} "${SECTION}" $PairKey $PairValue
        IntOp $Records $Records + 1
        ${If} $Records > 64
            Goto failed
        ${EndIf}
        FileWriteUTF16LE $Receipt "${LABEL}|$PairKey|$PairValue$\r$\n"
        IfErrors failed
        !insertmacro Diagnostic "${LABEL}-pair"
    ${NextINIPair}
!macroend

!macro ScalarRead LABEL FILE SECTION KEY
    !insertmacro Diagnostic "${LABEL}-scalar-${SECTION}-${KEY}"
    ClearErrors
    ReadINIStr $Scalar "${APPWRAP_FIXTURE_ROOT}\${FILE}" "${SECTION}" "${KEY}"
    IfErrors failed
    IntOp $Records $Records + 1
    ${If} $Records > 64
        Goto failed
    ${EndIf}
    FileWriteUTF16LE $Receipt "${LABEL}|${KEY}|$Scalar$\r$\n"
    IfErrors failed
    !insertmacro Diagnostic "${LABEL}-scalar-written"
!macroend

!macro Exercise PREFIX FILE
    !insertmacro ScalarRead "${PREFIX}-scalar" "${FILE}" Launch ProgramExecutable
    StrCpy $LauncherFile "${APPWRAP_FIXTURE_ROOT}\${FILE}"
    StrCpy $_FEIP_FileHandle ""
    !insertmacro Pairs "${PREFIX}-first" Launch
    !insertmacro Pairs "${PREFIX}-last" Last
    !insertmacro Pairs "${PREFIX}-env1" Environment
    !insertmacro Pairs "${PREFIX}-registry" RegistryKeys
    !insertmacro Pairs "${PREFIX}-moves" DirectoriesMove
    !insertmacro Pairs "${PREFIX}-env2" Environment
    FileClose $_FEIP_FileHandle
    StrCpy $_FEIP_FileHandle ""
!macroend

Section
    ; Distinct infrastructure failure before any input/receipt operation.
    SetErrorLevel 6
    StrCpy $Records 0
    StrCpy $DiagnosticBytes 2
    StrCpy $DiagnosticRecords 0
    IfFileExists "$EXEDIR\reader-diagnostic.private.txt" done
    ClearErrors
    FileOpen $Diagnostic "$EXEDIR\reader-diagnostic.private.txt" w
    IfErrors done
    FileWriteByte $Diagnostic 255
    FileWriteByte $Diagnostic 254
    IfErrors diagnostic_failed
    !insertmacro Diagnostic Entry
    StrCmpS $EXEDIR "${APPWRAP_FIXTURE_ROOT}" root_matches
    !insertmacro Diagnostic RootMismatch
    Goto failed
root_matches:
    SetErrorLevel 4
    !insertmacro Diagnostic ReceiptOccupancyCheck
    IfFileExists "${APPWRAP_FIXTURE_ROOT}\actual.private.txt" failed
    !insertmacro Diagnostic ReceiptOpen
    ClearErrors
    FileOpen $Receipt "${APPWRAP_FIXTURE_ROOT}\actual.private.txt" w
    IfErrors failed
    FileWriteByte $Receipt 255
    FileWriteByte $Receipt 254
    IfErrors failed
    !insertmacro Exercise unicode canonical.ini
    !insertmacro Exercise legacy legacy.ini
    !insertmacro ScalarRead metadata metadata.ini Details Name
    !insertmacro ScalarRead metadata metadata.ini Details AppID
    !insertmacro ScalarRead installer installer.ini DownloadFiles DownloadURL
    FileClose $Receipt
    StrCpy $Receipt ""
    !insertmacro Diagnostic Completed
    FileClose $Diagnostic
    SetErrorLevel 0
    Goto done
failed:
    ; Never start a payload, touch registry or display an interactive error.
    SetErrorLevel 4
    ; Keep the already observed last step/error/values; no reread or retry.
    !insertmacro Diagnostic "$DiagnosticStep-failed"
    StrCmp $Receipt "" +2
    FileClose $Receipt
    FileClose $Diagnostic
    Goto done
diagnostic_failed:
    SetErrorLevel 6
    StrCmp $Receipt "" +2
    FileClose $Receipt
    StrCmp $Diagnostic "" +2
    FileClose $Diagnostic
done:
SectionEnd
