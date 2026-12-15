#!/usr/bin/env bash
out=""
objs=()
for a in "$@"; do
  case "$a" in
    -out:*) out="${a#-out:}" ;;
    -nologo) ;;
    @*) objs+=("$a") ;;
    *) objs+=("$a") ;;
  esac
done
if [ -n "$out" ]; then
  exec zig ar crs "$out" "${objs[@]}"
else
  exec zig ar "$@"
fi
