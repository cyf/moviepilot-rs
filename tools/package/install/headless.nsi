Unicode true
!include "LogicLib.nsh"
!include "windows-hooks.nsh"
Name "MoviePilot Headless"
OutFile "${OUTPUT}"
RequestExecutionLevel admin
InstallDir "$PROGRAMFILES64\MoviePilot Headless"
Page instfiles
UninstPage instfiles

Section "MoviePilot"
  SetShellVarContext all
  !insertmacro NSIS_HOOK_PREINSTALL
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}\mpc.exe"
  File "${PAYLOAD}\mpd.exe"
  File "${PAYLOAD}\mp-install.exe"
  SetOutPath "$INSTDIR\compat\bridge"
  File "${BRIDGE}\*.py"
  SetOutPath "$INSTDIR"
  !insertmacro NSIS_HOOK_POSTINSTALL
  WriteUninstaller "$INSTDIR\uninstall-headless.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\MoviePilotHeadless" "DisplayName" "MoviePilot Headless"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\MoviePilotHeadless" "UninstallString" '"$INSTDIR\uninstall-headless.exe"'
SectionEnd

Section "Uninstall"
  !insertmacro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\mpc.exe"
  Delete "$INSTDIR\mpd.exe"
  Delete "$INSTDIR\mp-install.exe"
  Delete "$INSTDIR\uninstall-headless.exe"
  Delete "$INSTDIR\compat\bridge\*.py"
  RMDir "$INSTDIR\compat\bridge"
  RMDir "$INSTDIR\compat"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\MoviePilotHeadless"
SectionEnd
