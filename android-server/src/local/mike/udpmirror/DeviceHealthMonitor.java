package local.mike.udpmirror;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;

import java.io.BufferedReader;
import java.io.FileInputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;

/**
 * Samples battery telemetry, free RAM, Wi-Fi RSSI/signal bars, screen power state,
 * and Android SDK level for periodic REPLY_DEVICE_HEALTH ("UDPB") reporting.
 */
public final class DeviceHealthMonitor {
    public static final class HealthSnapshot {
        public final int batteryPct;
        public final boolean isCharging;
        public final int tempTenthsC;
        public final int wifiRssiSigned;
        public final int signalLevel0to4;
        public final boolean screenOn;
        public final int androidSdk;
        public final int freeRamMb;
        public final boolean keyguardLocked;
        public final boolean secureScreen;
        public final boolean interactive;

        public HealthSnapshot(
                int batteryPct,
                boolean isCharging,
                int tempTenthsC,
                int wifiRssiSigned,
                int signalLevel0to4,
                boolean screenOn,
                int androidSdk,
                int freeRamMb
        ) {
            this(
                    batteryPct,
                    isCharging,
                    tempTenthsC,
                    wifiRssiSigned,
                    signalLevel0to4,
                    screenOn,
                    androidSdk,
                    freeRamMb,
                    false,
                    false,
                    screenOn
            );
        }

        public HealthSnapshot(
                int batteryPct,
                boolean isCharging,
                int tempTenthsC,
                int wifiRssiSigned,
                int signalLevel0to4,
                boolean screenOn,
                int androidSdk,
                int freeRamMb,
                boolean keyguardLocked,
                boolean secureScreen,
                boolean interactive
        ) {
            this.batteryPct = batteryPct;
            this.isCharging = isCharging;
            this.tempTenthsC = tempTenthsC;
            this.wifiRssiSigned = wifiRssiSigned;
            this.signalLevel0to4 = signalLevel0to4;
            this.screenOn = screenOn;
            this.androidSdk = androidSdk;
            this.freeRamMb = freeRamMb;
            this.keyguardLocked = keyguardLocked;
            this.secureScreen = secureScreen;
            this.interactive = interactive;
        }
    }

    private final FakeContext context;
    private final BatteryManager batteryManager;
    private final WifiManager wifiManager;

    public DeviceHealthMonitor() {
        FakeContext fc = null;
        BatteryManager bm = null;
        WifiManager wm = null;
        try {
            fc = FakeContext.get();
            if (fc != null) {
                try {
                    bm = (BatteryManager) fc.getSystemService(Context.BATTERY_SERVICE);
                } catch (Throwable ignored) {}
                try {
                    wm = (WifiManager) fc.getSystemService(Context.WIFI_SERVICE);
                } catch (Throwable ignored) {}
            }
        } catch (Throwable ignored) {}
        this.context = fc;
        this.batteryManager = bm;
        this.wifiManager = wm;
    }

    public HealthSnapshot sample() {
        return sample(false, false, true);
    }

