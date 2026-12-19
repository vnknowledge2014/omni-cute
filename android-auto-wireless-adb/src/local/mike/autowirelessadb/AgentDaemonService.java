package local.mike.autowirelessadb;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.util.Log;
import android.widget.Toast;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Background/Foreground daemon hosting:
 * - PXDR v2 Continuity peer (:5567)
 * - MockLocationEngine
 * - 127.0.0.1:5568 UDP bridge from udp-mirror-server.jar (OGPS / ODIS / OOPN)
 * - Periodic Wi-Fi + adb_wifi_enabled watch and beacon update loop
 */
public class AgentDaemonService extends Service {
    private static final String TAG = "OmniAgentDaemon";
    private static final String CHANNEL_DAEMON = "omni_agent_daemon";
    private static final String CHANNEL_HANDOFF = "omni_agent_handoff";
    private static final int NOTIF_ID_DAEMON = 5567;
    private static final AtomicInteger handoffNotifSeq = new AtomicInteger(6000);

    public interface StatusListener {
        void onAgentStatusChanged();
    }

    private static final Object sharedLock = new Object();
    private static volatile Context sharedAppContext;
    private static volatile AgentContinuityPeer sharedPeer;
    private static volatile MockLocationEngine sharedMockGps;
    private static volatile AwareP2pBridge sharedAwareBridge;
    private static volatile OutboundRelayClient sharedRelayClient;
    private static volatile WifiDirectGroupBridge sharedDirectBridge;
    private static volatile AgentDaemonService activeService;
    private static final CopyOnWriteArrayList<StatusListener> statusListeners = new CopyOnWriteArrayList<>();

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final AtomicBoolean bridgeRunning = new AtomicBoolean(false);
    private volatile DatagramSocket bridgeSocket;
    private WifiManager.WifiLock wifiLock;
    private volatile String lastDaemonNotifStatus = "";
    private Thread bridgeThread;
    private ScheduledExecutorService watchExecutor;
    private ConnectivityManager.NetworkCallback wifiCallback;

    public static Context getAppContext() {
        return sharedAppContext;
    }

    public static boolean isServiceRunning() {
        return activeService != null;
    }

    public static AgentContinuityPeer getContinuityPeer() {
        return sharedPeer;
    }

    public static MockLocationEngine getMockLocationEngine() {
        return sharedMockGps;
    }

    public static AwareP2pBridge getAwareBridge() {
        return sharedAwareBridge;
    }

    public static OutboundRelayClient getOutboundRelayClient() {
        return sharedRelayClient;
    }

    public static WifiDirectGroupBridge getDirectBridge() {
        return sharedDirectBridge;
    }

    public static WifiDirectGroupBridge ensureDirectBridge(Context context) {
        if (context == null) return sharedDirectBridge;
        Context appCtx = context.getApplicationContext();
        synchronized (sharedLock) {
            if (sharedDirectBridge == null) {
                sharedDirectBridge = new WifiDirectGroupBridge(appCtx);
            }
            return sharedDirectBridge;
        }
    }

    public static void toggleWifiDirectGroup(Context context) {
        WifiDirectGroupBridge bridge = ensureDirectBridge(context);
        if (bridge == null) return;
        if (bridge.isStartingOrActive()) {
            bridge.stopGroup();
        } else {
            bridge.startGroup();
        }
    }

    public static void addStatusListener(StatusListener l) {
        if (l != null) statusListeners.addIfAbsent(l);
    }

    public static void removeStatusListener(StatusListener l) {
        statusListeners.remove(l);
    }

    public static void notifyStatusListeners() {
        for (StatusListener l : statusListeners) {
            try {
                l.onAgentStatusChanged();
            } catch (Throwable ignored) {}
        }
    }

