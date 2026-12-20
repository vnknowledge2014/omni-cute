package local.mike.pixel3controller.agent;

import android.Manifest;
import android.app.AppOpsManager;
import android.content.Context;
import android.content.pm.PackageManager;
import android.location.Criteria;
import android.location.Location;
import android.location.LocationManager;
import android.location.provider.ProviderProperties;
import android.os.Build;
import android.os.Process;
import android.os.SystemClock;
import android.util.Log;

import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

/**
 * Safe GPS mock location injector for LocationManager.GPS_PROVIDER.
 * Guards API 31+ ProviderProperties behind SDK_INT >= 31 and auto-removes the test provider
 * on enabled=false or 30s of inactivity so real GPS is never left stuck.
 */
public final class MockLocationEngine {
    private static final String TAG = "OmniMockGps";
    public static final long INACTIVITY_TIMEOUT_MS = 30_000L;

    private final Context appContext;
    private final LocationManager locationManager;
    private final ScheduledExecutorService watchdog = Executors.newSingleThreadScheduledExecutor(r -> {
        Thread t = new Thread(r, "mock-gps-watchdog");
        t.setDaemon(true);
        return t;
    });

    private ScheduledFuture<?> timeoutFuture;
    private boolean providerInstalled = false;
    private boolean active = false;
    private double lastLat = 0.0;
    private double lastLon = 0.0;
    private long lastUpdateMs = 0L;
    private long lastFixElapsedMs = 0L;
    private String lastError = "";

    public MockLocationEngine(Context context) {
        this.appContext = context.getApplicationContext();
        this.locationManager = appContext.getSystemService(LocationManager.class);
    }