    public HealthSnapshot sample(boolean keyguardLocked, boolean secureScreen, boolean interactive) {
        int battPct = readSysfsInt("/sys/class/power_supply/battery/capacity", -1);
        Boolean charging = parseChargingStatus(readSysfsLine("/sys/class/power_supply/battery/status"));
        int tempTenths = readSysfsInt("/sys/class/power_supply/battery/temp", Integer.MIN_VALUE);
        if (tempTenths != Integer.MIN_VALUE && Math.abs(tempTenths) > 1000) {
            tempTenths /= 100;
        }

        // Fallback to BatteryManager / sticky ACTION_BATTERY_CHANGED if sysfs is SELinux-restricted
        if (battPct < 0 || charging == null || tempTenths == Integer.MIN_VALUE) {
            if (batteryManager != null) {
                try {
                    if (battPct < 0) {
                        int prop = batteryManager.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY);
                        if (prop >= 0 && prop <= 100) {
                            battPct = prop;
                        }
                    }
                    if (charging == null) {
                        charging = batteryManager.isCharging();
                    }
                } catch (Throwable ignored) {}
            }

            if ((battPct < 0 || charging == null || tempTenths == Integer.MIN_VALUE) && context != null) {
                try {
                    Intent battIntent = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
                    if (battIntent != null) {
                        if (battPct < 0) {
                            int lvl = battIntent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                            int scale = battIntent.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
                            if (lvl >= 0 && scale > 0) {
                                battPct = (lvl * 100) / scale;
                            }
                        }
                        if (charging == null) {
                            int status = battIntent.getIntExtra(BatteryManager.EXTRA_STATUS, -1);
                            int plugged = battIntent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0);
                            charging = (status == BatteryManager.BATTERY_STATUS_CHARGING
                                    || status == BatteryManager.BATTERY_STATUS_FULL
                                    || plugged != 0);
                        }
                        if (tempTenths == Integer.MIN_VALUE) {
                            int t = battIntent.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Integer.MIN_VALUE);
                            if (t != Integer.MIN_VALUE) {
                                tempTenths = t;
                            }
                        }
                    }
                } catch (Throwable ignored) {}
            }
        }

        if (battPct < 0) battPct = 0;
        if (battPct > 100) battPct = 100;
        boolean isCharging = charging != null && charging;
        if (tempTenths == Integer.MIN_VALUE) tempTenths = 0;
        tempTenths = Math.max(-32768, Math.min(32767, tempTenths));

        int freeRamMb = readFreeRamMb();

        int rssiSigned = -127;
        int signalLevel = 0;
        if (wifiManager != null) {
            try {
                WifiInfo wi = wifiManager.getConnectionInfo();
                if (wi != null) {
                    int rssi = wi.getRssi();
                    if (rssi > -127 && rssi < 0) {
                        rssiSigned = Math.max(-127, Math.min(-1, rssi));
                        signalLevel = computeSignalLevel(wifiManager, rssiSigned);
                    }
                }
            } catch (Throwable ignored) {}
        }

        boolean screenOn = SurfaceControlCompat.isScreenOn();
        int sdk = Build.VERSION.SDK_INT;

        return new HealthSnapshot(
                battPct,
                isCharging,
                tempTenths,
                rssiSigned,
                signalLevel,
                screenOn,
                sdk,
                freeRamMb,
                keyguardLocked,
                secureScreen,
                interactive
        );
    }

    private static int computeSignalLevel(WifiManager wm, int rssi) {
        if (Build.VERSION.SDK_INT >= 30) {
            try {
                int maxLvl = wm.getMaxSignalLevel();
                int lvl = wm.calculateSignalLevel(rssi);
                if (maxLvl > 0) {
                    int scaled = (maxLvl == 4) ? lvl : ((lvl * 4) / maxLvl);
                    return Math.max(0, Math.min(4, scaled));
                }
            } catch (Throwable ignored) {}
        }
        if (rssi >= -55) return 4;
        if (rssi >= -66) return 3;
        if (rssi >= -77) return 2;
        if (rssi >= -88) return 1;
        return 0;
    }

    private static Boolean parseChargingStatus(String status) {
        if (status == null || status.isEmpty()) return null;
        if ("Charging".equalsIgnoreCase(status) || "Full".equalsIgnoreCase(status)) {
            return Boolean.TRUE;
        }
        if ("Discharging".equalsIgnoreCase(status) || "Not charging".equalsIgnoreCase(status)) {
            return Boolean.FALSE;
        }
        return null;
    }

    private static String readSysfsLine(String path) {
        try (BufferedReader br = new BufferedReader(
                new InputStreamReader(new FileInputStream(path), StandardCharsets.US_ASCII), 64)) {
            String line = br.readLine();
            return line != null ? line.trim() : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static int readSysfsInt(String path, int fallback) {
        String s = readSysfsLine(path);
        if (s == null || s.isEmpty()) return fallback;
        try {
            return Integer.parseInt(s);
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    private static int readFreeRamMb() {
        long memAvailKb = -1L;
        long memFreeKb = 0L;
        long buffersKb = 0L;
        long cachedKb = 0L;

        try (BufferedReader br = new BufferedReader(
                new InputStreamReader(new FileInputStream("/proc/meminfo"), StandardCharsets.US_ASCII), 512)) {
            String line;
            while ((line = br.readLine()) != null) {
                if (line.startsWith("MemAvailable:")) {
                    memAvailKb = parseMeminfoKb(line);
                    break;
                } else if (line.startsWith("MemFree:")) {
                    memFreeKb = parseMeminfoKb(line);
                } else if (line.startsWith("Buffers:")) {
                    buffersKb = parseMeminfoKb(line);
                } else if (line.startsWith("Cached:")) {
                    cachedKb = parseMeminfoKb(line);
                }
            }
        } catch (Throwable ignored) {}

        long kb = (memAvailKb >= 0L) ? memAvailKb : (memFreeKb + buffersKb + cachedKb);
        return (int) Math.max(0L, Math.min(Integer.MAX_VALUE, kb / 1024L));
    }

    private static long parseMeminfoKb(String line) {
        int colon = line.indexOf(':');
        if (colon < 0) return 0L;
        int len = line.length();
        int i = colon + 1;
        while (i < len && !Character.isDigit(line.charAt(i))) {
            i++;
        }
        long val = 0L;
        while (i < len && Character.isDigit(line.charAt(i))) {
            val = val * 10L + (line.charAt(i) - '0');
            i++;
        }
        return val;
    }
}
