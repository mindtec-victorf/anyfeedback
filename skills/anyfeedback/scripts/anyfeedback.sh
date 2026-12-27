#!/bin/sh
exe=
for c in "$HOME/.anyfeedback/bin/anyfeedback" "$HOME/.anyfeedback/bin/anyfeedback.exe"; do
  [ -x "$c" ] && { exe=$c; break; }
done
if [ -z "$exe" ] && [ -n "$WSL_DISTRO_NAME" ] && command -v cmd.exe >/dev/null 2>&1 && command -v wslpath >/dev/null 2>&1; then
  profile=$(cd /mnt/c 2>/dev/null; cmd.exe /c "echo %USERPROFILE%" 2>/dev/null | tr -d '\r')
  case "$profile" in
    [A-Za-z]:\\*)
      c="$(wslpath -u "$profile")/.anyfeedback/bin/anyfeedback.exe"
      [ -x "$c" ] && exe=$c
      ;;
  esac
fi
[ -n "$exe" ] || exit 127
case "$exe" in *.exe) ;; *) exec "$exe" "$@" ;; esac
[ -n "$WSL_DISTRO_NAME" ] && command -v wslpath >/dev/null 2>&1 || exec "$exe" "$@"

prev=
for a do
  shift
  case $prev in
    --flow|--state|--file|--dir|--pages|--path|--out|--css-dir) case $a in /*) a=$(wslpath -w "$a") ;; esac ;;
  esac
  case $a in
    --flow=/*|--state=/*|--file=/*|--dir=/*|--pages=/*|--path=/*|--out=/*|--css-dir=/*) a="${a%%=*}=$(wslpath -w "${a#*=}")" ;;
  esac
  set -- "$@" "$a"
  prev=$a
done

case $1 in watch|mcp|serve|hook-*) exec "$exe" "$@" ;; esac

out=$(mktemp) err=$(mktemp)
trap 'rm -f "$out" "$err"' EXIT
trap 'exit 130' INT TERM
n=1
while :; do
  "$exe" "$@" >"$out" 2>"$err"
  code=$?
  if [ "$code" -ne 0 ] && [ ! -s "$out" ] && grep -qE 'UtilAcceptVsock|accept4 failed' "$err"; then
    if [ "$n" -lt 3 ]; then n=$((n + 1)); sleep 2; continue; fi
    cat "$err" >&2
    echo '{"error":"wsl_transport","message":"WSL could not start the Windows anyfeedback.exe after 3 tries (accept4 failed); run the command again"}'
    exit 1
  fi
  cat "$out"
  cat "$err" >&2
  exit "$code"
done
