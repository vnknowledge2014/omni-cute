package local.mike.pixel3controller.core;

import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * Pure-Java client for the Desktop ORLY v1 & v2 LAN / Cloud Relay Bridge (TCP :5571 / :5579)
 * and ORLY v1 handshake over Wi-Fi Aware P2P sockets.
 *
 * No android.* imports allowed in core/.
 */
public final class LanRelayClient {
    public static final int DEFAULT_RELAY_PORT = 5571;
    public static final int DEFAULT_CLOUD_RELAY_PORT = 5579;

    private static final int MAGIC_ORLY = 0x4F524C59; // "ORLY"
    private static final int VERSION = 1;
    private static final int VERSION_V2 = 2;
    private static final int CMD_PING_TARGET = 1;
    private static final int CMD_TCP_TUNNEL = 2;
    private static final int CMD_UDP_BRIDGE = 3;
    private static final int CMD_LIST_AGENTS = 5;
    private static final int CMD_DIAL_AGENT = 6;

    private static final int REPLY_OK = 0x524F4B31;   // "ROK1"

    public static final class RelayAgentInfo {
        public final String deviceId;
        public final String name;
        public final int adbPort;
        public final int pxdrPort;

        public RelayAgentInfo(String deviceId, String name, int adbPort, int pxdrPort) {
            this.deviceId = deviceId != null ? deviceId : "";
            this.name = (name != null && !name.isEmpty()) ? name : this.deviceId;
            this.adbPort = Math.max(0, Math.min(65535, adbPort));
            this.pxdrPort = Math.max(0, Math.min(65535, pxdrPort));
        }
    }

    private LanRelayClient() {}

