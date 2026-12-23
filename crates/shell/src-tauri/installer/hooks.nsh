; sofa's own steps around Tauri's NSIS installer (tauri.installer.json: installerHooks).
; Tauri copies sofa-shell.exe plus the resources (agent, PIN-pad service, driver setups) to
; $INSTDIR (C:\Program Files\sofa, where the service also keeps its logs and TV config).

!include LogicLib.nsh

; Files in use cannot be replaced: stop sofa in every session and the PIN-pad service.
!macro SOFA_STOP
  nsExec::Exec 'taskkill /F /T /IM sofa-agent.exe'
  nsExec::Exec 'taskkill /F /IM sofa-shell.exe'
  ${If} ${FileExists} "$INSTDIR\sofa-logon.exe"
    nsExec::ExecToLog '"$INSTDIR\sofa-logon.exe" uninstall'
  ${EndIf}
  nsExec::Exec 'taskkill /F /IM sofa-logon.exe'
!macroend

; Run a bundled driver setup (Advanced Installer: /exenoui /qn = no UI) when the driver's
; service is not there yet.
!macro SOFA_DRIVER NAME SETUP ARGS
  ClearErrors
  ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\${NAME}" "ImagePath"
  ${If} ${Errors}
  ${AndIf} ${FileExists} "$INSTDIR\drivers\${SETUP}"
    DetailPrint "Installing ${NAME}..."
    ExecWait '"$INSTDIR\drivers\${SETUP}" ${ARGS}' $1
    DetailPrint "${NAME} setup finished ($1)"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro SOFA_STOP
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The lock-screen PIN pad, and the TV this user paired (so the TV comes on at boot).
  nsExec::ExecToLog '"$INSTDIR\sofa-logon.exe" install'
  ; Running now, not only after the next boot.
  nsExec::ExecToLog 'sc start sofa-logon'
  nsExec::ExecToLog '"$INSTDIR\sofa-logon.exe" tv-config import'
  !insertmacro SOFA_DRIVER "ViGEmBus" "ViGEmBus_1.22.0_x64_x86_arm64.exe" "/exenoui /qn /norestart"
  !insertmacro SOFA_DRIVER "HidHide" "HidHide_1.5.230_x64.exe" "/exenoui /qn /norestart"
  ; Only needed once; the drivers stay installed (other apps may use them).
  RMDir /r "$INSTDIR\drivers"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro SOFA_STOP
  ; sofa's "Start sofa at sign-in" for the user uninstalling.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Sofa Launcher"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  RMDir /r "$INSTDIR\logs"
  ; "Delete the application data" also removes the service's TV config.
  ${If} $DeleteAppDataCheckboxState = 1
    RMDir /r "$INSTDIR"
  ${EndIf}
!macroend
