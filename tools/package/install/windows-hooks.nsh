!macro NSIS_HOOK_PREINSTALL
  IfFileExists "$INSTDIR\mp-install.exe" 0 done
  ExecWait '"$INSTDIR\mp-install.exe" prepare-upgrade' $0
  ${If} $0 != 0
    Abort "MoviePilot service could not be stopped for the upgrade."
  ${EndIf}
  done:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ExecWait '"$INSTDIR\mp-install.exe" install' $0
  ${If} $0 != 0
    Abort "MoviePilot service registration failed."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\mp-install.exe" uninstall' $0
  ${If} $0 != 0
    Abort "MoviePilot service removal failed."
  ${EndIf}
!macroend
