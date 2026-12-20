package local.mike.pixel3controller.agent;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.aware.AttachCallback;
import android.net.wifi.aware.DiscoverySessionCallback;
import android.net.wifi.aware.PeerHandle;
import android.net.wifi.aware.PublishConfig;
import android.net.wifi.aware.PublishDiscoverySession;
import android.net.wifi.aware.WifiAwareManager;
import android.net.wifi.aware.WifiAwareNetworkSpecifier;
import android.net.wifi.aware.WifiAwareSession;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import local.mike.pixel3controller.core.OrlyV2Protocol;
import local.mike.pixel3controller.core.PxdrProtocol;

/**
 * Wi-Fi Aware (NAN) P2P bridge for zero-router-hop chip-to-chip tunneling between
 * source device (Pixel 3 XL) and controller (Pixel Fold).
 *
 * Publishes `"omni_cute_p2p_v1"` with compact SSI metadata, answers `"DIAL"` L2 messages
 * with responder NDP setup + `"RDY:<port>"`, and tunnels ORLY v1 strictly to localhost
 * whitelisted ports (`adbPort` or `pxdrPort`).
 */
public final class AwareP2pBridge {
    private static final String TAG = "OmniAwareP2P";
    public static final String SERVICE_NAME = "omni_cute_p2p_v1";
    private static final int MAX_ACTIVE_NDPS = 4;
    private static final long NDP_IDLE_EXPIRE_MS = 60_000L;

    private static final class ResponderEntry {
        final ConnectivityManager.NetworkCallback callback;
        final long createdAtMs;

        ResponderEntry(ConnectivityManager.NetworkCallback callback, long createdAtMs) {
            this.callback = callback;
            this.createdAtMs = createdAtMs;
        }
    }

    private final Context appContext;
    private final ConnectivityManager cm;
    private final WifiAwareManager awareManager;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final AtomicInteger msgSeq = new AtomicInteger(1);
    private final Object lock = new Object();

    private HandlerThread handlerThread;
    private Handler awareHandler;
    private ExecutorService clientPool;
    private ScheduledExecutorService watchdogExecutor;

    private volatile ServerSocket serverSocket;
    private volatile int bridgePort = 0;
    private Thread acceptThread;

    private WifiAwareSession awareSession;
    private PublishDiscoverySession publishSession;
    private final Map<Integer, ResponderEntry> activeResponders = new LinkedHashMap<>();

    private volatile String deviceId = "";
    private volatile String deviceName = "Android";
    private volatile int adbPort = 0;
    private volatile int pxdrPort = PxdrProtocol.DEFAULT_PORT;
    private volatile String statusSummary = "Stopped";
    private volatile boolean attachInFlight = false;
    private volatile long lastAttemptMs = 0L;

    public AwareP2pBridge(Context context) {
        this.appContext = context.getApplicationContext();
        this.cm = appContext.getSystemService(ConnectivityManager.class);
        this.awareManager = (Build.VERSION.SDK_INT >= 29)
                ? (WifiAwareManager) appContext.getSystemService(Context.WIFI_AWARE_SERVICE)
                : null;
    }

    public boolean isHardwareSupported() {
        if (Build.VERSION.SDK_INT < 29 || awareManager == null) {
            return false;
        }
        try {
            return appContext.getPackageManager().hasSystemFeature(PackageManager.FEATURE_WIFI_AWARE);
        } catch (Throwable ignored) {
            return false;
        }
    }

