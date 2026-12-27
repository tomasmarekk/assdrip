Unicode true
ManifestDPIAware true
RequestExecutionLevel user
AllowSkipFiles off
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"

; A 32-bit installer must use the Sysnative alias to check 64-bit System32.
!if ${NSIS_PTR_SIZE} = 4
  !define NATIVE_SYSTEM_DIR "$WINDIR\Sysnative"
!else
  !define NATIVE_SYSTEM_DIR "$SYSDIR"
!endif

!define APPKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AssDrip"
Name "AssDrip"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\AssDrip"
BrandingText "AssDrip ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "AssDrip"
VIAddVersionKey "CompanyName" "AssDrip"
VIAddVersionKey "FileDescription" "AssDrip Setup"
VIAddVersionKey "LegalCopyright" "Copyright AssDrip"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_ICON "${APPICON}"
!define MUI_UNICON "${APPICON}"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE RequireInstallDestination
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\assdrip.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var PreviousDir
Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "AssDrip requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  ${IfNot} ${FileExists} "${NATIVE_SYSTEM_DIR}\VCRUNTIME140.dll"
  ${OrIfNot} ${FileExists} "${NATIVE_SYSTEM_DIR}\VCRUNTIME140_1.dll"
    MessageBox MB_OK|MB_ICONSTOP "AssDrip requires the Microsoft Visual C++ v14 Redistributable (x64).$\r$\n$\r$\nInstall or repair the latest x64 package from Microsoft, then run Setup again.$\r$\nhttps://aka.ms/vc14/vc_redist.x64.exe" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  SetRegView 64
  ReadRegStr $0 HKCU "Software\AssDrip\Installer" "InstallLocation"
  ${If} $0 != ""
    MessageBox MB_OK|MB_ICONSTOP "Please uninstall the previous MSI edition of AssDrip in Settings > Apps before running Setup." /SD IDOK
    Abort
  ${EndIf}
  ReadRegStr $PreviousDir HKCU "${APPKEY}" "InstallLocation"
  ${If} $PreviousDir != ""
    StrCpy $INSTDIR $PreviousDir
  ${EndIf}
FunctionEnd

; Check again before extraction. Silent setup skips the directory page, and a
; destination may change after the user leaves that page. Only the registered
; installation may be repaired in place. Never erase an interrupted first
; install to make room for a retry.
Function RequireInstallDestination
  Push $0
  Push $1
  ${If} $INSTDIR == ""
    Goto blocked
  ${EndIf}
  ${If} $PreviousDir != ""
  ${AndIf} $INSTDIR != $PreviousDir
    Goto blocked
  ${EndIf}
  StrCpy $0 $INSTDIR
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
  Pop $0
  ${If} $1 == -1
    ; ERROR_FILE_NOT_FOUND or ERROR_PATH_NOT_FOUND. Fail closed on access errors.
    ${If} $0 == 2
    ${OrIf} $0 == 3
      Goto allowed
    ${EndIf}
    Goto blocked
  ${EndIf}
  ; Require a directory (0x10) and reject reparse points (0x400).
  IntOp $1 $1 & 0x410
  ${If} $1 != 16
    Goto blocked
  ${EndIf}
  ${If} $PreviousDir != ""
    Goto allowed
  ${EndIf}
  StrCpy $0 $INSTDIR
  System::Call 'shlwapi::PathIsDirectoryEmptyW(w r0) i.r1'
  ${If} $1 != 0
    Goto allowed
  ${EndIf}
blocked:
  Pop $1
  Pop $0
  MessageBox MB_OK|MB_ICONSTOP "Choose an empty folder for a new installation or use the registered AssDrip folder for a repair.$\r$\nIf a first installation was interrupted, preserve its files and choose another empty folder." /SD IDOK
  ${If} ${Silent}
    SetErrorLevel 1
  ${EndIf}
  Abort
allowed:
  Pop $1
  Pop $0
FunctionEnd

; A fresh directory is both a same-volume staging area and a setup lock.
; Never consume or delete a directory left by another process or a crash.
!define UPDATE_DIR "$INSTDIR\.assdrip-update"
Var PreviousApp
Var PreviousKernel

; A repair or removal must not follow an existing junction inside the
; installation. Check the same package paths before touching either binary.
!macro CheckPayloadPath NAME KIND
  StrCpy $0 "$INSTDIR\${NAME}"
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
  Pop $0
  ${If} $1 == -1
    ${If} $0 != 2
    ${AndIf} $0 != 3
      Goto unsafe_path
    ${EndIf}
  ${Else}
    ; Only a normal directory (16) or a normal file (0) of the expected kind.
    IntOp $1 $1 & 0x410
    ${If} $1 != ${KIND}
      Goto unsafe_path
    ${EndIf}
  ${EndIf}
!macroend

!macro SavePrevious NAME BACKUP PRESENT FAILURE
  StrCpy $0 "$INSTDIR\${NAME}"
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
  Pop $0
  ${If} $1 == -1
    ; A first install or a repair can be missing either file.
    ${If} $0 != 2
      Goto ${FAILURE}
    ${EndIf}
  ${Else}
    ; Leave read-only files, directories and reparse points untouched.
    IntOp $1 $1 & 0x411
    ${If} $1 != 0
      Goto ${FAILURE}
    ${EndIf}
    Rename "$INSTDIR\${NAME}" "${UPDATE_DIR}\${BACKUP}"
    IfErrors ${FAILURE}
    StrCpy ${PRESENT} 1
  ${EndIf}
!macroend

