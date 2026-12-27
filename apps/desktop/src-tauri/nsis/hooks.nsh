; Ensure background engine/remote sidecars do not hold file locks during
; single-step in-place upgrades or uninstalls on Windows.
!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec 'taskkill /F /IM miao-cli.exe'
  nsExec::Exec 'taskkill /F /IM miao-remote.exe'
  Sleep 300
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /IM miao-cli.exe'
  nsExec::Exec 'taskkill /F /IM miao-remote.exe'
  Sleep 300
!macroend
