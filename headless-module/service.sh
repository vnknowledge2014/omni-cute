#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/omni-cute"
PID_FILE="$DATA_DIR/daemon.pid"
LOG_FILE="$DATA_DIR/daemon.log"

[ -f "$DATA_DIR/config.env" ] && . "$DATA_DIR/config.env"
HEADLESS_PORT="${HEADLESS_PORT:-5580}"
DISABLE_ADB_ON_BOOT="${DISABLE_ADB_ON_BOOT:-0}"
CHARGE_LIMIT_PCT="${CHARGE_LIMIT_PCT:-80}"

while [ "$(getprop sys.boot_completed)" != "1" ]; do
  sleep 2
done
sleep 3

if [ "$DISABLE_ADB_ON_BOOT" = "1" ]; then
  settings put global adb_enabled 0 2>/dev/null || true
  settings put global adb_wifi_enabled 0 2>/dev/null || true
fi

# Start Omni-Cute AgentDaemonService (zero-ADB :5579 Camera2 + Micro-Server)
am start-foreground-service -n local.mike.pixel3controller/.agent.AgentDaemonService 2>/dev/null || true

# Optional battery charge-limit loop across Pixel 1..10 sysfs nodes (protects custom high-capacity cells)
(
  while true; do
    CAP="$(cat /sys/class/power_supply/battery/capacity 2>/dev/null || echo 0)"
    if [ "$CHARGE_LIMIT_PCT" -gt 0 ] && [ "$CHARGE_LIMIT_PCT" -lt 100 ]; then
      if [ "$CAP" -ge "$CHARGE_LIMIT_PCT" ]; then
        for n in /sys/class/power_supply/battery/input_suspend /sys/class/power_supply/battery/charge_disable; do
          [ -w "$n" ] && echo 1 > "$n" 2>/dev/null || true
        done
      elif [ "$CAP" -le "$((CHARGE_LIMIT_PCT - 5))" ]; then
        for n in /sys/class/power_supply/battery/input_suspend /sys/class/power_supply/battery/charge_disable; do
          [ -w "$n" ] && echo 0 > "$n" 2>/dev/null || true
        done
      fi
      if [ -w /sys/class/power_supply/battery/charge_stop_level ]; then
        echo "$CHARGE_LIMIT_PCT" > /sys/class/power_supply/battery/charge_stop_level 2>/dev/null || true
      fi
    fi
    sleep 60
  done
) &

# Supervisor loop for authenticated udp-mirror-server.jar (:5580, zero ADB required)
(
  while true; do
    if [ -f "$DATA_DIR/udp-mirror-server.jar" ] && [ -f "$DATA_DIR/owner.token" ]; then
      echo $$ > "$PID_FILE"
      CLASSPATH="$DATA_DIR/udp-mirror-server.jar" \
        app_process / local.mike.udpmirror.Server \
        headless_port="$HEADLESS_PORT" \
        owner_token_file="$DATA_DIR/owner.token" \
        >> "$LOG_FILE" 2>&1
    fi
    sleep 5
  done
) &