    public static boolean hasFineLocationPermission(Context context) {
        return context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION)
                == PackageManager.PERMISSION_GRANTED;
    }

    public static boolean isMockLocationAllowed(Context context) {
        try {
            AppOpsManager appOps = context.getSystemService(AppOpsManager.class);
            if (appOps == null) return false;
            int mode;
            if (Build.VERSION.SDK_INT >= 29) {
                mode = Api29AppOps.checkMockLocation(appOps, Process.myUid(), context.getPackageName());
            } else {
                mode = checkMockLocationLegacy(appOps, Process.myUid(), context.getPackageName());
            }
            return mode == AppOpsManager.MODE_ALLOWED;
        } catch (Throwable ignored) {
            return false;
        }
    }

    public synchronized boolean applyFix(
            double lat,
            double lon,
            double alt,
            float acc,
            float speed,
            float bearing,
            boolean enabled
    ) {
        if (!enabled) {
            stopMockingLocked("disabled");
            return true;
        }
        if (locationManager == null) {
            lastError = "LocationManager unavailable";
            return false;
        }
        if (!Double.isFinite(lat) || !Double.isFinite(lon) || Math.abs(lat) > 90.0 || Math.abs(lon) > 180.0) {
            lastError = "Invalid coordinates";
            return false;
        }

        try {
            ensureTestProviderLocked();

            Location loc = new Location(LocationManager.GPS_PROVIDER);
            loc.setLatitude(lat);
            loc.setLongitude(lon);
            if (Double.isFinite(alt)) {
                loc.setAltitude(alt);
            }
            loc.setAccuracy((Float.isFinite(acc) && acc > 0f) ? acc : 5.0f);
            if (Float.isFinite(speed) && speed >= 0f) {
                loc.setSpeed(speed);
            }
            if (Float.isFinite(bearing) && bearing >= 0f && bearing <= 360f) {
                loc.setBearing(bearing);
            }
            loc.setTime(System.currentTimeMillis());
            loc.setElapsedRealtimeNanos(SystemClock.elapsedRealtimeNanos());
            loc.setBearingAccuracyDegrees(5.0f);
            loc.setSpeedAccuracyMetersPerSecond(0.5f);
            loc.setVerticalAccuracyMeters(5.0f);

            locationManager.setTestProviderLocation(LocationManager.GPS_PROVIDER, loc);

            active = true;
            lastLat = lat;
            lastLon = lon;
            lastUpdateMs = System.currentTimeMillis();
            lastFixElapsedMs = SystemClock.elapsedRealtime();
            lastError = "";
            scheduleTimeoutLocked();
            return true;
        } catch (SecurityException se) {
            lastError = "Mock location permission missing (Developer Options)";
            providerInstalled = false;
            active = false;
            Log.w(TAG, "Mock location denied: " + se.getMessage());
            return false;
        } catch (Throwable t) {
            lastError = t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName();
            providerInstalled = false;
            active = false;
            Log.w(TAG, "applyFix failed: " + lastError);
            return false;
        }
    }

    public synchronized void stopMocking() {
        stopMockingLocked("manual");
    }

    public synchronized void shutdown() {
        stopMockingLocked("shutdown");
        watchdog.shutdownNow();
    }

    public synchronized boolean isActive() {
        return active;
    }

    public synchronized double getLastLat() {
        return lastLat;
    }

    public synchronized double getLastLon() {
        return lastLon;
    }

    public synchronized long getLastUpdateMs() {
        return lastUpdateMs;
    }

    public synchronized String getLastError() {
        return lastError;
    }

    private void ensureTestProviderLocked() {
        if (providerInstalled) {
            try {
                locationManager.setTestProviderEnabled(LocationManager.GPS_PROVIDER, true);
                return;
            } catch (IllegalArgumentException missing) {
                providerInstalled = false;
            }
        }

        // Remove any stale test provider before re-adding cleanly.
        try {
            locationManager.removeTestProvider(LocationManager.GPS_PROVIDER);
        } catch (Throwable ignored) {}

        if (Build.VERSION.SDK_INT >= 31) {
            Api31MockProvider.addTestProvider(locationManager);
        } else {
            addTestProviderLegacy(locationManager);
        }
        locationManager.setTestProviderEnabled(LocationManager.GPS_PROVIDER, true);
        providerInstalled = true;
    }

    private void scheduleTimeoutLocked() {
        if (timeoutFuture != null) {
            timeoutFuture.cancel(false);
        }
        final long expectedElapsed = lastFixElapsedMs;
        timeoutFuture = watchdog.schedule(() -> {
            synchronized (MockLocationEngine.this) {
                if (active && lastFixElapsedMs == expectedElapsed) {
                    stopMockingLocked("30s timeout");
                }
            }
        }, INACTIVITY_TIMEOUT_MS, TimeUnit.MILLISECONDS);
    }

    @SuppressWarnings("deprecation")
    private void stopMockingLocked(String reason) {
        if (timeoutFuture != null) {
            timeoutFuture.cancel(false);
            timeoutFuture = null;
        }
        boolean wasActive = active || providerInstalled;
        active = false;
        providerInstalled = false;
        if (locationManager != null && wasActive) {
            try {
                locationManager.clearTestProviderEnabled(LocationManager.GPS_PROVIDER);
            } catch (Throwable ignored) {}
            try {
                locationManager.clearTestProviderLocation(LocationManager.GPS_PROVIDER);
            } catch (Throwable ignored) {}
            try {
                locationManager.removeTestProvider(LocationManager.GPS_PROVIDER);
            } catch (Throwable ignored) {}
            Log.i(TAG, "Removed GPS test provider (" + reason + ")");
        }
    }

    private static final class Api29AppOps {
        static int checkMockLocation(AppOpsManager appOps, int uid, String pkg) {
            return appOps.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_MOCK_LOCATION, uid, pkg);
        }
    }

    @SuppressWarnings("deprecation")
    private static int checkMockLocationLegacy(AppOpsManager appOps, int uid, String pkg) {
        return appOps.checkOpNoThrow(AppOpsManager.OPSTR_MOCK_LOCATION, uid, pkg);
    }

    private static final class Api31MockProvider {
        static void addTestProvider(LocationManager lm) {
            ProviderProperties props = new ProviderProperties.Builder()
                    .setHasNetworkRequirement(false)
                    .setHasSatelliteRequirement(false)
                    .setHasCellRequirement(false)
                    .setHasMonetaryCost(false)
                    .setHasAltitudeSupport(true)
                    .setHasSpeedSupport(true)
                    .setHasBearingSupport(true)
                    .setPowerUsage(ProviderProperties.POWER_USAGE_LOW)
                    .setAccuracy(ProviderProperties.ACCURACY_FINE)
                    .build();
            lm.addTestProvider(LocationManager.GPS_PROVIDER, props);
        }
    }

    @SuppressWarnings("deprecation")
    private static void addTestProviderLegacy(LocationManager lm) {
        lm.addTestProvider(
                LocationManager.GPS_PROVIDER,
                false,
                false,
                false,
                false,
                true,
                true,
                true,
                Criteria.POWER_LOW,
                Criteria.ACCURACY_FINE
        );
    }
}
