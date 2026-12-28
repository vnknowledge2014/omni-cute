#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/omni-cute"

mkdir -p "$DATA_DIR"
chmod 700 "$DATA_DIR"

CODENAME="$(getprop ro.product.device 2>/dev/null || echo unknown)"
ui_print "- Installing Omni-Cute Headless Appliance v8.2.0 (device=$CODENAME)"

if [ ! -f "$DATA_DIR/owner.token" ]; then
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 32 > "$DATA_DIR/owner.token"
  else
    od -An -tx1 -N32 /dev/urandom | tr -d ' \n' > "$DATA_DIR/owner.token"
    echo "" >> "$DATA_DIR/owner.token"
  fi
  chmod 600 "$DATA_DIR/owner.token"
  ui_print "- Generated new 32-byte owner token at $DATA_DIR/owner.token (mode 0600)"
else
  chmod 600 "$DATA_DIR/owner.token"
  ui_print "- Keeping existing owner token at $DATA_DIR/owner.token"
fi

if [ ! -f "$DATA_DIR/config.env" ]; then
  cat > "$DATA_DIR/config.env" <<EOF
HEADLESS_PORT=5580
DISABLE_ADB_ON_BOOT=0
CHARGE_LIMIT_PCT=80
DESKTOP_MODE=1
EOF
  chmod 600 "$DATA_DIR/config.env"
fi

if [ -f "$MODDIR/udp-mirror-server.jar" ]; then
  cp -f "$MODDIR/udp-mirror-server.jar" "$DATA_DIR/udp-mirror-server.jar"
  chmod 644 "$DATA_DIR/udp-mirror-server.jar"
fi

set_perm_recursive "$MODDIR" 0 0 0755 0755
ui_print "- Done! Reboot to start Zero-ADB Headless Daemon on :5580."
