package local.mike.pixel3controller.agent;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.Manifest;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.BatteryManager;
import android.os.StatFs;
import java.io.File;
import java.net.Socket;
import java.util.Map;
import local.mike.pixel3controller.core.ApplianceProtocol;
import local.mike.pixel3controller.core.PixelHardwareProfile;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.SocketTimeoutException;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

import local.mike.pixel3controller.MainActivity;
import local.mike.pixel3controller.R;
import local.mike.pixel3controller.VmSessionService;
import local.mike.pixel3controller.WifiNetworkHelper;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.PxdrProtocol;

/**
 * Background/Foreground Agent daemon sharing the single unified :5567 ContinuityPeer
 * from VmSessionService. Only runs when AgentModePrefs.isAgentModeEnabled(ctx) is true.
 * Hosts:
 * - MockLocationEngine (GPS injection)
 * - 127.0.0.1:5568 UDP bridge from udp-mirror-server.jar (OGPS / ODIS / OOPN / OSEC)
 * - AwareP2pBridge (Wi-Fi Aware NAN P2P responder)
 * - OutboundRelayClient (ORLY v2 LAN + Cloud reverse relay)
 * - WifiDirectGroupBridge (on-demand Autonomous GO)
 * - Periodic Wi-Fi + adb_wifi_enabled + SecureUiAccessibility watch loop
 */
public class AgentDaemonService extends Service {
    private static final String TAG = "OmniAgentDaemon";
    private static final String CHANNEL_DAEMON = "omni_agent_daemon";
    private static final int NOTIF_ID_DAEMON = 5567;

    public interface StatusListener {
        void onAgentStatusChanged();
    }

    private static final class Api34Fgs {
        static void startForegroundDynamic(Service svc, int id, Notification n) {
            int fgsTypes = ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC;
            if (svc.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                fgsTypes |= ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA;
            }
            if (svc.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                fgsTypes |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
            }
            svc.startForeground(id, n, fgsTypes);
        }
    }

    private static final Object sharedLock = new Object();
    private static volatile Context sharedAppContext;
    private static volatile MockLocationEngine sharedMockGps;
    private static volatile AwareP2pBridge sharedAwareBridge;
    private static volatile OutboundRelayClient sharedRelayClient;
    private static volatile WifiDirectGroupBridge sharedDirectBridge;
    private static volatile ApplianceCameraController sharedCameraCtrl;
    private static volatile ApplianceProtocol.ApplianceHttpServer sharedApplianceServer;
    private static volatile boolean cachedRootDaemonUp = false;
    private static volatile long lastRootProbeMs = 0L;
    private static volatile AgentDaemonService activeService;
    private static volatile int lastObservedPeerCount = 0;
    private static final CopyOnWriteArrayList<StatusListener> statusListeners = new CopyOnWriteArrayList<>();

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

    public static ApplianceCameraController ensureCameraController(Context context) {
        if (context == null) return sharedCameraCtrl;
        Context appCtx = context.getApplicationContext();
        synchronized (sharedLock) {
            if (sharedCameraCtrl == null) {
                sharedCameraCtrl = new ApplianceCameraController(appCtx);
            }
            return sharedCameraCtrl;
        }
    }

    public static int getBoundAppliancePort() {
        ApplianceProtocol.ApplianceHttpServer srv = sharedApplianceServer;
        return (srv != null && srv.isRunning()) ? srv.getBoundPort() : 0;
    }

    public static boolean detectHeadlessRootDaemon() {
        long now = System.currentTimeMillis();
        if (now - lastRootProbeMs < 5000L) {
            return cachedRootDaemonUp;
        }
        lastRootProbeMs = now;
        boolean up = false;
        try {
            if (new File("/data/adb/omni-cute/daemon.pid").exists()) {
                up = true;
            }
        } catch (Throwable ignored) {}
        if (!up) {
            try (Socket s = new Socket()) {
                s.connect(new InetSocketAddress("127.0.0.1", ApplianceProtocol.DEFAULT_HEADLESS_PORT), 250);
                up = true;
            } catch (Throwable ignored) {}
        }
        cachedRootDaemonUp = up;
        return up;
    }

