#!/system/bin/sh
DATA_DIR="/data/adb/omni-cute"
[ -f "$DATA_DIR/config.env" ] && . "$DATA_DIR/config.env"

if [ "${DESKTOP_MODE:-1}" = "1" ]; then
  resetprop -n persist.sys.force_desktop_mode_on_external_displays 1 2>/dev/null || true
  resetprop -n persist.sys.enable_freeform_support 1 2>/dev/null || true
fi
