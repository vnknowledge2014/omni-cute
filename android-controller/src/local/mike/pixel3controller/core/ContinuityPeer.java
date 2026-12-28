package local.mike.pixel3controller.core;

import java.io.BufferedInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.InterfaceAddress;
import java.net.NetworkInterface;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.CRC32;

/**
 * Pure-Java LAN Continuity ("PXDR v2") engine wire-compatible with server-core, omni-agent,
 * desktop-rust, and desktop-macos-swift:
 * - Bypasses Android VPN via NetworkSocketBinder (Wi-Fi direct socket binding)
 * - UDP subnet broadcast + direct unicast hint discovery (beacons with role/adbPort)
 * - Binary TCP streaming for Universal Clipboard (text & PNG images), OmniDrop files,
 *   URL Handoff, Mirrored Notifications (post/remove/action), GPS fixes, and Haptics.
 */
public final class ContinuityPeer {
    public static final int DEFAULT_PORT = 5567;
    public static final int MAGIC_PXDR = 0x50584452; // "PXDR"
    public static final int MAGIC_OKAY = 0x4F4B4159; // "OKAY"

    public static final byte KIND_CLIP_TEXT = 1;
    public static final byte KIND_FILE_PUSH = 2;
    public static final byte KIND_PING = 3;
    public static final byte KIND_CLIP_IMAGE = 4;
    public static final byte KIND_URL_HANDOFF = 5;
    public static final byte KIND_NOTIF_POST = 6;
    public static final byte KIND_NOTIF_REMOVE = 7;
    public static final byte KIND_NOTIF_ACTION = 8;
    public static final byte KIND_GPS_FIX = 9;
    public static final byte KIND_HAPTIC_EVENT = 10;
    public static final byte KIND_SECURE_UI = 11;
    public static final byte KIND_SECURE_UI_ACTION = 12;
    public static final int MAX_SECURE_UI_LEN = 262_144;

    private static final long PEER_TTL_MS = 20_000L;
    private static final long BEACON_INTERVAL_MS = 3_000L;
    private static final long MAX_CLIP_TEXT_BYTES = 1_048_576L;
    private static final long MAX_CLIP_IMAGE_BYTES = 12L * 1024L * 1024L;
    private static final long MAX_URL_BYTES = 65_536L;
    private static final long MAX_NOTIF_ICON_BYTES = 131_072L;
    private static final long MAX_REPLY_BYTES = 65_536L;

    public static final class PeerInfo {
        public final String id;
        public final String name;
        public final String os;
        public final String ip;
        public final int tcpPort;
        public final long lastSeenMs;
        public final String role;
        public final int adbPort;
        public final int relayPort;
        public final int appliancePort;
        public final int headlessPort;
        public final String privilegeTier;
        public final String codename;

        public PeerInfo(String id, String name, String os, String ip, int tcpPort, long lastSeenMs) {
            this(id, name, os, ip, tcpPort, lastSeenMs, "", 0, 0, 0, 0, "", "");
        }

        public PeerInfo(
                String id,
                String name,
                String os,
                String ip,
                int tcpPort,
                long lastSeenMs,
                String role,
                int adbPort
        ) {
            this(id, name, os, ip, tcpPort, lastSeenMs, role, adbPort, 0, 0, 0, "", "");
        }

        public PeerInfo(
                String id,
                String name,
                String os,
                String ip,
                int tcpPort,
                long lastSeenMs,
                String role,
                int adbPort,
                int relayPort
        ) {
            this(id, name, os, ip, tcpPort, lastSeenMs, role, adbPort, relayPort, 0, 0, "", "");
        }

        public PeerInfo(
                String id,
                String name,
                String os,
                String ip,
                int tcpPort,
                long lastSeenMs,
                String role,
                int adbPort,
                int relayPort,
                int appliancePort,
                int headlessPort,
                String privilegeTier,
                String codename
        ) {
            this.id = id;
            this.name = name;
            this.os = os;
            this.ip = ip;
            this.tcpPort = tcpPort;
            this.lastSeenMs = lastSeenMs;
            this.role = (role != null) ? role : "";
            this.adbPort = Math.max(0, adbPort);
            this.relayPort = Math.max(0, Math.min(65535, relayPort));
            this.appliancePort = Math.max(0, Math.min(65535, appliancePort));
            this.headlessPort = Math.max(0, Math.min(65535, headlessPort));
            this.privilegeTier = (privilegeTier != null) ? privilegeTier : "";
            this.codename = (codename != null) ? codename : "";
        }

        public boolean isAgent() {
            return "agent".equalsIgnoreCase(role) && (adbPort > 0 || appliancePort > 0 || headlessPort > 0);
        }

        public boolean isApplianceCapable() {
            return appliancePort > 0 && ip != null && !ip.isEmpty();
        }

        public boolean isRelayCapable() {
            return relayPort > 0 && ip != null && !ip.isEmpty();
        }
    }

    public static final class NotificationPayload {
        public final String fromId;
        public final String fromName;
        public final String fromIp;
        public final String notifKey;
        public final String pkg;
        public final String appName;
        public final String title;
        public final String text;
        public final String subText;
        public final long postTime;
        public final boolean canReply;
        public final String otp;
        public final boolean vibrate;
        public final String category;
        public final String adbHost;
        public final int adbPort;
        public final byte[] iconPng;

        public NotificationPayload(
                String fromId,
                String fromName,
                String fromIp,
                String notifKey,
                String pkg,
                String appName,
                String title,
                String text,
                String subText,
                long postTime,
                boolean canReply,
                String otp,
                boolean vibrate,
                String category,
                String adbHost,
                int adbPort,
                byte[] iconPng
        ) {
            this.fromId = nonNull(fromId);
            this.fromName = nonNull(fromName);
            this.fromIp = nonNull(fromIp);
            this.notifKey = nonNull(notifKey);
            this.pkg = nonNull(pkg);
            this.appName = nonNull(appName);
            this.title = nonNull(title);
            this.text = nonNull(text);
            this.subText = nonNull(subText);
            this.postTime = postTime;
            this.canReply = canReply;
            this.otp = nonNull(otp);
            this.vibrate = vibrate;
            this.category = nonNull(category);
            this.adbHost = nonNull(adbHost);
            this.adbPort = Math.max(0, adbPort);
            this.iconPng = (iconPng != null) ? iconPng : new byte[0];
        }
    }

    public static final class GpsFix {
        public final double lat;
        public final double lon;
        public final double alt;
        public final float acc;
        public final float speed;
        public final float bearing;
        public final boolean enabled;

        public GpsFix(double lat, double lon, double alt, float acc, float speed, float bearing, boolean enabled) {
            this.lat = lat;
            this.lon = lon;
            this.alt = alt;
            this.acc = acc;
            this.speed = speed;
            this.bearing = bearing;
            this.enabled = enabled;
        }
    }

    public static final class SecureUiNode {
        public final int id;
        public final String kind;
        public final String text;
        public final String hint;
        public final String roleDesc;
        public final boolean focused;
        public final boolean clickable;
        public final boolean editable;
        public final boolean checked;
        public final int left;
        public final int top;
        public final int right;
        public final int bottom;

        public SecureUiNode(
                int id,
                String kind,
                String text,
                String hint,
                String roleDesc,
                boolean focused,
                boolean clickable,
                boolean editable,
                boolean checked,
                int left,
                int top,
                int right,
                int bottom
        ) {
            this.id = id;
            this.kind = nonNull(kind);
            this.text = nonNull(text);
            this.hint = nonNull(hint);
            this.roleDesc = nonNull(roleDesc);
            this.focused = focused;
            this.clickable = clickable;
            this.editable = editable;
            this.checked = checked;
            this.left = left;
            this.top = top;
            this.right = right;
            this.bottom = bottom;
        }

