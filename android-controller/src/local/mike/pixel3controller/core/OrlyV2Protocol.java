package local.mike.pixel3controller.core;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Pure-Java wire codec for ORLY v1 (local Wi-Fi Aware bridge) and ORLY v2 (Outbound Reverse Relay).
 * Byte-for-bit compatible with desktop-rust (`lan_relay.rs`), desktop-macos-swift (`LanRelayServer.swift`),
 * and android-controller (`LanRelayClient.java`).
 *
 * ZERO android.* imports so host JVM unit tests execute directly.
 */
public final class OrlyV2Protocol {
    public static final int MAGIC_ORLY = 0x4F524C59; // "ORLY"
    public static final int VERSION_V1 = 1;
    public static final int VERSION_V2 = 2;

    public static final int REPLY_OK = 0x524F4B31;   // "ROK1"
    public static final int REPLY_ERR = 0x52455252;  // "RERR"

    public static final int CMD_PING_TARGET = 1;
    public static final int CMD_TCP_TUNNEL = 2;
    public static final int CMD_UDP_BRIDGE = 3;
    public static final int CMD_REGISTER_AGENT = 4;
    public static final int CMD_LIST_AGENTS = 5;
    public static final int CMD_DIAL_AGENT = 6;
    public static final int CMD_ACCEPT_STREAM = 7;

    public static final int AGENT_KEEPALIVE = 0x00;
    public static final int AGENT_OPEN_STREAM = 0x01;

    private static final AtomicInteger spliceSeq = new AtomicInteger(1);

    private OrlyV2Protocol() {}

    public static final class OpenStreamRequest {
        public final long sessionId;
        public final int targetPort;

        public OpenStreamRequest(long sessionId, int targetPort) {
            this.sessionId = sessionId;
            this.targetPort = targetPort;
        }
    }

    public static final class V1Request {
        public final int cmd;
        public final String targetIp;
        public final int targetPort;
        public final int timeoutMs;

        public V1Request(int cmd, String targetIp, int targetPort, int timeoutMs) {
            this.cmd = cmd;
            this.targetIp = targetIp;
            this.targetPort = targetPort;
            this.timeoutMs = timeoutMs;
        }
    }