    public static AgentContinuityPeer ensureContinuityPeer(Context context) {
        if (context == null) return sharedPeer;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;
        synchronized (sharedLock) {
            if (sharedMockGps == null) {
                sharedMockGps = new MockLocationEngine(appCtx);
            }
            if (sharedPeer == null) {
                AgentContinuityPeer peer = new AgentContinuityPeer(appCtx, PxdrProtocol.DEFAULT_PORT, createPeerListener(appCtx));
                peer.setAdbPort(AdbAutoEnabler.detectAdbPort(appCtx));
                try {
                    peer.start();
                    sharedPeer = peer;
                } catch (IOException e) {
                    Log.e(TAG, "Failed to start PXDR peer: " + e.getMessage());
                }
            }
            return sharedPeer;
        }
    }

    public static MockLocationEngine ensureMockLocationEngine(Context context) {
        if (context == null) return sharedMockGps;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;
        synchronized (sharedLock) {
            if (sharedMockGps == null) {
                sharedMockGps = new MockLocationEngine(appCtx);
            }
            return sharedMockGps;
        }
    }

    public static void ensureStarted(Context context) {
        if (context == null || !AdbAutoEnabler.isUserUnlocked(context)) return;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;
        ensureContinuityPeer(appCtx);

        Intent intent = new Intent(appCtx, AgentDaemonService.class);
        try {
            appCtx.startForegroundService(intent);
        } catch (Throwable t) {
            Log.w(TAG, "startForegroundService deferred/restricted: " + t.getMessage());
            try {
                appCtx.startService(intent);
            } catch (Throwable ignored) {}
        }
    }

    public static void restartDaemon(Context context) {
        if (context == null) return;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;
        try {
            appCtx.stopService(new Intent(appCtx, AgentDaemonService.class));
        } catch (Throwable ignored) {}
        synchronized (sharedLock) {
            if (sharedAwareBridge != null) {
                sharedAwareBridge.stop();
                sharedAwareBridge = null;
            }
            if (sharedRelayClient != null) {
                sharedRelayClient.stop();
                sharedRelayClient = null;
            }
            if (sharedDirectBridge != null) {
                sharedDirectBridge.stopGroup();
                sharedDirectBridge = null;
            }
            if (sharedPeer != null) {
                sharedPeer.stop();
                sharedPeer = null;
            }
        }
        ensureStarted(appCtx);
    }