    public static byte[] sha256TokenHash(String token) {
        String trimmed = token == null ? "" : token.trim();
        if (trimmed.isEmpty()) {
            return new byte[32];
        }
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            md.update("orly-v2-auth:".getBytes(StandardCharsets.UTF_8));
            md.update(trimmed.getBytes(StandardCharsets.UTF_8));
            return md.digest();
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException("SHA-256 unavailable", e);
        }
    }

    public static String[] parseHostPort(String raw, int defaultPort) {
        String s = raw == null ? "" : raw.trim();
        if (s.isEmpty()) {
            return new String[]{"", String.valueOf(defaultPort)};
        }
        if (s.startsWith("[")) {
            int close = s.indexOf(']');
            if (close > 0) {
                String h = s.substring(1, close).trim();
                int p = defaultPort;
                if (close + 1 < s.length() && s.charAt(close + 1) == ':') {
                    try {
                        int parsed = Integer.parseInt(s.substring(close + 2).trim());
                        if (parsed > 0 && parsed <= 65535) p = parsed;
                    } catch (NumberFormatException ignored) {}
                }
                return new String[]{h, String.valueOf(p)};
            }
        }
        int lastColon = s.lastIndexOf(':');
        if (lastColon > 0 && s.indexOf(':') == lastColon) {
            String h = s.substring(0, lastColon).trim();
            String ps = s.substring(lastColon + 1).trim();
            try {
                int parsed = Integer.parseInt(ps);
                if (parsed > 0 && parsed <= 65535) {
                    return new String[]{h, String.valueOf(parsed)};
                }
            } catch (NumberFormatException ignored) {}
        }
        return new String[]{s, String.valueOf(defaultPort)};
    }

    public static final class UdpBridgeSession implements Closeable {
        public final String relayIp;
        public final int relayPort;
        public final int relayVideoPort;
        public final int relayAudioPort;
        private final Socket controlSocket;

        UdpBridgeSession(String relayIp, int relayPort, int relayVideoPort, int relayAudioPort, Socket controlSocket) {
            this.relayIp = relayIp;
            this.relayPort = relayPort;
            this.relayVideoPort = relayVideoPort;
            this.relayAudioPort = relayAudioPort;
            this.controlSocket = controlSocket;
        }

        public boolean isAlive() {
            return controlSocket != null && !controlSocket.isClosed() && controlSocket.isConnected();
        }

        @Override
        public void close() {
            if (controlSocket != null) {
                try { controlSocket.close(); } catch (Throwable ignored) {}
            }
        }
    }

    /**
     * Probing helper: asks the Desktop Relay to TCP-connect to (targetIp:targetPort).
     * Returns true only if the Desktop Relay reached the target within timeoutMs and replied ROK1.
     */
    public static boolean pingTarget(
            String relayHost,
            int relayPort,
            String targetIp,
            int targetPort,
            int timeoutMs,
            NetworkSocketBinder binder
    ) {
        if (relayHost == null || relayHost.isEmpty() || relayPort <= 0 || relayPort > 65535) return false;
        if (targetIp == null || targetIp.isEmpty() || targetPort < 1024 || targetPort > 65535) return false;
        int effectiveTimeout = Math.max(400, Math.min(timeoutMs, 10_000));
        Socket sock = null;
        try {
            sock = openBoundTcp(relayHost, relayPort, Math.max(1500, effectiveTimeout + 800), binder);
            sock.setSoTimeout(effectiveTimeout + 1000);
            OutputStream out = sock.getOutputStream();
            DataInputStream in = new DataInputStream(sock.getInputStream());

            byte[] ipBytes = targetIp.getBytes(StandardCharsets.UTF_8);
            if (ipBytes.length == 0 || ipBytes.length > 64) return false;
            byte[] req = new byte[7 + ipBytes.length + 4];
            writeBe32(req, 0, MAGIC_ORLY);
            req[4] = (byte) VERSION;
            req[5] = (byte) CMD_PING_TARGET;
            req[6] = (byte) ipBytes.length;
            System.arraycopy(ipBytes, 0, req, 7, ipBytes.length);
            int pOff = 7 + ipBytes.length;
            req[pOff] = (byte) ((targetPort >>> 8) & 0xFF);
            req[pOff + 1] = (byte) (targetPort & 0xFF);
            req[pOff + 2] = (byte) ((effectiveTimeout >>> 8) & 0xFF);
            req[pOff + 3] = (byte) (effectiveTimeout & 0xFF);
            out.write(req);
            out.flush();

            int reply = in.readInt();
            return reply == REPLY_OK;
        } catch (Throwable ignored) {
            return false;
        } finally {
            if (sock != null) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
    }

    /**
     * Opens a raw full-duplex TCP tunnel through the Desktop Relay to (targetIp:targetPort).
     * Used for ADB (:5555) and Continuity PXDR v2 (:5567) when STA-to-STA return traffic fails.
     */
    public static Socket openTcpTunnel(
            String relayHost,
            int relayPort,
            String targetIp,
            int targetPort,
            int connectTimeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        if (relayHost == null || relayHost.isEmpty() || relayPort <= 0 || relayPort > 65535) {
            throw new IOException("Relay host/port không hợp lệ");
        }
        if (targetIp == null || targetIp.isEmpty() || targetPort < 1024 || targetPort > 65535) {
            throw new IOException("Target IP/port không hợp lệ cho Relay tunnel: " + targetIp + ":" + targetPort);
        }
        Socket sock = openBoundTcp(relayHost, relayPort, Math.max(1500, connectTimeoutMs), binder);
        boolean ok = false;
        try {
            handshakeTcpTunnelOnSocket(sock, targetIp, targetPort, connectTimeoutMs);
            ok = true;
            return sock;
        } finally {
            if (!ok) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
    }

    /**
     * Performs the ORLY v1 CMD_TCP_TUNNEL handshake over an already-connected Socket
     * (used by Wi-Fi Aware P2P and ORLY v1 direct relay connections).
     */
    public static Socket handshakeTcpTunnelOnSocket(
            Socket sock,
            String targetIp,
            int targetPort,
            int timeoutMs
    ) throws IOException {
        if (sock == null) {
            throw new IOException("Null tunnel socket");
        }
        if (targetIp == null || targetIp.isEmpty() || targetPort < 1024 || targetPort > 65535) {
            throw new IOException("Target IP/port không hợp lệ cho tunnel: " + targetIp + ":" + targetPort);
        }
        boolean ok = false;
        try {
            sock.setTcpNoDelay(true);
            sock.setKeepAlive(true);
            try { sock.setReceiveBufferSize(512 * 1024); sock.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
            sock.setSoTimeout(Math.max(4000, timeoutMs + 2000));
            OutputStream out = sock.getOutputStream();
            DataInputStream in = new DataInputStream(sock.getInputStream());

            byte[] ipBytes = targetIp.getBytes(StandardCharsets.UTF_8);
            if (ipBytes.length == 0 || ipBytes.length > 64) {
                throw new IOException("IP đích quá dài");
            }
            byte[] req = new byte[7 + ipBytes.length + 2];
            writeBe32(req, 0, MAGIC_ORLY);
            req[4] = (byte) VERSION;
            req[5] = (byte) CMD_TCP_TUNNEL;
            req[6] = (byte) ipBytes.length;
            System.arraycopy(ipBytes, 0, req, 7, ipBytes.length);
            int pOff = 7 + ipBytes.length;
            req[pOff] = (byte) ((targetPort >>> 8) & 0xFF);
            req[pOff + 1] = (byte) (targetPort & 0xFF);
            out.write(req);
            out.flush();

            int reply = in.readInt();
            if (reply != REPLY_OK) {
                throw new IOException("Relay/P2P bridge từ chối kết nối tới " + targetIp + ":" + targetPort);
            }
            sock.setSoTimeout(0);
            ok = true;
            return sock;
        } finally {
            if (!ok) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
    }

    /**
     * Queries an ORLY v2 Relay (LAN :5571 or Cloud :5579) for outbound-registered agents.
     */
    public static List<RelayAgentInfo> listAgents(
            String relayHost,
            int relayPort,
            String token,
            int timeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        if (relayHost == null || relayHost.trim().isEmpty() || relayPort <= 0 || relayPort > 65535) {
            throw new IOException("Relay host/port không hợp lệ");
        }
        String cleanHost = relayHost.trim();
        int effTimeout = Math.max(800, Math.min(timeoutMs, 10_000));
        try (Socket sock = openBoundTcp(cleanHost, relayPort, effTimeout, binder)) {
            sock.setTcpNoDelay(true);
            sock.setSoTimeout(effTimeout + 1000);
            OutputStream out = sock.getOutputStream();
            DataInputStream in = new DataInputStream(sock.getInputStream());

            byte[] req = new byte[38];
            writeBe32(req, 0, MAGIC_ORLY);
            req[4] = (byte) VERSION_V2;
            req[5] = (byte) CMD_LIST_AGENTS;
            System.arraycopy(sha256TokenHash(token), 0, req, 6, 32);
            out.write(req);
            out.flush();

            int reply = in.readInt();
            if (reply != REPLY_OK) {
                throw new IOException("Relay v2 từ chối LIST_AGENTS (sai token hoặc chưa hỗ trợ)");
            }
            int count = in.readUnsignedShort();
            List<RelayAgentInfo> outList = new ArrayList<>(Math.min(count, 64));
            for (int i = 0; i < count; i++) {
                int idLen = in.readUnsignedByte();
                if (idLen == 0 || idLen > 64) {
                    throw new IOException("ORLY v2 agent id len không hợp lệ: " + idLen);
                }
                byte[] idBytes = new byte[idLen];
                in.readFully(idBytes);
                int nameLen = in.readUnsignedByte();
                if (nameLen > 64) {
                    throw new IOException("ORLY v2 agent name len không hợp lệ: " + nameLen);
                }
                byte[] nameBytes = new byte[nameLen];
                if (nameLen > 0) {
                    in.readFully(nameBytes);
                }
                int adbPort = in.readUnsignedShort();
                int pxdrPort = in.readUnsignedShort();
                outList.add(new RelayAgentInfo(
                        new String(idBytes, StandardCharsets.UTF_8),
                        new String(nameBytes, StandardCharsets.UTF_8),
                        adbPort,
                        pxdrPort
                ));
            }
            return outList;
        }
    }

    /**
     * Dials an outbound-registered agent via ORLY v2 Relay (CMD_DIAL_AGENT) to targetPort on the agent.
     */
    public static Socket openAgentTcpTunnel(
            String relayHost,
            int relayPort,
            String token,
            String agentId,
            int targetPort,
            int connectTimeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        if (relayHost == null || relayHost.trim().isEmpty() || relayPort <= 0 || relayPort > 65535) {
            throw new IOException("Relay v2 host/port không hợp lệ");
        }
        if (agentId == null || agentId.trim().isEmpty()) {
            throw new IOException("Thiếu agentId cho ORLY v2 tunnel");
        }
        if (targetPort < 1024 || targetPort > 65535) {
            throw new IOException("targetPort không hợp lệ cho ORLY v2 tunnel: " + targetPort);
        }
        byte[] idBytes = agentId.trim().getBytes(StandardCharsets.UTF_8);
        if (idBytes.length > 64) {
            idBytes = Arrays.copyOf(idBytes, 64);
        }
        Socket sock = openBoundTcp(relayHost.trim(), relayPort, Math.max(1500, connectTimeoutMs), binder);
        boolean ok = false;
        try {
            sock.setTcpNoDelay(true);
            sock.setKeepAlive(true);
            try { sock.setReceiveBufferSize(512 * 1024); sock.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
            sock.setSoTimeout(Math.max(8000, connectTimeoutMs + 4000));
            OutputStream out = sock.getOutputStream();
            DataInputStream in = new DataInputStream(sock.getInputStream());

            ByteArrayOutputStream bos = new ByteArrayOutputStream(41 + idBytes.length);
            byte[] hdr = new byte[6];
            writeBe32(hdr, 0, MAGIC_ORLY);
            hdr[4] = (byte) VERSION_V2;
            hdr[5] = (byte) CMD_DIAL_AGENT;
            bos.write(hdr);
            bos.write(sha256TokenHash(token));
            bos.write(idBytes.length & 0xFF);
            bos.write(idBytes);
            bos.write((targetPort >>> 8) & 0xFF);
            bos.write(targetPort & 0xFF);
            out.write(bos.toByteArray());
            out.flush();

            int reply = in.readInt();
            if (reply != REPLY_OK) {
                throw new IOException("Relay v2 không nối được agent " + agentId + ":" + targetPort);
            }
            sock.setSoTimeout(0);
            ok = true;
            return sock;
        } finally {
            if (!ok) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
    }

    /**
     * Requests ephemeral UDP forwarding ports on the Desktop Relay:
     *   - targetIp -> Desktop relayVideoPort -> controller:localVideoPort
     *   - targetIp <-> Desktop relayAudioPort <-> controller:localAudioPort (audio down + mic up)
     * Keeps the TCP control socket alive for the duration of the bridge; closing the session
     * immediately tears down both UDP sockets on the Desktop Relay.
     */
    public static UdpBridgeSession openUdpBridge(
            String relayHost,
            int relayPort,
            String targetIp,
            int localVideoPort,
            int localAudioPort,
            int timeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        if (relayHost == null || relayHost.isEmpty() || relayPort <= 0 || relayPort > 65535) {
            throw new IOException("Relay host/port không hợp lệ");
        }
        if (targetIp == null || targetIp.isEmpty()) {
            throw new IOException("Thiếu targetIp cho UDP relay bridge");
        }
        boolean invalidVid = localVideoPort < 0 || localVideoPort > 65535 || (localVideoPort != 0 && localVideoPort < 1024);
        boolean invalidAud = localAudioPort < 0 || localAudioPort > 65535 || (localAudioPort != 0 && localAudioPort < 1024);
        if ((localVideoPort == 0 && localAudioPort == 0) || invalidVid || invalidAud) {
            throw new IOException("UDP local ports không hợp lệ: video=" + localVideoPort + " audio=" + localAudioPort);
        }

        Socket sock = openBoundTcp(relayHost, relayPort, Math.max(2000, timeoutMs), binder);
        boolean ok = false;
        try {
            sock.setTcpNoDelay(true);
            sock.setKeepAlive(true);
            sock.setSoTimeout(Math.max(4000, timeoutMs));
            OutputStream out = sock.getOutputStream();
            DataInputStream in = new DataInputStream(sock.getInputStream());

            byte[] tBytes = targetIp.getBytes(StandardCharsets.UTF_8);
            if (tBytes.length == 0 || tBytes.length > 64) {
                throw new IOException("Target IP độ dài không hợp lệ");
            }
            byte[] req = new byte[11 + tBytes.length];
            int idx = 0;
            writeBe32(req, idx, MAGIC_ORLY); idx += 4;
            req[idx++] = (byte) VERSION;
            req[idx++] = (byte) CMD_UDP_BRIDGE;
            req[idx++] = (byte) ((localVideoPort >>> 8) & 0xFF);
            req[idx++] = (byte) (localVideoPort & 0xFF);
            req[idx++] = (byte) ((localAudioPort >>> 8) & 0xFF);
            req[idx++] = (byte) (localAudioPort & 0xFF);
            req[idx++] = (byte) tBytes.length;
            System.arraycopy(tBytes, 0, req, idx, tBytes.length);
            out.write(req);
            out.flush();

            int reply = in.readInt();
            if (reply != REPLY_OK) {
                throw new IOException("Desktop Relay không mở được UDP bridge cho " + targetIp);
            }
            int ipLen = in.readUnsignedByte();
            String boundRelayIp = relayHost;
            if (ipLen > 0 && ipLen <= 64) {
                byte[] rb = new byte[ipLen];
                in.readFully(rb);
                String decoded = new String(rb, StandardCharsets.UTF_8).trim();
                if (!decoded.isEmpty()) boundRelayIp = decoded;
            } else if (ipLen > 64) {
                throw new IOException("Relay IP độ dài không hợp lệ: " + ipLen);
            }
            int relayVideoPort = in.readUnsignedShort();
            int relayAudioPort = in.readUnsignedShort();
            sock.setSoTimeout(0);
            ok = true;
            return new UdpBridgeSession(boundRelayIp, relayPort, relayVideoPort, relayAudioPort, sock);
        } finally {
            if (!ok) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
    }

    private static Socket openBoundTcp(String host, int port, int timeoutMs, NetworkSocketBinder binder) throws IOException {
        Socket sock = (binder != null) ? binder.createBoundSocketForTarget(host) : new Socket();
        try {
            sock.connect(new InetSocketAddress(host, port), timeoutMs);
            return sock;
        } catch (IOException first) {
            try { sock.close(); } catch (Throwable ignored) {}
            if (binder != null) {
                Socket fb = new Socket();
                try {
                    fb.connect(new InetSocketAddress(host, port), timeoutMs);
                    return fb;
                } catch (IOException second) {
                    try { fb.close(); } catch (Throwable ignored) {}
                    throw first;
                }
            }
            throw first;
        }
    }

    private static void writeBe32(byte[] dst, int off, int v) {
        dst[off] = (byte) ((v >>> 24) & 0xFF);
        dst[off + 1] = (byte) ((v >>> 16) & 0xFF);
        dst[off + 2] = (byte) ((v >>> 8) & 0xFF);
        dst[off + 3] = (byte) (v & 0xFF);
    }
}