    public static ApplianceProtocol.DevicePrivilegeTier currentPrivilegeTier(Context ctx) {
        boolean rootUp = detectHeadlessRootDaemon();
        boolean adbOn = ctx != null && AdbAutoEnabler.isAdbWifiEnabled(ctx);
        boolean isDo = ctx != null && DeviceOwnerManager.isDeviceOwner(ctx);
        return ApplianceProtocol.DevicePrivilegeTier.detect(rootUp, adbOn, isDo);
    }

    public static PixelHardwareProfile currentHardwareProfile() {
        return PixelHardwareProfile.lookup(Build.DEVICE);
    }

    public static void reloadCloudRelayConfig() {
        OutboundRelayClient rc = sharedRelayClient;
        if (rc != null) {
            rc.reloadCloudConfig();
        }
        notifyStatusListeners();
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
        if (context == null) return;
        if (!AgentModePrefs.isAgentModeEnabled(context)) return;
        if (!AdbAutoEnabler.isUserUnlocked(context)) return;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;

        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(appCtx);
        if (peer != null) {
            peer.setAgentAdvertising(true, AdbAutoEnabler.detectAdbPort(appCtx));
        }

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

    public static void stopDaemon(Context context) {
        Context appCtx = context != null ? context.getApplicationContext() : sharedAppContext;
        if (appCtx != null) {
            try {
                appCtx.stopService(new Intent(appCtx, AgentDaemonService.class));
            } catch (Throwable ignored) {}
        }
        SecureUiAccessibilityService.setStateListener(null);
        synchronized (sharedLock) {
            if (sharedApplianceServer != null) {
                sharedApplianceServer.close();
                sharedApplianceServer = null;
            }
            if (sharedCameraCtrl != null) {
                sharedCameraCtrl.close();
                sharedCameraCtrl = null;
            }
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
        ContinuityPeer cp = VmSessionService.getSharedContinuityPeer();
        if (cp != null) {
            cp.setAgentAdvertising(false, 0);
        }
        lastObservedPeerCount = 0;
        notifyStatusListeners();
    }

    public static void restartDaemon(Context context) {
        if (context == null) return;
        Context appCtx = context.getApplicationContext();
        sharedAppContext = appCtx;
        try {
            appCtx.stopService(new Intent(appCtx, AgentDaemonService.class));
        } catch (Throwable ignored) {}
        synchronized (sharedLock) {
            if (sharedApplianceServer != null) {
                sharedApplianceServer.close();
                sharedApplianceServer = null;
            }
            if (sharedCameraCtrl != null) {
                sharedCameraCtrl.close();
                sharedCameraCtrl = null;
            }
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
        ContinuityPeer cp = VmSessionService.getSharedContinuityPeer();
        if (cp != null && AgentModePrefs.isAgentModeEnabled(appCtx)) {
            cp.setAgentAdvertising(true, AdbAutoEnabler.detectAdbPort(appCtx));
            cp.announceNow();
        }
        ensureStarted(appCtx);
    }

    // --- Unified ContinuityPeer callbacks (invoked by VmSessionService when Agent Mode is enabled) ---

    public static void onUnifiedPeersChanged(Context appCtx, List<ContinuityPeer.PeerInfo> peers) {
        if (appCtx == null || !AgentModePrefs.isAgentModeEnabled(appCtx)) return;
        OutboundRelayClient rc = sharedRelayClient;
        if (rc != null) {
            syncLanRelayFromPeers(rc, peers);
        }
        AgentDaemonService svc = activeService;
        if (svc != null) {
            svc.updateDaemonNotification();
        }
        notifyStatusListeners();
        int curCount = peers != null ? peers.size() : 0;
        if (curCount > lastObservedPeerCount && SecureUiAccessibilityService.isConnected()) {
            SecureUiAccessibilityService.emitIfActiveOrLocked();
        }
        lastObservedPeerCount = curCount;
    }

    public static void onUnifiedGpsFix(Context appCtx, ContinuityPeer.GpsFix fix) {
        if (appCtx == null || fix == null || !AgentModePrefs.isAgentModeEnabled(appCtx)) return;
        MockLocationEngine gps = ensureMockLocationEngine(appCtx);
        if (gps != null) {
            gps.applyFix(fix.lat, fix.lon, fix.alt, fix.acc, fix.speed, fix.bearing, fix.enabled);
            notifyStatusListeners();
        }
    }

    public static void onUnifiedNotifRemove(Context appCtx, String notifKey) {
        if (appCtx == null || notifKey == null || notifKey.isEmpty() || !AgentModePrefs.isAgentModeEnabled(appCtx)) return;
        NotifBridgeService.dismissByKey(notifKey);
    }

    public static void onUnifiedNotifAction(Context appCtx, String notifKey, String pkg, String action, String replyText) {
        if (appCtx == null || !AgentModePrefs.isAgentModeEnabled(appCtx)) return;
        if ("reply".equalsIgnoreCase(action)) {
            NotifBridgeService.replyByKey(notifKey, replyText);
        } else {
            NotifBridgeService.openByKey(notifKey, pkg);
        }
    }

    public static void onUnifiedSecureUiAction(
            Context appCtx,
            String action,
            int nodeId,
            double nx,
            double ny,
            boolean submit,
            int globalAction,
            String secretText
    ) {
        if (appCtx == null || !AgentModePrefs.isAgentModeEnabled(appCtx)) return;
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

    @Override
    public void onCreate() {
        super.onCreate();
        sharedAppContext = getApplicationContext();
        createNotificationChannels();
        // Always satisfy startForeground immediately (Android 12-15 requirement if started via startForegroundService).
        startForegroundCompat(NOTIF_ID_DAEMON, buildDaemonNotification());

        if (!AgentModePrefs.isAgentModeEnabled(this)) {
            stopSelf();
            return;
        }

        activeService = this;
        acquireWifiLock();
        ensureMockLocationEngine(this);
        ContinuityPeer initPeer = VmSessionService.ensureContinuityStarted(this);
        WifiNetworkHelper wifiHelper = VmSessionService.getSharedWifiHelper(this);
        if (initPeer != null) {
            initPeer.setAgentAdvertising(true, AdbAutoEnabler.detectAdbPort(this));
        }
        ensureP2pAndRelay(this, initPeer, wifiHelper);
        AdbAutoEnabler.ensureSecureAccessibilityEnabled(this);
        SecureUiAccessibilityService.setStateListener((json, force) -> {
            if (!AgentModePrefs.isAgentModeEnabled(this)) return;
            ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
            if (peer != null) {
                peer.broadcastSecureUi(json);
            }
        });

        startLocalUdpBridge();
        startApplianceHttpServer();
        registerWifiRoamingCallback();
        startPeriodicWatch();
        updateDaemonNotification();
        notifyStatusListeners();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (!AgentModePrefs.isAgentModeEnabled(this)) {
            startForegroundCompat(NOTIF_ID_DAEMON, buildDaemonNotification("Đang tắt..."));
            stopSelf();
            return START_NOT_STICKY;
        }
        acquireWifiLock();
        startForegroundCompat(NOTIF_ID_DAEMON, buildDaemonNotification());
        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(this);
        if (peer != null) {
            int adbPort = AdbAutoEnabler.detectAdbPort(this);
            peer.setAgentAdvertising(true, adbPort);
            int apPort = getBoundAppliancePort();
            int hpPort = detectHeadlessRootDaemon() ? ApplianceProtocol.DEFAULT_HEADLESS_PORT : 0;
            peer.setApplianceAdvertising(apPort, hpPort, currentPrivilegeTier(this).wireName, currentHardwareProfile().codename);
            peer.announceNow();
        }
        updateDaemonNotification();
        return START_STICKY;
    }

    private void startForegroundCompat(int id, Notification n) {
        if (Build.VERSION.SDK_INT >= 34) {
            Api34Fgs.startForegroundDynamic(this, id, n);
        } else {
            startForeground(id, n);
        }
    }

    private void startApplianceHttpServer() {
        if (!AppliancePrefs.isApplianceEnabled(this)) return;
        final Context appCtx = getApplicationContext();
        final ApplianceCameraController cam = ensureCameraController(appCtx);
        AppliancePrefs.getOrCreateOwnerToken(appCtx);
        synchronized (sharedLock) {
            if (sharedApplianceServer != null && sharedApplianceServer.isRunning()) {
                return;
            }
            int port = AppliancePrefs.getAppliancePort(appCtx);
            ApplianceProtocol.ApplianceHttpServer srv = new ApplianceProtocol.ApplianceHttpServer(
                    port,
                    new ApplianceProtocol.Handler() {
                        @Override
                        public String getExpectedOwnerToken() {
                            return AppliancePrefs.getOrCreateOwnerToken(appCtx);
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleHealth() {
                            PixelHardwareProfile hw = currentHardwareProfile();
                            ApplianceProtocol.DevicePrivilegeTier tier = currentPrivilegeTier(appCtx);
                            int batteryPct = 0;
                            double tempC = 0.0;
                            try {
                                Intent bat = appCtx.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
                                if (bat != null) {
                                    int lvl = bat.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                                    int scale = bat.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
                                    if (lvl >= 0 && scale > 0) batteryPct = (lvl * 100) / scale;
                                    tempC = bat.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) / 10.0;
                                }
                            } catch (Throwable ignored) {}
                            long freeMb = 0L;
                            try {
                                StatFs sf = new StatFs(cam.mediaDir().getAbsolutePath());
                                freeMb = sf.getAvailableBytes() / (1024L * 1024L);
                            } catch (Throwable ignored) {}
                            boolean rootUp = detectHeadlessRootDaemon();
                            boolean isDo = DeviceOwnerManager.isDeviceOwner(appCtx);
                            boolean adbOn = AdbAutoEnabler.isAdbWifiEnabled(appCtx);
                            boolean walletSafe = !rootUp;
                            String json = "{"
                                    + "\"ok\":true"
                                    + ",\"version\":\"8.2.0\""
                                    + ",\"privilegeTier\":\"" + tier.wireName + "\""
                                    + ",\"headlessRootDaemon\":" + rootUp
                                    + ",\"headlessPort\":" + (rootUp ? ApplianceProtocol.DEFAULT_HEADLESS_PORT : 0)
                                    + ",\"appliancePort\":" + getBoundAppliancePort()
                                    + ",\"adbEnabled\":" + adbOn
                                    + ",\"deviceOwner\":" + isDo
                                    + ",\"accessibilityConnected\":" + SecureUiAccessibilityService.isConnected()
                                    + ",\"googleWalletSafe\":" + walletSafe
                                    + ",\"volumeTriggerEnabled\":" + AppliancePrefs.isVolumeTriggerEnabled(appCtx)
                                    + ",\"androidSdk\":" + Build.VERSION.SDK_INT
                                    + ",\"model\":\"" + (Build.MODEL == null ? "Android" : Build.MODEL.replace("\"", "")) + "\""
                                    + ",\"batteryPct\":" + batteryPct
                                    + ",\"tempC\":" + String.format(java.util.Locale.ROOT, "%.1f", tempC)
                                    + ",\"freeStorageMb\":" + freeMb
                                    + ",\"profile\":" + hw.toJson()
                                    + "," + cam.statusJsonFragment()
                                    + "}";
                            return ApplianceProtocol.HttpResponse.json(200, json);
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleCameraPreview(Map<String, String> query) {
                            try {
                                String lens = query.getOrDefault("lens", cam.getActiveLens());
                                int maxW = 960;
                                try {
                                    if (query.containsKey("w")) maxW = Integer.parseInt(query.get("w"));
                                } catch (NumberFormatException ignored) {}
                                byte[] jpg = cam.capturePreviewJpeg(lens, maxW);
                                return ApplianceProtocol.HttpResponse.bytes(200, "image/jpeg", jpg);
                            } catch (SecurityException se) {
                                return ApplianceProtocol.HttpResponse.error(403, se.getMessage());
                            } catch (Exception e) {
                                return ApplianceProtocol.HttpResponse.error(500, e.getMessage());
                            }
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleCameraPhoto(String bodyJson) {
                            try {
                                String lens = ApplianceProtocol.jsonStringField(bodyJson, "lens", cam.getActiveLens());
                                boolean torch = ApplianceProtocol.jsonBoolField(bodyJson, "torch", false);
                                return ApplianceProtocol.HttpResponse.json(200, cam.capturePhotoJson(lens, torch));
                            } catch (SecurityException se) {
                                return ApplianceProtocol.HttpResponse.error(403, se.getMessage());
                            } catch (Exception e) {
                                return ApplianceProtocol.HttpResponse.error(500, e.getMessage());
                            }
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleCameraRecordStart(String bodyJson) {
                            try {
                                String lens = ApplianceProtocol.jsonStringField(bodyJson, "lens", cam.getActiveLens());
                                int w = ApplianceProtocol.jsonIntField(bodyJson, "width", 1920);
                                int h = ApplianceProtocol.jsonIntField(bodyJson, "height", 1080);
                                int fps = ApplianceProtocol.jsonIntField(bodyJson, "fps", 30);
                                int mbps = ApplianceProtocol.jsonIntField(bodyJson, "bitrateMbps", w >= 3840 ? 35 : 16);
                                boolean audio = ApplianceProtocol.jsonBoolField(bodyJson, "audio", true);
                                int ev = ApplianceProtocol.jsonIntField(bodyJson, "ev", 0);
                                double zoom = ApplianceProtocol.jsonDoubleField(bodyJson, "zoom", 1.0);
                                boolean torch = ApplianceProtocol.jsonBoolField(bodyJson, "torch", false);
                                return ApplianceProtocol.HttpResponse.json(
                                        200, cam.startRecordingJson(lens, w, h, fps, mbps, audio, ev, zoom, torch));
                            } catch (SecurityException se) {
                                return ApplianceProtocol.HttpResponse.error(403, se.getMessage());
                            } catch (Exception e) {
                                return ApplianceProtocol.HttpResponse.error(500, e.getMessage());
                            }
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleCameraRecordStop() {
                            return ApplianceProtocol.HttpResponse.json(200, cam.stopRecordingJson());
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleCameraConfig(String bodyJson) {
                            String lens = ApplianceProtocol.jsonStringField(bodyJson, "lens", cam.getActiveLens());
                            double zoom = ApplianceProtocol.jsonDoubleField(bodyJson, "zoom", 0.0);
                            int ev = ApplianceProtocol.jsonIntField(bodyJson, "ev", 0);
                            Boolean torch = bodyJson.contains("\"torch\"")
                                    ? ApplianceProtocol.jsonBoolField(bodyJson, "torch", false)
                                    : null;
                            return ApplianceProtocol.HttpResponse.json(200, cam.updateConfigJson(lens, zoom, ev, torch));
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleFilesList() {
                            return ApplianceProtocol.HttpResponse.json(200, cam.listFilesJson());
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleFileDownload(String safeName) {
                            File f = cam.resolveSafeFile(safeName);
                            if (f == null || !f.isFile()) {
                                return ApplianceProtocol.HttpResponse.error(404, "File not found");
                            }
                            return ApplianceProtocol.HttpResponse.file(f, ApplianceProtocol.contentTypeForMedia(safeName));
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleFileDelete(String safeName) {
                            boolean ok = cam.deleteFile(safeName);
                            return ok
                                    ? ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"deleted\":\"" + safeName + "\"}")
                                    : ApplianceProtocol.HttpResponse.error(404, "File not found or currently recording");
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleSystemHaptic(String bodyJson) {
                            String pat = ApplianceProtocol.jsonStringField(bodyJson, "pattern", "confirm");
                            boolean ok = ApplianceCameraController.triggerHaptic(appCtx, pat);
                            return ApplianceProtocol.HttpResponse.json(200, "{\"ok\":" + ok + ",\"pattern\":\"" + pat + "\"}");
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleSystemReboot(String bodyJson) {
                            boolean ok = DeviceOwnerManager.rebootDevice(appCtx);
                            if (ok) {
                                return ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"method\":\"device_owner\"}");
                            }
                            return ApplianceProtocol.HttpResponse.error(403, "Remote reboot requires Device Owner or Headless Root module");
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleSystemWifi(String bodyJson) {
                            String ssid = ApplianceProtocol.jsonStringField(bodyJson, "ssid", "");
                            String pass = ApplianceProtocol.jsonStringField(bodyJson, "password", "");
                            String res = DeviceOwnerManager.addOrSuggestWifi(appCtx, ssid, pass);
                            boolean ok = res.startsWith("ok:");
                            return ApplianceProtocol.HttpResponse.json(ok ? 200 : 400,
                                    "{\"ok\":" + ok + ",\"status\":\"" + res.replace("\"", "") + "\"}");
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleSystemPower(String bodyJson) {
                            String action = ApplianceProtocol.jsonStringField(bodyJson, "action", "lock");
                            if ("lock".equalsIgnoreCase(action)) {
                                boolean ok = DeviceOwnerManager.lockScreenNow(appCtx);
                                return ok
                                        ? ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"action\":\"lock\"}")
                                        : ApplianceProtocol.HttpResponse.error(403, "lockNow requires Device Owner");
                            }
                            return ApplianceProtocol.HttpResponse.error(400, "Unsupported power action: " + action);
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleA11yTree() {
                            local.mike.pixel3controller.core.GapA2aCore.ScreenTree tree =
                                    SecureUiAccessibilityService.captureCurrentTreeSummary();
                            return ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"packageName\":\""
                                    + tree.packageName.replace("\"", "")
                                    + "\",\"keyguardLocked\":" + tree.keyguardLocked
                                    + ",\"secureScreen\":" + tree.secureScreen
                                    + ",\"nodeCount\":" + tree.nodes.size() + "}");
                        }

                        @Override
                        public ApplianceProtocol.HttpResponse handleA11yAction(String bodyJson) {
                            String act = ApplianceProtocol.jsonStringField(bodyJson, "action", "");
                            String label = ApplianceProtocol.jsonStringField(bodyJson, "label", "");
                            int keycode = ApplianceProtocol.jsonIntField(bodyJson, "keycode", 0);
                            boolean ok;
                            if ("tapLabel".equalsIgnoreCase(act) && !label.isEmpty()) {
                                ok = SecureUiAccessibilityService.clickNodeByLabel(label);
                            } else if ("pressKey".equalsIgnoreCase(act) && keycode > 0) {
                                ok = SecureUiAccessibilityService.performNavigationKeycode(keycode);
                            } else if ("typeText".equalsIgnoreCase(act) && !label.isEmpty()) {
                                ok = SecureUiAccessibilityService.inputTextToFocusedNode(label);
                            } else {
                                return ApplianceProtocol.HttpResponse.error(400, "Unsupported a11y action");
                            }
                            return ApplianceProtocol.HttpResponse.json(200, "{\"ok\":" + ok + "}");
                        }
                    }
            );
            try {
                srv.start();
                sharedApplianceServer = srv;
                ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
                if (peer != null) {
                    int hpPort = detectHeadlessRootDaemon() ? ApplianceProtocol.DEFAULT_HEADLESS_PORT : 0;
                    peer.setApplianceAdvertising(srv.getBoundPort(), hpPort, currentPrivilegeTier(appCtx).wireName, currentHardwareProfile().codename);
                }
                Log.i(TAG, "ApplianceHttpServer listening on :" + srv.getBoundPort());
            } catch (IOException e) {
                Log.w(TAG, "Failed to start ApplianceHttpServer on :" + port + ": " + e.getMessage());
            }
        }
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
        SecureUiAccessibilityService.setStateListener(null);
        synchronized (sharedLock) {
            if (sharedApplianceServer != null) {
                sharedApplianceServer.close();
                sharedApplianceServer = null;
            }
            if (sharedCameraCtrl != null) {
                sharedCameraCtrl.close();
                sharedCameraCtrl = null;
            }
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
                if (!AgentModePrefs.isAgentModeEnabled(this)) {
                    stopSelf();
                    return;
                }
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
                ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
                int curAdbPort = AdbAutoEnabler.detectAdbPort(this);
                int curPxdrPort = PxdrProtocol.DEFAULT_PORT;
                if (peer != null) {
                    peer.setAgentAdvertising(true, curAdbPort);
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
        if (len < 8 || !AgentModePrefs.isAgentModeEnabled(this)) return;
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

    private void createNotificationChannels() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (nm == null) return;

        NotificationChannel daemon = new NotificationChannel(
                CHANNEL_DAEMON,
                "Omni-Cute Máy nguồn (Agent)",
                NotificationManager.IMPORTANCE_LOW
        );
        daemon.setDescription("Auto Wireless ADB, PXDR Continuity, Secure UI & Mock GPS daemon");
        daemon.setShowBadge(false);
        nm.createNotificationChannel(daemon);
    }

    private String buildDaemonStatusText() {
        boolean adbOn = AdbAutoEnabler.isAdbWifiEnabled(this);
        ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
        int peerCount = peer != null ? peer.getPeers().size() : 0;
        MockLocationEngine gps = sharedMockGps;
        boolean gpsOn = gps != null && gps.isActive();

        return "ADB Wi-Fi: " + (adbOn ? "ON" : "OFF")
                + " • PXDR: " + peerCount
                + (sharedAwareBridge != null && sharedAwareBridge.getStatusSummary().startsWith("Publishing") ? " • Aware" : "")
                + (sharedRelayClient != null && sharedRelayClient.isAnyRelayConnected() ? " • ORLYv2" : "")
                + (gpsOn ? " • GPS" : "");
    }

    private static void ensureP2pAndRelay(Context context, ContinuityPeer peer, WifiNetworkHelper wifiHelper) {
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
                OutboundRelayClient rc = new OutboundRelayClient(appCtx, peer, wifiHelper);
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

    private static void syncLanRelayFromPeers(OutboundRelayClient rc, List<ContinuityPeer.PeerInfo> peers) {
        if (rc == null) return;
        ContinuityPeer.PeerInfo relayPeer = null;
        if (peers != null) {
            for (ContinuityPeer.PeerInfo p : peers) {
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
        Intent openIntent = new Intent(this, MainActivity.class)
                .putExtra(MainActivity.EXTRA_OPEN_TAB, 1)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent pi = PendingIntent.getActivity(
                this,
                10,
                openIntent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        lastDaemonNotifStatus = status;
        return new Notification.Builder(this, CHANNEL_DAEMON)
                .setSmallIcon(R.drawable.ic_notif_brand)
                .setContentTitle("Omni-Cute Máy nguồn (Agent)")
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
            ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
            int adbPort = AdbAutoEnabler.detectAdbPort(this);
            if (peer != null) {
                peer.rebindUdpToActiveNetwork();
                peer.setAgentAdvertising(AgentModePrefs.isAgentModeEnabled(this), adbPort);
                int apPort = getBoundAppliancePort();
                int hpPort = detectHeadlessRootDaemon() ? ApplianceProtocol.DEFAULT_HEADLESS_PORT : 0;
                peer.setApplianceAdvertising(apPort, hpPort, currentPrivilegeTier(this).wireName, currentHardwareProfile().codename);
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

    @SuppressWarnings("deprecation")
    private void acquireWifiLock() {
        try {
            if (wifiLock == null) {
                WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    int mode = (Build.VERSION.SDK_INT >= 29)
                            ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                            : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
                    wifiLock = wm.createWifiLock(mode, "OmniAgent:WifiLowLatency");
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
}
