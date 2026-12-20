package local.mike.pixel3controller;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.app.Service;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.location.Location;
import android.location.LocationListener;
import android.location.LocationManager;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.media.MediaScannerConnection;
import android.net.Network;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Binder;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.view.Surface;
import android.widget.Toast;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Random;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.CRC32;

import local.mike.pixel3controller.agent.AdbAutoEnabler;
import local.mike.pixel3controller.agent.AgentDaemonService;
import local.mike.pixel3controller.agent.AgentModePrefs;
import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.AudioStreamClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.HappyEyeballsRacer;
import local.mike.pixel3controller.core.LanRelayClient;
import local.mike.pixel3controller.core.StreamVideoReader;
import local.mike.pixel3controller.core.UdpVideoReceiver;

/**
 * Foreground Service keeping the ADB + LMAX UDP mirror + PXDR v2 Continuity session alive
 * across Android Recents / app-switching, with silent auto-reconnect, WifiLock,
 * 2-way Universal Clipboard (text + image), MediaStore OmniDrop gallery sync,
 * mirrored Android notifications (Quick Reply / OTP / Dismiss / Open), GPS forwarding,
 * and remote haptic forwarding.
 */
public final class VmSessionService extends Service {
    public static final String ACTION_START_SESSION = "local.mike.pixel3controller.ACTION_START_SESSION";
    public static final String ACTION_START_MULTICAST_WATCH = "local.mike.pixel3controller.ACTION_START_MULTICAST_WATCH";
    public static final String ACTION_DISCONNECT = "local.mike.pixel3controller.ACTION_DISCONNECT";

    public static final String EXTRA_NAME = "device_name";
    public static final String EXTRA_IP = "device_ip";
    public static final String EXTRA_PORT = "device_port";
    public static final String EXTRA_VM_W = "vm_w";
    public static final String EXTRA_VM_H = "vm_h";
    public static final String EXTRA_VM_DPI = "vm_dpi";
    public static final String EXTRA_AUTO_FIT = "auto_fit";
    public static final String EXTRA_SCREEN_OFF = "screen_off";
    public static final String EXTRA_MCAST_GROUP = "mcast_group";
    public static final String EXTRA_MCAST_VPORT = "mcast_vport";
    public static final String EXTRA_MCAST_APORT = "mcast_aport";
    public static final String EXTRA_RELAY_HOST = "relay_host";
    public static final String EXTRA_RELAY_PORT = "relay_port";
    public static final String EXTRA_RELAY_NAME = "relay_name";
    public static final String EXTRA_AGENT_ID = "agent_id";
    public static final String EXTRA_TRANSPORT_MODE = "transport_mode";
    public static final String EXTRA_RELAY_TOKEN = "relay_token";

    private static final String CHANNEL_ID = "pixel_vm_session";
    public static final String MIRRORED_NOTIF_CHANNEL_ID = "omni_mirrored_notifs";
    private static final String OMNIDROP_CHANNEL_ID = "omni_drop_alerts";
    public static final String MIRRORED_TAG_PREFIX = "omni_m:";
    public static final int MIRRORED_NOTIF_BASE_ID = 4200;
    private static final int NOTIF_ID = 3001;
    private static final int MAX_RECONNECT_ATTEMPTS = 15;
    private static final String REMOTE_JAR_PATH = "/data/local/tmp/udp-mirror-server-android.jar";
    private static final String REMOTE_JAR_CRC_PATH = "/data/local/tmp/udp-mirror-server-android.crc";

    public enum State {
        IDLE, CONNECTING, STREAMING, RECONNECTING, ERROR
    }

    public interface UiCallback {
        void onStateChanged(State state, String statusMessage, boolean showErrorControls);
        void onVideoSizeChanged(int width, int height);
        void onFirstFrameRendered();
        void onTelemetryUpdated(int fps, long fecRecovered);
        default void onAeronTelemetryUpdated(UdpVideoReceiver.Telemetry telemetry, int rttMs) {}
        default void onTransportStatsUpdated(ControlClient.TransportStats stats) {}
        default void onAudioStatusUpdated(ControlClient.AudioStatus status) {}
        default void onDeviceHealthUpdated(ControlClient.DeviceHealth health) {}
        default void onSecureUiUpdated(ContinuityPeer.SecureUiSnapshot snapshot) {}
        void onStatusNotice(String msg);
    }

    public interface ContinuityUiListener {
        void onPeersUpdated(List<ContinuityPeer.PeerInfo> peers);
    }

    public final class LocalBinder extends Binder {
        public VmSessionService getService() {
            return VmSessionService.this;
        }
    }

    private static final class Api34Fgs {
        static void startForegroundDataSync(Service svc, int id, Notification n) {
            svc.startForeground(id, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        }
    }

    private static final class Api29MediaStore {
        static Uri saveToDownloads(Context ctx, String displayName, String mime, InputStream src) throws IOException {
            ContentResolver cr = ctx.getContentResolver();
            ContentValues cv = new ContentValues();
            cv.put(MediaStore.Downloads.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Downloads.MIME_TYPE, mime);
            cv.put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/OmniDrop");
            cv.put(MediaStore.Downloads.IS_PENDING, 1);
            Uri uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new IOException("Không tạo được tệp Downloads");
            writeAndPublish(cr, uri, MediaStore.Downloads.IS_PENDING, src, null);
            return uri;
        }

        static Uri saveToPictures(Context ctx, String displayName, String mime, InputStream src, byte[] rawBytes) throws IOException {
            ContentResolver cr = ctx.getContentResolver();
            ContentValues cv = new ContentValues();
            cv.put(MediaStore.Images.Media.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Images.Media.MIME_TYPE, mime);
            cv.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/OmniDrop");
            cv.put(MediaStore.Images.Media.IS_PENDING, 1);
            Uri uri = cr.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new IOException("Không tạo được ảnh trong Pictures/OmniDrop");
            writeAndPublish(cr, uri, MediaStore.Images.Media.IS_PENDING, src, rawBytes);
            return uri;
        }

        static Uri saveToMovies(Context ctx, String displayName, String mime, InputStream src) throws IOException {
            ContentResolver cr = ctx.getContentResolver();
            ContentValues cv = new ContentValues();
            cv.put(MediaStore.Video.Media.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Video.Media.MIME_TYPE, mime);
            cv.put(MediaStore.Video.Media.RELATIVE_PATH, Environment.DIRECTORY_MOVIES + "/OmniDrop");
            cv.put(MediaStore.Video.Media.IS_PENDING, 1);
            Uri uri = cr.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new IOException("Không tạo được video trong Movies/OmniDrop");
            writeAndPublish(cr, uri, MediaStore.Video.Media.IS_PENDING, src, null);
            return uri;
        }

        private static void writeAndPublish(
                ContentResolver cr,
                Uri uri,
                String pendingCol,
                InputStream src,
                byte[] rawBytes
        ) throws IOException {
            try (OutputStream out = cr.openOutputStream(uri)) {
                if (out == null) throw new IOException("Không mở được MediaStore stream");
                if (rawBytes != null) {
                    out.write(rawBytes);
                } else if (src != null) {
                    byte[] buf = new byte[32 * 1024];
                    int n;
                    while ((n = src.read(buf)) != -1) {
                        out.write(buf, 0, n);
                    }
                }
            } catch (IOException | RuntimeException e) {
                cr.delete(uri, null, null);
                throw e;
            }
            ContentValues done = new ContentValues();
            done.put(pendingCol, 0);
            cr.update(uri, done, null, null);
        }
    }

    private static final class SavedMediaResult {
        final Uri uri;
        final String displayPath;
        final String mimeType;

        SavedMediaResult(Uri uri, String displayPath, String mimeType) {
            this.uri = uri;
            this.displayPath = displayPath;
            this.mimeType = mimeType;
        }
    }

    // Process-wide shared Continuity hub so Dashboard, MirrorActivity & ShareReceiveActivity never clash on :5567
    private static final Object sharedLock = new Object();
    private static volatile ContinuityPeer sharedContinuity;
    private static volatile OmniAwareClient sharedAwareClient;
    private static volatile WifiNetworkHelper sharedWifiHelper;
    private static volatile VmSessionService activeService;
    private static volatile String lastSyncedClipboard = "";
    private static volatile String lastReceivedClipImageUri = "";
    private static volatile String lastAutoCopiedOtpSig = "";
    private static volatile long lastHapticPulseMs = 0L;
    private static final CopyOnWriteArrayList<ContinuityUiListener> continuityListeners = new CopyOnWriteArrayList<>();

    public static VmSessionService getActiveInstance() {
        return activeService;
    }

    public static boolean isSessionActive() {
        VmSessionService svc = activeService;
        return svc != null && svc.sessionDesired.get();
    }

    public static void addContinuityListener(ContinuityUiListener l) {
        if (l != null) {
            continuityListeners.addIfAbsent(l);
            ContinuityPeer cp = sharedContinuity;
            if (cp != null) {
                l.onPeersUpdated(cp.getPeers());
            }
        }
    }

    public static void removeContinuityListener(ContinuityUiListener l) {
        continuityListeners.remove(l);
    }

    public static ContinuityPeer getSharedContinuityPeer() {
        return sharedContinuity;
    }

    public static ContinuityPeer ensureContinuityStarted(Context ctx) {
        final Context appCtx = ctx.getApplicationContext();
        ensureChannelsStatic(appCtx);
        synchronized (sharedLock) {
            if (sharedWifiHelper == null) {
                sharedWifiHelper = new WifiNetworkHelper(appCtx);
                sharedWifiHelper.addListener(network -> {
                    ContinuityPeer cp = sharedContinuity;
                    if (cp != null) {
                        cp.rebindUdpToActiveNetwork();
                    }
                });
                sharedWifiHelper.register();
            }
            if (sharedContinuity == null) {
                final DeviceStore ds = new DeviceStore(appCtx);
                String nodeId = ds.getOrCreateNodeId();
                String niceName = Build.MODEL != null && !Build.MODEL.isEmpty() ? Build.MODEL : "Android";
                final Handler uiHandler = new Handler(Looper.getMainLooper());
                ContinuityPeer peer = new ContinuityPeer(
                        nodeId,
                        niceName,
                        "android",
                        ContinuityPeer.DEFAULT_PORT,
                        ContinuityPeer.DEFAULT_PORT,
                        sharedWifiHelper,
                        new ContinuityPeer.Listener() {
                            @Override
                            public void onPeersChanged(List<ContinuityPeer.PeerInfo> peers) {
                                for (ContinuityPeer.PeerInfo p : peers) {
                                    if (p.isAgent()) {
                                        ds.upsertDiscoveredPeerDevice(p);
                                    }
                                }
                                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                                    AgentDaemonService.onUnifiedPeersChanged(appCtx, peers);
                                }
                                uiHandler.post(() -> {
                                    for (ContinuityUiListener l : continuityListeners) {
                                        l.onPeersUpdated(peers);
                                    }
                                });
                            }

                            @Override
                            public void onClipboardReceived(String fromName, String text) {
                                if (text == null || text.isEmpty() || text.equals(lastSyncedClipboard)) return;
                                lastSyncedClipboard = text;
                                uiHandler.post(() -> {
                                    ClipboardManager cm = (ClipboardManager) appCtx.getSystemService(Context.CLIPBOARD_SERVICE);
                                    if (cm != null) {
                                        cm.setPrimaryClip(ClipData.newPlainText("OmniDrop " + fromName, text));
                                    }
                                    Toast.makeText(appCtx, "Đã chép clipboard từ " + fromName, Toast.LENGTH_SHORT).show();
                                });
                                VmSessionService svc = activeService;
                                if (svc != null && svc.isAutoClipboardEnabled()) {
                                    ControlClient cc = svc.getControlClient();
                                    if (cc != null) cc.sendSetClipboard(text);
                                }
                            }

                            @Override
                            public void onIncomingFile(String fromName, String filename, long size, InputStream stream) throws IOException {
                                SavedMediaResult res = saveOmniDropStream(appCtx, filename, null, stream);
                                uiHandler.post(() -> {
                                    postOmniDropReceivedNotification(appCtx, fromName, filename, res);
                                    Toast.makeText(appCtx, "Đã nhận từ " + fromName + ": " + res.displayPath, Toast.LENGTH_LONG).show();
                                });
                            }

                            @Override
                            public void onImageClipboardReceived(String fromName, byte[] pngBytes, int width, int height) {
                                if (pngBytes == null || pngBytes.length == 0) return;
                                try {
                                    String name = "omnidrop_clip_" + System.currentTimeMillis() + ".png";
                                    SavedMediaResult res = saveImageBytesWithMediaStore(appCtx, name, "image/png", pngBytes);
                                    if (res.uri != null) {
                                        lastReceivedClipImageUri = res.uri.toString();
                                    }
                                    uiHandler.post(() -> {
                                        if (res.uri != null) {
                                            ClipboardManager cm = (ClipboardManager) appCtx.getSystemService(Context.CLIPBOARD_SERVICE);
                                            if (cm != null) {
                                                cm.setPrimaryClip(ClipData.newUri(
                                                        appCtx.getContentResolver(),
                                                        "OmniDrop " + fromName,
                                                        res.uri
                                                ));
                                            }
                                        }
                                        Toast.makeText(appCtx, "Đã chép ảnh clipboard từ " + fromName + " -> " + res.displayPath, Toast.LENGTH_LONG).show();
                                    });
                                } catch (Throwable t) {
                                    uiHandler.post(() ->
                                            Toast.makeText(appCtx, "Lỗi lưu ảnh clipboard: " + t.getMessage(), Toast.LENGTH_SHORT).show());
                                }
                            }

                            @Override
                            public void onUrlHandoffReceived(String fromName, String url, String title, boolean autoOpen) {
                                if (url == null || url.isEmpty()) return;
                                String lower = url.toLowerCase(Locale.US);
                                if (!lower.startsWith("http://") && !lower.startsWith("https://")) return;
                                uiHandler.post(() -> {
                                    postUrlHandoffNotification(appCtx, fromName, url, title);
                                    boolean userAuto = ds.loadPrefs().autoOpenHandoffUrl;
                                    if (autoOpen || userAuto) {
                                        try {
                                            Intent view = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                                            view.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                                            appCtx.startActivity(view);
                                        } catch (Throwable ignored) {}
                                    }
                                    Toast.makeText(appCtx, "Liên kết từ " + fromName + ": " + url, Toast.LENGTH_SHORT).show();
                                });
                            }

                            @Override
                            public void onNotifPosted(ContinuityPeer.NotificationPayload notif) {
                                if (notif != null && nodeId.equals(notif.fromId)) {
                                    return;
                                }
                                handleIncomingMirroredNotif(appCtx, ds, notif, uiHandler);
                            }

                            @Override
                            public void onNotifRemoved(String fromName, String notifKey) {
                                if (notifKey == null || notifKey.isEmpty()) return;
                                NotifActionReceiver.cancelLocalNotification(appCtx, MIRRORED_TAG_PREFIX + notifKey, MIRRORED_NOTIF_BASE_ID);
                                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                                    AgentDaemonService.onUnifiedNotifRemove(appCtx, notifKey);
                                }
                            }

                            @Override
                            public void onNotifAction(String fromName, String notifKey, String pkg, String action, String replyText) {
                                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                                    AgentDaemonService.onUnifiedNotifAction(appCtx, notifKey, pkg, action, replyText);
                                }
                            }

                            @Override
                            public void onGpsFixReceived(String fromName, ContinuityPeer.GpsFix fix) {
                                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                                    AgentDaemonService.onUnifiedGpsFix(appCtx, fix);
                                }
                            }

                            @Override
                            public void onHapticEventReceived(String fromName, int kind, int durationMs, int intensity) {
                                triggerDeviceHaptic(appCtx, kind, durationMs, intensity);
                            }

                            @Override
                            public void onSecureUiActionReceived(
                                    String fromName,
                                    String action,
                                    int nodeIdArg,
                                    double nx,
                                    double ny,
                                    boolean submit,
                                    int globalAction,
                                    String secretText
                            ) {
                                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                                    AgentDaemonService.onUnifiedSecureUiAction(
                                            appCtx, action, nodeIdArg, nx, ny, submit, globalAction, secretText
                                    );
                                }
                            }

