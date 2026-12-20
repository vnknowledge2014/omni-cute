package local.mike.pixel3controller.agent;

import android.Manifest;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.ContentResolver;
import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.UserManager;
import android.provider.Settings;
import android.util.Log;

import java.lang.reflect.Method;
import java.util.List;

import local.mike.pixel3controller.core.PxdrProtocol;

public final class AdbAutoEnabler {
    public static final String TAG = "AutoWirelessAdb";
    public static final int JOB_ON_WIFI = 1001;
    public static final int JOB_RETRY = 1002;
    public static final int JOB_PERIODIC = 1003;
    public static final String SECURE_A11Y_SERVICE =
            "local.mike.pixel3controller/local.mike.pixel3controller.agent.SecureUiAccessibilityService";

    private static volatile long suppressAutoWatchUntilMs = 0L;

    private AdbAutoEnabler() {}

    public static void suppressAutoWatchForMs(long durationMs) {
        suppressAutoWatchUntilMs = Math.max(suppressAutoWatchUntilMs, System.currentTimeMillis() + durationMs);
    }

    public static boolean isAutoWatchSuppressed() {
        return System.currentTimeMillis() < suppressAutoWatchUntilMs;
    }

    public static boolean isUserUnlocked(Context context) {
        try {
            UserManager um = context.getSystemService(UserManager.class);
            return um == null || um.isUserUnlocked();
        } catch (Throwable ignored) {
            return true;
        }
    }

