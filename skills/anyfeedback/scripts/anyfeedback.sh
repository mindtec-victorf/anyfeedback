#!/bin/sh
exe=
for c in "$HOME/.anyfeedback/bin/anyfeedback" "$HOME/.anyfeedback/bin/anyfeedback.exe"; do
  [ -x "$c" ] && { exe=$c; break; }
done
if [ -z "$exe" ] && [ -n "$WSL_DISTRO_NAME" ] && command -v cmd.exe >/dev/null 2>&1 && command -v wslpath >/dev/null 2>&1; then
  profile=$(cd /mnt/c 2>/dev/null; cmd.exe /c "echo %USERPROFILE%" 2>/dev/null </dev/null | tr -d '\r')
  case "$profile" in
    [A-Za-z]:\\*)
      c="$(wslpath -u "$profile")/.anyfeedback/bin/anyfeedback.exe"
      [ -x "$c" ] && exe=$c
      ;;
  esac
fi

if [ -z "$exe" ]; then
  case "${WSL_DISTRO_NAME:+WSL}$(uname -s)" in
    WSL*|MINGW*|MSYS*|CYGWIN*)
      how="Open this link in the browser on Windows and run the file: https://github.com/mindtec-victorf/anyfeedback/releases/latest/download/AnyFeedback-x86_64-pc-windows-msvc-setup.exe" ;;
    *)
      how="Run: sh \"$(cd "$(dirname "$0")/../../.." && pwd)/install.sh\"" ;;
  esac
  say=$(printf '%s' "The AnyFeedback plugin needs the AnyFeedback program, which is not installed. $how" | sed 's/[\\"]/\\&/g')
  case $1 in
    hook-session-start) printf '{"systemMessage":"%s","hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"%s"}}\n' "$say" "$say"; exit 0 ;;
    hook-*) printf '{"systemMessage":"%s"}\n' "$say"; exit 0 ;;
  esac
  printf '{"error":"not_installed","message":"%s","saved":false}\n' "$say"
  exit 127
fi

hook=
case $1 in hook-*) hook=1 ;; esac
if [ -z "$WSL_DISTRO_NAME" ] || ! command -v wslpath >/dev/null 2>&1 || [ "${exe%.exe}" = "$exe" ]; then
  [ -n "$hook" ] || exec "$exe" "$@"
  "$exe" "$@"
  exit 0
fi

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

case $1 in watch|mcp|serve) exec "$exe" "$@" ;; esac

out=$(mktemp) err=$(mktemp) in=$(mktemp)
trap 'rm -f "$out" "$err" "$in"' EXIT
trap 'exit 130' INT TERM
[ -z "$hook" ] || cat >"$in"
n=1
while :; do
  if [ -n "$hook" ]; then "$exe" "$@" <"$in" >"$out" 2>"$err"; else "$exe" "$@" >"$out" 2>"$err"; fi
  code=$?
  if [ "$code" -ne 0 ] && [ ! -s "$out" ] && grep -qE 'UtilAcceptVsock|accept4 failed' "$err"; then
    if [ "$n" -lt 3 ]; then n=$((n + 1)); sleep 2; continue; fi
    cat "$err" >&2
    [ -z "$hook" ] || exit 0
    echo '{"error":"wsl_transport","message":"WSL could not start the Windows anyfeedback.exe after 3 tries (accept4 failed); run the command again"}'
    exit 1
  fi
  cat "$out"
  cat "$err" >&2
  [ -z "$hook" ] || exit 0
  exit "$code"
done
