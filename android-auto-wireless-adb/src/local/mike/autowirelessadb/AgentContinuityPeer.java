package local.mike.autowirelessadb;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
import android.util.Log;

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
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Enumeration;
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure-Java PXDR v2 Continuity engine on TCP+UDP :5567:
 * - UDP subnet broadcast + unicast hints + peer table (lastSeen <= 20s)
 * - VPN-bypassing Wi-Fi socket binding when available
 * - Two-way Clipboard (text & PNG image URI), MediaStore OmniDrop file saves,
 *   URL handoff, mirrored notifications, remote notification actions, and GPS fixes.
 */
public final class AgentContinuityPeer {
    private static final String TAG = "OmniAgentPXDR";
    private static final String PREFS_NAME = "omni_agent_prefs";
    private static final String PREF_SELF_ID = "self_id";
    private static final String PREF_HINT_IPS = "hint_ips";

    private static final long PEER_TTL_MS = 20_000L;
    private static final long BEACON_INTERVAL_MS = 3_000L;
    private static final int TCP_CONNECT_TIMEOUT_MS = 3_000;
    private static final int TCP_IO_TIMEOUT_MS = 30_000;

    public static final class PeerInfo {
        public final String id;
        public final String name;
        public final String os;
        public final String ip;
        public final int tcpPort;
        public final String role;
        public final int adbPort;
        public final int relayPort;
        public final long lastSeenMs;

        public PeerInfo(
                String id,
                String name,
                String os,
                String ip,
                int tcpPort,
                String role,
                int adbPort,
                long lastSeenMs
        ) {
            this(id, name, os, ip, tcpPort, role, adbPort, lastSeenMs, 0);
        }

        public PeerInfo(
                String id,
                String name,
                String os,
                String ip,
                int tcpPort,
                String role,
                int adbPort,
                long lastSeenMs,
                int relayPort
        ) {
            this.id = id;
            this.name = name;
            this.os = os;
            this.ip = ip;
            this.tcpPort = tcpPort;
            this.role = role != null ? role : "";
            this.adbPort = adbPort;
            this.lastSeenMs = lastSeenMs;
            this.relayPort = Math.max(0, Math.min(65535, relayPort));
        }

        public boolean isRelayCapable() {
            return relayPort > 0 && ip != null && !ip.isEmpty();
        }
    }

    public static final class NotifMeta {
        public String notifKey = "";
        public String pkg = "";
        public String appName = "";
        public String title = "";
        public String text = "";
        public String subText = "";
        public long postTime = 0L;
        public boolean canReply = false;
        public String otp = "";
        public boolean vibrate = true;
        public String category = "";
        public String adbHost = "";
        public int adbPort = 5555;
    }

    public interface Listener {
        default void onPeersChanged(List<PeerInfo> peers) {}
        default void onClipboardTextReceived(String fromName, String text) {}
        default void onClipboardImageReceived(String fromName, Uri imageUri, int width, int height, long size) {}
        default void onFileReceived(String fromName, String filename, String mime, Uri savedUri, long size) {}
        default void onUrlHandoff(String fromName, String url, String title, boolean autoOpen) {}
        default void onNotifPost(String fromName, NotifMeta meta, byte[] iconPng) {}
        default void onNotifRemove(String fromName, String notifKey) {}
        default void onNotifAction(String fromName, String notifKey, String pkg, String action, String replyText) {}
        default void onGpsFix(String fromName, double lat, double lon, double alt, float acc, float speed, float bearing, boolean enabled) {}
        default void onHapticEvent(String fromName, int kind, int durationMs, int intensity) {}
        default void onSecureUiAction(String fromName, String action, int nodeId, double nx, double ny, boolean submit, int globalAction, String secretText) {}
    }

    private final Context appContext;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final String selfId;
    private final String selfName;
    private final String selfOs = "android";
    private final int configuredPort;
    private final Listener listener;

    private final AtomicBoolean running = new AtomicBoolean(false);
    private final Map<String, PeerInfo> peers = new ConcurrentHashMap<>();
    private final Set<String> hintIps = Collections.synchronizedSet(new LinkedHashSet<>());
    private final ExecutorService txPool = new ThreadPoolExecutor(
            2,
            6,
            30L,
            TimeUnit.SECONDS,
            new LinkedBlockingQueue<>(64),
            r -> {
                Thread t = new Thread(r, "pxdr-tx");
                t.setDaemon(true);
                return t;
            },
            new ThreadPoolExecutor.DiscardOldestPolicy()
    );

    private final ConnectivityManager cm;
    private final ConcurrentHashMap<Network, LinkProperties> wifiLinkProps = new ConcurrentHashMap<>();
    private volatile Network wifiNetwork;
    private ConnectivityManager.NetworkCallback wifiCallback;

    private volatile ServerSocket tcpServer;
    private volatile DatagramSocket udpSocket;
    private volatile int actualTcpPort;
    private volatile int actualUdpPort;
    private volatile int adbPort = 0;
    private volatile String lastClipText = "";
    private volatile String lastClipImageDigest = "";

    private Thread tcpAcceptThread;
    private Thread udpRxThread;
    private Thread udpTxThread;

    public AgentContinuityPeer(Context context, int port, Listener listener) {
        this.appContext = context.getApplicationContext();
        this.configuredPort = port > 0 ? port : PxdrProtocol.DEFAULT_PORT;
        this.listener = listener;
        this.cm = appContext.getSystemService(ConnectivityManager.class);

        this.selfId = loadOrCreateSelfId(appContext);
        String model = Build.MODEL;
        this.selfName = (model != null && !model.trim().isEmpty()) ? model.trim() : "Android";
        loadSavedHints();
    }

