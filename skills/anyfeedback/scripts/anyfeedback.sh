#!/bin/sh
for c in "$HOME/.anyfeedback/bin/anyfeedback" "$HOME/.anyfeedback/bin/anyfeedback.exe" /mnt/*/Users/*/.anyfeedback/bin/anyfeedback.exe; do
  [ -x "$c" ] && exec "$c" "$@"
done
exit 127