        public String displayLabel() {
            if (!text.isEmpty()) return text;
            if (!hint.isEmpty()) return hint;
            if (!roleDesc.isEmpty()) return roleDesc;
            return "#" + id;
        }
    }

    public static final class SecureUiSnapshot {
        public final boolean secure;
        public final boolean locked;
        public final String pkg;
        public final String title;
        public final int width;
        public final int height;
        public final long seq;
        public final List<SecureUiNode> nodes;

        public SecureUiSnapshot(
                boolean secure,
                boolean locked,
                String pkg,
                String title,
                int width,
                int height,
                long seq,
                List<SecureUiNode> nodes
        ) {
            this.secure = secure;
            this.locked = locked;
            this.pkg = nonNull(pkg);
            this.title = nonNull(title);
            this.width = Math.max(1, width);
            this.height = Math.max(1, height);
            this.seq = seq;
            this.nodes = nodes != null ? Collections.unmodifiableList(new ArrayList<>(nodes)) : Collections.emptyList();
        }

        public static SecureUiSnapshot fromJson(String json) {
            if (json == null || json.trim().isEmpty()) return null;
            Map<String, String> top = parseFlatJsonObject(json);
            if (top.isEmpty() && !json.contains("\"nodes\"")) return null;
            boolean secure = jsonBool(top, "secure", false);
            boolean locked = jsonBool(top, "locked", false);
            String pkg = jsonStr(top, "pkg");
            String title = jsonStr(top, "title");
            int w = (int) jsonLong(top, "w", 1440L);
            int h = (int) jsonLong(top, "h", 2960L);
            long seq = jsonLong(top, "seq", 0L);
            List<SecureUiNode> nodes = parseNodesArray(json);
            return new SecureUiSnapshot(secure, locked, pkg, title, w, h, seq, nodes);
        }
    }

    public interface Listener {
        void onPeersChanged(List<PeerInfo> peers);
        void onClipboardReceived(String fromName, String text);
        void onIncomingFile(String fromName, String filename, long size, InputStream stream) throws IOException;

        default void onImageClipboardReceived(String fromName, byte[] pngBytes, int width, int height) {}
        default void onUrlHandoffReceived(String fromName, String url, String title, boolean autoOpen) {}
        default void onNotifPosted(NotificationPayload notif) {}
        default void onNotifRemoved(String fromName, String notifKey) {}
        default void onNotifAction(String fromName, String notifKey, String pkg, String action, String replyText) {}
        default void onGpsFixReceived(String fromName, GpsFix fix) {}
        default void onHapticEventReceived(String fromName, int kind, int durationMs, int intensity) {}
        default void onSecureUiReceived(String fromName, String fromIp, SecureUiSnapshot snapshot) {}
        default void onSecureUiActionReceived(
                String fromName,
                String action,
                int nodeId,
                double nx,
                double ny,
                boolean submit,
                int globalAction,
                String secretText
        ) {}
    }

    private final String selfId;
    private final String selfName;
    private final String selfOs;
    private final int configuredTcpPort;
    private final int configuredUdpPort;
    private final NetworkSocketBinder binder;
    private final Listener listener;

    private final AtomicBoolean running = new AtomicBoolean(false);
    private final Map<String, PeerInfo> peers = new ConcurrentHashMap<>();
    private final Set<String> hintIps = Collections.synchronizedSet(new LinkedHashSet<>());
    private final ExecutorService txPool = Executors.newCachedThreadPool();

    private volatile ServerSocket tcpServer;
    private volatile DatagramSocket udpSocket;
    private volatile int actualTcpPort;
    private volatile int actualUdpPort;
    private volatile String selfRole = "controller";
    private volatile int selfAdbPort = 0;
    private volatile int selfAppliancePort = 0;
    private volatile int selfHeadlessPort = 0;
    private volatile String selfPrivilegeTier = "";
    private volatile String selfCodename = "";
    private volatile String lastClipText = "";
    private volatile String lastClipImageDigest = "";

    private Thread tcpAcceptThread;
    private Thread udpRxThread;
    private Thread udpTxThread;

    public ContinuityPeer(
            String selfId,
            String selfName,
            String selfOs,
            int tcpPort,
            int udpPort,
            NetworkSocketBinder binder,
            Listener listener
    ) {
        this.selfId = (selfId == null || selfId.isEmpty()) ? ("node-" + System.nanoTime()) : selfId;
        this.selfName = (selfName == null || selfName.isEmpty()) ? "Android" : selfName;
        this.selfOs = (selfOs == null || selfOs.isEmpty()) ? "android" : selfOs;
        this.configuredTcpPort = tcpPort;
        this.configuredUdpPort = udpPort;
        this.binder = binder;
        this.listener = listener;
    }

    public void addHintIp(String ip) {
        if (ip != null && !ip.isEmpty() && !ip.startsWith("127.")) {
            hintIps.add(ip.trim());
        }
    }

    public void removeHintIp(String ip) {
        if (ip != null && !ip.isEmpty()) {
            hintIps.remove(ip.trim());
        }
    }

    public void clearHintIps() {
        hintIps.clear();
    }

    public List<String> getHintIps() {
        synchronized (hintIps) {
            return new ArrayList<>(hintIps);
        }
    }

    public void setAgentAdvertising(boolean enabled, int adbPort) {
        String nextRole = enabled ? "agent" : "controller";
        int nextAdbPort = enabled ? Math.max(0, Math.min(65535, adbPort)) : 0;
        boolean changed = !nextRole.equals(this.selfRole) || nextAdbPort != this.selfAdbPort;
        this.selfRole = nextRole;
        this.selfAdbPort = nextAdbPort;
        if (changed && running.get()) {
            announceNow();
        }
    }

    public void setApplianceAdvertising(int appliancePort, int headlessPort, String privilegeTier, String codename) {
        int nextAp = Math.max(0, Math.min(65535, appliancePort));
        int nextHp = Math.max(0, Math.min(65535, headlessPort));
        String nextTier = privilegeTier != null ? privilegeTier.trim() : "";
        String nextCode = codename != null ? codename.trim() : "";
        boolean changed = nextAp != this.selfAppliancePort
                || nextHp != this.selfHeadlessPort
                || !nextTier.equals(this.selfPrivilegeTier)
                || !nextCode.equals(this.selfCodename);
        this.selfAppliancePort = nextAp;
        this.selfHeadlessPort = nextHp;
        this.selfPrivilegeTier = nextTier;
        this.selfCodename = nextCode;
        if (changed && running.get()) {
            announceNow();
        }
    }

    public int getBoundTcpPort() {
        return actualTcpPort;
    }

    public int getBoundUdpPort() {
        return actualUdpPort;
    }

    public String getSelfId() {
        return selfId;
    }

    public String getSelfName() {
        return selfName;
    }

    public String getSelfRole() {
        return selfRole;
    }

    public int getSelfAdbPort() {
        return selfAdbPort;
    }

