package local.mike.pixel3controller.agent;

import android.content.Context;
import android.content.SharedPreferences;

import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

/**
 * Direct-Boot-safe preferences for Omni-Cute's unified Agent (Source) mode.
 * Stored in Device Protected Storage so BootReceiver and EnableAdbJobService
 * can read Agent state safely on LOCKED_BOOT_COMPLETED before user unlock.
 */
public final class AgentModePrefs {
    private static final String PREFS_NAME = "omni_agent_boot_prefs";
    private static final String KEY_AGENT_ENABLED = "agent_mode_enabled";
    private static final String KEY_SELECTED_TAB = "selected_main_tab";
    private static final String KEY_HINT_IPS = "agent_hint_ips";

    private AgentModePrefs() {}

    private static SharedPreferences bootPrefs(Context ctx) {
        Context app = ctx.getApplicationContext();
        try {
            Context dp = app.createDeviceProtectedStorageContext();
            if (dp != null) {
                return dp.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            }
        } catch (Throwable ignored) {}
        return app.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
    }

    public static boolean isAgentModeEnabled(Context ctx) {
        if (ctx == null) return false;
        try {
            return bootPrefs(ctx).getBoolean(KEY_AGENT_ENABLED, false);
        } catch (Throwable ignored) {
            return false;
        }
    }

    public static void setAgentModeEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        try {
            bootPrefs(ctx).edit().putBoolean(KEY_AGENT_ENABLED, enabled).commit();
        } catch (Throwable ignored) {}
    }

    public static int getSelectedMainTab(Context ctx) {
        if (ctx == null) return 0;
        try {
            int raw = bootPrefs(ctx).getInt(KEY_SELECTED_TAB, 0);
            return (raw >= 0 && raw <= 2) ? raw : 0;
        } catch (Throwable ignored) {
            return 0;
        }
    }

    public static void setSelectedMainTab(Context ctx, int tab) {
        if (ctx == null) return;
        int clamped = (tab >= 0 && tab <= 2) ? tab : 0;
        try {
            bootPrefs(ctx).edit().putInt(KEY_SELECTED_TAB, clamped).apply();
        } catch (Throwable ignored) {}
    }

    public static List<String> loadHintIps(Context ctx) {
        List<String> out = new ArrayList<>();
        if (ctx == null) return out;
        try {
            String raw = bootPrefs(ctx).getString(KEY_HINT_IPS, "");
            if (raw != null && !raw.isEmpty()) {
                for (String part : raw.split(",")) {
                    String ip = part.trim();
                    if (!ip.isEmpty() && !ip.startsWith("127.") && !out.contains(ip)) {
                        out.add(ip);
                    }
                }
            }
        } catch (Throwable ignored) {}
        return out;
    }

    public static void addHintIp(Context ctx, String ip) {
        if (ctx == null || ip == null) return;
        String clean = ip.trim();
        if (clean.isEmpty() || clean.startsWith("127.")) return;
        Set<String> set = new LinkedHashSet<>(loadHintIps(ctx));
        set.add(clean);
        saveHintIps(ctx, set);
    }

    public static void removeHintIp(Context ctx, String ip) {
        if (ctx == null || ip == null) return;
        String clean = ip.trim();
        Set<String> set = new LinkedHashSet<>(loadHintIps(ctx));
        set.remove(clean);
        saveHintIps(ctx, set);
    }

    public static void clearHintIps(Context ctx) {
        if (ctx == null) return;
        try {
            bootPrefs(ctx).edit().remove(KEY_HINT_IPS).apply();
        } catch (Throwable ignored) {}
    }

    private static void saveHintIps(Context ctx, Set<String> ips) {
        StringBuilder sb = new StringBuilder();
        for (String ip : ips) {
            if (sb.length() > 0) sb.append(',');
            sb.append(ip);
        }
        try {
            bootPrefs(ctx).edit().putString(KEY_HINT_IPS, sb.toString()).apply();
        } catch (Throwable ignored) {}
    }
}