    public static boolean hasWriteSecureSettings(Context context) {
        return context.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS)
                == PackageManager.PERMISSION_GRANTED;
    }

    @SuppressWarnings("deprecation")
    public static boolean isWifiConnected(Context context) {
        ConnectivityManager cm = context.getSystemService(ConnectivityManager.class);
        if (cm == null) {
            return false;
        }
        Network active = cm.getActiveNetwork();
        if (active != null) {
            NetworkCapabilities caps = cm.getNetworkCapabilities(active);
            if (caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                return true;
            }
        }
        for (Network network : cm.getAllNetworks()) {
            NetworkCapabilities caps = cm.getNetworkCapabilities(network);
            if (caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                return true;
            }
        }
        return false;
    }

    public static boolean isAdbWifiEnabled(Context context) {
        return Settings.Global.getInt(context.getContentResolver(), "adb_wifi_enabled", 0) == 1;
    }

    public static int detectAdbPort(Context context) {
        int svcPort = readPortProperty("service.adb.tcp.port");
        if (svcPort > 0) return svcPort;
        int persistPort = readPortProperty("persist.adb.tcp.port");
        if (persistPort > 0) return persistPort;
        return isAdbWifiEnabled(context) ? 5555 : 0;
    }

    private static int readPortProperty(String key) {
        try {
            Class<?> sp = Class.forName("android.os.SystemProperties");
            Method get = sp.getMethod("get", String.class, String.class);
            String val = (String) get.invoke(null, key, "");
            if (val != null && !val.trim().isEmpty()) {
                int port = Integer.parseInt(val.trim());
                if (port > 0 && port <= 65535) return port;
            }
        } catch (Throwable ignored) {}
        return 0;
    }

    public static boolean setAdbWifiEnabled(Context context, boolean enabled) {
        boolean granted = hasWriteSecureSettings(context);
        Log.i(TAG, "hasWriteSecureSettings=" + granted);
        if (!granted) {
            Log.e(TAG, "Missing WRITE_SECURE_SETTINGS permission");
            return false;
        }
        int target = enabled ? 1 : 0;
        try {
            boolean ok = Settings.Global.putInt(context.getContentResolver(), "adb_wifi_enabled", target);
            int actual = Settings.Global.getInt(context.getContentResolver(), "adb_wifi_enabled", -1);
            Log.i(TAG, "putInt(adb_wifi_enabled, " + target + ") ok=" + ok + " actual=" + actual);
            return ok && actual == target;
        } catch (Throwable t) {
            Log.e(TAG, "Failed to putInt(adb_wifi_enabled, " + target + ")", t);
            return false;
        }
    }

    public static void tryEnableIfWifi(Context context) {
        boolean wifi = isWifiConnected(context);
        boolean already = isAdbWifiEnabled(context);
        Log.i(TAG, "tryEnableIfWifi wifi=" + wifi + " already=" + already);
        if (wifi && !already) {
            setAdbWifiEnabled(context, true);
        }
    }

    public static void tryEnableWithRetry(Context context) {
        if (!isWifiConnected(context)) {
            Log.i(TAG, "tryEnableWithRetry: Wi-Fi not connected yet");
            return;
        }
        if (!isAdbWifiEnabled(context)) {
            setAdbWifiEnabled(context, true);
        } else {
            Log.i(TAG, "tryEnableWithRetry: adb_wifi_enabled already 1");
            return;
        }
        sleepQuietly(3000L);
        if (!isAdbWifiEnabled(context) && isWifiConnected(context)) {
            Log.i(TAG, "tryEnableWithRetry: resetting adb_wifi_enabled=1 after 3s check");
            sleepQuietly(5000L);
            if (isWifiConnected(context)) {
                setAdbWifiEnabled(context, true);
            }
        }
    }

    public static void scheduleAllJobs(Context context) {
        JobScheduler js = context.getSystemService(JobScheduler.class);
        if (js == null) {
            Log.e(TAG, "JobScheduler unavailable");
            return;
        }
        ComponentName svc = new ComponentName(context, EnableAdbJobService.class);
        try {
            JobInfo wifiJob = new JobInfo.Builder(JOB_ON_WIFI, svc)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                    .setMinimumLatency(3_000L)
                    .setOverrideDeadline(120_000L)
                    .setPersisted(true)
                    .build();
            int r1 = js.schedule(wifiJob);

            JobInfo retryJob = new JobInfo.Builder(JOB_RETRY, svc)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                    .setMinimumLatency(20_000L)
                    .setOverrideDeadline(180_000L)
                    .setPersisted(true)
                    .build();
            int r2 = js.schedule(retryJob);

            int r3 = JobScheduler.RESULT_SUCCESS;
            if (js.getPendingJob(JOB_PERIODIC) == null) {
                JobInfo periodicJob = new JobInfo.Builder(JOB_PERIODIC, svc)
                        .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                        .setPeriodic(15L * 60L * 1000L)
                        .setPersisted(true)
                        .build();
                r3 = js.schedule(periodicJob);
            }
            Log.i(TAG, "Scheduled jobs: onWifi=" + r1 + " retry=" + r2 + " periodic=" + r3);
        } catch (Throwable t) {
            Log.e(TAG, "Failed to schedule jobs", t);
        }
    }

    public static void cancelAllJobs(Context context) {
        if (context == null) return;
        JobScheduler js = context.getSystemService(JobScheduler.class);
        if (js == null) return;
        try {
            js.cancel(JOB_ON_WIFI);
            js.cancel(JOB_RETRY);
            js.cancel(JOB_PERIODIC);
            Log.i(TAG, "Cancelled all Agent Auto-ADB jobs");
        } catch (Throwable t) {
            Log.w(TAG, "Failed to cancel jobs: " + t.getMessage());
        }
    }

    public static int countPendingJobs(Context context) {
        JobScheduler js = context.getSystemService(JobScheduler.class);
        if (js == null) {
            return 0;
        }
        List<JobInfo> pending = js.getAllPendingJobs();
        return pending != null ? pending.size() : 0;
    }

    static void sleepQuietly(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
    }

    public static String shortComponentForm(String fullComponent) {
        return PxdrProtocol.shortComponentForm(fullComponent);
    }

    public static boolean containsAccessibilityService(String enabledList, String component) {
        return PxdrProtocol.containsColonComponent(enabledList, component);
    }

    public static String mergeAccessibilityService(String existing, String component) {
        return PxdrProtocol.mergeColonComponent(existing, component);
    }

    public static boolean isSecureAccessibilityEnabled(Context context) {
        if (context == null) return false;
        try {
            ContentResolver cr = context.getContentResolver();
            int enabled = Settings.Secure.getInt(cr, Settings.Secure.ACCESSIBILITY_ENABLED, 0);
            if (enabled != 1) return false;
            String list = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES);
            return containsAccessibilityService(list, SECURE_A11Y_SERVICE);
        } catch (Throwable t) {
            return false;
        }
    }

    public static boolean ensureSecureAccessibilityEnabled(Context context) {
        if (context == null) return false;
        if (context.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS)
                != PackageManager.PERMISSION_GRANTED) {
            return isSecureAccessibilityEnabled(context);
        }
        try {
            ContentResolver cr = context.getContentResolver();
            String existing = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES);
            String merged = mergeAccessibilityService(existing, SECURE_A11Y_SERVICE);
            if (existing == null || !merged.equals(existing.trim())) {
                Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, merged);
            }
            if (Settings.Secure.getInt(cr, Settings.Secure.ACCESSIBILITY_ENABLED, 0) != 1) {
                Settings.Secure.putInt(cr, Settings.Secure.ACCESSIBILITY_ENABLED, 1);
            }
            boolean ok = isSecureAccessibilityEnabled(context);
            Log.i(TAG, "SecureUiAccessibilityService auto-enable=" + ok + " services=" + merged);
            return ok;
        } catch (Throwable t) {
            Log.w(TAG, "ensureSecureAccessibilityEnabled failed: " + t.getMessage());
            return false;
        }
    }
}
