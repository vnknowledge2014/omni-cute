package local.mike.pixel3controller;

import android.content.Context;
import android.content.SharedPreferences;

import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.DismissedDeviceSet;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Persists known Wi-Fi ADB targets, peer discovery metadata, and global + per-device
 * Omni-Cute streaming preferences in SharedPreferences.
 */
public final class DeviceStore {
    private static final String PREFS_NAME = "pixel3_ctrl_prefs";
    private static final String KEY_DEVICES = "devices_json";
    private static final String KEY_DISMISSED_DEVICES = "dismissed_devices_v1";
    private static final String KEY_SETTINGS = "settings_json";
    private static final String KEY_DEVICE_SETTINGS_PREFIX = "device_settings_";
    private static final String KEY_NODE_ID = "continuity_node_id";

    public static final class SavedDevice {
        public final String id;
        public String name;
        public String ip;
        public int port;
        public long lastSeenMs;
        public String androidVersion;
        public String peerId;
        public String role;
        public String os;
        public int continuityPort;
        public boolean online;
        public transient boolean agentBeaconAlive;
        public transient boolean vpnBlockedLan;
        public transient boolean meshReturnBlocked;
        public transient String relayHost = "";
        public transient int relayPort = 0;
        public transient String relayName = "";
        public transient String transportMode = "";
        public transient String relayAgentId = "";
        public transient String relayToken = "";
        public transient boolean awareAvailable = false;

        public boolean isViaRelay() {
            return relayPort > 0 && relayHost != null && !relayHost.isEmpty();
        }

        public boolean isViaAware() {
            return "aware".equals(transportMode);
        }

        public boolean isViaCloudRelay() {
            return "cloud_v2".equals(transportMode);
        }

        public SavedDevice(String id, String name, String ip, int port, long lastSeenMs) {
            this(id, name, ip, port, lastSeenMs, "", "", "", "", 0);
        }

        public SavedDevice(String id, String name, String ip, int port, long lastSeenMs, String androidVersion) {
            this(id, name, ip, port, lastSeenMs, androidVersion, "", "", "", 0);
        }

        public SavedDevice(
                String id,
                String name,
                String ip,
                int port,
                long lastSeenMs,
                String androidVersion,
                String peerId,
                String role,
                String os,
                int continuityPort
        ) {
            this.id = id;
            this.name = name;
            this.ip = ip;
            this.port = port;
            this.lastSeenMs = lastSeenMs;
            this.androidVersion = (androidVersion != null) ? androidVersion : "";
            this.peerId = (peerId != null) ? peerId : "";
            this.role = (role != null) ? role : "";
            this.os = (os != null) ? os : "";
            this.continuityPort = Math.max(0, continuityPort);
        }

        public boolean isDiscoveredAgent() {
            return "agent".equalsIgnoreCase(role);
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
        public boolean keepSystemAudioOnSource = false;
        public int orientationMode = 0;
        public boolean forceIgnoreAppOrient = false;
        public int remoteLocalRot = 0;
        public int lockFoldRotation = 0; // 0=UNSPECIFIED, 1=LOCKED, 2=PORTRAIT, 3=LANDSCAPE
        public boolean adaptiveBitrate = true;
        public boolean multicastEnabled = false;
        public String multicastGroup = ControlClient.DEFAULT_MCAST_GROUP;
        public int multicastVideoPort = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
        public int multicastAudioPort = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
        public boolean gpsForwardEnabled = false;
        public boolean autoCopyOtp = true;
        public boolean followHandOrient = false;
        public boolean autoOpenHandoffUrl = false;
        public int videoCodecMode = ControlClient.VIDEO_CODEC_AUTO;
        public boolean rsFecEnabled = true;
        public boolean vrrIdleEnabled = true;
        public boolean intraRefreshEnabled = true;
        public int thermalCapTenthsC = 400;
        public String virtualDisplayPkg = "";
        public String cloudRelayHost = "";
        public int cloudRelayPort = 5579;
        public String cloudRelayToken = "";
        public boolean wifiAwareEnabled = true;
    }

    public static boolean isSyntheticAgentIp(String ip) {
        return ip != null && ip.startsWith("agent:");
    }

    private final SharedPreferences prefs;

    public DeviceStore(Context ctx) {
        this.prefs = ctx.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
    }

