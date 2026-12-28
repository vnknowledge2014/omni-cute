package local.mike.pixel3controller.agent;

import android.content.Context;
import android.content.SharedPreferences;

import local.mike.pixel3controller.core.ApplianceProtocol;

/**
 * Direct-Boot-safe preferences for Zero-ADB & Headless Appliance mode.
 * Stores ownerToken in Device Protected Storage (MODE_PRIVATE, never logged or exposed in /health).
 */
public final class AppliancePrefs {
    private static final String PREFS_NAME = "omni_appliance_prefs";
    private static final String KEY_ENABLED = "appliance_enabled";
    private static final String KEY_PORT = "appliance_port";
    private static final String KEY_OWNER_TOKEN = "owner_token";
    private static final String KEY_VOLUME_TRIGGER = "volume_trigger_enabled";
    private static final String KEY_CHARGE_LIMIT = "charge_limit_pct";
    private static final String KEY_KEEP_KEYGUARD_WALLET = "keep_keyguard_for_wallet";
    private static final String KEY_REMOTE_HOST = "remote_appliance_host";
    private static final String KEY_REMOTE_PORT = "remote_appliance_port";
    private static final String KEY_REMOTE_TOKEN = "remote_appliance_token";

    private AppliancePrefs() {}

    private static SharedPreferences prefs(Context ctx) {
        Context app = ctx.getApplicationContext();
        try {
            Context dp = app.createDeviceProtectedStorageContext();
            if (dp != null) {
                return dp.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            }
        } catch (Throwable ignored) {}
        return app.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
    }

    public static boolean isApplianceEnabled(Context ctx) {
        if (ctx == null) return true;
        return prefs(ctx).getBoolean(KEY_ENABLED, true);
    }

    public static void setApplianceEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        prefs(ctx).edit().putBoolean(KEY_ENABLED, enabled).apply();
    }

    public static int getAppliancePort(Context ctx) {
        if (ctx == null) return ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
        int raw = prefs(ctx).getInt(KEY_PORT, ApplianceProtocol.DEFAULT_APPLIANCE_PORT);
        return (raw > 0 && raw <= 65535) ? raw : ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
    }

    public static void setAppliancePort(Context ctx, int port) {
        if (ctx == null) return;
        int clamped = (port > 0 && port <= 65535) ? port : ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
        prefs(ctx).edit().putInt(KEY_PORT, clamped).apply();
    }

    public static synchronized String getOrCreateOwnerToken(Context ctx) {
        if (ctx == null) return "";
        SharedPreferences p = prefs(ctx);
        String existing = p.getString(KEY_OWNER_TOKEN, "");
        if (existing != null && existing.trim().length() >= 32) {
            return existing.trim();
        }
        String fresh = ApplianceProtocol.generateOwnerTokenHex();
        p.edit().putString(KEY_OWNER_TOKEN, fresh).commit();
        return fresh;
    }

    public static synchronized String rotateOwnerToken(Context ctx) {
        if (ctx == null) return "";
        String fresh = ApplianceProtocol.generateOwnerTokenHex();
        prefs(ctx).edit().putString(KEY_OWNER_TOKEN, fresh).commit();
        return fresh;
    }

    public static boolean isVolumeTriggerEnabled(Context ctx) {
        if (ctx == null) return false;
        return prefs(ctx).getBoolean(KEY_VOLUME_TRIGGER, false);
    }

    public static void setVolumeTriggerEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        prefs(ctx).edit().putBoolean(KEY_VOLUME_TRIGGER, enabled).apply();
    }

    public static int getChargeLimitPct(Context ctx) {
        if (ctx == null) return 80;
        int v = prefs(ctx).getInt(KEY_CHARGE_LIMIT, 80);
        return Math.max(50, Math.min(100, v));
    }

    public static void setChargeLimitPct(Context ctx, int pct) {
        if (ctx == null) return;
        prefs(ctx).edit().putInt(KEY_CHARGE_LIMIT, Math.max(50, Math.min(100, pct))).apply();
    }

    public static boolean isKeepKeyguardForWallet(Context ctx) {
        if (ctx == null) return true;
        return prefs(ctx).getBoolean(KEY_KEEP_KEYGUARD_WALLET, true);
    }

    public static void setKeepKeyguardForWallet(Context ctx, boolean keep) {
        if (ctx == null) return;
        prefs(ctx).edit().putBoolean(KEY_KEEP_KEYGUARD_WALLET, keep).apply();
    }

    public static String getRemoteHost(Context ctx) {
        if (ctx == null) return "";
        return prefs(ctx).getString(KEY_REMOTE_HOST, "");
    }

    public static void setRemoteHost(Context ctx, String host) {
        if (ctx == null) return;
        prefs(ctx).edit().putString(KEY_REMOTE_HOST, host == null ? "" : host.trim()).apply();
    }

    public static int getRemotePort(Context ctx) {
        if (ctx == null) return ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
        int raw = prefs(ctx).getInt(KEY_REMOTE_PORT, ApplianceProtocol.DEFAULT_APPLIANCE_PORT);
        return (raw > 0 && raw <= 65535) ? raw : ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
    }

    public static void setRemotePort(Context ctx, int port) {
        if (ctx == null) return;
        int clamped = (port > 0 && port <= 65535) ? port : ApplianceProtocol.DEFAULT_APPLIANCE_PORT;
        prefs(ctx).edit().putInt(KEY_REMOTE_PORT, clamped).apply();
    }

    public static String getRemoteToken(Context ctx) {
        if (ctx == null) return "";
        return prefs(ctx).getString(KEY_REMOTE_TOKEN, "");
    }

    public static void setRemoteToken(Context ctx, String token) {
        if (ctx == null) return;
        prefs(ctx).edit().putString(KEY_REMOTE_TOKEN, token == null ? "" : token.trim()).apply();
    }

    public static String maskToken(String token) {
        if (token == null || token.trim().isEmpty()) return "(empty)";
        String t = token.trim();
        if (t.length() <= 8) return "********";
        return t.substring(0, 4) + "..." + t.substring(t.length() - 4);
    }
}
