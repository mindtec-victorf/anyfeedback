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
  nsExec::Exec '"$INSTDIR\anyfeedback.exe" stop-old-watches --exe "$PROFILE\.anyfeedback\bin\anyfeedback.exe"'
  Pop $0
  System::Call 'kernel32::GetTickCount() i .r0'
  Rename "$PROFILE\.anyfeedback\bin\anyfeedback.exe" "$PROFILE\.anyfeedback\bin\anyfeedback.exe.old-$0"
  CopyFiles /SILENT "$INSTDIR\anyfeedback.exe" "$PROFILE\.anyfeedback\bin\anyfeedback.exe"
  Delete "$PROFILE\.anyfeedback\installing"
!macroend
