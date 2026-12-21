package local.mike.pixel3controller.core;

import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Pure-Java multiplexed ADB over TCP client supporting RSA auth, ADB sync file push,
 * shell execution, and localabstract socket streams.
 */
public final class AdbTcpClient implements Closeable {
    public static final int A_SYNC = 0x434e5953;
    public static final int A_CNXN = 0x4e584e43;
    public static final int A_OPEN = 0x4e45504f;
    public static final int A_OKAY = 0x59414b4f;
    public static final int A_CLSE = 0x45534c43;
    public static final int A_WRTE = 0x45545257;
    public static final int A_AUTH = 0x48545541;
    public static final int A_STLS = 0x534c5453;

    public static final int AUTH_TOKEN = 1;
    public static final int AUTH_SIGNATURE = 2;
    public static final int AUTH_RSAPUBLICKEY = 3;

    public static final int CONNECT_VERSION = 0x01000000;
    public static final int STLS_VERSION = 0x01000000;
    public static final int DEFAULT_MAXDATA = 256 * 1024;
    public static final int MAX_PACKET_PAYLOAD = 1024 * 1024;
    private static final int SYNC_CHUNK_MAX = 16 * 1024;
    private static final byte[] EOF_MARKER = new byte[0];

    public interface AuthStatusListener {
        void onWaitingForDeviceAuthorization();
    }

    public static final class HandshakeProbeResult {
        public final int firstCmd;
        public final int arg0;
        public final int payloadLen;
        public final String banner;

        HandshakeProbeResult(int firstCmd, int arg0, int payloadLen, String banner) {
            this.firstCmd = firstCmd;
            this.arg0 = arg0;
            this.payloadLen = payloadLen;
            this.banner = banner;
        }
    }

    public static final class RemoteFile {
        public final String name;
        public final int mode;
        public final int size;
        public final int mtime;
        public final boolean isDir;

        public RemoteFile(String name, int mode, int size, int mtime) {
            this.name = name;
            this.mode = mode;
            this.size = size;
            this.mtime = mtime;
            this.isDir = (mode & 0xF000) == 0x4000;
        }
    }

    private static final class AdbPacket {
        final int cmd;
        final int arg0;
        final int arg1;
        final byte[] data;

        AdbPacket(int cmd, int arg0, int arg1, byte[] data) {
            this.cmd = cmd;
            this.arg0 = arg0;
            this.arg1 = arg1;
            this.data = data;
        }
    }

    public final class AdbStream implements Closeable {
        public final int localId;
        private volatile int remoteId = 0;
        private boolean openDone = false;
        private boolean canWrite = false;
        private volatile boolean closed = false;
        private final Object stateLock = new Object();
        private final LinkedBlockingQueue<byte[]> rxQueue = new LinkedBlockingQueue<>();
        private byte[] curChunk = null;
        private int curOffset = 0;

        AdbStream(int localId) {
            this.localId = localId;
        }

        void onOkay(int remoteStreamId) {
            synchronized (stateLock) {
                this.remoteId = remoteStreamId;
                this.openDone = true;
                this.canWrite = true;
                stateLock.notifyAll();
            }
        }

        void onWriteReceived(byte[] payload) {
            if (payload != null && payload.length > 0 && !closed) {
                rxQueue.offer(payload);
            }
        }

        void onRemoteClosed() {
            synchronized (stateLock) {
                this.closed = true;
                this.openDone = true;
                stateLock.notifyAll();
            }
            rxQueue.offer(EOF_MARKER);
        }

        public int queuedPackets() {
            return rxQueue.size();
        }

        boolean waitForOpen(long timeoutMs) throws IOException {
            long deadline = System.currentTimeMillis() + timeoutMs;
            synchronized (stateLock) {
                while (!openDone && !closed && !AdbTcpClient.this.closed.get()) {
                    long rem = deadline - System.currentTimeMillis();
                    if (rem <= 0) {
                        throw new IOException("ADB stream open timeout");
                    }
                    try {
                        stateLock.wait(rem);
                    } catch (InterruptedException e) {
                        Thread.currentThread().interrupt();
                        throw new IOException("Interrupted opening ADB stream", e);
                    }
                }
                return remoteId != 0 && !AdbTcpClient.this.closed.get();
            }
        }

        public void write(byte[] buf) throws IOException {
            write(buf, 0, buf.length);
        }