    public boolean hasRuntimePermission() {
        if (Build.VERSION.SDK_INT >= 33) {
            return appContext.checkSelfPermission("android.permission.NEARBY_WIFI_DEVICES")
                    == PackageManager.PERMISSION_GRANTED;
        }
        return appContext.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION)
                == PackageManager.PERMISSION_GRANTED;
    }

    public String getStatusSummary() {
        return statusSummary;
    }

    public int getBridgePort() {
        return bridgePort;
    }

    public void updateMetadata(String deviceId, String deviceName, int adbPort, int pxdrPort) {
        String newId = deviceId != null ? deviceId.trim() : "";
        String newName = deviceName != null ? deviceName.trim() : "Android";
        int newAdb = Math.max(0, adbPort);
        int newPxdr = pxdrPort > 0 ? pxdrPort : PxdrProtocol.DEFAULT_PORT;

        boolean changed = !newId.equals(this.deviceId)
                || !newName.equals(this.deviceName)
                || newAdb != this.adbPort
                || newPxdr != this.pxdrPort;

        this.deviceId = newId;
        this.deviceName = newName;
        this.adbPort = newAdb;
        this.pxdrPort = newPxdr;

        if (changed && running.get()) {
            Handler h = awareHandler;
            if (h != null) {
                h.post(this::updatePublishConfigIfActive);
            }
        }
    }

    public void start() {
        if (!running.compareAndSet(false, true)) {
            return;
        }
        if (!isHardwareSupported()) {
            statusSummary = "Unavailable (No Wi-Fi Aware HW)";
            return;
        }
        clientPool = Executors.newCachedThreadPool(r -> {
            Thread t = new Thread(r, "aware-orly");
            t.setDaemon(true);
            return t;
        });
        handlerThread = new HandlerThread("aware-p2p-cb");
        handlerThread.start();
        awareHandler = new Handler(handlerThread.getLooper());

        try {
            ensureServerSocketOpen();
        } catch (IOException e) {
            statusSummary = "Error binding socket: " + e.getMessage();
            Log.w(TAG, statusSummary);
        }

        watchdogExecutor = Executors.newSingleThreadScheduledExecutor(r -> {
            Thread t = new Thread(r, "aware-wdog");
            t.setDaemon(true);
            return t;
        });
        watchdogExecutor.scheduleAtFixedRate(this::watchdogTick, 0L, 10L, TimeUnit.SECONDS);
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) {
            return;
        }
        if (watchdogExecutor != null) {
            watchdogExecutor.shutdownNow();
            watchdogExecutor = null;
        }
        releaseAllResponders();
        Handler h = awareHandler;
        if (h != null) {
            h.post(this::closeAwareSessionInternal);
        }
        if (handlerThread != null) {
            handlerThread.quitSafely();
            handlerThread = null;
            awareHandler = null;
        }
        ServerSocket srv = serverSocket;
        serverSocket = null;
        bridgePort = 0;
        if (srv != null) {
            try { srv.close(); } catch (IOException ignored) {}
        }
        if (clientPool != null) {
            clientPool.shutdownNow();
            clientPool = null;
        }
        statusSummary = "Stopped";
    }

    private void watchdogTick() {
        if (!running.get() || !isHardwareSupported()) return;
        pruneExpiredResponders();

        if (!hasRuntimePermission()) {
            statusSummary = "Permission needed (" + (Build.VERSION.SDK_INT >= 33 ? "NEARBY_WIFI_DEVICES" : "Location") + ")";
            return;
        }
        boolean avail = false;
        try {
            avail = awareManager.isAvailable();
        } catch (Throwable ignored) {}
        if (!avail) {
            statusSummary = "Unavailable (Enable Wi-Fi)";
            return;
        }
        synchronized (lock) {
            if (publishSession != null) {
                return;
            }
            if (attachInFlight || (System.currentTimeMillis() - lastAttemptMs) < 8_000L) {
                return;
            }
            attachInFlight = true;
            lastAttemptMs = System.currentTimeMillis();
        }
        Handler h = awareHandler;
        if (h != null) {
            h.post(this::attachAndPublish);
        }
    }

    private synchronized int ensureServerSocketOpen() throws IOException {
        if (serverSocket != null && !serverSocket.isClosed() && bridgePort > 0) {
            return bridgePort;
        }
        ServerSocket srv = new ServerSocket();
        srv.setReuseAddress(true);
        srv.bind(new InetSocketAddress(0));
        this.serverSocket = srv;
        this.bridgePort = srv.getLocalPort();
        acceptThread = new Thread(() -> acceptLoop(srv), "aware-accept");
        acceptThread.setDaemon(true);
        acceptThread.start();
        Log.i(TAG, "Aware bridge socket bound on port " + bridgePort);
        return bridgePort;
    }

    private void attachAndPublish() {
        if (!running.get() || awareManager == null) {
            synchronized (lock) { attachInFlight = false; }
            return;
        }
        try {
            closeAwareSessionInternal();
            awareManager.attach(new AttachCallback() {
                @Override
                public void onAttached(WifiAwareSession session) {
                    if (!running.get()) {
                        try { session.close(); } catch (Throwable ignored) {}
                        return;
                    }
                    synchronized (lock) {
                        awareSession = session;
                    }
                    startPublish(session);
                }

                @Override
                public void onAttachFailed() {
                    synchronized (lock) {
                        attachInFlight = false;
                    }
                    statusSummary = "Error: Wi-Fi Aware attach failed";
                    Log.w(TAG, statusSummary);
                }

                @Override
                public void onAwareSessionTerminated() {
                    synchronized (lock) {
                        publishSession = null;
                        awareSession = null;
                        attachInFlight = false;
                    }
                    statusSummary = "Reconnecting Aware...";
                }
            }, awareHandler);
        } catch (SecurityException se) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Permission needed";
            Log.w(TAG, "Aware attach SecurityException: " + se.getMessage());
        } catch (Throwable t) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Error: " + t.getMessage();
            Log.w(TAG, "Aware attach failed: " + t.getMessage());
        }
    }

    private PublishConfig buildPublishConfig() {
        String cleanName = (deviceName != null ? deviceName : "Android")
                .replace(';', ' ')
                .replace('=', ' ')
                .trim();
        if (cleanName.length() > 40) {
            cleanName = cleanName.substring(0, 40);
        }
        String ssiStr = "id=" + (deviceId != null ? deviceId : "")
                + ";n=" + cleanName
                + ";a=" + adbPort
                + ";p=" + pxdrPort;
        byte[] ssiBytes = ssiStr.getBytes(StandardCharsets.UTF_8);
        if (ssiBytes.length > 200) {
            byte[] trimmed = new byte[200];
            System.arraycopy(ssiBytes, 0, trimmed, 0, 200);
            ssiBytes = trimmed;
        }
        return new PublishConfig.Builder()
                .setServiceName(SERVICE_NAME)
                .setPublishType(PublishConfig.PUBLISH_TYPE_UNSOLICITED)
                .setTtlSec(0)
                .setServiceSpecificInfo(ssiBytes)
                .build();
    }

    private void startPublish(WifiAwareSession session) {
        try {
            session.publish(buildPublishConfig(), new DiscoverySessionCallback() {
                @Override
                public void onPublishStarted(PublishDiscoverySession pub) {
                    synchronized (lock) {
                        publishSession = pub;
                        attachInFlight = false;
                    }
                    try {
                        int p = ensureServerSocketOpen();
                        statusSummary = "Publishing (port " + p + ")";
                        Log.i(TAG, "Wi-Fi Aware publishing " + SERVICE_NAME + " on port " + p);
                    } catch (IOException e) {
                        statusSummary = "Error: socket " + e.getMessage();
                    }
                }

                @Override
                public void onSessionConfigUpdated() {
                    if (bridgePort > 0) {
                        statusSummary = "Publishing (port " + bridgePort + ")";
                    }
                }

                @Override
                public void onSessionConfigFailed() {
                    synchronized (lock) {
                        publishSession = null;
                        attachInFlight = false;
                    }
                    statusSummary = "Error: publish failed";
                    Log.w(TAG, statusSummary);
                }

                @Override
                public void onSessionTerminated() {
                    synchronized (lock) {
                        publishSession = null;
                        attachInFlight = false;
                    }
                    statusSummary = "Session terminated (retrying)";
                }

                @Override
                public void onMessageReceived(PeerHandle peerHandle, byte[] message) {
                    handlePeerMessage(peerHandle, message);
                }
            }, awareHandler);
        } catch (SecurityException se) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Permission needed";
        } catch (Throwable t) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Error: " + t.getMessage();
            Log.w(TAG, "publish threw: " + t.getMessage());
        }
    }

    private void updatePublishConfigIfActive() {
        PublishDiscoverySession pub;
        synchronized (lock) {
            pub = publishSession;
        }
        if (pub == null) return;
        try {
            pub.updatePublish(buildPublishConfig());
        } catch (Throwable t) {
            Log.w(TAG, "updatePublish failed: " + t.getMessage());
        }
    }

    private void handlePeerMessage(PeerHandle peerHandle, byte[] message) {
        if (peerHandle == null || message == null || !running.get()) return;
        String text = new String(message, StandardCharsets.UTF_8).trim();
        if (!text.startsWith("DIAL")) return;

        PublishDiscoverySession pub;
        synchronized (lock) {
            pub = publishSession;
        }
        if (pub == null || cm == null) return;

        try {
            int port = ensureServerSocketOpen();
            requestResponderNdp(pub, peerHandle, port);
            byte[] reply = ("RDY:" + port).getBytes(StandardCharsets.UTF_8);
            pub.sendMessage(peerHandle, msgSeq.getAndIncrement(), reply);
            Log.i(TAG, "DIAL from peer " + peerHandle.hashCode() + " -> RDY:" + port);
        } catch (SecurityException se) {
            statusSummary = "Permission needed";
            Log.w(TAG, "DIAL SecurityException: " + se.getMessage());
        } catch (Throwable t) {
            Log.w(TAG, "Failed handling DIAL: " + t.getMessage());
        }
    }

    private void requestResponderNdp(PublishDiscoverySession pub, PeerHandle peerHandle, int port) {
        if (Build.VERSION.SDK_INT < 29 || cm == null) return;
        pruneExpiredResponders();

        final int peerKey = peerHandle.hashCode();
        ConnectivityManager.NetworkCallback oldCb = null;
        synchronized (activeResponders) {
            ResponderEntry existing = activeResponders.remove(peerKey);
            if (existing != null) {
                oldCb = existing.callback;
            }
            while (activeResponders.size() >= MAX_ACTIVE_NDPS) {
                Iterator<Map.Entry<Integer, ResponderEntry>> it = activeResponders.entrySet().iterator();
                if (!it.hasNext()) break;
                ResponderEntry evict = it.next().getValue();
                it.remove();
                try { cm.unregisterNetworkCallback(evict.callback); } catch (Throwable ignored) {}
            }
        }
        if (oldCb != null) {
            try { cm.unregisterNetworkCallback(oldCb); } catch (Throwable ignored) {}
        }

        WifiAwareNetworkSpecifier spec = new WifiAwareNetworkSpecifier.Builder(pub, peerHandle)
                .setPort(port)
                .setTransportProtocol(6) // IPPROTO_TCP
                .build();
        NetworkRequest req = new NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI_AWARE)
                .setNetworkSpecifier(spec)
                .build();

        ConnectivityManager.NetworkCallback cb = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network network) {
                Log.i(TAG, "Responder Aware NDP available for peer " + peerKey);
            }

            @Override
            public void onLost(Network network) {
                synchronized (activeResponders) {
                    ResponderEntry cur = activeResponders.get(peerKey);
                    if (cur != null && cur.callback == this) {
                        activeResponders.remove(peerKey);
                    }
                }
                try { cm.unregisterNetworkCallback(this); } catch (Throwable ignored) {}
            }

            @Override
            public void onUnavailable() {
                synchronized (activeResponders) {
                    ResponderEntry cur = activeResponders.get(peerKey);
                    if (cur != null && cur.callback == this) {
                        activeResponders.remove(peerKey);
                    }
                }
                try { cm.unregisterNetworkCallback(this); } catch (Throwable ignored) {}
            }
        };

        synchronized (activeResponders) {
            activeResponders.put(peerKey, new ResponderEntry(cb, System.currentTimeMillis()));
        }
        try {
            cm.requestNetwork(req, cb, (int) NDP_IDLE_EXPIRE_MS);
        } catch (Throwable t) {
            synchronized (activeResponders) {
                activeResponders.remove(peerKey);
            }
            Log.w(TAG, "requestNetwork(Aware) failed: " + t.getMessage());
        }
    }

    private void pruneExpiredResponders() {
        if (cm == null) return;
        long now = System.currentTimeMillis();
        synchronized (activeResponders) {
            Iterator<Map.Entry<Integer, ResponderEntry>> it = activeResponders.entrySet().iterator();
            while (it.hasNext()) {
                ResponderEntry e = it.next().getValue();
                if (now - e.createdAtMs > NDP_IDLE_EXPIRE_MS) {
                    it.remove();
                    try { cm.unregisterNetworkCallback(e.callback); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private void releaseAllResponders() {
        if (cm == null) return;
        synchronized (activeResponders) {
            for (ResponderEntry e : activeResponders.values()) {
                try { cm.unregisterNetworkCallback(e.callback); } catch (Throwable ignored) {}
            }
            activeResponders.clear();
        }
    }

    private void closeAwareSessionInternal() {
        synchronized (lock) {
            if (publishSession != null) {
                try { publishSession.close(); } catch (Throwable ignored) {}
                publishSession = null;
            }
            if (awareSession != null) {
                try { awareSession.close(); } catch (Throwable ignored) {}
                awareSession = null;
            }
            attachInFlight = false;
        }
    }

    private void acceptLoop(ServerSocket srv) {
        while (running.get() && !srv.isClosed()) {
            try {
                Socket client = srv.accept();
                ExecutorService pool = clientPool;
                if (pool != null && !pool.isShutdown()) {
                    pool.execute(() -> handleClient(client));
                } else {
                    try { client.close(); } catch (IOException ignored) {}
                }
            } catch (IOException e) {
                if (!running.get() || srv.isClosed()) break;
            }
        }
    }

    private void handleClient(Socket client) {
        boolean handedOff = false;
        try {
            client.setTcpNoDelay(true);
            client.setKeepAlive(true);
            try { client.setReceiveBufferSize(512 * 1024); client.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
            client.setSoTimeout(5000);
            InputStream in = client.getInputStream();
            OutputStream out = client.getOutputStream();

            OrlyV2Protocol.V1Request req = OrlyV2Protocol.readV1Request(in);
            int allowedAdb = adbPort;
            int allowedPxdr = pxdrPort;
            if (!OrlyV2Protocol.isPortWhitelisted(req.targetPort, allowedAdb, allowedPxdr)) {
                Log.w(TAG, "Rejected non-whitelisted Aware target port=" + req.targetPort
                        + " (allowed adb=" + allowedAdb + " pxdr=" + allowedPxdr + ")");
                OrlyV2Protocol.writeReply(out, OrlyV2Protocol.REPLY_ERR);
                return;
            }

            if (req.cmd == OrlyV2Protocol.CMD_PING_TARGET) {
                try (Socket probe = new Socket()) {
                    probe.connect(new InetSocketAddress("127.0.0.1", req.targetPort), req.timeoutMs);
                    OrlyV2Protocol.writeReply(out, OrlyV2Protocol.REPLY_OK);
                } catch (IOException err) {
                    OrlyV2Protocol.writeReply(out, OrlyV2Protocol.REPLY_ERR);
                }
                return;
            }

            // CMD_TCP_TUNNEL strictly to 127.0.0.1:<whitelistedPort>
            Socket local = new Socket();
            try {
                local.setTcpNoDelay(true);
                local.setKeepAlive(true);
                try { local.setReceiveBufferSize(512 * 1024); local.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
                local.connect(new InetSocketAddress("127.0.0.1", req.targetPort), 4000);
            } catch (IOException err) {
                try { local.close(); } catch (IOException ignored) {}
                OrlyV2Protocol.writeReply(out, OrlyV2Protocol.REPLY_ERR);
                return;
            }

            client.setSoTimeout(0);
            OrlyV2Protocol.writeReply(out, OrlyV2Protocol.REPLY_OK);
            handedOff = true;
            OrlyV2Protocol.spliceBidirectional(client, local);
        } catch (Throwable t) {
            try {
                OrlyV2Protocol.writeReply(client.getOutputStream(), OrlyV2Protocol.REPLY_ERR);
            } catch (Throwable ignored) {}
            Log.w(TAG, "Aware tunnel error: " + t.getMessage());
        } finally {
            if (!handedOff) {
                try { client.close(); } catch (IOException ignored) {}
            }
        }
    }
}
