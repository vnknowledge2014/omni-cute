package local.mike.pixel3controller;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.TransportInfo;
import android.net.wifi.aware.AttachCallback;
import android.net.wifi.aware.DiscoverySessionCallback;
import android.net.wifi.aware.PeerHandle;
import android.net.wifi.aware.SubscribeConfig;
import android.net.wifi.aware.SubscribeDiscoverySession;
import android.net.wifi.aware.WifiAwareManager;
import android.net.wifi.aware.WifiAwareNetworkInfo;
import android.net.wifi.aware.WifiAwareNetworkSpecifier;
import android.net.wifi.aware.WifiAwareSession;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.SocketAddress;
import java.net.SocketException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import local.mike.pixel3controller.core.LanRelayClient;

/**
 * Wi-Fi Aware (NAN) P2P subscriber client for zero-router chip-to-chip tunneling
 * to Omni Agent (`omni_cute_p2p_v1`).
 */
public final class OmniAwareClient {
    private static final String TAG = "OmniAwareCtrl";
    public static final String SERVICE_NAME = "omni_cute_p2p_v1";

    public static final class AwarePeer {
        public final String deviceId;
        public final String name;
        public final int adbPort;
        public final int pxdrPort;
        public final long lastSeenMs;
        final PeerHandle handle;

        AwarePeer(String deviceId, String name, int adbPort, int pxdrPort, long lastSeenMs, PeerHandle handle) {
            this.deviceId = deviceId != null ? deviceId : "";
            this.name = (name != null && !name.isEmpty()) ? name : (!this.deviceId.isEmpty() ? this.deviceId : "Android");
            this.adbPort = Math.max(0, adbPort);
            this.pxdrPort = Math.max(0, pxdrPort);
            this.lastSeenMs = lastSeenMs;
            this.handle = handle;
        }
    }

    private static final class ReadyWaiter {
        final CountDownLatch latch = new CountDownLatch(1);
        volatile int port = 0;
    }

    /**
     * Wraps a Socket connected over a Wi-Fi Aware NDP so closing the socket cleanly
     * releases the underlying ConnectivityManager NetworkRequest/callback.
     */
    private static final class AwareTunnelSocket extends Socket {
        private final Socket delegate;
        private final ConnectivityManager cm;
        private final ConnectivityManager.NetworkCallback netCb;
        private final AtomicBoolean closed = new AtomicBoolean(false);

        AwareTunnelSocket(Socket delegate, ConnectivityManager cm, ConnectivityManager.NetworkCallback netCb) {
            this.delegate = delegate;
            this.cm = cm;
            this.netCb = netCb;
        }

        @Override
        public InputStream getInputStream() throws IOException {
            return delegate.getInputStream();
        }

        @Override
        public OutputStream getOutputStream() throws IOException {
            return delegate.getOutputStream();
        }

        @Override
        public synchronized void setSoTimeout(int timeout) throws SocketException {
            delegate.setSoTimeout(timeout);
        }

        @Override
        public void setTcpNoDelay(boolean on) throws SocketException {
            delegate.setTcpNoDelay(on);
        }

        @Override
        public void setKeepAlive(boolean on) throws SocketException {
            delegate.setKeepAlive(on);
        }

        @Override
        public void setSoLinger(boolean on, int linger) throws SocketException {
            delegate.setSoLinger(on, linger);
        }

        @Override
        public void shutdownInput() throws IOException {
            delegate.shutdownInput();
        }

        @Override
        public void shutdownOutput() throws IOException {
            delegate.shutdownOutput();
        }

        @Override
        public boolean isClosed() {
            return closed.get() || delegate.isClosed();
        }

        @Override
        public boolean isConnected() {
            return delegate.isConnected();
        }

        @Override
        public InetAddress getInetAddress() {
            return delegate.getInetAddress();
        }

        @Override
        public SocketAddress getRemoteSocketAddress() {
            return delegate.getRemoteSocketAddress();
        }

        @Override
        public int getPort() {
            return delegate.getPort();
        }

        @Override
        public int getLocalPort() {
            return delegate.getLocalPort();
        }

