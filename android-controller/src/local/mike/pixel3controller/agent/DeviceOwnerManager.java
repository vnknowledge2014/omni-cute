package local.mike.pixel3controller.agent;

import android.Manifest;
import android.app.admin.DevicePolicyManager;
import android.content.ComponentName;
import android.content.Context;
import android.net.wifi.WifiManager;
import android.net.wifi.WifiNetworkSuggestion;
import android.os.Build;
import android.util.Log;

import java.util.Collections;
import java.util.List;

/**
 * Safe wrapper around DevicePolicyManager and WifiNetworkSuggestion.
 * Never disables keyguard when AppliancePrefs.isKeepKeyguardForWallet(ctx) is true
 * so Google Wallet cards are never wiped on locked-bootloader devices.
 */
public final class DeviceOwnerManager {
    private static final String TAG = "OmniDeviceOwner";

    private DeviceOwnerManager() {}

    public static ComponentName adminComponent(Context ctx) {
        return new ComponentName(ctx.getApplicationContext(), OmniDeviceAdminReceiver.class);
    }

    public static boolean isDeviceOwner(Context ctx) {
        if (ctx == null) return false;
        try {
            DevicePolicyManager dpm = ctx.getSystemService(DevicePolicyManager.class);
            return dpm != null && dpm.isDeviceOwnerApp(ctx.getPackageName());
        } catch (Throwable ignored) {
            return false;
        }
    }

    public static String setupCommand() {
        return "adb shell dpm set-device-owner local.mike.pixel3controller/.agent.OmniDeviceAdminReceiver";
    }

    public static int grantStandardPermissionsSilently(Context ctx) {
        if (ctx == null || !isDeviceOwner(ctx)) return 0;
        DevicePolicyManager dpm = ctx.getSystemService(DevicePolicyManager.class);
        if (dpm == null) return 0;
        ComponentName admin = adminComponent(ctx);
        String pkg = ctx.getPackageName();
        String[] perms = new String[] {
                Manifest.permission.CAMERA,
                Manifest.permission.RECORD_AUDIO,
                Manifest.permission.ACCESS_FINE_LOCATION,
                Manifest.permission.ACCESS_COARSE_LOCATION,
                "android.permission.POST_NOTIFICATIONS",
                "android.permission.BLUETOOTH_CONNECT"
        };
        int granted = 0;
        for (String perm : perms) {
            try {
                boolean ok = dpm.setPermissionGrantState(
                        admin,
                        pkg,
                        perm,
                        DevicePolicyManager.PERMISSION_GRANT_STATE_GRANTED
                );
                if (ok) granted++;
            } catch (Throwable ignored) {}
        }
        Log.i(TAG, "Silently granted " + granted + " runtime permissions via Device Owner");
        return granted;
    }

    public static boolean keepAccessibilityPermitted(Context ctx) {
        if (ctx == null || !isDeviceOwner(ctx)) return false;
        try {
            DevicePolicyManager dpm = ctx.getSystemService(DevicePolicyManager.class);
            if (dpm == null) return false;
            return dpm.setPermittedAccessibilityServices(adminComponent(ctx), null);
        } catch (Throwable t) {
            Log.w(TAG, "setPermittedAccessibilityServices failed: " + t.getMessage());
            return false;
        }
    }

    public static boolean rebootDevice(Context ctx) {
        if (ctx == null) return false;
        if (!isDeviceOwner(ctx)) return false;
        try {
            DevicePolicyManager dpm = ctx.getSystemService(DevicePolicyManager.class);
            if (dpm == null) return false;
            dpm.reboot(adminComponent(ctx));
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "Device Owner reboot failed: " + t.getMessage());
            return false;
        }
    }

    public static boolean lockScreenNow(Context ctx) {
        if (ctx == null || !isDeviceOwner(ctx)) return false;
        try {
            DevicePolicyManager dpm = ctx.getSystemService(DevicePolicyManager.class);
            if (dpm == null) return false;
            dpm.lockNow();
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "lockNow failed: " + t.getMessage());
            return false;
        }
    }

    /**
     * Suggests a Wi-Fi network using official Android 10+ WifiNetworkSuggestion API
     * (works with zero ADB, zero Root, and even without Device Owner).
     */
    public static String addOrSuggestWifi(Context ctx, String ssid, String password) {
        if (ctx == null || ssid == null || ssid.trim().isEmpty()) {
            return "error:missing_ssid";
        }
        String cleanSsid = ssid.trim();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                WifiManager wm = ctx.getSystemService(WifiManager.class);
                if (wm == null) return "error:no_wifi_manager";
                WifiNetworkSuggestion.Builder b = new WifiNetworkSuggestion.Builder()
                        .setSsid(cleanSsid)
                        .setPriority(20);
                if (password != null && !password.isEmpty()) {
                    b.setWpa2Passphrase(password);
                }
                List<WifiNetworkSuggestion> list = Collections.singletonList(b.build());
                int status = wm.addNetworkSuggestions(list);
                if (status == WifiManager.STATUS_NETWORK_SUGGESTIONS_SUCCESS) {
                    return "ok:suggested";
                }
                if (status == WifiManager.STATUS_NETWORK_SUGGESTIONS_ERROR_ADD_DUPLICATE) {
                    return "ok:already_suggested";
                }
                return "error:status_" + status;
            } catch (Throwable t) {
                return "error:" + t.getMessage();
            }
        }
        return "error:requires_android_10";
    }
}
