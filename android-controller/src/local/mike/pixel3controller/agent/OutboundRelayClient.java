package local.mike.pixel3controller.agent;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.Network;
import android.util.Log;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

import local.mike.pixel3controller.DeviceStore;
import local.mike.pixel3controller.WifiNetworkHelper;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.OrlyV2Protocol;
import local.mike.pixel3controller.core.PxdrProtocol;

/**
 * Outbound ORLY v2 Reverse Relay agent maintaining persistent outbound TCP control channels to:
 *   1. Auto-discovered LAN Desktop Relay (:5571) for zero-config Mesh/AP-isolation traversal.
 *   2. Optional user-configured Cloud Relay (:5579) for cross-network/4G access.
 *
 * Strictly exposes only `127.0.0.1:<adbPort>` and `127.0.0.1:<pxdrPort>`.
 */
public final class OutboundRelayClient {
    private static final String TAG = "OmniRelayV2";
    private static final String PREFS_NAME = "omni_relay_prefs";
    private static final String KEY_CLOUD_HOST = "cloud_relay_host";
    private static final String KEY_CLOUD_PORT = "cloud_relay_port";
    private static final String KEY_CLOUD_TOKEN = "cloud_relay_token";
    public static final int DEFAULT_CLOUD_PORT = 5579;

    public static final class CloudRelayConfig {
        public final String host;
        public final int port;
        public final String token;

        public CloudRelayConfig(String host, int port, String token) {
            this.host = host != null ? host.trim() : "";
            this.port = (port > 0 && port <= 65535) ? port : DEFAULT_CLOUD_PORT;
            this.token = token != null ? token.trim() : "";
        }

        public boolean isConfigured() {
            return !host.isEmpty();
        }
    }

    public static CloudRelayConfig loadCloudConfig(Context ctx) {
        if (ctx == null) return new CloudRelayConfig("", DEFAULT_CLOUD_PORT, "");
        try {
            DeviceStore ds = new DeviceStore(ctx.getApplicationContext());
            DeviceStore.Prefs p = ds.loadPrefs();
            if (p.cloudRelayHost != null && !p.cloudRelayHost.trim().isEmpty()) {
                return new CloudRelayConfig(p.cloudRelayHost, p.cloudRelayPort, p.cloudRelayToken);
            }
        } catch (Throwable ignored) {}
        try {
            SharedPreferences sp = ctx.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            String h = sp.getString(KEY_CLOUD_HOST, "");
            int p = sp.getInt(KEY_CLOUD_PORT, DEFAULT_CLOUD_PORT);
            String t = sp.getString(KEY_CLOUD_TOKEN, "");
            return new CloudRelayConfig(h, p, t);
        } catch (Throwable ignored) {
            return new CloudRelayConfig("", DEFAULT_CLOUD_PORT, "");
        }
    }

