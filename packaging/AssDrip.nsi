Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"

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

Function .onVerifyInstDir
  ${If} $PreviousDir != ""
  ${AndIf} $INSTDIR != $PreviousDir
    SetErrors
  ${EndIf}
FunctionEnd

Section "AssDrip"
  SetRegView 64
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File /r "${SOURCE}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\AssDrip.lnk" "$INSTDIR\assdrip.exe"
  WriteRegStr HKCU "${APPKEY}" "DisplayName" "AssDrip"
  WriteRegStr HKCU "${APPKEY}" "Publisher" "AssDrip"
  WriteRegStr HKCU "${APPKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${APPKEY}" "DisplayIcon" "$INSTDIR\assdrip.exe"
  WriteRegStr HKCU "${APPKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${APPKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${APPKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${APPKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${APPKEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  ReadRegStr $0 HKCU "${APPKEY}" "InstallLocation"
  ${If} $0 != $INSTDIR
    Abort
  ${EndIf}
  Delete "$SMPROGRAMS\AssDrip.lnk"
  DeleteRegKey HKCU "${APPKEY}"
  !include "${REMOVE_LIST}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