    /**
     * Computes 32-byte ORLY v2 authentication token digest:
     * all-zero [32] if token is null/blank, else SHA-256("orly-v2-auth:" || token.trim()).
     */
    public static byte[] tokenHash(String token) {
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

    public static byte[] buildRegisterAgentPacket(
            byte[] tokenHash,
            String deviceId,
            String name,
            int adbPort,
            int pxdrPort
    ) {
        byte[] th = normalizeTokenHash(tokenHash);
        byte[] idBytes = utf8Bounded(deviceId, 64);
        if (idBytes.length == 0) {
            throw new IllegalArgumentException("deviceId must not be empty");
        }
        byte[] nameBytes = utf8Bounded(name, 64);

        int safeAdb = clampPort(adbPort);
        int safePxdr = clampPort(pxdrPort);

        ByteArrayOutputStream bos = new ByteArrayOutputStream(44 + idBytes.length + nameBytes.length);
        byte[] header = new byte[6];
        PxdrProtocol.putIntBE(header, 0, MAGIC_ORLY);
        header[4] = (byte) VERSION_V2;
        header[5] = (byte) CMD_REGISTER_AGENT;
        bos.write(header, 0, 6);
        bos.write(th, 0, 32);
        bos.write(idBytes.length & 0xFF);
        bos.write(idBytes, 0, idBytes.length);
        bos.write(nameBytes.length & 0xFF);
        if (nameBytes.length > 0) {
            bos.write(nameBytes, 0, nameBytes.length);
        }
        bos.write((safeAdb >>> 8) & 0xFF);
        bos.write(safeAdb & 0xFF);
        bos.write((safePxdr >>> 8) & 0xFF);
        bos.write(safePxdr & 0xFF);
        return bos.toByteArray();
    }

    public static byte[] buildAcceptStreamPacket(byte[] tokenHash, long sessionId) {
        byte[] th = normalizeTokenHash(tokenHash);
        byte[] pkt = new byte[46];
        PxdrProtocol.putIntBE(pkt, 0, MAGIC_ORLY);
        pkt[4] = (byte) VERSION_V2;
        pkt[5] = (byte) CMD_ACCEPT_STREAM;
        System.arraycopy(th, 0, pkt, 6, 32);
        PxdrProtocol.putLongBE(pkt, 38, sessionId);
        return pkt;
    }

    public static OpenStreamRequest parseOpenStreamPayload(byte[] tenBytes) {
        if (tenBytes == null || tenBytes.length < 10) {
            throw new IllegalArgumentException("ORLY v2 open-stream payload requires 10 bytes");
        }
        long sessionId = PxdrProtocol.getLongBE(tenBytes, 0);
        int targetPort = ((tenBytes[8] & 0xFF) << 8) | (tenBytes[9] & 0xFF);
        return new OpenStreamRequest(sessionId, targetPort);
    }

    public static V1Request readV1Request(InputStream in) throws IOException {
        byte[] hdr = new byte[6];
        PxdrProtocol.readExact(in, hdr, 0, 6);
        int magic = PxdrProtocol.getIntBE(hdr, 0);
        int ver = hdr[4] & 0xFF;
        int cmd = hdr[5] & 0xFF;
        if (magic != MAGIC_ORLY || ver != VERSION_V1) {
            throw new IOException("Unsupported ORLY v1 header magic=0x"
                    + Integer.toHexString(magic) + " ver=" + ver);
        }
        if (cmd != CMD_PING_TARGET && cmd != CMD_TCP_TUNNEL) {
            throw new IOException("Unsupported ORLY v1 cmd=" + cmd);
        }
        int ipLen = in.read();
        if (ipLen <= 0 || ipLen > 64) {
            throw new IOException("Invalid target IP length: " + ipLen);
        }
        byte[] ipBytes = new byte[ipLen];
        PxdrProtocol.readExact(in, ipBytes, 0, ipLen);
        String targetIp = new String(ipBytes, StandardCharsets.UTF_8).trim();

        byte[] pRaw = new byte[2];
        PxdrProtocol.readExact(in, pRaw, 0, 2);
        int targetPort = ((pRaw[0] & 0xFF) << 8) | (pRaw[1] & 0xFF);

        int timeoutMs = 1500;
        if (cmd == CMD_PING_TARGET) {
            byte[] tRaw = new byte[2];
            PxdrProtocol.readExact(in, tRaw, 0, 2);
            int parsedTmo = ((tRaw[0] & 0xFF) << 8) | (tRaw[1] & 0xFF);
            timeoutMs = Math.max(200, Math.min(5000, parsedTmo));
        }
        return new V1Request(cmd, targetIp, targetPort, timeoutMs);
    }

    public static void writeReply(OutputStream out, int code) throws IOException {
        byte[] rep = new byte[4];
        PxdrProtocol.putIntBE(rep, 0, code);
        out.write(rep);
        out.flush();
    }

    public static boolean isPortWhitelisted(int targetPort, int adbPort, int pxdrPort) {
        if (targetPort < 1024 || targetPort > 65535) {
            return false;
        }
        return (adbPort > 0 && targetPort == adbPort)
                || (pxdrPort > 0 && targetPort == pxdrPort);
    }

    public static void spliceBidirectional(Socket a, Socket b) {
        if (a == null || b == null) {
            closeQuietly(a);
            closeQuietly(b);
            return;
        }
        final int seq = spliceSeq.getAndIncrement();
        Thread pump = new Thread(() -> copyLoop(a, b), "orly-splice-" + seq);
        pump.setDaemon(true);
        pump.start();
        copyLoop(b, a);
        try {
            pump.join(500L);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
        closeQuietly(a);
        closeQuietly(b);
    }

    private static void copyLoop(Socket src, Socket dst) {
        byte[] buf = new byte[32 * 1024];
        try {
            InputStream in = src.getInputStream();
            OutputStream out = dst.getOutputStream();
            int n;
            while ((n = in.read(buf)) != -1) {
                if (n > 0) {
                    out.write(buf, 0, n);
                    out.flush();
                }
            }
        } catch (Throwable ignored) {
        } finally {
            try { dst.shutdownOutput(); } catch (Throwable ignored) {}
            try { src.shutdownInput(); } catch (Throwable ignored) {}
        }
    }

    private static void closeQuietly(Socket s) {
        if (s != null) {
            try { s.close(); } catch (Throwable ignored) {}
        }
    }

    private static byte[] normalizeTokenHash(byte[] th) {
        if (th == null || th.length == 0) {
            return new byte[32];
        }
        if (th.length == 32) {
            return th;
        }
        return Arrays.copyOf(th, 32);
    }

    private static byte[] utf8Bounded(String s, int maxBytes) {
        if (s == null || s.isEmpty() || maxBytes <= 0) {
            return new byte[0];
        }
        byte[] raw = s.getBytes(StandardCharsets.UTF_8);
        if (raw.length <= maxBytes) {
            return raw;
        }
        int end = maxBytes;
        while (end > 0 && (raw[end] & 0xC0) == 0x80) {
            end--;
        }
        return Arrays.copyOf(raw, end);
    }

    private static int clampPort(int port) {
        return (port > 0 && port <= 65535) ? port : 0;
    }
}
