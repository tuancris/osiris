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
  MessageBox MB_OK|MB_ICONEXCLAMATION "Save your changes and close all Osiris windows before continuing."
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

Var Stage
Var Updating
Function .onInit
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  IfErrors done
  StrCpy $Updating 1
  ClearErrors
  ${GetOptions} $0 "/WAITPID=" $1
  IfErrors legacy
  ; The current updater supplied the exact destination via NSIS /D=.
  System::Call 'kernel32::OpenProcess(i 0x100000, i 0, i r1) p.r2'
  StrCmp $2 0 done
  System::Call 'kernel32::WaitForSingleObject(p r2, i 60000) i.r3'
  System::Call 'kernel32::CloseHandle(p r2)'
  StrCmp $3 0 done
  MessageBox MB_OK|MB_ICONEXCLAMATION "Osiris did not exit. Close all project windows and retry the update."
  SetErrorLevel 2
  Abort
  legacy:
  ; Up to 0.2.12 only /S /UPDATE was sent, even for custom installations.
  ReadRegStr $2 HKCU "${UNINST}" "DisplayIcon"
  IfFileExists "$2" 0 done
  ${GetParent} "$2" $3
  StrCmp "$2" "$3\osiris.exe" 0 done
  StrCpy $INSTDIR "$3"
  done:
FunctionEnd

Section "Install"
  !insertmacro WaitForOsiris
  SetOutPath "$INSTDIR"
  ClearErrors
  GetTempFileName $Stage "$INSTDIR"
  IfErrors failed
  Delete "$Stage"
  CreateDirectory "$Stage"
  IfErrors failed
  SetOutPath "$Stage"
  File "${ROOT}\target\release\osiris.exe"
  File "${ROOT}\target\release\osiris_grammars.dll"
  IfErrors failed
  SetOutPath "$INSTDIR"
  ; Windows may still have an image mapped after its window disappears.
  StrCpy $4 100
  retry:
  ClearErrors
  IfFileExists "$INSTDIR\osiris.exe" 0 dll
  Rename "$INSTDIR\osiris.exe" "$Stage\old.exe"
  IfErrors busy
  dll:
  IfFileExists "$INSTDIR\osiris_grammars.dll" 0 replace
  Rename "$INSTDIR\osiris_grammars.dll" "$Stage\old.dll"
  IfErrors restoreRetry replace
  restoreRetry:
  IfFileExists "$Stage\old.exe" 0 busy
  ClearErrors
  Rename "$Stage\old.exe" "$INSTDIR\osiris.exe"
  IfErrors failed
  busy:
  Sleep 200
  IntOp $4 $4 - 1
  IntCmp $4 0 failed failed retry
  replace:
  ClearErrors
  Rename "$Stage\osiris_grammars.dll" "$INSTDIR\osiris_grammars.dll"
  IfErrors rollback
  Rename "$Stage\osiris.exe" "$INSTDIR\osiris.exe"
  IfErrors rollbackDll
  ExecWait '"$INSTDIR\osiris.exe" --verify-update=${VERSION}' $0
  IfErrors rollbackExe
  StrCmp $0 0 success
  rollbackExe:
  Delete "$INSTDIR\osiris.exe"
  rollbackDll:
  Delete "$INSTDIR\osiris_grammars.dll"
  rollback:
  IfFileExists "$Stage\old.dll" 0 +2
  Rename "$Stage\old.dll" "$INSTDIR\osiris_grammars.dll"
  IfFileExists "$Stage\old.exe" 0 failed
  Rename "$Stage\old.exe" "$INSTDIR\osiris.exe"
  failed:
  SetOutPath "$TEMP"
  StrCmp $Stage "" report
  Delete "$Stage\osiris.exe"
  Delete "$Stage\osiris_grammars.dll"
  RMDir "$Stage"
  report:
  MessageBox MB_OK|MB_ICONSTOP "Could not install Osiris ${VERSION} in $INSTDIR. Close all Osiris windows, check folder permissions and disk space, then run setup again."
  SetErrorLevel 3
  Abort
  success:
  Delete "$Stage\old.exe"
  Delete "$Stage\old.dll"
  RMDir "$Stage"
  File /oname=osiris-os.ico "${ROOT}\assets\osiris.ico"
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
  ${If} $Updating == 1
    ClearErrors
    Exec '"$INSTDIR\osiris.exe"'
    IfErrors 0 +2
    MessageBox MB_OK|MB_ICONEXCLAMATION "Updated successfully. Open $INSTDIR\osiris.exe to continue."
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
