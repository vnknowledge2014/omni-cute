package local.mike.pixel3controller.core;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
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
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure-Java LAN Continuity ("PXDR") engine wire-compatible with pixel-mirror-rs:
 * - Bypasses Android VPN via NetworkSocketBinder (Wi-Fi direct socket binding)
 * - UDP subnet broadcast + direct unicast hint discovery
 * - Binary TCP streaming for Universal Clipboard (CLIP_TEXT) and AirDrop-style files (FILE_PUSH)
 */
public final class ContinuityPeer {
    public static final int DEFAULT_PORT = 5567;
    public static final int MAGIC_PXDR = 0x50584452; // "PXDR"
    public static final int MAGIC_OKAY = 0x4F4B4159; // "OKAY"

    public static final byte KIND_CLIP_TEXT = 1;
    public static final byte KIND_FILE_PUSH = 2;
    public static final byte KIND_PING = 3;

    private static final long PEER_TTL_MS = 15_000L;
    private static final long BEACON_INTERVAL_MS = 3_000L;

    public static final class PeerInfo {
        public final String id;
        public final String name;
        public final String os;
        public final String ip;
        public final int tcpPort;
        public final long lastSeenMs;

        public PeerInfo(String id, String name, String os, String ip, int tcpPort, long lastSeenMs) {
            this.id = id;
            this.name = name;
            this.os = os;
            this.ip = ip;
            this.tcpPort = tcpPort;
            this.lastSeenMs = lastSeenMs;
        }
    }

    public interface Listener {
        void onPeersChanged(List<PeerInfo> peers);
        void onClipboardReceived(String fromName, String text);
        void onIncomingFile(String fromName, String filename, long size, InputStream stream) throws IOException;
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
    private volatile String lastClipText = "";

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

    public int getBoundTcpPort() {
        return actualTcpPort;
    }