    public void start() throws IOException {
        if (!running.compareAndSet(false, true)) return;

        ServerSocket srv = new ServerSocket();
        srv.setReuseAddress(true);
        srv.bind(new InetSocketAddress(configuredTcpPort));
        this.tcpServer = srv;
        this.actualTcpPort = srv.getLocalPort();

        DatagramSocket udp = new DatagramSocket(null);
        udp.setReuseAddress(true);
        udp.setBroadcast(true);
        udp.bind(new InetSocketAddress(configuredUdpPort));
        udp.setSoTimeout(1000);
        if (binder != null) {
            binder.bindDatagramSocket(udp);
        }
        this.udpSocket = udp;
        this.actualUdpPort = udp.getLocalPort();

        tcpAcceptThread = new Thread(this::tcpAcceptLoop, "pxdr-tcp-srv");
        tcpAcceptThread.setDaemon(true);
        tcpAcceptThread.start();

        udpRxThread = new Thread(this::udpReceiveLoop, "pxdr-udp-rx");
        udpRxThread.setDaemon(true);
        udpRxThread.start();

        udpTxThread = new Thread(this::udpBeaconLoop, "pxdr-udp-tx");
        udpTxThread.setDaemon(true);
        udpTxThread.start();
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) return;
        if (tcpServer != null) {
            try { tcpServer.close(); } catch (IOException ignored) {}
        }
        if (udpSocket != null) {
            udpSocket.close();
        }
        txPool.shutdownNow();
    }

    public void announceNow() {
        if (!running.get()) return;
        txPool.execute(this::sendBeaconOnce);
    }

    public void rebindUdpToActiveNetwork() {
        if (!running.get() || binder == null) return;
        DatagramSocket sock = this.udpSocket;
        if (sock != null && !sock.isClosed()) {
            try {
                binder.bindDatagramSocket(sock);
            } catch (Throwable ignored) {}
            announceNow();
        }
    }

    public List<PeerInfo> getPeers() {
        pruneExpired(false);
        List<PeerInfo> out = new ArrayList<>(peers.values());
        Collections.sort(out, (a, b) -> a.name.compareToIgnoreCase(b.name));
        return out;
    }

    public List<PeerInfo> getRelayPeers() {
        List<PeerInfo> out = new ArrayList<>();
        for (PeerInfo p : getPeers()) {
            if (p.isRelayCapable()) {
                out.add(p);
            }
        }
        return out;
    }

    public PeerInfo findPeerById(String id) {
        if (id == null || id.isEmpty()) return null;
        return peers.get(id);
    }

    public PeerInfo findPeerByIp(String ip) {
        if (ip == null || ip.isEmpty()) return null;
        for (PeerInfo p : peers.values()) {
            if (ip.equals(p.ip)) return p;
        }
        return null;
    }

    public void addOrUpdateManualPeer(String id, String name, String os, String ip, int tcpPort) {
        addOrUpdateManualPeer(id, name, os, ip, tcpPort, "", 0);
    }

    public void addOrUpdateManualPeer(
            String id,
            String name,
            String os,
            String ip,
            int tcpPort,
            String role,
            int adbPort
    ) {
        if (id == null || id.equals(selfId) || ip == null || ip.isEmpty()) return;
        PeerInfo info = new PeerInfo(
                id,
                (name == null || name.isEmpty()) ? ip : name,
                (os == null || os.isEmpty()) ? "unknown" : os,
                ip,
                tcpPort,
                System.currentTimeMillis(),
                role,
                adbPort
        );
        peers.put(id, info);
        notifyPeersChanged();
    }

    public void broadcastClipboard(String text) {
        if (!running.get() || text == null || text.isEmpty()) return;
        if (text.equals(lastClipText)) return;
        lastClipText = text;

        final byte[] data = text.getBytes(StandardCharsets.UTF_8);
        if (data.length > MAX_CLIP_TEXT_BYTES) return;
        final List<PeerInfo> snapshot = getPeers();
        for (PeerInfo p : snapshot) {
            txPool.execute(() -> {
                try {
                    sendFrame(p.ip, p.tcpPort, KIND_CLIP_TEXT, null, data.length, data, null);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendClipboardToPeer(PeerInfo p, String text) throws IOException {
        if (p == null || text == null || text.isEmpty()) return;
        lastClipText = text;
        byte[] data = text.getBytes(StandardCharsets.UTF_8);
        sendFrame(p.ip, p.tcpPort, KIND_CLIP_TEXT, null, data.length, data, null);
    }

    public void sendFile(String ip, int port, String filename, long fileSize, InputStream in) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || in == null) {
            throw new IllegalArgumentException("Invalid Continuity sendFile args");
        }
        String safeName = sanitizeFilename(filename);
        String extra = ",\"filename\":\"" + escapeJson(safeName) + "\",\"size\":" + Math.max(0L, fileSize);
        sendFrame(ip, port, KIND_FILE_PUSH, extra, fileSize, null, in);
    }

    public void sendImageClipboard(PeerInfo p, byte[] pngBytes, int width, int height) throws IOException {
        if (p == null) return;
        sendImageClipboard(p.ip, p.tcpPort, pngBytes, width, height);
    }

    public void sendImageClipboard(String ip, int port, byte[] pngBytes, int width, int height) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || pngBytes == null || pngBytes.length == 0) {
            throw new IllegalArgumentException("Invalid Continuity sendImageClipboard args");
        }
        if (pngBytes.length > MAX_CLIP_IMAGE_BYTES) {
            throw new IOException("Clipboard image exceeds 12MB limit");
        }
        lastClipImageDigest = computeDigest(pngBytes);
        String extra = ",\"mime\":\"image/png\",\"width\":" + Math.max(0, width)
                + ",\"height\":" + Math.max(0, height);
        sendFrame(ip, port, KIND_CLIP_IMAGE, extra, pngBytes.length, pngBytes, null);
    }

    public void broadcastImageClipboard(byte[] pngBytes, int width, int height) {
        if (!running.get() || pngBytes == null || pngBytes.length == 0 || pngBytes.length > MAX_CLIP_IMAGE_BYTES) {
            return;
        }
        String digest = computeDigest(pngBytes);
        if (digest.equals(lastClipImageDigest)) return;
        lastClipImageDigest = digest;

        final String extra = ",\"mime\":\"image/png\",\"width\":" + Math.max(0, width)
                + ",\"height\":" + Math.max(0, height);
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendFrame(p.ip, p.tcpPort, KIND_CLIP_IMAGE, extra, pngBytes.length, pngBytes, null);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendUrlHandoff(PeerInfo p, String url, String title, boolean autoOpen) throws IOException {
        if (p == null) return;
        sendUrlHandoff(p.ip, p.tcpPort, url, title, autoOpen);
    }

    public void sendUrlHandoff(String ip, int port, String url, String title, boolean autoOpen) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || url == null || url.trim().isEmpty()) {
            throw new IllegalArgumentException("Invalid Continuity sendUrlHandoff args");
        }
        byte[] payload = url.trim().getBytes(StandardCharsets.UTF_8);
        String extra = ",\"title\":\"" + escapeJson(nonNull(title)) + "\",\"autoOpen\":" + autoOpen;
        sendFrame(ip, port, KIND_URL_HANDOFF, extra, payload.length, payload, null);
    }

    public void broadcastUrlHandoff(String url, String title, boolean autoOpen) {
        if (!running.get() || url == null || url.trim().isEmpty()) return;
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendUrlHandoff(p.ip, p.tcpPort, url, title, autoOpen);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendNotifPost(String ip, int port, NotificationPayload notif) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || notif == null) {
            throw new IllegalArgumentException("Invalid Continuity sendNotifPost args");
        }
        StringBuilder extra = new StringBuilder();
        extra.append(",\"notifKey\":\"").append(escapeJson(notif.notifKey)).append('"')
                .append(",\"pkg\":\"").append(escapeJson(notif.pkg)).append('"')
                .append(",\"appName\":\"").append(escapeJson(notif.appName)).append('"')
                .append(",\"title\":\"").append(escapeJson(notif.title)).append('"')
                .append(",\"text\":\"").append(escapeJson(notif.text)).append('"')
                .append(",\"subText\":\"").append(escapeJson(notif.subText)).append('"')
                .append(",\"postTime\":").append(notif.postTime)
                .append(",\"canReply\":").append(notif.canReply)
                .append(",\"otp\":\"").append(escapeJson(notif.otp)).append('"')
                .append(",\"vibrate\":").append(notif.vibrate)
                .append(",\"category\":\"").append(escapeJson(notif.category)).append('"')
                .append(",\"adbHost\":\"").append(escapeJson(notif.adbHost)).append('"')
                .append(",\"adbPort\":").append(notif.adbPort);
        byte[] icon = notif.iconPng != null ? notif.iconPng : new byte[0];
        sendFrame(ip, port, KIND_NOTIF_POST, extra.toString(), icon.length, icon, null);
    }

    public void broadcastNotifPost(NotificationPayload notif) {
        if (!running.get() || notif == null) return;
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendNotifPost(p.ip, p.tcpPort, notif);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendNotifRemove(PeerInfo p, String notifKey) throws IOException {
        if (p == null) return;
        sendNotifRemove(p.ip, p.tcpPort, notifKey);
    }

    public void sendNotifRemove(String ip, int port, String notifKey) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || notifKey == null || notifKey.isEmpty()) return;
        String extra = ",\"notifKey\":\"" + escapeJson(notifKey) + "\"";
        sendFrame(ip, port, KIND_NOTIF_REMOVE, extra, 0L, null, null);
    }

    public void broadcastNotifRemove(String notifKey) {
        if (!running.get() || notifKey == null || notifKey.isEmpty()) return;
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendNotifRemove(p.ip, p.tcpPort, notifKey);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendNotifAction(
            PeerInfo p,
            String notifKey,
            String pkg,
            String action,
            String replyText
    ) throws IOException {
        if (p == null) return;
        sendNotifAction(p.ip, p.tcpPort, notifKey, pkg, action, replyText);
    }

    public void sendNotifAction(
            String ip,
            int port,
            String notifKey,
            String pkg,
            String action,
            String replyText
    ) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || action == null || action.isEmpty()) return;
        byte[] payload = (replyText != null && !replyText.isEmpty())
                ? replyText.getBytes(StandardCharsets.UTF_8)
                : new byte[0];
        String extra = ",\"notifKey\":\"" + escapeJson(nonNull(notifKey)) + "\""
                + ",\"pkg\":\"" + escapeJson(nonNull(pkg)) + "\""
                + ",\"action\":\"" + escapeJson(action) + "\"";
        sendFrame(ip, port, KIND_NOTIF_ACTION, extra, payload.length, payload, null);
    }

    public void sendGpsFix(PeerInfo p, GpsFix fix) throws IOException {
        if (p == null) return;
        sendGpsFix(p.ip, p.tcpPort, fix);
    }

    public void sendGpsFix(String ip, int port, GpsFix fix) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || fix == null) return;
        String extra = String.format(
                Locale.US,
                ",\"lat\":%.7f,\"lon\":%.7f,\"alt\":%.2f,\"acc\":%.2f,\"speed\":%.2f,\"bearing\":%.2f,\"enabled\":%s",
                fix.lat, fix.lon, fix.alt, fix.acc, fix.speed, fix.bearing, fix.enabled ? "true" : "false"
        );
        sendFrame(ip, port, KIND_GPS_FIX, extra, 0L, null, null);
    }

    public void broadcastGpsFix(GpsFix fix) {
        if (!running.get() || fix == null) return;
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendGpsFix(p.ip, p.tcpPort, fix);
                } catch (IOException ignored) {}
            });
        }
    }

    public void sendHapticEvent(PeerInfo p, int kind, int durationMs, int intensity) throws IOException {
        if (p == null) return;
        sendHapticEvent(p.ip, p.tcpPort, kind, durationMs, intensity);
    }

    public void sendHapticEvent(String ip, int port, int kind, int durationMs, int intensity) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0) return;
        String extra = ",\"kind\":" + kind
                + ",\"durationMs\":" + Math.max(0, durationMs)
                + ",\"intensity\":" + Math.max(0, Math.min(255, intensity));
        sendFrame(ip, port, KIND_HAPTIC_EVENT, extra, 0L, null, null);
    }

    public void sendSecureUiAction(
            String ip,
            int port,
            String action,
            int nodeId,
            double nx,
            double ny,
            boolean submit,
            int globalAction,
            String secretText
    ) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0) return;
        byte[] payload = (secretText != null && !secretText.isEmpty())
                ? secretText.getBytes(StandardCharsets.UTF_8)
                : new byte[0];
        if (payload.length > MAX_CLIP_TEXT_BYTES) {
            throw new IOException("Secret text exceeds limit");
        }
        String extra = ",\"tcpPort\":" + actualTcpPort
                + ",\"action\":\"" + escapeJson(action != null ? action : "click") + '"'
                + ",\"nodeId\":" + nodeId
                + ",\"nx\":" + String.format(Locale.US, "%.5f", nx)
                + ",\"ny\":" + String.format(Locale.US, "%.5f", ny)
                + ",\"submit\":" + submit
                + ",\"globalAction\":" + globalAction;
        sendFrame(ip, port, KIND_SECURE_UI_ACTION, extra, payload.length, payload, null);
    }

    public void sendSecureUi(String ip, int port, String snapshotJson) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || snapshotJson == null || snapshotJson.isEmpty()) return;
        byte[] data = snapshotJson.getBytes(StandardCharsets.UTF_8);
        if (data.length > MAX_SECURE_UI_LEN) return;
        sendFrame(ip, port, KIND_SECURE_UI, null, data.length, data, null);
    }

    public void broadcastSecureUi(String snapshotJson) {
        if (!running.get() || snapshotJson == null || snapshotJson.isEmpty()) return;
        byte[] data = snapshotJson.getBytes(StandardCharsets.UTF_8);
        if (data.length > MAX_SECURE_UI_LEN) return;
        for (PeerInfo p : getPeers()) {
            txPool.execute(() -> {
                try {
                    sendFrame(p.ip, p.tcpPort, KIND_SECURE_UI, null, data.length, data, null);
                } catch (IOException ignored) {}
            });
        }
    }

    public void markClipboardImageSeen(byte[] pngBytes) {
        if (pngBytes != null && pngBytes.length > 0) {
            lastClipImageDigest = computeDigest(pngBytes);
        }
    }

    private void sendFrame(
            String ip,
            int port,
            byte kind,
            String extraMetaFields,
            long dataLen,
            byte[] inlineBytes,
            InputStream stream
    ) throws IOException {
        StringBuilder meta = new StringBuilder();
        meta.append("{\"id\":\"").append(escapeJson(selfId)).append('"')
                .append(",\"name\":\"").append(escapeJson(selfName)).append('"')
                .append(",\"os\":\"").append(escapeJson(selfOs)).append('"');
        if (extraMetaFields != null && !extraMetaFields.isEmpty()) {
            meta.append(extraMetaFields);
        }
        meta.append('}');
        byte[] metaBytes = meta.toString().getBytes(StandardCharsets.UTF_8);

        Socket sock;
        if (binder != null) {
            try {
                sock = binder.createBoundSocketForTarget(ip);
            } catch (Throwable ignored) {
                sock = new Socket();
            }
        } else {
            sock = new Socket();
        }
        sock.setTcpNoDelay(true);
        try {
            sock.setKeepAlive(true);
        } catch (Throwable ignored) {}
        try {
            sock.connect(new InetSocketAddress(ip, port), 4000);
        } catch (IOException boundErr) {
            IOException lastErr = boundErr;
            try { sock.close(); } catch (IOException ignored) {}
            sock = null;
            if (binder != null) {
                Socket fb = new Socket();
                fb.setTcpNoDelay(true);
                try {
                    fb.setKeepAlive(true);
                } catch (Throwable ignored) {}
                try {
                    fb.connect(new InetSocketAddress(ip, port), 4000);
                    sock = fb;
                } catch (IOException fallbackErr) {
                    lastErr = fallbackErr;
                    try { fb.close(); } catch (IOException ignored) {}
                }
            }
            if (sock == null && !ip.startsWith("127.")) {
                for (PeerInfo rp : getRelayPeers()) {
                    if (ip.equals(rp.ip)) continue;
                    try {
                        sock = LanRelayClient.openTcpTunnel(rp.ip, rp.relayPort, ip, port, 3500, binder);
                        break;
                    } catch (IOException relayErr) {
                        lastErr = relayErr;
                    }
                }
            }
            if (sock == null) {
                throw lastErr;
            }
        }

        try (Socket connected = sock) {
            connected.setSoTimeout(30_000);
            OutputStream out = connected.getOutputStream();
            InputStream in = connected.getInputStream();

            byte[] hdr = new byte[9];
            putIntBE(hdr, 0, MAGIC_PXDR);
            hdr[4] = kind;
            putIntBE(hdr, 5, metaBytes.length);
            out.write(hdr);
            out.write(metaBytes);

            byte[] lenBuf = new byte[8];
            putLongBE(lenBuf, 0, dataLen);
            out.write(lenBuf);

            if (inlineBytes != null && inlineBytes.length > 0) {
                out.write(inlineBytes);
            } else if (stream != null && dataLen > 0) {
                byte[] copyBuf = new byte[32 * 1024];
                long remaining = dataLen;
                while (remaining > 0) {
                    int take = (int) Math.min(copyBuf.length, remaining);
                    int n = stream.read(copyBuf, 0, take);
                    if (n < 0) {
                        throw new EOFException("Unexpected EOF sending Continuity payload (" + remaining + "B left)");
                    }
                    out.write(copyBuf, 0, n);
                    remaining -= n;
                }
            }
            out.flush();

            byte[] ack = new byte[4];
            readExact(in, ack, 0, 4);
            int reply = getIntBE(ack, 0);
            if (reply != MAGIC_OKAY) {
                throw new IOException("Continuity peer rejected transfer: 0x" + Integer.toHexString(reply));
            }
        }
    }

    private void tcpAcceptLoop() {
        while (running.get()) {
            try {
                Socket client = tcpServer.accept();
                Thread t = new Thread(() -> handleIncomingConnection(client), "pxdr-conn");
                t.setDaemon(true);
                t.start();
            } catch (IOException e) {
                if (!running.get()) break;
            }
        }
    }

    private void handleIncomingConnection(Socket client) {
        try (Socket s = client) {
            s.setSoTimeout(30_000);
            BufferedInputStream in = new BufferedInputStream(s.getInputStream());
            OutputStream out = s.getOutputStream();

            byte[] hdr = new byte[9];
            readExact(in, hdr, 0, 9);
            int magic = getIntBE(hdr, 0);
            if (magic != MAGIC_PXDR) return;

            byte kind = hdr[4];
            int metaLen = getIntBE(hdr, 5);
            if (metaLen < 0 || metaLen > 65536) return;

            byte[] metaBytes = new byte[metaLen];
            if (metaLen > 0) readExact(in, metaBytes, 0, metaLen);
            String metaJson = new String(metaBytes, StandardCharsets.UTF_8);
            Map<String, String> meta = parseFlatJsonObject(metaJson);

            byte[] sizeBytes = new byte[8];
            readExact(in, sizeBytes, 0, 8);
            long dataLen = getLongBE(sizeBytes, 0);
            if (dataLen < 0) return;

            String senderIp = s.getInetAddress() != null ? s.getInetAddress().getHostAddress() : "";
            String fromId = jsonStr(meta, "id");
            String fromName = jsonStr(meta, "name");
            if (fromName.isEmpty()) {
                fromName = senderIp;
            }

            if (kind == KIND_CLIP_TEXT) {
                if (dataLen > MAX_CLIP_TEXT_BYTES) return;
                byte[] clipBytes = readBoundedBytes(in, (int) dataLen);
                String text = new String(clipBytes, StandardCharsets.UTF_8);
                if (!text.isEmpty() && !text.equals(lastClipText)) {
                    lastClipText = text;
                    if (listener != null) {
                        listener.onClipboardReceived(fromName, text);
                    }
                }
            } else if (kind == KIND_FILE_PUSH) {
                String filename = sanitizeFilename(jsonStr(meta, "filename"));
                BoundedInputStream bounded = new BoundedInputStream(in, dataLen);
                if (listener != null) {
                    listener.onIncomingFile(fromName, filename, dataLen, bounded);
                }
                bounded.drainRemaining();
            } else if (kind == KIND_PING) {
                if (dataLen > 0 && dataLen <= 65536L) {
                    new BoundedInputStream(in, dataLen).drainRemaining();
                } else if (dataLen > 65536L) {
                    return;
                }
            } else if (kind == KIND_CLIP_IMAGE) {
                if (dataLen == 0 || dataLen > MAX_CLIP_IMAGE_BYTES) return;
                byte[] imgBytes = readBoundedBytes(in, (int) dataLen);
                int width = (int) jsonLong(meta, "width", 0L);
                int height = (int) jsonLong(meta, "height", 0L);
                String digest = computeDigest(imgBytes);
                if (!digest.equals(lastClipImageDigest)) {
                    lastClipImageDigest = digest;
                    if (listener != null) {
                        listener.onImageClipboardReceived(fromName, imgBytes, width, height);
                    }
                }
            } else if (kind == KIND_URL_HANDOFF) {
                if (dataLen > MAX_URL_BYTES) return;
                byte[] urlBytes = readBoundedBytes(in, (int) dataLen);
                String url = new String(urlBytes, StandardCharsets.UTF_8).trim();
                String title = jsonStr(meta, "title");
                boolean autoOpen = jsonBool(meta, "autoOpen", jsonBool(meta, "auto_open", false));
                if (!url.isEmpty() && listener != null) {
                    listener.onUrlHandoffReceived(fromName, url, title, autoOpen);
                }
            } else if (kind == KIND_NOTIF_POST) {
                byte[] iconPng = new byte[0];
                if (dataLen > 0 && dataLen <= MAX_NOTIF_ICON_BYTES) {
                    iconPng = readBoundedBytes(in, (int) dataLen);
                } else if (dataLen > MAX_NOTIF_ICON_BYTES) {
                    new BoundedInputStream(in, dataLen).drainRemaining();
                }
                String adbHost = jsonStr(meta, "adbHost");
                if (adbHost.isEmpty()) adbHost = senderIp;
                NotificationPayload notif = new NotificationPayload(
                        fromId,
                        fromName,
                        senderIp,
                        jsonStr(meta, "notifKey"),
                        jsonStr(meta, "pkg"),
                        jsonStr(meta, "appName"),
                        jsonStr(meta, "title"),
                        jsonStr(meta, "text"),
                        jsonStr(meta, "subText"),
                        jsonLong(meta, "postTime", 0L),
                        jsonBool(meta, "canReply", false),
                        jsonStr(meta, "otp"),
                        jsonBool(meta, "vibrate", true),
                        jsonStr(meta, "category"),
                        adbHost,
                        (int) jsonLong(meta, "adbPort", 0L),
                        iconPng
                );
                if (listener != null) {
                    listener.onNotifPosted(notif);
                }
            } else if (kind == KIND_NOTIF_REMOVE) {
                if (dataLen > 4096L) return;
                if (dataLen > 0) new BoundedInputStream(in, dataLen).drainRemaining();
                String notifKey = jsonStr(meta, "notifKey");
                if (!notifKey.isEmpty() && listener != null) {
                    listener.onNotifRemoved(fromName, notifKey);
                }
            } else if (kind == KIND_NOTIF_ACTION) {
                if (dataLen > MAX_REPLY_BYTES) return;
                String replyText = "";
                if (dataLen > 0) {
                    replyText = new String(readBoundedBytes(in, (int) dataLen), StandardCharsets.UTF_8);
                }
                String notifKey = jsonStr(meta, "notifKey");
                String pkg = jsonStr(meta, "pkg");
                String action = jsonStr(meta, "action");
                if (listener != null) {
                    listener.onNotifAction(fromName, notifKey, pkg, action, replyText);
                }
            } else if (kind == KIND_GPS_FIX) {
                if (dataLen > 4096L) return;
                if (dataLen > 0) new BoundedInputStream(in, dataLen).drainRemaining();
                GpsFix fix = new GpsFix(
                        jsonDouble(meta, "lat", 0.0),
                        jsonDouble(meta, "lon", 0.0),
                        jsonDouble(meta, "alt", 0.0),
                        (float) jsonDouble(meta, "acc", 5.0),
                        (float) jsonDouble(meta, "speed", 0.0),
                        (float) jsonDouble(meta, "bearing", 0.0),
                        jsonBool(meta, "enabled", true)
                );
                if (listener != null) {
                    listener.onGpsFixReceived(fromName, fix);
                }
            } else if (kind == KIND_HAPTIC_EVENT) {
                if (dataLen > 4096L) return;
                if (dataLen > 0) new BoundedInputStream(in, dataLen).drainRemaining();
                int hKind = (int) jsonLong(meta, "kind", 2L);
                int dur = (int) jsonLong(meta, "durationMs", 20L);
                int inten = (int) jsonLong(meta, "intensity", 180L);
                if (listener != null) {
                    listener.onHapticEventReceived(fromName, hKind, dur, inten);
                }
            } else if (kind == KIND_SECURE_UI) {
                if (dataLen <= 0L || dataLen > MAX_SECURE_UI_LEN) {
                    if (dataLen > 0L) new BoundedInputStream(in, dataLen).drainRemaining();
                } else {
                    byte[] raw = readBoundedBytes(in, (int) dataLen);
                    String bodyJson = new String(raw, StandardCharsets.UTF_8);
                    SecureUiSnapshot snap = SecureUiSnapshot.fromJson(bodyJson);
                    if (snap != null && listener != null) {
                        listener.onSecureUiReceived(fromName, senderIp, snap);
                    }
                }
            } else if (kind == KIND_SECURE_UI_ACTION) {
                if (dataLen > MAX_CLIP_TEXT_BYTES) {
                    new BoundedInputStream(in, dataLen).drainRemaining();
                } else {
                    String secretText = "";
                    if (dataLen > 0) {
                        secretText = new String(readBoundedBytes(in, (int) dataLen), StandardCharsets.UTF_8);
                    }
                    String action = jsonStr(meta, "action");
                    if (action.isEmpty()) action = "click";
                    int nodeId = (int) jsonLong(meta, "nodeId", -1L);
                    double nx = jsonDouble(meta, "nx", -1.0);
                    double ny = jsonDouble(meta, "ny", -1.0);
                    boolean submit = jsonBool(meta, "submit", false);
                    int globalAction = (int) jsonLong(meta, "globalAction", 0L);
                    if (listener != null) {
                        listener.onSecureUiActionReceived(
                                fromName,
                                action,
                                nodeId,
                                nx,
                                ny,
                                submit,
                                globalAction,
                                secretText
                        );
                    }
                }
            } else {
                if (dataLen > 1_048_576L) return;
                if (dataLen > 0) new BoundedInputStream(in, dataLen).drainRemaining();
            }

            byte[] ack = new byte[4];
            putIntBE(ack, 0, MAGIC_OKAY);
            out.write(ack);
            out.flush();
        } catch (Throwable ignored) {}
    }

    private static byte[] readBoundedBytes(InputStream in, int len) throws IOException {
        byte[] buf = new byte[len];
        if (len > 0) {
            readExact(in, buf, 0, len);
        }
        return buf;
    }

    private static String computeDigest(byte[] bytes) {
        CRC32 crc = new CRC32();
        crc.update(bytes, 0, bytes.length);
        return bytes.length + ":" + Long.toHexString(crc.getValue());
    }

    private void udpBeaconLoop() {
        while (running.get()) {
            sendBeaconOnce();
            pruneExpired(true);
            try {
                Thread.sleep(BEACON_INTERVAL_MS);
            } catch (InterruptedException ignored) {
                break;
            }
        }
    }

    private void sendBeaconOnce() {
        DatagramSocket sock = udpSocket;
        if (sock == null || sock.isClosed()) return;
        String payload = "{\"v\":2,\"id\":\"" + escapeJson(selfId)
                + "\",\"name\":\"" + escapeJson(selfName)
                + "\",\"os\":\"" + escapeJson(selfOs)
                + "\",\"tcpPort\":" + actualTcpPort
                + ",\"role\":\"" + escapeJson(selfRole)
                + "\",\"adbPort\":" + selfAdbPort
                + ",\"appliancePort\":" + selfAppliancePort
                + ",\"headlessPort\":" + selfHeadlessPort
                + ",\"privilegeTier\":\"" + escapeJson(selfPrivilegeTier)
                + "\",\"codename\":\"" + escapeJson(selfCodename)
                + "\"}";
        byte[] bytes = payload.getBytes(StandardCharsets.UTF_8);
        int targetUdpPort = configuredUdpPort > 0 ? configuredUdpPort : DEFAULT_PORT;

        Set<InetAddress> targets = new LinkedHashSet<>();
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String nifName = nif.getName();
                if (nifName != null && (nifName.startsWith("tun") || nifName.startsWith("ppp") || nifName.startsWith("rmnet"))) {
                    continue;
                }
                for (InterfaceAddress ia : nif.getInterfaceAddresses()) {
                    if (ia.getAddress() instanceof Inet4Address && ia.getBroadcast() != null) {
                        targets.add(ia.getBroadcast());
                    }
                }
            }
        } catch (Throwable ignored) {}

        try {
            targets.add(InetAddress.getByName("255.255.255.255"));
        } catch (Throwable ignored) {}

        synchronized (hintIps) {
            for (String h : hintIps) {
                try {
                    targets.add(InetAddress.getByName(h));
                } catch (Throwable ignored) {}
            }
        }

        for (InetAddress addr : targets) {
            try {
                DatagramPacket pkt = new DatagramPacket(bytes, bytes.length, addr, targetUdpPort);
                sock.send(pkt);
            } catch (Throwable ignored) {}
        }
    }

    private void udpReceiveLoop() {
        byte[] buf = new byte[4096];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);
        while (running.get()) {
            DatagramSocket sock = udpSocket;
            if (sock == null || sock.isClosed()) break;
            try {
                pkt.setLength(buf.length);
                sock.receive(pkt);
                String json = new String(buf, 0, pkt.getLength(), StandardCharsets.UTF_8).trim();
                if (!json.startsWith("{")) continue;

                Map<String, String> obj = parseFlatJsonObject(json);
                String id = jsonStr(obj, "id");
                if (id.isEmpty() || id.equals(selfId)) continue;
                String name = jsonStr(obj, "name");
                String os = jsonStr(obj, "os");
                int port = (int) jsonLong(obj, "tcpPort", DEFAULT_PORT);
                if (port <= 0 || port > 65535) continue;
                String role = jsonStr(obj, "role");
                int adbPort = (int) jsonLong(obj, "adbPort", 0L);
                int relayPort = (int) jsonLong(obj, "relayPort", 0L);
                int appliancePort = (int) jsonLong(obj, "appliancePort", 0L);
                int headlessPort = (int) jsonLong(obj, "headlessPort", 0L);
                String privilegeTier = jsonStr(obj, "privilegeTier");
                String codename = jsonStr(obj, "codename");

                String senderIp = pkt.getAddress() != null ? pkt.getAddress().getHostAddress() : "";
                if (senderIp == null || senderIp.isEmpty() || senderIp.startsWith("127.")) continue;

                PeerInfo prev = peers.get(id);
                PeerInfo next = new PeerInfo(
                        id,
                        name.isEmpty() ? senderIp : name,
                        os.isEmpty() ? "unknown" : os,
                        senderIp,
                        port,
                        System.currentTimeMillis(),
                        role,
                        adbPort,
                        relayPort,
                        appliancePort,
                        headlessPort,
                        privilegeTier,
                        codename
                );
                peers.put(id, next);
                boolean structuralChange = (prev == null)
                        || !prev.ip.equals(next.ip)
                        || prev.tcpPort != next.tcpPort
                        || !prev.name.equals(next.name)
                        || !prev.role.equals(next.role)
                        || prev.adbPort != next.adbPort
                        || prev.relayPort != next.relayPort
                        || prev.appliancePort != next.appliancePort
                        || prev.headlessPort != next.headlessPort
                        || !prev.privilegeTier.equals(next.privilegeTier)
                        || !prev.codename.equals(next.codename);
                if (structuralChange) {
                    notifyPeersChanged();
                }
            } catch (SocketTimeoutException timeout) {
                pruneExpired(true);
            } catch (IOException e) {
                if (!running.get()) break;
            }
        }
    }

    private void pruneExpired(boolean notify) {
        long now = System.currentTimeMillis();
        boolean changed = false;
        Iterator<Map.Entry<String, PeerInfo>> it = peers.entrySet().iterator();
        while (it.hasNext()) {
            Map.Entry<String, PeerInfo> e = it.next();
            if (now - e.getValue().lastSeenMs > PEER_TTL_MS) {
                it.remove();
                changed = true;
            }
        }
        if (changed && notify) {
            notifyPeersChanged();
        }
    }

    private void notifyPeersChanged() {
        if (listener != null) {
            List<PeerInfo> out = new ArrayList<>(peers.values());
            Collections.sort(out, (a, b) -> a.name.compareToIgnoreCase(b.name));
            listener.onPeersChanged(out);
        }
    }

    private static final class BoundedInputStream extends InputStream {
        private final InputStream in;
        private long remaining;

        BoundedInputStream(InputStream in, long remaining) {
            this.in = in;
            this.remaining = remaining;
        }

        @Override
        public int read() throws IOException {
            if (remaining <= 0) return -1;
            int b = in.read();
            if (b >= 0) remaining--;
            return b;
        }

        @Override
        public int read(byte[] b, int off, int len) throws IOException {
            if (remaining <= 0) return -1;
            int take = (int) Math.min(len, remaining);
            int n = in.read(b, off, take);
            if (n > 0) remaining -= n;
            return n;
        }

        void drainRemaining() throws IOException {
            byte[] skipBuf = new byte[8192];
            while (remaining > 0) {
                int n = read(skipBuf, 0, skipBuf.length);
                if (n < 0) break;
            }
        }
    }

    public static String sanitizeFilename(String raw) {
        if (raw == null) return "shared_file.bin";
        String base = raw.replace('\\', '/');
        int slash = base.lastIndexOf('/');
        if (slash >= 0) base = base.substring(slash + 1);
        base = base.replaceAll("[^a-zA-Z0-9._ -]", "_").trim();
        return base.isEmpty() ? ("shared_" + System.currentTimeMillis() + ".bin") : base;
    }

    private static String nonNull(String s) {
        return s != null ? s : "";
    }

    private static String escapeJson(String s) {
        if (s == null) return "";
        StringBuilder sb = new StringBuilder(s.length() + 8);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"': sb.append("\\\""); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                case '\b': sb.append("\\b"); break;
                case '\f': sb.append("\\f"); break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format(Locale.US, "\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        return sb.toString();
    }

    /**
     * Parses a flat JSON object safely into key -> decoded string/literal values without
     * falling victim to substring collisions inside string contents.
     */
    public static Map<String, String> parseFlatJsonObject(String json) {
        Map<String, String> out = new HashMap<>();
        if (json == null) return out;
        int len = json.length();
        int i = skipWs(json, 0, len);
        if (i >= len || json.charAt(i) != '{') return out;
        i++;

        while (i < len) {
            i = skipWs(json, i, len);
            if (i >= len || json.charAt(i) == '}') break;
            if (json.charAt(i) == ',') {
                i++;
                continue;
            }
            if (json.charAt(i) != '"') break;

            int[] keyEnd = new int[1];
            String key = readJsonString(json, i, keyEnd);
            i = skipWs(json, keyEnd[0], len);
            if (i >= len || json.charAt(i) != ':') break;
            i = skipWs(json, i + 1, len);
            if (i >= len) break;

            char c = json.charAt(i);
            if (c == '"') {
                int[] valEnd = new int[1];
                String val = readJsonString(json, i, valEnd);
                out.put(key, val);
                i = valEnd[0];
            } else if (c == '{' || c == '[') {
                i = skipJsonComposite(json, i, len);
            } else {
                int start = i;
                while (i < len) {
                    char ch = json.charAt(i);
                    if (ch == ',' || ch == '}' || Character.isWhitespace(ch)) break;
                    i++;
                }
                String raw = json.substring(start, i);
                if (!"null".equals(raw)) {
                    out.put(key, raw);
                }
            }
        }
        return out;
    }

    private static List<SecureUiNode> parseNodesArray(String json) {
        List<SecureUiNode> list = new ArrayList<>();
        if (json == null) return list;
        int n = json.length();
        int idx = findJsonArrayField(json, "nodes");
        if (idx < 0 || idx >= n || json.charAt(idx) != '[') return list;
        idx++;
        while (idx < n) {
            idx = skipWs(json, idx, n);
            if (idx >= n || json.charAt(idx) == ']') break;
            if (json.charAt(idx) == ',') {
                idx++;
                continue;
            }
            if (json.charAt(idx) == '{') {
                int objEnd = skipJsonComposite(json, idx, n);
                String objStr = json.substring(idx, objEnd);
                Map<String, String> m = parseFlatJsonObject(objStr);
                int[] bounds = parseBoundsField(objStr);
                list.add(new SecureUiNode(
                        (int) jsonLong(m, "id", list.size()),
                        jsonStr(m, "k"),
                        jsonStr(m, "t"),
                        jsonStr(m, "h"),
                        jsonStr(m, "r"),
                        jsonBool(m, "f", false),
                        jsonBool(m, "c", false),
                        jsonBool(m, "e", false),
                        jsonBool(m, "ck", false),
                        bounds[0],
                        bounds[1],
                        bounds[2],
                        bounds[3]
                ));
                idx = objEnd;
            } else {
                break;
            }
        }
        return list;
    }

    private static int findJsonArrayField(String json, String fieldName) {
        int n = json.length();
        int i = skipWs(json, 0, n);
        if (i >= n || json.charAt(i) != '{') return -1;
        i++;
        while (i < n) {
            i = skipWs(json, i, n);
            if (i >= n || json.charAt(i) == '}') break;
            if (json.charAt(i) == ',') {
                i++;
                continue;
            }
            if (json.charAt(i) != '"') break;
            int[] keyEnd = new int[1];
            String key = readJsonString(json, i, keyEnd);
            i = skipWs(json, keyEnd[0], n);
            if (i >= n || json.charAt(i) != ':') break;
            i = skipWs(json, i + 1, n);
            if (i >= n) break;
            char c = json.charAt(i);
            if (fieldName.equals(key) && c == '[') {
                return i;
            }
            if (c == '"') {
                int[] valEnd = new int[1];
                readJsonString(json, i, valEnd);
                i = valEnd[0];
            } else if (c == '{' || c == '[') {
                i = skipJsonComposite(json, i, n);
            } else {
                while (i < n) {
                    char ch = json.charAt(i);
                    if (ch == ',' || ch == '}' || Character.isWhitespace(ch)) break;
                    i++;
                }
            }
        }
        return -1;
    }

    private static int[] parseBoundsField(String objStr) {
        int[] out = new int[]{0, 0, 0, 0};
        int idx = findJsonArrayField(objStr, "b");
        if (idx < 0 || idx >= objStr.length() || objStr.charAt(idx) != '[') return out;
        int close = objStr.indexOf(']', idx);
        if (close <= idx + 1) return out;
        String inner = objStr.substring(idx + 1, close);
        String[] parts = inner.split(",");
        for (int k = 0; k < Math.min(4, parts.length); k++) {
            try {
                out[k] = (int) Math.round(Double.parseDouble(parts[k].trim()));
            } catch (NumberFormatException ignored) {}
        }
        return out;
    }

    private static int skipWs(String s, int i, int len) {
        while (i < len && Character.isWhitespace(s.charAt(i))) i++;
        return i;
    }

    private static String readJsonString(String s, int quoteIdx, int[] endOut) {
        StringBuilder sb = new StringBuilder();
        int len = s.length();
        int i = quoteIdx + 1;
        while (i < len) {
            char c = s.charAt(i++);
            if (c == '"') {
                endOut[0] = i;
                return sb.toString();
            }
            if (c == '\\' && i < len) {
                char esc = s.charAt(i++);
                switch (esc) {
                    case '"': sb.append('"'); break;
                    case '\\': sb.append('\\'); break;
                    case '/': sb.append('/'); break;
                    case 'n': sb.append('\n'); break;
                    case 'r': sb.append('\r'); break;
                    case 't': sb.append('\t'); break;
                    case 'b': sb.append('\b'); break;
                    case 'f': sb.append('\f'); break;
                    case 'u':
                        if (i + 4 <= len) {
                            try {
                                sb.append((char) Integer.parseInt(s.substring(i, i + 4), 16));
                                i += 4;
                            } catch (NumberFormatException ignored) {}
                        }
                        break;
                    default: sb.append(esc); break;
                }
            } else {
                sb.append(c);
            }
        }
        endOut[0] = i;
        return sb.toString();
    }

    private static int skipJsonComposite(String s, int idx, int len) {
        int depth = 0;
        boolean inStr = false;
        while (idx < len) {
            char c = s.charAt(idx++);
            if (inStr) {
                if (c == '\\' && idx < len) {
                    idx++;
                } else if (c == '"') {
                    inStr = false;
                }
            } else {
                if (c == '"') {
                    inStr = true;
                } else if (c == '{' || c == '[') {
                    depth++;
                } else if (c == '}' || c == ']') {
                    depth--;
                    if (depth <= 0) break;
                }
            }
        }
        return idx;
    }

    private static String jsonStr(Map<String, String> m, String key) {
        String v = m.get(key);
        return v != null ? v : "";
    }

    private static long jsonLong(Map<String, String> m, String key, long fallback) {
        String v = m.get(key);
        if (v == null || v.isEmpty()) return fallback;
        try {
            return Long.parseLong(v);
        } catch (NumberFormatException e) {
            try {
                return Math.round(Double.parseDouble(v));
            } catch (NumberFormatException e2) {
                return fallback;
            }
        }
    }

    private static double jsonDouble(Map<String, String> m, String key, double fallback) {
        String v = m.get(key);
        if (v == null || v.isEmpty()) return fallback;
        try {
            return Double.parseDouble(v);
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    private static boolean jsonBool(Map<String, String> m, String key, boolean fallback) {
        String v = m.get(key);
        if (v == null || v.isEmpty()) return fallback;
        if ("true".equalsIgnoreCase(v) || "1".equals(v)) return true;
        if ("false".equalsIgnoreCase(v) || "0".equals(v)) return false;
        return fallback;
    }

    private static void readExact(InputStream in, byte[] dst, int off, int len) throws IOException {
        int got = 0;
        while (got < len) {
            int n = in.read(dst, off + got, len - got);
            if (n < 0) throw new EOFException("Continuity EOF after " + got + "/" + len + " bytes");
            got += n;
        }
    }

    private static void putIntBE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 24) & 0xFF);
        b[off + 1] = (byte) ((v >>> 16) & 0xFF);
        b[off + 2] = (byte) ((v >>> 8) & 0xFF);
        b[off + 3] = (byte) (v & 0xFF);
    }

    private static int getIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }

    private static void putLongBE(byte[] b, int off, long v) {
        b[off] = (byte) ((v >>> 56) & 0xFF);
        b[off + 1] = (byte) ((v >>> 48) & 0xFF);
        b[off + 2] = (byte) ((v >>> 40) & 0xFF);
        b[off + 3] = (byte) ((v >>> 32) & 0xFF);
        b[off + 4] = (byte) ((v >>> 24) & 0xFF);
        b[off + 5] = (byte) ((v >>> 16) & 0xFF);
        b[off + 6] = (byte) ((v >>> 8) & 0xFF);
        b[off + 7] = (byte) (v & 0xFF);
    }

    private static long getLongBE(byte[] b, int off) {
        return ((b[off] & 0xFFL) << 56)
                | ((b[off + 1] & 0xFFL) << 48)
                | ((b[off + 2] & 0xFFL) << 40)
                | ((b[off + 3] & 0xFFL) << 32)
                | ((b[off + 4] & 0xFFL) << 24)
                | ((b[off + 5] & 0xFFL) << 16)
                | ((b[off + 6] & 0xFFL) << 8)
                | (b[off + 7] & 0xFFL);
    }
}