    @Override
    public void onCreate() {
        super.onCreate();
        activeService = this;
        sharedAppContext = getApplicationContext();

        createNotificationChannels();
        startForeground(NOTIF_ID_DAEMON, buildDaemonNotification());

        acquireWifiLock();
        ensureMockLocationEngine(this);
        AgentContinuityPeer initPeer = ensureContinuityPeer(this);
        ensureP2pAndRelay(this, initPeer);
        AdbAutoEnabler.ensureSecureAccessibilityEnabled(this);
        SecureUiAccessibilityService.setStateListener((json, force) -> {
            AgentContinuityPeer peer = ensureContinuityPeer(this);
            if (peer != null) {
                peer.broadcastSecureUi(json);
            }
        });

        startLocalUdpBridge();
        registerWifiRoamingCallback();
        startPeriodicWatch();
        updateDaemonNotification();
        notifyStatusListeners();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        acquireWifiLock();
        startForeground(NOTIF_ID_DAEMON, buildDaemonNotification());
        AgentContinuityPeer peer = ensureContinuityPeer(this);
        if (peer != null) {
            peer.setAdbPort(AdbAutoEnabler.detectAdbPort(this));
            peer.announceNow();
        }
        updateDaemonNotification();
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        if (activeService == this) {
            activeService = null;
        }
        bridgeRunning.set(false);
        if (bridgeSocket != null) {
            bridgeSocket.close();
            bridgeSocket = null;
        }
        if (watchExecutor != null) {
            watchExecutor.shutdownNow();
            watchExecutor = null;
        }
        releaseWifiLock();
        unregisterWifiRoamingCallback();
        synchronized (sharedLock) {
            if (sharedAwareBridge != null) {
                sharedAwareBridge.stop();
                sharedAwareBridge = null;
            }
            if (sharedRelayClient != null) {
                sharedRelayClient.stop();
                sharedRelayClient = null;
            }
            if (sharedDirectBridge != null) {
                sharedDirectBridge.stopGroup();
                sharedDirectBridge = null;
            }
        }
        if (sharedMockGps != null) {
            sharedMockGps.stopMocking();
        }
        super.onDestroy();
        notifyStatusListeners();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void startPeriodicWatch() {
        if (watchExecutor != null) return;
        watchExecutor = Executors.newSingleThreadScheduledExecutor(r -> {
            Thread t = new Thread(r, "omni-agent-watch");
            t.setDaemon(true);
            return t;
        });
        watchExecutor.scheduleAtFixedRate(() -> {
            try {
                if (!AdbAutoEnabler.isAutoWatchSuppressed()) {
                    if (AdbAutoEnabler.isWifiConnected(this)
                            && AdbAutoEnabler.hasWriteSecureSettings(this)
                            && !AdbAutoEnabler.isAdbWifiEnabled(this)
                            && AdbAutoEnabler.detectAdbPort(this) <= 0) {
                        AdbAutoEnabler.setAdbWifiEnabled(this, true);
                    }
                    if (AdbAutoEnabler.hasWriteSecureSettings(this)
                            && !AdbAutoEnabler.isSecureAccessibilityEnabled(this)) {
                        AdbAutoEnabler.ensureSecureAccessibilityEnabled(this);
                    }
                }
                if (AdbAutoEnabler.isWifiConnected(this)) {
                    acquireWifiLock();
                }
                AgentContinuityPeer peer = sharedPeer;
                int curAdbPort = AdbAutoEnabler.detectAdbPort(this);
                int curPxdrPort = PxdrProtocol.DEFAULT_PORT;
                if (peer != null) {
                    peer.refreshWifiNetwork();
                    peer.setAdbPort(curAdbPort);
                    if (peer.getBoundTcpPort() > 0) {
                        curPxdrPort = peer.getBoundTcpPort();
                    }
                    AwareP2pBridge ab = sharedAwareBridge;
                    if (ab != null) {
                        ab.updateMetadata(peer.getSelfId(), peer.getSelfName(), curAdbPort, curPxdrPort);
                    }
                    OutboundRelayClient rc = sharedRelayClient;
                    if (rc != null) {
                        rc.updatePorts(curAdbPort, curPxdrPort);
                        syncLanRelayFromPeers(rc, peer.getPeers());
                    }
                }
                updateDaemonNotification();
                notifyStatusListeners();
            } catch (Throwable t) {
                Log.w(TAG, "Watch tick error: " + t.getMessage());
            }
        }, 5L, 10L, TimeUnit.SECONDS);
    }

    private void startLocalUdpBridge() {
        if (!bridgeRunning.compareAndSet(false, true)) return;
        bridgeThread = new Thread(this::localUdpBridgeLoop, "pxdr-local-5568");
        bridgeThread.setDaemon(true);
        bridgeThread.start();
    }

    private void localUdpBridgeLoop() {
        byte[] buf = new byte[8192];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);

        while (bridgeRunning.get()) {
            DatagramSocket sock = bridgeSocket;
            if (sock == null || sock.isClosed()) {
                try {
                    InetAddress loopback = InetAddress.getByAddress(new byte[]{127, 0, 0, 1});
                    sock = new DatagramSocket(null);
                    sock.setReuseAddress(true);
                    sock.bind(new InetSocketAddress(loopback, PxdrProtocol.LOCAL_BRIDGE_PORT));
                    sock.setSoTimeout(2000);
                    bridgeSocket = sock;
                    Log.i(TAG, "Local UDP bridge listening on 127.0.0.1:" + PxdrProtocol.LOCAL_BRIDGE_PORT);
                } catch (Throwable t) {
                    Log.w(TAG, "Local UDP bridge bind retry: " + t.getMessage());
                    AdbAutoEnabler.sleepQuietly(2000L);
                    continue;
                }
            }

            try {
                pkt.setLength(buf.length);
                sock.receive(pkt);
                handleLocalBridgeDatagram(buf, pkt.getLength());
            } catch (SocketTimeoutException ignored) {
            } catch (IOException e) {
                if (!bridgeRunning.get()) break;
                if (bridgeSocket != null) {
                    bridgeSocket.close();
                    bridgeSocket = null;
                }
            }
        }
    }