    public int getBoundUdpPort() {
        return actualUdpPort;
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

    public List<PeerInfo> getPeers() {
        pruneExpired(false);
        List<PeerInfo> out = new ArrayList<>(peers.values());
        Collections.sort(out, (a, b) -> a.name.compareToIgnoreCase(b.name));
        return out;
    }

    public void addOrUpdateManualPeer(String id, String name, String os, String ip, int tcpPort) {
        if (id == null || id.equals(selfId) || ip == null || ip.isEmpty()) return;
        PeerInfo info = new PeerInfo(
                id,
                (name == null || name.isEmpty()) ? ip : name,
                (os == null || os.isEmpty()) ? "unknown" : os,
                ip,
                tcpPort,
                System.currentTimeMillis()
        );
        peers.put(id, info);
        notifyPeersChanged();
    }

    public void broadcastClipboard(String text) {
        if (!running.get() || text == null || text.isEmpty()) return;
        if (text.equals(lastClipText)) return;
        lastClipText = text;

        final byte[] data = text.getBytes(StandardCharsets.UTF_8);
        if (data.length > 1_048_576) return;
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
        sendFrame(ip, port, KIND_FILE_PUSH, safeName, fileSize, null, in);
    }

    private void sendFrame(
            String ip,
            int port,
            byte kind,
            String filename,
            long dataLen,
            byte[] inlineBytes,
            InputStream stream
    ) throws IOException {
        StringBuilder meta = new StringBuilder();
        meta.append("{\"id\":\"").append(escapeJson(selfId)).append('"')
                .append(",\"name\":\"").append(escapeJson(selfName)).append('"')
                .append(",\"os\":\"").append(escapeJson(selfOs)).append('"');
        if (filename != null) {
            meta.append(",\"filename\":\"").append(escapeJson(filename)).append('"');
        }
        meta.append('}');
        byte[] metaBytes = meta.toString().getBytes(StandardCharsets.UTF_8);

        Socket sock = new Socket();
        sock.setTcpNoDelay(true);
        if (binder != null) {
            binder.bindSocket(sock);
        }
        try {
            sock.connect(new InetSocketAddress(ip, port), 4000);
        } catch (IOException boundErr) {
            try { sock.close(); } catch (IOException ignored) {}
            if (binder == null) throw boundErr;
            sock = new Socket();
            sock.setTcpNoDelay(true);
            sock.connect(new InetSocketAddress(ip, port), 4000);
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

            if (inlineBytes != null) {
                out.write(inlineBytes);
            } else if (stream != null) {
                byte[] copyBuf = new byte[32 * 1024];
                long remaining = dataLen;
                while (remaining > 0) {
                    int take = (int) Math.min(copyBuf.length, remaining);
                    int n = stream.read(copyBuf, 0, take);
                    if (n < 0) {
                        throw new EOFException("Unexpected EOF sending Continuity file (" + remaining + "B left)");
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

            byte[] sizeBytes = new byte[8];
            readExact(in, sizeBytes, 0, 8);
            long dataLen = getLongBE(sizeBytes, 0);
            if (dataLen < 0) return;

            String fromName = extractJsonString(metaJson, "name");
            if (fromName.isEmpty()) {
                fromName = s.getInetAddress().getHostAddress();
            }

            if (kind == KIND_CLIP_TEXT) {
                if (dataLen > 1_048_576L) return;
                byte[] clipBytes = new byte[(int) dataLen];
                if (dataLen > 0) readExact(in, clipBytes, 0, (int) dataLen);
                String text = new String(clipBytes, StandardCharsets.UTF_8);
                if (!text.isEmpty() && !text.equals(lastClipText)) {
                    lastClipText = text;
                    if (listener != null) {
                        listener.onClipboardReceived(fromName, text);
                    }
                }
            } else if (kind == KIND_FILE_PUSH) {
                String filename = sanitizeFilename(extractJsonString(metaJson, "filename"));
                BoundedInputStream bounded = new BoundedInputStream(in, dataLen);
                if (listener != null) {
                    listener.onIncomingFile(fromName, filename, dataLen, bounded);
                }
                bounded.drainRemaining();
            }

            byte[] ack = new byte[4];
            putIntBE(ack, 0, MAGIC_OKAY);
            out.write(ack);
            out.flush();
        } catch (Throwable ignored) {}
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
        String payload = "{\"v\":1,\"id\":\"" + escapeJson(selfId)
                + "\",\"name\":\"" + escapeJson(selfName)
                + "\",\"os\":\"" + escapeJson(selfOs)
                + "\",\"tcpPort\":" + actualTcpPort + "}";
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
        byte[] buf = new byte[2048];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);
        while (running.get()) {
            DatagramSocket sock = udpSocket;
            if (sock == null || sock.isClosed()) break;
            try {
                pkt.setLength(buf.length);
                sock.receive(pkt);
                String json = new String(buf, 0, pkt.getLength(), StandardCharsets.UTF_8).trim();
                if (!json.startsWith("{")) continue;

                String id = extractJsonString(json, "id");
                if (id.isEmpty() || id.equals(selfId)) continue;
                String name = extractJsonString(json, "name");
                String os = extractJsonString(json, "os");
                int port = (int) extractJsonLong(json, "tcpPort", DEFAULT_PORT);
                if (port <= 0 || port > 65535) continue;

                String senderIp = pkt.getAddress().getHostAddress();
                if (senderIp == null || senderIp.startsWith("127.")) continue;

                PeerInfo prev = peers.get(id);
                PeerInfo next = new PeerInfo(
                        id,
                        name.isEmpty() ? senderIp : name,
                        os.isEmpty() ? "unknown" : os,
                        senderIp,
                        port,
                        System.currentTimeMillis()
                );
                peers.put(id, next);
                boolean structuralChange = (prev == null)
                        || !prev.ip.equals(next.ip)
                        || prev.tcpPort != next.tcpPort
                        || !prev.name.equals(next.name);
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
                default:
                    if (c < 0x20) {
                        sb.append(String.format("\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        return sb.toString();
    }

    private static String extractJsonString(String json, String key) {
        String needle = "\"" + key + "\"";
        int idx = json.indexOf(needle);
        if (idx < 0) return "";
        int colon = json.indexOf(':', idx + needle.length());
        if (colon < 0) return "";
        int q1 = json.indexOf('"', colon + 1);
        if (q1 < 0) return "";
        StringBuilder out = new StringBuilder();
        for (int i = q1 + 1; i < json.length(); i++) {
            char c = json.charAt(i);
            if (c == '"') break;
            if (c == '\\' && i + 1 < json.length()) {
                char next = json.charAt(++i);
                switch (next) {
                    case '"': out.append('"'); break;
                    case '\\': out.append('\\'); break;
                    case '/': out.append('/'); break;
                    case 'n': out.append('\n'); break;
                    case 'r': out.append('\r'); break;
                    case 't': out.append('\t'); break;
                    case 'u':
                        if (i + 4 < json.length()) {
                            try {
                                out.append((char) Integer.parseInt(json.substring(i + 1, i + 5), 16));
                                i += 4;
                            } catch (NumberFormatException ignored) {}
                        }
                        break;
                    default: out.append(next);
                }
            } else {
                out.append(c);
            }
        }
        return out.toString();
    }

    private static long extractJsonLong(String json, String key, long fallback) {
        String needle = "\"" + key + "\"";
        int idx = json.indexOf(needle);
        if (idx < 0) return fallback;
        int colon = json.indexOf(':', idx + needle.length());
        if (colon < 0) return fallback;
        int i = colon + 1;
        while (i < json.length() && Character.isWhitespace(json.charAt(i))) i++;
        int start = i;
        while (i < json.length() && (Character.isDigit(json.charAt(i)) || json.charAt(i) == '-')) i++;
        if (i <= start) return fallback;
        try {
            return Long.parseLong(json.substring(start, i));
        } catch (NumberFormatException e) {
            return fallback;
        }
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
