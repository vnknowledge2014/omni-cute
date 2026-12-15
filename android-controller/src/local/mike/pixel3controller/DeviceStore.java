package local.mike.pixel3controller;

import android.content.Context;
import android.content.SharedPreferences;

import local.mike.pixel3controller.core.ControlClient;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/**
 * Persists known Wi-Fi ADB targets and streaming preferences in SharedPreferences.
 */
public final class DeviceStore {
    private static final String PREFS_NAME = "pixel3_ctrl_prefs";
    private static final String KEY_DEVICES = "devices_json";
    private static final String KEY_SETTINGS = "settings_json";
    private static final String KEY_NODE_ID = "continuity_node_id";

    public static final class SavedDevice {
        public final String id;
        public String name;
        public String ip;
        public int port;
        public long lastSeenMs;
        public String androidVersion;
        public boolean online;

        public SavedDevice(String id, String name, String ip, int port, long lastSeenMs) {
            this(id, name, ip, port, lastSeenMs, "");
        }

        public SavedDevice(String id, String name, String ip, int port, long lastSeenMs, String androidVersion) {
            this.id = id;
            this.name = name;
            this.ip = ip;
            this.port = port;
            this.lastSeenMs = lastSeenMs;
            this.androidVersion = (androidVersion != null) ? androidVersion : "";
        }
    }

    public static final class Prefs {
        public boolean turnScreenOff = true;
        public boolean autoFitVmDisplay = true;
        public boolean autoSyncClipboard = true;
        public int maxSize = 1920;
        public int bitrateBps = 5_000_000;
        public int mediaAudioMode = 0;
        public int callAudioMode = 0;
        public int audioSyncDelayMs = 25;
        public boolean micUplinkEnabled = false;
        public boolean preferBtHfp = false;
        public int orientationMode = 0;
        public boolean forceIgnoreAppOrient = false;
        public int remoteLocalRot = 0;
        public int lockFoldRotation = 0; // 0=UNSPECIFIED, 1=LOCKED, 2=PORTRAIT, 3=LANDSCAPE
        public boolean adaptiveBitrate = true;
        public boolean multicastEnabled = false;
        public String multicastGroup = ControlClient.DEFAULT_MCAST_GROUP;
        public int multicastVideoPort = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
        public int multicastAudioPort = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
    }

    private final SharedPreferences prefs;

    public DeviceStore(Context ctx) {
        this.prefs = ctx.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
    }