    private void handleLocalBridgeDatagram(byte[] buf, int len) {
        if (len < 8) return;
        int magic = PxdrProtocol.getIntBE(buf, 0);

        if (magic == PxdrProtocol.MAGIC_OGPS) {
            PxdrProtocol.OgpsFix fix = PxdrProtocol.parseOgpsPacket(buf, len);
            if (fix != null) {
                MockLocationEngine gps = ensureMockLocationEngine(this);
                if (gps != null) {
                    gps.applyFix(fix.lat, fix.lon, 0.0, fix.accMeters, 0.0f, fix.bearingDeg, fix.enabled);
                    notifyStatusListeners();
                }
            }
        } else if (magic == PxdrProtocol.MAGIC_ODIS) {
            int strLen = PxdrProtocol.getIntBE(buf, 4);
            if (strLen > 0 && strLen <= 4096 && 8 + strLen <= len) {
                String notifKey = new String(buf, 8, strLen, StandardCharsets.UTF_8);
                NotifBridgeService.dismissByKey(notifKey);
            }
        } else if (magic == PxdrProtocol.MAGIC_OOPN) {
            int strLen = PxdrProtocol.getIntBE(buf, 4);
            if (strLen > 0 && strLen <= 4096 && 8 + strLen <= len) {
                String raw = new String(buf, 8, strLen, StandardCharsets.UTF_8);
                int nl = raw.indexOf('\n');
                String pkg = nl >= 0 ? raw.substring(0, nl).trim() : raw.trim();
                String key = nl >= 0 ? raw.substring(nl + 1).trim() : "";
                NotifBridgeService.openByKey(key, pkg);
            }
        } else if (magic == PxdrProtocol.MAGIC_OSEC) {
            PxdrProtocol.OsecState osec = PxdrProtocol.parseOsecPacket(buf, len);
            if (osec != null) {
                SecureUiAccessibilityService.updateServerOsecState(
                        osec.secureScreen,
                        osec.keyguardLocked,
                        osec.dispW,
                        osec.dispH
                );
            }
        }
    }

