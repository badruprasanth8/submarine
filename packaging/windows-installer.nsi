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
SectionEnd

Section "Uninstall"
  ; user data (enrollments, settings) lives in %APPDATA%\submarine — left in
  ; place deliberately: reinstalling should not destroy voice enrollments
  Delete "$INSTDIR\*.*"
  RMDir /r "$INSTDIR"
  Delete "$SMPROGRAMS\Submarine\*.lnk"
  RMDir "$SMPROGRAMS\Submarine"
  Delete "$DESKTOP\Submarine.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submarine"
SectionEnd
