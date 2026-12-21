package local.mike.pixel3controller.core;

import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;

/**
 * Pure-Java ADB Wireless Debugging Pairing client (Android 11–16) implementing TLS 1.3 +
 * RFC 5705 keying material export + BoringSSL Edwards25519 SPAKE2 + AES-128-GCM {@code PeerInfo}
 * RSA public key exchange.
 *
 * <p>Uses {@link TlsKeyExporter} so Android 12+ delegates cleanly to the public
 * {@code android.net.ssl.SSLSockets.exportKeyingMaterial} API while host JVM unit tests supply a
 * deterministic mock exporter.
 */
public final class AdbPairingClient {
    // AOSP packages/modules/adb/pairing_connection/pairing_connection.cpp: sizeof("adb-label") = 10 (incl. NUL)
    public static final String ADB_EXPORT_LABEL = "adb-label\u0000";
    public static final int ADB_EXPORT_LEN = 64;
    public static final int DEFAULT_TIMEOUT_MS = 15_000;

    public interface TlsKeyExporter {
        byte[] exportKeyingMaterial(SSLSocket socket, String label, byte[] context, int length)
                throws IOException;
    }

    public static final class PairingResult {
        public final String peerGuid;
        public final String host;
        public final int port;

        public PairingResult(String peerGuid, String host, int port) {
            this.peerGuid = (peerGuid == null) ? "" : peerGuid;
            this.host = (host == null) ? "" : host;
            this.port = port;
        }
    }

    private AdbPairingClient() {}

    /**
     * Pairs with an Android Wireless Debugging {@code _adb-tls-pairing._tcp} server.
     *
     * <p>Security invariants:
     * <ul>
     *   <li>Enforces TLS 1.3 strictly (rejects TLS 1.2 downgrade).</li>
     *   <li>Concatenates {@code password || exported_key[0..64]} (never reversed).</li>
     *   <li>Enforces {@code PairingPacketHeader.payloadLen <= 16384} prior to allocation.</li>
     *   <li>Wipes password, exported key, combined SPAKE2 secret, shared key, and AES key in {@code finally}.</li>
     *   <li>Never logs {@code pairingCode}.</li>
     * </ul>
     */
    public static PairingResult pair(
            String host,
            int port,
            String pairingCode,
            AdbCrypto crypto,
            TlsKeyExporter exporter,
            NetworkSocketBinder binder,
            int timeoutMs
    ) throws IOException, GeneralSecurityException {
        return pair(host, port, pairingCode, "omni-cute-android", crypto, exporter, binder, timeoutMs);
    }