        public void write(byte[] buf, int off, int len) throws IOException {
            int pos = off;
            int end = off + len;
            while (pos < end) {
                int rid;
                synchronized (stateLock) {
                    while (!canWrite && !closed && !AdbTcpClient.this.closed.get()) {
                        try {
                            stateLock.wait(250L);
                        } catch (InterruptedException e) {
                            Thread.currentThread().interrupt();
                            throw new IOException("Interrupted waiting ADB flow control", e);
                        }
                    }
                    if (closed || AdbTcpClient.this.closed.get() || remoteId == 0) {
                        throw new IOException("ADB stream closed during write");
                    }
                    canWrite = false;
                    rid = remoteId;
                }
                int take = Math.min(maxPayload, end - pos);
                byte[] chunk = new byte[take];
                System.arraycopy(buf, pos, chunk, 0, take);
                sendPacket(A_WRTE, localId, rid, chunk);
                pos += take;
            }
        }

        public int readBytes(byte[] dst, int off, int len) throws IOException {
            if (len <= 0) return 0;
            while (curChunk == null || curOffset >= curChunk.length) {
                byte[] next;
                try {
                    next = rxQueue.poll(500L, TimeUnit.MILLISECONDS);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    throw new IOException("Interrupted reading ADB stream", e);
                }
                if (next == null) {
                    if (closed || AdbTcpClient.this.closed.get()) {
                        return -1;
                    }
                    continue;
                }
                if (next == EOF_MARKER) {
                    return -1;
                }
                curChunk = next;
                curOffset = 0;
            }
            int avail = curChunk.length - curOffset;
            int take = Math.min(avail, len);
            System.arraycopy(curChunk, curOffset, dst, off, take);
            curOffset += take;
            return take;
        }

        public void readFully(byte[] dst, int off, int len) throws IOException {
            int got = 0;
            while (got < len) {
                int n = readBytes(dst, off + got, len - got);
                if (n < 0) {
                    throw new EOFException("ADB stream EOF after " + got + "/" + len + " bytes");
                }
                got += n;
            }
        }

        public int readIntBE() throws IOException {
            byte[] b = new byte[4];
            readFully(b, 0, 4);
            return ((b[0] & 0xFF) << 24)
                    | ((b[1] & 0xFF) << 16)
                    | ((b[2] & 0xFF) << 8)
                    | (b[3] & 0xFF);
        }

        public int readIntLE() throws IOException {
            byte[] b = new byte[4];
            readFully(b, 0, 4);
            return (b[0] & 0xFF)
                    | ((b[1] & 0xFF) << 8)
                    | ((b[2] & 0xFF) << 16)
                    | ((b[3] & 0xFF) << 24);
        }

        @Override
        public void close() {
            boolean sendClose;
            int rid;
            synchronized (stateLock) {
                sendClose = !closed;
                closed = true;
                openDone = true;
                rid = remoteId;
                stateLock.notifyAll();
            }
            streams.remove(localId);
            rxQueue.offer(EOF_MARKER);
            if (sendClose && rid != 0 && !AdbTcpClient.this.closed.get()) {
                try {
                    sendPacket(A_CLSE, localId, rid, null);
                } catch (IOException ignored) {}
            }
        }
    }

    private final Socket socket;
    private final InputStream in;
    private final OutputStream out;
    private final Object writeLock = new Object();
    private final AtomicInteger nextLocalId = new AtomicInteger(1);
    private final Map<Integer, AdbStream> streams = new ConcurrentHashMap<>();
    private final AtomicBoolean closed = new AtomicBoolean(false);
    private final int maxPayload;
    private final String deviceBanner;
    private final boolean tlsUpgraded;

    private AdbTcpClient(Socket socket, InputStream in, OutputStream out, int maxPayload, String banner, boolean tlsUpgraded) {
        this.socket = socket;
        this.in = in;
        this.out = out;
        this.maxPayload = maxPayload;
        this.deviceBanner = banner;
        this.tlsUpgraded = tlsUpgraded;
        Thread rxThread = new Thread(this::demuxLoop, "adb-rx");
        rxThread.setDaemon(true);
        rxThread.start();
    }

    public String getDeviceBanner() {
        return deviceBanner;
    }

    public boolean isTlsUpgraded() {
        return tlsUpgraded;
    }

    public static HandshakeProbeResult probeAuthChallenge(String host, int port, int timeoutMs) throws IOException {
        return probeAuthChallenge(host, port, timeoutMs, null);
    }

