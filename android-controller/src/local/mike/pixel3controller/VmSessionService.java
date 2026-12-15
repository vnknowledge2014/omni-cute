package local.mike.pixel3controller;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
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
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Binder;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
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
import java.util.Random;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.AudioStreamClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.UdpVideoReceiver;

/**
 * Foreground Service keeping the ADB + LMAX UDP mirror + Continuity ("PXDR") session alive
 * across Android Recents / app-switching on Pixel Fold, with silent auto-reconnect,
 * WifiLock, and 2-way Universal Clipboard + file transfer.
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

    private static final String CHANNEL_ID = "pixel_vm_session";
    private static final int NOTIF_ID = 3001;
    private static final String REMOTE_JAR_PATH = "/data/local/tmp/udp-mirror-server.jar";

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
        void onAudioStatusUpdated(ControlClient.AudioStatus status);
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
            cv.put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/PixelMirror");
            cv.put(MediaStore.Downloads.IS_PENDING, 1);
            Uri uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new IOException("Không tạo được tệp Downloads");
            try (OutputStream out = cr.openOutputStream(uri)) {
                if (out == null) throw new IOException("Không mở được MediaStore stream");
                byte[] buf = new byte[32 * 1024];
                int n;
                while ((n = src.read(buf)) != -1) {
                    out.write(buf, 0, n);
                }
            } catch (IOException | RuntimeException e) {
                cr.delete(uri, null, null);
                throw e;
            }
            ContentValues done = new ContentValues();
            done.put(MediaStore.Downloads.IS_PENDING, 0);
            cr.update(uri, done, null, null);
            return uri;
        }

        static Uri saveToPictures(Context ctx, String displayName, byte[] pngBytes) throws IOException {
            ContentResolver cr = ctx.getContentResolver();
            ContentValues cv = new ContentValues();
            cv.put(MediaStore.Images.Media.DISPLAY_NAME, displayName);
            cv.put(MediaStore.Images.Media.MIME_TYPE, "image/png");
            cv.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/PixelMirror");
            cv.put(MediaStore.Images.Media.IS_PENDING, 1);
            Uri uri = cr.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new IOException("Không tạo được ảnh trong Pictures");
            try (OutputStream out = cr.openOutputStream(uri)) {
                if (out == null) throw new IOException("Không mở được MediaStore Image stream");
                out.write(pngBytes);
            } catch (IOException | RuntimeException e) {
                cr.delete(uri, null, null);
                throw e;
            }
            ContentValues done = new ContentValues();
            done.put(MediaStore.Images.Media.IS_PENDING, 0);
            cr.update(uri, done, null, null);
            return uri;
        }
    }

    // Process-wide shared Continuity hub so Dashboard, MirrorActivity & ShareReceiveActivity never clash on :5567
    private static final Object sharedLock = new Object();
    private static volatile ContinuityPeer sharedContinuity;
    private static volatile WifiNetworkHelper sharedWifiHelper;
    private static volatile VmSessionService activeService;
    private static volatile String lastSyncedClipboard = "";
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

    public static ContinuityPeer ensureContinuityStarted(Context ctx) {
        final Context appCtx = ctx.getApplicationContext();
        synchronized (sharedLock) {
            if (sharedWifiHelper == null) {
                sharedWifiHelper = new WifiNetworkHelper(appCtx);
                sharedWifiHelper.register();
            }
            if (sharedContinuity == null) {
                DeviceStore ds = new DeviceStore(appCtx);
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
                                        cm.setPrimaryClip(ClipData.newPlainText("Continuity " + fromName, text));
                                    }
                                    Toast.makeText(appCtx, "📋 Đã chép clipboard từ " + fromName, Toast.LENGTH_SHORT).show();
                                });
                                VmSessionService svc = activeService;
                                if (svc != null && svc.isAutoClipboardEnabled()) {
                                    ControlClient cc = svc.getControlClient();
                                    if (cc != null) cc.sendSetClipboard(text);
                                }
                            }

                            @Override
                            public void onIncomingFile(String fromName, String filename, long size, InputStream stream) throws IOException {
                                String savedWhere = saveDownloadedStream(appCtx, filename, "application/octet-stream", stream);
                                uiHandler.post(() ->
                                        Toast.makeText(appCtx, "📥 Đã nhận từ " + fromName + ": " + savedWhere, Toast.LENGTH_LONG).show()
                                );
                            }
                        }
                );
                for (DeviceStore.SavedDevice d : ds.loadDevices()) {
                    peer.addHintIp(d.ip);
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
    private ClipboardManager clipboardManager;
    private ClipboardManager.OnPrimaryClipChangedListener clipListener;

    private volatile State currentState = State.IDLE;
    private volatile String statusMessage = "Sẵn sàng";
    private volatile String targetName = "Pixel 3 XL";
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
    private volatile int lastPingSeq = -1;
    private volatile long lastPingSentNs = 0L;
    private volatile int lastRttMs = 0;
    private volatile int videoWidth = 0;
    private volatile int videoHeight = 0;
    private volatile int reconnectAttempt = 0;
    private final Object transportSwapLock = new Object();

    private volatile UiCallback uiCallback;
    private volatile Surface pendingSurface;

    private volatile H264SurfaceDecoder decoder;
    private volatile UdpVideoReceiver videoReceiver;
    private volatile AudioStreamClient audioClient;
    private volatile ControlClient.AudioStatus lastAudioStatus;
    private volatile AdbTcpClient adbClient;
    private volatile AdbTcpClient.AdbStream serverShellStream;
    private volatile ControlClient controlClient;
    private ScheduledExecutorService keepaliveScheduler;
    private volatile boolean micUplinkRunning = false;
    private volatile Thread micUplinkThread;

    private final Runnable reconnectRunnable = () -> {
        if (sessionDesired.get() && !targetIp.isEmpty()) {
            startOrReconnectInternal(true);
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        activeService = this;
        store = new DeviceStore(this);
        prefs = store.loadPrefs();
        ensureNotificationChannel();
        ensureContinuityStarted(this);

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

        if (intent != null && intent.hasExtra(EXTRA_IP)) {
            String newIp = intent.getStringExtra(EXTRA_IP);
            int newPort = intent.getIntExtra(EXTRA_PORT, 5555);
            String newName = intent.getStringExtra(EXTRA_NAME);
            int w = intent.getIntExtra(EXTRA_VM_W, 1080);
            int h = intent.getIntExtra(EXTRA_VM_H, 2092);
            int dpi = intent.getIntExtra(EXTRA_VM_DPI, 420);
            boolean af = intent.getBooleanExtra(EXTRA_AUTO_FIT, true);
            boolean soff = intent.getBooleanExtra(EXTRA_SCREEN_OFF, true);

            boolean sameTarget = !watchOnlyMulticast
                    && sessionDesired.get()
                    && targetIp.equals(newIp)
                    && targetPort == newPort
                    && currentState != State.ERROR;

            this.watchOnlyMulticast = false;
            this.targetIp = newIp != null ? newIp : "";
            this.targetPort = newPort;
            this.targetName = (newName != null && !newName.isEmpty()) ? newName : "Pixel 3 XL";
            this.vmWidth = w;
            this.vmHeight = h;
            this.vmDpi = dpi;
            this.autoFitVm = af;
            this.pixelScreenOn = !soff;
            this.prefs = store.loadPrefs();
            this.mcastGroup = prefs.multicastGroup;
            this.mcastVideoPort = prefs.multicastVideoPort;
            this.mcastAudioPort = prefs.multicastAudioPort;

            enterForeground("Đang chạy máy ảo " + this.targetName);
            acquireWifiLock();
            if (prefs.multicastEnabled) {
                acquireMulticastLock();
            } else {
                releaseMulticastLock();
            }
            if (!sameTarget && !this.targetIp.isEmpty()) {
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
        teardownTransportOnly();
        releaseMulticastLock();
        releaseWifiLock();
        activeService = null;
        bgPool.shutdownNow();
        super.onDestroy();
    }

    public boolean matchesTarget(String ip, int port) {
        return !watchOnlyMulticast && sessionDesired.get() && targetIp.equals(ip) && targetPort == port;
    }

    public boolean isWatchOnlyMulticast() { return watchOnlyMulticast; }
    public String getMcastGroup() { return mcastGroup; }
    public int getMcastVideoPort() { return mcastVideoPort; }
    public int getMcastAudioPort() { return mcastAudioPort; }
    public String getTargetName() { return targetName; }
    public String getTargetIp() { return targetIp; }
    public int getTargetPort() { return targetPort; }
    public State getCurrentState() { return currentState; }
    public int getLastFps() { return lastFps; }
    public long getLastFec() { return lastFec; }
    public UdpVideoReceiver.Telemetry getLastTelemetry() { return lastTelemetry; }
    public ControlClient.TransportStats getLastTransportStats() { return lastTransportStats; }
    public int getLastRttMs() { return lastRttMs; }
    public boolean isAutoClipboardEnabled() { return store == null || store.loadPrefs().autoSyncClipboard; }
    public ControlClient getControlClient() { return controlClient; }
    public AdbTcpClient getAdbClient() { return adbClient; }
    public ControlClient.AudioStatus getLastAudioStatus() { return lastAudioStatus; }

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
        if (targetIp.isEmpty()) return;
        mainHandler.removeCallbacks(reconnectRunnable);
        sessionDesired.set(true);
        reconnectAttempt = 0;
        startOrReconnectInternal(false);
    }

    public void setAdaptiveBitrateEnabled(boolean enabled) {
        DeviceStore.Prefs p = store.loadPrefs();
        p.adaptiveBitrate = enabled;
        store.savePrefs(p);
        this.prefs = p;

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
        DeviceStore.Prefs p = store.loadPrefs();
        p.multicastEnabled = enable;
        store.savePrefs(p);
        this.prefs = p;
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
                        notifyUser("📡 Đã bật Multicast 1→N (" + mcastGroup + ":" + mcastVideoPort + ")");
                    } catch (Throwable t) {
                        releaseMulticastLock();
                        DeviceStore.Prefs rev = store.loadPrefs();
                        rev.multicastEnabled = false;
                        store.savePrefs(rev);
                        this.prefs = rev;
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
        DeviceStore.Prefs p = store.loadPrefs();
        p.mediaAudioMode = mediaMode;
        p.callAudioMode = callMode;
        p.audioSyncDelayMs = syncDelayMs;
        p.micUplinkEnabled = micUplink;
        p.preferBtHfp = preferBtHfp;
        store.savePrefs(p);
        this.prefs = p;

        ControlClient cc = controlClient;
        if (cc != null) {
            int flags = ControlClient.buildAudioFlags(micUplink, true, preferBtHfp);
            cc.sendAudioConfig(mediaMode, callMode, syncDelayMs, flags);
        }
        refreshMicUplinkLoopState();
    }

    public void updateAudioSyncOffset(int syncDelayMs) {
        DeviceStore.Prefs p = store.loadPrefs();
        p.audioSyncDelayMs = syncDelayMs;
        store.savePrefs(p);
        this.prefs = p;

        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendAudioSyncOffset(syncDelayMs);
        }
    }

    public void updateOrientationMode(int mode, boolean forceIgnoreApp) {
        DeviceStore.Prefs p = store.loadPrefs();
        p.orientationMode = mode;
        p.forceIgnoreAppOrient = forceIgnoreApp;
        store.savePrefs(p);
        this.prefs = p;

        ControlClient cc = controlClient;
        if (cc != null) {
            cc.sendOrientation(mode, forceIgnoreApp);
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
            CharSequence cs = clip.getItemAt(0).coerceToText(this);
            if (cs == null) return;
            syncClipboardTextFromHost(cs.toString(), true);
        } catch (Throwable ignored) {}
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
            mainHandler.post(() -> cb.onError("Chưa kết nối ADB tới VM"));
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
            notifyUser("Chưa kết nối ADB tới VM");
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
                String savedDesc;
                try (InputStream fis = new java.io.FileInputStream(tmp)) {
                    savedDesc = saveDownloadedStream(getApplicationContext(), safeName, "application/octet-stream", fis);
                }
                notifyUser("✓ Đã lưu " + safeName + " vào " + savedDesc);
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
            notifyUser("Chưa kết nối ADB tới VM");
            return;
        }
        final String tmpRemote = "/data/local/tmp/vm_cap_" + System.currentTimeMillis() + ".png";
        final String outName = "pixel_vm_" + System.currentTimeMillis() + ".png";
        notifyUser("Đang chụp ảnh màn hình VM về máy này...");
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
                notifyUser("✓ Đã lưu ảnh VM vào " + savedWhere);
            } catch (Throwable t) {
                notifyUser("Lỗi chụp ảnh VM: " + t.getMessage());
            }
        });
    }

    public void pushUriToVm(Uri uri, boolean installApk) {
        final AdbTcpClient adb = adbClient;
        if (adb == null) {
            notifyUser("Chưa kết nối ADB tới VM");
            return;
        }
        String name = queryDisplayName(this, uri);
        String safeName = ContinuityPeer.sanitizeFilename(name);
        notifyUser((installApk ? "Đang cài APK " : "Đang gửi ") + safeName + " sang VM...");
        bgPool.execute(() -> {
            try {
                byte[] bytes = readUriBytes(this, uri);
                if (installApk) {
                    adb.pushFileSync(bytes, "/data/local/tmp/vm_install.apk", 0644);
                    String out = adb.execShellCommand("pm install -r /data/local/tmp/vm_install.apk; rm -f /data/local/tmp/vm_install.apk", 60_000L);
                    notifyUser("Cài APK: " + out.trim());
                } else {
                    String remotePath = "/sdcard/Download/" + safeName;
                    adb.pushFileSync(bytes, remotePath, 0644);
                    try {
                        adb.execShellCommand("am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://" + safeShellArg(remotePath) + "'", 3000L);
                    } catch (Throwable ignored) {}
                    notifyUser("✓ Đã lưu sang VM: " + remotePath);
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
        connectGen++;
        teardownTransportOnly();
        releaseMulticastLock();
        releaseWifiLock();
        stopForeground(STOP_FOREGROUND_REMOVE);
        updateState(State.IDLE, "Đã ngắt kết nối máy ảo.", false);
        stopSelf();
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
                if (gen != connectGen || !sessionDesired.get()) return;
                if (!isConfig && firstFrameDelivered.compareAndSet(false, true)) {
                    String msg = watchOnlyMulticast
                            ? ("Đang xem Multicast " + mcastGroup + ":" + mcastVideoPort)
                            : ("Đang chạy " + targetName);
                    updateState(State.STREAMING, msg, false);
                    UiCallback cb = uiCallback;
                    if (cb != null) mainHandler.post(cb::onFirstFrameRendered);
                }
                H264SurfaceDecoder activeDec = decoder;
                if (activeDec != null) {
                    activeDec.feedAnnexBFrame(data, length, vidW, vidH, isConfig, isKey);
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

    private void startOrReconnectInternal(boolean isAutoRetry) {
        final int gen = ++connectGen;
        teardownTransportOnly();
        firstFrameDelivered.set(false);
        prefs = store.loadPrefs();
        this.mcastGroup = prefs.multicastGroup;
        this.mcastVideoPort = prefs.multicastVideoPort;
        this.mcastAudioPort = prefs.multicastAudioPort;

        final WifiNetworkHelper wifi = getSharedWifiHelper(this);
        if (sharedContinuity != null && !targetIp.isEmpty()) {
            sharedContinuity.addHintIp(targetIp);
        }

        updateState(
                isAutoRetry ? State.RECONNECTING : State.CONNECTING,
                isAutoRetry
                        ? ("Đang tự kết nối lại " + targetName + " (lần " + reconnectAttempt + ")...")
                        : ("Đang khởi động máy ảo " + targetName + " (" + targetIp + ":" + targetPort + ")..."),
                false
        );

        createConfiguredDecoder(gen);

        bgPool.execute(() -> {
            if (!connectionGenerationBusy.compareAndSet(false, true)) {
                try { Thread.sleep(150L); } catch (InterruptedException ignored) {}
            }
            try {
                if (gen != connectGen || !sessionDesired.get() || watchOnlyMulticast) return;
                wifi.refreshCachedNetwork();
                byte[] jarBytes = loadServerJarAsset();
                AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());

                UdpVideoReceiver rx = new UdpVideoReceiver(0, makeVideoListener(gen), wifi);
                if (gen != connectGen || !sessionDesired.get()) {
                    rx.stop();
                    return;
                }
                int udpPort = rx.localPort;
                this.unicastVideoPort = udpPort;

                AudioStreamClient ac = new AudioStreamClient(0, new AndroidAudioSink(), wifi);
                if (gen != connectGen || !sessionDesired.get()) {
                    ac.stop();
                    rx.stop();
                    return;
                }
                int audioPort = ac.localPort;
                this.unicastAudioPort = audioPort;

                boolean launchMulticast = prefs.multicastEnabled;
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
                        store.savePrefs(prefs);
                        rx = new UdpVideoReceiver(udpPort, makeVideoListener(gen), wifi);
                        ac = new AudioStreamClient(audioPort, new AndroidAudioSink(), wifi);
                    }
                } else {
                    releaseMulticastLock();
                }

                this.videoReceiver = rx;
                this.audioClient = ac;
                ac.start();

                updateState(currentState, "Đang xác thực ADB tới " + targetName + " (" + targetIp + ":" + targetPort + ")...", false);
                AdbTcpClient client = AdbTcpClient.connect(targetIp, targetPort, crypto, 45_000, () ->
                        updateState(currentState,
                                "Đang chờ xác nhận RSA trên " + targetName + "...\nHãy bấm 'Luôn cho phép' trên Pixel 3 XL.",
                                false
                        ), wifi);
                if (gen != connectGen || !sessionDesired.get()) {
                    client.close();
                    return;
                }
                this.adbClient = client;
                bgPool.execute(() -> queryDeviceMetadata(client));

                updateState(currentState, "Đang nạp engine Aeron LMAX v5.0...", false);
                try {
                    client.execShellCommand("pkill -f local.mike.udpmirror.Server || true", 2000L);
                } catch (Throwable ignored) {}
                client.pushFileSync(jarBytes, REMOTE_JAR_PATH, 0644);
                try {
                    client.execShellCommand("input keyevent KEYCODE_WAKEUP", 3000L);
                } catch (Throwable ignored) {}

                String localIp = LanScanner.localIPv4ForTarget(targetIp);
                String sockName = "udpmirror_" + (100000 + new Random().nextInt(899999));
                int audioFlags = ControlClient.buildAudioFlags(prefs.micUplinkEnabled, true, prefs.preferBtHfp);

                StringBuilder cmd = new StringBuilder();
                cmd.append("CLASSPATH=").append(REMOTE_JAR_PATH)
                        .append(" app_process / local.mike.udpmirror.Server ")
                        .append(localIp).append(" ").append(udpPort)
                        .append(" localabstract:").append(sockName)
                        .append(" ").append(prefs.maxSize)
                        .append(" ").append(prefs.bitrateBps)
                        .append(" 60 ")
                        .append(pixelScreenOn ? "0" : "1");
                if (autoFitVm && vmWidth >= 480 && vmHeight >= 480) {
                    cmd.append(" ").append(vmWidth).append("x").append(vmHeight).append(" ").append(vmDpi);
                }
                cmd.append(" audio_port=").append(audioPort)
                        .append(" audio_mode=").append(prefs.mediaAudioMode)
                        .append(",").append(prefs.callAudioMode)
                        .append(",").append(prefs.audioSyncDelayMs)
                        .append(",").append(audioFlags)
                        .append(" orient=").append(prefs.orientationMode)
                        .append(",").append(prefs.forceIgnoreAppOrient ? "1" : "0")
                        .append(" abr=").append(prefs.adaptiveBitrate ? "1" : "0");
                if (launchMulticast) {
                    cmd.append(" mcast=").append(mcastGroup)
                            .append(":").append(mcastVideoPort)
                            .append(":").append(mcastAudioPort);
                }

                updateState(currentState, "Đang khớp màn hình " + vmWidth + "×" + vmHeight + " & mở luồng LMAX v5.0...", false);
                final AdbTcpClient.AdbStream shellStream = client.openStream("shell:" + cmd.toString(), 5000L);
                if (shellStream == null) {
                    throw new IOException("Không mở được shell server trên Pixel 3 XL.");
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
                                Toast.makeText(getApplicationContext(), "📋 Đã chép từ " + targetName, Toast.LENGTH_SHORT).show();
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
                        UiCallback cb = uiCallback;
                        if (cb != null) {
                            mainHandler.post(() -> cb.onTransportStatsUpdated(stats));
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
                reconnectAttempt = 0;

                rx.start();
                cc.sendRequestIDR();
                updateState(State.STREAMING, "Đang kết nối " + targetName, false);
                updateNotificationText();

                keepaliveScheduler = Executors.newSingleThreadScheduledExecutor();
                keepaliveScheduler.scheduleAtFixedRate(() -> {
                    ControlClient active = controlClient;
                    if (active != null && gen == connectGen && sessionDesired.get()) {
                        active.sendKeepalive();
                    }
                }, 1500L, 1500L, TimeUnit.MILLISECONDS);
                keepaliveScheduler.scheduleAtFixedRate(() -> {
                    ControlClient active = controlClient;
                    if (active != null && gen == connectGen && sessionDesired.get()) {
                        lastPingSentNs = System.nanoTime();
                        lastPingSeq = active.sendPing();
                    }
                }, 500L, 2000L, TimeUnit.MILLISECONDS);
            } catch (Throwable t) {
                if (gen == connectGen && sessionDesired.get()) {
                    handleUnexpectedDrop(t.getMessage() != null ? t.getMessage() : "Không kết nối được VM");
                }
            } finally {
                connectionGenerationBusy.set(false);
            }
        });
    }

    private void handleUnexpectedDrop(String reason) {
        teardownTransportOnly();
        if (!sessionDesired.get()) return;
        reconnectAttempt++;
        if (reconnectAttempt <= 5) {
            long delayMs = Math.min(3000L, reconnectAttempt * 1000L);
            updateState(State.RECONNECTING, "Mất kết nối (" + reason + ") — đang tự nối lại lần " + reconnectAttempt + "/5...", false);
            mainHandler.removeCallbacks(reconnectRunnable);
            mainHandler.postDelayed(reconnectRunnable, delayMs);
        } else {
            updateState(State.ERROR, "Không thể kết nối lại VM: " + reason, true);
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
                handleUnexpectedDrop(msg.isEmpty() ? "Server trên Pixel đã dừng" : msg);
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
                if (!model.isEmpty() && targetName.startsWith("Android (")) {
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
        final AudioStreamClient ac = audioClient;
        audioClient = null;
        final AdbTcpClient.AdbStream shell = serverShellStream;
        serverShellStream = null;
        final AdbTcpClient adb = adbClient;
        adbClient = null;
        final H264SurfaceDecoder dec = decoder;
        decoder = null;
        if (dec != null) dec.release();

        Thread bye = new Thread(() -> {
            if (cc != null) cc.sendStopAndClose();
            if (ac != null) ac.stop();
            if (shell != null) shell.close();
            if (adb != null) adb.close();
        }, "vm-svc-teardown");
        bye.setDaemon(true);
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
                txt = watchOnlyMulticast
                        ? ("Đang xem Multicast (" + mcastGroup + ":" + mcastVideoPort + ") — Chạm quay lại ngay")
                        : ("Đang chạy nền (" + targetIp + ") — Chạm để quay lại ngay");
            } else {
                txt = statusMessage;
            }
            nm.notify(NOTIF_ID, buildNotification(txt));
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
        }
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        PendingIntent contentPi = PendingIntent.getActivity(this, 10, openIntent, piFlags);

        Intent stopIntent = new Intent(this, VmSessionService.class);
        stopIntent.setAction(ACTION_DISCONNECT);
        PendingIntent stopPi = PendingIntent.getService(this, 11, stopIntent, piFlags);

        Notification.Builder b = (Build.VERSION.SDK_INT >= 26)
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        b.setContentTitle(targetName + " VM")
                .setContentText(content)
                .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
                .setOngoing(true)
                .setContentIntent(contentPi)
                .addAction(new Notification.Action.Builder(null, "Ngắt VM", stopPi).build());
        return b.build();
    }

    private void ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null && nm.getNotificationChannel(CHANNEL_ID) == null) {
                NotificationChannel ch = new NotificationChannel(
                        CHANNEL_ID, "Máy ảo Pixel Mirror", NotificationManager.IMPORTANCE_LOW);
                ch.setDescription("Giữ kết nối máy ảo & Universal Clipboard khi chuyển ứng dụng");
                nm.createNotificationChannel(ch);
            }
        }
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
        if (Build.VERSION.SDK_INT >= 29) {
            Api29MediaStore.saveToDownloads(ctx, displayName, mime, in);
            return "Downloads/PixelMirror/" + displayName;
        }
        File dir = new File(ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), "PixelMirror");
        if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        File dst = new File(dir, displayName);
        try (FileOutputStream out = new FileOutputStream(dst)) {
            byte[] buf = new byte[32 * 1024];
            int n;
            while ((n = in.read(buf)) != -1) {
                out.write(buf, 0, n);
            }
        }
        return dst.getAbsolutePath();
    }

    public static String saveScreenshotBytes(Context ctx, String displayName, byte[] png) throws IOException {
        if (Build.VERSION.SDK_INT >= 29) {
            Api29MediaStore.saveToPictures(ctx, displayName, png);
            return "Pictures/PixelMirror/" + displayName;
        }
        File dir = new File(ctx.getExternalFilesDir(Environment.DIRECTORY_PICTURES), "PixelMirror");
        if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        File dst = new File(dir, displayName);
        try (FileOutputStream out = new FileOutputStream(dst)) {
            out.write(png);
        }
        return dst.getAbsolutePath();
    }

    public static String safeShellArg(String s) {
        return s.replace("'", "'\"'\"'");
    }

    public interface Callback<T> {
        void onResult(T value);
        void onError(String message);
    }
}
