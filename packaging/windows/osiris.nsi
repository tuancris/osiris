; Osiris installer (per-user, no admin). Build: makensis /DVERSION=x.y.z osiris.nsi
Unicode true
!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!define APP "Osiris"
!define ROOT "..\.."
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\Osiris"

Name "${APP} ${VERSION}"
OutFile "${ROOT}\target\dist\Osiris-${VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Osiris"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "${ROOT}\assets\osiris.ico"
UninstallIcon "${ROOT}\assets\osiris.ico"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!macro WaitForOsiris
  StrCpy $1 100
  waitForExit:
  FindWindow $0 "OsirisWorkbench"
  StrCmp $0 0 doneWaiting
  Sleep 150
  IntOp $1 $1 - 1
  IntCmp $1 0 stillRunning stillRunning waitForExit
  stillRunning:
  MessageBox MB_OK|MB_ICONEXCLAMATION "Save your changes and close all Osiris windows before continuing." /SD IDOK
  SetErrorLevel 2
  Abort
  doneWaiting:
!macroend
!define MUI_ICON "${ROOT}\assets\osiris.ico"
!define MUI_UNICON "${ROOT}\assets\osiris.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\osiris.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  ; Wait for a graceful exit. Never terminate another project.
  !insertmacro WaitForOsiris
  SetOutPath "$INSTDIR"
  ; Leftovers from earlier manual updates.
  Delete "$INSTDIR\osiris.exe.bak"
  Delete "$INSTDIR\osiris.previous"
  File "${ROOT}\target\release\osiris.exe"
  ; Large tree-sitter grammars, mapped on demand (build with --features split-grammars).
  File "${ROOT}\target\release\osiris_grammars.dll"
  File /oname=osiris-os.ico "${ROOT}\assets\osiris.ico"
  ; Map the new binaries once while the installer is still on screen: Windows Defender scans
  ; a new executable the first time it runs (3-8 s for osiris.exe). Doing it here means the
  ; user's first click opens Osiris in ~50 ms. --prewarm exits without creating a window.
  ExecWait '"$INSTDIR\osiris.exe" --prewarm'
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Osiris.lnk" "$INSTDIR\osiris.exe" "" "$INSTDIR\osiris-os.ico" 0
  CreateShortcut "$DESKTOP\Osiris.lnk" "$INSTDIR\osiris.exe" "" "$INSTDIR\osiris-os.ico" 0
  WriteRegStr HKCU "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Osiris"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\osiris.exe"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ; Drop the shell's cached icon for osiris.exe so Start, taskbar and desktop show the new one.
  nsExec::Exec 'ie4uinit.exe -show'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\osiris.exe"'
  ${EndIf}
SectionEnd

Section "Uninstall"
  !insertmacro WaitForOsiris
  nsExec::Exec 'schtasks /Delete /TN "Osiris Prewarm" /F'
  Delete "$INSTDIR\osiris.exe"
  Delete "$INSTDIR\osiris_grammars.dll"
  Delete "$INSTDIR\osiris-os.ico"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$INSTDIR\osiris.exe.bak"
  Delete "$INSTDIR\osiris.previous"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Osiris.lnk"
  Delete "$DESKTOP\Osiris.lnk"
  DeleteRegKey HKCU "${UNINST}"
SectionEnd
