Unicode true
!include LogicLib.nsh
!include x64.nsh

!ifndef BUNDLE
  !error "Set BUNDLE to the Forby release directory."
!endif
!ifndef OUTPUT_EXE
  !error "Set OUTPUT_EXE to the installer path."
!endif
!ifndef FORBY_VERSION
  !error "Set FORBY_VERSION from Cargo.toml."
!endif

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Forby"
!define AUTOSTART_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "Forby ${FORBY_VERSION}"
Icon "..\assets\forby\activity.ico"
UninstallIcon "..\assets\forby\activity.ico"
OutFile "${OUTPUT_EXE}"
InstallDir "$PROGRAMFILES64\Forby"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 64

VIProductVersion "${FORBY_VERSION}.0"
VIAddVersionKey "ProductName" "Forby"
VIAddVersionKey "FileDescription" "Forby Setup"
VIAddVersionKey "FileVersion" "${FORBY_VERSION}"
VIAddVersionKey "ProductVersion" "${FORBY_VERSION}"
VIAddVersionKey "LegalCopyright" "Forby contributors"

Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_OK|MB_ICONSTOP "This build requires Windows x64."
    Abort
  ${EndIf}
  SetShellVarContext all
  SetRegView 64
  StrCpy $INSTDIR "$PROGRAMFILES64\Forby"
FunctionEnd

!macro RemoveTunService
  ReadRegDWORD $0 HKLM "${UNINSTALL_KEY}" "TunService"
  ${If} $0 == 1
    ClearErrors
    ExecWait '"$INSTDIR\Forby.exe" --remove-tun-service' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      MessageBox MB_OK|MB_ICONSTOP "Could not remove the network service (code $0)." /SD IDOK
      SetErrorLevel 1
      Abort
    ${EndIf}
  ${EndIf}
!macroend

Section "Forby"
  !insertmacro RemoveTunService
  SetOverwrite try
  ClearErrors
  SetOutPath "$INSTDIR"
  File "${BUNDLE}\Forby.exe"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONEXCLAMATION "Exit Forby from the system tray and try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  File "${BUNDLE}\vcruntime140.dll"
  File "${BUNDLE}\NOTICES.txt"
  SetOutPath "$INSTDIR\xray"
  File "${BUNDLE}\xray\xray.exe"
  File "${BUNDLE}\xray\wintun.dll"
  File "${BUNDLE}\xray\geosite.dat"
  File "${BUNDLE}\xray\geoip.dat"
  File "${BUNDLE}\xray\LICENSE"
  File "${BUNDLE}\xray\LICENSE-Wintun"
  SetOutPath "$INSTDIR"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "Could not install the Forby files." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  ; Keep the original file contents and paths even on drives without LZX support.
  nsExec::ExecToLog '"$SYSDIR\compact.exe" /C /EXE:LZX /I /Q "$INSTDIR\Forby.exe" "$INSTDIR\NOTICES.txt" "$INSTDIR\vcruntime140.dll" "$INSTDIR\xray\xray.exe" "$INSTDIR\xray\wintun.dll" "$INSTDIR\xray\geosite.dat" "$INSTDIR\xray\geoip.dat"'
  Pop $0
  ClearErrors
  ExecWait '"$INSTDIR\Forby.exe" --install-tun-service' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    MessageBox MB_OK|MB_ICONSTOP "Could not register the network service (code $0)." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "TunService" 1
  CreateShortcut "$SMPROGRAMS\Forby.lnk" "$INSTDIR\Forby.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "Forby"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${FORBY_VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  !insertmacro RemoveTunService
  ClearErrors
  Delete "$INSTDIR\Forby.exe"
  IfErrors 0 +3
    MessageBox MB_OK|MB_ICONEXCLAMATION "Exit Forby from the system tray and try again."
    Abort
  Delete "$SMPROGRAMS\Forby.lnk"
  DeleteRegValue HKCU "${AUTOSTART_KEY}" "Forby"
  DeleteRegValue HKCU "${AUTOSTART_KEY}" "NetHelper"
  Delete "$INSTDIR\NOTICES.txt"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\xray\xray.exe"
  Delete "$INSTDIR\xray\wintun.dll"
  Delete "$INSTDIR\xray\geosite.dat"
  Delete "$INSTDIR\xray\geoip.dat"
  Delete "$INSTDIR\xray\LICENSE"
  Delete "$INSTDIR\xray\LICENSE-Wintun"
  RMDir "$INSTDIR\xray"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UNINSTALL_KEY}"
SectionEnd
