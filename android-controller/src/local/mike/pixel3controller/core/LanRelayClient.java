package local.mike.pixel3controller.core;

import java.io.Closeable;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;

/**
 * Pure-Java client for the Desktop ORLY v1 LAN Relay Bridge (default TCP :5571).
 *
 * Allows Android controllers behind asymmetric AP/Mesh isolation (where AP drops
 * STA-to-STA return traffic, e.g., Pixel 3 XL -> Pixel Fold, while Desktop <-> Phone works)
 * to probe devices, tunnel ADB/Continuity TCP streams, and receive UDP video/audio+mic
 * streams transparently through a discovered Desktop peer.
 *
 * No android.* imports allowed in core/.
 */
public final class LanRelayClient {
    public static final int DEFAULT_RELAY_PORT = 5571;

    private static final int MAGIC_ORLY = 0x4F524C59; // "ORLY"
    private static final int VERSION = 1;
    private static final int CMD_PING_TARGET = 1;
    private static final int CMD_TCP_TUNNEL = 2;
    private static final int CMD_UDP_BRIDGE = 3;

    private static final int REPLY_OK = 0x524F4B31;   // "ROK1"

    private LanRelayClient() {}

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
            sock.setTcpNoDelay(true);
            sock.setKeepAlive(true);
            sock.setSoTimeout(Math.max(4000, connectTimeoutMs + 2000));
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
                throw new IOException("Desktop Relay từ chối kết nối tới " + targetIp + ":" + targetPort);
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