    private static String loadOrCreateSelfId(Context ctx) {
        try {
            var prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            String existing = prefs.getString(PREF_SELF_ID, "");
            if (existing != null && !existing.isEmpty()) {
                return existing;
            }
            String generated = "agent-" + UUID.randomUUID().toString().replace("-", "").substring(0, 12);
            prefs.edit().putString(PREF_SELF_ID, generated).apply();
            return generated;
        } catch (Throwable ignored) {
            return "agent-" + System.nanoTime();
        }
    }

    private void loadSavedHints() {
        try {
            var prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            Set<String> saved = prefs.getStringSet(PREF_HINT_IPS, null);
            if (saved != null) {
                for (String ip : saved) {
                    if (ip != null && !ip.trim().isEmpty() && !ip.startsWith("127.")) {
                        hintIps.add(ip.trim());
                    }
                }
            }
        } catch (Throwable ignored) {}
    }

    private void persistHints() {
        try {
            Set<String> copy;
            synchronized (hintIps) {
                copy = new LinkedHashSet<>(hintIps);
            }
            appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                    .edit()
                    .putStringSet(PREF_HINT_IPS, copy)
                    .apply();
        } catch (Throwable ignored) {}
    }

    public static String escapeJson(String s) {
        return PxdrProtocol.escapeJson(s);
    }

    public static String unescapeJson(String s) {
        return PxdrProtocol.unescapeJson(s);
    }

    public String getSelfId() {
        return selfId;
    }

    public String getSelfName() {
        return selfName;
    }

    public int getBoundTcpPort() {
        return actualTcpPort;
    }

    public int getBoundUdpPort() {
        return actualUdpPort;
    }

    public void setAdbPort(int port) {
        this.adbPort = Math.max(0, port);
    }

    public int getAdbPort() {
        return adbPort;
    }

    public void addHintIp(String ip) {
        if (ip == null) return;
        String trimmed = ip.trim();
        if (trimmed.isEmpty() || trimmed.startsWith("127.")) return;
        if (hintIps.add(trimmed)) {
            persistHints();
        }
    }

    public void removeHintIp(String ip) {
        if (ip == null) return;
        if (hintIps.remove(ip.trim())) {
            persistHints();
        }
    }

    public List<String> getHintIps() {
        synchronized (hintIps) {
            return new ArrayList<>(hintIps);
        }
    }