    public static String deviceKey(String ip, int port) {
        return (ip != null ? ip.trim() : "") + ":" + port;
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
                String peerId = o.optString("peerId", "");
                String role = o.optString("role", "");
                String os = o.optString("os", "");
                int cPort = o.optInt("continuityPort", 0);
                list.add(new SavedDevice(id, name, ip, port, seen, androidVer, peerId, role, os, cPort));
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
                o.put("peerId", d.peerId != null ? d.peerId : "");
                o.put("role", d.role != null ? d.role : "");
                o.put("os", d.os != null ? d.os : "");
                o.put("continuityPort", d.continuityPort);
                arr.put(o);
            }
            prefs.edit().putString(KEY_DEVICES, arr.toString()).apply();
        } catch (Throwable ignored) {}
    }

    public synchronized DismissedDeviceSet loadDismissed() {
        return DismissedDeviceSet.deserialize(prefs.getString(KEY_DISMISSED_DEVICES, ""));
    }

    private synchronized void saveDismissed(DismissedDeviceSet set) {
        prefs.edit().putString(KEY_DISMISSED_DEVICES, set.serialize()).apply();
    }

    public synchronized boolean isDismissed(String id, String peerId, String ip) {
        return loadDismissed().matches(id, peerId, ip);
    }

    public synchronized void unhideDevice(String id, String peerId, String ip) {
        DismissedDeviceSet set = loadDismissed();
        int before = set.size();
        set.removeMatching(id, peerId, ip);
        if (set.size() != before) {
            saveDismissed(set);
        }
    }

    public synchronized void clearDismissedDevices() {
        prefs.edit().remove(KEY_DISMISSED_DEVICES).apply();
    }

    public synchronized int getDismissedCount() {
        return loadDismissed().size();
    }

    public synchronized void upsertDevice(String name, String ip, int port) {
        unhideDevice(ip + ":" + port, "", ip);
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

    public synchronized void upsertDiscoveredPeerDevice(ContinuityPeer.PeerInfo peer) {
        if (peer == null || !peer.isAgent() || peer.ip == null || peer.ip.isEmpty()) return;
        String selfNodeId = getOrCreateNodeId();
        if (peer.id != null && peer.id.equals(selfNodeId)) return;
        int adbPort = peer.adbPort;
        if (adbPort <= 0 || adbPort > 65535) return;
        if (isDismissed(peer.ip + ":" + adbPort, peer.id, peer.ip)) return;

        List<SavedDevice> list = loadDevices();
        long now = peer.lastSeenMs > 0 ? peer.lastSeenMs : System.currentTimeMillis();
        String id = peer.ip + ":" + adbPort;
        boolean found = false;
        for (SavedDevice d : list) {
            boolean matchesAddr = d.ip.equals(peer.ip) && d.port == adbPort;
            boolean matchesPeer = peer.id != null && !peer.id.isEmpty() && peer.id.equals(d.peerId);
            if (matchesAddr || matchesPeer) {
                d.ip = peer.ip;
                d.port = adbPort;
                if (peer.name != null && !peer.name.isEmpty()
                        && (d.name == null || d.name.isEmpty() || d.name.startsWith("Android ("))) {
                    d.name = peer.name;
                }
                d.peerId = peer.id != null ? peer.id : d.peerId;
                d.role = peer.role != null ? peer.role : d.role;
                d.os = peer.os != null ? peer.os : d.os;
                d.continuityPort = peer.tcpPort;
                d.lastSeenMs = now;
                found = true;
                break;
            }
        }
        if (!found) {
            String safeName = (peer.name != null && !peer.name.isEmpty())
                    ? peer.name
                    : ("Android (" + peer.ip + ")");
            list.add(0, new SavedDevice(
                    id, safeName, peer.ip, adbPort, now, "",
                    peer.id, peer.role, peer.os, peer.tcpPort
            ));
        }
        saveDevices(list);
    }

    public synchronized void upsertDiscoveredRemoteAgent(
            String agentId,
            String name,
            String fallbackIp,
            int adbPort,
            int pxdrPort
    ) {
        upsertDiscoveredRemoteAgent(agentId, name, fallbackIp, adbPort, pxdrPort, false);
    }

    public synchronized void upsertDiscoveredRemoteAgent(
            String agentId,
            String name,
            String fallbackIp,
            int adbPort,
            int pxdrPort,
            boolean userInitiated
    ) {
        if (agentId == null || agentId.trim().isEmpty() || adbPort <= 0 || adbPort > 65535) return;
        String cleanId = agentId.trim();
        String selfNodeId = getOrCreateNodeId();
        if (cleanId.equals(selfNodeId)) return;
        String cleanFallback = fallbackIp != null ? fallbackIp.trim() : "";
        String cleanName = (name != null && !name.trim().isEmpty()) ? name.trim() : cleanId;
        int effPxdr = (pxdrPort > 0 && pxdrPort <= 65535) ? pxdrPort : ContinuityPeer.DEFAULT_PORT;
        String candId = !cleanFallback.isEmpty() ? (cleanFallback + ":" + adbPort) : ("agent:" + cleanId);
        if (userInitiated) {
            unhideDevice(candId, cleanId, cleanFallback);
            unhideDevice("agent:" + cleanId, cleanId, cleanFallback);
        } else if (isDismissed(candId, cleanId, cleanFallback)
                || isDismissed("agent:" + cleanId, cleanId, cleanFallback)) {
            return;
        }

        List<SavedDevice> list = loadDevices();
        long now = System.currentTimeMillis();
        boolean found = false;
        for (SavedDevice d : list) {
            boolean matchPeer = cleanId.equals(d.peerId);
            boolean matchIp = !cleanFallback.isEmpty() && cleanFallback.equals(d.ip) && d.port == adbPort;
            if (matchPeer || matchIp) {
                d.peerId = cleanId;
                d.role = "agent";
                d.os = "android";
                if (!cleanFallback.isEmpty() && (d.ip == null || d.ip.isEmpty() || isSyntheticAgentIp(d.ip))) {
                    d.ip = cleanFallback;
                }
                d.port = adbPort;
                d.continuityPort = effPxdr;
                if (d.name == null || d.name.isEmpty() || d.name.startsWith("Android (") || d.name.startsWith("agent-")) {
                    d.name = cleanName;
                }
                d.lastSeenMs = now;
                found = true;
                break;
            }
        }
        if (!found) {
            String ip = !cleanFallback.isEmpty() ? cleanFallback : ("agent:" + cleanId);
            String devId = !cleanFallback.isEmpty() ? (cleanFallback + ":" + adbPort) : ("agent:" + cleanId);
            list.add(0, new SavedDevice(
                    devId, cleanName, ip, adbPort, now, "",
                    cleanId, "agent", "android", effPxdr
            ));
        }
        saveDevices(list);
    }

    public synchronized void updateDeviceMetadata(String ip, int port, String modelName, String androidVersion) {
        if (ip == null || ip.isEmpty()) return;
        String normVer = "";
        if (androidVersion != null) {
            String trimmed = androidVersion.trim();
            if (!trimmed.isEmpty()) {
                normVer = trimmed.toLowerCase(Locale.US).startsWith("android")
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
        DismissedDeviceSet dismissed = loadDismissed();
        boolean recorded = false;
        for (SavedDevice d : list) {
            if (d.id.equals(id)) {
                dismissed.addDevice(d.id, d.peerId, d.ip);
                recorded = true;
            }
        }
        if (!recorded && id != null && !id.trim().isEmpty()) {
            dismissed.addDevice(id, "", "");
        }
        saveDismissed(dismissed);
        list.removeIf(d -> d.id.equals(id));
        saveDevices(list);
        if (id != null && !id.isEmpty()) {
            prefs.edit().remove(KEY_DEVICE_SETTINGS_PREFIX + id).apply();
        }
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
        return parsePrefsJson(prefs.getString(KEY_SETTINGS, null), new Prefs());
    }

    public void savePrefs(Prefs p) {
        prefs.edit().putString(KEY_SETTINGS, serializePrefsJson(p).toString()).apply();
    }

    public Prefs loadPrefsForDevice(String deviceId) {
        Prefs base = loadPrefs();
        if (deviceId == null || deviceId.isEmpty()) return base;
        String devRaw = prefs.getString(KEY_DEVICE_SETTINGS_PREFIX + deviceId, null);
        if (devRaw == null || devRaw.isEmpty()) return base;
        return parsePrefsJson(devRaw, base);
    }

    public void savePrefsForDevice(String deviceId, Prefs p) {
        savePrefs(p);
        if (deviceId != null && !deviceId.isEmpty()) {
            prefs.edit().putString(KEY_DEVICE_SETTINGS_PREFIX + deviceId, serializePrefsJson(p).toString()).apply();
        }
    }

    private static Prefs parsePrefsJson(String raw, Prefs defaults) {
        Prefs p = copyPrefs(defaults);
        if (raw == null || raw.isEmpty()) return p;
        try {
            JSONObject o = new JSONObject(raw);
            p.turnScreenOff = o.optBoolean("turnScreenOff", p.turnScreenOff);
            p.autoFitVmDisplay = o.optBoolean("autoFitVmDisplay", p.autoFitVmDisplay);
            p.autoSyncClipboard = o.optBoolean("autoSyncClipboard", p.autoSyncClipboard);
            p.maxSize = o.optInt("maxSize", p.maxSize);
            p.bitrateBps = o.optInt("bitrateBps", p.bitrateBps);
            p.mediaAudioMode = clampRange(o.optInt("mediaAudioMode", p.mediaAudioMode), 0, 2);
            p.callAudioMode = clampRange(o.optInt("callAudioMode", p.callAudioMode), 0, 2);
            p.audioSyncDelayMs = clampRange(o.optInt("audioSyncDelayMs", p.audioSyncDelayMs), 0, 150);
            p.micUplinkEnabled = o.optBoolean("micUplinkEnabled", p.micUplinkEnabled);
            p.preferBtHfp = o.optBoolean("preferBtHfp", p.preferBtHfp);
            p.keepSystemAudioOnSource = o.optBoolean("keepSystemAudioOnSource", p.keepSystemAudioOnSource);
            p.orientationMode = clampRange(o.optInt("orientationMode", p.orientationMode), 0, 5);
            p.forceIgnoreAppOrient = o.optBoolean("forceIgnoreAppOrient", p.forceIgnoreAppOrient);
            p.remoteLocalRot = ((o.optInt("remoteLocalRot", p.remoteLocalRot) % 4) + 4) % 4;
            Object lockRaw = o.opt("lockFoldRotation");
            if (lockRaw instanceof Boolean) {
                p.lockFoldRotation = ((Boolean) lockRaw) ? 1 : 0;
            } else {
                p.lockFoldRotation = clampRange(o.optInt("lockFoldRotation", p.lockFoldRotation), 0, 3);
            }
            p.adaptiveBitrate = o.optBoolean("adaptiveBitrate", p.adaptiveBitrate);
            p.multicastEnabled = o.optBoolean("multicastEnabled", p.multicastEnabled);
            String mGroup = o.optString("multicastGroup", p.multicastGroup);
            p.multicastGroup = (ControlClient.parseIpv4BE(mGroup) != 0)
                    ? mGroup.trim()
                    : ControlClient.DEFAULT_MCAST_GROUP;
            int mVPort = o.optInt("multicastVideoPort", p.multicastVideoPort);
            p.multicastVideoPort = (mVPort > 0 && mVPort <= 65535) ? mVPort : ControlClient.DEFAULT_MCAST_VIDEO_PORT;
            int mAPort = o.optInt("multicastAudioPort", p.multicastAudioPort);
            p.multicastAudioPort = (mAPort > 0 && mAPort <= 65535) ? mAPort : ControlClient.DEFAULT_MCAST_AUDIO_PORT;
            p.gpsForwardEnabled = o.optBoolean("gpsForwardEnabled", p.gpsForwardEnabled);
            p.autoCopyOtp = o.optBoolean("autoCopyOtp", p.autoCopyOtp);
            p.followHandOrient = o.optBoolean("followHandOrient", p.followHandOrient);
            p.autoOpenHandoffUrl = o.optBoolean("autoOpenHandoffUrl", p.autoOpenHandoffUrl);
            p.videoCodecMode = clampRange(o.optInt("videoCodecMode", p.videoCodecMode), 0, 3);
            p.rsFecEnabled = o.optBoolean("rsFecEnabled", p.rsFecEnabled);
            p.vrrIdleEnabled = o.optBoolean("vrrIdleEnabled", p.vrrIdleEnabled);
            p.intraRefreshEnabled = o.optBoolean("intraRefreshEnabled", p.intraRefreshEnabled);
            p.thermalCapTenthsC = clampRange(o.optInt("thermalCapTenthsC", p.thermalCapTenthsC), 0, 600);
            p.virtualDisplayPkg = o.optString("virtualDisplayPkg", p.virtualDisplayPkg);
            p.cloudRelayHost = o.optString("cloudRelayHost", p.cloudRelayHost);
            p.cloudRelayPort = clampRange(o.optInt("cloudRelayPort", p.cloudRelayPort), 1, 65535);
            p.cloudRelayToken = o.optString("cloudRelayToken", p.cloudRelayToken);
            p.wifiAwareEnabled = o.optBoolean("wifiAwareEnabled", p.wifiAwareEnabled);
        } catch (Throwable ignored) {}
        return p;
    }

    private static JSONObject serializePrefsJson(Prefs p) {
        JSONObject o = new JSONObject();
        try {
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
            o.put("keepSystemAudioOnSource", p.keepSystemAudioOnSource);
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
            o.put("gpsForwardEnabled", p.gpsForwardEnabled);
            o.put("autoCopyOtp", p.autoCopyOtp);
            o.put("followHandOrient", p.followHandOrient);
            o.put("autoOpenHandoffUrl", p.autoOpenHandoffUrl);
            o.put("videoCodecMode", clampRange(p.videoCodecMode, 0, 3));
            o.put("rsFecEnabled", p.rsFecEnabled);
            o.put("vrrIdleEnabled", p.vrrIdleEnabled);
            o.put("intraRefreshEnabled", p.intraRefreshEnabled);
            o.put("thermalCapTenthsC", clampRange(p.thermalCapTenthsC, 0, 600));
            o.put("virtualDisplayPkg", p.virtualDisplayPkg != null ? p.virtualDisplayPkg : "");
            o.put("cloudRelayHost", p.cloudRelayHost != null ? p.cloudRelayHost : "");
            o.put("cloudRelayPort", clampRange(p.cloudRelayPort, 1, 65535));
            o.put("cloudRelayToken", p.cloudRelayToken != null ? p.cloudRelayToken : "");
            o.put("wifiAwareEnabled", p.wifiAwareEnabled);
        } catch (Throwable ignored) {}
        return o;
    }

    private static Prefs copyPrefs(Prefs src) {
        Prefs p = new Prefs();
        if (src == null) return p;
        p.turnScreenOff = src.turnScreenOff;
        p.autoFitVmDisplay = src.autoFitVmDisplay;
        p.autoSyncClipboard = src.autoSyncClipboard;
        p.maxSize = src.maxSize;
        p.bitrateBps = src.bitrateBps;
        p.mediaAudioMode = src.mediaAudioMode;
        p.callAudioMode = src.callAudioMode;
        p.audioSyncDelayMs = src.audioSyncDelayMs;
        p.micUplinkEnabled = src.micUplinkEnabled;
        p.preferBtHfp = src.preferBtHfp;
        p.keepSystemAudioOnSource = src.keepSystemAudioOnSource;
        p.orientationMode = src.orientationMode;
        p.forceIgnoreAppOrient = src.forceIgnoreAppOrient;
        p.remoteLocalRot = src.remoteLocalRot;
        p.lockFoldRotation = src.lockFoldRotation;
        p.adaptiveBitrate = src.adaptiveBitrate;
        p.multicastEnabled = src.multicastEnabled;
        p.multicastGroup = src.multicastGroup;
        p.multicastVideoPort = src.multicastVideoPort;
        p.multicastAudioPort = src.multicastAudioPort;
        p.gpsForwardEnabled = src.gpsForwardEnabled;
        p.autoCopyOtp = src.autoCopyOtp;
        p.followHandOrient = src.followHandOrient;
        p.autoOpenHandoffUrl = src.autoOpenHandoffUrl;
        p.videoCodecMode = src.videoCodecMode;
        p.rsFecEnabled = src.rsFecEnabled;
        p.vrrIdleEnabled = src.vrrIdleEnabled;
        p.intraRefreshEnabled = src.intraRefreshEnabled;
        p.thermalCapTenthsC = src.thermalCapTenthsC;
        p.virtualDisplayPkg = src.virtualDisplayPkg;
        p.cloudRelayHost = src.cloudRelayHost;
        p.cloudRelayPort = src.cloudRelayPort;
        p.cloudRelayToken = src.cloudRelayToken;
        p.wifiAwareEnabled = src.wifiAwareEnabled;
        return p;
    }

    private static int clampRange(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }
}