    public static PairingResult pair(
            String host,
            int port,
            String pairingCode,
            String keyLabel,
            AdbCrypto crypto,
            TlsKeyExporter exporter,
            NetworkSocketBinder binder,
            int timeoutMs
    ) throws IOException, GeneralSecurityException {
        if (host == null || host.trim().isEmpty() || port <= 0 || port > 65535) {
            throw new IllegalArgumentException("Invalid pairing target: " + host + ":" + port);
        }
        if (pairingCode == null || pairingCode.trim().isEmpty()) {
            throw new IllegalArgumentException("Pairing code must not be empty");
        }
        if (crypto == null) {
            throw new IllegalArgumentException("AdbCrypto must not be null");
        }
        if (exporter == null) {
            throw new IllegalArgumentException("TlsKeyExporter must not be null");
        }

        final String cleanHost = host.trim();
        final int effTimeout = Math.max(500, timeoutMs > 0 ? timeoutMs : DEFAULT_TIMEOUT_MS);
        final long deadlineMs = System.currentTimeMillis() + effTimeout;

        byte[] pwBytes = null;
        byte[] exported = null;
        byte[] combined = null;
        byte[] sharedKey = null;
        byte[] localPeerInfo = null;
        byte[] remotePeerPlain = null;
        SSLSocket sslSock = null;
        Socket rawSock = null;
        AdbSpake2 spake = null;
        AdbSpake2.PairingCipher cipher = null;

        try {
            rawSock = openBoundSocket(cleanHost, port, remainingMs(deadlineMs), binder);
            rawSock.setSoTimeout(remainingMs(deadlineMs));

            SSLContext sslCtx = AdbX509Cert.createAdbTls13Context(crypto);
            SSLSocketFactory factory = sslCtx.getSocketFactory();
            sslSock = (SSLSocket) factory.createSocket(rawSock, cleanHost, port, true);
            sslSock.setUseClientMode(true);
            sslSock.setEnabledProtocols(new String[]{"TLSv1.3"});
            sslSock.setSoTimeout(remainingMs(deadlineMs));
            sslSock.startHandshake();

            String negotiatedProto = sslSock.getSession().getProtocol();
            if (!"TLSv1.3".equals(negotiatedProto)) {
                throw new IOException("ADB pairing requires TLSv1.3, negotiated: " + negotiatedProto);
            }

            exported = exporter.exportKeyingMaterial(sslSock, ADB_EXPORT_LABEL, null, ADB_EXPORT_LEN);
            if (exported == null || exported.length != ADB_EXPORT_LEN) {
                throw new IOException("TLS exporter failed to return " + ADB_EXPORT_LEN + " bytes");
            }

            pwBytes = pairingCode.trim().getBytes(StandardCharsets.UTF_8);
            // Critical AOSP invariant: password || exported_key[0..64] (NOT reversed)
            combined = new byte[pwBytes.length + exported.length];
            System.arraycopy(pwBytes, 0, combined, 0, pwBytes.length);
            System.arraycopy(exported, 0, combined, pwBytes.length, exported.length);

            InputStream in = sslSock.getInputStream();
            OutputStream out = sslSock.getOutputStream();

            spake = AdbSpake2.forAdbClient();
            byte[] ourSpakeMsg = spake.generateMessage(combined);
            AdbSpake2.writePacket(out, AdbSpake2.PACKET_TYPE_SPAKE2_MSG, ourSpakeMsg);

            AdbSpake2.PairingPacketHeader srvMsgHdr = readHeaderWithDeadline(sslSock, in, deadlineMs);
            if (srvMsgHdr.type != AdbSpake2.PACKET_TYPE_SPAKE2_MSG) {
                throw new IOException("Expected SPAKE2_MSG packet, got type=" + srvMsgHdr.type);
            }
            if (srvMsgHdr.payloadLen != AdbSpake2.MSG_SIZE) {
                throw new IOException("Expected 32-byte SPAKE2_MSG payload, got " + srvMsgHdr.payloadLen);
            }
            byte[] srvSpakeMsg = readPayloadWithDeadline(sslSock, in, srvMsgHdr, deadlineMs);
            sharedKey = spake.processMessage(srvSpakeMsg);

            cipher = new AdbSpake2.PairingCipher(sharedKey);

            byte[] pubKeyPayload = crypto.encodeAdbPublicKeyPayload(
                    (keyLabel == null || keyLabel.trim().isEmpty()) ? "omni-cute-android" : keyLabel.trim());
            localPeerInfo = AdbSpake2.PeerInfo.encodeRsaPublicKey(pubKeyPayload);
            byte[] encPeerInfo = cipher.encrypt(localPeerInfo);
            AdbSpake2.writePacket(out, AdbSpake2.PACKET_TYPE_PEER_INFO, encPeerInfo);

            AdbSpake2.PairingPacketHeader srvPeerHdr = readHeaderWithDeadline(sslSock, in, deadlineMs);
            if (srvPeerHdr.type != AdbSpake2.PACKET_TYPE_PEER_INFO) {
                throw new IOException("Expected PEER_INFO packet, got type=" + srvPeerHdr.type);
            }
            byte[] srvEncPeer = readPayloadWithDeadline(sslSock, in, srvPeerHdr, deadlineMs);
            try {
                remotePeerPlain = cipher.decrypt(srvEncPeer);
            } catch (GeneralSecurityException badTag) {
                throw new GeneralSecurityException(
                        "Xác thực ghép nối thất bại (sai mã ghép nối 6 chữ số hoặc QR đã hết hạn)", badTag);
            }

            AdbSpake2.PeerInfo peerInfo = AdbSpake2.PeerInfo.decode(remotePeerPlain);
            if (peerInfo.type != AdbSpake2.PEER_INFO_TYPE_DEVICE_GUID) {
                throw new IOException("Unexpected server PeerInfo type: " + peerInfo.type);
            }
            return new PairingResult(peerInfo.value, cleanHost, port);
        } finally {
            AdbSpake2.wipe(pwBytes);
            AdbSpake2.wipe(exported);
            AdbSpake2.wipe(combined);
            AdbSpake2.wipe(sharedKey);
            AdbSpake2.wipe(localPeerInfo);
            AdbSpake2.wipe(remotePeerPlain);
            if (spake != null) {
                spake.close();
            }
            if (cipher != null) {
                cipher.close();
            }
            if (sslSock != null) {
                try { sslSock.close(); } catch (IOException ignored) {}
            } else if (rawSock != null) {
                try { rawSock.close(); } catch (IOException ignored) {}
            }
        }
    }

