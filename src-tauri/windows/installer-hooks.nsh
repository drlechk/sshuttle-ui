!define DRIVER_DIR "$INSTDIR\windows-runtime\packages\pydivert\windivert_dll"
!define DRIVER_PATH "${DRIVER_DIR}\WinDivert64.sys"

!macro NSIS_HOOK_POSTINSTALL
  ; A loaded driver can remain readable while Windows denies write access.
  driver_retry:
    IfFileExists "${DRIVER_PATH}.incoming" 0 driver_failed
    IfFileExists "${DRIVER_PATH}" 0 driver_replace
    nsExec::Exec '"$SYSDIR\fc.exe" /B "${DRIVER_PATH}" "${DRIVER_PATH}.incoming"'
    Pop $0
    StrCmp $0 0 driver_identical
    StrCmp $0 1 driver_replace driver_failed

  driver_replace:
    ; Replace atomically on the same volume, leaving the old driver intact on failure.
    System::Call 'kernel32::MoveFileExW(w "${DRIVER_PATH}.incoming", w "${DRIVER_PATH}", i 9) i.r0'
    StrCmp $0 0 driver_failed driver_done
  driver_identical:
    Delete "${DRIVER_PATH}.incoming"
    Goto driver_done
  driver_failed:
    MessageBox MB_RETRYCANCEL|MB_ICONSTOP "Setup could not install WinDivert64.sys. Disconnect the tunnel, quit ${PRODUCTNAME} from the tray, and retry. If the file is still in use, cancel setup, restart Windows, and run setup again." /SD IDCANCEL IDRETRY driver_retry
    SetErrorLevel 1
    Abort
  driver_done:
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Tauri tracks the incoming file. Remove the runtime copy and its empty directories.
  Delete "${DRIVER_PATH}"
  RMDir "${DRIVER_DIR}"
  RMDir "$INSTDIR\windows-runtime\packages\pydivert"
  RMDir "$INSTDIR\windows-runtime\packages"
  RMDir "$INSTDIR\windows-runtime"
  RMDir "$INSTDIR"
!macroend
