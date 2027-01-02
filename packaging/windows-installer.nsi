; Submarine Windows installer — NSIS script.
; Per-user install: NO admin required (hard product constraint — most target
; users lack admin rights). Installs to %LOCALAPPDATA%\Submarine, registers
; a start-menu entry, optional autostart, and an uninstaller. Built in CI
; with makensis on the Windows runner; the version is injected with /D.
!ifndef VERSION
  !define VERSION "0.0.0-dev"
!endif

Name "Submarine"
OutFile "submarine-windows-x64-setup.exe"
Unicode true
; per-user install location — no elevation prompt ever
InstallDir "$LOCALAPPDATA\Submarine"
RequestExecutionLevel user

!include "MUI2.nsh"
!define MUI_ICON "packaging\submarine.ico"
!define MUI_UNICON "packaging\submarine.ico"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Upgrades must not fight a running instance: files in use silently fail
; to overwrite on Windows, and two copies of the engine fighting over the
; microphone is worse. Force-kill is the only correct option (a graceful
; close just hides the window to the tray) — and we remember whether
; Submarine was running so it comes back up after install.
Var WasRunning

Function .onInit
  StrCpy $WasRunning "0"
  ; /F is required: a graceful WM_CLOSE hits the close-to-tray interceptor
  ; and merely hides the window instead of exiting. Engine state survives a
  ; force kill by design — the app restores the running engine on launch.
  ; taskkill exit code 0 means a process matched and was terminated
  nsExec::Exec 'taskkill /F /IM submarine-ui.exe'
  Pop $0
  IntCmp $0 0 was_running check_engine check_engine
  was_running:
    StrCpy $WasRunning "1"
  check_engine:
  ; the engine child holds the audio devices regardless of UI state
  nsExec::Exec 'taskkill /F /IM submarine-live.exe'
  Pop $0
  ; give the audio stack a moment to release the devices
  Sleep 1500
FunctionEnd

Section "Install"
  SetOutPath "$INSTDIR"
  ; the CI packages the release binaries + runtime + models flat in this dir
  File /r "payload\*.*"
  File "packaging\submarine.ico"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; start-menu entry with the proper icon
  CreateDirectory "$SMPROGRAMS\Submarine"
  CreateShortcut "$SMPROGRAMS\Submarine\Submarine.lnk" "$INSTDIR\submarine-ui.exe" "" "$INSTDIR\submarine.ico" 0
  CreateShortcut "$SMPROGRAMS\Submarine\Uninstall.lnk" "$INSTDIR\uninstall.exe"

  ; desktop shortcut — the discoverable launch point non-technical users
  ; look for first; start-menu entries alone get lost
  CreateShortcut "$DESKTOP\Submarine.lnk" "$INSTDIR\submarine-ui.exe" "" "$INSTDIR\submarine.ico" 0

  ; per-user uninstall registration so the app appears in Windows Settings
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine" "DisplayName" "Submarine"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine" "DisplayIcon" "$INSTDIR\submarine.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine" "UninstallString" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine" "Publisher" "Submarine contributors"

  ; upgrade flow: if Submarine was running when the installer started, bring
  ; it back exactly where the user left off — an update should feel like a
  ; refresh, not a shutdown. Detached so the installer never waits on it.
  StrCmp $WasRunning "1" 0 done_relaunch
    Exec '"$INSTDIR\submarine-ui.exe"'
  done_relaunch:
SectionEnd

Section "Uninstall"
  ; a running instance would lock the binaries and silently survive the
  ; uninstall — kill both the UI and the engine first
  nsExec::Exec 'taskkill /F /IM submarine-ui.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /IM submarine-live.exe'
  Pop $0
  Sleep 1000
  ; user data (enrollments, settings) lives in %APPDATA%\submarine — left in
  ; place deliberately: reinstalling should not destroy voice enrollments
  Delete "$INSTDIR\*.*"
  RMDir /r "$INSTDIR"
  Delete "$SMPROGRAMS\Submarine\*.lnk"
  RMDir "$SMPROGRAMS\Submarine"
  Delete "$DESKTOP\Submarine.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine"
SectionEnd
