package local.mike.autowirelessadb;

import android.Manifest;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.provider.Settings;
import android.util.Log;

import java.util.List;

public final class AdbAutoEnabler {
    public static final String TAG = "AutoWirelessAdb";
    public static final int JOB_ON_WIFI = 1001;
    public static final int JOB_RETRY = 1002;
    public static final int JOB_PERIODIC = 1003;

    private AdbAutoEnabler() {}

    public static boolean hasWriteSecureSettings(Context context) {
        return context.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS)
                == PackageManager.PERMISSION_GRANTED;
    }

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
}
