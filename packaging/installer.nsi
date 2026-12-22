; Installs for the current user only, so it needs no administrator rights.
; Built by package.ps1, which passes VERSION, FILES (the folder to install) and OUTPUT.
Unicode true
!include MUI2.nsh
!include FileFunc.nsh

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Backdrift"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"

Name "Backdrift"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Backdrift"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Backdrift"
VIAddVersionKey "FileDescription" "Backdrift installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"

!define MUI_ICON "..\assets\backdrift.ico"
!define MUI_UNICON "..\assets\backdrift.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\backdrift.exe"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Programs that are running cannot be replaced.
!macro CloseBackdrift
    FindWindow $0 "" "Backdrift Library"
    ${If} $0 <> 0
        SendMessage $0 ${WM_CLOSE} 0 0 /TIMEOUT=3000
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\backdrift.exe"
        ExecWait '"$INSTDIR\backdrift.exe" quit'
        Sleep 1500
    ${EndIf}
!macroend

Section "Backdrift"
    SectionIn RO
    !insertmacro CloseBackdrift
    SetOutPath $INSTDIR
    File "${FILES}\backdrift.exe"
    File "${FILES}\backdrift-library.exe"
    File "${FILES}\LICENSE.txt"
    File "${FILES}\THIRD-PARTY-LICENSES.txt"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Backdrift.lnk" "$INSTDIR\backdrift.exe"

    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Backdrift"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\backdrift.exe"
    WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Backdrift contributors"
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "Web page wallpapers"
    SetOutPath $INSTDIR
    File "${FILES}\backdrift-web.exe"
    File "${FILES}\WebView2Loader.dll"
SectionEnd

Section "Uninstall"
    !insertmacro CloseBackdrift
    Delete "$INSTDIR\backdrift.exe"
    Delete "$INSTDIR\backdrift-library.exe"
    Delete "$INSTDIR\backdrift-web.exe"
    Delete "$INSTDIR\WebView2Loader.dll"
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\Backdrift.lnk"
    DeleteRegKey HKCU "${UNINSTALL}"
    ; "Start with Windows" may belong to another copy of the app.
    ReadRegStr $0 HKCU "${RUN}" "Backdrift"
    ${If} $0 == '"$INSTDIR\backdrift.exe" start'
        DeleteRegValue HKCU "${RUN}" "Backdrift"
    ${EndIf}
    DetailPrint "Your wallpapers are still in Videos\Backdrift, and your settings in $APPDATA\backdrift."
SectionEnd