    public static HandshakeProbeResult probeAuthChallenge(
            String host,
            int port,
            int timeoutMs,
            NetworkSocketBinder binder
    ) throws IOException {
        try (Socket sock = (binder != null) ? binder.createBoundSocketForTarget(host) : new Socket()) {
            sock.setTcpNoDelay(true);
            try { sock.setKeepAlive(true); } catch (Throwable ignored) {}
            sock.connect(new InetSocketAddress(host, port), timeoutMs);
            sock.setSoTimeout(timeoutMs);
            InputStream sockIn = new BufferedInputStream(sock.getInputStream());
            OutputStream sockOut = sock.getOutputStream();

            byte[] cnxn = "host::\0".getBytes(StandardCharsets.US_ASCII);
            writePacket(sockOut, A_CNXN, CONNECT_VERSION, DEFAULT_MAXDATA, cnxn);
            AdbPacket pkt = readPacket(sockIn);
            String banner = (pkt.cmd == A_CNXN && pkt.data.length > 0)
                    ? new String(pkt.data, StandardCharsets.UTF_8)
                    : "";
            return new HandshakeProbeResult(pkt.cmd, pkt.arg0, pkt.data.length, banner);
        }
    }

    public static AdbTcpClient connect(
            String host,
            int port,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener
    ) throws IOException, GeneralSecurityException {
        return connect(host, port, crypto, authTimeoutMs, listener, null);
    }

    public interface SocketConnector {
        Socket open() throws IOException;
    }

    public static AdbTcpClient connectWithSocketConnector(
            SocketConnector connector,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener
    ) throws IOException, GeneralSecurityException {
        return connectWithConnector(connector, crypto, authTimeoutMs, listener);
    }