    private static AgentContinuityPeer.Listener createPeerListener(Context appCtx) {
        Handler main = new Handler(Looper.getMainLooper());
        final int[] lastPeerCount = new int[]{0};
        return new AgentContinuityPeer.Listener() {
            @Override
            public void onPeersChanged(List<AgentContinuityPeer.PeerInfo> peers) {
                OutboundRelayClient rc = sharedRelayClient;
                if (rc != null) {
                    syncLanRelayFromPeers(rc, peers);
                }
                AgentDaemonService svc = activeService;
                if (svc != null) svc.updateDaemonNotification();
                notifyStatusListeners();
                int curCount = peers != null ? peers.size() : 0;
                if (curCount > lastPeerCount[0] && SecureUiAccessibilityService.isConnected()) {
                    SecureUiAccessibilityService.emitIfActiveOrLocked();
                }
                lastPeerCount[0] = curCount;
            }

            @Override
            public void onClipboardTextReceived(String fromName, String text) {
                main.post(() -> Toast.makeText(
                        appCtx,
                        "Clipboard từ " + fromName,
                        Toast.LENGTH_SHORT
                ).show());
            }

            @Override
            public void onClipboardImageReceived(String fromName, Uri imageUri, int width, int height, long size) {
                String title = "Ảnh Clipboard từ " + fromName;
                String body = "Đã lưu Pictures/OmniDrop & copy ảnh (" + formatBytes(size) + ")";
                postClickableUriNotification(appCtx, title, body, imageUri, "image/png");
                main.post(() -> Toast.makeText(appCtx, title, Toast.LENGTH_SHORT).show());
            }

            @Override
            public void onFileReceived(String fromName, String filename, String mime, Uri savedUri, long size) {
                String folder = PxdrProtocol.isImageFilename(filename) ? "Pictures/OmniDrop"
                        : (PxdrProtocol.isVideoFilename(filename) ? "Movies/OmniDrop" : "Download/OmniDrop");
                String title = "OmniDrop từ " + fromName;
                String body = filename + " (" + formatBytes(size) + ") → " + folder;
                postClickableUriNotification(appCtx, title, body, savedUri, mime);
                main.post(() -> Toast.makeText(appCtx, "Đã nhận " + filename + " (" + fromName + ")", Toast.LENGTH_SHORT).show());
            }

            @Override
            public void onUrlHandoff(String fromName, String url, String title, boolean autoOpen) {
                Intent viewIntent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                viewIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                boolean opened = false;
                if (autoOpen) {
                    try {
                        appCtx.startActivity(viewIntent);
                        opened = true;
                    } catch (Throwable ignored) {}
                }
                if (!opened) {
                    String nTitle = (title != null && !title.isEmpty()) ? title : ("Liên kết từ " + fromName);
                    postClickableUrlNotification(appCtx, nTitle, url, viewIntent);
                }
            }

            @Override
            public void onNotifRemove(String fromName, String notifKey) {
                NotifBridgeService.dismissByKey(notifKey);
            }

            @Override
            public void onNotifAction(String fromName, String notifKey, String pkg, String action, String replyText) {
                if ("reply".equalsIgnoreCase(action)) {
                    NotifBridgeService.replyByKey(notifKey, replyText);
                } else {
                    NotifBridgeService.openByKey(notifKey, pkg);
                }
            }

            @Override
            public void onGpsFix(String fromName, double lat, double lon, double alt, float acc, float speed, float bearing, boolean enabled) {
                MockLocationEngine gps = ensureMockLocationEngine(appCtx);
                if (gps != null) {
                    gps.applyFix(lat, lon, alt, acc, speed, bearing, enabled);
                    notifyStatusListeners();
                }
            }

            @Override
            public void onHapticEvent(String fromName, int kind, int durationMs, int intensity) {
                Log.d(TAG, "Haptic event from " + fromName + " kind=" + kind + " dur=" + durationMs);
            }

            @Override
            public void onSecureUiAction(
                    String fromName,
                    String action,
                    int nodeId,
                    double nx,
                    double ny,
                    boolean submit,
                    int globalAction,
                    String secretText
            ) {
                SecureUiAccessibilityService.dispatchRemoteAction(
                        action,
                        nodeId,
                        nx,
                        ny,
                        submit,
                        globalAction,
                        secretText
                );
            }
        };
    }

    private void createNotificationChannels() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (nm == null) return;

        NotificationChannel daemon = new NotificationChannel(
                CHANNEL_DAEMON,
                "Omni Agent Background",
                NotificationManager.IMPORTANCE_LOW
        );
        daemon.setDescription("Auto Wireless ADB, PXDR Continuity & Mock GPS daemon");
        daemon.setShowBadge(false);
        nm.createNotificationChannel(daemon);

