!macro NSIS_HOOK_PREINSTALL
  CreateDirectory "$PROFILE\.anyfeedback"
  FileOpen $0 "$PROFILE\.anyfeedback\installing" w
  FileClose $0
  nsExec::Exec '"$PROFILE\.anyfeedback\bin\anyfeedback.exe" stop'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  CreateDirectory "$PROFILE\.anyfeedback\bin"
  Delete "$PROFILE\.anyfeedback\bin\anyfeedback.exe.old-*"
  nsExec::Exec `powershell -NoProfile -Command "$$b = Join-Path $$env:USERPROFILE '.anyfeedback\bin\anyfeedback.exe'; if ((Test-Path $$b) -and [version](((& $$b --version) -split ' ')[-1]) -lt [version]'2.9.3') { Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -eq $$b -and $$_.CommandLine -match 'anyfeedback(\.exe)?\W*\s+watch(\s|$$)' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force } }"`
  Pop $0
  System::Call 'kernel32::GetTickCount() i .r0'
  Rename "$PROFILE\.anyfeedback\bin\anyfeedback.exe" "$PROFILE\.anyfeedback\bin\anyfeedback.exe.old-$0"
  CopyFiles /SILENT "$INSTDIR\anyfeedback.exe" "$PROFILE\.anyfeedback\bin\anyfeedback.exe"
  Delete "$PROFILE\.anyfeedback\installing"
!macroend