                            @Override
                            public void onSecureUiReceived(String fromName, String fromIp, ContinuityPeer.SecureUiSnapshot snapshot) {
                                if (snapshot == null) return;
                                VmSessionService svc = activeService;
                                if (svc == null) return;
                                String tgt = svc.targetIp;
                                if (tgt != null && !tgt.isEmpty() && fromIp != null && !fromIp.isEmpty() && !tgt.equals(fromIp)) {
                                    return;
                                }
                                svc.lastSecureUi = snapshot;
                                UiCallback cb = svc.uiCallback;
                                if (cb != null) {
                                    uiHandler.post(() -> cb.onSecureUiUpdated(snapshot));
                                }
                            }
                        }
                );
                for (DeviceStore.SavedDevice d : ds.loadDevices()) {
                    peer.addHintIp(d.ip);
                }
                for (String hintIp : AgentModePrefs.loadHintIps(appCtx)) {
                    peer.addHintIp(hintIp);
                }
                if (AgentModePrefs.isAgentModeEnabled(appCtx)) {
                    peer.setAgentAdvertising(true, AdbAutoEnabler.detectAdbPort(appCtx));
                }
                try {
                    peer.start();
                } catch (IOException ignored) {}
                sharedContinuity = peer;
            }
            return sharedContinuity;
        }
    }

    public static WifiNetworkHelper getSharedWifiHelper(Context ctx) {
        ensureContinuityStarted(ctx);
        return sharedWifiHelper;
    }

    public static OmniAwareClient ensureAwareClientStarted(Context ctx) {
        final Context appCtx = ctx.getApplicationContext();
        synchronized (sharedLock) {
            DeviceStore ds = new DeviceStore(appCtx);
            if (!ds.loadPrefs().wifiAwareEnabled) {
                if (sharedAwareClient != null) {
                    sharedAwareClient.stop();
                    sharedAwareClient = null;
                }
                return null;
            }
            if (sharedAwareClient == null) {
                OmniAwareClient client = new OmniAwareClient(appCtx);
                client.start();
                sharedAwareClient = client;
            }
            return sharedAwareClient;
        }
    }

    public static void setAwareEnabled(Context ctx, boolean enabled) {
        final Context appCtx = ctx.getApplicationContext();
        synchronized (sharedLock) {
            if (enabled) {
                if (sharedAwareClient == null) {
                    OmniAwareClient client = new OmniAwareClient(appCtx);
                    client.start();
                    sharedAwareClient = client;
                }
            } else if (sharedAwareClient != null) {
                sharedAwareClient.stop();
                sharedAwareClient = null;
            }
        }
    }

    public static OmniAwareClient getSharedAwareClient() {
        return sharedAwareClient;
    }

    private final LocalBinder binder = new LocalBinder();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService bgPool = Executors.newCachedThreadPool();

    private final AtomicBoolean sessionDesired = new AtomicBoolean(false);
    private final AtomicBoolean firstFrameDelivered = new AtomicBoolean(false);
    private final AtomicBoolean connectionGenerationBusy = new AtomicBoolean(false);
    private volatile int connectGen = 0;

    private DeviceStore store;
    private DeviceStore.Prefs prefs;
    private WifiManager.WifiLock wifiLock;
    private WifiManager.MulticastLock multicastLock;
    private PowerManager.WakeLock cpuWakeLock;
    private WifiNetworkHelper.NetworkChangeListener wifiRecoveryListener;
    private ClipboardManager clipboardManager;
    private ClipboardManager.OnPrimaryClipChangedListener clipListener;
    private LocationManager locationManager;
    private LocationListener gpsListener;
    private volatile boolean gpsForwardRunning = false;

    private volatile State currentState = State.IDLE;
    private volatile String statusMessage = "Sẵn sàng";
    private volatile String targetName = "Thiết bị";
    private volatile String targetIp = "";
    private volatile int targetPort = 5555;
    private volatile boolean watchOnlyMulticast = false;
    private volatile String mcastGroup = ControlClient.DEFAULT_MCAST_GROUP;
    private volatile int mcastVideoPort = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
    private volatile int mcastAudioPort = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
    private volatile int unicastVideoPort = 0;
    private volatile int unicastAudioPort = 0;
    private volatile int vmWidth = 1080;
    private volatile int vmHeight = 2092;
    private volatile int vmDpi = 420;
    private volatile boolean autoFitVm = true;
    private volatile boolean pixelScreenOn = false;
    private volatile int lastFps = 0;
    private volatile long lastFec = 0L;
    private volatile UdpVideoReceiver.Telemetry lastTelemetry;
    private volatile ControlClient.TransportStats lastTransportStats;
    private volatile ControlClient.DeviceHealth lastDeviceHealth;
    private volatile ContinuityPeer.SecureUiSnapshot lastSecureUi;
    private volatile boolean lastHealthSensitive = false;
    private volatile boolean virtualDisplayActive = false;
    private volatile int lastPingSeq = -1;
    private volatile long lastPingSentNs = 0L;
    private volatile int lastRttMs = 0;
    private volatile int videoWidth = 0;
    private volatile int videoHeight = 0;
    private volatile int reconnectAttempt = 0;
    private final Object transportSwapLock = new Object();

    private volatile String pendingLaunchPkg = "";
    private volatile String pendingLaunchNotifKey = "";

    private volatile UiCallback uiCallback;
    private volatile Surface pendingSurface;

    private volatile H264SurfaceDecoder decoder;
    private volatile UdpVideoReceiver videoReceiver;
    private volatile StreamVideoReader streamVideoReader;
    private volatile AudioStreamClient audioClient;
    private volatile ControlClient.AudioStatus lastAudioStatus;
    private volatile AdbTcpClient adbClient;
    private volatile AdbTcpClient.AdbStream serverShellStream;
    private volatile ControlClient controlClient;
    private volatile Thread lastTeardownThread;
    private volatile String relayHost = "";
    private volatile int relayPort = 0;
    private volatile String relayName = "";
    private volatile String targetAgentId = "";
    private volatile String hintedTransportMode = "";
    private volatile String relayToken = "";
    private volatile String activeTransportMode = "";
    private volatile String lastFailedTransportMode = "";
    private volatile LanRelayClient.UdpBridgeSession activeUdpRelay;
    private ScheduledExecutorService keepaliveScheduler;
    private volatile boolean micUplinkRunning = false;
    private volatile Thread micUplinkThread;

    private final Runnable reconnectRunnable = () -> {
        if (sessionDesired.get() && (!targetIp.isEmpty() || !targetAgentId.isEmpty())) {
            startOrReconnectInternal(true);
        }
    };

    private final Runnable wifiRecoveryRunnable = () -> {
        if (!sessionDesired.get() || watchOnlyMulticast || (targetIp.isEmpty() && targetAgentId.isEmpty())) return;
        State st = currentState;
        if (st == State.RECONNECTING || st == State.ERROR) {
            reconnectAttempt = 0;
            reconnectNow();
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        activeService = this;
        store = new DeviceStore(this);
        prefs = store.loadPrefs();
        ensureChannelsStatic(this);
        ensureContinuityStarted(this);
        ensureAwareClientStarted(this);

        final WifiNetworkHelper wifi = getSharedWifiHelper(this);
        wifiRecoveryListener = network -> {
            if (!sessionDesired.get() || watchOnlyMulticast || (targetIp.isEmpty() && targetAgentId.isEmpty())) return;
            State st = currentState;
            if (st == State.RECONNECTING || st == State.ERROR) {
                mainHandler.removeCallbacks(wifiRecoveryRunnable);
                mainHandler.postDelayed(wifiRecoveryRunnable, 600L);
            }
        };
        wifi.addListener(wifiRecoveryListener);

        locationManager = (LocationManager) getSystemService(Context.LOCATION_SERVICE);
        clipboardManager = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboardManager != null) {
            clipListener = () -> {
                if (isAutoClipboardEnabled()) {
                    syncHostClipboardNow();
                }
            };
            try {
                clipboardManager.addPrimaryClipChangedListener(clipListener);
            } catch (Throwable ignored) {}
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return binder;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent != null ? intent.getAction() : null;
        if (ACTION_DISCONNECT.equals(action)) {
            disconnectAndStop();
            return START_NOT_STICKY;
        }

        if (ACTION_START_MULTICAST_WATCH.equals(action) && intent != null) {
            this.prefs = store.loadPrefs();
            String grp = intent.getStringExtra(EXTRA_MCAST_GROUP);
            if (grp == null || ControlClient.parseIpv4BE(grp) == 0) {
                grp = prefs.multicastGroup;
            }
            int vp = intent.getIntExtra(EXTRA_MCAST_VPORT, prefs.multicastVideoPort);
            int ap = intent.getIntExtra(EXTRA_MCAST_APORT, prefs.multicastAudioPort);
            if (vp <= 0 || vp > 65535) vp = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
            if (ap <= 0 || ap > 65535) ap = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
            String newName = intent.getStringExtra(EXTRA_NAME);

            boolean sameWatch = watchOnlyMulticast
                    && sessionDesired.get()
                    && mcastGroup.equals(grp)
                    && mcastVideoPort == vp
                    && mcastAudioPort == ap
                    && currentState != State.ERROR;

            this.watchOnlyMulticast = true;
            this.targetIp = "";
            this.targetPort = 0;
            this.mcastGroup = grp;
            this.mcastVideoPort = vp;
            this.mcastAudioPort = ap;
            this.targetName = (newName != null && !newName.isEmpty()) ? newName : ("Multicast " + grp);

            enterForeground("Đang xem Multicast " + grp + ":" + vp);
            acquireWifiLock();
            acquireCpuWakeLock();
            acquireMulticastLock();
            if (!sameWatch) {
                sessionDesired.set(true);
                reconnectAttempt = 0;
                startMulticastWatchInternal();
            } else {
                updateNotificationText();
            }
            return START_NOT_STICKY;
        }

        if (intent != null && (intent.hasExtra(EXTRA_IP) || intent.hasExtra(EXTRA_AGENT_ID))) {
            String newIp = intent.getStringExtra(EXTRA_IP);
            int newPort = intent.getIntExtra(EXTRA_PORT, 5555);
            String newName = intent.getStringExtra(EXTRA_NAME);
            String newRelayHost = intent.getStringExtra(EXTRA_RELAY_HOST);
            int newRelayPort = Math.max(0, intent.getIntExtra(EXTRA_RELAY_PORT, 0));
            String newRelayName = intent.getStringExtra(EXTRA_RELAY_NAME);
            String newAgentId = intent.getStringExtra(EXTRA_AGENT_ID);
            String newTransportMode = intent.getStringExtra(EXTRA_TRANSPORT_MODE);
            String newRelayToken = intent.getStringExtra(EXTRA_RELAY_TOKEN);
            int w = intent.getIntExtra(EXTRA_VM_W, 1080);
            int h = intent.getIntExtra(EXTRA_VM_H, 2092);
            int dpi = intent.getIntExtra(EXTRA_VM_DPI, 420);
            boolean af = intent.getBooleanExtra(EXTRA_AUTO_FIT, true);
            boolean soff = intent.getBooleanExtra(EXTRA_SCREEN_OFF, true);

            String cleanNewIp = newIp != null ? newIp : "";
            String cleanNewAgentId = newAgentId != null ? newAgentId : "";
            boolean sameTarget = !watchOnlyMulticast
                    && sessionDesired.get()
                    && ((targetIp.equals(cleanNewIp) && targetPort == newPort && !cleanNewIp.isEmpty())
                    || (!cleanNewAgentId.isEmpty() && cleanNewAgentId.equals(targetAgentId)))
                    && currentState != State.ERROR;

            this.watchOnlyMulticast = false;
            this.targetIp = cleanNewIp;
            this.targetPort = newPort;
            this.targetName = (newName != null && !newName.isEmpty()) ? newName : "Thiết bị";
            if (!sameTarget) {
                this.relayHost = (newRelayHost != null) ? newRelayHost : "";
                this.relayPort = newRelayPort;
                this.relayName = (newRelayName != null) ? newRelayName : "";
                this.targetAgentId = cleanNewAgentId;
                this.hintedTransportMode = (newTransportMode != null) ? newTransportMode : "";
                this.relayToken = (newRelayToken != null) ? newRelayToken : "";
                this.lastFailedTransportMode = "";
            }
            this.vmWidth = w;
            this.vmHeight = h;
            this.vmDpi = dpi;
            this.autoFitVm = af;
            this.pixelScreenOn = !soff;
            this.prefs = loadActivePrefs();
            this.mcastGroup = prefs.multicastGroup;
            this.mcastVideoPort = prefs.multicastVideoPort;
            this.mcastAudioPort = prefs.multicastAudioPort;

            enterForeground("Omni-Cute đang kết nối " + this.targetName);
            acquireWifiLock();
            acquireCpuWakeLock();
            if (prefs.multicastEnabled) {
                acquireMulticastLock();
            } else {
                releaseMulticastLock();
            }
            if (!sameTarget && (!this.targetIp.isEmpty() || !this.targetAgentId.isEmpty())) {
                sessionDesired.set(true);
                reconnectAttempt = 0;
                startOrReconnectInternal(false);
            } else {
                updateNotificationText();
            }
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        if (clipboardManager != null && clipListener != null) {
            try {
                clipboardManager.removePrimaryClipChangedListener(clipListener);
            } catch (Throwable ignored) {}
        }
        mainHandler.removeCallbacks(reconnectRunnable);
        mainHandler.removeCallbacks(wifiRecoveryRunnable);
        if (sharedWifiHelper != null && wifiRecoveryListener != null) {
            sharedWifiHelper.removeListener(wifiRecoveryListener);
        }
        stopGpsForwarding(false);
        teardownTransportOnly();
        releaseMulticastLock();
        releaseWifiLock();
        releaseCpuWakeLock();
        activeService = null;
        bgPool.shutdownNow();
        super.onDestroy();
    }

    public boolean matchesTarget(String ip, int port) {
        return !watchOnlyMulticast && sessionDesired.get() && targetIp.equals(ip) && targetPort == port;
    }

    public boolean matchesTargetOrAgent(String ip, int port, String agentId) {
        if (watchOnlyMulticast || !sessionDesired.get()) return false;
        if (agentId != null && !agentId.isEmpty() && agentId.equals(targetAgentId)) return true;
        return !targetIp.isEmpty() && targetIp.equals(ip) && targetPort == port;
    }

    public boolean isWatchOnlyMulticast() { return watchOnlyMulticast; }
    public String getMcastGroup() { return mcastGroup; }
    public int getMcastVideoPort() { return mcastVideoPort; }
    public int getMcastAudioPort() { return mcastAudioPort; }
    public String getTargetName() { return targetName; }
    public String getTargetIp() { return targetIp; }
    public int getTargetPort() { return targetPort; }
    public String getTargetAgentId() { return targetAgentId; }
    public String getActiveTransportMode() { return activeTransportMode; }
    public boolean isUsingSingleTcpStream() { return streamVideoReader != null; }
    public State getCurrentState() { return currentState; }
    public int getLastFps() { return lastFps; }
    public long getLastFec() { return lastFec; }
    public UdpVideoReceiver.Telemetry getLastTelemetry() { return lastTelemetry; }
    public ControlClient.TransportStats getLastTransportStats() { return lastTransportStats; }
    public ControlClient.DeviceHealth getLastDeviceHealth() { return lastDeviceHealth; }
    public boolean isVirtualDisplayActive() { return virtualDisplayActive; }
    public int getLastRttMs() { return lastRttMs; }
    public boolean isAutoClipboardEnabled() { return store == null || loadActivePrefs().autoSyncClipboard; }
    public ControlClient getControlClient() { return controlClient; }
    public AdbTcpClient getAdbClient() { return adbClient; }
    public ControlClient.AudioStatus getLastAudioStatus() { return lastAudioStatus; }
    public String getActiveRelayHost() { return relayHost; }
    public int getActiveRelayPort() { return relayPort; }
    public String getActiveRelayName() { return relayName; }
    public boolean isUsingLanRelay() { return relayPort > 0 && (activeUdpRelay != null || "lan_v2".equals(activeTransportMode)); }

    private String prefsDeviceKey() {
        String idPart = !targetIp.isEmpty() ? targetIp : ("agent:" + targetAgentId);
        return DeviceStore.deviceKey(idPart, targetPort);
    }

    private DeviceStore.Prefs loadActivePrefs() {
        if (store == null) return new DeviceStore.Prefs();
        if (!watchOnlyMulticast && (!targetIp.isEmpty() || !targetAgentId.isEmpty())) {
            return store.loadPrefsForDevice(prefsDeviceKey());
        }
        return store.loadPrefs();
    }

    private void saveActivePrefs(DeviceStore.Prefs p) {
        this.prefs = p;
        if (store == null) return;
        if (!watchOnlyMulticast && (!targetIp.isEmpty() || !targetAgentId.isEmpty())) {
            store.savePrefsForDevice(prefsDeviceKey(), p);
        } else {
            store.savePrefs(p);
        }
    }

    public void setUiCallback(UiCallback cb) {
        this.uiCallback = cb;
        if (cb != null) {
            mainHandler.post(() -> {
                cb.onStateChanged(currentState, statusMessage, currentState == State.ERROR);
                if (videoWidth > 0 && videoHeight > 0) {
                    cb.onVideoSizeChanged(videoWidth, videoHeight);
                }
                if (firstFrameDelivered.get() && currentState == State.STREAMING) {
                    cb.onFirstFrameRendered();
                }
                cb.onTelemetryUpdated(lastFps, lastFec);
                UdpVideoReceiver.Telemetry tel = lastTelemetry;
                if (tel != null) {
                    cb.onAeronTelemetryUpdated(tel, lastRttMs);
                }
                ControlClient.TransportStats ts = lastTransportStats;
                if (ts != null) {
                    cb.onTransportStatsUpdated(ts);
                }
                ControlClient.AudioStatus st = lastAudioStatus;
                if (st != null) {
                    cb.onAudioStatusUpdated(st);
                }
                ControlClient.DeviceHealth dh = lastDeviceHealth;
                if (dh != null) {
                    cb.onDeviceHealthUpdated(dh);
                }
                ContinuityPeer.SecureUiSnapshot su = lastSecureUi;
                if (su != null) {
                    cb.onSecureUiUpdated(su);
                }
            });
        }
    }

    public void attachSurface(Surface surface) {
        this.pendingSurface = surface;
        H264SurfaceDecoder dec = decoder;
        if (dec != null) {
            dec.setSurface(surface);
        }
        ControlClient cc = controlClient;
        if (cc != null && surface != null) {
            cc.sendRequestIDR();
        }
    }

    public void detachUi(UiCallback cb) {
        if (this.uiCallback == cb) {
            this.uiCallback = null;
        }
        this.pendingSurface = null;
        H264SurfaceDecoder dec = decoder;
        if (dec != null) {
            dec.setSurface(null);
        }
    }

    public void reconnectNow() {
        if (watchOnlyMulticast) {
            mainHandler.removeCallbacks(reconnectRunnable);
            sessionDesired.set(true);
            reconnectAttempt = 0;
            startMulticastWatchInternal();
            return;
        }
        if (targetIp.isEmpty() && targetAgentId.isEmpty()) return;
        mainHandler.removeCallbacks(reconnectRunnable);
        sessionDesired.set(true);
        reconnectAttempt = 0;
        startOrReconnectInternal(false);
    }

    public void launchRemotePackage(String pkg, String notifKey) {
        String p = pkg != null ? pkg.trim() : "";
        String k = notifKey != null ? notifKey.trim() : "";
        if (p.isEmpty() && k.isEmpty()) return;

        ControlClient cc = controlClient;
        if (cc != null && !watchOnlyMulticast && currentState == State.STREAMING) {
            this.pendingLaunchPkg = "";
            this.pendingLaunchNotifKey = "";
            cc.sendLaunchPackage(p, k);
        } else {
            this.pendingLaunchPkg = p;
            this.pendingLaunchNotifKey = k;
        }
    }

    public void notifyAgentNotifOpened(String peerIp, int peerPort, String notifKey, String pkg) {
        String resolvedIp = (peerIp != null && !peerIp.isEmpty()) ? peerIp : targetIp;
        if (resolvedIp == null || resolvedIp.isEmpty()) return;
        int port = peerPort > 0 ? peerPort : ContinuityPeer.DEFAULT_PORT;
        bgPool.execute(() -> {
            try {
                ContinuityPeer cp = ensureContinuityStarted(this);
                ContinuityPeer.PeerInfo match = cp.findPeerByIp(resolvedIp);
                int pPort = (match != null && match.tcpPort > 0) ? match.tcpPort : port;
                cp.sendNotifAction(resolvedIp, pPort, notifKey, pkg, "open", "");
            } catch (Throwable ignored) {}
        });
    }

    public ContinuityPeer.SecureUiSnapshot getLastSecureUi() {
        return lastSecureUi;
    }

    public void sendWakeUnlock(boolean dismissKeyguard) {
        if (watchOnlyMulticast) return;
        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendWakeUnlock(dismissKeyguard);
        }
        sendSecureUiAction("wake_unlock", -1, -1.0, -1.0, false, 0, "");
        sendSecureUiAction("refresh", -1, -1.0, -1.0, false, 0, "");
    }

    public void sendTypeSecret(String secret) {
        if (watchOnlyMulticast || secret == null || secret.isEmpty()) return;
        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendTypeSecret(secret);
        }
    }

    public void sendSecureUiAction(
            String action,
            int nodeId,
            double nx,
            double ny,
            boolean submit,
            int globalAction,
            String secretText
    ) {
        if (watchOnlyMulticast) return;
        final String destIp = targetIp;
        if (destIp == null || destIp.isEmpty()) return;
        bgPool.execute(() -> {
            try {
                ContinuityPeer cp = ensureContinuityStarted(this);
                ContinuityPeer.PeerInfo match = cp.findPeerByIp(destIp);
                int port = (match != null && match.tcpPort > 0) ? match.tcpPort : ContinuityPeer.DEFAULT_PORT;
                cp.sendSecureUiAction(destIp, port, action, nodeId, nx, ny, submit, globalAction, secretText);
            } catch (Throwable ignored) {}
        });
    }

    public void setAdaptiveBitrateEnabled(boolean enabled) {
        DeviceStore.Prefs p = loadActivePrefs();
        p.adaptiveBitrate = enabled;
        saveActivePrefs(p);

        ControlClient cc = controlClient;
        if (cc != null && !watchOnlyMulticast) {
            UdpVideoReceiver.Telemetry tel = lastTelemetry;
            int lossP = tel != null ? tel.lossPermille : 0;
            int fecP = tel != null ? tel.fecPermille : 0;
            int jitter = tel != null ? (int) Math.round(tel.jitterMs) : 0;
            cc.sendReceiverStatus(lossP, fecP, jitter, lastRttMs, 0, enabled);
        }
    }

    public void setMulticastEnabled(boolean enable) {
        if (watchOnlyMulticast) return;
        if (enable && streamVideoReader != null) {
            notifyUser("Đang truyền kênh đơn TCP (Aware / Relay v2) — cần Wi-Fi trực tiếp để phát Multicast");
            return;
        }
        DeviceStore.Prefs p = loadActivePrefs();
        p.multicastEnabled = enable;
        saveActivePrefs(p);
        this.mcastGroup = p.multicastGroup;
        this.mcastVideoPort = p.multicastVideoPort;
        this.mcastAudioPort = p.multicastAudioPort;

        final ControlClient cc = controlClient;
        if (cc == null || !sessionDesired.get()) return;
        final int gen = connectGen;
        final WifiNetworkHelper wifi = getSharedWifiHelper(this);

        bgPool.execute(() -> {
            synchronized (transportSwapLock) {
                if (gen != connectGen || !sessionDesired.get() || watchOnlyMulticast) return;
                wifi.refreshCachedNetwork();
                if (enable) {
                    try {
                        acquireMulticastLock();
                        UdpVideoReceiver newRx = UdpVideoReceiver.forMulticast(
                                mcastGroup, mcastVideoPort, wifi, makeVideoListener(gen));
                        AudioStreamClient newAc = AudioStreamClient.forMulticast(
                                mcastGroup, mcastAudioPort, wifi, new AndroidAudioSink());
                        stopMicUplinkLoop();
                        UdpVideoReceiver oldRx = this.videoReceiver;
                        AudioStreamClient oldAc = this.audioClient;
                        this.videoReceiver = newRx;
                        this.audioClient = newAc;
                        if (oldRx != null) oldRx.stop();
                        if (oldAc != null) oldAc.stop();
                        newAc.start();
                        newRx.start();
                        cc.sendSetMulticast(true, mcastGroup, mcastVideoPort, mcastAudioPort);
                        notifyUser("Đã bật Multicast 1->N (" + mcastGroup + ":" + mcastVideoPort + ")");
                    } catch (Throwable t) {
                        releaseMulticastLock();
                        DeviceStore.Prefs rev = loadActivePrefs();
                        rev.multicastEnabled = false;
                        saveActivePrefs(rev);
                        notifyUser("Lỗi bật Multicast: " + t.getMessage());
                    }
                } else {
                    try {
                        UdpVideoReceiver oldRx = this.videoReceiver;
                        AudioStreamClient oldAc = this.audioClient;
                        this.videoReceiver = null;
                        this.audioClient = null;
                        if (oldRx != null) oldRx.stop();
                        if (oldAc != null) oldAc.stop();
                        releaseMulticastLock();

                        UdpVideoReceiver newRx = new UdpVideoReceiver(
                                unicastVideoPort, makeVideoListener(gen), wifi);
                        AudioStreamClient newAc = new AudioStreamClient(
                                unicastAudioPort, new AndroidAudioSink(), wifi);
                        this.videoReceiver = newRx;
                        this.audioClient = newAc;
                        newAc.start();
                        newRx.start();
                        cc.sendSetMulticast(false, 0, 0, 0);
                        refreshMicUplinkLoopState();
                        notifyUser("Đã chuyển về Unicast trực tiếp");
                    } catch (Throwable t) {
                        notifyUser("Lỗi chuyển về Unicast: " + t.getMessage());
                    }
                }
            }
        });
    }

    public void updateVmDisplayGeometry(int w, int h, int dpi, boolean autoFit) {
        this.vmWidth = w;
        this.vmHeight = h;
        this.vmDpi = dpi;
        this.autoFitVm = autoFit;
        ControlClient cc = controlClient;
        if (cc != null) {
            if (autoFit) {
                cc.sendSetVmDisplay(w, h, dpi);
            } else {
                cc.sendResetVmDisplay();
            }
            if (prefs != null && prefs.orientationMode >= ControlClient.ORIENT_FORCE_PORTRAIT) {
                cc.sendOrientation(prefs.orientationMode, prefs.forceIgnoreAppOrient);
            }
        }
    }

    public void updateAudioConfig(int mediaMode, int callMode, int syncDelayMs, boolean micUplink, boolean preferBtHfp) {
        DeviceStore.Prefs cur = loadActivePrefs();
        updateAudioConfig(mediaMode, callMode, syncDelayMs, micUplink, preferBtHfp, cur.keepSystemAudioOnSource);
    }

    public void updateAudioConfig(
            int mediaMode,
            int callMode,
            int syncDelayMs,
            boolean micUplink,
            boolean preferBtHfp,
            boolean keepSystemAudioOnSource
    ) {
        DeviceStore.Prefs p = loadActivePrefs();
        p.mediaAudioMode = mediaMode;
        p.callAudioMode = callMode;
        p.audioSyncDelayMs = syncDelayMs;
        p.micUplinkEnabled = micUplink;
        p.preferBtHfp = preferBtHfp;
        p.keepSystemAudioOnSource = keepSystemAudioOnSource;
        saveActivePrefs(p);

        ControlClient cc = controlClient;
        if (cc != null) {
            int flags = ControlClient.buildAudioFlags(micUplink, true, preferBtHfp, keepSystemAudioOnSource);
            cc.sendAudioConfig(mediaMode, callMode, syncDelayMs, flags);
        }
        refreshMicUplinkLoopState();
    }

    public void updateAudioSyncOffset(int syncDelayMs) {
        DeviceStore.Prefs p = loadActivePrefs();
        p.audioSyncDelayMs = syncDelayMs;
        saveActivePrefs(p);

        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendAudioSyncOffset(syncDelayMs);
        }
    }

    public void updateOrientationMode(int mode, boolean forceIgnoreApp) {
        DeviceStore.Prefs p = loadActivePrefs();
        p.orientationMode = mode;
        p.forceIgnoreAppOrient = forceIgnoreApp;
        saveActivePrefs(p);

        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendOrientation(mode, forceIgnoreApp);
        }
    }

    public void updateVideoV7Policy(int codecMode, boolean rsFec, boolean vrrIdle, int thermalCapTenthsC) {
        if (watchOnlyMulticast) return;
        DeviceStore.Prefs p = loadActivePrefs();
        p.videoCodecMode = clampInt(codecMode, 0, 3);
        p.rsFecEnabled = rsFec;
        p.vrrIdleEnabled = vrrIdle;
        p.thermalCapTenthsC = clampInt(thermalCapTenthsC, 0, 600);
        saveActivePrefs(p);

        ControlClient cc = controlClient;
        if (cc != null) {
            int effectiveCodec = resolveEffectiveCodecMode(p.videoCodecMode);
            int mask = ControlClient.buildCodecFeatureMask(
                    p.intraRefreshEnabled,
                    true,
                    p.vrrIdleEnabled,
                    p.thermalCapTenthsC > 0,
                    p.rsFecEnabled
            );
            cc.sendSetVideoCodec(effectiveCodec, mask);
            cc.sendSetThermalPolicy(p.thermalCapTenthsC, p.vrrIdleEnabled ? 1 : 0);
        }
    }

    public void setVirtualDisplayApp(boolean active, int width, int height, int dpi, String pkg) {
        if (watchOnlyMulticast) return;
        String cleanPkg = (pkg != null) ? pkg.trim() : "";
        if (!cleanPkg.isEmpty()) {
            DeviceStore.Prefs p = loadActivePrefs();
            p.virtualDisplayPkg = cleanPkg;
            saveActivePrefs(p);
        }
        this.virtualDisplayActive = active;
        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendSetVirtualDisplay(active, width, height, dpi, cleanPkg);
        }
    }

    private static int resolveEffectiveCodecMode(int requestedMode) {
        if (requestedMode == ControlClient.VIDEO_CODEC_AUTO) {
            return H264SurfaceDecoder.isHardwareHevcSupported()
                    ? ControlClient.VIDEO_CODEC_AUTO
                    : ControlClient.VIDEO_CODEC_H264;
        }
        if (requestedMode == ControlClient.VIDEO_CODEC_AV1 && !H264SurfaceDecoder.isHardwareAv1Supported()) {
            return H264SurfaceDecoder.isHardwareHevcSupported()
                    ? ControlClient.VIDEO_CODEC_HEVC
                    : ControlClient.VIDEO_CODEC_H264;
        }
        return requestedMode;
    }

    private static String codecArgForMode(int mode) {
        switch (mode) {
            case ControlClient.VIDEO_CODEC_HEVC:
                return "hevc";
            case ControlClient.VIDEO_CODEC_AV1:
                return "av1";
            case ControlClient.VIDEO_CODEC_AUTO:
                return "auto";
            case ControlClient.VIDEO_CODEC_H264:
            default:
                return "h264";
        }
    }

    private static String codecNameForId(int codecId) {
        if (codecId == UdpVideoReceiver.CODEC_HEVC) return "HEVC";
        if (codecId == UdpVideoReceiver.CODEC_AV1) return "AV1";
        return "H.264";
    }

    public void setGpsForwardEnabled(boolean enabled) {
        DeviceStore.Prefs p = loadActivePrefs();
        p.gpsForwardEnabled = enabled;
        saveActivePrefs(p);

        if (enabled && !watchOnlyMulticast && sessionDesired.get()) {
            startGpsForwardingIfPermitted();
        } else {
            stopGpsForwarding(true);
        }
    }

    public void notifyLocationPermissionChanged() {
        DeviceStore.Prefs p = loadActivePrefs();
        if (p.gpsForwardEnabled && !watchOnlyMulticast && sessionDesired.get()) {
            startGpsForwardingIfPermitted();
        }
    }

    public void notifyMicPermissionChanged() {
        refreshMicUplinkLoopState();
    }

    public void syncHostClipboardNow() {
        if (clipboardManager == null) return;
        try {
            if (!clipboardManager.hasPrimaryClip()) return;
            ClipData clip = clipboardManager.getPrimaryClip();
            if (clip == null || clip.getItemCount() <= 0) return;
            ClipData.Item item = clip.getItemAt(0);
            Uri uri = item.getUri();
            if (uri != null && isImageUri(this, uri)) {
                if (!uri.toString().equals(lastReceivedClipImageUri)) {
                    sendImageUriClipboardAsync(uri, false);
                }
                return;
            }
            CharSequence cs = item.coerceToText(this);
            if (cs == null) return;
            syncClipboardTextFromHost(cs.toString(), true);
        } catch (Throwable ignored) {}
    }

    public void sendClipboardImageNow() {
        if (clipboardManager == null || !clipboardManager.hasPrimaryClip()) {
            notifyUser("Clipboard máy này đang trống");
            return;
        }
        try {
            ClipData clip = clipboardManager.getPrimaryClip();
            if (clip == null || clip.getItemCount() <= 0) {
                notifyUser("Clipboard không có dữ liệu");
                return;
            }
            Uri uri = clip.getItemAt(0).getUri();
            if (uri == null || !isImageUri(this, uri)) {
                notifyUser("Clipboard hiện không chứa ảnh (chỉ có văn bản)");
                return;
            }
            sendImageUriClipboardAsync(uri, true);
        } catch (Throwable t) {
            notifyUser("Không đọc được ảnh Clipboard: " + t.getMessage());
        }
    }

    private void sendImageUriClipboardAsync(Uri uri, boolean userInitiated) {
        bgPool.execute(() -> {
            try {
                byte[][] encoded = encodeUriAsPng(this, uri, 2048);
                if (encoded == null) {
                    if (userInitiated) notifyUser("Không giải mã được ảnh từ Clipboard");
                    return;
                }
                byte[] pngBytes = encoded[0];
                int w = (encoded[1][0] & 0xFF) << 8 | (encoded[1][1] & 0xFF);
                int h = (encoded[1][2] & 0xFF) << 8 | (encoded[1][3] & 0xFF);
                ContinuityPeer cp = ensureContinuityStarted(this);
                if (userInitiated) {
                    List<ContinuityPeer.PeerInfo> peers = cp.getPeers();
                    if (peers.isEmpty()) {
                        notifyUser("Chưa thấy máy nào bật Omni-Cute / OmniDrop cùng Wi-Fi");
                        return;
                    }
                    int sent = 0;
                    for (ContinuityPeer.PeerInfo p : peers) {
                        try {
                            cp.sendImageClipboard(p, pngBytes, w, h);
                            sent++;
                        } catch (Throwable ignored) {}
                    }
                    notifyUser(sent > 0 ? ("Đã chia sẻ ảnh Clipboard tới " + sent + " máy") : "Không gửi được ảnh tới peer nào");
                } else {
                    cp.broadcastImageClipboard(pngBytes, w, h);
                }
            } catch (Throwable t) {
                if (userInitiated) notifyUser("Lỗi gửi ảnh Clipboard: " + t.getMessage());
            }
        });
    }

    public void syncClipboardTextFromHost(String text, boolean forceRelayPeers) {
        if (text == null || text.isEmpty() || text.equals(lastSyncedClipboard)) return;
        lastSyncedClipboard = text;
        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendSetClipboard(text);
        }
        if (forceRelayPeers) {
            ContinuityPeer cp = sharedContinuity;
            if (cp != null) {
                cp.broadcastClipboard(text);
            }
        }
    }

    public void listRemoteFiles(String dir, Callback<List<AdbTcpClient.RemoteFile>> cb) {
        final AdbTcpClient adb = adbClient;
        if (adb == null) {
            mainHandler.post(() -> cb.onError("Chưa kết nối ADB tới thiết bị"));
            return;
        }
        bgPool.execute(() -> {
            try {
                List<AdbTcpClient.RemoteFile> list = adb.listDirSync(dir);
                mainHandler.post(() -> cb.onResult(list));
            } catch (Throwable t) {
                mainHandler.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : "Lỗi đọc thư mục"));
            }
        });
    }

    public void pullRemoteFileToHost(String remotePath, String filename) {
        final AdbTcpClient adb = adbClient;
        if (adb == null) {
            notifyUser("Chưa kết nối ADB tới thiết bị");
            return;
        }
        notifyUser("Đang tải " + filename + " về máy này...");
        bgPool.execute(() -> {
            File tmp = new File(getCacheDir(), "pull_" + System.currentTimeMillis() + ".tmp");
            try {
                try (FileOutputStream fos = new FileOutputStream(tmp)) {
                    adb.pullFileSync(remotePath, fos);
                }
                String safeName = ContinuityPeer.sanitizeFilename(filename);
                SavedMediaResult res;
                try (InputStream fis = new java.io.FileInputStream(tmp)) {
                    res = saveOmniDropStream(getApplicationContext(), safeName, null, fis);
                }
                notifyUser("Đã lưu " + safeName + " vào " + res.displayPath);
            } catch (Throwable t) {
                notifyUser("Lỗi tải tệp: " + t.getMessage());
            } finally {
                //noinspection ResultOfMethodCallIgnored
                tmp.delete();
            }
        });
    }

    public void captureVmScreenshotToHost() {
        final AdbTcpClient adb = adbClient;
        if (adb == null) {
            notifyUser("Chưa kết nối ADB tới thiết bị");
            return;
        }
        final String tmpRemote = "/data/local/tmp/omni_cap_" + System.currentTimeMillis() + ".png";
        final String outName = "omnicute_" + System.currentTimeMillis() + ".png";
        notifyUser("Đang chụp ảnh màn hình về máy này...");
        bgPool.execute(() -> {
            try {
                adb.execShellCommand("screencap -p '" + tmpRemote + "'", 6000L);
                ByteArrayOutputStream bos = new ByteArrayOutputStream();
                adb.pullFileSync(tmpRemote, bos);
                byte[] png = bos.toByteArray();
                try {
                    adb.execShellCommand("rm -f '" + tmpRemote + "'", 2000L);
                } catch (Throwable ignored) {}
                String savedWhere = saveScreenshotBytes(getApplicationContext(), outName, png);
                notifyUser("Đã lưu ảnh vào " + savedWhere);
            } catch (Throwable t) {
                notifyUser("Lỗi chụp ảnh: " + t.getMessage());
            }
        });
    }

    public void pushUriToVm(Uri uri, boolean installApk) {
        final AdbTcpClient adb = adbClient;
        if (adb == null) {
            notifyUser("Chưa kết nối ADB tới thiết bị");
            return;
        }
        String name = queryDisplayName(this, uri);
        String safeName = ContinuityPeer.sanitizeFilename(name);
        notifyUser((installApk ? "Đang cài APK " : "Đang gửi ") + safeName + " sang " + targetName + "...");
        bgPool.execute(() -> {
            try {
                byte[] bytes = readUriBytes(this, uri);
                if (installApk) {
                    adb.pushFileSync(bytes, "/data/local/tmp/omni_install.apk", 0644);
                    String out = adb.execShellCommand("pm install -r /data/local/tmp/omni_install.apk; rm -f /data/local/tmp/omni_install.apk", 60_000L);
                    notifyUser("Cài APK: " + out.trim());
                } else {
                    String remotePath = "/sdcard/Download/" + safeName;
                    adb.pushFileSync(bytes, remotePath, 0644);
                    try {
                        adb.execShellCommand("am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://" + safeShellArg(remotePath) + "'", 3000L);
                    } catch (Throwable ignored) {}
                    notifyUser("Đã lưu sang " + targetName + ": " + remotePath);
                }
            } catch (Throwable t) {
                notifyUser("Lỗi gửi tệp: " + t.getMessage());
            }
        });
    }

    public void disconnectAndStop() {
        sessionDesired.set(false);
        watchOnlyMulticast = false;
        mainHandler.removeCallbacks(reconnectRunnable);
        mainHandler.removeCallbacks(wifiRecoveryRunnable);
        connectGen++;
        stopGpsForwarding(true);
        teardownTransportOnly();
        releaseMulticastLock();
        releaseWifiLock();
        releaseCpuWakeLock();
        stopForeground(STOP_FOREGROUND_REMOVE);
        updateState(State.IDLE, "Đã ngắt kết nối.", false);
        stopSelf();
    }

    private synchronized void startGpsForwardingIfPermitted() {
        if (gpsForwardRunning || watchOnlyMulticast || !sessionDesired.get()) return;
        boolean fine = checkSelfPermission("android.permission.ACCESS_FINE_LOCATION") == PackageManager.PERMISSION_GRANTED;
        boolean coarse = checkSelfPermission("android.permission.ACCESS_COARSE_LOCATION") == PackageManager.PERMISSION_GRANTED;
        if (!fine && !coarse) return;
        if (locationManager == null) {
            locationManager = (LocationManager) getSystemService(Context.LOCATION_SERVICE);
        }
        if (locationManager == null) return;

        gpsListener = new LocationListener() {
            @Override
            public void onLocationChanged(Location loc) {
                if (loc != null) forwardGpsFix(loc);
            }

            @Override
            public void onStatusChanged(String provider, int status, Bundle extras) {}

            @Override
            public void onProviderEnabled(String provider) {}

            @Override
            public void onProviderDisabled(String provider) {}
        };

        mainHandler.post(() -> {
            if (!sessionDesired.get() || watchOnlyMulticast) return;
            try {
                String[] providers = new String[]{
                        LocationManager.GPS_PROVIDER,
                        LocationManager.NETWORK_PROVIDER,
                        LocationManager.PASSIVE_PROVIDER
                };
                Location bestLast = null;
                boolean registeredAny = false;
                for (String prov : providers) {
                    try {
                        if (locationManager.getProvider(prov) != null) {
                            locationManager.requestLocationUpdates(prov, 1500L, 1.0f, gpsListener, Looper.getMainLooper());
                            registeredAny = true;
                            Location last = locationManager.getLastKnownLocation(prov);
                            if (last != null && (bestLast == null || last.getTime() > bestLast.getTime())) {
                                bestLast = last;
                            }
                        }
                    } catch (Throwable ignored) {}
                }
                gpsForwardRunning = registeredAny;
                if (bestLast != null) {
                    forwardGpsFix(bestLast);
                }
            } catch (SecurityException se) {
                gpsForwardRunning = false;
            }
        });
    }

    private synchronized void stopGpsForwarding(boolean sendDisableSignal) {
        final LocationListener listener = gpsListener;
        gpsListener = null;
        final boolean wasRunning = gpsForwardRunning;
        gpsForwardRunning = false;
        if (listener != null && locationManager != null) {
            mainHandler.post(() -> {
                try {
                    locationManager.removeUpdates(listener);
                } catch (Throwable ignored) {}
            });
        }
        if (sendDisableSignal && wasRunning) {
            ControlClient cc = controlClient;
            if (cc != null) {
                cc.sendInjectLocation(0.0, 0.0, 0f, 0f, false);
            }
            final String destIp = targetIp;
            if (destIp != null && !destIp.isEmpty()) {
                bgPool.execute(() -> {
                    try {
                        ContinuityPeer cp = sharedContinuity;
                        if (cp != null) {
                            ContinuityPeer.PeerInfo match = cp.findPeerByIp(destIp);
                            int port = (match != null && match.tcpPort > 0) ? match.tcpPort : ContinuityPeer.DEFAULT_PORT;
                            cp.sendGpsFix(destIp, port, new ContinuityPeer.GpsFix(0, 0, 0, 0f, 0f, 0f, false));
                        }
                    } catch (Throwable ignored) {}
                });
            }
        }
    }

    private void forwardGpsFix(Location loc) {
        if (!sessionDesired.get() || watchOnlyMulticast || loc == null) return;
        double lat = loc.getLatitude();
        double lon = loc.getLongitude();
        double alt = loc.hasAltitude() ? loc.getAltitude() : 0.0;
        float acc = loc.hasAccuracy() ? loc.getAccuracy() : 5.0f;
        float speed = loc.hasSpeed() ? loc.getSpeed() : 0.0f;
        float bearing = loc.hasBearing() ? loc.getBearing() : 0.0f;

        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendInjectLocation(lat, lon, acc, bearing, true);
        }
        final String destIp = targetIp;
        if (destIp != null && !destIp.isEmpty()) {
            final ContinuityPeer.GpsFix fix = new ContinuityPeer.GpsFix(lat, lon, alt, acc, speed, bearing, true);
            bgPool.execute(() -> {
                try {
                    ContinuityPeer cp = sharedContinuity;
                    if (cp != null) {
                        ContinuityPeer.PeerInfo match = cp.findPeerByIp(destIp);
                        int port = (match != null && match.tcpPort > 0) ? match.tcpPort : ContinuityPeer.DEFAULT_PORT;
                        cp.sendGpsFix(destIp, port, fix);
                    }
                } catch (Throwable ignored) {}
            });
        }
    }

    private H264SurfaceDecoder createConfiguredDecoder(int gen) {
        H264SurfaceDecoder dec = new H264SurfaceDecoder(new H264SurfaceDecoder.Listener() {
            @Override
            public void onVideoSizeChanged(int width, int height) {
                if (gen != connectGen) return;
                videoWidth = width;
                videoHeight = height;
                UiCallback cb = uiCallback;
                if (cb != null) mainHandler.post(() -> cb.onVideoSizeChanged(width, height));
            }

            @Override
            public void onNeedKeyFrame() {
                if (gen != connectGen || watchOnlyMulticast) return;
                ControlClient cc = controlClient;
                if (cc != null) cc.sendRequestIDR();
            }

            @Override
            public void onDecoderError(String message) {
                if (gen != connectGen) return;
                notifyUser(message);
            }

            @Override
            public void onCodecUnsupportedFallback(int failedCodecId) {
                if (gen != connectGen || watchOnlyMulticast) return;
                DeviceStore.Prefs p = loadActivePrefs();
                p.videoCodecMode = ControlClient.VIDEO_CODEC_H264;
                saveActivePrefs(p);
                ControlClient cc = controlClient;
                if (cc != null) {
                    int mask = ControlClient.buildCodecFeatureMask(
                            p.intraRefreshEnabled,
                            true,
                            p.vrrIdleEnabled,
                            p.thermalCapTenthsC > 0,
                            p.rsFecEnabled
                    );
                    cc.sendSetVideoCodec(ControlClient.VIDEO_CODEC_H264, mask);
                }
                notifyUser("Không hỗ trợ decode " + codecNameForId(failedCodecId) + ", tự chuyển về H.264");
            }
        });
        this.decoder = dec;
        if (pendingSurface != null) {
            dec.setSurface(pendingSurface);
        }
        return dec;
    }

    private UdpVideoReceiver.Listener makeVideoListener(int gen) {
        return new UdpVideoReceiver.Listener() {
            @Override
            public void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey) {
                onVideoFrame(data, length, vidW, vidH, isConfig, isKey, UdpVideoReceiver.CODEC_H264, false);
            }

            @Override
            public void onVideoFrame(
                    byte[] data,
                    int length,
                    int vidW,
                    int vidH,
                    boolean isConfig,
                    boolean isKey,
                    int codecId,
                    boolean isCameraStream
            ) {
                if (gen != connectGen || !sessionDesired.get()) return;
                if (!isConfig && firstFrameDelivered.compareAndSet(false, true)) {
                    String msg = watchOnlyMulticast
                            ? ("Đang xem Multicast " + mcastGroup + ":" + mcastVideoPort)
                            : ("Đang kết nối " + targetName);
                    updateState(State.STREAMING, msg, false);
                    UiCallback cb = uiCallback;
                    if (cb != null) mainHandler.post(cb::onFirstFrameRendered);

                    String pkg = pendingLaunchPkg;
                    String nKey = pendingLaunchNotifKey;
                    if (!pkg.isEmpty() || !nKey.isEmpty()) {
                        pendingLaunchPkg = "";
                        pendingLaunchNotifKey = "";
                        ControlClient cc = controlClient;
                        if (cc != null && !watchOnlyMulticast) {
                            cc.sendLaunchPackage(pkg, nKey);
                        }
                    }
                }
                H264SurfaceDecoder activeDec = decoder;
                if (activeDec != null) {
                    activeDec.feedVideoFrame(data, length, vidW, vidH, isConfig, isKey, codecId);
                }
            }

            @Override
            public void onRequestIDR() {
                if (gen != connectGen || watchOnlyMulticast) return;
                ControlClient cc = controlClient;
                if (cc != null) cc.sendRequestIDR();
            }

            @Override
            public void onNackIDR(long frameSeq, int baseFragIdx, int missingMask32) {
                if (gen != connectGen || watchOnlyMulticast) return;
                ControlClient cc = controlClient;
                if (cc != null) cc.sendNackIDR(frameSeq, baseFragIdx, missingMask32);
            }

            @Override
            public void onStatusReport(int lossPermille, int fecPermille, int jitterMs, int nackDelta) {
                if (gen != connectGen || watchOnlyMulticast) return;
                ControlClient cc = controlClient;
                DeviceStore.Prefs cur = prefs;
                boolean abr = (cur == null) || cur.adaptiveBitrate;
                if (cc != null) {
                    cc.sendReceiverStatus(lossPermille, fecPermille, jitterMs, lastRttMs, nackDelta, abr);
                }
            }

            @Override
            public void onTelemetry(UdpVideoReceiver.Telemetry t) {
                if (gen != connectGen) return;
                lastTelemetry = t;
                lastFps = t.fps;
                lastFec = t.fecRecovered;
                UiCallback cb = uiCallback;
                if (cb != null) {
                    mainHandler.post(() -> {
                        cb.onTelemetryUpdated(t.fps, t.fecRecovered);
                        cb.onAeronTelemetryUpdated(t, lastRttMs);
                    });
                }
            }
        };
    }

    private void startMulticastWatchInternal() {
        final int gen = ++connectGen;
        stopGpsForwarding(false);
        teardownTransportOnly();
        firstFrameDelivered.set(false);
        prefs = store.loadPrefs();

        final WifiNetworkHelper wifi = getSharedWifiHelper(this);
        acquireMulticastLock();

        updateState(
                State.CONNECTING,
                "Đang lắng nghe Multicast " + mcastGroup + ":" + mcastVideoPort + " / " + mcastAudioPort
                        + "\n(Chỉ xem/nghe, không chiếm ADB — chờ IDR từ máy phát...)",
                false
        );
        createConfiguredDecoder(gen);

        bgPool.execute(() -> {
            if (!connectionGenerationBusy.compareAndSet(false, true)) {
                try { Thread.sleep(150L); } catch (InterruptedException ignored) {}
            }
            Thread prevTd = this.lastTeardownThread;
            if (prevTd != null && prevTd.isAlive()) {
                try { prevTd.join(500L); } catch (InterruptedException ignored) {}
            }
            try {
                if (gen != connectGen || !sessionDesired.get() || !watchOnlyMulticast) return;
                wifi.refreshCachedNetwork();
                UdpVideoReceiver rx = UdpVideoReceiver.forMulticast(
                        mcastGroup, mcastVideoPort, wifi, makeVideoListener(gen));
                if (gen != connectGen || !sessionDesired.get() || !watchOnlyMulticast) {
                    rx.stop();
                    return;
                }
                this.videoReceiver = rx;

                AudioStreamClient ac = AudioStreamClient.forMulticast(
                        mcastGroup, mcastAudioPort, wifi, new AndroidAudioSink());
                if (gen != connectGen || !sessionDesired.get() || !watchOnlyMulticast) {
                    ac.stop();
                    rx.stop();
                    return;
                }
                this.audioClient = ac;
                ac.start();
                rx.start();
                updateNotificationText();
            } catch (Throwable t) {
                if (gen == connectGen && sessionDesired.get() && watchOnlyMulticast) {
                    updateState(State.ERROR, "Lỗi mở Multicast: " + t.getMessage(), true);
                }
            } finally {
                connectionGenerationBusy.set(false);
            }
        });
    }

    private static final class RouteCandidate {
        final String mode;
        final OmniAwareClient.AwarePeer awarePeer;
        final String rHost;
        final int rPort;
        final String rName;
        final String rToken;
        final String agentId;
        final int adbPort;

        RouteCandidate(
                String mode,
                OmniAwareClient.AwarePeer awarePeer,
                String rHost,
                int rPort,
                String rName,
                String rToken,
                String agentId,
                int adbPort
        ) {
            this.mode = mode;
            this.awarePeer = awarePeer;
            this.rHost = rHost != null ? rHost : "";
            this.rPort = rPort;
            this.rName = rName != null ? rName : "";
            this.rToken = rToken != null ? rToken : "";
            this.agentId = agentId != null ? agentId : "";
            this.adbPort = adbPort;
        }

        boolean isSingleTcp() {
            return "aware".equals(mode) || "lan_v2".equals(mode) || "cloud_v2".equals(mode);
        }

        String displayLabel() {
            if ("aware".equals(mode)) return "Wi-Fi Aware P2P";
            if ("lan_v2".equals(mode)) return "ORLY v2 (" + (rName.isEmpty() ? rHost : rName) + ")";
            if ("cloud_v2".equals(mode)) return "Cloud ORLY v2 (" + rHost + ")";
            if ("lan_v1".equals(mode)) return "LAN Relay (" + (rName.isEmpty() ? rHost : rName) + ")";
            return "Wi-Fi trực tiếp";
        }
    }

    private List<RouteCandidate> buildRouteCandidates(
            boolean isAutoRetry,
            WifiNetworkHelper wifi,
            DeviceStore.Prefs curPrefs
    ) {
        List<RouteCandidate> out = new ArrayList<>();
        boolean hasRealIp = !targetIp.isEmpty() && !DeviceStore.isSyntheticAgentIp(targetIp);
        int basePort = targetPort > 0 ? targetPort : 5555;

        OmniAwareClient aware = ensureAwareClientStarted(this);
        OmniAwareClient.AwarePeer awarePeer = (aware != null && curPrefs.wifiAwareEnabled)
                ? aware.findPeer(targetAgentId, targetName)
                : null;
        if (awarePeer != null) {
            int p = awarePeer.adbPort > 0 ? awarePeer.adbPort : basePort;
            out.add(new RouteCandidate("aware", awarePeer, "", 0, "Wi-Fi Aware P2P", "", awarePeer.deviceId, p));
        }

        if (hasRealIp) {
            out.add(new RouteCandidate("direct", null, "", 0, "", "", targetAgentId, basePort));
        }

        List<ContinuityPeer.PeerInfo> relayPeers = new ArrayList<>();
        if (this.relayPort > 0 && !this.relayHost.isEmpty() && !this.relayHost.equals(targetIp)) {
            String rLabel = !this.relayName.isEmpty() ? this.relayName : this.relayHost;
            relayPeers.add(new ContinuityPeer.PeerInfo(
                    "pref", rLabel, "", this.relayHost, ContinuityPeer.DEFAULT_PORT,
                    System.currentTimeMillis(), "", 0, this.relayPort));
        }
        ContinuityPeer cpDiscovery = sharedContinuity;
        if (cpDiscovery != null) {
            for (ContinuityPeer.PeerInfo rp : cpDiscovery.getRelayPeers()) {
                if (targetIp.equals(rp.ip)) continue;
                boolean dup = false;
                for (ContinuityPeer.PeerInfo ex : relayPeers) {
                    if (ex.ip.equals(rp.ip) && ex.relayPort == rp.relayPort) {
                        dup = true;
                        break;
                    }
                }
                if (!dup) relayPeers.add(rp);
            }
        }

        for (ContinuityPeer.PeerInfo rp : relayPeers) {
            String matchedId = targetAgentId;
            int matchedPort = basePort;
            if (matchedId.isEmpty() || isAutoRetry) {
                try {
                    List<LanRelayClient.RelayAgentInfo> ags = LanRelayClient.listAgents(
                            rp.ip, rp.relayPort, "", 1200, wifi);
                    for (LanRelayClient.RelayAgentInfo ag : ags) {
                        if ((!targetAgentId.isEmpty() && targetAgentId.equals(ag.deviceId))
                                || (targetAgentId.isEmpty() && targetName.equalsIgnoreCase(ag.name))) {
                            matchedId = ag.deviceId;
                            if (ag.adbPort > 0) matchedPort = ag.adbPort;
                            break;
                        }
                    }
                } catch (Throwable ignored) {}
            }
            if (!matchedId.isEmpty()) {
                out.add(new RouteCandidate("lan_v2", null, rp.ip, rp.relayPort, rp.name, "", matchedId, matchedPort));
            }
            if (hasRealIp) {
                out.add(new RouteCandidate("lan_v1", null, rp.ip, rp.relayPort, rp.name, "", targetAgentId, basePort));
            }
        }

        String cHost = curPrefs.cloudRelayHost != null ? curPrefs.cloudRelayHost.trim() : "";
        int cPort = curPrefs.cloudRelayPort > 0 ? curPrefs.cloudRelayPort : LanRelayClient.DEFAULT_CLOUD_RELAY_PORT;
        String cTok = !this.relayToken.isEmpty() ? this.relayToken : (curPrefs.cloudRelayToken != null ? curPrefs.cloudRelayToken : "");
        if (!cHost.isEmpty()) {
            String matchedId = targetAgentId;
            int matchedPort = basePort;
            if (matchedId.isEmpty() || isAutoRetry) {
                try {
                    List<LanRelayClient.RelayAgentInfo> cAgs = LanRelayClient.listAgents(
                            cHost, cPort, cTok, 1800, wifi);
                    for (LanRelayClient.RelayAgentInfo ag : cAgs) {
                        if ((!targetAgentId.isEmpty() && targetAgentId.equals(ag.deviceId))
                                || (targetAgentId.isEmpty() && targetName.equalsIgnoreCase(ag.name))) {
                            matchedId = ag.deviceId;
                            if (ag.adbPort > 0) matchedPort = ag.adbPort;
                            break;
                        }
                    }
                } catch (Throwable ignored) {}
            }
            if (!matchedId.isEmpty()) {
                out.add(new RouteCandidate("cloud_v2", null, cHost, cPort, "Cloud Relay", cTok, matchedId, matchedPort));
            }
        } else if ("cloud_v2".equals(hintedTransportMode) && this.relayPort > 0 && !this.relayHost.isEmpty() && !targetAgentId.isEmpty()) {
            out.add(new RouteCandidate("cloud_v2", null, this.relayHost, this.relayPort, "Cloud Relay", cTok, targetAgentId, basePort));
        }

        if (out.size() > 1) {
            if (!isAutoRetry && !hintedTransportMode.isEmpty()) {
                out.sort((a, b) -> {
                    boolean ha = hintedTransportMode.equals(a.mode);
                    boolean hb = hintedTransportMode.equals(b.mode);
                    return Boolean.compare(hb, ha);
                });
            } else if (isAutoRetry && !lastFailedTransportMode.isEmpty()) {
                out.sort((a, b) -> {
                    boolean fa = lastFailedTransportMode.equals(a.mode);
                    boolean fb = lastFailedTransportMode.equals(b.mode);
                    return Boolean.compare(fa, fb);
                });
            }
        }
        return out;
    }

    private void startOrReconnectInternal(boolean isAutoRetry) {
        final int gen = ++connectGen;
        teardownTransportOnly();
        firstFrameDelivered.set(false);
        prefs = loadActivePrefs();
        this.mcastGroup = prefs.multicastGroup;
        this.mcastVideoPort = prefs.multicastVideoPort;
        this.mcastAudioPort = prefs.multicastAudioPort;

        final WifiNetworkHelper wifi = getSharedWifiHelper(this);
        if (sharedContinuity != null && !targetIp.isEmpty() && !DeviceStore.isSyntheticAgentIp(targetIp)) {
            sharedContinuity.addHintIp(targetIp);
        }

        String addrText = DeviceStore.isSyntheticAgentIp(targetIp) || targetIp.isEmpty()
                ? (!targetAgentId.isEmpty() ? targetAgentId : "P2P/Relay")
                : (targetIp + ":" + targetPort);
        updateState(
                isAutoRetry ? State.RECONNECTING : State.CONNECTING,
                isAutoRetry
                        ? ("Đang tự kết nối lại " + targetName + " (lần " + reconnectAttempt + ")...")
                        : ("Đang kết nối " + targetName + " (" + addrText + ")..."),
                false
        );

        createConfiguredDecoder(gen);

        bgPool.execute(() -> {
            if (!connectionGenerationBusy.compareAndSet(false, true)) {
                try { Thread.sleep(150L); } catch (InterruptedException ignored) {}
            }
            Thread prevTd = this.lastTeardownThread;
            if (prevTd != null && prevTd.isAlive()) {
                try { prevTd.join(500L); } catch (InterruptedException ignored) {}
            }
            try {
                if (gen != connectGen || !sessionDesired.get() || watchOnlyMulticast) return;
                wifi.refreshCachedNetwork();
                byte[] jarBytes = loadServerJarAsset();
                AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());
                OmniAwareClient awareClient = getSharedAwareClient();

                AdbTcpClient.AuthStatusListener authListener = () -> updateState(
                        currentState,
                        "Đang chờ xác nhận RSA trên " + targetName + "...\nHãy bấm 'Luôn cho phép' trên thiết bị nguồn.",
                        false
                );

                List<RouteCandidate> candidates = buildRouteCandidates(isAutoRetry, wifi, prefs);
                if (candidates.isEmpty()) {
                    throw new IOException("Không có tuyến kết nối khả dụng tới " + targetName);
                }

                List<HappyEyeballsRacer.Attempt<AdbTcpClient>> attempts = new ArrayList<>(candidates.size());
                for (RouteCandidate cand : candidates) {
                    attempts.add(new HappyEyeballsRacer.Attempt<AdbTcpClient>() {
                        @Override
                        public String label() {
                            return cand.displayLabel();
                        }

                        @Override
                        public AdbTcpClient run() throws Exception {
                            if (gen != connectGen || !sessionDesired.get()) {
                                throw new IOException("Đã hủy kết nối");
                            }
                            switch (cand.mode) {
                                case "aware":
                                    if (awareClient == null || cand.awarePeer == null) {
                                        throw new IOException("Wi-Fi Aware peer unavailable");
                                    }
                                    return AdbTcpClient.connectWithSocketConnector(
                                            () -> awareClient.openTunnel(cand.awarePeer, cand.adbPort, 4_000),
                                            crypto, 45_000, authListener);
                                case "lan_v2":
                                case "cloud_v2": {
                                    int cTimeout = "cloud_v2".equals(cand.mode) ? 5_000 : 2_800;
                                    return AdbTcpClient.connectViaRelayAgent(
                                            cand.rHost, cand.rPort, cand.rToken, cand.agentId,
                                            cand.adbPort, crypto, cTimeout, 45_000, authListener, wifi);
                                }
                                case "lan_v1":
                                    return AdbTcpClient.connectViaRelay(
                                            cand.rHost, cand.rPort, targetIp, cand.adbPort,
                                            crypto, 2_800, 45_000, authListener, wifi);
                                case "direct":
                                default:
                                    return AdbTcpClient.connect(
                                            targetIp, cand.adbPort, crypto, 2_500, 45_000, authListener, wifi);
                            }
                        }
                    });
                }

                updateState(currentState, "Đang đua " + candidates.size() + " tuyến kết nối tới " + targetName + "...", false);
                AdbTcpClient client = null;
                RouteCandidate chosen = null;
                try {
                    HappyEyeballsRacer.RaceResult<AdbTcpClient> won = HappyEyeballsRacer.race(
                            attempts,
                            250L,
                            350L,
                            () -> gen != connectGen || !sessionDesired.get(),
                            loser -> {
                                try { loser.close(); } catch (Throwable ignored) {}
                            }
                    );
                    if (won == null) {
                        return;
                    }
                    client = won.value;
                    chosen = candidates.get(won.index);
                } catch (Throwable err) {
                    if (err instanceof IOException) throw (IOException) err;
                    throw new IOException(err.getMessage() != null ? err.getMessage() : "Không kết nối được tới " + targetName, err);
                }

                if (client == null || chosen == null) {
                    throw new IOException("Không kết nối được tới " + targetName);
                }

                boolean singleTcpMode = chosen.isSingleTcp();
                this.activeTransportMode = chosen.mode;
                this.relayHost = chosen.rHost;
                this.relayPort = chosen.rPort;
                this.relayName = chosen.rName;
                if (!chosen.agentId.isEmpty()) {
                    this.targetAgentId = chosen.agentId;
                }

                if (gen != connectGen || !sessionDesired.get()) {
                    client.close();
                    return;
                }
                this.adbClient = client;
                final AdbTcpClient connectedClient = client;
                bgPool.execute(() -> queryDeviceMetadata(connectedClient));

                UdpVideoReceiver rx = null;
                AudioStreamClient ac = null;
                boolean launchMulticast = false;
                int udpPort = 0;
                int audioPort = 0;

                if (!singleTcpMode) {
                    rx = new UdpVideoReceiver(0, makeVideoListener(gen), wifi);
                    udpPort = rx.localPort;
                    this.unicastVideoPort = udpPort;

                    ac = new AudioStreamClient(0, new AndroidAudioSink(), wifi);
                    audioPort = ac.localPort;
                    this.unicastAudioPort = audioPort;

                    launchMulticast = ("direct".equals(chosen.mode)) && prefs.multicastEnabled;
                    if (launchMulticast) {
                        try {
                            rx.stop();
                            ac.stop();
                            acquireMulticastLock();
                            rx = UdpVideoReceiver.forMulticast(
                                    mcastGroup, mcastVideoPort, wifi, makeVideoListener(gen));
                            ac = AudioStreamClient.forMulticast(
                                    mcastGroup, mcastAudioPort, wifi, new AndroidAudioSink());
                        } catch (Throwable mcastErr) {
                            releaseMulticastLock();
                            launchMulticast = false;
                            prefs.multicastEnabled = false;
                            saveActivePrefs(prefs);
                            rx = new UdpVideoReceiver(udpPort, makeVideoListener(gen), wifi);
                            ac = new AudioStreamClient(audioPort, new AndroidAudioSink(), wifi);
                        }
                    } else {
                        releaseMulticastLock();
                    }
                    this.videoReceiver = rx;
                    this.audioClient = ac;
                    ac.start();
                } else {
                    releaseMulticastLock();
                    this.activeUdpRelay = null;
                }

                String relaySuffix;
                if ("aware".equals(chosen.mode)) {
                    relaySuffix = " (P2P Aware)";
                } else if ("cloud_v2".equals(chosen.mode)) {
                    relaySuffix = " (Cloud Relay)";
                } else if ("lan_v2".equals(chosen.mode)) {
                    String rl = !chosen.rName.isEmpty() ? chosen.rName : chosen.rHost;
                    relaySuffix = " (Relay v2 " + rl + ")";
                } else if ("lan_v1".equals(chosen.mode)) {
                    String rl = !chosen.rName.isEmpty() ? chosen.rName : chosen.rHost;
                    relaySuffix = " (qua Relay " + rl + ")";
                } else {
                    relaySuffix = "";
                }

                updateState(currentState, "Đang kiểm tra / nạp engine Omni-Cute v7.3" + relaySuffix + "...", false);
                try {
                    client.execShellCommand("pkill -f '[u]dp-mirror-server-android\\.jar' || true", 2000L);
                } catch (Throwable ignored) {}
                String expectedTag = computeCrc32Hex(jarBytes) + "_" + jarBytes.length;
                boolean needPush = true;
                try {
                    String remoteTag = client.execShellCommand("cat '" + REMOTE_JAR_CRC_PATH + "' 2>/dev/null || true", 2000L).trim();
                    if (expectedTag.equals(remoteTag)) {
                        String existsOk = client.execShellCommand("test -s '" + REMOTE_JAR_PATH + "' && echo OK || true", 2000L).trim();
                        if ("OK".equals(existsOk)) {
                            needPush = false;
                        }
                    }
                } catch (Throwable ignored) {}
                if (needPush) {
                    client.pushFileSync(jarBytes, REMOTE_JAR_PATH, 0644);
                    try {
                        client.execShellCommand("printf '%s' '" + expectedTag + "' > '" + REMOTE_JAR_CRC_PATH + "'", 2000L);
                    } catch (Throwable ignored) {}
                }
                try {
                    client.execShellCommand("input keyevent KEYCODE_WAKEUP", 3000L);
                } catch (Throwable ignored) {}

                String serverDestIp;
                int serverVideoPort;
                int serverAudioPort = 0;
                if (singleTcpMode) {
                    this.activeUdpRelay = null;
                    serverDestIp = "local";
                    serverVideoPort = 0;
                } else if ("lan_v1".equals(chosen.mode)) {
                    LanRelayClient.UdpBridgeSession bridge = LanRelayClient.openUdpBridge(
                            chosen.rHost, chosen.rPort, targetIp, udpPort, audioPort, 4000, wifi);
                    this.activeUdpRelay = bridge;
                    serverDestIp = bridge.relayIp;
                    serverVideoPort = bridge.relayVideoPort;
                    serverAudioPort = bridge.relayAudioPort;
                } else {
                    this.activeUdpRelay = null;
                    serverDestIp = LanScanner.localIPv4ForTarget(targetIp);
                    serverVideoPort = udpPort;
                    serverAudioPort = audioPort;
                }

                String sockName = "udpmirror_" + (100000 + new Random().nextInt(899999));
                int audioFlags = ControlClient.buildAudioFlags(
                        prefs.micUplinkEnabled, true, prefs.preferBtHfp, prefs.keepSystemAudioOnSource);
                int effectiveCodecMode = resolveEffectiveCodecMode(prefs.videoCodecMode);
                String codecArg = codecArgForMode(effectiveCodecMode);

                StringBuilder cmd = new StringBuilder();
                cmd.append("CLASSPATH=").append(REMOTE_JAR_PATH)
                        .append(" app_process / local.mike.udpmirror.Server ")
                        .append(serverDestIp).append(" ").append(serverVideoPort)
                        .append(" localabstract:").append(sockName)
                        .append(" ").append(prefs.maxSize)
                        .append(" ").append(prefs.bitrateBps)
                        .append(" 60 ")
                        .append(pixelScreenOn ? "0" : "1");
                if (autoFitVm && vmWidth >= 480 && vmHeight >= 480) {
                    cmd.append(" ").append(vmWidth).append("x").append(vmHeight).append(" ").append(vmDpi);
                }
                if (!singleTcpMode && serverAudioPort > 0) {
                    cmd.append(" audio_port=").append(serverAudioPort);
                }
                cmd.append(" audio_mode=").append(prefs.mediaAudioMode)
                        .append(",").append(prefs.callAudioMode)
                        .append(",").append(prefs.audioSyncDelayMs)
                        .append(",").append(audioFlags)
                        .append(" orient=").append(prefs.orientationMode)
                        .append(",").append(prefs.forceIgnoreAppOrient ? "1" : "0")
                        .append(" abr=").append(!singleTcpMode && prefs.adaptiveBitrate ? "1" : "0")
                        .append(" codec=").append(codecArg)
                        .append(" fec_mode=").append(!singleTcpMode && prefs.rsFecEnabled ? "rs" : "xor")
                        .append(" vrr=").append(prefs.vrrIdleEnabled ? "1" : "0")
                        .append(" intra_refresh=").append(prefs.intraRefreshEnabled ? "1" : "0")
                        .append(" thermal_cap=").append(Math.max(0, prefs.thermalCapTenthsC));
                if (launchMulticast) {
                    cmd.append(" mcast=").append(mcastGroup)
                            .append(":").append(mcastVideoPort)
                            .append(":").append(mcastAudioPort);
                }

                updateState(currentState, "Đang khớp màn hình " + vmWidth + "×" + vmHeight + " & mở luồng Omni-Cute...", false);
                final AdbTcpClient.AdbStream shellStream = client.openStream("shell:" + cmd.toString(), 5000L);
                if (shellStream == null) {
                    throw new IOException("Không mở được shell server trên " + targetName + ".");
                }
                this.serverShellStream = shellStream;

                Thread serverWatcher = new Thread(() -> drainServerStream(gen, shellStream), "vm-shell-watch");
                serverWatcher.setDaemon(true);
                serverWatcher.start();

                AdbTcpClient.AdbStream ctrlStream = client.openLocalAbstractWithRetry(sockName, 6000L);
                if (gen != connectGen || !sessionDesired.get()) {
                    ctrlStream.close();
                    return;
                }

                StreamVideoReader svr = null;
                if (singleTcpMode) {
                    AdbTcpClient.AdbStream vidStream = client.openRawLocalAbstractWithRetry(sockName + "_vid", 6000L);
                    if (gen != connectGen || !sessionDesired.get()) {
                        vidStream.close();
                        ctrlStream.close();
                        return;
                    }
                    svr = new StreamVideoReader(vidStream, makeVideoListener(gen));
                    this.streamVideoReader = svr;

                    try {
                        AdbTcpClient.AdbStream audStream = client.openRawLocalAbstractWithRetry(sockName + "_aud", 3500L);
                        AudioStreamClient acTcp = AudioStreamClient.forAdbStream(audStream, new AndroidAudioSink());
                        this.audioClient = acTcp;
                        acTcp.start();
                    } catch (Throwable ignored) {}
                }

                ControlClient cc = new ControlClient(ctrlStream, new ControlClient.Listener() {
                    @Override
                    public void onClipboardReceived(String text) {
                        if (gen != connectGen || text == null || text.isEmpty()) return;
                        if (text.equals(lastSyncedClipboard)) return;
                        lastSyncedClipboard = text;
                        if (isAutoClipboardEnabled()) {
                            mainHandler.post(() -> {
                                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                                if (cm != null) {
                                    cm.setPrimaryClip(ClipData.newPlainText(targetName, text));
                                }
                                Toast.makeText(getApplicationContext(), "Đã chép từ " + targetName, Toast.LENGTH_SHORT).show();
                            });
                            ContinuityPeer cp = sharedContinuity;
                            if (cp != null) {
                                cp.broadcastClipboard(text);
                            }
                        }
                    }

                    @Override
                    public void onPongReceived(int seq) {
                        if (gen != connectGen) return;
                        if (seq == lastPingSeq && lastPingSentNs > 0L) {
                            long rttNs = System.nanoTime() - lastPingSentNs;
                            lastRttMs = (int) Math.max(0L, Math.min(65535L, rttNs / 1_000_000L));
                        }
                    }

                    @Override
                    public void onAudioStatusReceived(ControlClient.AudioStatus status) {
                        if (gen != connectGen || status == null) return;
                        lastAudioStatus = status;
                        refreshMicUplinkLoopState();
                        UiCallback cb = uiCallback;
                        if (cb != null) {
                            mainHandler.post(() -> cb.onAudioStatusUpdated(status));
                        }
                    }

                    @Override
                    public void onTransportStatsReceived(ControlClient.TransportStats stats) {
                        if (gen != connectGen || stats == null) return;
                        lastTransportStats = stats;
                        virtualDisplayActive = stats.virtualDisplayActive;
                        UiCallback cb = uiCallback;
                        if (cb != null) {
                            mainHandler.post(() -> cb.onTransportStatsUpdated(stats));
                        }
                    }

                    @Override
                    public void onHapticReceived(ControlClient.HapticEvent haptic) {
                        if (gen != connectGen || haptic == null) return;
                        triggerDeviceHaptic(getApplicationContext(), haptic.kind, haptic.durationMs, haptic.intensity);
                    }

                    @Override
                    public void onDeviceHealthReceived(ControlClient.DeviceHealth health) {
                        if (gen != connectGen || health == null) return;
                        lastDeviceHealth = health;
                        boolean sensitive = health.keyguardLocked || health.secureScreen;
                        if (sensitive && !lastHealthSensitive) {
                            sendSecureUiAction("refresh", -1, -1.0, -1.0, false, 0, "");
                        }
                        lastHealthSensitive = sensitive;
                        UiCallback cb = uiCallback;
                        if (cb != null) {
                            mainHandler.post(() -> cb.onDeviceHealthUpdated(health));
                        }
                    }

                    @Override
                    public void onDisconnected() {
                        if (gen == connectGen && sessionDesired.get()) {
                            handleUnexpectedDrop("Kết nối điều khiển bị gián đoạn");
                        }
                    }
                });
                this.controlClient = cc;
                if (!pixelScreenOn) {
                    cc.sendScreenPower(false);
                }
                int initFeatureMask = ControlClient.buildCodecFeatureMask(
                        prefs.intraRefreshEnabled,
                        true,
                        prefs.vrrIdleEnabled,
                        prefs.thermalCapTenthsC > 0,
                        prefs.rsFecEnabled
                );
                cc.sendSetVideoCodec(effectiveCodecMode, initFeatureMask);
                cc.sendSetThermalPolicy(Math.max(0, prefs.thermalCapTenthsC), prefs.vrrIdleEnabled ? 1 : 0);
                reconnectAttempt = 0;

                if (svr != null) {
                    svr.start();
                } else if (rx != null) {
                    rx.start();
                }
                cc.sendRequestIDR();
                if (!pendingLaunchPkg.isEmpty() || !pendingLaunchNotifKey.isEmpty()) {
                    String lp = pendingLaunchPkg;
                    String lk = pendingLaunchNotifKey;
                    pendingLaunchPkg = "";
                    pendingLaunchNotifKey = "";
                    cc.sendLaunchPackage(lp, lk);
                }
                if (prefs.gpsForwardEnabled) {
                    startGpsForwardingIfPermitted();
                }

                updateState(State.STREAMING, "Đang kết nối " + targetName + relaySuffix, false);
                updateNotificationText();

                keepaliveScheduler = Executors.newSingleThreadScheduledExecutor();
                keepaliveScheduler.scheduleAtFixedRate(() -> {
                    ControlClient active = controlClient;
                    if (active != null && gen == connectGen && sessionDesired.get()) {
                        active.sendKeepalive();
                    }
                }, 1500L, 1500L, TimeUnit.MILLISECONDS);
                final long streamConnectedAtMs = System.currentTimeMillis();
                keepaliveScheduler.scheduleAtFixedRate(() -> {
                    ControlClient active = controlClient;
                    if (active != null && gen == connectGen && sessionDesired.get()) {
                        long now = System.currentTimeMillis();
                        if (now - streamConnectedAtMs > 6000L
                                && currentState == State.STREAMING
                                && active.getLastRxAgeMs() > 12_000L) {
                            handleUnexpectedDrop("Mất phản hồi điều khiển (timeout 12s)");
                            return;
                        }
                        lastPingSentNs = System.nanoTime();
                        lastPingSeq = active.sendPing();
                    }
                }, 500L, 2000L, TimeUnit.MILLISECONDS);
            } catch (Throwable t) {
                if (gen == connectGen && sessionDesired.get()) {
                    handleUnexpectedDrop(t.getMessage() != null ? t.getMessage() : "Không kết nối được thiết bị");
                }
            } finally {
                connectionGenerationBusy.set(false);
            }
        });
    }

    private void handleUnexpectedDrop(String reason) {
        if (!activeTransportMode.isEmpty()) {
            lastFailedTransportMode = activeTransportMode;
        }
        activeTransportMode = "";
        stopGpsForwarding(false);
        teardownTransportOnly();
        if (!sessionDesired.get()) return;
        reconnectAttempt++;
        WifiNetworkHelper wifi = sharedWifiHelper;
        String hint = (wifi != null && wifi.isLastBindBlockedByVpn() && (reason == null || !reason.contains("VPN")))
                ? " (VPN đang chặn Wi-Fi LAN — hãy bật Bypass LAN)"
                : "";
        if (reconnectAttempt <= MAX_RECONNECT_ATTEMPTS) {
            long delayMs = Math.min(10_000L, reconnectAttempt <= 2 ? reconnectAttempt * 1000L : (reconnectAttempt * 1500L));
            updateState(
                    State.RECONNECTING,
                    "Mất kết nối (" + reason + ")" + hint + "\nĐang tự nối lại lần " + reconnectAttempt + "/" + MAX_RECONNECT_ATTEMPTS + "...",
                    false
            );
            mainHandler.removeCallbacks(reconnectRunnable);
            mainHandler.postDelayed(reconnectRunnable, delayMs);
        } else {
            updateState(State.ERROR, "Không thể kết nối lại: " + reason + hint, true);
        }
    }

    private void drainServerStream(int gen, AdbTcpClient.AdbStream stream) {
        byte[] buf = new byte[2048];
        StringBuilder tail = new StringBuilder();
        try {
            int n;
            while (gen == connectGen && sessionDesired.get() && (n = stream.readBytes(buf, 0, buf.length)) != -1) {
                tail.append(new String(buf, 0, n));
                if (tail.length() > 512) {
                    tail.delete(0, tail.length() - 512);
                }
            }
        } catch (IOException ignored) {
        } finally {
            if (gen == connectGen && sessionDesired.get()) {
                String msg = tail.toString().trim();
                handleUnexpectedDrop(msg.isEmpty() ? "Server trên thiết bị nguồn đã dừng" : msg);
            }
        }
    }

    private void queryDeviceMetadata(AdbTcpClient client) {
        try {
            String raw = client.execShellCommand("getprop ro.product.model; echo ---; getprop ro.build.version.release", 2500L);
            String[] parts = raw.split("---", 2);
            String model = parts.length > 0 ? parts[0].trim() : "";
            String rel = parts.length > 1 ? parts[1].trim() : "";
            if (!model.isEmpty() || !rel.isEmpty()) {
                store.updateDeviceMetadata(targetIp, targetPort, model, rel);
                if (!model.isEmpty() && (targetName.startsWith("Android (") || "Thiết bị".equals(targetName))) {
                    targetName = model;
                    updateNotificationText();
                }
            }
        } catch (Throwable ignored) {}
    }

    private void teardownTransportOnly() {
        stopMicUplinkLoop();
        lastAudioStatus = null;
        lastTelemetry = null;
        lastTransportStats = null;
        lastDeviceHealth = null;
        lastSecureUi = null;
        lastHealthSensitive = false;
        virtualDisplayActive = false;
        lastPingSeq = -1;
        lastPingSentNs = 0L;
        lastRttMs = 0;
        if (keepaliveScheduler != null) {
            keepaliveScheduler.shutdownNow();
            keepaliveScheduler = null;
        }
        final ControlClient cc = controlClient;
        controlClient = null;
        final UdpVideoReceiver rx = videoReceiver;
        videoReceiver = null;
        if (rx != null) rx.stop();
        final StreamVideoReader svr = streamVideoReader;
        streamVideoReader = null;
        if (svr != null) svr.stop();
        final AudioStreamClient ac = audioClient;
        audioClient = null;
        final AdbTcpClient.AdbStream shell = serverShellStream;
        serverShellStream = null;
        final AdbTcpClient adb = adbClient;
        adbClient = null;
        final LanRelayClient.UdpBridgeSession udpRelay = activeUdpRelay;
        activeUdpRelay = null;
        final H264SurfaceDecoder dec = decoder;
        decoder = null;
        if (dec != null) dec.release();

        Thread bye = new Thread(() -> {
            if (cc != null) cc.sendStopAndClose();
            if (udpRelay != null) udpRelay.close();
            if (ac != null) ac.stop();
            if (shell != null) shell.close();
            if (adb != null) adb.close();
        }, "vm-svc-teardown");
        bye.setDaemon(true);
        this.lastTeardownThread = bye;
        bye.start();
    }

    private synchronized void refreshMicUplinkLoopState() {
        DeviceStore.Prefs p = this.prefs;
        ControlClient.AudioStatus st = this.lastAudioStatus;
        boolean shouldRun = sessionDesired.get()
                && audioClient != null
                && p != null
                && p.micUplinkEnabled
                && st != null
                && st.micState == ControlClient.MIC_SOFTWARE_INJECTOR
                && checkSelfPermission("android.permission.RECORD_AUDIO") == PackageManager.PERMISSION_GRANTED;

        if (shouldRun && !micUplinkRunning) {
            micUplinkRunning = true;
            Thread t = new Thread(this::runMicUplinkLoop, "aud-mic-tx");
            t.setDaemon(true);
            micUplinkThread = t;
            t.start();
        } else if (!shouldRun && micUplinkRunning) {
            stopMicUplinkLoop();
        }
    }

    private synchronized void stopMicUplinkLoop() {
        micUplinkRunning = false;
        Thread t = micUplinkThread;
        micUplinkThread = null;
        if (t != null) {
            t.interrupt();
        }
    }

    private void runMicUplinkLoop() {
        final int rate = 16000;
        final int blockFrames = 160; // 10ms
        int minBuf = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        if (minBuf <= 0) minBuf = 1280;
        AudioRecord rec = null;
        try {
            rec = new AudioRecord.Builder()
                    .setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
                    .setAudioFormat(new AudioFormat.Builder()
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setSampleRate(rate)
                            .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                            .build())
                    .setBufferSizeInBytes(Math.max(minBuf * 2, blockFrames * 8))
                    .build();
            if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
                return;
            }
            rec.startRecording();
            short[] pcm = new short[blockFrames];
            while (micUplinkRunning && sessionDesired.get()) {
                int off = 0;
                while (off < blockFrames && micUplinkRunning) {
                    int n = rec.read(pcm, off, blockFrames - off);
                    if (n > 0) {
                        off += n;
                    } else if (n == 0) {
                        Thread.sleep(2L);
                    } else {
                        return;
                    }
                }
                AudioStreamClient ac = audioClient;
                if (ac != null && off == blockFrames) {
                    ac.sendUplinkPcm16(pcm, blockFrames, 1, rate, true);
                }
            }
        } catch (Throwable ignored) {
        } finally {
            micUplinkRunning = false;
            if (rec != null) {
                try { rec.stop(); } catch (Throwable ignored) {}
                try { rec.release(); } catch (Throwable ignored) {}
            }
        }
    }

    private void updateState(State s, String msg, boolean showErrorControls) {
        this.currentState = s;
        this.statusMessage = msg;
        UiCallback cb = uiCallback;
        if (cb != null) {
            mainHandler.post(() -> cb.onStateChanged(s, msg, showErrorControls));
        }
        updateNotificationText();
    }

    private void notifyUser(String msg) {
        mainHandler.post(() -> {
            UiCallback cb = uiCallback;
            if (cb != null) cb.onStatusNotice(msg);
            Toast.makeText(getApplicationContext(), msg, Toast.LENGTH_SHORT).show();
        });
    }

    private void enterForeground(String text) {
        Notification n = buildNotification(text);
        if (Build.VERSION.SDK_INT >= 34) {
            Api34Fgs.startForegroundDataSync(this, NOTIF_ID, n);
        } else {
            startForeground(NOTIF_ID, n);
        }
    }

    private void updateNotificationText() {
        if (!sessionDesired.get()) return;
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null) {
            String txt;
            if (currentState == State.STREAMING) {
                String routeTag = "aware".equals(activeTransportMode) ? "P2P Aware"
                        : ("lan_v2".equals(activeTransportMode) ? "Relay v2"
                        : ("cloud_v2".equals(activeTransportMode) ? "Cloud Relay"
                        : ("lan_v1".equals(activeTransportMode) ? "Relay" : targetIp)));
                txt = watchOnlyMulticast
                        ? ("Đang xem Multicast (" + mcastGroup + ":" + mcastVideoPort + ") — Chạm quay lại ngay")
                        : ("Đang chạy nền (" + routeTag + ") — Chạm để quay lại ngay");
            } else {
                txt = statusMessage;
            }
            try {
                nm.notify(NOTIF_ID, buildNotification(txt));
            } catch (SecurityException ignored) {}
        }
    }

    @SuppressWarnings("deprecation")
    private Notification buildNotification(String content) {
        Intent openIntent = new Intent(this, MirrorActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        if (watchOnlyMulticast) {
            openIntent.putExtra(MirrorActivity.EXTRA_MULTICAST_WATCH, true);
            openIntent.putExtra(MirrorActivity.EXTRA_MCAST_GROUP, mcastGroup);
            openIntent.putExtra(MirrorActivity.EXTRA_MCAST_VPORT, mcastVideoPort);
            openIntent.putExtra(MirrorActivity.EXTRA_MCAST_APORT, mcastAudioPort);
            openIntent.putExtra(MirrorActivity.EXTRA_NAME, targetName);
        } else {
            openIntent.putExtra(MirrorActivity.EXTRA_IP, targetIp);
            openIntent.putExtra(MirrorActivity.EXTRA_PORT, targetPort);
            openIntent.putExtra(MirrorActivity.EXTRA_NAME, targetName);
            openIntent.putExtra(MirrorActivity.EXTRA_AGENT_ID, targetAgentId);
            openIntent.putExtra(MirrorActivity.EXTRA_TRANSPORT_MODE, activeTransportMode);
            openIntent.putExtra(MirrorActivity.EXTRA_RELAY_HOST, relayHost);
            openIntent.putExtra(MirrorActivity.EXTRA_RELAY_PORT, relayPort);
            openIntent.putExtra(MirrorActivity.EXTRA_RELAY_NAME, relayName);
            openIntent.putExtra(MirrorActivity.EXTRA_RELAY_TOKEN, relayToken);
        }
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        PendingIntent contentPi = PendingIntent.getActivity(this, 10, openIntent, piFlags);

        Intent stopIntent = new Intent(this, VmSessionService.class);
        stopIntent.setAction(ACTION_DISCONNECT);
        PendingIntent stopPi = PendingIntent.getService(this, 11, stopIntent, piFlags);

        Notification.Builder b = (Build.VERSION.SDK_INT >= 26)
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        b.setContentTitle(targetName + " • Omni-Cute")
                .setContentText(content)
                .setSmallIcon(R.drawable.ic_notif_brand)
                .setOngoing(true)
                .setContentIntent(contentPi)
                .addAction(new Notification.Action.Builder(null, "Ngắt kết nối", stopPi).build());
        return b.build();
    }

    private static void ensureChannelsStatic(Context ctx) {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) return;
        if (nm.getNotificationChannel(CHANNEL_ID) == null) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID, "Phiên điều khiển Omni-Cute", NotificationManager.IMPORTANCE_LOW);
            ch.setDescription("Giữ kết nối Omni-Cute & Universal Clipboard khi chuyển ứng dụng");
            nm.createNotificationChannel(ch);
        }
        if (nm.getNotificationChannel(MIRRORED_NOTIF_CHANNEL_ID) == null) {
            NotificationChannel ch = new NotificationChannel(
                    MIRRORED_NOTIF_CHANNEL_ID, "Thông báo phản chiếu (Omni-Cute)", NotificationManager.IMPORTANCE_HIGH);
            ch.setDescription("Thông báo từ điện thoại từ xa kèm Trả lời nhanh & Copy OTP");
            ch.enableVibration(true);
            nm.createNotificationChannel(ch);
        }
        if (nm.getNotificationChannel(OMNIDROP_CHANNEL_ID) == null) {
            NotificationChannel ch = new NotificationChannel(
                    OMNIDROP_CHANNEL_ID, "OmniDrop (Ảnh / Tệp / Liên kết)", NotificationManager.IMPORTANCE_DEFAULT);
            ch.setDescription("Thông báo khi nhận ảnh, video, tệp hoặc liên kết qua OmniDrop");
            nm.createNotificationChannel(ch);
        }
    }

    @SuppressWarnings("deprecation")
    private static void handleIncomingMirroredNotif(
            Context appCtx,
            DeviceStore ds,
            ContinuityPeer.NotificationPayload notif,
            Handler uiHandler
    ) {
        if (notif == null) return;
        if (Build.VERSION.SDK_INT >= 33
                && appCtx.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        NotificationManager nm = (NotificationManager) appCtx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) return;

        final String notifKey = !notif.notifKey.isEmpty()
                ? notif.notifKey
                : ("anon_" + notif.pkg + "_" + notif.postTime);
        final String tag = MIRRORED_TAG_PREFIX + notifKey;
        final String appLabel = !notif.appName.isEmpty() ? notif.appName : notif.pkg;
        final String adbHost = !notif.adbHost.isEmpty() ? notif.adbHost : notif.fromIp;
        final int adbPort = notif.adbPort > 0 ? notif.adbPort : 5555;
        final String peerIp = notif.fromIp;
        int resolvedPeerPort = ContinuityPeer.DEFAULT_PORT;
        ContinuityPeer cp = sharedContinuity;
        if (cp != null) {
            ContinuityPeer.PeerInfo match = !notif.fromId.isEmpty()
                    ? cp.findPeerById(notif.fromId)
                    : cp.findPeerByIp(peerIp);
            if (match != null && match.tcpPort > 0) {
                resolvedPeerPort = match.tcpPort;
            }
        }
        final int peerPort = resolvedPeerPort;

        if (!adbHost.isEmpty() && notif.adbPort > 0) {
            ds.upsertDevice(notif.fromName, adbHost, adbPort);
        }

        if (!notif.otp.isEmpty() && ds.loadPrefs().autoCopyOtp) {
            String sig = notifKey + ":" + notif.otp;
            if (!sig.equals(lastAutoCopiedOtpSig)) {
                lastAutoCopiedOtpSig = sig;
                uiHandler.post(() -> {
                    ClipboardManager cm = (ClipboardManager) appCtx.getSystemService(Context.CLIPBOARD_SERVICE);
                    if (cm != null) {
                        cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute OTP", notif.otp));
                    }
                    Toast.makeText(appCtx, "Đã tự copy OTP " + notif.otp + " (" + appLabel + ")", Toast.LENGTH_SHORT).show();
                });
            }
        }

        int reqBase = ((notifKey.hashCode() & 0x00FFFFFF) + 1) * 8;
        int imFlags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;

        Intent openIntent = new Intent(appCtx, MirrorActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        openIntent.putExtra(MirrorActivity.EXTRA_IP, adbHost);
        openIntent.putExtra(MirrorActivity.EXTRA_PORT, adbPort);
        openIntent.putExtra(MirrorActivity.EXTRA_NAME, notif.fromName.isEmpty() ? adbHost : notif.fromName);
        openIntent.putExtra(MirrorActivity.EXTRA_LAUNCH_PKG, notif.pkg);
        openIntent.putExtra(MirrorActivity.EXTRA_NOTIF_KEY, notifKey);
        openIntent.putExtra(MirrorActivity.EXTRA_PEER_IP, peerIp);
        openIntent.putExtra(MirrorActivity.EXTRA_PEER_PORT, peerPort);
        openIntent.putExtra(MirrorActivity.EXTRA_NOTIF_TAG, tag);
        openIntent.putExtra(MirrorActivity.EXTRA_LOCAL_NOTIF_ID, MIRRORED_NOTIF_BASE_ID);
        PendingIntent openPi = PendingIntent.getActivity(appCtx, reqBase + 1, openIntent, imFlags);

        Intent dismissIntent = new Intent(appCtx, NotifActionReceiver.class);
        dismissIntent.setAction(NotifActionReceiver.ACTION_DISMISS_MIRRORED);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_NOTIF_KEY, notifKey);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_NOTIF_TAG, tag);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_LOCAL_NOTIF_ID, MIRRORED_NOTIF_BASE_ID);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_PKG, notif.pkg);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_PEER_IP, peerIp);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_PEER_PORT, peerPort);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_ADB_HOST, adbHost);
        dismissIntent.putExtra(NotifActionReceiver.EXTRA_ADB_PORT, adbPort);
        PendingIntent dismissPi = PendingIntent.getBroadcast(appCtx, reqBase + 2, dismissIntent, imFlags);

        String titleText = !notif.title.isEmpty() ? notif.title : (!appLabel.isEmpty() ? appLabel : "Thông báo");
        String bodyText = notif.text;
        String subLabel = appLabel.isEmpty()
                ? notif.fromName
                : (notif.fromName.isEmpty() ? appLabel : (appLabel + " • " + notif.fromName));

        Notification.Builder b = (Build.VERSION.SDK_INT >= 26)
                ? new Notification.Builder(appCtx, MIRRORED_NOTIF_CHANNEL_ID)
                : new Notification.Builder(appCtx);
        b.setSmallIcon(R.drawable.ic_notif_brand)
                .setContentTitle(titleText)
                .setContentText(bodyText)
                .setSubText(subLabel)
                .setWhen(notif.postTime > 0 ? notif.postTime : System.currentTimeMillis())
                .setShowWhen(true)
                .setAutoCancel(true)
                .setContentIntent(openPi)
                .setDeleteIntent(dismissPi);

        String bigText = (!notif.subText.isEmpty() && !bodyText.contains(notif.subText))
                ? (bodyText + "\n" + notif.subText)
                : bodyText;
        if (!bigText.isEmpty()) {
            b.setStyle(new Notification.BigTextStyle().bigText(bigText));
        }

        if (notif.iconPng != null && notif.iconPng.length > 0) {
            try {
                Bitmap iconBmp = BitmapFactory.decodeByteArray(notif.iconPng, 0, notif.iconPng.length);
                if (iconBmp != null) {
                    b.setLargeIcon(iconBmp);
                }
            } catch (Throwable ignored) {}
        }

        if (!notif.otp.isEmpty()) {
            Intent otpIntent = new Intent(appCtx, NotifActionReceiver.class);
            otpIntent.setAction(NotifActionReceiver.ACTION_COPY_OTP);
            otpIntent.putExtra(NotifActionReceiver.EXTRA_OTP, notif.otp);
            otpIntent.putExtra(NotifActionReceiver.EXTRA_APP_NAME, appLabel);
            otpIntent.putExtra(NotifActionReceiver.EXTRA_NOTIF_TAG, tag);
            otpIntent.putExtra(NotifActionReceiver.EXTRA_LOCAL_NOTIF_ID, MIRRORED_NOTIF_BASE_ID);
            PendingIntent otpPi = PendingIntent.getBroadcast(appCtx, reqBase + 3, otpIntent, imFlags);
            b.addAction(new Notification.Action.Builder(
                    Icon.createWithResource(appCtx, R.drawable.ic_ui_clipboard),
                    "Copy " + notif.otp,
                    otpPi
            ).build());
        }

        if (notif.canReply) {
            RemoteInput remoteInput = new RemoteInput.Builder(NotifActionReceiver.EXTRA_REPLY_REMOTE_KEY)
                    .setLabel("Trả lời qua " + (appLabel.isEmpty() ? "App" : appLabel) + "...")
                    .build();
            Intent replyIntent = new Intent(appCtx, NotifActionReceiver.class);
            replyIntent.setAction(NotifActionReceiver.ACTION_REPLY_MIRRORED);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_NOTIF_KEY, notifKey);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_NOTIF_TAG, tag);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_LOCAL_NOTIF_ID, MIRRORED_NOTIF_BASE_ID);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_PKG, notif.pkg);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_APP_NAME, appLabel);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_PEER_IP, peerIp);
            replyIntent.putExtra(NotifActionReceiver.EXTRA_PEER_PORT, peerPort);
            int mutFlags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
            PendingIntent replyPi = PendingIntent.getBroadcast(appCtx, reqBase + 4, replyIntent, mutFlags);
            b.addAction(new Notification.Action.Builder(
                    Icon.createWithResource(appCtx, R.drawable.ic_ui_message_square),
                    "Trả lời",
                    replyPi
            ).addRemoteInput(remoteInput).build());
        }

        if (!adbHost.isEmpty()) {
            b.addAction(new Notification.Action.Builder(
                    Icon.createWithResource(appCtx, R.drawable.ic_ui_smartphone),
                    "Mở app",
                    openPi
            ).build());
        }

        try {
            nm.notify(tag, MIRRORED_NOTIF_BASE_ID, b.build());
        } catch (SecurityException ignored) {}
    }

    @SuppressWarnings("deprecation")
    private static void postOmniDropReceivedNotification(
            Context appCtx,
            String fromName,
            String filename,
            SavedMediaResult res
    ) {
        if (res == null || res.uri == null) return;
        if (Build.VERSION.SDK_INT >= 33
                && appCtx.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        NotificationManager nm = (NotificationManager) appCtx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) return;

        Intent viewIntent;
        if ("content".equals(res.uri.getScheme())) {
            viewIntent = new Intent(Intent.ACTION_VIEW);
            viewIntent.setDataAndType(res.uri, res.mimeType);
            viewIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } else {
            viewIntent = new Intent(appCtx, MainActivity.class);
            viewIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        }
        int reqId = (int) (System.currentTimeMillis() & 0x7FFFFFFF);
        PendingIntent pi = PendingIntent.getActivity(
                appCtx, reqId, viewIntent, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);

        Notification.Builder b = (Build.VERSION.SDK_INT >= 26)
                ? new Notification.Builder(appCtx, OMNIDROP_CHANNEL_ID)
                : new Notification.Builder(appCtx);
        b.setSmallIcon(R.drawable.ic_notif_brand)
                .setContentTitle("OmniDrop từ " + fromName)
                .setContentText("Đã lưu " + filename + " (" + res.displayPath + ")")
                .setAutoCancel(true)
                .setContentIntent(pi);
        try {
            nm.notify("omnidrop:" + reqId, 4600, b.build());
        } catch (SecurityException ignored) {}
    }

    @SuppressWarnings("deprecation")
    private static void postUrlHandoffNotification(Context appCtx, String fromName, String url, String title) {
        if (Build.VERSION.SDK_INT >= 33
                && appCtx.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        NotificationManager nm = (NotificationManager) appCtx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) return;

        Intent viewIntent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
        viewIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        int reqId = (url.hashCode() & 0x0FFFFFFF) + 5000;
        PendingIntent pi = PendingIntent.getActivity(
                appCtx, reqId, viewIntent, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);

        String displayTitle = (title != null && !title.isEmpty()) ? title : ("Liên kết từ " + fromName);
        Notification.Builder b = (Build.VERSION.SDK_INT >= 26)
                ? new Notification.Builder(appCtx, OMNIDROP_CHANNEL_ID)
                : new Notification.Builder(appCtx);
        b.setSmallIcon(R.drawable.ic_notif_brand)
                .setContentTitle(displayTitle)
                .setContentText(url)
                .setSubText("OmniDrop • " + fromName)
                .setAutoCancel(true)
                .setContentIntent(pi);
        try {
            nm.notify("omniurl:" + reqId, 4700, b.build());
        } catch (SecurityException ignored) {}
    }

    @SuppressWarnings("deprecation")
    public static void triggerDeviceHaptic(Context ctx, int kind, int durationMs, int intensity) {
        if (ctx == null || kind == ControlClient.HAPTIC_OFF) return;
        long now = SystemClock.elapsedRealtime();
        boolean urgent = (kind == ControlClient.HAPTIC_HEAVY_CLICK
                || kind == ControlClient.HAPTIC_NOTIF
                || kind == ControlClient.HAPTIC_RING);
        if (!urgent && (now - lastHapticPulseMs) < 14L) {
            return;
        }
        lastHapticPulseMs = now;

        try {
            Vibrator vib;
            if (Build.VERSION.SDK_INT >= 31) {
                VibratorManager vm = (VibratorManager) ctx.getSystemService(Context.VIBRATOR_MANAGER_SERVICE);
                vib = (vm != null) ? vm.getDefaultVibrator() : null;
            } else {
                vib = (Vibrator) ctx.getSystemService(Context.VIBRATOR_SERVICE);
            }
            if (vib == null || !vib.hasVibrator()) return;

            VibrationEffect effect;
            if (Build.VERSION.SDK_INT >= 29 && kind == ControlClient.HAPTIC_CLICK) {
                effect = VibrationEffect.createPredefined(VibrationEffect.EFFECT_CLICK);
            } else if (Build.VERSION.SDK_INT >= 29 && kind == ControlClient.HAPTIC_TICK) {
                effect = VibrationEffect.createPredefined(VibrationEffect.EFFECT_TICK);
            } else if (Build.VERSION.SDK_INT >= 29 && kind == ControlClient.HAPTIC_HEAVY_CLICK) {
                effect = VibrationEffect.createPredefined(VibrationEffect.EFFECT_HEAVY_CLICK);
            } else {
                int dur;
                int amp;
                if (kind == ControlClient.HAPTIC_TICK) {
                    dur = 8;
                    amp = 110;
                } else if (kind == ControlClient.HAPTIC_CLICK) {
                    dur = 14;
                    amp = 170;
                } else if (kind == ControlClient.HAPTIC_HEAVY_CLICK) {
                    dur = 26;
                    amp = 235;
                } else if (kind == ControlClient.HAPTIC_NOTIF) {
                    dur = clampInt(durationMs > 0 ? durationMs : 70, 35, 220);
                    amp = clampInt(intensity > 0 ? intensity : 200, 90, 255);
                } else if (kind == ControlClient.HAPTIC_RING) {
                    dur = clampInt(durationMs > 0 ? durationMs : 160, 80, 380);
                    amp = clampInt(intensity > 0 ? intensity : 230, 120, 255);
                } else {
                    dur = clampInt(durationMs > 0 ? durationMs : 18, 10, 120);
                    amp = clampInt(intensity > 0 ? intensity : 170, 70, 255);
                }
                effect = VibrationEffect.createOneShot(dur, amp);
            }
            vib.vibrate(effect);
        } catch (Throwable ignored) {}
    }

    private static int clampInt(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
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
                    wifiLock = wm.createWifiLock(mode, "pixel3controller:vm");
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

    private void acquireCpuWakeLock() {
        try {
            if (cpuWakeLock == null) {
                PowerManager pm = (PowerManager) getApplicationContext().getSystemService(Context.POWER_SERVICE);
                if (pm != null) {
                    cpuWakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "OmniCute:VmSession");
                    cpuWakeLock.setReferenceCounted(false);
                }
            }
            if (cpuWakeLock != null && !cpuWakeLock.isHeld()) {
                cpuWakeLock.acquire();
            }
        } catch (Throwable ignored) {}
    }

    private void releaseCpuWakeLock() {
        try {
            if (cpuWakeLock != null && cpuWakeLock.isHeld()) {
                cpuWakeLock.release();
            }
        } catch (Throwable ignored) {}
    }

    private static String computeCrc32Hex(byte[] data) {
        CRC32 crc = new CRC32();
        crc.update(data, 0, data.length);
        return Long.toHexString(crc.getValue());
    }

    private void acquireMulticastLock() {
        try {
            if (multicastLock == null) {
                WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    multicastLock = wm.createMulticastLock("pixel3controller:mcast");
                    multicastLock.setReferenceCounted(false);
                }
            }
            if (multicastLock != null && !multicastLock.isHeld()) {
                multicastLock.acquire();
            }
        } catch (Throwable ignored) {}
    }

    private void releaseMulticastLock() {
        try {
            if (multicastLock != null && multicastLock.isHeld()) {
                multicastLock.release();
            }
        } catch (Throwable ignored) {}
    }

    private byte[] loadServerJarAsset() throws IOException {
        try (InputStream in = getAssets().open("udp-mirror-server.jar");
             ByteArrayOutputStream bos = new ByteArrayOutputStream()) {
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) != -1) {
                bos.write(buf, 0, n);
            }
            return bos.toByteArray();
        }
    }

    public static byte[] readUriBytes(Context ctx, Uri uri) throws IOException {
        try (InputStream in = ctx.getContentResolver().openInputStream(uri);
             ByteArrayOutputStream bos = new ByteArrayOutputStream()) {
            if (in == null) throw new IOException("Không đọc được tệp");
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) != -1) {
                bos.write(buf, 0, n);
            }
            return bos.toByteArray();
        }
    }

    public static boolean isImageUri(Context ctx, Uri uri) {
        if (ctx == null || uri == null) return false;
        try {
            String mime = ctx.getContentResolver().getType(uri);
            if (mime != null && mime.toLowerCase(Locale.US).startsWith("image/")) {
                return true;
            }
        } catch (Throwable ignored) {}
        String name = queryDisplayName(ctx, uri).toLowerCase(Locale.US);
        return isImageExtension(name);
    }

    private static byte[][] encodeUriAsPng(Context ctx, Uri uri, int maxDimPx) throws IOException {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        try (InputStream in = ctx.getContentResolver().openInputStream(uri)) {
            if (in == null) return null;
            BitmapFactory.decodeStream(in, null, bounds);
        }
        int sample = 1;
        int w = bounds.outWidth;
        int h = bounds.outHeight;
        while (w / sample > maxDimPx || h / sample > maxDimPx) {
            sample *= 2;
        }
        BitmapFactory.Options opts = new BitmapFactory.Options();
        opts.inSampleSize = sample;
        Bitmap bmp;
        try (InputStream in = ctx.getContentResolver().openInputStream(uri)) {
            if (in == null) return null;
            bmp = BitmapFactory.decodeStream(in, null, opts);
        }
        if (bmp == null) return null;
        try {
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
            byte[] png = bos.toByteArray();
            int bw = bmp.getWidth();
            int bh = bmp.getHeight();
            byte[] dims = new byte[]{
                    (byte) ((bw >>> 8) & 0xFF), (byte) (bw & 0xFF),
                    (byte) ((bh >>> 8) & 0xFF), (byte) (bh & 0xFF)
            };
            return new byte[][]{png, dims};
        } finally {
            bmp.recycle();
        }
    }

    public static String queryDisplayName(Context ctx, Uri uri) {
        try (Cursor c = ctx.getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    String s = c.getString(idx);
                    if (s != null && !s.isEmpty()) return s;
                }
            }
        } catch (Throwable ignored) {}
        String path = uri.getLastPathSegment();
        return path != null ? path : ("file_" + System.currentTimeMillis());
    }

    public static long queryFileSize(Context ctx, Uri uri) {
        try (Cursor c = ctx.getContentResolver().query(uri, new String[]{OpenableColumns.SIZE}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.SIZE);
                if (idx >= 0 && !c.isNull(idx)) return c.getLong(idx);
            }
        } catch (Throwable ignored) {}
        return -1L;
    }

    public static String saveDownloadedStream(Context ctx, String displayName, String mime, InputStream in) throws IOException {
        return saveOmniDropStream(ctx, displayName, mime, in).displayPath;
    }

    private static SavedMediaResult saveOmniDropStream(
            Context ctx,
            String displayName,
            String explicitMime,
            InputStream in
    ) throws IOException {
        String safeName = ContinuityPeer.sanitizeFilename(displayName);
        String lower = safeName.toLowerCase(Locale.US);
        boolean isImg = isImageExtension(lower);
        boolean isVid = isVideoExtension(lower);
        String mime = (explicitMime != null && !explicitMime.isEmpty())
                ? explicitMime
                : inferMimeType(lower, isImg, isVid);

        if (Build.VERSION.SDK_INT >= 29) {
            if (isImg) {
                Uri uri = Api29MediaStore.saveToPictures(ctx, safeName, mime, in, null);
                return new SavedMediaResult(uri, "Pictures/OmniDrop/" + safeName, mime);
            }
            if (isVid) {
                Uri uri = Api29MediaStore.saveToMovies(ctx, safeName, mime, in);
                return new SavedMediaResult(uri, "Movies/OmniDrop/" + safeName, mime);
            }
            Uri uri = Api29MediaStore.saveToDownloads(ctx, safeName, mime, in);
            return new SavedMediaResult(uri, "Downloads/OmniDrop/" + safeName, mime);
        }

        String envDir = isImg ? Environment.DIRECTORY_PICTURES
                : (isVid ? Environment.DIRECTORY_MOVIES : Environment.DIRECTORY_DOWNLOADS);
        File base = ctx.getExternalFilesDir(envDir);
        File dir = new File(base, "OmniDrop");
        if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        File dst = new File(dir, safeName);
        try (FileOutputStream out = new FileOutputStream(dst)) {
            byte[] buf = new byte[32 * 1024];
            int n;
            while ((n = in.read(buf)) != -1) {
                out.write(buf, 0, n);
            }
        }
        MediaScannerConnection.scanFile(ctx, new String[]{dst.getAbsolutePath()}, new String[]{mime}, null);
        return new SavedMediaResult(Uri.fromFile(dst), dst.getAbsolutePath(), mime);
    }

    public static String saveScreenshotBytes(Context ctx, String displayName, byte[] png) throws IOException {
        return saveImageBytesWithMediaStore(ctx, displayName, "image/png", png).displayPath;
    }

    private static SavedMediaResult saveImageBytesWithMediaStore(
            Context ctx,
            String displayName,
            String mime,
            byte[] bytes
    ) throws IOException {
        String safeName = ContinuityPeer.sanitizeFilename(displayName);
        if (Build.VERSION.SDK_INT >= 29) {
            Uri uri = Api29MediaStore.saveToPictures(ctx, safeName, mime, null, bytes);
            return new SavedMediaResult(uri, "Pictures/OmniDrop/" + safeName, mime);
        }
        File dir = new File(ctx.getExternalFilesDir(Environment.DIRECTORY_PICTURES), "OmniDrop");
        if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        File dst = new File(dir, safeName);
        try (FileOutputStream out = new FileOutputStream(dst)) {
            out.write(bytes);
        }
        MediaScannerConnection.scanFile(ctx, new String[]{dst.getAbsolutePath()}, new String[]{mime}, null);
        return new SavedMediaResult(Uri.fromFile(dst), dst.getAbsolutePath(), mime);
    }

    private static boolean isImageExtension(String lower) {
        return lower.endsWith(".jpg")
                || lower.endsWith(".jpeg")
                || lower.endsWith(".png")
                || lower.endsWith(".webp")
                || lower.endsWith(".gif")
                || lower.endsWith(".heic")
                || lower.endsWith(".heif")
                || lower.endsWith(".bmp");
    }

    private static boolean isVideoExtension(String lower) {
        return lower.endsWith(".mp4")
                || lower.endsWith(".mov")
                || lower.endsWith(".mkv")
                || lower.endsWith(".webm")
                || lower.endsWith(".3gp");
    }

    private static String inferMimeType(String lower, boolean isImg, boolean isVid) {
        if (isImg) {
            if (lower.endsWith(".png")) return "image/png";
            if (lower.endsWith(".webp")) return "image/webp";
            if (lower.endsWith(".gif")) return "image/gif";
            if (lower.endsWith(".heic") || lower.endsWith(".heif")) return "image/heic";
            if (lower.endsWith(".bmp")) return "image/bmp";
            return "image/jpeg";
        }
        if (isVid) {
            if (lower.endsWith(".mov")) return "video/quicktime";
            if (lower.endsWith(".mkv")) return "video/x-matroska";
            if (lower.endsWith(".webm")) return "video/webm";
            if (lower.endsWith(".3gp")) return "video/3gpp";
            return "video/mp4";
        }
        if (lower.endsWith(".pdf")) return "application/pdf";
        if (lower.endsWith(".apk")) return "application/vnd.android.package-archive";
        if (lower.endsWith(".txt")) return "text/plain";
        return "application/octet-stream";
    }

    public static String safeShellArg(String s) {
        return s.replace("'", "'\"'\"'");
    }

    public interface Callback<T> {
        void onResult(T value);
        void onError(String message);
    }
}
