#!/bin/sh
for c in "$HOME/.anyfeedback/bin/anyfeedback" "$HOME/.anyfeedback/bin/anyfeedback.exe"; do
  [ -x "$c" ] && exec "$c" "$@"
done
if [ -n "$WSL_DISTRO_NAME" ] && command -v cmd.exe >/dev/null 2>&1 && command -v wslpath >/dev/null 2>&1; then
  profile=$(cd /mnt/c 2>/dev/null; cmd.exe /c "echo %USERPROFILE%" 2>/dev/null | tr -d '\r')
  case "$profile" in
    [A-Za-z]:\\*)
      c="$(wslpath -u "$profile")/.anyfeedback/bin/anyfeedback.exe"
      [ -x "$c" ] && exec "$c" "$@"
      ;;
  esac
fi
exit 127
