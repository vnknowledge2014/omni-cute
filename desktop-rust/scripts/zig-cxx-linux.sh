#!/usr/bin/env bash
args=()
for a in "$@"; do
  case "$a" in
    --target=x86_64-unknown-linux-gnu) ;;
    *) args+=("$a") ;;
  esac
done
exec zig c++ -target x86_64-linux-gnu "${args[@]}"
