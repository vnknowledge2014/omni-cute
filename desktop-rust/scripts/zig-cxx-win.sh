#!/usr/bin/env bash
args=()
skip_next=0
for a in "$@"; do
  if [ "$skip_next" -eq 1 ]; then
    skip_next=0
    continue
  fi
  case "$a" in
    --target=x86_64-pc-windows-msvc|-fPIC) ;;
    -undefined) skip_next=1 ;;
    *) args+=("$a") ;;
  esac
done
exec zig c++ -target x86_64-windows-gnu "${args[@]}"