    public static void saveCloudConfig(Context ctx, String host, int port, String token) {
        if (ctx == null) return;
        String cleanHost = host != null ? host.trim() : "";
        int cleanPort = (port > 0 && port <= 65535) ? port : DEFAULT_CLOUD_PORT;
        String cleanToken = token != null ? token.trim() : "";
        try {
            DeviceStore ds = new DeviceStore(ctx.getApplicationContext());
            DeviceStore.Prefs p = ds.loadPrefs();
            p.cloudRelayHost = cleanHost;
            p.cloudRelayPort = cleanPort;
            p.cloudRelayToken = cleanToken;
            ds.savePrefs(p);
        } catch (Throwable ignored) {}
        ctx.getApplicationContext()
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_CLOUD_HOST, cleanHost)
                .putInt(KEY_CLOUD_PORT, cleanPort)
                .putString(KEY_CLOUD_TOKEN, cleanToken)
                .apply();
    }

    private final class RelayLane {
        private final String laneLabel;
        private final boolean bindWifi;
        private final Object laneLock = new Object();

        private String targetHost = "";
        private int targetPort = 0;
        private String targetToken = "";
        private String peerDisplayName = "";
        private int regAdbPort = -1;
        private int regPxdrPort = -1;

        private Socket activeCtlSocket;
        private Thread workerThread;
        private volatile boolean registered = false;
        private volatile String statusSummary;

        RelayLane(String laneLabel, boolean bindWifi) {
            this.laneLabel = laneLabel;
            this.bindWifi = bindWifi;
            this.statusSummary = bindWifi ? "Waiting for Desktop Relay beacon" : "Not configured";
        }

        void start() {
            synchronized (laneLock) {
                if (workerThread != null && workerThread.isAlive()) {
                    return;
                }
                Thread t = new Thread(this::runLoop, "orly-v2-" + laneLabel);
                t.setDaemon(true);
                workerThread = t;
                t.start();
            }
        }

        void stop() {
            Socket sock;
            synchronized (laneLock) {
                registered = false;
                sock = activeCtlSocket;
                activeCtlSocket = null;
                laneLock.notifyAll();
            }
            closeQuietly(sock);
        }

        void setTarget(String host, int port, String token, String displayName) {
            String nh = host != null ? host.trim() : "";
            int np = (!nh.isEmpty() && port > 0 && port <= 65535) ? port : 0;
            String nt = token != null ? token.trim() : "";
            String nd = displayName != null ? displayName.trim() : "";

            Socket toClose = null;
            synchronized (laneLock) {
                boolean changed = !nh.equals(targetHost)
                        || np != targetPort
                        || !nt.equals(targetToken);
                targetHost = nh;
                targetPort = np;
                targetToken = nt;
                peerDisplayName = nd;
                if (changed) {
                    registered = false;
                    toClose = activeCtlSocket;
                    activeCtlSocket = null;
                    if (nh.isEmpty() || np <= 0) {
                        statusSummary = bindWifi ? "Waiting for Desktop Relay beacon" : "Not configured";
                    } else {
                        statusSummary = "Connecting " + nh + ":" + np + "...";
                    }
                    laneLock.notifyAll();
                }
            }
            closeQuietly(toClose);
        }

        void onPortsUpdated(int curAdb, int curPxdr) {
            Socket toClose = null;
            synchronized (laneLock) {
                if (registered && (regAdbPort != curAdb || regPxdrPort != curPxdr)) {
                    registered = false;
                    toClose = activeCtlSocket;
                    activeCtlSocket = null;
                    laneLock.notifyAll();
                }
            }
            closeQuietly(toClose);
        }

        boolean isRegistered() {
            return registered;
        }

        String getStatusSummary() {
            return statusSummary;
        }

        private void runLoop() {
            long backoffMs = 2_000L;
            while (running.get()) {
                String host;
                int port;
                String token;
                String dispName;
                synchronized (laneLock) {
                    while (running.get() && (targetHost.isEmpty() || targetPort <= 0)) {
                        try {
                            laneLock.wait(2_000L);
                        } catch (InterruptedException ignored) {
                            break;
                        }
                    }
                    if (!running.get()) break;
                    host = targetHost;
                    port = targetPort;
                    token = targetToken;
                    dispName = peerDisplayName;
                }

                Socket ctl = null;
                boolean wasOk = false;
                try {
                    ctl = connectRelaySocket(host, port, bindWifi, 5_000);
                    ctl.setSoTimeout(5_000);

                    byte[] tokenHash = OrlyV2Protocol.tokenHash(token);
                    int curAdb = adbPort;
                    int curPxdr = pxdrPort;
                    byte[] regPkt = OrlyV2Protocol.buildRegisterAgentPacket(
                            tokenHash, selfId, selfName, curAdb, curPxdr);

                    OutputStream out = ctl.getOutputStream();
                    InputStream in = ctl.getInputStream();
                    out.write(regPkt);
                    out.flush();

                    byte[] rep = new byte[4];
                    PxdrProtocol.readExact(in, rep, 0, 4);
                    int reply = PxdrProtocol.getIntBE(rep, 0);
                    if (reply != OrlyV2Protocol.REPLY_OK) {
                        throw new IOException("Relay rejected REGISTER_AGENT: 0x" + Integer.toHexString(reply));
                    }

                    // Keep 45s timeout so silent NAT/Wi-Fi drops trigger fast reconnect (server pings every 15s)
                    ctl.setSoTimeout(45_000);
                    synchronized (laneLock) {
                        if (!running.get() || !host.equals(targetHost) || port != targetPort || !token.equals(targetToken)) {
                            closeQuietly(ctl);
                            continue;
                        }
                        activeCtlSocket = ctl;
                        regAdbPort = curAdb;
                        regPxdrPort = curPxdr;
                        registered = true;
                    }

                    wasOk = true;
                    backoffMs = 2_000L;
                    String label = dispName.isEmpty() ? (host + ":" + port) : (dispName + " (" + host + ":" + port + ")");
                    statusSummary = "Connected -> " + label;
                    Log.i(TAG, "Registered " + laneLabel + " -> " + host + ":" + port
                            + " id=" + selfId + " adb=" + curAdb + " pxdr=" + curPxdr);

                    final Object writeLock = new Object();
                    while (running.get()) {
                        int tag = in.read();
                        if (tag < 0) {
                            break;
                        }
                        if (tag == OrlyV2Protocol.AGENT_KEEPALIVE) {
                            synchronized (writeLock) {
                                out.write(OrlyV2Protocol.AGENT_KEEPALIVE);
                                out.flush();
                            }
                        } else if (tag == OrlyV2Protocol.AGENT_OPEN_STREAM) {
                            byte[] reqBytes = new byte[10];
                            PxdrProtocol.readExact(in, reqBytes, 0, 10);
                            OrlyV2Protocol.OpenStreamRequest req = OrlyV2Protocol.parseOpenStreamPayload(reqBytes);
                            spawnDataStream(host, port, tokenHash, req.sessionId, req.targetPort, bindWifi);
                        } else {
                            throw new IOException("Unknown ORLY v2 control tag=0x" + Integer.toHexString(tag));
                        }
                    }
                    statusSummary = "Reconnecting " + host + ":" + port + "...";
                } catch (Throwable t) {
                    if (running.get()) {
                        String msg = t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName();
                        statusSummary = "Retry " + host + ":" + port + " (" + msg + ")";
                        Log.w(TAG, laneLabel + " error: " + msg);
                    }
                } finally {
                    synchronized (laneLock) {
                        registered = false;
                        if (activeCtlSocket == ctl) {
                            activeCtlSocket = null;
                        }
                    }
                    closeQuietly(ctl);
                }

                if (!running.get()) break;
                if (wasOk) {
                    backoffMs = 2_000L;
                }
                synchronized (laneLock) {
                    if (running.get() && !targetHost.isEmpty() && targetPort > 0) {
                        try {
                            laneLock.wait(backoffMs);
                        } catch (InterruptedException ignored) {
                            break;
                        }
                    }
                }
                backoffMs = Math.min(15_000L, backoffMs * 2L);
            }
        }
    }

    private final Context appContext;
    private final ContinuityPeer continuityPeer;
    private final WifiNetworkHelper wifiHelper;
    private final String selfId;
    private final String selfName;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final ExecutorService streamPool = Executors.newCachedThreadPool(r -> {
        Thread t = new Thread(r, "orly-v2-data");
        t.setDaemon(true);
        return t;
    });

    private final RelayLane lanLane = new RelayLane("lan", true);
    private final RelayLane cloudLane = new RelayLane("cloud", false);

    private volatile int adbPort = 0;
    private volatile int pxdrPort = PxdrProtocol.DEFAULT_PORT;

    public OutboundRelayClient(Context context, ContinuityPeer peer, WifiNetworkHelper wifiHelper) {
        this.appContext = context.getApplicationContext();
        this.continuityPeer = peer;
        this.wifiHelper = wifiHelper;
        this.selfId = peer != null ? peer.getSelfId() : "agent-unknown";
        this.selfName = peer != null ? peer.getSelfName() : "Android";
        this.adbPort = peer != null ? peer.getSelfAdbPort() : 0;
        this.pxdrPort = (peer != null && peer.getBoundTcpPort() > 0) ? peer.getBoundTcpPort() : PxdrProtocol.DEFAULT_PORT;
    }

    public void start() {
        if (!running.compareAndSet(false, true)) {
            return;
        }
        reloadCloudConfig();
        lanLane.start();
        cloudLane.start();
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) {
            return;
        }
        lanLane.stop();
        cloudLane.stop();
        streamPool.shutdownNow();
    }

    public void reloadCloudConfig() {
        CloudRelayConfig cfg = loadCloudConfig(appContext);
        if (cfg.isConfigured()) {
            cloudLane.setTarget(cfg.host, cfg.port, cfg.token, "Cloud Relay");
        } else {
            cloudLane.setTarget("", 0, "", "");
        }
    }

    public void setLanRelayTarget(String host, int port, String name) {
        lanLane.setTarget(host, port, "", name);
    }

    public void updatePorts(int adbPort, int pxdrPort) {
        int a = Math.max(0, adbPort);
        int p = pxdrPort > 0 ? pxdrPort : PxdrProtocol.DEFAULT_PORT;
        this.adbPort = a;
        this.pxdrPort = p;
        lanLane.onPortsUpdated(a, p);
        cloudLane.onPortsUpdated(a, p);
    }

    public String getLanStatus() {
        return lanLane.getStatusSummary();
    }

    public String getCloudStatus() {
        return cloudLane.getStatusSummary();
    }

    public boolean isAnyRelayConnected() {
        return lanLane.isRegistered() || cloudLane.isRegistered();
    }

    private void spawnDataStream(
            String host,
            int port,
            byte[] tokenHash,
            long sessionId,
            int targetPort,
            boolean bindWifi
    ) {
        int curAdb = adbPort;
        int curPxdr = pxdrPort;
        if (!OrlyV2Protocol.isPortWhitelisted(targetPort, curAdb, curPxdr)) {
            Log.w(TAG, "Rejected OPEN_STREAM for non-whitelisted targetPort=" + targetPort
                    + " (allowed adb=" + curAdb + " pxdr=" + curPxdr + ")");
            return;
        }
        streamPool.execute(() -> {
            Socket local = null;
            Socket relayData = null;
            boolean handedOff = false;
            try {
                local = new Socket();
                local.setTcpNoDelay(true);
                local.setKeepAlive(true);
                try { local.setReceiveBufferSize(512 * 1024); local.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
                local.connect(new InetSocketAddress("127.0.0.1", targetPort), 4_000);

                relayData = connectRelaySocket(host, port, bindWifi, 5_000);
                relayData.setSoTimeout(5_000);

                OutputStream rOut = relayData.getOutputStream();
                InputStream rIn = relayData.getInputStream();
                rOut.write(OrlyV2Protocol.buildAcceptStreamPacket(tokenHash, sessionId));
                rOut.flush();

                byte[] rep = new byte[4];
                PxdrProtocol.readExact(rIn, rep, 0, 4);
                int reply = PxdrProtocol.getIntBE(rep, 0);
                if (reply != OrlyV2Protocol.REPLY_OK) {
                    throw new IOException("Relay rejected ACCEPT_STREAM: 0x" + Integer.toHexString(reply));
                }

                relayData.setSoTimeout(0);
                local.setSoTimeout(0);
                handedOff = true;
                OrlyV2Protocol.spliceBidirectional(relayData, local);
            } catch (Throwable t) {
                Log.w(TAG, "ORLY v2 data stream failed sess=" + sessionId + " port=" + targetPort + ": " + t.getMessage());
            } finally {
                if (!handedOff) {
                    closeQuietly(local);
                    closeQuietly(relayData);
                }
            }
        });
    }

    private Socket connectRelaySocket(String host, int port, boolean bindWifi, int timeoutMs) throws IOException {
        Network wifiNet = (bindWifi && wifiHelper != null) ? wifiHelper.selectWifiNetwork(host) : null;
        Socket sock = new Socket();
        sock.setTcpNoDelay(true);
        sock.setKeepAlive(true);
        try { sock.setReceiveBufferSize(512 * 1024); sock.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
        if (wifiNet != null) {
            try {
                wifiNet.bindSocket(sock);
                sock.connect(new InetSocketAddress(host, port), timeoutMs);
                return sock;
            } catch (Throwable ignored) {
                closeQuietly(sock);
                sock = new Socket();
                sock.setTcpNoDelay(true);
                sock.setKeepAlive(true);
                try { sock.setReceiveBufferSize(512 * 1024); sock.setSendBufferSize(256 * 1024); } catch (Throwable ignoredBuf) {}
            }
        }
        sock.connect(new InetSocketAddress(host, port), timeoutMs);
        return sock;
    }

    private static void closeQuietly(Socket s) {
        if (s != null) {
            try { s.close(); } catch (IOException ignored) {}
        }
    }
}
