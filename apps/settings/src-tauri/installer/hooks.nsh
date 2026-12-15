; The dock (jayu-os.exe) is a bundled sidecar, not the Tauri main binary, so the
; installer stops and starts it itself.

; Quits the dock, gives the Windows taskbar back and waits for every
; jayu-os.exe (dock and watchdog) to exit, so its file can be replaced.
!macro JAYU_OS_STOP_DOCK
  ${If} ${FileExists} "$INSTDIR\jayu-os.exe"
    ExecWait '"$INSTDIR\jayu-os.exe" --restore'
    StrCpy $R8 0
    ${Do}
      nsis_tauri_utils::FindProcessCurrentUser "jayu-os.exe"
      Pop $R9
      ${If} $R9 <> 0
        ${Break}
      ${EndIf}
      ${If} $R8 >= 50
        ; Still running after 5 s: force it, then restore the taskbar the
        ; killed watchdog can no longer restore.
        nsis_tauri_utils::KillProcessCurrentUser "jayu-os.exe"
        Pop $R9
        Sleep 300
        ExecWait '"$INSTDIR\jayu-os.exe" --restore'
        ${Break}
      ${EndIf}
      Sleep 100
      IntOp $R8 $R8 + 1
    ${Loop}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro JAYU_OS_STOP_DOCK
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; JAYU fork: the installer never enables autostart nor starts the shell.
  ; Both stay under the user's explicit control inside Settings.
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro JAYU_OS_STOP_DOCK
  ; Removes the logon task (and an older Run entry), which would otherwise
  ; keep pointing at the deleted jayu-os.exe. Updates keep it.
  ${If} $UpdateMode <> 1
  ${AndIf} ${FileExists} "$INSTDIR\jayu-os.exe"
    ExecWait '"$INSTDIR\jayu-os.exe" --autostart off'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    SetShellVarContext current
    ; The icon cache is always disposable.
    RmDir /r "$LOCALAPPDATA\JAYU-OS"
    ; Where JAYU OS remembers that it starts with Windows.
    DeleteRegKey HKCU "Software\JAYU-OS"
    ${If} $DeleteAppDataCheckboxState = 1
      RmDir /r "$APPDATA\JAYU-OS"
    ${EndIf}
  ${EndIf}
!macroend