        @Override
        public void close() throws IOException {
            if (!closed.compareAndSet(false, true)) {
                return;
            }
            try {
                delegate.close();
            } finally {
                if (cm != null && netCb != null) {
                    try { cm.unregisterNetworkCallback(netCb); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private final Context appContext;
    private final ConnectivityManager cm;
    private final WifiAwareManager awareManager;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final AtomicInteger msgSeq = new AtomicInteger(1);
    private final Object lock = new Object();

    private final Map<PeerHandle, AwarePeer> peersByHandle = new ConcurrentHashMap<>();
    private final Map<PeerHandle, ReadyWaiter> pendingReadyWaiters = new ConcurrentHashMap<>();

    private HandlerThread handlerThread;
    private Handler awareHandler;
    private ScheduledExecutorService watchdogExecutor;

    private WifiAwareSession awareSession;
    private SubscribeDiscoverySession subscribeSession;
    private volatile boolean attachInFlight = false;
    private volatile long lastAttemptMs = 0L;
    private volatile String statusSummary = "Stopped";

    public OmniAwareClient(Context ctx) {
        this.appContext = ctx.getApplicationContext();
        this.cm = (ConnectivityManager) appContext.getSystemService(Context.CONNECTIVITY_SERVICE);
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

    public List<AwarePeer> getDiscoveredPeers() {
        List<AwarePeer> list = new ArrayList<>(peersByHandle.values());
        Collections.sort(list, (a, b) -> a.name.compareToIgnoreCase(b.name));
        return list;
    }

    public AwarePeer findPeer(String agentId, String name) {
        String id = agentId != null ? agentId.trim() : "";
        String nm = name != null ? name.trim() : "";
        if (!id.isEmpty()) {
            for (AwarePeer p : peersByHandle.values()) {
                if (id.equals(p.deviceId)) {
                    return p;
                }
            }
        }
        if (!nm.isEmpty()) {
            for (AwarePeer p : peersByHandle.values()) {
                if (nm.equalsIgnoreCase(p.name)) {
                    return p;
                }
            }
        }
        return null;
    }

    public void start() {
        if (!running.compareAndSet(false, true)) {
            return;
        }
        if (!isHardwareSupported()) {
            statusSummary = "Không hỗ trợ Wi-Fi Aware";
            return;
        }
        handlerThread = new HandlerThread("aware-sub-cb");
        handlerThread.start();
        awareHandler = new Handler(handlerThread.getLooper());
        watchdogExecutor = Executors.newSingleThreadScheduledExecutor(r -> {
            Thread t = new Thread(r, "aware-sub-wdog");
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
        peersByHandle.clear();
        pendingReadyWaiters.clear();
        Handler h = awareHandler;
        if (h != null) {
            h.post(this::closeSessionInternal);
        }
        if (handlerThread != null) {
            handlerThread.quitSafely();
            handlerThread = null;
            awareHandler = null;
        }
        statusSummary = "Stopped";
    }

    private void watchdogTick() {
        if (!running.get() || !isHardwareSupported()) return;
        if (!hasRuntimePermission()) {
            statusSummary = "Thiếu quyền Nearby Wi-Fi / Location";
            return;
        }
        boolean avail = false;
        try {
            avail = awareManager.isAvailable();
        } catch (Throwable ignored) {}
        if (!avail) {
            statusSummary = "Wi-Fi Aware chưa sẵn sàng (bật Wi-Fi)";
            return;
        }
        synchronized (lock) {
            if (subscribeSession != null) {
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
            h.post(this::attachAndSubscribe);
        }
    }

    private void attachAndSubscribe() {
        if (!running.get() || awareManager == null) {
            synchronized (lock) { attachInFlight = false; }
            return;
        }
        try {
            closeSessionInternal();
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
                    startSubscribe(session);
                }

                @Override
                public void onAttachFailed() {
                    synchronized (lock) { attachInFlight = false; }
                    statusSummary = "Wi-Fi Aware attach thất bại";
                }

                @Override
                public void onAwareSessionTerminated() {
                    synchronized (lock) {
                        subscribeSession = null;
                        awareSession = null;
                        attachInFlight = false;
                    }
                    peersByHandle.clear();
                    statusSummary = "Đang nối lại Wi-Fi Aware...";
                }
            }, awareHandler);
        } catch (SecurityException se) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Thiếu quyền Nearby Wi-Fi";
        } catch (Throwable t) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Lỗi Aware: " + t.getMessage();
        }
    }

    private void startSubscribe(WifiAwareSession session) {
        try {
            SubscribeConfig cfg = new SubscribeConfig.Builder()
                    .setServiceName(SERVICE_NAME)
                    .setSubscribeType(SubscribeConfig.SUBSCRIBE_TYPE_PASSIVE)
                    .setTtlSec(0)
                    .build();
            session.subscribe(cfg, new DiscoverySessionCallback() {
                @Override
                public void onSubscribeStarted(SubscribeDiscoverySession sub) {
                    synchronized (lock) {
                        subscribeSession = sub;
                        attachInFlight = false;
                    }
                    statusSummary = "Đang quét Wi-Fi Aware P2P";
                    Log.i(TAG, "Subscribed to " + SERVICE_NAME);
                }

                @Override
                public void onSessionTerminated() {
                    synchronized (lock) {
                        subscribeSession = null;
                        attachInFlight = false;
                    }
                    peersByHandle.clear();
                    statusSummary = "Aware session terminated";
                }

                @Override
                public void onSessionConfigFailed() {
                    synchronized (lock) {
                        subscribeSession = null;
                        attachInFlight = false;
                    }
                    statusSummary = "Aware subscribe failed";
                }

                @Override
                public void onServiceDiscovered(
                        PeerHandle peerHandle,
                        byte[] serviceSpecificInfo,
                        List<byte[]> matchFilter
                ) {
                    handleDiscoveredPeer(peerHandle, serviceSpecificInfo);
                }

                @Override
                public void onServiceLost(PeerHandle peerHandle, int reason) {
                    if (peerHandle != null) {
                        peersByHandle.remove(peerHandle);
                    }
                }

                @Override
                public void onMessageReceived(PeerHandle peerHandle, byte[] message) {
                    handleIncomingMessage(peerHandle, message);
                }
            }, awareHandler);
        } catch (SecurityException se) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Thiếu quyền Nearby Wi-Fi";
        } catch (Throwable t) {
            synchronized (lock) { attachInFlight = false; }
            statusSummary = "Lỗi subscribe: " + t.getMessage();
        }
    }

    private void handleDiscoveredPeer(PeerHandle peerHandle, byte[] ssiBytes) {
        if (peerHandle == null) return;
        String ssi = (ssiBytes != null && ssiBytes.length > 0)
                ? new String(ssiBytes, StandardCharsets.UTF_8)
                : "";
        String id = "";
        String name = "";
        int adbPort = 0;
        int pxdrPort = 5567;
        for (String part : ssi.split(";")) {
            int eq = part.indexOf('=');
            if (eq <= 0) continue;
            String k = part.substring(0, eq).trim();
            String v = part.substring(eq + 1).trim();
            switch (k) {
                case "id":
                    id = v;
                    break;
                case "n":
                    name = v;
                    break;
                case "a":
                    try { adbPort = Integer.parseInt(v); } catch (NumberFormatException ignored) {}
                    break;
                case "p":
                    try { pxdrPort = Integer.parseInt(v); } catch (NumberFormatException ignored) {}
                    break;
                default:
                    break;
            }
        }
        peersByHandle.put(peerHandle, new AwarePeer(id, name, adbPort, pxdrPort, System.currentTimeMillis(), peerHandle));
    }

    private void handleIncomingMessage(PeerHandle peerHandle, byte[] message) {
        if (peerHandle == null || message == null) return;
        String msg = new String(message, StandardCharsets.UTF_8).trim();
        if (msg.startsWith("RDY:")) {
            int p = 0;
            try {
                p = Integer.parseInt(msg.substring(4).trim());
            } catch (NumberFormatException ignored) {}
            ReadyWaiter w = pendingReadyWaiters.get(peerHandle);
            if (w != null && p > 0 && p <= 65535) {
                w.port = p;
                w.latch.countDown();
            }
        }
    }

    /**
     * Opens an ORLY v1 tunneled TCP Socket directly over a Wi-Fi Aware NDP to `targetPort`
     * on the publishing peer (bypassing any Wi-Fi router / Mesh BSSID isolation).
     */
    public Socket openTunnel(AwarePeer peer, int targetPort, int timeoutMs) throws IOException {
        if (Build.VERSION.SDK_INT < 29 || cm == null) {
            throw new IOException("Wi-Fi Aware không khả dụng trên phiên bản Android này");
        }
        if (peer == null || peer.handle == null) {
            throw new IOException("Thiếu peer Wi-Fi Aware");
        }
        if (targetPort < 1024 || targetPort > 65535) {
            throw new IOException("targetPort không hợp lệ cho Aware tunnel: " + targetPort);
        }
        SubscribeDiscoverySession sub;
        synchronized (lock) {
            sub = subscribeSession;
        }
        if (sub == null) {
            throw new IOException("Wi-Fi Aware Subscribe session chưa sẵn sàng");
        }

        // Step 1: Send L2 DIAL message & wait for RDY:<bridgePort>
        ReadyWaiter rdyWaiter = new ReadyWaiter();
        pendingReadyWaiters.put(peer.handle, rdyWaiter);
        try {
            sub.sendMessage(peer.handle, msgSeq.getAndIncrement(), "DIAL".getBytes(StandardCharsets.UTF_8));
            int l2WaitMs = Math.max(1500, Math.min(timeoutMs, 5000));
            try {
                if (!rdyWaiter.latch.await(l2WaitMs, TimeUnit.MILLISECONDS)) {
                    throw new IOException("Hết thời gian chờ phản hồi RDY qua Wi-Fi Aware từ " + peer.name);
                }
            } catch (InterruptedException ie) {
                Thread.currentThread().interrupt();
                throw new IOException("Interrupted waiting Wi-Fi Aware RDY", ie);
            }
        } finally {
            pendingReadyWaiters.remove(peer.handle, rdyWaiter);
        }

        int rdyPort = rdyWaiter.port;
        if (rdyPort <= 0) {
            throw new IOException("Cổng Aware bridge không hợp lệ: " + rdyPort);
        }

        // Step 2: Request Initiator NDP and extract peer IPv6 address + port
        final CountDownLatch ndpLatch = new CountDownLatch(1);
        final Network[] resolvedNet = new Network[1];
        final WifiAwareNetworkInfo[] resolvedInfo = new WifiAwareNetworkInfo[1];
        final boolean[] failed = new boolean[]{false};

        ConnectivityManager.NetworkCallback cb = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onCapabilitiesChanged(Network network, NetworkCapabilities nc) {
                if (nc == null) return;
                TransportInfo ti = nc.getTransportInfo();
                if (ti instanceof WifiAwareNetworkInfo) {
                    WifiAwareNetworkInfo info = (WifiAwareNetworkInfo) ti;
                    if (info.getPeerIpv6Addr() != null) {
                        resolvedNet[0] = network;
                        resolvedInfo[0] = info;
                        ndpLatch.countDown();
                    }
                }
            }

            @Override
            public void onUnavailable() {
                failed[0] = true;
                ndpLatch.countDown();
            }

            @Override
            public void onLost(Network network) {
                if (resolvedNet[0] == null) {
                    failed[0] = true;
                    ndpLatch.countDown();
                }
            }
        };

        boolean handedOff = false;
        try {
            WifiAwareNetworkSpecifier spec = new WifiAwareNetworkSpecifier.Builder(sub, peer.handle).build();
            NetworkRequest req = new NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI_AWARE)
                    .setNetworkSpecifier(spec)
                    .build();
            cm.requestNetwork(req, cb, 8_000);

            try {
                if (!ndpLatch.await(8_500L, TimeUnit.MILLISECONDS)) {
                    throw new IOException("Hết thời gian thiết lập Wi-Fi Aware NDP với " + peer.name);
                }
            } catch (InterruptedException ie) {
                Thread.currentThread().interrupt();
                throw new IOException("Interrupted waiting Wi-Fi Aware NDP", ie);
            }

            Network net = resolvedNet[0];
            WifiAwareNetworkInfo info = resolvedInfo[0];
            if (failed[0] || net == null || info == null || info.getPeerIpv6Addr() == null) {
                throw new IOException("Không thiết lập được kênh IPv6 Wi-Fi Aware P2P");
            }

            Inet6Address peerAddr = info.getPeerIpv6Addr();
            int connectPort = (info.getPort() > 0 && info.getPort() <= 65535) ? info.getPort() : rdyPort;

            Socket rawSock = net.getSocketFactory().createSocket();
            try {
                rawSock.setTcpNoDelay(true);
                rawSock.setKeepAlive(true);
                try { rawSock.setReceiveBufferSize(512 * 1024); rawSock.setSendBufferSize(256 * 1024); } catch (Throwable ignored) {}
                rawSock.connect(new InetSocketAddress(peerAddr, connectPort), 5_000);
                LanRelayClient.handshakeTcpTunnelOnSocket(rawSock, "127.0.0.1", targetPort, 5_000);
                handedOff = true;
                return new AwareTunnelSocket(rawSock, cm, cb);
            } catch (Throwable err) {
                try { rawSock.close(); } catch (IOException ignored) {}
                if (err instanceof IOException) throw (IOException) err;
                throw new IOException("Aware P2P tunnel error: " + err.getMessage(), err);
            }
        } catch (SecurityException se) {
            throw new IOException("Thiếu quyền Wi-Fi Aware: " + se.getMessage(), se);
        } finally {
            if (!handedOff) {
                try { cm.unregisterNetworkCallback(cb); } catch (Throwable ignored) {}
            }
        }
    }

    private void closeSessionInternal() {
        synchronized (lock) {
            if (subscribeSession != null) {
                try { subscribeSession.close(); } catch (Throwable ignored) {}
                subscribeSession = null;
            }
            if (awareSession != null) {
                try { awareSession.close(); } catch (Throwable ignored) {}
                awareSession = null;
            }
            attachInFlight = false;
        }
    }
}
