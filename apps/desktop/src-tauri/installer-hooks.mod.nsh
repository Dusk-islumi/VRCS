; VRCS-mod standalone NSIS pre-install hook.
; NSIS does not allow redefining an already-defined !macro after !include, so this
; file preserves upstream's upgrade-location check and appends the mod-specific
; local-engine process cleanup before NSIS overwrites .pyd/.dll files.
!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R8 SHCTX "${MANUPRODUCTKEY}" ""
  StrCmp $R8 "" vrcs_upgrade_location_done
  IfFileExists "$R8\uninstall.exe" 0 vrcs_upgrade_location_done
  StrCpy $R9 "$INSTDIR"
  StrCpy $INSTDIR "$R8"
  SetOutPath $INSTDIR
  RMDir "$R9"

  vrcs_upgrade_location_done:
  ; Cleanly stop any lingering VRCS desktop or bundled local-engine python process
  ; inside $INSTDIR before NSIS overwrites .pyd/.dll files (prevents file-in-use errors).
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -like ''$INSTDIR\*'' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"'
  Sleep 400
!macroend