Function InstallPayload
  !include "${CHECK_LIST}"
  StrCpy $0 "${UPDATE_DIR}"
  System::Call 'kernel32::CreateDirectoryW(w r0, p 0) i.r1'
  ${If} $1 == 0
    Goto preserve
  ${EndIf}
  ClearErrors
  SetOverwrite try
  File /oname=.assdrip-update\app.new "${SOURCE}\assdrip.exe"
  IfErrors failed
  File /oname=.assdrip-update\kernel.new "${SOURCE}\ad_core.dll"
  IfErrors failed

  ; Withdraw the EXE first and publish it last. No launchable path ever
  ; pairs one build's executable with the other build's DLL.
  !insertmacro SavePrevious assdrip.exe app.old $PreviousApp failed
  !insertmacro SavePrevious ad_core.dll kernel.old $PreviousKernel restore_app
  File /r /x assdrip.exe /x ad_core.dll "${SOURCE}\*"
  IfErrors restore_kernel
  SetOverwrite on
  Rename "${UPDATE_DIR}\kernel.new" "$INSTDIR\ad_core.dll"
  IfErrors restore_kernel
  Rename "${UPDATE_DIR}\app.new" "$INSTDIR\assdrip.exe"
  IfErrors withdraw_kernel
  Delete "${UPDATE_DIR}\app.old"
  Delete "${UPDATE_DIR}\kernel.old"
  RMDir "${UPDATE_DIR}"
  IfErrors preserve
  Return

withdraw_kernel:
  ClearErrors
  Rename "$INSTDIR\ad_core.dll" "${UPDATE_DIR}\kernel.new"
  IfErrors preserve
restore_kernel:
  ${If} $PreviousKernel == 1
    ClearErrors
    Rename "${UPDATE_DIR}\kernel.old" "$INSTDIR\ad_core.dll"
    IfErrors preserve
  ${EndIf}
restore_app:
  ${If} $PreviousApp == 1
    ClearErrors
    Rename "${UPDATE_DIR}\app.old" "$INSTDIR\assdrip.exe"
    IfErrors preserve
  ${EndIf}
failed:
  ClearErrors
  Delete "${UPDATE_DIR}\app.new"
  Delete "${UPDATE_DIR}\kernel.new"
  RMDir "${UPDATE_DIR}"
  IfErrors preserve
  SetErrors
  Return
unsafe_path:
  MessageBox MB_OK|MB_ICONSTOP "Setup found an unexpected file or redirected folder in the installation. Restore the original folder layout before retrying." /SD IDOK
  SetErrorLevel 1
  Abort
preserve:
  MessageBox MB_OK|MB_ICONSTOP "Setup could not safely complete the update. Close all installers. If ${UPDATE_DIR} remains, move it aside intact and run Setup again before launching AssDrip." /SD IDOK
  SetErrorLevel 1
  Abort
FunctionEnd

Section "AssDrip"
  SetRegView 64
  SetShellVarContext current
  Call RequireInstallDestination
  ClearErrors
  SetOutPath "$INSTDIR"
  IfErrors write_failed
  Call InstallPayload
  IfErrors write_failed
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors write_failed
  CreateShortcut "$SMPROGRAMS\AssDrip.lnk" "$INSTDIR\assdrip.exe"
  IfErrors write_failed
  WriteRegStr HKCU "${APPKEY}" "DisplayName" "AssDrip"
  WriteRegStr HKCU "${APPKEY}" "Publisher" "AssDrip"
  WriteRegStr HKCU "${APPKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${APPKEY}" "DisplayIcon" "$INSTDIR\assdrip.exe"
  WriteRegStr HKCU "${APPKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${APPKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${APPKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${APPKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${APPKEY}" "NoRepair" 1
  IfErrors write_failed
  Goto complete
write_failed:
  MessageBox MB_OK|MB_ICONSTOP "Setup could not write all AssDrip files. Close AssDrip and retry setup before using the application." /SD IDOK
  SetErrorLevel 1
  Abort
complete:
SectionEnd

; Use the same lock on removal. An uninstaller pointed at a replaced
; folder or an interrupted repair must not remove files through that path.
Function un.TakePair
  StrCpy $0 $INSTDIR
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1'
  IntOp $1 $1 & 0x410
  ${If} $1 != 16
    Goto blocked
  ${EndIf}
  !include "${CHECK_LIST}"
  StrCpy $0 "${UPDATE_DIR}"
  System::Call 'kernel32::CreateDirectoryW(w r0, p 0) i.r1'
  ${If} $1 == 0
    Goto blocked
  ${EndIf}
  ClearErrors
  !insertmacro SavePrevious assdrip.exe app.old $PreviousApp failed
  !insertmacro SavePrevious ad_core.dll kernel.old $PreviousKernel restore_app
  Return

restore_app:
  ${If} $PreviousApp == 1
    ClearErrors
    Rename "${UPDATE_DIR}\app.old" "$INSTDIR\assdrip.exe"
    IfErrors blocked
  ${EndIf}
failed:
  RMDir "${UPDATE_DIR}"
unsafe_path:
blocked:
  MessageBox MB_OK|MB_ICONSTOP "Uninstall could not safely remove the application. Close AssDrip and Setup, and check the installation folder before retrying." /SD IDOK
  SetErrorLevel 1
  Abort
FunctionEnd

Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  ReadRegStr $0 HKCU "${APPKEY}" "InstallLocation"
  ${If} $0 != $INSTDIR
    Abort
  ${EndIf}
  Call un.TakePair
  Delete "$SMPROGRAMS\AssDrip.lnk"
  DeleteRegKey HKCU "${APPKEY}"
  !include "${REMOVE_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "${UPDATE_DIR}\app.old"
  Delete "${UPDATE_DIR}\kernel.old"
  RMDir "${UPDATE_DIR}"
  RMDir "$INSTDIR"
SectionEnd