    public static void configureLowLatencySocket(Socket sock) {
        if (sock == null) return;
        try { sock.setTcpNoDelay(true); } catch (Throwable ignored) {}
        try { sock.setKeepAlive(true); } catch (Throwable ignored) {}
        try { sock.setReceiveBufferSize(512 * 1024); } catch (Throwable ignored) {}
        try { sock.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
    }

    public static AdbTcpClient connectViaRelayAgent(
            String relayHost,
            int relayPort,
            String token,
            String agentId,
            int targetPort,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connectViaRelayAgent(relayHost, relayPort, token, agentId, targetPort, crypto, 7000, authTimeoutMs, listener, binder);
    }

    public static AdbTcpClient connectViaRelayAgent(
            String relayHost,
            int relayPort,
            String token,
            String agentId,
            int targetPort,
            AdbCrypto crypto,
            int connectTimeoutMs,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connectWithConnector(
                () -> LanRelayClient.openAgentTcpTunnel(
                        relayHost, relayPort, token, agentId, targetPort, connectTimeoutMs, binder),
                crypto,
                authTimeoutMs,
                listener
        );
    }

    public static AdbTcpClient connect(
            String host,
            int port,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connect(host, port, crypto, 6000, authTimeoutMs, listener, binder);
    }

    public static AdbTcpClient connect(
            String host,
            int port,
            AdbCrypto crypto,
            int connectTimeoutMs,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connectWithConnector(() -> {
            Socket sock = (binder != null) ? binder.createBoundSocketForTarget(host) : new Socket();
            configureLowLatencySocket(sock);
            try {
                sock.connect(new InetSocketAddress(host, port), connectTimeoutMs);
                return sock;
            } catch (IOException boundErr) {
                try { sock.close(); } catch (IOException ignored) {}
                if (binder == null) {
                    throw boundErr;
                }
                Socket fb = new Socket();
                configureLowLatencySocket(fb);
                try {
                    fb.connect(new InetSocketAddress(host, port), connectTimeoutMs);
                    return fb;
                } catch (IOException fallbackErr) {
                    try { fb.close(); } catch (IOException ignored) {}
                    if (binder.isLastBindBlockedByVpn()) {
                        String bErr = binder.getLastBindError();
                        throw new IOException("Không kết nối được " + host + ":" + port
                                + " (VPN chặn bind Wi-Fi: " + bErr + ")", fallbackErr);
                    }
                    throw fallbackErr;
                }
            }
        }, crypto, authTimeoutMs, listener);
    }

    public static AdbTcpClient connectViaRelay(
            String relayHost,
            int relayPort,
            String targetIp,
            int targetPort,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connectViaRelay(relayHost, relayPort, targetIp, targetPort, crypto, 6000, authTimeoutMs, listener, binder);
    }

    public static AdbTcpClient connectViaRelay(
            String relayHost,
            int relayPort,
            String targetIp,
            int targetPort,
            AdbCrypto crypto,
            int connectTimeoutMs,
            int authTimeoutMs,
            AuthStatusListener listener,
            NetworkSocketBinder binder
    ) throws IOException, GeneralSecurityException {
        return connectWithConnector(
                () -> LanRelayClient.openTcpTunnel(relayHost, relayPort, targetIp, targetPort, connectTimeoutMs, binder),
                crypto,
                authTimeoutMs,
                listener
        );
    }

    private static AdbTcpClient connectWithConnector(
            SocketConnector connector,
            AdbCrypto crypto,
            int authTimeoutMs,
            AuthStatusListener listener
    ) throws IOException, GeneralSecurityException {
        IOException lastEof = null;
        for (int attempt = 0; attempt < 2; attempt++) {
            Socket sock = connector.open();
            configureLowLatencySocket(sock);
            sock.setSoTimeout(authTimeoutMs);

            // Keep raw unbuffered stream during handshake so zero bytes are over-read before A_STLS TLS upgrade.
            InputStream sockIn = sock.getInputStream();
            OutputStream sockOut = sock.getOutputStream();

            byte[] cnxnData = "host::\0".getBytes(StandardCharsets.US_ASCII);
            boolean upgradedToTls = false;
            long handshakeDeadlineMs = System.currentTimeMillis() + Math.max(1000L, authTimeoutMs);
            try {
                writePacket(sockOut, A_CNXN, CONNECT_VERSION, DEFAULT_MAXDATA, cnxnData);

                int authTokenCount = 0;
                while (true) {
                    long remMs = handshakeDeadlineMs - System.currentTimeMillis();
                    if (remMs <= 0L) {
                        throw new IOException("ADB handshake timeout after " + authTimeoutMs + "ms");
                    }
                    sock.setSoTimeout((int) Math.min(Integer.MAX_VALUE, remMs));
                    AdbPacket pkt = readPacket(sockIn);
                    if (pkt.cmd == A_CNXN) {
                        sock.setSoTimeout(0);
                        int maxP = Math.min(DEFAULT_MAXDATA, Math.max(4096, pkt.arg1));
                        String banner = new String(pkt.data, StandardCharsets.UTF_8);
                        return new AdbTcpClient(
                                sock,
                                new BufferedInputStream(sockIn),
                                sockOut,
                                maxP,
                                banner,
                                upgradedToTls
                        );
                    }
                    if (pkt.cmd == A_STLS) {
                        if (upgradedToTls) {
                            throw new IOException("Unexpected duplicate A_STLS packet");
                        }
                        if (Integer.compareUnsigned(pkt.arg0, STLS_VERSION) < 0) {
                            throw new IOException("Unsupported ADB STLS version: 0x" + Integer.toHexString(pkt.arg0));
                        }
                        if (!AdbX509Cert.isTls13Available()) {
                            throw new IOException("ADB TLS 1.3 (STLS) requires TLSv1.3 support (Android 10+ / API 29+)");
                        }
                        writePacket(sockOut, A_STLS, STLS_VERSION, 0, null);

                        String peerHost = (sock.getInetAddress() != null)
                                ? sock.getInetAddress().getHostAddress()
                                : "localhost";
                        int peerPort = sock.getPort();
                        SSLContext sslCtx = AdbX509Cert.createAdbTls13Context(crypto);
                        SSLSocket sslSock = (SSLSocket) sslCtx.getSocketFactory()
                                .createSocket(sock, peerHost, peerPort, true);
                        sslSock.setUseClientMode(true);
                        sslSock.setEnabledProtocols(new String[]{"TLSv1.3"});
                        long tlsRem = handshakeDeadlineMs - System.currentTimeMillis();
                        if (tlsRem <= 0L) {
                            sslSock.close();
                            throw new IOException("ADB STLS handshake timeout");
                        }
                        sslSock.setSoTimeout((int) Math.min(Integer.MAX_VALUE, tlsRem));
                        sock = sslSock;
                        sslSock.startHandshake();
                        String negotiated = sslSock.getSession().getProtocol();
                        if (!"TLSv1.3".equals(negotiated)) {
                            throw new IOException("ADB STLS requires TLSv1.3, negotiated: " + negotiated);
                        }
                        sockIn = sslSock.getInputStream();
                        sockOut = sslSock.getOutputStream();
                        upgradedToTls = true;
                    } else if (pkt.cmd == A_AUTH && pkt.arg0 == AUTH_TOKEN) {
                        if (upgradedToTls) {
                            throw new IOException("Unexpected A_AUTH after A_STLS upgrade");
                        }
                        authTokenCount++;
                        if (authTokenCount == 1) {
                            byte[] sig = crypto.signToken(pkt.data);
                            writePacket(sockOut, A_AUTH, AUTH_SIGNATURE, 0, sig);
                        } else if (authTokenCount == 2) {
                            if (listener != null) {
                                listener.onWaitingForDeviceAuthorization();
                            }
                            byte[] pub = crypto.encodeAdbPublicKeyPayload("pixel3-controller");
                            writePacket(sockOut, A_AUTH, AUTH_RSAPUBLICKEY, 0, pub);
                        } else {
                            throw new IOException("Repeated ADB AUTH_TOKEN challenge after public key sent");
                        }
                    } else {
                        throw new IOException("Unexpected ADB handshake command: 0x" + Integer.toHexString(pkt.cmd));
                    }
                }
            } catch (EOFException eof) {
                try { sock.close(); } catch (IOException ignored) {}
                lastEof = eof;
                if (attempt == 0) {
                    try {
                        Thread.sleep(350L);
                    } catch (InterruptedException ie) {
                        Thread.currentThread().interrupt();
                        throw eof;
                    }
                    continue;
                }
                throw eof;
            } catch (IOException | GeneralSecurityException | RuntimeException err) {
                try { sock.close(); } catch (IOException ignored) {}
                throw err;
            }
        }
        throw (lastEof != null) ? lastEof : new EOFException("ADB handshake failed");
    }

    public AdbStream openStream(String destination, long timeoutMs) throws IOException {
        if (closed.get()) {
            throw new IOException("ADB client is closed");
        }
        int lid = nextLocalId.getAndIncrement();
        AdbStream stream = new AdbStream(lid);
        streams.put(lid, stream);
        byte[] destBytes = (destination + "\0").getBytes(StandardCharsets.UTF_8);
        try {
            sendPacket(A_OPEN, lid, 0, destBytes);
            if (!stream.waitForOpen(timeoutMs)) {
                streams.remove(lid);
                return null;
            }
            return stream;
        } catch (IOException e) {
            streams.remove(lid);
            stream.close();
            throw e;
        }
    }

    public String execShellCommand(String command, long timeoutMs) throws IOException {
        try (AdbStream stream = openStream("shell:" + command, timeoutMs)) {
            if (stream == null) {
                throw new IOException("Shell stream rejected: " + command);
            }
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            while ((n = stream.readBytes(buf, 0, buf.length)) != -1) {
                bos.write(buf, 0, n);
            }
            return new String(bos.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    /**
     * Switches remote {@code adbd} to persistent TCP port 5555 (used to bridge an ephemeral
     * Android 11–16 Wireless Debugging TLS session to `:5555`).
     */
    public String enableTcpip5555(long timeoutMs) throws IOException {
        try (AdbStream stream = openStream("tcpip:5555", timeoutMs)) {
            if (stream == null) {
                throw new IOException("ADB tcpip:5555 stream rejected");
            }
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            byte[] buf = new byte[1024];
            int n;
            while ((n = stream.readBytes(buf, 0, buf.length)) != -1) {
                bos.write(buf, 0, n);
                if (bos.size() >= 4096) break;
            }
            return new String(bos.toByteArray(), StandardCharsets.UTF_8).trim();
        }
    }

    public void pushFileSync(byte[] data, String remotePath, int unixMode) throws IOException {
        try (AdbStream stream = openStream("sync:", 6000L)) {
            if (stream == null) {
                throw new IOException("Cannot open ADB sync stream");
            }
            String spec = remotePath + "," + unixMode;
            byte[] specBytes = spec.getBytes(StandardCharsets.UTF_8);
            byte[] sendHdr = new byte[8 + specBytes.length];
            putSyncCmd(sendHdr, 0, 'S', 'E', 'N', 'D');
            putIntLE(sendHdr, 4, specBytes.length);
            System.arraycopy(specBytes, 0, sendHdr, 8, specBytes.length);
            stream.write(sendHdr);

            int pos = 0;
            byte[] dataHdr = new byte[8];
            putSyncCmd(dataHdr, 0, 'D', 'A', 'T', 'A');
            while (pos < data.length) {
                int chunk = Math.min(SYNC_CHUNK_MAX, data.length - pos);
                putIntLE(dataHdr, 4, chunk);
                byte[] pkt = new byte[8 + chunk];
                System.arraycopy(dataHdr, 0, pkt, 0, 8);
                System.arraycopy(data, pos, pkt, 8, chunk);
                stream.write(pkt);
                pos += chunk;
            }

            byte[] donePkt = new byte[8];
            putSyncCmd(donePkt, 0, 'D', 'O', 'N', 'E');
            putIntLE(donePkt, 4, (int) (System.currentTimeMillis() / 1000L));
            stream.write(donePkt);

            byte[] resp = new byte[8];
            stream.readFully(resp, 0, 8);
            String tag = new String(resp, 0, 4, StandardCharsets.US_ASCII);
            if ("FAIL".equals(tag)) {
                int msgLen = Math.min(1024, Math.max(0, getIntLE(resp, 4)));
                byte[] msgBytes = new byte[msgLen];
                if (msgLen > 0) {
                    stream.readFully(msgBytes, 0, msgLen);
                }
                throw new IOException("ADB sync FAIL: " + new String(msgBytes, StandardCharsets.UTF_8));
            }
            if (!"OKAY".equals(tag)) {
                throw new IOException("ADB sync unexpected response: " + tag);
            }

            byte[] quitPkt = new byte[8];
            putSyncCmd(quitPkt, 0, 'Q', 'U', 'I', 'T');
            stream.write(quitPkt);
        }
    }

    public void pullFileSync(String remotePath, OutputStream dst) throws IOException {
        if (remotePath == null || remotePath.isEmpty() || dst == null) {
            throw new IllegalArgumentException("Invalid pullFileSync arguments");
        }
        try (AdbStream stream = openStream("sync:", 6000L)) {
            if (stream == null) {
                throw new IOException("Cannot open ADB sync stream");
            }
            byte[] pathBytes = remotePath.getBytes(StandardCharsets.UTF_8);
            byte[] req = new byte[8 + pathBytes.length];
            putSyncCmd(req, 0, 'R', 'E', 'C', 'V');
            putIntLE(req, 4, pathBytes.length);
            System.arraycopy(pathBytes, 0, req, 8, pathBytes.length);
            stream.write(req);

            byte[] hdr = new byte[8];
            byte[] chunkBuf = new byte[16384];
            while (true) {
                stream.readFully(hdr, 0, 8);
                String tag = new String(hdr, 0, 4, StandardCharsets.US_ASCII);
                int val = getIntLE(hdr, 4);
                if ("DATA".equals(tag)) {
                    if (val < 0 || val > 4 * 1024 * 1024) {
                        throw new IOException("ADB pull invalid DATA chunk size: " + val);
                    }
                    int rem = val;
                    while (rem > 0) {
                        int n = stream.readBytes(chunkBuf, 0, Math.min(chunkBuf.length, rem));
                        if (n < 0) {
                            throw new EOFException("ADB pull EOF during DATA");
                        }
                        dst.write(chunkBuf, 0, n);
                        rem -= n;
                    }
                } else if ("DONE".equals(tag)) {
                    dst.flush();
                    break;
                } else if ("FAIL".equals(tag)) {
                    int msgLen = Math.min(1024, Math.max(0, val));
                    byte[] msgBytes = new byte[msgLen];
                    if (msgLen > 0) {
                        stream.readFully(msgBytes, 0, msgLen);
                    }
                    throw new IOException("ADB pull FAIL: " + new String(msgBytes, StandardCharsets.UTF_8));
                } else {
                    throw new IOException("ADB pull unexpected response: " + tag);
                }
            }

            byte[] quitPkt = new byte[8];
            putSyncCmd(quitPkt, 0, 'Q', 'U', 'I', 'T');
            try {
                stream.write(quitPkt);
            } catch (IOException ignored) {}
        }
    }

    public List<RemoteFile> listDirSync(String remoteDir) throws IOException {
        if (remoteDir == null || remoteDir.isEmpty()) {
            throw new IllegalArgumentException("Invalid remoteDir");
        }
        List<RemoteFile> files = new ArrayList<>();
        try (AdbStream stream = openStream("sync:", 6000L)) {
            if (stream == null) {
                throw new IOException("Cannot open ADB sync stream");
            }
            byte[] dirBytes = remoteDir.getBytes(StandardCharsets.UTF_8);
            byte[] req = new byte[8 + dirBytes.length];
            putSyncCmd(req, 0, 'L', 'I', 'S', 'T');
            putIntLE(req, 4, dirBytes.length);
            System.arraycopy(dirBytes, 0, req, 8, dirBytes.length);
            stream.write(req);

            byte[] tagBuf = new byte[4];
            byte[] dentMeta = new byte[16];
            while (true) {
                stream.readFully(tagBuf, 0, 4);
                String tag = new String(tagBuf, 0, 4, StandardCharsets.US_ASCII);
                if ("DENT".equals(tag)) {
                    stream.readFully(dentMeta, 0, 16);
                    int mode = getIntLE(dentMeta, 0);
                    int size = getIntLE(dentMeta, 4);
                    int mtime = getIntLE(dentMeta, 8);
                    int nameLen = getIntLE(dentMeta, 12);
                    if (nameLen < 0 || nameLen > 4096) {
                        throw new IOException("ADB LIST invalid DENT name length: " + nameLen);
                    }
                    byte[] nameBytes = new byte[nameLen];
                    if (nameLen > 0) {
                        stream.readFully(nameBytes, 0, nameLen);
                    }
                    String name = new String(nameBytes, StandardCharsets.UTF_8);
                    if (!".".equals(name) && !"..".equals(name) && !name.isEmpty()) {
                        files.add(new RemoteFile(name, mode, size, mtime));
                    }
                } else if ("DONE".equals(tag)) {
                    break;
                } else if ("FAIL".equals(tag)) {
                    byte[] lenBuf = new byte[4];
                    stream.readFully(lenBuf, 0, 4);
                    int msgLen = Math.min(1024, Math.max(0, getIntLE(lenBuf, 0)));
                    byte[] msgBytes = new byte[msgLen];
                    if (msgLen > 0) {
                        stream.readFully(msgBytes, 0, msgLen);
                    }
                    throw new IOException("ADB LIST FAIL: " + new String(msgBytes, StandardCharsets.UTF_8));
                } else {
                    throw new IOException("ADB LIST unexpected tag: " + tag);
                }
            }

            byte[] quitPkt = new byte[8];
            putSyncCmd(quitPkt, 0, 'Q', 'U', 'I', 'T');
            try {
                stream.write(quitPkt);
            } catch (IOException ignored) {}
        }

        Collections.sort(files, (a, b) -> {
            if (a.isDir != b.isDir) return a.isDir ? -1 : 1;
            int mtCmp = Long.compare(b.mtime & 0xFFFFFFFFL, a.mtime & 0xFFFFFFFFL);
            if (mtCmp != 0) return mtCmp;
            return a.name.compareToIgnoreCase(b.name);
        });
        return files;
    }

    public AdbStream openLocalAbstractWithRetry(String socketName, long timeoutMs) throws IOException {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline && !closed.get()) {
            AdbStream stream = null;
            try {
                stream = openStream("localabstract:" + socketName, 1200L);
                if (stream != null) {
                    int magic = stream.readIntBE();
                    if (magic == 0x55445041) { // "UDPA"
                        return stream;
                    }
                    stream.close();
                }
            } catch (IOException ignored) {
                if (stream != null) {
                    stream.close();
                }
            }
            try {
                Thread.sleep(90L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException("Interrupted connecting to localabstract:" + socketName, e);
            }
        }
        throw new IOException("Timeout waiting for localabstract:" + socketName + " handshake");
    }

    public AdbStream openRawLocalAbstractWithRetry(String socketName, long timeoutMs) throws IOException {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline && !closed.get()) {
            try {
                AdbStream stream = openStream("localabstract:" + socketName, 1200L);
                if (stream != null) {
                    return stream;
                }
            } catch (IOException ignored) {}
            try {
                Thread.sleep(90L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException("Interrupted connecting to localabstract:" + socketName, e);
            }
        }
        throw new IOException("Timeout waiting for localabstract:" + socketName);
    }

    private void demuxLoop() {
        try {
            while (!closed.get()) {
                AdbPacket pkt = readPacket(in);
                int lid = pkt.arg1;
                AdbStream stream = streams.get(lid);
                switch (pkt.cmd) {
                    case A_OKAY:
                        if (stream != null) {
                            stream.onOkay(pkt.arg0);
                        }
                        break;
                    case A_WRTE:
                        if (stream != null) {
                            stream.onWriteReceived(pkt.data);
                            try {
                                sendPacket(A_OKAY, lid, pkt.arg0, null);
                            } catch (IOException ignored) {}
                        }
                        break;
                    case A_CLSE:
                        if (stream != null) {
                            streams.remove(lid);
                            stream.onRemoteClosed();
                            try {
                                sendPacket(A_CLSE, lid, pkt.arg0, null);
                            } catch (IOException ignored) {}
                        }
                        break;
                    default:
                        break;
                }
            }
        } catch (IOException ignored) {
        } finally {
            close();
        }
    }

    private void sendPacket(int cmd, int arg0, int arg1, byte[] data) throws IOException {
        synchronized (writeLock) {
            if (closed.get()) {
                throw new IOException("ADB connection closed");
            }
            writePacket(out, cmd, arg0, arg1, data);
        }
    }

    private static void writePacket(OutputStream out, int cmd, int arg0, int arg1, byte[] data) throws IOException {
        int len = (data == null) ? 0 : data.length;
        int sum = 0;
        if (data != null) {
            for (byte b : data) {
                sum += (b & 0xFF);
            }
        }
        byte[] hdr = new byte[24];
        putIntLE(hdr, 0, cmd);
        putIntLE(hdr, 4, arg0);
        putIntLE(hdr, 8, arg1);
        putIntLE(hdr, 12, len);
        putIntLE(hdr, 16, sum);
        putIntLE(hdr, 20, ~cmd);
        out.write(hdr);
        if (len > 0) {
            out.write(data);
        }
        out.flush();
    }

    private static AdbPacket readPacket(InputStream in) throws IOException {
        byte[] hdr = new byte[24];
        readExact(in, hdr, 0, 24);
        int cmd = getIntLE(hdr, 0);
        int arg0 = getIntLE(hdr, 4);
        int arg1 = getIntLE(hdr, 8);
        int len = getIntLE(hdr, 12);
        int magic = getIntLE(hdr, 20);
        if (magic != ~cmd) {
            throw new IOException("Invalid ADB packet magic: cmd=0x" + Integer.toHexString(cmd));
        }
        if (len < 0 || len > MAX_PACKET_PAYLOAD) {
            throw new IOException("Invalid ADB packet payload size: " + len);
        }
        byte[] data = new byte[len];
        if (len > 0) {
            readExact(in, data, 0, len);
        }
        return new AdbPacket(cmd, arg0, arg1, data);
    }

    private static void readExact(InputStream in, byte[] dst, int off, int len) throws IOException {
        int got = 0;
        while (got < len) {
            int n = in.read(dst, off + got, len - got);
            if (n < 0) {
                throw new EOFException("ADB TCP EOF");
            }
            got += n;
        }
    }

    private static void putSyncCmd(byte[] buf, int off, char c0, char c1, char c2, char c3) {
        buf[off] = (byte) c0;
        buf[off + 1] = (byte) c1;
        buf[off + 2] = (byte) c2;
        buf[off + 3] = (byte) c3;
    }

    private static void putIntLE(byte[] buf, int off, int val) {
        buf[off] = (byte) (val & 0xFF);
        buf[off + 1] = (byte) ((val >>> 8) & 0xFF);
        buf[off + 2] = (byte) ((val >>> 16) & 0xFF);
        buf[off + 3] = (byte) ((val >>> 24) & 0xFF);
    }

    private static int getIntLE(byte[] buf, int off) {
        return (buf[off] & 0xFF)
                | ((buf[off + 1] & 0xFF) << 8)
                | ((buf[off + 2] & 0xFF) << 16)
                | ((buf[off + 3] & 0xFF) << 24);
    }

    @Override
    public void close() {
        if (!closed.compareAndSet(false, true)) {
            return;
        }
        for (AdbStream s : streams.values()) {
            s.onRemoteClosed();
        }
        streams.clear();
        // Send immediate TCP RST rather than TIME_WAIT/FIN_WAIT so single-client adbd :5555
        // releases the previous session slot immediately when reconnecting.
        try {
            socket.setSoLinger(true, 0);
        } catch (Throwable ignored) {}
        try {
            socket.close();
        } catch (IOException ignored) {}
    }
}