    public List<SavedDevice> loadDevices() {
        List<SavedDevice> list = new ArrayList<>();
        String raw = prefs.getString(KEY_DEVICES, null);
        if (raw == null || raw.isEmpty()) {
            return list;
        }
        try {
            JSONArray arr = new JSONArray(raw);
            for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.getJSONObject(i);
                String ip = o.optString("ip", "");
                int port = o.optInt("port", 5555);
                if (ip.isEmpty()) continue;
                String id = o.optString("id", ip + ":" + port);
                String name = o.optString("name", "Android (" + ip + ")");
                long seen = o.optLong("lastSeenMs", 0L);
                String androidVer = o.optString("androidVersion", "");
                list.add(new SavedDevice(id, name, ip, port, seen, androidVer));
            }
        } catch (Throwable ignored) {}
        return list;
    }

    public void saveDevices(List<SavedDevice> list) {
        JSONArray arr = new JSONArray();
        try {
            for (SavedDevice d : list) {
                JSONObject o = new JSONObject();
                o.put("id", d.id);
                o.put("name", d.name);
                o.put("ip", d.ip);
                o.put("port", d.port);
                o.put("lastSeenMs", d.lastSeenMs);
                o.put("androidVersion", d.androidVersion != null ? d.androidVersion : "");
                arr.put(o);
            }
            prefs.edit().putString(KEY_DEVICES, arr.toString()).apply();
        } catch (Throwable ignored) {}
    }

    public synchronized void upsertDevice(String name, String ip, int port) {
        List<SavedDevice> list = loadDevices();
        String id = ip + ":" + port;
        boolean found = false;
        long now = System.currentTimeMillis();
        for (SavedDevice d : list) {
            if (d.id.equals(id) || (d.ip.equals(ip) && d.port == port)) {
                if (name != null && !name.isEmpty()) d.name = name;
                d.lastSeenMs = now;
                found = true;
                break;
            }
        }
        if (!found) {
            String safeName = (name == null || name.isEmpty()) ? ("Android (" + ip + ")") : name;
            list.add(0, new SavedDevice(id, safeName, ip, port, now, ""));
        }
        saveDevices(list);
    }

    public synchronized void updateDeviceMetadata(String ip, int port, String modelName, String androidVersion) {
        if (ip == null || ip.isEmpty()) return;
        String normVer = "";
        if (androidVersion != null) {
            String trimmed = androidVersion.trim();
            if (!trimmed.isEmpty()) {
                normVer = trimmed.toLowerCase(java.util.Locale.US).startsWith("android")
                        ? trimmed
                        : ("Android " + trimmed);
            }
        }
        String cleanModel = (modelName != null) ? modelName.trim() : "";

        List<SavedDevice> list = loadDevices();
        long now = System.currentTimeMillis();
        boolean found = false;
        for (SavedDevice d : list) {
            if (d.ip.equals(ip) && d.port == port) {
                if (!cleanModel.isEmpty() && (d.name == null || d.name.isEmpty() || d.name.startsWith("Android ("))) {
                    d.name = cleanModel;
                }
                if (!normVer.isEmpty()) {
                    d.androidVersion = normVer;
                }
                d.lastSeenMs = now;
                found = true;
                break;
            }
        }
        if (!found) {
            String safeName = !cleanModel.isEmpty() ? cleanModel : ("Android (" + ip + ")");
            list.add(0, new SavedDevice(ip + ":" + port, safeName, ip, port, now, normVer));
        }
        saveDevices(list);
    }

    public synchronized void removeDevice(String id) {
        List<SavedDevice> list = loadDevices();
        list.removeIf(d -> d.id.equals(id));
        saveDevices(list);
    }

    public synchronized String getOrCreateNodeId() {
        String id = prefs.getString(KEY_NODE_ID, null);
        if (id == null || id.isEmpty()) {
            id = "and_" + java.util.UUID.randomUUID().toString().replace("-", "").substring(0, 12);
            prefs.edit().putString(KEY_NODE_ID, id).apply();
        }
        return id;
    }

    public Prefs loadPrefs() {
        Prefs p = new Prefs();
        String raw = prefs.getString(KEY_SETTINGS, null);
        if (raw == null || raw.isEmpty()) return p;
        try {
            JSONObject o = new JSONObject(raw);
            p.turnScreenOff = o.optBoolean("turnScreenOff", true);
            p.autoFitVmDisplay = o.optBoolean("autoFitVmDisplay", true);
            p.autoSyncClipboard = o.optBoolean("autoSyncClipboard", true);
            p.maxSize = o.optInt("maxSize", 1920);
            p.bitrateBps = o.optInt("bitrateBps", 5_000_000);
            p.mediaAudioMode = clampRange(o.optInt("mediaAudioMode", 0), 0, 2);
            p.callAudioMode = clampRange(o.optInt("callAudioMode", 0), 0, 2);
            p.audioSyncDelayMs = clampRange(o.optInt("audioSyncDelayMs", 25), 0, 150);
            p.micUplinkEnabled = o.optBoolean("micUplinkEnabled", false);
            p.preferBtHfp = o.optBoolean("preferBtHfp", false);
            p.orientationMode = clampRange(o.optInt("orientationMode", 0), 0, 5);
            p.forceIgnoreAppOrient = o.optBoolean("forceIgnoreAppOrient", false);
            p.remoteLocalRot = ((o.optInt("remoteLocalRot", 0) % 4) + 4) % 4;
            Object lockRaw = o.opt("lockFoldRotation");
            if (lockRaw instanceof Boolean) {
                p.lockFoldRotation = ((Boolean) lockRaw) ? 1 : 0;
            } else {
                p.lockFoldRotation = clampRange(o.optInt("lockFoldRotation", 0), 0, 3);
            }
            p.adaptiveBitrate = o.optBoolean("adaptiveBitrate", true);
            p.multicastEnabled = o.optBoolean("multicastEnabled", false);
            String mGroup = o.optString("multicastGroup", ControlClient.DEFAULT_MCAST_GROUP);
            p.multicastGroup = (ControlClient.parseIpv4BE(mGroup) != 0)
                    ? mGroup.trim()
                    : ControlClient.DEFAULT_MCAST_GROUP;
            int mVPort = o.optInt("multicastVideoPort", ControlClient.DEFAULT_MCAST_VIDEO_PORT);
            p.multicastVideoPort = (mVPort > 0 && mVPort <= 65535) ? mVPort : ControlClient.DEFAULT_MCAST_VIDEO_PORT;
            int mAPort = o.optInt("multicastAudioPort", ControlClient.DEFAULT_MCAST_AUDIO_PORT);
            p.multicastAudioPort = (mAPort > 0 && mAPort <= 65535) ? mAPort : ControlClient.DEFAULT_MCAST_AUDIO_PORT;
        } catch (Throwable ignored) {}
        return p;
    }

    public void savePrefs(Prefs p) {
        try {
            JSONObject o = new JSONObject();
            o.put("turnScreenOff", p.turnScreenOff);
            o.put("autoFitVmDisplay", p.autoFitVmDisplay);
            o.put("autoSyncClipboard", p.autoSyncClipboard);
            o.put("maxSize", p.maxSize);
            o.put("bitrateBps", p.bitrateBps);
            o.put("mediaAudioMode", clampRange(p.mediaAudioMode, 0, 2));
            o.put("callAudioMode", clampRange(p.callAudioMode, 0, 2));
            o.put("audioSyncDelayMs", clampRange(p.audioSyncDelayMs, 0, 150));
            o.put("micUplinkEnabled", p.micUplinkEnabled);
            o.put("preferBtHfp", p.preferBtHfp);
            o.put("orientationMode", clampRange(p.orientationMode, 0, 5));
            o.put("forceIgnoreAppOrient", p.forceIgnoreAppOrient);
            o.put("remoteLocalRot", ((p.remoteLocalRot % 4) + 4) % 4);
            o.put("lockFoldRotation", clampRange(p.lockFoldRotation, 0, 3));
            o.put("adaptiveBitrate", p.adaptiveBitrate);
            o.put("multicastEnabled", p.multicastEnabled);
            String safeGroup = (ControlClient.parseIpv4BE(p.multicastGroup) != 0)
                    ? p.multicastGroup.trim()
                    : ControlClient.DEFAULT_MCAST_GROUP;
            o.put("multicastGroup", safeGroup);
            int safeVPort = (p.multicastVideoPort > 0 && p.multicastVideoPort <= 65535)
                    ? p.multicastVideoPort
                    : ControlClient.DEFAULT_MCAST_VIDEO_PORT;
            int safeAPort = (p.multicastAudioPort > 0 && p.multicastAudioPort <= 65535)
                    ? p.multicastAudioPort
                    : ControlClient.DEFAULT_MCAST_AUDIO_PORT;
            o.put("multicastVideoPort", safeVPort);
            o.put("multicastAudioPort", safeAPort);
            prefs.edit().putString(KEY_SETTINGS, o.toString()).apply();
        } catch (Throwable ignored) {}
    }

    private static int clampRange(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }
}