    public void start() throws IOException {
        if (!running.compareAndSet(false, true)) return;

        registerWifiTracker();

        ServerSocket srv = bindTcpResilient(configuredPort);
        this.tcpServer = srv;
        this.actualTcpPort = srv.getLocalPort();

        DatagramSocket udp = bindUdpResilient(configuredPort);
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

        Log.i(TAG, "PXDR v2 started tcp=" + actualTcpPort + " udp=" + actualUdpPort + " id=" + selfId);
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) return;
        unregisterWifiTracker();
        if (tcpServer != null) {
            try { tcpServer.close(); } catch (IOException ignored) {}
        }
        if (udpSocket != null) {
            udpSocket.close();
        }
        txPool.shutdownNow();
    }

    public boolean isRunning() {
        return running.get();
    }

    public void announceNow() {
        if (!running.get()) return;
        txPool.execute(this::sendBeaconOnce);
    }

    public List<PeerInfo> getPeers() {
        pruneExpired(false);
        List<PeerInfo> out = new ArrayList<>(peers.values());
        Collections.sort(out, (a, b) -> a.name.compareToIgnoreCase(b.name));
        return out;
    }

    public List<PeerInfo> getRelayPeers() {
        pruneExpired(false);
        List<PeerInfo> out = new ArrayList<>();
        for (PeerInfo p : peers.values()) {
            if (p.isRelayCapable()) {
                out.add(p);
            }
        }
        Collections.sort(out, (a, b) -> a.name.compareToIgnoreCase(b.name));
        return out;
    }

    public Network getWifiNetwork() {
        return selectBestWifiNetwork();
    }

    public void addOrUpdateManualPeer(String id, String name, String os, String ip, int tcpPort, String role, int peerAdbPort) {
        if (id == null || id.equals(selfId) || ip == null || ip.isEmpty() || tcpPort <= 0) return;
        PeerInfo info = new PeerInfo(
                id,
                (name == null || name.isEmpty()) ? ip : name,
                (os == null || os.isEmpty()) ? "unknown" : os,
                ip,
                tcpPort,
                role,
                peerAdbPort,
                System.currentTimeMillis()
        );
        peers.put(id, info);
        notifyPeersChanged();
    }

    // --- Outgoing PXDR v2 senders ---

    public void broadcastClipboardText(String text) {
        if (!running.get() || text == null || text.isEmpty()) return;
        byte[] data = text.getBytes(StandardCharsets.UTF_8);
        if (data.length > PxdrProtocol.MAX_CLIP_TEXT_LEN) return;
        if (text.equals(lastClipText)) return;
        lastClipText = text;

        String meta = buildBaseMetaJson().append('}').toString();
        broadcastFrameAsync(PxdrProtocol.KIND_CLIP_TEXT, meta, data);
    }

    public void broadcastSecureUi(String snapshotJson) {
        if (!running.get() || snapshotJson == null || snapshotJson.isEmpty()) return;
        byte[] data = snapshotJson.getBytes(StandardCharsets.UTF_8);
        if (data.length > PxdrProtocol.MAX_SECURE_UI_LEN) return;
        String meta = buildBaseMetaJson().append('}').toString();
        broadcastFrameAsync(PxdrProtocol.KIND_SECURE_UI, meta, data);
    }

    public void sendClipboardTextTo(String ip, int port, String text) throws IOException {
        if (text == null || text.isEmpty()) return;
        byte[] data = text.getBytes(StandardCharsets.UTF_8);
        if (data.length > PxdrProtocol.MAX_CLIP_TEXT_LEN) {
            throw new IOException("Clipboard text exceeds 1MB limit");
        }
        lastClipText = text;
        String meta = buildBaseMetaJson().append('}').toString();
        sendFrame(ip, port, PxdrProtocol.KIND_CLIP_TEXT, meta, data.length, data, null);
    }

    public void sendClipboardImageTo(String ip, int port, byte[] pngBytes, int width, int height) throws IOException {
        if (pngBytes == null || pngBytes.length == 0) return;
        if (pngBytes.length > PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
            throw new IOException("Clipboard image exceeds 12MB limit");
        }
        lastClipImageDigest = sha256Hex(pngBytes);
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"mime\":\"image/png\"")
                .append(",\"width\":").append(width)
                .append(",\"height\":").append(height)
                .append('}');
        sendFrame(ip, port, PxdrProtocol.KIND_CLIP_IMAGE, meta.toString(), pngBytes.length, pngBytes, null);
    }

    public void broadcastClipboardImage(byte[] pngBytes, int width, int height) {
        if (!running.get() || pngBytes == null || pngBytes.length == 0 || pngBytes.length > PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
            return;
        }
        lastClipImageDigest = sha256Hex(pngBytes);
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"mime\":\"image/png\"")
                .append(",\"width\":").append(width)
                .append(",\"height\":").append(height)
                .append('}');
        broadcastFrameAsync(PxdrProtocol.KIND_CLIP_IMAGE, meta.toString(), pngBytes);
    }

    public void sendFile(String ip, int port, String filename, long fileSize, InputStream in) throws IOException {
        if (ip == null || ip.isEmpty() || port <= 0 || in == null) {
            throw new IllegalArgumentException("Invalid sendFile arguments");
        }
        String safe = PxdrProtocol.sanitizeFilename(filename);
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"filename\":\"").append(PxdrProtocol.escapeJson(safe)).append('"')
                .append(",\"size\":").append(fileSize)
                .append('}');
        sendFrame(ip, port, PxdrProtocol.KIND_FILE_PUSH, meta.toString(), fileSize, null, in);
    }

    public void sendUrlHandoffTo(String ip, int port, String url, String title, boolean autoOpen) throws IOException {
        if (url == null || url.isEmpty()) return;
        byte[] data = url.getBytes(StandardCharsets.UTF_8);
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"title\":\"").append(PxdrProtocol.escapeJson(title != null ? title : "")).append('"')
                .append(",\"autoOpen\":").append(autoOpen)
                .append('}');
        sendFrame(ip, port, PxdrProtocol.KIND_URL_HANDOFF, meta.toString(), data.length, data, null);
    }

    public void broadcastNotifPost(NotifMeta notif, byte[] iconPng) {
        if (!running.get() || notif == null) return;
        byte[] payload = (iconPng != null && iconPng.length <= PxdrProtocol.MAX_NOTIF_ICON_LEN) ? iconPng : new byte[0];
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"notifKey\":\"").append(PxdrProtocol.escapeJson(notif.notifKey)).append('"')
                .append(",\"pkg\":\"").append(PxdrProtocol.escapeJson(notif.pkg)).append('"')
                .append(",\"appName\":\"").append(PxdrProtocol.escapeJson(notif.appName)).append('"')
                .append(",\"title\":\"").append(PxdrProtocol.escapeJson(notif.title)).append('"')
                .append(",\"text\":\"").append(PxdrProtocol.escapeJson(notif.text)).append('"')
                .append(",\"subText\":\"").append(PxdrProtocol.escapeJson(notif.subText)).append('"')
                .append(",\"postTime\":").append(notif.postTime)
                .append(",\"canReply\":").append(notif.canReply)
                .append(",\"otp\":\"").append(PxdrProtocol.escapeJson(notif.otp)).append('"')
                .append(",\"vibrate\":").append(notif.vibrate)
                .append(",\"category\":\"").append(PxdrProtocol.escapeJson(notif.category)).append('"')
                .append(",\"adbHost\":\"").append(PxdrProtocol.escapeJson(notif.adbHost)).append('"')
                .append(",\"adbPort\":").append(notif.adbPort)
                .append('}');
        broadcastFrameAsync(PxdrProtocol.KIND_NOTIF_POST, meta.toString(), payload);
    }

    public void broadcastNotifRemove(String notifKey) {
        if (!running.get() || notifKey == null || notifKey.isEmpty()) return;
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"notifKey\":\"").append(PxdrProtocol.escapeJson(notifKey)).append("\"}");
        broadcastFrameAsync(PxdrProtocol.KIND_NOTIF_REMOVE, meta.toString(), new byte[0]);
    }

    public void sendNotifActionTo(String ip, int port, String notifKey, String pkg, String action, String replyText) throws IOException {
        byte[] payload = replyText != null ? replyText.getBytes(StandardCharsets.UTF_8) : new byte[0];
        StringBuilder meta = buildBaseMetaJson();
        meta.append(",\"notifKey\":\"").append(PxdrProtocol.escapeJson(notifKey != null ? notifKey : "")).append('"')
                .append(",\"pkg\":\"").append(PxdrProtocol.escapeJson(pkg != null ? pkg : "")).append('"')
                .append(",\"action\":\"").append(PxdrProtocol.escapeJson(action != null ? action : "open")).append('"')
                .append('}');
        sendFrame(ip, port, PxdrProtocol.KIND_NOTIF_ACTION, meta.toString(), payload.length, payload, null);
    }

    public void sendPingTo(String ip, int port) throws IOException {
        String meta = buildBaseMetaJson().append('}').toString();
        sendFrame(ip, port, PxdrProtocol.KIND_PING, meta, 0L, new byte[0], null);
    }

    private StringBuilder buildBaseMetaJson() {
        return new StringBuilder(128)
                .append("{\"id\":\"").append(PxdrProtocol.escapeJson(selfId)).append('"')
                .append(",\"name\":\"").append(PxdrProtocol.escapeJson(selfName)).append('"')
                .append(",\"os\":\"").append(selfOs).append('"');
    }

    private void broadcastFrameAsync(byte kind, String metaJson, byte[] payload) {
        List<PeerInfo> snapshot = getPeers();
        if (snapshot.isEmpty()) return;
        for (PeerInfo p : snapshot) {
            if ("agent".equals(p.role) && kind == PxdrProtocol.KIND_NOTIF_POST) {
                continue;
            }
            txPool.execute(() -> {
                try {
                    sendFrame(p.ip, p.tcpPort, kind, metaJson, payload != null ? payload.length : 0L, payload, null);
                } catch (IOException ignored) {}
            });
        }
    }

    private void sendFrame(
            String ip,
            int port,
            byte kind,
            String metaJson,
            long dataLen,
            byte[] inlineBytes,
            InputStream stream
    ) throws IOException {
        Socket sock = connectSocket(ip, port);
        try (Socket connected = sock) {
            connected.setSoTimeout(TCP_IO_TIMEOUT_MS);
            OutputStream out = connected.getOutputStream();
            InputStream in = connected.getInputStream();

            PxdrProtocol.writeFrameHeader(out, kind, metaJson, dataLen);

            if (inlineBytes != null && inlineBytes.length > 0) {
                out.write(inlineBytes);
            } else if (stream != null && dataLen > 0) {
                byte[] buf = new byte[32 * 1024];
                long remaining = dataLen;
                while (remaining > 0) {
                    int take = (int) Math.min(buf.length, remaining);
                    int n = stream.read(buf, 0, take);
                    if (n < 0) {
                        throw new EOFException("Unexpected EOF sending PXDR stream (" + remaining + "B left)");
                    }
                    out.write(buf, 0, n);
                    remaining -= n;
                }
            }
            out.flush();

            byte[] ack = new byte[4];
            PxdrProtocol.readExact(in, ack, 0, 4);
            int reply = PxdrProtocol.getIntBE(ack, 0);
            if (reply != PxdrProtocol.MAGIC_OKAY) {
                throw new IOException("Peer rejected PXDR frame: 0x" + Integer.toHexString(reply));
            }
        }
    }

    private Socket connectSocket(String ip, int port) throws IOException {
        Network net = wifiNetwork;
        if (net == null) {
            refreshWifiNetwork();
            net = wifiNetwork;
        }
        Socket sock = new Socket();
        sock.setTcpNoDelay(true);
        if (net != null) {
            try {
                net.bindSocket(sock);
                sock.connect(new InetSocketAddress(ip, port), TCP_CONNECT_TIMEOUT_MS);
                return sock;
            } catch (IOException boundErr) {
                try { sock.close(); } catch (IOException ignored) {}
                sock = new Socket();
                sock.setTcpNoDelay(true);
            }
        }
        sock.connect(new InetSocketAddress(ip, port), TCP_CONNECT_TIMEOUT_MS);
        return sock;
    }

    // --- TCP Server & Incoming Frame Handling ---

    private void tcpAcceptLoop() {
        while (running.get()) {
            try {
                ServerSocket srv = tcpServer;
                if (srv == null || srv.isClosed()) break;
                Socket client = srv.accept();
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
            s.setSoTimeout(TCP_IO_TIMEOUT_MS);
            BufferedInputStream in = new BufferedInputStream(s.getInputStream());
            OutputStream out = s.getOutputStream();

            PxdrProtocol.FrameHeader frame = PxdrProtocol.readFrameHeader(in);
            Map<String, String> meta = frame.meta;
            String peerIp = s.getInetAddress() != null ? s.getInetAddress().getHostAddress() : "";
            String fromName = PxdrProtocol.jsonStr(meta, "name", "");
            if (fromName.isEmpty()) fromName = peerIp;

            switch (frame.kind) {
                case PxdrProtocol.KIND_CLIP_TEXT:
                    handleIncomingClipText(in, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_FILE_PUSH:
                    handleIncomingFilePush(in, meta, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_PING:
                    drainPayload(in, frame.dataLen);
                    refreshPeerFromIncoming(meta, peerIp);
                    break;

                case PxdrProtocol.KIND_CLIP_IMAGE:
                    handleIncomingClipImage(in, meta, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_URL_HANDOFF:
                    handleIncomingUrlHandoff(in, meta, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_NOTIF_POST:
                    handleIncomingNotifPost(in, meta, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_NOTIF_REMOVE:
                    drainPayload(in, frame.dataLen);
                    if (listener != null) {
                        listener.onNotifRemove(fromName, PxdrProtocol.jsonStr(meta, "notifKey", ""));
                    }
                    break;

                case PxdrProtocol.KIND_NOTIF_ACTION:
                    handleIncomingNotifAction(in, meta, frame.dataLen, fromName);
                    break;

                case PxdrProtocol.KIND_GPS_FIX:
                    drainPayload(in, frame.dataLen);
                    handleIncomingGpsFix(meta, fromName);
                    break;

                case PxdrProtocol.KIND_HAPTIC_EVENT:
                    drainPayload(in, frame.dataLen);
                    if (listener != null) {
                        int hKind = PxdrProtocol.jsonInt(meta, "kind", 0);
                        int dur = PxdrProtocol.jsonInt(meta, "durationMs", 0);
                        int intensity = PxdrProtocol.jsonInt(meta, "intensity", 0);
                        listener.onHapticEvent(fromName, hKind, dur, intensity);
                    }
                    break;

                case PxdrProtocol.KIND_SECURE_UI_ACTION:
                    refreshPeerFromIncoming(meta, peerIp);
                    handleIncomingSecureUiAction(in, meta, frame.dataLen, fromName);
                    break;

                default:
                    drainPayload(in, frame.dataLen);
                    break;
            }

            PxdrProtocol.writeOkay(out);
        } catch (Throwable t) {
            Log.w(TAG, "Incoming PXDR frame failed: " + t.getMessage());
        }
    }

    private void handleIncomingClipText(InputStream in, long dataLen, String fromName) throws IOException {
        if (dataLen > PxdrProtocol.MAX_CLIP_TEXT_LEN) {
            drainPayload(in, dataLen);
            return;
        }
        byte[] bytes = readSmallPayload(in, (int) dataLen);
        String text = new String(bytes, StandardCharsets.UTF_8);
        if (!text.isEmpty() && !text.equals(lastClipText)) {
            lastClipText = text;
            setSystemClipboardText(text);
            if (listener != null) {
                listener.onClipboardTextReceived(fromName, text);
            }
        }
    }

    private void handleIncomingFilePush(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        String filename = PxdrProtocol.sanitizeFilename(PxdrProtocol.jsonStr(meta, "filename", "shared.bin"));
        String mime = PxdrProtocol.guessMimeType(filename);
        PxdrProtocol.BoundedInputStream bounded = new PxdrProtocol.BoundedInputStream(in, dataLen);
        Uri savedUri = saveStreamToMediaStore(filename, mime, bounded);
        bounded.drainRemaining();
        if (listener != null) {
            listener.onFileReceived(fromName, filename, mime, savedUri, dataLen);
        }
    }

    private void handleIncomingClipImage(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        if (dataLen <= 0 || dataLen > PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
            drainPayload(in, dataLen);
            return;
        }
        byte[] pngBytes = readSmallPayload(in, (int) dataLen);
        String digest = sha256Hex(pngBytes);
        if (digest.equals(lastClipImageDigest)) {
            return;
        }
        lastClipImageDigest = digest;

        String mime = PxdrProtocol.jsonStr(meta, "mime", "image/png");
        if (mime.isEmpty()) mime = "image/png";
        int width = PxdrProtocol.jsonInt(meta, "width", 0);
        int height = PxdrProtocol.jsonInt(meta, "height", 0);
        String ext = mime.contains("jpeg") || mime.contains("jpg") ? ".jpg"
                : (mime.contains("webp") ? ".webp" : ".png");
        String displayName = "OmniClip_" + System.currentTimeMillis() + ext;
        Uri savedUri = saveBytesToPicturesMediaStore(displayName, mime, pngBytes);
        if (savedUri != null) {
            setSystemClipboardImageUri(savedUri);
        }
        if (listener != null) {
            listener.onClipboardImageReceived(fromName, savedUri, width, height, dataLen);
        }
    }

    private void handleIncomingUrlHandoff(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        if (dataLen > PxdrProtocol.MAX_SMALL_PAYLOAD_LEN) {
            drainPayload(in, dataLen);
            return;
        }
        byte[] bytes = readSmallPayload(in, (int) dataLen);
        String url = new String(bytes, StandardCharsets.UTF_8).trim();
        String title = PxdrProtocol.jsonStr(meta, "title", "");
        boolean autoOpen = PxdrProtocol.jsonBool(meta, "autoOpen", false);
        if (PxdrProtocol.isSafeHttpUrl(url) && listener != null) {
            listener.onUrlHandoff(fromName, url, title, autoOpen);
        }
    }

    private void handleIncomingNotifPost(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        byte[] iconPng = new byte[0];
        if (dataLen > 0 && dataLen <= PxdrProtocol.MAX_NOTIF_ICON_LEN) {
            iconPng = readSmallPayload(in, (int) dataLen);
        } else if (dataLen > 0) {
            drainPayload(in, dataLen);
        }
        if (listener != null) {
            NotifMeta nm = new NotifMeta();
            nm.notifKey = PxdrProtocol.jsonStr(meta, "notifKey", "");
            nm.pkg = PxdrProtocol.jsonStr(meta, "pkg", "");
            nm.appName = PxdrProtocol.jsonStr(meta, "appName", "");
            nm.title = PxdrProtocol.jsonStr(meta, "title", "");
            nm.text = PxdrProtocol.jsonStr(meta, "text", "");
            nm.subText = PxdrProtocol.jsonStr(meta, "subText", "");
            nm.postTime = PxdrProtocol.jsonLong(meta, "postTime", 0L);
            nm.canReply = PxdrProtocol.jsonBool(meta, "canReply", false);
            nm.otp = PxdrProtocol.jsonStr(meta, "otp", "");
            nm.vibrate = PxdrProtocol.jsonBool(meta, "vibrate", true);
            nm.category = PxdrProtocol.jsonStr(meta, "category", "");
            nm.adbHost = PxdrProtocol.jsonStr(meta, "adbHost", "");
            nm.adbPort = PxdrProtocol.jsonInt(meta, "adbPort", 0);
            listener.onNotifPost(fromName, nm, iconPng);
        }
    }

    private void handleIncomingNotifAction(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        String replyText = "";
        if (dataLen > 0 && dataLen <= PxdrProtocol.MAX_SMALL_PAYLOAD_LEN) {
            byte[] bytes = readSmallPayload(in, (int) dataLen);
            replyText = new String(bytes, StandardCharsets.UTF_8);
        } else if (dataLen > 0) {
            drainPayload(in, dataLen);
        }
        String notifKey = PxdrProtocol.jsonStr(meta, "notifKey", "");
        String pkg = PxdrProtocol.jsonStr(meta, "pkg", "");
        String action = PxdrProtocol.jsonStr(meta, "action", "open");
        if (listener != null) {
            listener.onNotifAction(fromName, notifKey, pkg, action, replyText);
        }
    }

    private void handleIncomingGpsFix(Map<String, String> meta, String fromName) {
        if (listener == null) return;
        double lat = PxdrProtocol.jsonDouble(meta, "lat", 0.0);
        double lon = PxdrProtocol.jsonDouble(meta, "lon", 0.0);
        double alt = PxdrProtocol.jsonDouble(meta, "alt", 0.0);
        float acc = (float) PxdrProtocol.jsonDouble(meta, "acc", 5.0);
        float speed = (float) PxdrProtocol.jsonDouble(meta, "speed", 0.0);
        float bearing = (float) PxdrProtocol.jsonDouble(meta, "bearing", 0.0);
        boolean enabled = PxdrProtocol.jsonBool(meta, "enabled", true);
        listener.onGpsFix(fromName, lat, lon, alt, acc, speed, bearing, enabled);
    }

    private void handleIncomingSecureUiAction(InputStream in, Map<String, String> meta, long dataLen, String fromName) throws IOException {
        if (dataLen > PxdrProtocol.MAX_SMALL_PAYLOAD_LEN) {
            drainPayload(in, dataLen);
            return;
        }
        String secretText = "";
        if (dataLen > 0) {
            byte[] bytes = readSmallPayload(in, (int) dataLen);
            secretText = new String(bytes, StandardCharsets.UTF_8);
        }
        if (listener != null) {
            String action = PxdrProtocol.jsonStr(meta, "action", "click");
            int nodeId = PxdrProtocol.jsonInt(meta, "nodeId", -1);
            double nx = PxdrProtocol.jsonDouble(meta, "nx", -1.0);
            double ny = PxdrProtocol.jsonDouble(meta, "ny", -1.0);
            boolean submit = PxdrProtocol.jsonBool(meta, "submit", false);
            int globalAction = PxdrProtocol.jsonInt(meta, "globalAction", 0);
            listener.onSecureUiAction(fromName, action, nodeId, nx, ny, submit, globalAction, secretText);
        }
    }

    private static byte[] readSmallPayload(InputStream in, int len) throws IOException {
        byte[] bytes = new byte[Math.max(0, len)];
        if (len > 0) {
            PxdrProtocol.readExact(in, bytes, 0, len);
        }
        return bytes;
    }

    private static void drainPayload(InputStream in, long len) throws IOException {
        if (len <= 0) return;
        PxdrProtocol.BoundedInputStream bounded = new PxdrProtocol.BoundedInputStream(in, len);
        bounded.drainRemaining();
    }

    // --- MediaStore API 29+ & Clipboard ---

    private Uri saveStreamToMediaStore(String displayName, String mime, InputStream src) throws IOException {
        ContentResolver cr = appContext.getContentResolver();
        ContentValues cv = new ContentValues();
        Uri collection;

        if (PxdrProtocol.isImageFilename(displayName)) {
            collection = MediaStore.Images.Media.EXTERNAL_CONTENT_URI;
            cv.put(MediaStore.Images.Media.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Images.Media.MIME_TYPE, mime);
            cv.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/OmniDrop");
            cv.put(MediaStore.Images.Media.IS_PENDING, 1);
        } else if (PxdrProtocol.isVideoFilename(displayName)) {
            collection = MediaStore.Video.Media.EXTERNAL_CONTENT_URI;
            cv.put(MediaStore.Video.Media.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Video.Media.MIME_TYPE, mime);
            cv.put(MediaStore.Video.Media.RELATIVE_PATH, Environment.DIRECTORY_MOVIES + "/OmniDrop");
            cv.put(MediaStore.Video.Media.IS_PENDING, 1);
        } else {
            collection = MediaStore.Downloads.EXTERNAL_CONTENT_URI;
            cv.put(MediaStore.Downloads.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Downloads.MIME_TYPE, mime);
            cv.put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/OmniDrop");
            cv.put(MediaStore.Downloads.IS_PENDING, 1);
        }

        Uri uri = cr.insert(collection, cv);
        if (uri == null) {
            throw new IOException("MediaStore insert returned null for " + displayName);
        }
        try (OutputStream out = cr.openOutputStream(uri)) {
            if (out == null) throw new IOException("MediaStore openOutputStream returned null");
            byte[] buf = new byte[32 * 1024];
            int n;
            while ((n = src.read(buf)) != -1) {
                out.write(buf, 0, n);
            }
            out.flush();
        } catch (IOException | RuntimeException e) {
            try { cr.delete(uri, null, null); } catch (Throwable ignored) {}
            throw e;
        }
        ContentValues done = new ContentValues();
        done.put(MediaStore.MediaColumns.IS_PENDING, 0);
        cr.update(uri, done, null, null);
        return uri;
    }

    private Uri saveBytesToPicturesMediaStore(String displayName, String mime, byte[] bytes) throws IOException {
        ContentResolver cr = appContext.getContentResolver();
        ContentValues cv = new ContentValues();
        cv.put(MediaStore.Images.Media.DISPLAY_NAME, displayName);
        cv.put(MediaStore.Images.Media.MIME_TYPE, mime);
        cv.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/OmniDrop");
        cv.put(MediaStore.Images.Media.IS_PENDING, 1);

        Uri uri = cr.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, cv);
        if (uri == null) {
            throw new IOException("MediaStore Images insert returned null");
        }
        try (OutputStream out = cr.openOutputStream(uri)) {
            if (out == null) throw new IOException("MediaStore Images openOutputStream returned null");
            out.write(bytes);
            out.flush();
        } catch (IOException | RuntimeException e) {
            try { cr.delete(uri, null, null); } catch (Throwable ignored) {}
            throw e;
        }
        ContentValues done = new ContentValues();
        done.put(MediaStore.Images.Media.IS_PENDING, 0);
        cr.update(uri, done, null, null);
        return uri;
    }

    public void setSystemClipboardText(String text) {
        if (text == null) return;
        mainHandler.post(() -> {
            try {
                ClipboardManager cmgr = appContext.getSystemService(ClipboardManager.class);
                if (cmgr != null) {
                    cmgr.setPrimaryClip(ClipData.newPlainText("OmniDrop", text));
                }
            } catch (Throwable t) {
                Log.w(TAG, "setSystemClipboardText failed: " + t.getMessage());
            }
        });
    }

    public void setSystemClipboardImageUri(Uri imageUri) {
        if (imageUri == null) return;
        mainHandler.post(() -> {
            try {
                ClipboardManager cmgr = appContext.getSystemService(ClipboardManager.class);
                if (cmgr != null) {
                    ClipData clip = ClipData.newUri(appContext.getContentResolver(), "OmniDrop Image", imageUri);
                    cmgr.setPrimaryClip(clip);
                }
            } catch (Throwable t) {
                Log.w(TAG, "setSystemClipboardImageUri failed: " + t.getMessage());
            }
        });
    }

    // --- UDP Beacon & Peer Discovery ---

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
        String payload = "{\"v\":2,\"id\":\"" + PxdrProtocol.escapeJson(selfId)
                + "\",\"name\":\"" + PxdrProtocol.escapeJson(selfName)
                + "\",\"os\":\"" + selfOs
                + "\",\"tcpPort\":" + actualTcpPort
                + ",\"role\":\"agent\""
                + ",\"adbPort\":" + adbPort + "}";
        byte[] bytes = payload.getBytes(StandardCharsets.UTF_8);
        int targetUdpPort = configuredPort > 0 ? configuredPort : PxdrProtocol.DEFAULT_PORT;

        Set<InetAddress> targets = new LinkedHashSet<>();
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String nifName = nif.getName();
                if (isTunnelOrCellInterface(nifName)) continue;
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

                Map<String, String> obj = PxdrProtocol.parseJsonObject(json);
                String id = PxdrProtocol.jsonStr(obj, "id", "");
                if (id.isEmpty() || id.equals(selfId)) continue;
                int port = PxdrProtocol.jsonInt(obj, "tcpPort", PxdrProtocol.DEFAULT_PORT);
                if (port <= 0 || port > 65535) continue;

                String senderIp = pkt.getAddress() != null ? pkt.getAddress().getHostAddress() : "";
                if (senderIp == null || senderIp.isEmpty() || senderIp.startsWith("127.")) continue;

                String name = PxdrProtocol.jsonStr(obj, "name", "");
                String os = PxdrProtocol.jsonStr(obj, "os", "");
                String role = PxdrProtocol.jsonStr(obj, "role", "");
                int peerAdbPort = PxdrProtocol.jsonInt(obj, "adbPort", 0);
                int peerRelayPort = PxdrProtocol.jsonInt(obj, "relayPort", 0);

                PeerInfo prev = peers.get(id);
                PeerInfo next = new PeerInfo(
                        id,
                        name.isEmpty() ? senderIp : name,
                        os.isEmpty() ? "unknown" : os,
                        senderIp,
                        port,
                        role,
                        peerAdbPort,
                        System.currentTimeMillis(),
                        peerRelayPort
                );
                peers.put(id, next);
                boolean structuralChange = (prev == null)
                        || !prev.ip.equals(next.ip)
                        || prev.tcpPort != next.tcpPort
                        || !prev.name.equals(next.name)
                        || !prev.role.equals(next.role)
                        || prev.adbPort != next.adbPort
                        || prev.relayPort != next.relayPort;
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

    private void refreshPeerFromIncoming(Map<String, String> meta, String peerIp) {
        String id = PxdrProtocol.jsonStr(meta, "id", "");
        if (id.isEmpty() || id.equals(selfId) || peerIp == null || peerIp.isEmpty() || peerIp.startsWith("127.")) {
            return;
        }
        PeerInfo prev = peers.get(id);
        int parsedRelayPort = PxdrProtocol.jsonInt(meta, "relayPort", 0);
        if (prev != null) {
            peers.put(id, new PeerInfo(
                    prev.id,
                    prev.name,
                    prev.os,
                    peerIp,
                    prev.tcpPort,
                    prev.role,
                    prev.adbPort,
                    System.currentTimeMillis(),
                    parsedRelayPort > 0 ? parsedRelayPort : prev.relayPort
            ));
        } else {
            int tcpPort = PxdrProtocol.jsonInt(meta, "tcpPort", PxdrProtocol.DEFAULT_PORT);
            if (tcpPort <= 0 || tcpPort > 65535) tcpPort = PxdrProtocol.DEFAULT_PORT;
            String name = PxdrProtocol.jsonStr(meta, "name", "");
            String os = PxdrProtocol.jsonStr(meta, "os", "");
            String role = PxdrProtocol.jsonStr(meta, "role", "");
            int peerAdbPort = PxdrProtocol.jsonInt(meta, "adbPort", 0);
            peers.put(id, new PeerInfo(
                    id,
                    name.isEmpty() ? peerIp : name,
                    os.isEmpty() ? "unknown" : os,
                    peerIp,
                    tcpPort,
                    role,
                    peerAdbPort,
                    System.currentTimeMillis(),
                    parsedRelayPort
            ));
            notifyPeersChanged();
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

    // --- Resilient Socket Binders & WLAN IP ---

    private ServerSocket bindTcpResilient(int port) throws IOException {
        try {
            ServerSocket srv = new ServerSocket();
            srv.setReuseAddress(true);
            srv.bind(new InetSocketAddress(port));
            return srv;
        } catch (IOException first) {
            if (port == 0) throw first;
            ServerSocket srv = new ServerSocket();
            srv.setReuseAddress(true);
            srv.bind(new InetSocketAddress(0));
            return srv;
        }
    }

    private DatagramSocket bindUdpResilient(int port) throws IOException {
        DatagramSocket udp = null;
        try {
            udp = new DatagramSocket(null);
            udp.setReuseAddress(true);
            udp.setBroadcast(true);
            udp.bind(new InetSocketAddress(port));
            udp.setSoTimeout(1000);
            bindDatagramToWifi(udp);
            return udp;
        } catch (IOException first) {
            if (udp != null) udp.close();
            if (port == 0) throw first;
            udp = new DatagramSocket(null);
            udp.setReuseAddress(true);
            udp.setBroadcast(true);
            udp.bind(new InetSocketAddress(0));
            udp.setSoTimeout(1000);
            bindDatagramToWifi(udp);
            return udp;
        }
    }

    private void bindDatagramToWifi(DatagramSocket udp) {
        Network net = selectBestWifiNetwork();
        if (net != null) {
            try {
                net.bindSocket(udp);
            } catch (Throwable ignored) {}
        }
    }

    private Network selectBestWifiNetwork() {
        for (Map.Entry<Network, LinkProperties> e : wifiLinkProps.entrySet()) {
            if (hasSiteIpv4(e.getValue())) {
                return e.getKey();
            }
        }
        Network net = wifiNetwork;
        if (net == null) {
            refreshWifiNetwork();
            net = wifiNetwork;
        }
        return net;
    }

    private static boolean hasSiteIpv4(LinkProperties lp) {
        if (lp == null) return false;
        for (LinkAddress la : lp.getLinkAddresses()) {
            InetAddress addr = la.getAddress();
            if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                return true;
            }
        }
        return false;
    }

    private void registerWifiTracker() {
        refreshWifiNetwork();
        if (cm == null || wifiCallback != null) return;
        try {
            NetworkRequest req = new NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                    .build();
            wifiCallback = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    if (network == null) return;
                    wifiNetwork = network;
                    try {
                        LinkProperties lp = cm.getLinkProperties(network);
                        if (lp != null) {
                            wifiLinkProps.put(network, lp);
                        }
                    } catch (Throwable ignored) {}
                    DatagramSocket u = udpSocket;
                    if (u != null && !u.isClosed()) {
                        try { network.bindSocket(u); } catch (Throwable ignored) {}
                    }
                    announceNow();
                }

                @Override
                public void onLinkPropertiesChanged(Network network, LinkProperties linkProperties) {
                    if (network == null) return;
                    if (linkProperties != null) {
                        wifiLinkProps.put(network, linkProperties);
                        if (hasSiteIpv4(linkProperties)) {
                            wifiNetwork = network;
                        }
                    }
                    DatagramSocket u = udpSocket;
                    Network best = selectBestWifiNetwork();
                    if (u != null && !u.isClosed() && best != null) {
                        try { best.bindSocket(u); } catch (Throwable ignored) {}
                    }
                    announceNow();
                }

                @Override
                public void onLost(Network network) {
                    if (network != null) {
                        wifiLinkProps.remove(network);
                        if (network.equals(wifiNetwork)) {
                            wifiNetwork = null;
                            refreshWifiNetwork();
                        }
                    }
                }
            };
            cm.registerNetworkCallback(req, wifiCallback);
        } catch (Throwable ignored) {}
    }

    private void unregisterWifiTracker() {
        if (cm != null && wifiCallback != null) {
            try { cm.unregisterNetworkCallback(wifiCallback); } catch (Throwable ignored) {}
            wifiCallback = null;
        }
    }

    @SuppressWarnings("deprecation")
    public void refreshWifiNetwork() {
        if (cm == null) return;
        try {
            Network firstWifi = null;
            for (Network net : cm.getAllNetworks()) {
                NetworkCapabilities nc = cm.getNetworkCapabilities(net);
                if (nc != null
                        && nc.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                    LinkProperties lp = null;
                    try {
                        lp = cm.getLinkProperties(net);
                        if (lp != null) {
                            wifiLinkProps.put(net, lp);
                        }
                    } catch (Throwable ignored) {}
                    if (firstWifi == null) {
                        firstWifi = net;
                    }
                    if (hasSiteIpv4(lp)) {
                        wifiNetwork = net;
                        return;
                    }
                }
            }
            if (wifiNetwork == null && firstWifi != null) {
                wifiNetwork = firstWifi;
            }
        } catch (Throwable ignored) {}
    }

    public String getLocalWlanIp() {
        if (cm != null) {
            Network net = wifiNetwork;
            if (net == null) {
                refreshWifiNetwork();
                net = wifiNetwork;
            }
            if (net != null) {
                try {
                    LinkProperties lp = cm.getLinkProperties(net);
                    if (lp != null) {
                        for (LinkAddress la : lp.getLinkAddresses()) {
                            InetAddress addr = la.getAddress();
                            if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                                return addr.getHostAddress();
                            }
                        }
                    }
                } catch (Throwable ignored) {}
            }
        }
        try {
            String fallback = "";
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String n = nif.getName();
                if (isTunnelOrCellInterface(n)) continue;
                for (InterfaceAddress ia : nif.getInterfaceAddresses()) {
                    if (ia.getAddress() instanceof Inet4Address) {
                        String host = ia.getAddress().getHostAddress();
                        if (n != null && n.startsWith("wlan")) {
                            return host;
                        }
                        if (fallback.isEmpty()) fallback = host;
                    }
                }
            }
            return fallback;
        } catch (Throwable ignored) {
            return "";
        }
    }

    private static boolean isTunnelOrCellInterface(String name) {
        if (name == null) return false;
        return name.startsWith("tun")
                || name.startsWith("utun")
                || name.startsWith("ppp")
                || name.startsWith("wg")
                || name.startsWith("rmnet")
                || name.startsWith("v4-rmnet")
                || name.startsWith("clat")
                || name.startsWith("dummy");
    }

    private static String sha256Hex(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] dig = md.digest(data);
            StringBuilder sb = new StringBuilder(dig.length * 2);
            for (byte b : dig) {
                sb.append(Character.forDigit((b >>> 4) & 0xF, 16));
                sb.append(Character.forDigit(b & 0xF, 16));
            }
            return sb.toString();
        } catch (Throwable t) {
            return Integer.toHexString(java.util.Arrays.hashCode(data)) + "_" + data.length;
        }
    }
}