    private static int remainingMs(long deadlineMs) throws SocketTimeoutException {
        long rem = deadlineMs - System.currentTimeMillis();
        if (rem <= 0L) {
            throw new SocketTimeoutException("ADB pairing wall-clock deadline exceeded");
        }
        return (int) Math.min(Integer.MAX_VALUE, rem);
    }

    private static AdbSpake2.PairingPacketHeader readHeaderWithDeadline(
            SSLSocket sock,
            InputStream in,
            long deadlineMs
    ) throws IOException {
        byte[] hdrBuf = new byte[AdbSpake2.HEADER_SIZE];
        readExactWithDeadline(sock, in, hdrBuf, 0, AdbSpake2.HEADER_SIZE, deadlineMs);
        return AdbSpake2.PairingPacketHeader.decode(hdrBuf);
    }

    private static byte[] readPayloadWithDeadline(
            SSLSocket sock,
            InputStream in,
            AdbSpake2.PairingPacketHeader hdr,
            long deadlineMs
    ) throws IOException {
        if (hdr == null || hdr.payloadLen <= 0 || hdr.payloadLen > AdbSpake2.MAX_PAYLOAD_SIZE) {
            throw new IOException("Invalid PairingPacketHeader for payload read");
        }
        byte[] buf = new byte[hdr.payloadLen];
        readExactWithDeadline(sock, in, buf, 0, hdr.payloadLen, deadlineMs);
        return buf;
    }

    private static void readExactWithDeadline(
            SSLSocket sock,
            InputStream in,
            byte[] dst,
            int off,
            int len,
            long deadlineMs
    ) throws IOException {
        int got = 0;
        while (got < len) {
            sock.setSoTimeout(remainingMs(deadlineMs));
            int n = in.read(dst, off + got, len - got);
            if (n < 0) {
                throw new EOFException("ADB pairing EOF after " + got + "/" + len + " bytes");
            }
            got += n;
        }
    }

    private static Socket openBoundSocket(
            String host,
            int port,
            int timeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        Socket sock = (binder != null) ? binder.createBoundSocketForTarget(host) : new Socket();
        AdbTcpClient.configureLowLatencySocket(sock);
        try {
            sock.connect(new InetSocketAddress(host, port), timeoutMs);
            return sock;
        } catch (IOException boundErr) {
            try { sock.close(); } catch (IOException ignored) {}
            if (binder == null) {
                throw boundErr;
            }
            Socket fb = new Socket();
            AdbTcpClient.configureLowLatencySocket(fb);
            try {
                fb.connect(new InetSocketAddress(host, port), timeoutMs);
                return fb;
            } catch (IOException fallbackErr) {
                try { fb.close(); } catch (IOException ignored) {}
                if (binder.isLastBindBlockedByVpn()) {
                    throw new IOException("Không kết nối được cổng ghép nối " + host + ":" + port
                            + " (VPN chặn bind Wi-Fi: " + binder.getLastBindError() + ")", fallbackErr);
                }
                throw fallbackErr;
            }
        }
    }
}
