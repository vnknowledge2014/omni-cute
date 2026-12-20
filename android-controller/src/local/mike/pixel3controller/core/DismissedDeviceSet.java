package local.mike.pixel3controller.core;

import java.util.LinkedHashSet;
import java.util.Set;

/**
 * Pure-Java tracker for devices explicitly removed by the user so passive
 * discovery (PXDR :5567, LAN/Cloud Relay v2, Wi-Fi Aware, subnet scan) does
 * not resurrect them immediately after deletion.
 */
public final class DismissedDeviceSet {
    private final Set<String> keys = new LinkedHashSet<>();

    private static String clean(String s) {
        return s == null ? "" : s.trim();
    }

    private static boolean isUsableRealIp(String ip) {
        String c = clean(ip);
        return !c.isEmpty() && !c.startsWith("agent:");
    }

    public synchronized void addDevice(String id, String peerId, String ip) {
        String cId = clean(id);
        String cPeer = clean(peerId);
        if (!cId.isEmpty()) {
            keys.add("id:" + cId);
        }
        if (!cPeer.isEmpty()) {
            keys.add("peer:" + cPeer);
        }
        if (isUsableRealIp(ip)) {
            keys.add("ip:" + clean(ip));
        }
    }

    public synchronized void removeMatching(String id, String peerId, String ip) {
        String cId = clean(id);
        String cPeer = clean(peerId);
        if (!cId.isEmpty()) {
            keys.remove("id:" + cId);
        }
        if (!cPeer.isEmpty()) {
            keys.remove("peer:" + cPeer);
        }
        if (isUsableRealIp(ip)) {
            keys.remove("ip:" + clean(ip));
        }
    }

    public synchronized boolean matches(String id, String peerId, String ip) {
        String cId = clean(id);
        String cPeer = clean(peerId);
        if (!cId.isEmpty() && keys.contains("id:" + cId)) {
            return true;
        }
        if (!cPeer.isEmpty() && keys.contains("peer:" + cPeer)) {
            return true;
        }
        return isUsableRealIp(ip) && keys.contains("ip:" + clean(ip));
    }

    public synchronized void clear() {
        keys.clear();
    }

    public synchronized int size() {
        return keys.size();
    }

    public synchronized String serialize() {
        StringBuilder sb = new StringBuilder();
        for (String k : keys) {
            if (sb.length() > 0) sb.append('\n');
            sb.append(k);
        }
        return sb.toString();
    }

    public static DismissedDeviceSet deserialize(String raw) {
        DismissedDeviceSet set = new DismissedDeviceSet();
        if (raw == null || raw.isEmpty()) return set;
        for (String line : raw.split("\\r?\\n")) {
            String trimmed = line.trim();
            if (!trimmed.isEmpty()) {
                set.keys.add(trimmed);
            }
        }
        return set;
    }
}
