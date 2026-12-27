; Pasos propios del instalador. Archivo en UTF-8 con BOM: NSIS lo necesita para los acentos.
!macro NSIS_HOOK_PREINSTALL
  ; Al actualizar, el servicio anterior y las ventanas de todos los usuarios tienen sus archivos en uso.
  ${If} ${FileExists} "$INSTDIR\dch-service.exe"
    nsExec::ExecToLog '"$INSTDIR\dch-service.exe" desinstalar'
    Pop $0
  ${EndIf}
  nsExec::ExecToLog 'taskkill /F /IM dch-app.exe'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$INSTDIR\dch-service.exe" instalar'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "No se pudo instalar el servicio de DCH Remote. La aplicación funcionará, pero la conexión se cortará al cambiar de usuario." /SD IDOK
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM dch-app.exe'
  Pop $0
  nsExec::ExecToLog '"$INSTDIR\dch-service.exe" desinstalar'
  Pop $0
  ; Casilla «eliminar los datos», y nunca durante una actualización.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    nsExec::ExecToLog '"$INSTDIR\dch-service.exe" borrar-datos'
    Pop $0
    SetShellVarContext current
    RMDir /r "$LOCALAPPDATA\DCH Remote"
    SetShellVarContext all
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\dch-service.log"
  Delete "$INSTDIR\dch-service.anterior.log"
  RMDir "$INSTDIR"
!macroend