        NotificationChannel handoff = new NotificationChannel(
                CHANNEL_HANDOFF,
                "OmniDrop & URL Handoff",
                NotificationManager.IMPORTANCE_HIGH
        );
        handoff.setDescription("Incoming OmniDrop files, images, and browser handoffs");
        nm.createNotificationChannel(handoff);
    }

    private String buildDaemonStatusText() {
        boolean adbOn = AdbAutoEnabler.isAdbWifiEnabled(this);
        AgentContinuityPeer peer = sharedPeer;
        int peerCount = peer != null ? peer.getPeers().size() : 0;
        MockLocationEngine gps = sharedMockGps;
        boolean gpsOn = gps != null && gps.isActive();

        return "ADB Wi-Fi: " + (adbOn ? "ON" : "OFF")
                + " • PXDR: " + peerCount
                + (sharedAwareBridge != null && sharedAwareBridge.getStatusSummary().startsWith("Publishing") ? " • Aware" : "")
                + (sharedRelayClient != null && sharedRelayClient.isAnyRelayConnected() ? " • ORLYv2" : "")
                + (gpsOn ? " • GPS" : "");
    }

    private static void ensureP2pAndRelay(Context context, AgentContinuityPeer peer) {
        if (context == null || peer == null) return;
        Context appCtx = context.getApplicationContext();
        int curAdbPort = AdbAutoEnabler.detectAdbPort(appCtx);
        int curPxdrPort = peer.getBoundTcpPort() > 0 ? peer.getBoundTcpPort() : PxdrProtocol.DEFAULT_PORT;
        synchronized (sharedLock) {
            if (sharedAwareBridge == null) {
                AwareP2pBridge ab = new AwareP2pBridge(appCtx);
                ab.updateMetadata(peer.getSelfId(), peer.getSelfName(), curAdbPort, curPxdrPort);
                ab.start();
                sharedAwareBridge = ab;
            } else {
                sharedAwareBridge.updateMetadata(peer.getSelfId(), peer.getSelfName(), curAdbPort, curPxdrPort);
            }
            if (sharedRelayClient == null) {
                OutboundRelayClient rc = new OutboundRelayClient(appCtx, peer);
                rc.updatePorts(curAdbPort, curPxdrPort);
                rc.start();
                syncLanRelayFromPeers(rc, peer.getPeers());
                sharedRelayClient = rc;
            } else {
                sharedRelayClient.updatePorts(curAdbPort, curPxdrPort);
                syncLanRelayFromPeers(sharedRelayClient, peer.getPeers());
            }
        }
    }

    private static void syncLanRelayFromPeers(OutboundRelayClient rc, List<AgentContinuityPeer.PeerInfo> peers) {
        if (rc == null) return;
        AgentContinuityPeer.PeerInfo relayPeer = null;
        if (peers != null) {
            for (AgentContinuityPeer.PeerInfo p : peers) {
                if (p != null && p.isRelayCapable()) {
                    relayPeer = p;
                    break;
                }
            }
        }
        if (relayPeer != null) {
            rc.setLanRelayTarget(relayPeer.ip, relayPeer.relayPort, relayPeer.name);
        } else {
            rc.setLanRelayTarget("", 0, "");
        }
    }

    private Notification buildDaemonNotification(String status) {
        Intent openIntent = new Intent(this, MainActivity.class);
        PendingIntent pi = PendingIntent.getActivity(
                this,
                0,
                openIntent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        lastDaemonNotifStatus = status;
        return new Notification.Builder(this, CHANNEL_DAEMON)
                .setSmallIcon(R.drawable.ic_notif)
                .setContentTitle("Omni Agent")
                .setContentText(status)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(pi)
                .build();
    }

    private Notification buildDaemonNotification() {
        return buildDaemonNotification(buildDaemonStatusText());
    }

    private void updateDaemonNotification() {
        try {
            String status = buildDaemonStatusText();
            if (status.equals(lastDaemonNotifStatus)) {
                return;
            }
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.notify(NOTIF_ID_DAEMON, buildDaemonNotification(status));
            }
        } catch (Throwable ignored) {}
    }

    private void registerWifiRoamingCallback() {
        if (wifiCallback != null) return;
        try {
            ConnectivityManager cm = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
            if (cm == null) return;
            NetworkRequest req = new NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .build();
            ConnectivityManager.NetworkCallback cb = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    onWifiNetworkChanged();
                }

                @Override
                public void onLinkPropertiesChanged(Network network, LinkProperties linkProperties) {
                    onWifiNetworkChanged();
                }
            };
            cm.registerNetworkCallback(req, cb);
            wifiCallback = cb;
        } catch (Throwable ignored) {}
    }

    private void unregisterWifiRoamingCallback() {
        ConnectivityManager.NetworkCallback cb = wifiCallback;
        wifiCallback = null;
        if (cb == null) return;
        try {
            ConnectivityManager cm = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
            if (cm != null) cm.unregisterNetworkCallback(cb);
        } catch (Throwable ignored) {}
    }

    private void onWifiNetworkChanged() {
        try {
            AgentContinuityPeer peer = sharedPeer;
            int adbPort = AdbAutoEnabler.detectAdbPort(this);
            if (peer != null) {
                peer.refreshWifiNetwork();
                peer.setAdbPort(adbPort);
                peer.announceNow();
                OutboundRelayClient rc = sharedRelayClient;
                if (rc != null) {
                    int pxdrPort = peer.getBoundTcpPort() > 0 ? peer.getBoundTcpPort() : PxdrProtocol.DEFAULT_PORT;
                    rc.updatePorts(adbPort, pxdrPort);
                }
            }
            notifyStatusListeners();
        } catch (Throwable ignored) {}
    }

    private void acquireWifiLock() {
        try {
            if (wifiLock == null) {
                WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "OmniAgent:WifiLowLatency");
                    wifiLock.setReferenceCounted(false);
                }
            }
            if (wifiLock != null && !wifiLock.isHeld()) {
                wifiLock.acquire();
            }
        } catch (Throwable ignored) {}
    }

    private void releaseWifiLock() {
        try {
            if (wifiLock != null && wifiLock.isHeld()) {
                wifiLock.release();
            }
        } catch (Throwable ignored) {}
    }

    private static void postClickableUriNotification(Context ctx, String title, String body, Uri uri, String mime) {
        try {
            NotificationManager nm = ctx.getSystemService(NotificationManager.class);
            if (nm == null) return;
            PendingIntent pi = null;
            if (uri != null) {
                Intent view = new Intent(Intent.ACTION_VIEW);
                view.setDataAndType(uri, (mime != null && !mime.isEmpty()) ? mime : "*/*");
                view.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
                pi = PendingIntent.getActivity(
                        ctx,
                        handoffNotifSeq.get(),
                        view,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
                );
            }
            Notification.Builder b = new Notification.Builder(ctx, CHANNEL_HANDOFF)
                    .setSmallIcon(R.drawable.ic_notif)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setAutoCancel(true);
            if (pi != null) b.setContentIntent(pi);
            nm.notify(handoffNotifSeq.incrementAndGet(), b.build());
        } catch (Throwable ignored) {}
    }

    private static void postClickableUrlNotification(Context ctx, String title, String url, Intent viewIntent) {
        try {
            NotificationManager nm = ctx.getSystemService(NotificationManager.class);
            if (nm == null) return;
            PendingIntent pi = PendingIntent.getActivity(
                    ctx,
                    handoffNotifSeq.get(),
                    viewIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
            );
            Notification n = new Notification.Builder(ctx, CHANNEL_HANDOFF)
                    .setSmallIcon(R.drawable.ic_notif)
                    .setContentTitle(title)
                    .setContentText(url)
                    .setAutoCancel(true)
                    .setContentIntent(pi)
                    .build();
            nm.notify(handoffNotifSeq.incrementAndGet(), n);
        } catch (Throwable ignored) {}
    }

    private static String formatBytes(long bytes) {
        if (bytes < 1024) return bytes + " B";
        if (bytes < 1024 * 1024) return String.format(Locale.US, "%.1f KB", bytes / 1024.0);
        return String.format(Locale.US, "%.1f MB", bytes / (1024.0 * 1024.0));
    }
}
