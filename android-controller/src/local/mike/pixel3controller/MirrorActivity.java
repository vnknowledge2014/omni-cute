package local.mike.pixel3controller;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.util.DisplayMetrics;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.OrientationEventListener;
import android.view.Surface;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.UdpVideoReceiver;

/**
 * Zero-chrome fullscreen Android VM Activity for Pixel Fold (folded & unfolded).
 * Delegates socket, decoder, Continuity & Universal Clipboard lifecycle to VmSessionService
 * so switching apps via Android Recents NEVER disconnects the remote VM session.
 */
public final class MirrorActivity extends Activity {
    public static final String EXTRA_NAME = "device_name";
    public static final String EXTRA_IP = "device_ip";
    public static final String EXTRA_PORT = "device_port";
    public static final String EXTRA_RELAY_HOST = "relay_host";
    public static final String EXTRA_RELAY_PORT = "relay_port";
    public static final String EXTRA_RELAY_NAME = "relay_name";
    public static final String EXTRA_AGENT_ID = "agent_id";
    public static final String EXTRA_TRANSPORT_MODE = "transport_mode";
    public static final String EXTRA_RELAY_TOKEN = "relay_token";
    public static final String EXTRA_MULTICAST_WATCH = "multicast_watch";
    public static final String EXTRA_MCAST_GROUP = "mcast_group";
    public static final String EXTRA_MCAST_VPORT = "mcast_vport";
    public static final String EXTRA_MCAST_APORT = "mcast_aport";
    public static final String EXTRA_LAUNCH_PKG = "launch_pkg";
    public static final String EXTRA_NOTIF_KEY = "notif_key";
    public static final String EXTRA_PEER_IP = "peer_ip";
    public static final String EXTRA_PEER_PORT = "peer_port";
    public static final String EXTRA_NOTIF_TAG = "notif_tag";
    public static final String EXTRA_LOCAL_NOTIF_ID = "local_notif_id";

    private static final int REQ_PICK_APK = 2001;
    private static final int REQ_PICK_FILE = 2002;
    private static final int REQ_PICK_CONTINUITY_FILE = 2003;
    private static final int REQ_PERM_RECORD_AUDIO = 2004;
    private static final int REQ_PERM_LOCATION = 2005;

    private static final int COLOR_ACTIVE_BTN = 0xFF3B82F6;
    private static final int COLOR_IDLE_BTN = 0xFF23293A;
    private static final int COLOR_WARN_BTN = 0xFF92400E;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService bgPool = Executors.newCachedThreadPool();

    private String deviceName;
    private String deviceIp;
    private int devicePort;
    private String relayHost = "";
    private int relayPort = 0;
    private String relayName = "";
    private String agentId = "";
    private String transportMode = "";
    private String relayToken = "";
    private boolean watchOnlyMulticast = false;
    private String mcastGroup = ControlClient.DEFAULT_MCAST_GROUP;
    private int mcastVideoPort = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
    private int mcastAudioPort = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
    private DeviceStore store;
    private DeviceStore.Prefs prefs;
    private boolean pixelScreenOn;
    private boolean autoFitEnabled;
    private boolean autoClipboardEnabled;
    private boolean adaptiveBitrateEnabled = true;
    private boolean multicastEnabled = false;
    private int mediaAudioMode;
    private int callAudioMode;
    private int audioSyncDelayMs;
    private boolean micUplinkEnabled;
    private boolean preferBtHfp;
    private boolean keepSystemAudioOnSource;
    private boolean gpsForwardEnabled;
    private boolean autoCopyOtp = true;
    private boolean followHandOrient = false;
    private int orientationMode;
    private boolean forceIgnoreAppOrient;
    private int remoteLocalRot;
    private int lockFoldRotation;
    private int videoCodecMode = ControlClient.VIDEO_CODEC_AUTO;
    private boolean rsFecEnabled = true;
    private boolean vrrIdleEnabled = true;
    private int thermalCapTenthsC = 400;
    private boolean virtualDisplayActive = false;
    private String virtualDisplayPkg = "";
    private ControlClient.AudioStatus lastAudioStatus;
    private UdpVideoReceiver.Telemetry lastTelemetry;
    private ControlClient.TransportStats lastTransportStats;
    private ControlClient.DeviceHealth lastDeviceHealth;
    private ContinuityPeer.SecureUiSnapshot lastSecureUi;
    private SecureUiOverlayView secureUiOverlay;
    private Button unlockPillBtn;
    private boolean manualSecureUiPinned = false;
    private boolean lastHealthSecure = false;
    private int lastRttMs = 0;

    private String pendingLaunchPkg = "";
    private String pendingLaunchNotifKey = "";
    private String pendingNotifPeerIp = "";
    private int pendingNotifPeerPort = ContinuityPeer.DEFAULT_PORT;
    private OrientationEventListener orientationListener;
    private int candidateHandOrient = -1;
    private long candidateHandSinceMs = 0L;
    private boolean imeLiveCommit = true;
    private boolean isClearingIme = false;

    private FrameLayout rootLayout;
    private MirrorSurfaceView surfaceView;
    private Surface currentSurface;
    private VmSessionService boundService;
    private boolean isBound = false;

    // UI overlays
    private FrameLayout overlayLayout;
    private TextView overlayStatusText;
    private Button overlayReconnectBtn;
    private Button overlayCloseBtn;
    private ImageView vmOrb;
    private FrameLayout sheetOverlay;
    private TextView sheetStatsHeader;
    private TextView sheetHealthText;
    private TextView aeronStatsLabel;
    private final Button[] codecBtns = new Button[3];
    private Button rsFecToggleBtn;
    private Button vrrToggleBtn;
    private final Button[] thermalBtns = new Button[4];
    private Button vdToggleBtn;
    private Button vdAppLaunchBtn;
    private Button abrToggleBtn;
    private Button mcastToggleBtn;
    private Button sheetScreenBtn;
    private Button sheetFitBtn;
    private Button sheetAutoClipBtn;
    private final Button[] mediaModeBtns = new Button[3];
    private final Button[] callModeBtns = new Button[3];
    private TextView audioSyncLabel;
    private SeekBar audioSyncSeekBar;
    private Button micUplinkBtn;
    private Button btHfpBtn;
    private Button muteSysAudioBtn;
    private Button gpsForwardBtn;
    private Button followHandBtn;
    private Button autoOtpBtn;
    private TextView audioStatusLabel;
    private final Button[] orientModeBtns = new Button[6];
    private Button localRotLeftBtn;
    private Button localRotResetBtn;
    private Button localRotRightBtn;
    private final Button[] foldLockBtns = new Button[4];
    private Button forceIgnoreAppBtn;
    private LinearLayout imeBar;
    private EditText imeInput;
    private TextView imeLiveChip;

    private int lastSentVmW = 0;
    private int lastSentVmH = 0;
    private int lastSentVmDpi = 0;
    private int lastFPS = 0;
    private long lastFEC = 0L;
    private String lastHealthSummary = "Pin: --% • --°C • RAM trống: -- MB";
    private boolean orbOnRightEdge = true;
    private float orbYFraction = 0.20f;
    private ContinuityPeer.PeerInfo pendingContinuityPeer;

    private final class MaxSizeLinearLayout extends LinearLayout {
        private final int maxCardWidthPx;

        MaxSizeLinearLayout(Context ctx, int maxCardWidthPx) {
            super(ctx);
            this.maxCardWidthPx = maxCardWidthPx;
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int rootW = (rootLayout != null && rootLayout.getWidth() > 0)
                    ? rootLayout.getWidth()
                    : getResources().getDisplayMetrics().widthPixels;
            int rootH = (rootLayout != null && rootLayout.getHeight() > 0)
                    ? rootLayout.getHeight()
                    : getResources().getDisplayMetrics().heightPixels;
            int availW = MeasureSpec.getMode(widthMeasureSpec) == MeasureSpec.UNSPECIFIED
                    ? rootW
                    : MeasureSpec.getSize(widthMeasureSpec);
            int availH = MeasureSpec.getMode(heightMeasureSpec) == MeasureSpec.UNSPECIFIED
                    ? rootH
                    : MeasureSpec.getSize(heightMeasureSpec);
            int targetW = Math.min(Math.round(availW * 0.90f), maxCardWidthPx);
            int maxH = Math.max(dp(200), Math.round(availH * 0.88f));

            super.onMeasure(
                    MeasureSpec.makeMeasureSpec(targetW, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(maxH, MeasureSpec.AT_MOST)
            );
            if (getChildCount() >= 2 && getMeasuredHeight() >= maxH) {
                View hdr = getChildAt(0);
                View bodyScroll = getChildAt(1);
                int padV = getPaddingTop() + getPaddingBottom();
                int hdrH = hdr.getMeasuredHeight();
                int scrollH = Math.max(1, maxH - padV - hdrH);
                int childWSpec = MeasureSpec.makeMeasureSpec(
                        Math.max(1, targetW - getPaddingLeft() - getPaddingRight()),
                        MeasureSpec.EXACTLY
                );
                bodyScroll.measure(childWSpec, MeasureSpec.makeMeasureSpec(scrollH, MeasureSpec.EXACTLY));
                setMeasuredDimension(targetW, maxH);
            }
        }
    }

    private final Runnable dimOrbRunnable = () -> {
        if (vmOrb != null && (sheetOverlay == null || sheetOverlay.getVisibility() != View.VISIBLE)) {
            vmOrb.animate().alpha(0.22f).setDuration(300L).start();
        }
    };

    private final Runnable resizeDebounceRunnable = this::applyFoldResizeIfNeeded;

    private final Runnable healthPollRunnable = new Runnable() {
        @Override
        public void run() {
            if (isBound && boundService != null && sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                if (lastDeviceHealth == null) {
                    fetchVmHealthAsync();
                } else {
                    refreshSheetHeaders();
                }
                mainHandler.postDelayed(this, 6000L);
            }
        }
    };

    private final VmSessionService.UiCallback serviceCallback = new VmSessionService.UiCallback() {
        @Override
        public void onStateChanged(VmSessionService.State state, String statusMessage, boolean showErrorControls) {
            if (state == VmSessionService.State.STREAMING) {
                if (boundService != null && surfaceView != null) {
                    surfaceView.setControlClient(boundService.getControlClient());
                }
                if (overlayLayout != null && overlayLayout.getVisibility() == View.VISIBLE) {
                    overlayStatusText.setText(statusMessage);
                    overlayReconnectBtn.setVisibility(View.GONE);
                    overlayCloseBtn.setVisibility(View.GONE);
                }
            } else {
                lastDeviceHealth = null;
                refreshUnlockPill();
                if (overlayLayout != null) {
                    overlayLayout.setVisibility(View.VISIBLE);
                    overlayStatusText.setText(statusMessage);
                    int btnVis = showErrorControls ? View.VISIBLE : View.GONE;
                    overlayReconnectBtn.setVisibility(btnVis);
                    overlayCloseBtn.setVisibility(View.VISIBLE);
                }
            }
            refreshSheetHeaders();
        }

        @Override
        public void onVideoSizeChanged(int width, int height) {
            if (width > 0 && height > 0 && surfaceView != null) {
                surfaceView.setVideoAspect((float) width / (float) height);
            }
        }

        @Override
        public void onFirstFrameRendered() {
            if (overlayLayout != null) {
                overlayLayout.setVisibility(View.GONE);
            }
            if (boundService != null && surfaceView != null) {
                surfaceView.setControlClient(boundService.getControlClient());
            }
        }

        @Override
        public void onTelemetryUpdated(int fps, long fecRecovered) {
            lastFPS = fps;
            lastFEC = fecRecovered;
            if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                refreshSheetHeaders();
                refreshAeronControls();
            }
        }

        @Override
        public void onAeronTelemetryUpdated(UdpVideoReceiver.Telemetry telemetry, int rttMs) {
            lastTelemetry = telemetry;
            lastRttMs = rttMs;
            if (telemetry != null) {
                lastFPS = telemetry.fps;
                lastFEC = telemetry.fecRecovered;
            }
            if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                refreshSheetHeaders();
                refreshAeronControls();
            }
        }

        @Override
        public void onTransportStatsUpdated(ControlClient.TransportStats stats) {
            lastTransportStats = stats;
            if (stats != null && !watchOnlyMulticast) {
                multicastEnabled = stats.multicastActive;
                virtualDisplayActive = stats.virtualDisplayActive;
            }
            if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                refreshSheetHeaders();
                refreshAeronControls();
            }
        }

        @Override
        public void onAudioStatusUpdated(ControlClient.AudioStatus status) {
            lastAudioStatus = status;
            refreshAudioAndOrientControls();
        }

        @Override
        public void onDeviceHealthUpdated(ControlClient.DeviceHealth health) {
            lastDeviceHealth = health;
            if (health != null) {
                lastHealthSummary = formatDeviceHealth(health);
                boolean secNow = health.secureScreen;
                if (secNow && !lastHealthSecure && secureUiOverlay != null) {
                    secureUiOverlay.setVisibility(View.VISIBLE);
                    secureUiOverlay.updateSnapshot(lastSecureUi);
                    if (boundService != null) {
                        boundService.sendSecureUiAction("refresh", -1, -1.0, -1.0, false, 0, "");
                    }
                } else if (!secNow && lastHealthSecure && !manualSecureUiPinned && secureUiOverlay != null) {
                    if (lastSecureUi == null || !lastSecureUi.secure) {
                        secureUiOverlay.setVisibility(View.GONE);
                    }
                }
                lastHealthSecure = secNow;
            }
            refreshUnlockPill();
            if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                refreshSheetHeaders();
            }
        }

        @Override
        public void onSecureUiUpdated(ContinuityPeer.SecureUiSnapshot snapshot) {
            lastSecureUi = snapshot;
            if (secureUiOverlay == null) return;
            secureUiOverlay.updateSnapshot(snapshot);
            if (snapshot != null && snapshot.secure) {
                secureUiOverlay.setVisibility(View.VISIBLE);
            } else if (!manualSecureUiPinned) {
                secureUiOverlay.setVisibility(View.GONE);
            }
            refreshUnlockPill();
        }

        @Override
        public void onStatusNotice(String msg) {
            if (overlayLayout != null && overlayLayout.getVisibility() == View.VISIBLE) {
                overlayStatusText.setText(msg);
            }
        }
    };

    private final ServiceConnection serviceConn = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder binder) {
            boundService = ((VmSessionService.LocalBinder) binder).getService();
            isBound = true;
            boundService.setUiCallback(serviceCallback);
            if (surfaceView != null) {
                surfaceView.setControlClient(boundService.getControlClient());
            }
            if (currentSurface != null) {
                boundService.attachSurface(currentSurface);
            }
            if (autoClipboardEnabled) {
                boundService.syncHostClipboardNow();
            }
            if (boundService.getLastAudioStatus() != null) {
                lastAudioStatus = boundService.getLastAudioStatus();
                refreshAudioAndOrientControls();
            }
            if (boundService.getLastDeviceHealth() != null) {
                lastDeviceHealth = boundService.getLastDeviceHealth();
                lastHealthSummary = formatDeviceHealth(lastDeviceHealth);
                refreshUnlockPill();
            }
            if (boundService.getLastSecureUi() != null) {
                serviceCallback.onSecureUiUpdated(boundService.getLastSecureUi());
            }
            lastTelemetry = boundService.getLastTelemetry();
            lastTransportStats = boundService.getLastTransportStats();
            virtualDisplayActive = (lastTransportStats != null && lastTransportStats.virtualDisplayActive)
                    || boundService.isVirtualDisplayActive();
            lastRttMs = boundService.getLastRttMs();
            refreshAeronControls();
            dispatchPendingNotificationLaunch();
            if (boundService.getCurrentState() == VmSessionService.State.ERROR) {
                boundService.reconnectNow();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            isBound = false;
            boundService = null;
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(lp);
        }

        store = new DeviceStore(this);
        DeviceStore.Prefs globalPrefs = store.loadPrefs();
        mcastGroup = globalPrefs.multicastGroup;
        mcastVideoPort = globalPrefs.multicastVideoPort;
        mcastAudioPort = globalPrefs.multicastAudioPort;
        readIntentExtras(getIntent());
        if (!watchOnlyMulticast
                && (deviceIp == null || deviceIp.isEmpty())
                && (agentId == null || agentId.isEmpty())) {
            finish();
            return;
        }
        String devKeyId = (deviceIp != null && !deviceIp.isEmpty()) ? deviceIp : ("agent:" + agentId);
        prefs = watchOnlyMulticast
                ? globalPrefs
                : store.loadPrefsForDevice(DeviceStore.deviceKey(devKeyId, devicePort));
        if (!watchOnlyMulticast) {
            mcastGroup = prefs.multicastGroup;
            mcastVideoPort = prefs.multicastVideoPort;
            mcastAudioPort = prefs.multicastAudioPort;
        }
        pixelScreenOn = !prefs.turnScreenOff;
        autoFitEnabled = prefs.autoFitVmDisplay;
        autoClipboardEnabled = prefs.autoSyncClipboard;
        adaptiveBitrateEnabled = prefs.adaptiveBitrate;
        multicastEnabled = prefs.multicastEnabled;
        mediaAudioMode = prefs.mediaAudioMode;
        callAudioMode = prefs.callAudioMode;
        audioSyncDelayMs = prefs.audioSyncDelayMs;
        micUplinkEnabled = prefs.micUplinkEnabled;
        preferBtHfp = prefs.preferBtHfp;
        keepSystemAudioOnSource = prefs.keepSystemAudioOnSource;
        gpsForwardEnabled = prefs.gpsForwardEnabled;
        autoCopyOtp = prefs.autoCopyOtp;
        followHandOrient = prefs.followHandOrient;
        orientationMode = prefs.orientationMode;
        forceIgnoreAppOrient = prefs.forceIgnoreAppOrient;
        remoteLocalRot = prefs.remoteLocalRot;
        lockFoldRotation = prefs.lockFoldRotation;
        videoCodecMode = prefs.videoCodecMode;
        rsFecEnabled = prefs.rsFecEnabled;
        vrrIdleEnabled = prefs.vrrIdleEnabled;
        thermalCapTenthsC = prefs.thermalCapTenthsC;
        virtualDisplayPkg = prefs.virtualDisplayPkg != null ? prefs.virtualDisplayPkg : "";

        initOrientationListener();
        applyFoldOrientationLock();
        buildUI();
        applyImmersiveFlags();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        readIntentExtras(intent);
        refreshSheetHeaders();
        startAndBindVmService();
        dispatchPendingNotificationLaunch();
    }

    private void readIntentExtras(Intent it) {
        if (it == null) return;
        watchOnlyMulticast = it.getBooleanExtra(EXTRA_MULTICAST_WATCH, false);
        String g = it.getStringExtra(EXTRA_MCAST_GROUP);
        if (g != null && ControlClient.parseIpv4BE(g) != 0) {
            mcastGroup = g.trim();
        }
        int vp = it.getIntExtra(EXTRA_MCAST_VPORT, 0);
        if (vp > 0 && vp <= 65535) mcastVideoPort = vp;
        int ap = it.getIntExtra(EXTRA_MCAST_APORT, 0);
        if (ap > 0 && ap <= 65535) mcastAudioPort = ap;

        String n = it.getStringExtra(EXTRA_NAME);
        String ip = it.getStringExtra(EXTRA_IP);
        int p = it.getIntExtra(EXTRA_PORT, 5555);
        if (n != null && !n.isEmpty()) deviceName = n;
        if (deviceName == null || deviceName.isEmpty()) {
            deviceName = watchOnlyMulticast ? "Multicast 1→N" : "Thiết bị";
        }
        if (ip != null && !ip.isEmpty()) {
            deviceIp = ip;
            devicePort = p;
        }
        String rh = it.getStringExtra(EXTRA_RELAY_HOST);
        int rp = it.getIntExtra(EXTRA_RELAY_PORT, 0);
        String rn = it.getStringExtra(EXTRA_RELAY_NAME);
        String aid = it.getStringExtra(EXTRA_AGENT_ID);
        String tmode = it.getStringExtra(EXTRA_TRANSPORT_MODE);
        String rtok = it.getStringExtra(EXTRA_RELAY_TOKEN);
        relayHost = (rh != null) ? rh : "";
        relayPort = Math.max(0, rp);
        relayName = (rn != null) ? rn : "";
        agentId = (aid != null) ? aid : "";
        transportMode = (tmode != null) ? tmode : "";
        relayToken = (rtok != null) ? rtok : "";

        String launchPkg = it.getStringExtra(EXTRA_LAUNCH_PKG);
        String notifKey = it.getStringExtra(EXTRA_NOTIF_KEY);
        String peerIp = it.getStringExtra(EXTRA_PEER_IP);
        int peerPort = it.getIntExtra(EXTRA_PEER_PORT, ContinuityPeer.DEFAULT_PORT);
        String notifTag = it.getStringExtra(EXTRA_NOTIF_TAG);
        int localNotifId = it.getIntExtra(EXTRA_LOCAL_NOTIF_ID, 0);
        if (notifTag != null || localNotifId != 0) {
            NotifActionReceiver.cancelLocalNotification(this, notifTag, localNotifId);
        }
        if ((launchPkg != null && !launchPkg.isEmpty()) || (notifKey != null && !notifKey.isEmpty())) {
            pendingLaunchPkg = launchPkg != null ? launchPkg : "";
            pendingLaunchNotifKey = notifKey != null ? notifKey : "";
            pendingNotifPeerIp = peerIp != null ? peerIp : "";
            pendingNotifPeerPort = peerPort > 0 ? peerPort : ContinuityPeer.DEFAULT_PORT;
            it.removeExtra(EXTRA_LAUNCH_PKG);
            it.removeExtra(EXTRA_NOTIF_KEY);
        }
    }

    private void dispatchPendingNotificationLaunch() {
        if (boundService == null) return;
        if (pendingLaunchPkg.isEmpty() && pendingLaunchNotifKey.isEmpty()) return;
        String pkg = pendingLaunchPkg;
        String key = pendingLaunchNotifKey;
        String peerIp = pendingNotifPeerIp;
        int peerPort = pendingNotifPeerPort;
        pendingLaunchPkg = "";
        pendingLaunchNotifKey = "";
        pendingNotifPeerIp = "";
        boundService.notifyAgentNotifOpened(peerIp, peerPort, key, pkg);
        boundService.launchRemotePackage(pkg, key);
    }

    @Override
    protected void onStart() {
        super.onStart();
        startAndBindVmService();
        updateOrientationListenerState();
    }

    private void startAndBindVmService() {
        if (!watchOnlyMulticast
                && (deviceIp == null || deviceIp.isEmpty())
                && (agentId == null || agentId.isEmpty())) return;
        Intent svc = new Intent(this, VmSessionService.class);
        if (watchOnlyMulticast) {
            svc.setAction(VmSessionService.ACTION_START_MULTICAST_WATCH);
            svc.putExtra(VmSessionService.EXTRA_NAME, deviceName);
            svc.putExtra(VmSessionService.EXTRA_MCAST_GROUP, mcastGroup);
            svc.putExtra(VmSessionService.EXTRA_MCAST_VPORT, mcastVideoPort);
            svc.putExtra(VmSessionService.EXTRA_MCAST_APORT, mcastAudioPort);
        } else {
            int[] m = getRealScreenMetrics();
            if (autoFitEnabled) {
                lastSentVmW = m[0];
                lastSentVmH = m[1];
                lastSentVmDpi = m[2];
            }
            svc.setAction(VmSessionService.ACTION_START_SESSION);
            svc.putExtra(VmSessionService.EXTRA_NAME, deviceName);
            svc.putExtra(VmSessionService.EXTRA_IP, deviceIp);
            svc.putExtra(VmSessionService.EXTRA_PORT, devicePort);
            svc.putExtra(VmSessionService.EXTRA_RELAY_HOST, relayHost);
            svc.putExtra(VmSessionService.EXTRA_RELAY_PORT, relayPort);
            svc.putExtra(VmSessionService.EXTRA_RELAY_NAME, relayName);
            svc.putExtra(VmSessionService.EXTRA_AGENT_ID, agentId);
            svc.putExtra(VmSessionService.EXTRA_TRANSPORT_MODE, transportMode);
            svc.putExtra(VmSessionService.EXTRA_RELAY_TOKEN, relayToken);
            svc.putExtra(VmSessionService.EXTRA_VM_W, m[0]);
            svc.putExtra(VmSessionService.EXTRA_VM_H, m[1]);
            svc.putExtra(VmSessionService.EXTRA_VM_DPI, m[2]);
            svc.putExtra(VmSessionService.EXTRA_AUTO_FIT, autoFitEnabled);
            svc.putExtra(VmSessionService.EXTRA_SCREEN_OFF, !pixelScreenOn);
        }

        if (Build.VERSION.SDK_INT >= 26) {
            startForegroundService(svc);
        } else {
            startService(svc);
        }
        if (!isBound) {
            bindService(new Intent(this, VmSessionService.class), serviceConn, Context.BIND_AUTO_CREATE);
        } else if (boundService != null) {
            boolean matches = watchOnlyMulticast
                    ? boundService.isWatchOnlyMulticast()
                    : boundService.matchesTarget(deviceIp, devicePort);
            if (!matches) {
                boundService.setUiCallback(serviceCallback);
            }
            if (currentSurface != null) {
                boundService.attachSurface(currentSurface);
            }
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        if (orientationListener != null) {
            orientationListener.disable();
        }
        // Critical: ONLY detach UI Surface on Recents/backgrounding; keep VmSessionService alive!
        if (isBound && boundService != null) {
            boundService.detachUi(serviceCallback);
        }
        if (isBound) {
            try {
                unbindService(serviceConn);
            } catch (Throwable ignored) {}
            isBound = false;
            boundService = null;
        }
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event != null && !watchOnlyMulticast) {
            int code = event.getKeyCode();
            if (code == KeyEvent.KEYCODE_VOLUME_UP || code == KeyEvent.KEYCODE_VOLUME_DOWN) {
                ControlClient cc = currentControl();
                if (cc != null && (overlayLayout == null || overlayLayout.getVisibility() != View.VISIBLE)) {
                    if (event.getAction() == KeyEvent.ACTION_DOWN) {
                        cc.sendKeyTap(code);
                        if (surfaceView != null) {
                            surfaceView.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK);
                        }
                    }
                    return true;
                }
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            applyImmersiveFlags();
            if (isBound && boundService != null && boundService.isAutoClipboardEnabled()) {
                boundService.syncHostClipboardNow();
            }
        }
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        scheduleFoldResizeCheck();
    }

    @SuppressWarnings("deprecation")
    private void applyImmersiveFlags() {
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            WindowInsetsController wic = getWindow().getInsetsController();
            if (wic != null) {
                wic.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                wic.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            View decor = getWindow().getDecorView();
            decor.setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
            );
        }
    }

    @SuppressWarnings("deprecation")
    private int[] getRealScreenMetrics() {
        int w;
        int h;
        int dpi = getResources().getConfiguration().densityDpi;
        if (Build.VERSION.SDK_INT >= 30) {
            Rect bounds = getWindowManager().getCurrentWindowMetrics().getBounds();
            w = bounds.width();
            h = bounds.height();
        } else {
            DisplayMetrics dm = new DisplayMetrics();
            getWindowManager().getDefaultDisplay().getRealMetrics(dm);
            w = dm.widthPixels;
            h = dm.heightPixels;
            if (dpi <= 0) dpi = dm.densityDpi;
        }
        if (rootLayout != null && rootLayout.getWidth() > 200 && rootLayout.getHeight() > 200) {
            w = rootLayout.getWidth();
            h = rootLayout.getHeight();
        }
        w = Math.max(480, w & ~1);
        h = Math.max(480, h & ~1);
        dpi = Math.max(240, Math.min(640, dpi > 0 ? dpi : 420));
        return new int[]{w, h, dpi};
    }

    private void scheduleFoldResizeCheck() {
        mainHandler.removeCallbacks(resizeDebounceRunnable);
        mainHandler.postDelayed(resizeDebounceRunnable, 350L);
    }

    private void applyFoldResizeIfNeeded() {
        if (watchOnlyMulticast || !autoFitEnabled || boundService == null) return;
        int[] m = getRealScreenMetrics();
        if (Math.abs(m[0] - lastSentVmW) > 20
                || Math.abs(m[1] - lastSentVmH) > 20
                || Math.abs(m[2] - lastSentVmDpi) > 10) {
            lastSentVmW = m[0];
            lastSentVmH = m[1];
            lastSentVmDpi = m[2];
            boundService.updateVmDisplayGeometry(m[0], m[1], m[2], true);
            refreshSheetHeaders();
        }
    }

    private void buildUI() {
        rootLayout = new FrameLayout(this);
        rootLayout.setBackgroundColor(Color.BLACK);
        rootLayout.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, orr, ob) -> {
            int newW = r - l;
            int newH = b - t;
            int oldW = orr - ol;
            int oldH = ob - ot;
            if (newW != oldW || newH != oldH) {
                repositionOrbForBounds(newW, newH);
                if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
                    sheetOverlay.requestLayout();
                }
                scheduleFoldResizeCheck();
            }
        });

        surfaceView = new MirrorSurfaceView(this, new MirrorSurfaceView.SurfaceListener() {
            @Override
            public void onSurfaceAvailable(Surface surface) {
                currentSurface = surface;
                if (boundService != null) {
                    boundService.attachSurface(surface);
                }
            }

            @Override
            public void onSurfaceLost() {
                currentSurface = null;
                if (boundService != null) {
                    boundService.attachSurface(null);
                }
            }
        });
        surfaceView.setFullBleedWhenClose(autoFitEnabled);
        surfaceView.setRotQuarter(effectiveRotQuarter());
        FrameLayout.LayoutParams lpSurface = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER);
        rootLayout.addView(surfaceView, lpSurface);

        vmOrb = makeOrbView();
        FrameLayout.LayoutParams lpOrb = new FrameLayout.LayoutParams(dp(36), dp(36), Gravity.TOP | Gravity.START);
        rootLayout.addView(vmOrb, lpOrb);

        imeBar = new LinearLayout(this);
        imeBar.setOrientation(LinearLayout.HORIZONTAL);
        imeBar.setGravity(Gravity.CENTER_VERTICAL);
        GradientDrawable imeBg = new GradientDrawable();
        imeBg.setColor(0xEE1A1E29);
        imeBg.setCornerRadius(dp(14));
        imeBg.setStroke(dp(1), 0x44FFFFFF);
        imeBar.setBackground(imeBg);
        imeBar.setPadding(dp(10), dp(6), dp(8), dp(6));
        imeBar.setVisibility(View.GONE);

        imeInput = new EditText(this);
        imeInput.setHint("Gõ tiếng Việt (Telex/VNI) gửi sang " + deviceName + "...");
        imeInput.setHintTextColor(0xFF94A3B8);
        imeInput.setTextColor(Color.WHITE);
        imeInput.setTextSize(14);
        imeInput.setBackground(null);
        imeInput.setSingleLine(true);
        imeInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        imeInput.setImeOptions(EditorInfo.IME_ACTION_SEND);
        imeInput.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == EditorInfo.IME_ACTION_SEND) {
                sendImeText();
                return true;
            }
            return false;
        });
        imeInput.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {}

            @Override
            public void afterTextChanged(Editable s) {
                if (!imeLiveCommit || isClearingIme || s == null || s.length() == 0) return;
                if (BaseInputConnection.getComposingSpanStart(s) != -1) return;
                char last = s.charAt(s.length() - 1);
                if (Character.isWhitespace(last) || isSentencePunct(last)) {
                    final String committed = s.toString();
                    mainHandler.post(() -> {
                        ControlClient cc = currentControl();
                        if (cc != null && !committed.isEmpty()) {
                            cc.sendCommitText(committed);
                            imeBar.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
                            isClearingIme = true;
                            imeInput.setText("");
                            isClearingIme = false;
                        }
                    });
                }
            }
        });
        imeBar.addView(imeInput, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));
        imeLiveChip = makeActionChip("Live", R.drawable.ic_ui_zap, 0xFF0F766E, v -> toggleImeLiveCommit());
        imeBar.addView(imeLiveChip);
        imeBar.addView(makeActionChip("Gửi", 0, 0xFF3B82F6, v -> sendImeText()));
        imeBar.addView(makeActionChip("", R.drawable.ic_ui_corner_down_left, 0xFF2B3245, v -> sendKey(KeyEvent.KEYCODE_ENTER)));
        imeBar.addView(makeActionChip("", R.drawable.ic_ui_x, 0xFF2B3245, v -> toggleImeBar()));

        FrameLayout.LayoutParams lpIme = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM);
        lpIme.leftMargin = dp(12);
        lpIme.rightMargin = dp(12);
        lpIme.bottomMargin = dp(16);
        rootLayout.addView(imeBar, lpIme);

        unlockPillBtn = new Button(this);
        unlockPillBtn.setText("Mở khóa thiết bị");
        unlockPillBtn.setAllCaps(false);
        unlockPillBtn.setTextColor(Color.WHITE);
        unlockPillBtn.setTextSize(12.5f);
        unlockPillBtn.setPadding(dp(14), dp(7), dp(14), dp(7));
        unlockPillBtn.setMinHeight(0);
        unlockPillBtn.setMinimumHeight(0);
        GradientDrawable unlockBg = new GradientDrawable();
        unlockBg.setColor(0xE00F766E);
        unlockBg.setCornerRadius(dp(18));
        unlockBg.setStroke(dp(1), 0x882DD4BF);
        unlockPillBtn.setBackground(unlockBg);
        unlockPillBtn.setElevation(dp(5));
        UiIcons.applyStartIcon(unlockPillBtn, R.drawable.ic_ui_lock, 15, Color.WHITE);
        unlockPillBtn.setOnClickListener(v -> triggerRemoteWakeUnlock());
        unlockPillBtn.setVisibility(View.GONE);
        FrameLayout.LayoutParams lpUnlockPill = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        lpUnlockPill.topMargin = dp(20);
        rootLayout.addView(unlockPillBtn, lpUnlockPill);

        secureUiOverlay = new SecureUiOverlayView(this, new SecureUiOverlayView.ActionCallback() {
            @Override
            public void onNodeClick(ContinuityPeer.SecureUiNode node, ContinuityPeer.SecureUiSnapshot snapshot) {
                if (boundService == null || node == null || snapshot == null) return;
                double cx = ((node.left + node.right) * 0.5) / Math.max(1, snapshot.width);
                double cy = ((node.top + node.bottom) * 0.5) / Math.max(1, snapshot.height);
                boundService.sendSecureUiAction("click", node.id, cx, cy, false, 0, "");
            }

            @Override
            public void onSubmitSecretViaAgent(int targetNodeId, String secret, boolean submit) {
                if (boundService != null) {
                    boundService.sendSecureUiAction("set_text", targetNodeId, -1.0, -1.0, submit, 0, secret);
                }
            }

            @Override
            public void onSubmitSecretViaHardwareKeys(String secret) {
                if (boundService != null) {
                    boundService.sendTypeSecret(secret);
                }
            }

            @Override
            public void onGlobalAction(int globalAction) {
                if (boundService != null) {
                    boundService.sendSecureUiAction("global", -1, -1.0, -1.0, false, globalAction, "");
                }
            }

            @Override
            public void onRefreshRequested() {
                if (boundService != null) {
                    boundService.sendSecureUiAction("refresh", -1, -1.0, -1.0, false, 0, "");
                }
            }

            @Override
            public void onWakeUnlockRequested() {
                triggerRemoteWakeUnlock();
            }

            @Override
            public void onCloseRequested() {
                manualSecureUiPinned = false;
                if (secureUiOverlay != null) {
                    secureUiOverlay.setVisibility(View.GONE);
                }
                applyImmersiveFlags();
            }
        });
        secureUiOverlay.setVisibility(View.GONE);
        rootLayout.addView(secureUiOverlay, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        buildVmSheetOverlay();
        rootLayout.addView(sheetOverlay, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        overlayLayout = new FrameLayout(this);
        overlayLayout.setBackgroundColor(0xE60F1117);
        LinearLayout overlayBox = new LinearLayout(this);
        overlayBox.setOrientation(LinearLayout.VERTICAL);
        overlayBox.setGravity(Gravity.CENTER_HORIZONTAL);
        overlayBox.setPadding(dp(24), dp(24), dp(24), dp(24));

        overlayStatusText = new TextView(this);
        overlayStatusText.setText(watchOnlyMulticast
                ? ("Đang lắng nghe Multicast " + mcastGroup + ":" + mcastVideoPort + " / " + mcastAudioPort + "...")
                : ("Đang kết nối Omni-Cute tới " + deviceName + " (" + deviceIp + ":" + devicePort + ")..."));
        overlayStatusText.setTextColor(Color.WHITE);
        overlayStatusText.setTextSize(15);
        overlayStatusText.setGravity(Gravity.CENTER);
        overlayBox.addView(overlayStatusText);

        overlayReconnectBtn = makeSheetButton("Kết nối lại ngay", R.drawable.ic_ui_refresh_cw, 0xFF3B82F6, v -> {
            if (boundService != null) {
                boundService.reconnectNow();
            } else {
                startAndBindVmService();
            }
        });
        overlayReconnectBtn.setVisibility(View.GONE);
        LinearLayout.LayoutParams lpReconn = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(40));
        lpReconn.topMargin = dp(16);
        overlayBox.addView(overlayReconnectBtn, lpReconn);

        overlayCloseBtn = makeSheetButton("Quay lại Dashboard", 0xFF2B3245, v -> {
            if (boundService != null) boundService.disconnectAndStop();
            finish();
        });
        overlayCloseBtn.setVisibility(View.VISIBLE);
        LinearLayout.LayoutParams lpBack = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(40));
        lpBack.topMargin = dp(10);
        overlayBox.addView(overlayCloseBtn, lpBack);

        overlayLayout.addView(overlayBox, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        rootLayout.addView(overlayLayout, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        setContentView(rootLayout);
        resetOrbFadeTimer();
    }

    private ImageView makeOrbView() {
        ImageView orb = new ImageView(this);
        orb.setImageDrawable(UiIcons.getTinted(this, R.drawable.ic_ui_sliders, 18, 0xFFE0F2FE));
        orb.setScaleType(ImageView.ScaleType.CENTER_INSIDE);
        orb.setPadding(dp(9), dp(9), dp(9), dp(9));
        orb.setHapticFeedbackEnabled(true);
        GradientDrawable bg = new GradientDrawable();
        bg.setShape(GradientDrawable.OVAL);
        bg.setColor(0xB8161B26);
        bg.setStroke(dp(1), 0x6638BDF8);
        orb.setBackground(bg);
        orb.setElevation(dp(6));

        final float[] downRaw = new float[2];
        final float[] startXY = new float[2];
        final boolean[] dragging = new boolean[1];

        orb.setOnTouchListener((v, ev) -> {
            switch (ev.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    mainHandler.removeCallbacks(dimOrbRunnable);
                    v.animate().alpha(1.0f).setDuration(80L).start();
                    downRaw[0] = ev.getRawX();
                    downRaw[1] = ev.getRawY();
                    startXY[0] = v.getX();
                    startXY[1] = v.getY();
                    dragging[0] = false;
                    return true;
                case MotionEvent.ACTION_MOVE:
                    float dx = ev.getRawX() - downRaw[0];
                    float dy = ev.getRawY() - downRaw[1];
                    if (Math.hypot(dx, dy) > dp(8)) {
                        dragging[0] = true;
                    }
                    if (dragging[0] && rootLayout != null) {
                        float maxX = Math.max(0f, rootLayout.getWidth() - v.getWidth());
                        float maxY = Math.max(0f, rootLayout.getHeight() - v.getHeight());
                        v.setX(Math.max(0f, Math.min(maxX, startXY[0] + dx)));
                        v.setY(Math.max(dp(16), Math.min(maxY - dp(16), startXY[1] + dy)));
                    }
                    return true;
                case MotionEvent.ACTION_UP:
                    if (dragging[0] && rootLayout != null && rootLayout.getWidth() > 0 && rootLayout.getHeight() > 0) {
                        int rootW = rootLayout.getWidth();
                        int rootH = rootLayout.getHeight();
                        float centerX = v.getX() + v.getWidth() * 0.5f;
                        orbOnRightEdge = !(centerX < rootW * 0.5f);
                        float availH = Math.max(1f, rootH - v.getHeight() - dp(48));
                        orbYFraction = Math.max(0f, Math.min(1f, (v.getY() - dp(24)) / availH));
                        float targetX = orbOnRightEdge
                                ? Math.max(dp(4), rootW - v.getWidth() - dp(4))
                                : dp(4);
                        v.animate().x(targetX).setDuration(150L).start();
                        v.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK);
                        resetOrbFadeTimer();
                    } else {
                        v.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
                        openVmSheet();
                    }
                    return true;
                default:
                    return false;
            }
        });
        return orb;
    }

    private void repositionOrbForBounds(int rootW, int rootH) {
        if (vmOrb == null || rootW <= 0 || rootH <= 0) return;
        int orbW = vmOrb.getWidth() > 0 ? vmOrb.getWidth() : dp(36);
        int orbH = vmOrb.getHeight() > 0 ? vmOrb.getHeight() : dp(36);
        float targetX = orbOnRightEdge
                ? Math.max(dp(4), rootW - orbW - dp(4))
                : dp(4);
        float minY = dp(24);
        float maxY = Math.max(minY, rootH - orbH - dp(24));
        float targetY = Math.max(minY, Math.min(maxY, minY + orbYFraction * (maxY - minY)));
        vmOrb.setX(targetX);
        vmOrb.setY(targetY);
    }

    private void resetOrbFadeTimer() {
        mainHandler.removeCallbacks(dimOrbRunnable);
        if (vmOrb != null) {
            vmOrb.animate().alpha(1.0f).setDuration(120L).start();
            mainHandler.postDelayed(dimOrbRunnable, 2200L);
        }
    }

    private void buildVmSheetOverlay() {
        sheetOverlay = new FrameLayout(this);
        sheetOverlay.setBackgroundColor(0x99000000);
        sheetOverlay.setVisibility(View.GONE);
        sheetOverlay.setOnClickListener(v -> closeVmSheet());

        MaxSizeLinearLayout sheetCard = new MaxSizeLinearLayout(this, dp(440));
        sheetCard.setOrientation(LinearLayout.VERTICAL);
        sheetCard.setPadding(dp(16), dp(16), dp(16), dp(14));
        GradientDrawable cardBg = new GradientDrawable();
        cardBg.setColor(0xF2151924);
        cardBg.setCornerRadius(dp(18));
        cardBg.setStroke(dp(1), 0x33FFFFFF);
        sheetCard.setBackground(cardBg);
        sheetCard.setOnClickListener(v -> {});

        LinearLayout hdr = new LinearLayout(this);
        hdr.setOrientation(LinearLayout.HORIZONTAL);
        hdr.setGravity(Gravity.CENTER_VERTICAL);

        LinearLayout hdrTextCol = new LinearLayout(this);
        hdrTextCol.setOrientation(LinearLayout.VERTICAL);
        sheetStatsHeader = new TextView(this);
        sheetStatsHeader.setText(deviceName + " • Omni-Cute • -- fps");
        sheetStatsHeader.setTextColor(Color.WHITE);
        sheetStatsHeader.setTextSize(15.5f);
        sheetStatsHeader.setTypeface(Typeface.DEFAULT_BOLD);
        UiIcons.applyStartIcon(sheetStatsHeader, R.drawable.ic_ui_smartphone, 16, 0xFF38BDF8);
        hdrTextCol.addView(sheetStatsHeader);

        sheetHealthText = new TextView(this);
        sheetHealthText.setText(lastHealthSummary);
        sheetHealthText.setTextColor(0xFF94A3B8);
        sheetHealthText.setTextSize(12);
        sheetHealthText.setPadding(0, dp(3), 0, 0);
        UiIcons.applyStartIcon(sheetHealthText, R.drawable.ic_ui_battery, 14, 0xFF94A3B8);
        hdrTextCol.addView(sheetHealthText);
        hdr.addView(hdrTextCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button closeSheetBtn = makeSheetButton("Đóng", 0, 0xFF2B3245, v -> closeVmSheet());
        hdr.addView(closeSheetBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(34)));
        sheetCard.addView(hdr);

        ScrollView scroller = new ScrollView(this);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(0, dp(10), 0, 0);

        body.addView(makeSectionTitle("Omni-Cute Transport v7.0", R.drawable.ic_ui_rocket));
        aeronStatsLabel = new TextView(this);
        aeronStatsLabel.setTextColor(0xFFBFDBFE);
        aeronStatsLabel.setTextSize(11.5f);
        aeronStatsLabel.setPadding(dp(10), dp(7), dp(10), dp(7));
        GradientDrawable aeronBg = new GradientDrawable();
        aeronBg.setColor(0xFF101726);
        aeronBg.setCornerRadius(dp(8));
        aeronBg.setStroke(dp(1), 0x443B82F6);
        aeronStatsLabel.setBackground(aeronBg);
        LinearLayout.LayoutParams lpAeron = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpAeron.bottomMargin = dp(6);
        body.addView(aeronStatsLabel, lpAeron);

        body.addView(makeSubLabel("Video Codec (HEVC / H.264), RS-FEC & Idle-Zero VRR:"));
        codecBtns[0] = makeSheetButton("Auto", R.drawable.ic_ui_zap, COLOR_IDLE_BTN, v -> selectVideoCodec(ControlClient.VIDEO_CODEC_AUTO));
        codecBtns[1] = makeSheetButton("HEVC", R.drawable.ic_ui_film, COLOR_IDLE_BTN, v -> selectVideoCodec(ControlClient.VIDEO_CODEC_HEVC));
        codecBtns[2] = makeSheetButton("H.264", R.drawable.ic_ui_film, COLOR_IDLE_BTN, v -> selectVideoCodec(ControlClient.VIDEO_CODEC_H264));
        body.addView(makeButtonRow(codecBtns[0], codecBtns[1], codecBtns[2]));

        rsFecToggleBtn = makeSheetButton("RS-FEC: Bật", R.drawable.ic_ui_shield, COLOR_ACTIVE_BTN, v -> toggleRsFec());
        vrrToggleBtn = makeSheetButton("Idle VRR: Bật", R.drawable.ic_ui_zap, COLOR_ACTIVE_BTN, v -> toggleVrrIdle());
        body.addView(makeButtonRow(rsFecToggleBtn, vrrToggleBtn));

        body.addView(makeSubLabel("Thermal Cap (Giới hạn nhiệt máy nguồn):"));
        thermalBtns[0] = makeSheetButton("Tắt", R.drawable.ic_ui_thermometer, COLOR_IDLE_BTN, v -> selectThermalCap(0));
        thermalBtns[1] = makeSheetButton("38°C", COLOR_IDLE_BTN, v -> selectThermalCap(380));
        thermalBtns[2] = makeSheetButton("40°C", COLOR_IDLE_BTN, v -> selectThermalCap(400));
        thermalBtns[3] = makeSheetButton("42°C", COLOR_IDLE_BTN, v -> selectThermalCap(420));
        body.addView(makeButtonRow(thermalBtns[0], thermalBtns[1], thermalBtns[2], thermalBtns[3]));

        abrToggleBtn = makeSheetButton("ABR/FEC Tự động: Bật", R.drawable.ic_ui_rocket, COLOR_ACTIVE_BTN, v -> toggleAdaptiveBitrate());
        mcastToggleBtn = makeSheetButton("Multicast 1→N: Tắt", R.drawable.ic_ui_radio, COLOR_IDLE_BTN, v -> toggleMulticast());
        body.addView(makeButtonRow(abrToggleBtn, mcastToggleBtn));

        body.addView(makeSectionTitle("Màn hình ảo phụ (Virtual Display)", R.drawable.ic_ui_monitor));
        vdToggleBtn = makeSheetButton("Virtual Display: Tắt", R.drawable.ic_ui_monitor, COLOR_IDLE_BTN, v -> toggleVirtualDisplay());
        vdAppLaunchBtn = makeSheetButton("Mở App trên VD...", R.drawable.ic_ui_package, 0xFF1E3A5F, v -> {
            closeVmSheet();
            openVirtualDisplayLauncherDialog();
        });
        body.addView(makeButtonRow(vdToggleBtn, vdAppLaunchBtn));

        body.addView(makeSectionTitle("Điều hướng thiết bị", R.drawable.ic_ui_smartphone));
        body.addView(makeButtonRow(
                makeSheetButton("Back", 0xFF23293A, v -> { sendKey(KeyEvent.KEYCODE_BACK); closeVmSheet(); }),
                makeSheetButton("Home", R.drawable.ic_ui_home, 0xFF23293A, v -> { sendKey(KeyEvent.KEYCODE_HOME); closeVmSheet(); }),
                makeSheetButton("Đa nhiệm", R.drawable.ic_ui_square, 0xFF23293A, v -> { sendKey(KeyEvent.KEYCODE_APP_SWITCH); closeVmSheet(); })
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Thông báo", R.drawable.ic_ui_bell, 0xFF23293A, v -> { sendKey(83); closeVmSheet(); }),
                makeSheetButton("Khóa / Mở", R.drawable.ic_ui_lock, 0xFF23293A, v -> { sendKey(KeyEvent.KEYCODE_POWER); closeVmSheet(); })
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Mở khóa", R.drawable.ic_ui_lock, 0xFF0F766E, v -> { triggerRemoteWakeUnlock(); closeVmSheet(); }),
                makeSheetButton("Màn hình bảo mật", R.drawable.ic_ui_shield, 0xFF1D4ED8, v -> { openSecureUiInspector(); closeVmSheet(); })
        ));

        body.addView(makeSectionTitle("Âm thanh (Media & Đàm thoại)", R.drawable.ic_ui_volume_2));
        body.addView(makeSubLabel("Media (Nhạc / Video / Game):"));
        mediaModeBtns[0] = makeSheetButton("Máy gốc", COLOR_IDLE_BTN, v -> selectMediaAudioMode(0));
        mediaModeBtns[1] = makeSheetButton("Đồng bộ 2 máy", COLOR_IDLE_BTN, v -> selectMediaAudioMode(1));
        mediaModeBtns[2] = makeSheetButton("Chỉ Fold", COLOR_IDLE_BTN, v -> selectMediaAudioMode(2));
        body.addView(makeButtonRow(mediaModeBtns[0], mediaModeBtns[1], mediaModeBtns[2]));

        body.addView(makeSubLabel("Đàm thoại (Call / Zalo / Meet):"));
        callModeBtns[0] = makeSheetButton("Máy gốc", COLOR_IDLE_BTN, v -> selectCallAudioMode(0));
        callModeBtns[1] = makeSheetButton("Đồng bộ 2 máy", COLOR_IDLE_BTN, v -> selectCallAudioMode(1));
        callModeBtns[2] = makeSheetButton("Chỉ Fold", COLOR_IDLE_BTN, v -> selectCallAudioMode(2));
        body.addView(makeButtonRow(callModeBtns[0], callModeBtns[1], callModeBtns[2]));

        audioSyncLabel = makeSubLabel("Thanh kéo Sync (đồng bộ 2 loa): " + audioSyncDelayMs + " ms");
        body.addView(audioSyncLabel);
        audioSyncSeekBar = new SeekBar(this);
        audioSyncSeekBar.setMax(150);
        audioSyncSeekBar.setProgress(audioSyncDelayMs);
        LinearLayout.LayoutParams lpSync = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpSync.bottomMargin = dp(6);
        audioSyncSeekBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar seekBar, int progress, boolean fromUser) {
                audioSyncDelayMs = progress;
                if (audioSyncLabel != null) {
                    audioSyncLabel.setText("Thanh kéo Sync (đồng bộ 2 loa): " + progress + " ms");
                }
                if (fromUser && boundService != null) {
                    ControlClient cc = boundService.getControlClient();
                    if (cc != null) cc.sendAudioSyncOffset(progress);
                }
            }

            @Override
            public void onStartTrackingTouch(SeekBar seekBar) {}

            @Override
            public void onStopTrackingTouch(SeekBar seekBar) {
                commitAudioSyncOffset(seekBar.getProgress());
            }
        });
        body.addView(audioSyncSeekBar, lpSync);

        micUplinkBtn = makeSheetButton("Mic Uplink: Tắt", R.drawable.ic_ui_mic, COLOR_IDLE_BTN, v -> toggleMicUplink());
        btHfpBtn = makeSheetButton("BT HFP: Tắt", R.drawable.ic_ui_headphones, COLOR_IDLE_BTN, v -> togglePreferBtHfp());
        body.addView(makeButtonRow(micUplinkBtn, btHfpBtn));

        muteSysAudioBtn = makeSheetButton("Tắt tiếng hệ thống máy gốc (REMOTE_ONLY): Bật", R.drawable.ic_ui_volume_x, COLOR_ACTIVE_BTN, v -> toggleMuteSystemAudioOnSource());
        body.addView(makeButtonRow(muteSysAudioBtn));

        audioStatusLabel = new TextView(this);
        audioStatusLabel.setTextColor(0xFFCBD5E1);
        audioStatusLabel.setTextSize(11.5f);
        audioStatusLabel.setPadding(dp(10), dp(7), dp(10), dp(7));
        GradientDrawable audStatBg = new GradientDrawable();
        audStatBg.setColor(0xFF10141E);
        audStatBg.setCornerRadius(dp(8));
        audStatBg.setStroke(dp(1), 0x22FFFFFF);
        audioStatusLabel.setBackground(audStatBg);
        LinearLayout.LayoutParams lpAudStat = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpAudStat.bottomMargin = dp(4);
        body.addView(audioStatusLabel, lpAudStat);

        body.addView(makeSectionTitle("Chế độ Xoay (" + deviceName + " & máy này)", R.drawable.ic_ui_rotate_cw));
        orientModeBtns[0] = makeSheetButton("Theo máy gốc", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_FOLLOW_SOURCE));
        orientModeBtns[1] = makeSheetButton("Xoay độc lập", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_INDEPENDENT_REMOTE));
        orientModeBtns[2] = makeSheetButton("Force Dọc", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_FORCE_PORTRAIT));
        body.addView(makeButtonRow(orientModeBtns[0], orientModeBtns[1], orientModeBtns[2]));

        orientModeBtns[3] = makeSheetButton("Force Ngang", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_FORCE_LANDSCAPE));
        orientModeBtns[4] = makeSheetButton("Dọc ngược", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_FORCE_REV_PORTRAIT));
        orientModeBtns[5] = makeSheetButton("Ngang ngược", COLOR_IDLE_BTN, v -> selectOrientationMode(ControlClient.ORIENT_FORCE_REV_LANDSCAPE));
        body.addView(makeButtonRow(orientModeBtns[3], orientModeBtns[4], orientModeBtns[5]));

        localRotLeftBtn = makeSheetButton("Xoay trái", R.drawable.ic_ui_rotate_cw, COLOR_IDLE_BTN, v -> stepLocalRotation(-1));
        localRotResetBtn = makeSheetButton("Góc máy này: 0°", COLOR_IDLE_BTN, v -> resetLocalRotation());
        localRotRightBtn = makeSheetButton("Xoay phải", R.drawable.ic_ui_rotate_cw, COLOR_IDLE_BTN, v -> stepLocalRotation(1));
        body.addView(makeButtonRow(localRotLeftBtn, localRotResetBtn, localRotRightBtn));

        body.addView(makeSubLabel("Khóa xoay & Cảm biến tay cầm:"));
        foldLockBtns[0] = makeSheetButton("Tự do", COLOR_IDLE_BTN, v -> selectFoldLock(0));
        foldLockBtns[1] = makeSheetButton("Khóa góc", COLOR_IDLE_BTN, v -> selectFoldLock(1));
        foldLockBtns[2] = makeSheetButton("Khóa Dọc", COLOR_IDLE_BTN, v -> selectFoldLock(2));
        foldLockBtns[3] = makeSheetButton("Khóa Ngang", COLOR_IDLE_BTN, v -> selectFoldLock(3));
        body.addView(makeButtonRow(foldLockBtns[0], foldLockBtns[1], foldLockBtns[2], foldLockBtns[3]));

        followHandBtn = makeSheetButton("Xoay theo tay cầm: Tắt", R.drawable.ic_ui_compass, COLOR_IDLE_BTN, v -> toggleFollowHandOrient());
        forceIgnoreAppBtn = makeSheetButton("Ép app cứng đầu: Tắt", COLOR_IDLE_BTN, v -> toggleForceIgnoreApp());
        body.addView(makeButtonRow(followHandBtn, forceIgnoreAppBtn));

        body.addView(makeSectionTitle("Vị trí GPS & Thông báo thông minh", R.drawable.ic_ui_map_pin));
        gpsForwardBtn = makeSheetButton("Forward GPS từ máy này: Tắt", R.drawable.ic_ui_map_pin, COLOR_IDLE_BTN, v -> toggleGpsForward());
        autoOtpBtn = makeSheetButton("Tự động copy OTP: Bật", R.drawable.ic_ui_key, COLOR_ACTIVE_BTN, v -> toggleAutoCopyOtp());
        body.addView(makeButtonRow(gpsForwardBtn, autoOtpBtn));

        body.addView(makeSectionTitle("OmniDrop & Quản lý Tệp (2 chiều)", R.drawable.ic_ui_folder_open));
        body.addView(makeButtonRow(
                makeSheetButton("Tệp trên máy (Lấy về)", R.drawable.ic_ui_folder_open, 0xFF1E3A5F, v -> { closeVmSheet(); openVmFilesDialog("/sdcard/Download"); }),
                makeSheetButton("Gửi tệp -> " + deviceName, R.drawable.ic_ui_upload, 0xFF1E3A5F, v -> { closeVmSheet(); launchDocumentPicker(REQ_PICK_FILE, "*/*"); })
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Ứng dụng", R.drawable.ic_ui_package, 0xFF1E3A5F, v -> { closeVmSheet(); openAppManagerDialog(); }),
                makeSheetButton("Cài APK", R.drawable.ic_ui_download, 0xFF1E3A5F, v -> { closeVmSheet(); launchDocumentPicker(REQ_PICK_APK, "application/vnd.android.package-archive"); })
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Chụp -> Gallery", R.drawable.ic_ui_camera, 0xFF1E3A5F, v -> {
                    closeVmSheet();
                    if (boundService != null) boundService.captureVmScreenshotToHost();
                }),
                makeSheetButton("OmniDrop Peer", R.drawable.ic_ui_globe, 0xFF1E3A5F, v -> { closeVmSheet(); openContinuityPeerPicker(); })
        ));
        body.addView(makeButtonRow(
                makeSheetButton("OmniDrop Chia sẻ ảnh trong Clipboard", R.drawable.ic_ui_image, 0xFF0F766E, v -> {
                    closeVmSheet();
                    if (boundService != null) boundService.sendClipboardImageNow();
                })
        ));

        body.addView(makeSectionTitle("Clipboard đồng bộ & Hiển thị", R.drawable.ic_ui_clipboard));
        sheetAutoClipBtn = makeSheetButton(autoClipboardEnabled ? "Auto-Clip: Bật" : "Auto-Clip: Tắt",
                R.drawable.ic_ui_refresh_cw, 0xFF23293A, v -> toggleAutoClipboard());
        body.addView(makeButtonRow(
                makeSheetButton("Gõ chữ", R.drawable.ic_ui_keyboard, 0xFF23293A, v -> { closeVmSheet(); toggleImeBar(); }),
                makeSheetButton("Dán -> Máy", R.drawable.ic_ui_clipboard, 0xFF23293A, v -> { closeVmSheet(); pasteFromPhoneClipboard(); }),
                makeSheetButton("Chép từ Máy", R.drawable.ic_ui_clipboard, 0xFF23293A, v -> { closeVmSheet(); copyFromPixel(); })
        ));
        sheetScreenBtn = makeSheetButton(pixelScreenOn ? "Màn máy gốc: Bật" : "Màn máy gốc: Tắt", R.drawable.ic_ui_power, 0xFF23293A, v -> togglePixelScreen());
        sheetFitBtn = makeSheetButton(autoFitEnabled ? "Khung hình: Fit 100%" : "Khung hình: Tỷ lệ gốc", 0xFF23293A, v -> toggleAutoFitVm());
        body.addView(makeButtonRow(
                sheetAutoClipBtn,
                sheetScreenBtn,
                sheetFitBtn
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Xoay", R.drawable.ic_ui_rotate_cw, 0xFF23293A, v -> {
                    ControlClient cc = currentControl();
                    if (cc != null) cc.sendRotate();
                    closeVmSheet();
                }),
                makeSheetButton("Vol -", R.drawable.ic_ui_volume_1, 0xFF23293A, v -> sendKey(KeyEvent.KEYCODE_VOLUME_DOWN)),
                makeSheetButton("Vol +", R.drawable.ic_ui_volume_2, 0xFF23293A, v -> sendKey(KeyEvent.KEYCODE_VOLUME_UP))
        ));
        body.addView(makeButtonRow(
                makeSheetButton("Thu nhỏ (Nền)", R.drawable.ic_ui_home, 0xFF233245, v -> { closeVmSheet(); finish(); }),
                makeSheetButton("Reboot", R.drawable.ic_ui_refresh_cw, 0xFF4B2828, v -> confirmRebootVm()),
                makeSheetButton("Ngắt kết nối", R.drawable.ic_ui_log_out, 0xFF5C2323, v -> {
                    if (boundService != null) boundService.disconnectAndStop();
                    finish();
                })
        ));

        scroller.addView(body);
        sheetCard.addView(scroller);

        FrameLayout.LayoutParams lpCard = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER);
        sheetOverlay.addView(sheetCard, lpCard);
        refreshAeronControls();
        refreshAudioAndOrientControls();
    }

    private void openVmSheet() {
        mainHandler.removeCallbacks(dimOrbRunnable);
        if (vmOrb != null) vmOrb.setAlpha(1.0f);
        if (boundService != null) {
            if (boundService.getLastAudioStatus() != null) {
                lastAudioStatus = boundService.getLastAudioStatus();
            }
            if (boundService.getLastDeviceHealth() != null) {
                lastDeviceHealth = boundService.getLastDeviceHealth();
                lastHealthSummary = formatDeviceHealth(lastDeviceHealth);
                refreshUnlockPill();
            }
            if (boundService.getLastSecureUi() != null) {
                serviceCallback.onSecureUiUpdated(boundService.getLastSecureUi());
            }
            lastTelemetry = boundService.getLastTelemetry();
            lastTransportStats = boundService.getLastTransportStats();
            virtualDisplayActive = (lastTransportStats != null && lastTransportStats.virtualDisplayActive)
                    || boundService.isVirtualDisplayActive();
            lastRttMs = boundService.getLastRttMs();
            DeviceStore.Prefs curP = loadCurrentPrefs();
            videoCodecMode = curP.videoCodecMode;
            rsFecEnabled = curP.rsFecEnabled;
            vrrIdleEnabled = curP.vrrIdleEnabled;
            thermalCapTenthsC = curP.thermalCapTenthsC;
            virtualDisplayPkg = curP.virtualDisplayPkg != null ? curP.virtualDisplayPkg : "";
        }
        refreshSheetHeaders();
        refreshAeronControls();
        refreshAudioAndOrientControls();
        sheetOverlay.setVisibility(View.VISIBLE);
        mainHandler.removeCallbacks(healthPollRunnable);
        mainHandler.post(healthPollRunnable);
    }

    private void closeVmSheet() {
        mainHandler.removeCallbacks(healthPollRunnable);
        if (sheetOverlay != null) sheetOverlay.setVisibility(View.GONE);
        applyImmersiveFlags();
        resetOrbFadeTimer();
    }

    private void refreshSheetHeaders() {
        if (sheetStatsHeader == null) return;
        String dimPart;
        if (watchOnlyMulticast) {
            dimPart = (lastTelemetry != null && lastTelemetry.videoWidth > 0 && lastTelemetry.videoHeight > 0)
                    ? (lastTelemetry.videoWidth + "×" + lastTelemetry.videoHeight)
                    : (mcastGroup + ":" + mcastVideoPort);
        } else {
            dimPart = (lastSentVmW > 0 && autoFitEnabled)
                    ? (lastSentVmW + "×" + lastSentVmH)
                    : ((lastTelemetry != null && lastTelemetry.videoWidth > 0 && lastTelemetry.videoHeight > 0)
                            ? (lastTelemetry.videoWidth + "×" + lastTelemetry.videoHeight)
                            : "Gốc");
        }
        String fecPart = lastFEC > 0 ? (" • FEC +" + lastFEC) : "";
        sheetStatsHeader.setText(deviceName + " • " + lastFPS + " fps" + fecPart + " • " + dimPart);
        sheetHealthText.setText(watchOnlyMulticast
                ? "Watch-Only Multicast (Chỉ xem/nghe, không chiếm ADB)"
                : lastHealthSummary);
        if (watchOnlyMulticast) {
            UiIcons.applyStartIcon(sheetHealthText, R.drawable.ic_ui_radio, 14, 0xFF2DD4BF);
        } else {
            int battIcon = (lastDeviceHealth != null && lastDeviceHealth.charging)
                    ? R.drawable.ic_ui_battery_charging : R.drawable.ic_ui_battery;
            int battTint = (lastDeviceHealth != null && lastDeviceHealth.batteryPct <= 20)
                    ? 0xFFF59E0B : 0xFF94A3B8;
            UiIcons.applyStartIcon(sheetHealthText, battIcon, 14, battTint);
        }
    }

    private static String formatDeviceHealth(ControlClient.DeviceHealth h) {
        if (h == null) return "Pin: --% • --°C • RAM trống: -- MB";
        String chg = h.charging ? " (Đang sạc)" : "";
        String wifi = h.wifiRssi < 0 ? (" • Wi-Fi " + h.wifiRssi + " dBm") : "";
        String sdk = h.androidSdk > 0 ? (" • API " + h.androidSdk) : "";
        String lockState = h.secureScreen
                ? " • FLAG_SECURE"
                : (h.keyguardLocked ? " • Đang khóa" : (!h.interactive ? " • Đang ngủ" : ""));
        return String.format(
                Locale.US,
                "Pin %d%%%s • %.1f°C • RAM trống: %d MB%s%s%s",
                h.batteryPct, chg, h.tempCelsius(), h.freeRamMb, wifi, sdk, lockState
        );
    }

    private void refreshUnlockPill() {
        if (unlockPillBtn == null) return;
        boolean show = !watchOnlyMulticast
                && lastDeviceHealth != null
                && (lastDeviceHealth.keyguardLocked || !lastDeviceHealth.interactive)
                && (secureUiOverlay == null || secureUiOverlay.getVisibility() != View.VISIBLE);
        if (show) {
            unlockPillBtn.setText(lastDeviceHealth.keyguardLocked ? "Đánh thức & Mở khóa" : "Đánh thức màn hình");
            unlockPillBtn.setVisibility(View.VISIBLE);
        } else {
            unlockPillBtn.setVisibility(View.GONE);
        }
    }

    private void triggerRemoteWakeUnlock() {
        if (watchOnlyMulticast) return;
        if (boundService != null) {
            boundService.sendWakeUnlock(true);
        }
    }

    private void openSecureUiInspector() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không điều khiển Agent)", Toast.LENGTH_SHORT).show();
            return;
        }
        manualSecureUiPinned = true;
        if (secureUiOverlay != null) {
            secureUiOverlay.setVisibility(View.VISIBLE);
            secureUiOverlay.updateSnapshot(lastSecureUi);
        }
        refreshUnlockPill();
        if (boundService != null) {
            boundService.sendSecureUiAction("refresh", -1, -1.0, -1.0, false, 0, "");
        }
    }

    private DeviceStore.Prefs loadCurrentPrefs() {
        return (!watchOnlyMulticast && deviceIp != null && !deviceIp.isEmpty())
                ? store.loadPrefsForDevice(DeviceStore.deviceKey(deviceIp, devicePort))
                : store.loadPrefs();
    }

    private void saveCurrentPrefs(DeviceStore.Prefs p) {
        if (!watchOnlyMulticast && deviceIp != null && !deviceIp.isEmpty()) {
            store.savePrefsForDevice(DeviceStore.deviceKey(deviceIp, devicePort), p);
        } else {
            store.savePrefs(p);
        }
    }

    private void selectVideoCodec(int mode) {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không đổi codec máy phát)", Toast.LENGTH_SHORT).show();
            return;
        }
        videoCodecMode = mode;
        pushV7VideoPolicy();
        refreshAeronControls();
    }

    private void toggleRsFec() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không điều khiển ADB)", Toast.LENGTH_SHORT).show();
            return;
        }
        rsFecEnabled = !rsFecEnabled;
        pushV7VideoPolicy();
        refreshAeronControls();
    }

    private void toggleVrrIdle() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không điều khiển ADB)", Toast.LENGTH_SHORT).show();
            return;
        }
        vrrIdleEnabled = !vrrIdleEnabled;
        pushV7VideoPolicy();
        refreshAeronControls();
    }

    private void selectThermalCap(int tenthsC) {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không điều khiển ADB)", Toast.LENGTH_SHORT).show();
            return;
        }
        thermalCapTenthsC = Math.max(0, tenthsC);
        pushV7VideoPolicy();
        refreshAeronControls();
    }

    private void pushV7VideoPolicy() {
        if (boundService != null) {
            boundService.updateVideoV7Policy(videoCodecMode, rsFecEnabled, vrrIdleEnabled, thermalCapTenthsC);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.videoCodecMode = videoCodecMode;
            p.rsFecEnabled = rsFecEnabled;
            p.vrrIdleEnabled = vrrIdleEnabled;
            p.thermalCapTenthsC = thermalCapTenthsC;
            saveCurrentPrefs(p);
        }
    }

    private void toggleVirtualDisplay() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast không hỗ trợ Virtual Display", Toast.LENGTH_SHORT).show();
            return;
        }
        if (virtualDisplayActive) {
            virtualDisplayActive = false;
            if (boundService != null) {
                boundService.setVirtualDisplayApp(false, 0, 0, 0, "");
            }
            Toast.makeText(this, "Đã quay về màn hình chính (Display 0)", Toast.LENGTH_SHORT).show();
            refreshAeronControls();
        } else {
            closeVmSheet();
            openVirtualDisplayLauncherDialog();
        }
    }

    private void launchVirtualDisplayForPackage(String pkg) {
        if (watchOnlyMulticast) return;
        String cleanPkg = (pkg != null) ? pkg.trim() : "";
        if (!cleanPkg.isEmpty()) {
            virtualDisplayPkg = cleanPkg;
        }
        int[] m = getRealScreenMetrics();
        virtualDisplayActive = true;
        if (boundService != null) {
            boundService.setVirtualDisplayApp(true, m[0], m[1], m[2], cleanPkg);
        }
        Toast.makeText(
                this,
                cleanPkg.isEmpty()
                        ? ("Đã bật Virtual Display " + m[0] + "×" + m[1])
                        : ("Đang mở " + cleanPkg + " trên Virtual Display"),
                Toast.LENGTH_SHORT
        ).show();
        refreshAeronControls();
    }

    private void openVirtualDisplayLauncherDialog() {
        if (watchOnlyMulticast) return;
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(20), dp(12), dp(20), dp(4));

        EditText pkgInput = new EditText(this);
        pkgInput.setHint("Package name (VD: com.android.chrome)");
        pkgInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        pkgInput.setSingleLine(true);
        pkgInput.setText(virtualDisplayPkg);
        form.addView(pkgInput);

        final AlertDialog[] dlgRef = new AlertDialog[1];
        Button pickAppBtn = makeSheetButton("Chọn từ danh sách ứng dụng đã cài...", R.drawable.ic_ui_package, 0xFF1E3A5F, v -> {
            if (dlgRef[0] != null) dlgRef[0].dismiss();
            openVirtualDisplayAppPicker();
        });
        LinearLayout.LayoutParams lpPick = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(38));
        lpPick.topMargin = dp(8);
        form.addView(pickAppBtn, lpPick);

        AlertDialog.Builder builder = new AlertDialog.Builder(this)
                .setTitle("Virtual Secondary Display (v7.0)")
                .setMessage("Chạy ứng dụng trên màn hình ảo độc lập trên " + deviceName + " mà không làm gián đoạn màn hình chính.")
                .setView(form)
                .setPositiveButton("Mở trên Virtual Display", (dlg, w) -> launchVirtualDisplayForPackage(pkgInput.getText().toString()))
                .setNegativeButton("Đóng", null);
        if (virtualDisplayActive) {
            builder.setNeutralButton("Về màn hình chính", (dlg, w) -> {
                virtualDisplayActive = false;
                if (boundService != null) {
                    boundService.setVirtualDisplayApp(false, 0, 0, 0, "");
                }
                refreshAeronControls();
            });
        }
        dlgRef[0] = builder.show();
    }

    private void openVirtualDisplayAppPicker() {
        final AdbTcpClient adb = currentAdb();
        if (adb == null) {
            Toast.makeText(this, "Chưa kết nối ADB tới thiết bị", Toast.LENGTH_SHORT).show();
            return;
        }
        Toast.makeText(this, "Đang tải danh sách ứng dụng...", Toast.LENGTH_SHORT).show();
        bgPool.execute(() -> {
            try {
                String raw = adb.execShellCommand("pm list packages -3", 5000L);
                java.util.ArrayList<String> pkgs = new java.util.ArrayList<>();
                for (String line : raw.split("\n")) {
                    String t = line.trim();
                    if (t.startsWith("package:")) {
                        pkgs.add(t.substring("package:".length()).trim());
                    }
                }
                java.util.Collections.sort(pkgs);
                mainHandler.post(() -> {
                    if (pkgs.isEmpty()) {
                        Toast.makeText(this, "Không thấy ứng dụng người dùng nào trên VM", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    String[] labels = new String[pkgs.size()];
                    for (int i = 0; i < pkgs.size(); i++) {
                        String pkg = pkgs.get(i);
                        int dot = pkg.lastIndexOf('.');
                        String shortName = (dot >= 0 && dot + 1 < pkg.length()) ? pkg.substring(dot + 1) : pkg;
                        labels[i] = shortName + "  (" + pkg + ")";
                    }
                    new AlertDialog.Builder(this)
                            .setTitle("Chọn App chạy Virtual Display")
                            .setItems(labels, (dlg, idx) -> launchVirtualDisplayForPackage(pkgs.get(idx)))
                            .setNegativeButton("Đóng", null)
                            .show();
                });
            } catch (Throwable t) {
                mainHandler.post(() -> Toast.makeText(this, "Lỗi tải app: " + t.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    private void toggleAdaptiveBitrate() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast (không điều khiển ADB)", Toast.LENGTH_SHORT).show();
            return;
        }
        adaptiveBitrateEnabled = !adaptiveBitrateEnabled;
        if (boundService != null) {
            boundService.setAdaptiveBitrateEnabled(adaptiveBitrateEnabled);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.adaptiveBitrate = adaptiveBitrateEnabled;
            saveCurrentPrefs(p);
        }
        refreshAeronControls();
    }

    private void toggleMulticast() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Đang xem Multicast 1→N tại " + mcastGroup + ":" + mcastVideoPort, Toast.LENGTH_SHORT).show();
            return;
        }
        multicastEnabled = !multicastEnabled;
        if (boundService != null) {
            boundService.setMulticastEnabled(multicastEnabled);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.multicastEnabled = multicastEnabled;
            saveCurrentPrefs(p);
        }
        refreshAeronControls();
    }

    private void refreshAeronControls() {
        if (aeronStatsLabel == null) return;
        UdpVideoReceiver.Telemetry tel = lastTelemetry;
        ControlClient.TransportStats ts = lastTransportStats;

        String mbpsStr;
        if (ts != null && ts.appliedBitrateKbps > 0) {
            mbpsStr = String.format(Locale.US, "%.1f Mbps", ts.appliedBitrateKbps / 1000.0);
        } else if (tel != null) {
            mbpsStr = String.format(Locale.US, "%.1f Mbps", tel.mbps);
        } else {
            mbpsStr = "-- Mbps";
        }

        String codecStr;
        if (ts != null) {
            codecStr = ts.codecLabel();
        } else if (tel != null) {
            codecStr = formatCodecId(tel.activeCodec);
        } else {
            codecStr = formatCodecId(videoCodecMode);
        }
        String fecModeStr = (ts != null && ts.rsFecActive) || (tel != null && tel.rsFecRecovered > 0) ? "RS-FEC" : "XOR";
        String fecStr = fecModeStr + " " + (ts != null ? formatFecLevel(ts.fecLevel) : "Norm");
        if (tel != null && tel.rsFecRecovered > 0) {
            fecStr += " +" + tel.rsFecRecovered;
        }
        long nackRx = (tel != null) ? tel.nackRecovered : 0L;
        int nackSrv = (ts != null) ? ts.nackRetransmits : 0;
        String nakStr = nackSrv > 0 ? ("NAK +" + nackRx + "/" + nackSrv) : ("NAK +" + nackRx);
        String jitterStr = (tel != null)
                ? String.format(Locale.US, "Jitter %.1fms", tel.jitterMs)
                : "Jitter --ms";
        String rttStr = (!watchOnlyMulticast && lastRttMs > 0) ? (" • RTT " + lastRttMs + "ms") : "";

        StringBuilder flagsPart = new StringBuilder();
        if (ts != null && ts.vrrIdle) flagsPart.append(" • VRR Idle");
        if (ts != null && ts.thermalThrottled) flagsPart.append(" • Thermal Cap!");
        if ((ts != null && ts.virtualDisplayActive) || virtualDisplayActive) flagsPart.append(" • VD");

        String mcastStr;
        if (watchOnlyMulticast) {
            mcastStr = "MCAST Xem " + mcastGroup + ":" + mcastVideoPort;
        } else if (ts != null && ts.multicastActive) {
            mcastStr = "MCAST " + ts.multicastGroupString() + ":" + ts.multicastVideoPort;
        } else if (multicastEnabled) {
            mcastStr = "MCAST " + mcastGroup + ":" + mcastVideoPort;
        } else {
            mcastStr = "MCAST Tắt";
        }

        aeronStatsLabel.setText(codecStr + " • ABR: " + mbpsStr + " (" + fecStr + ") • " + nakStr + "\n"
                + jitterStr + rttStr + flagsPart.toString() + " • " + mcastStr);

        if (codecBtns[0] != null) {
            setButtonFill(codecBtns[0], videoCodecMode == ControlClient.VIDEO_CODEC_AUTO ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            setButtonFill(codecBtns[1], videoCodecMode == ControlClient.VIDEO_CODEC_HEVC ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            setButtonFill(codecBtns[2], videoCodecMode == ControlClient.VIDEO_CODEC_H264 ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (rsFecToggleBtn != null) {
            rsFecToggleBtn.setText(rsFecEnabled ? "RS-FEC: Bật" : "RS-FEC: Tắt");
            setButtonFill(rsFecToggleBtn, rsFecEnabled ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (vrrToggleBtn != null) {
            vrrToggleBtn.setText(vrrIdleEnabled ? "Idle VRR: Bật" : "Idle VRR: Tắt");
            setButtonFill(vrrToggleBtn, vrrIdleEnabled ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (thermalBtns[0] != null) {
            int activeThermColor = (ts != null && ts.thermalThrottled) ? COLOR_WARN_BTN : COLOR_ACTIVE_BTN;
            setButtonFill(thermalBtns[0], thermalCapTenthsC == 0 ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            setButtonFill(thermalBtns[1], thermalCapTenthsC == 380 ? activeThermColor : COLOR_IDLE_BTN);
            setButtonFill(thermalBtns[2], thermalCapTenthsC == 400 ? activeThermColor : COLOR_IDLE_BTN);
            setButtonFill(thermalBtns[3], thermalCapTenthsC == 420 ? activeThermColor : COLOR_IDLE_BTN);
        }
        if (vdToggleBtn != null) {
            boolean vdOn = (ts != null && ts.virtualDisplayActive) || virtualDisplayActive;
            vdToggleBtn.setText(vdOn ? "Virtual Display: Bật" : "Virtual Display: Tắt");
            setButtonFill(vdToggleBtn, vdOn ? 0xFF0F766E : COLOR_IDLE_BTN);
        }

        if (abrToggleBtn != null) {
            if (watchOnlyMulticast) {
                abrToggleBtn.setText("ABR: Theo máy phát");
                setButtonFill(abrToggleBtn, COLOR_IDLE_BTN);
            } else {
                abrToggleBtn.setText(adaptiveBitrateEnabled ? "ABR/FEC Tự động: Bật" : "ABR/FEC Tự động: Tắt");
                setButtonFill(abrToggleBtn, adaptiveBitrateEnabled ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            }
        }
        if (mcastToggleBtn != null) {
            if (watchOnlyMulticast) {
                mcastToggleBtn.setText("Đang xem Multicast");
                setButtonFill(mcastToggleBtn, 0xFF0F766E);
            } else {
                mcastToggleBtn.setText(multicastEnabled ? "Multicast 1→N: Bật" : "Multicast 1→N: Tắt");
                setButtonFill(mcastToggleBtn, multicastEnabled ? 0xFF0F766E : COLOR_IDLE_BTN);
            }
        }
    }

    private static String formatCodecId(int codecId) {
        switch (codecId) {
            case ControlClient.VIDEO_CODEC_HEVC:
                return "HEVC";
            case ControlClient.VIDEO_CODEC_AV1:
                return "AV1";
            case ControlClient.VIDEO_CODEC_AUTO:
                return "Auto";
            case ControlClient.VIDEO_CODEC_H264:
            default:
                return "H.264";
        }
    }

    private static String formatFecLevel(int fecLevel) {
        switch (fecLevel) {
            case ControlClient.FEC_LEAN:
                return "Lean";
            case ControlClient.FEC_HIGH:
                return "High";
            case ControlClient.FEC_NORMAL:
            default:
                return "Norm";
        }
    }

    private ControlClient currentControl() {
        return boundService != null ? boundService.getControlClient() : null;
    }

    private AdbTcpClient currentAdb() {
        return boundService != null ? boundService.getAdbClient() : null;
    }

    private void fetchVmHealthAsync() {
        final AdbTcpClient adb = currentAdb();
        if (adb == null) return;
        bgPool.execute(() -> {
            try {
                String out = adb.execShellCommand(
                        "dumpsys battery | grep -E 'level:|temperature:'; grep -E 'MemTotal|MemAvailable' /proc/meminfo",
                        3500L
                );
                int level = -1;
                int tempTenths = -1;
                long memAvailKb = -1;
                for (String line : out.split("\n")) {
                    String s = line.trim();
                    if (s.startsWith("level:")) {
                        level = parseFirstInt(s);
                    } else if (s.startsWith("temperature:")) {
                        tempTenths = parseFirstInt(s);
                    } else if (s.startsWith("MemAvailable:")) {
                        memAvailKb = parseFirstInt(s);
                    }
                }
                String batStr = (level >= 0) ? (level + "%") : "--%";
                String tempStr = (tempTenths >= 0) ? String.format(Locale.US, "%.1f°C", tempTenths / 10.0) : "--°C";
                String ramStr = (memAvailKb >= 0) ? ((memAvailKb / 1024L) + " MB") : "-- MB";
                lastHealthSummary = "Pin: " + batStr + " • Nhiệt: " + tempStr + " • RAM trống: " + ramStr;
                mainHandler.post(this::refreshSheetHeaders);
            } catch (Throwable ignored) {}
        });
    }

    private static int parseFirstInt(String s) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (Character.isDigit(c)) {
                sb.append(c);
            } else if (sb.length() > 0) {
                break;
            }
        }
        try {
            return sb.length() > 0 ? Integer.parseInt(sb.toString()) : -1;
        } catch (Throwable t) {
            return -1;
        }
    }

    private void toggleAutoClipboard() {
        autoClipboardEnabled = !autoClipboardEnabled;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.autoSyncClipboard = autoClipboardEnabled;
        saveCurrentPrefs(p);
        sheetAutoClipBtn.setText(autoClipboardEnabled ? "Auto-Clip: Bật" : "Auto-Clip: Tắt");
        if (autoClipboardEnabled && boundService != null) {
            boundService.syncHostClipboardNow();
        }
        Toast.makeText(this, autoClipboardEnabled ? "Đã bật Universal Clipboard 2 chiều" : "Đã tắt Auto-Clip", Toast.LENGTH_SHORT).show();
        closeVmSheet();
    }

    private void toggleAutoFitVm() {
        autoFitEnabled = !autoFitEnabled;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.autoFitVmDisplay = autoFitEnabled;
        saveCurrentPrefs(p);
        if (surfaceView != null) {
            surfaceView.setFullBleedWhenClose(autoFitEnabled);
        }
        sheetFitBtn.setText(autoFitEnabled ? "Khung hình: Fit 100%" : "Khung hình: Tỷ lệ gốc");

        if (boundService != null) {
            if (autoFitEnabled) {
                int[] m = getRealScreenMetrics();
                lastSentVmW = m[0];
                lastSentVmH = m[1];
                lastSentVmDpi = m[2];
                boundService.updateVmDisplayGeometry(m[0], m[1], m[2], true);
                Toast.makeText(this, "Đã khớp 100% màn hình " + m[0] + "×" + m[1], Toast.LENGTH_SHORT).show();
            } else {
                lastSentVmW = 0;
                lastSentVmH = 0;
                boundService.updateVmDisplayGeometry(0, 0, 0, false);
                Toast.makeText(this, "Đã trả về tỷ lệ gốc của " + deviceName, Toast.LENGTH_SHORT).show();
            }
        }
        closeVmSheet();
    }

    private void openVmFilesDialog(String dir) {
        if (boundService == null) {
            Toast.makeText(this, "VM chưa sẵn sàng", Toast.LENGTH_SHORT).show();
            return;
        }
        Toast.makeText(this, "Đang đọc " + dir + "...", Toast.LENGTH_SHORT).show();
        boundService.listRemoteFiles(dir, new VmSessionService.Callback<List<AdbTcpClient.RemoteFile>>() {
            @Override
            public void onResult(List<AdbTcpClient.RemoteFile> files) {
                String[] presets = new String[]{
                        "/sdcard/Download", "/sdcard/DCIM/Camera", "/sdcard/Pictures", "/sdcard/Documents"
                };
                List<UiIcons.IconChoice> rowItems = new java.util.ArrayList<>(files.size() + 1);
                rowItems.add(new UiIcons.IconChoice(
                        "Đổi thư mục nhanh... (hiện tại: " + dir + ")",
                        R.drawable.ic_ui_folder_open,
                        0xFF67E8F9
                ));
                for (int i = 0; i < files.size(); i++) {
                    AdbTcpClient.RemoteFile f = files.get(i);
                    if (f.isDir) {
                        rowItems.add(new UiIcons.IconChoice(f.name + "/", R.drawable.ic_ui_folder, 0xFFFBBF24));
                    } else {
                        String sz = f.size >= (1024 * 1024)
                                ? String.format(Locale.US, "%.1f MB", f.size / (1024.0 * 1024.0))
                                : (Math.max(1, f.size / 1024) + " KB");
                        rowItems.add(new UiIcons.IconChoice(f.name + "  (" + sz + ")", R.drawable.ic_ui_file, 0xFF94A3B8));
                    }
                }
                new AlertDialog.Builder(MirrorActivity.this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                        .setTitle("Tệp trên " + deviceName + " (" + files.size() + ")")
                        .setAdapter(UiIcons.makeDialogAdapter(MirrorActivity.this, rowItems), (d, idx) -> {
                            if (idx == 0) {
                                new AlertDialog.Builder(MirrorActivity.this)
                                        .setTitle("Chọn thư mục trên VM")
                                        .setItems(presets, (d2, pIdx) -> openVmFilesDialog(presets[pIdx]))
                                        .show();
                                return;
                            }
                            AdbTcpClient.RemoteFile picked = files.get(idx - 1);
                            String full = dir.endsWith("/") ? (dir + picked.name) : (dir + "/" + picked.name);
                            if (picked.isDir) {
                                openVmFilesDialog(full);
                            } else if (boundService != null) {
                                boundService.pullRemoteFileToHost(full, picked.name);
                            }
                        })
                        .setPositiveButton("Gửi tệp lên đây", (d, w) -> launchDocumentPicker(REQ_PICK_FILE, "*/*"))
                        .setNegativeButton("Đóng", null)
                        .show();
            }

            @Override
            public void onError(String message) {
                Toast.makeText(MirrorActivity.this, "Lỗi đọc thư mục: " + message, Toast.LENGTH_SHORT).show();
            }
        });
    }

    private void openContinuityPeerPicker() {
        ContinuityPeer cp = VmSessionService.ensureContinuityStarted(this);
        cp.announceNow();
        List<ContinuityPeer.PeerInfo> peers = cp.getPeers();
        if (peers.isEmpty()) {
            Toast.makeText(this, "Chưa thấy máy Mac/Linux/Windows/Android khác bật Omni-Cute cùng Wi-Fi", Toast.LENGTH_LONG).show();
            return;
        }
        String[] labels = new String[peers.size()];
        for (int i = 0; i < peers.size(); i++) {
            ContinuityPeer.PeerInfo p = peers.get(i);
            labels[i] = p.name + " (" + p.os + " • " + p.ip + ")";
        }
        new AlertDialog.Builder(this)
                .setTitle("Gửi tệp qua Continuity LAN")
                .setItems(labels, (d, idx) -> {
                    pendingContinuityPeer = peers.get(idx);
                    launchDocumentPicker(REQ_PICK_CONTINUITY_FILE, "*/*");
                })
                .setNegativeButton("Đóng", null)
                .show();
    }

    private void openAppManagerDialog() {
        final AdbTcpClient adb = currentAdb();
        if (adb == null) return;
        Toast.makeText(this, "Đang tải danh sách ứng dụng VM...", Toast.LENGTH_SHORT).show();
        bgPool.execute(() -> {
            try {
                String raw = adb.execShellCommand("pm list packages -3", 5000L);
                java.util.ArrayList<String> pkgs = new java.util.ArrayList<>();
                for (String line : raw.split("\n")) {
                    String t = line.trim();
                    if (t.startsWith("package:")) {
                        pkgs.add(t.substring("package:".length()).trim());
                    }
                }
                java.util.Collections.sort(pkgs);
                mainHandler.post(() -> {
                    if (pkgs.isEmpty()) {
                        Toast.makeText(this, "Không thấy ứng dụng người dùng nào trên VM", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    String[] labels = new String[pkgs.size()];
                    for (int i = 0; i < pkgs.size(); i++) {
                        String pkg = pkgs.get(i);
                        int dot = pkg.lastIndexOf('.');
                        String shortName = (dot >= 0 && dot + 1 < pkg.length()) ? pkg.substring(dot + 1) : pkg;
                        labels[i] = shortName + "  (" + pkg + ")";
                    }
                    new AlertDialog.Builder(this)
                            .setTitle("Ứng dụng trên " + deviceName + " (" + pkgs.size() + ")")
                            .setItems(labels, (dlg, idx) -> showSingleAppActions(pkgs.get(idx)))
                            .setNegativeButton("Đóng", null)
                            .show();
                });
            } catch (Throwable t) {
                mainHandler.post(() -> Toast.makeText(this, "Lỗi tải app: " + t.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    private void showSingleAppActions(String pkg) {
        List<UiIcons.IconChoice> actions = new java.util.ArrayList<>();
        actions.add(new UiIcons.IconChoice("Mở ứng dụng", R.drawable.ic_ui_rocket, 0xFF38BDF8));
        actions.add(new UiIcons.IconChoice("Mở trên Virtual Display (v7)", R.drawable.ic_ui_monitor, 0xFF2DD4BF));
        actions.add(new UiIcons.IconChoice("Buộc dừng", R.drawable.ic_ui_square, 0xFFF59E0B));
        actions.add(new UiIcons.IconChoice("Gỡ cài đặt", R.drawable.ic_ui_trash_2, 0xFFF87171));
        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(pkg)
                .setAdapter(UiIcons.makeDialogAdapter(this, actions), (dlg, idx) -> {
                    if (idx == 1) {
                        launchVirtualDisplayForPackage(pkg);
                        return;
                    }
                    final AdbTcpClient adb = currentAdb();
                    if (adb == null) return;
                    if (idx == 0) {
                        bgPool.execute(() -> {
                            try {
                                adb.execShellCommand("monkey -p '" + VmSessionService.safeShellArg(pkg) + "' -c android.intent.category.LAUNCHER 1", 4000L);
                            } catch (Throwable ignored) {}
                        });
                    } else if (idx == 2) {
                        bgPool.execute(() -> {
                            try {
                                adb.execShellCommand("am force-stop '" + VmSessionService.safeShellArg(pkg) + "'", 4000L);
                                mainHandler.post(() -> Toast.makeText(this, "Đã dừng " + pkg, Toast.LENGTH_SHORT).show());
                            } catch (Throwable ignored) {}
                        });
                    } else if (idx == 3) {
                        new AlertDialog.Builder(this)
                                .setTitle("Gỡ cài đặt " + pkg + "?")
                                .setPositiveButton("Gỡ", (d2, w2) -> bgPool.execute(() -> {
                                    try {
                                        String res = adb.execShellCommand("pm uninstall '" + VmSessionService.safeShellArg(pkg) + "'", 15_000L);
                                        mainHandler.post(() -> Toast.makeText(this, pkg + ": " + res.trim(), Toast.LENGTH_SHORT).show());
                                    } catch (Throwable t) {
                                        mainHandler.post(() -> Toast.makeText(this, "Lỗi gỡ: " + t.getMessage(), Toast.LENGTH_SHORT).show());
                                    }
                                }))
                                .setNegativeButton("Hủy", null)
                                .show();
                    }
                })
                .show();
    }

    private void launchDocumentPicker(int reqCode, String mime) {
        Intent it = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        it.addCategory(Intent.CATEGORY_OPENABLE);
        it.setType(mime);
        startActivityForResult(it, reqCode);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (resultCode != RESULT_OK || data == null || data.getData() == null) return;
        Uri uri = data.getData();
        if (requestCode == REQ_PICK_APK && boundService != null) {
            boundService.pushUriToVm(uri, true);
        } else if (requestCode == REQ_PICK_FILE && boundService != null) {
            boundService.pushUriToVm(uri, false);
        } else if (requestCode == REQ_PICK_CONTINUITY_FILE && pendingContinuityPeer != null) {
            final ContinuityPeer.PeerInfo peer = pendingContinuityPeer;
            pendingContinuityPeer = null;
            sendUriToContinuityPeer(peer, uri);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_PERM_RECORD_AUDIO) {
            if (boundService != null) {
                boundService.notifyMicPermissionChanged();
            }
            refreshAudioAndOrientControls();
        } else if (requestCode == REQ_PERM_LOCATION) {
            boolean granted = false;
            if (grantResults != null) {
                for (int r : grantResults) {
                    if (r == PackageManager.PERMISSION_GRANTED) {
                        granted = true;
                        break;
                    }
                }
            }
            gpsForwardEnabled = granted;
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.gpsForwardEnabled = granted;
            saveCurrentPrefs(p);
            if (boundService != null) {
                if (granted) {
                    boundService.setGpsForwardEnabled(true);
                    Toast.makeText(this, "Đã bật Forward GPS sang " + deviceName, Toast.LENGTH_SHORT).show();
                } else {
                    boundService.setGpsForwardEnabled(false);
                    Toast.makeText(this, "Chưa được cấp quyền vị trí để Forward GPS", Toast.LENGTH_SHORT).show();
                }
            }
            refreshAudioAndOrientControls();
        }
    }

    private void sendUriToContinuityPeer(ContinuityPeer.PeerInfo peer, Uri uri) {
        Toast.makeText(this, "Đang gửi tệp tới " + peer.name + "...", Toast.LENGTH_SHORT).show();
        bgPool.execute(() -> {
            try {
                ContinuityPeer cp = VmSessionService.ensureContinuityStarted(this);
                String name = VmSessionService.queryDisplayName(this, uri);
                long size = VmSessionService.queryFileSize(this, uri);
                if (size >= 0) {
                    try (InputStream in = getContentResolver().openInputStream(uri)) {
                        if (in == null) throw new IllegalStateException("Không mở được tệp");
                        cp.sendFile(peer.ip, peer.tcpPort, name, size, in);
                    }
                } else {
                    byte[] bytes = VmSessionService.readUriBytes(this, uri);
                    cp.sendFile(peer.ip, peer.tcpPort, name, bytes.length, new ByteArrayInputStream(bytes));
                }
                mainHandler.post(() -> Toast.makeText(this, "Đã gửi " + name + " -> " + peer.name, Toast.LENGTH_LONG).show());
            } catch (Throwable t) {
                mainHandler.post(() -> Toast.makeText(this, "Lỗi Continuity: " + t.getMessage(), Toast.LENGTH_LONG).show());
            }
        });
    }

    private void confirmRebootVm() {
        new AlertDialog.Builder(this)
                .setTitle("Khởi động lại " + deviceName + "?")
                .setMessage("Kết nối hiện tại sẽ ngắt tạm thời và tự khôi phục ADB Wi-Fi sau khi máy bật lại.")
                .setPositiveButton("Khởi động lại", (dlg, w) -> {
                    final AdbTcpClient adb = currentAdb();
                    if (adb != null) {
                        bgPool.execute(() -> {
                            try {
                                adb.execShellCommand("svc power reboot || reboot", 3000L);
                            } catch (Throwable ignored) {}
                        });
                    }
                    if (boundService != null) boundService.disconnectAndStop();
                    finish();
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void toggleImeBar() {
        boolean show = (imeBar.getVisibility() != View.VISIBLE);
        imeBar.setVisibility(show ? View.VISIBLE : View.GONE);
        InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        if (show) {
            imeInput.requestFocus();
            if (imm != null) imm.showSoftInput(imeInput, InputMethodManager.SHOW_IMPLICIT);
        } else {
            if (imm != null) imm.hideSoftInputFromWindow(imeInput.getWindowToken(), 0);
            applyImmersiveFlags();
        }
    }

    private void toggleImeLiveCommit() {
        imeLiveCommit = !imeLiveCommit;
        if (imeLiveChip != null && imeLiveChip.getBackground() instanceof GradientDrawable) {
            ((GradientDrawable) imeLiveChip.getBackground()).setColor(imeLiveCommit ? 0xFF0F766E : 0xFF2B3245);
        }
        Toast.makeText(this, imeLiveCommit ? "Gửi tiếng Việt tức thì từng từ: Bật" : "Gửi thủ công khi bấm Gửi", Toast.LENGTH_SHORT).show();
    }

    private static boolean isSentencePunct(char c) {
        return c == '.' || c == ',' || c == '!' || c == '?' || c == ';' || c == ':' || c == '\n';
    }

    private void sendImeText() {
        String txt = imeInput.getText().toString();
        if (txt.isEmpty()) return;
        ControlClient cc = currentControl();
        if (cc != null) {
            cc.sendCommitText(txt);
            imeBar.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
            isClearingIme = true;
            imeInput.setText("");
            isClearingIme = false;
        }
    }

    private void pasteFromPhoneClipboard() {
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm == null || !cm.hasPrimaryClip()) {
            Toast.makeText(this, "Clipboard máy này đang trống", Toast.LENGTH_SHORT).show();
            return;
        }
        ClipData clip = cm.getPrimaryClip();
        if (clip != null && clip.getItemCount() > 0) {
            CharSequence cs = clip.getItemAt(0).coerceToText(this);
            ControlClient cc = currentControl();
            if (cs != null && cs.length() > 0 && cc != null) {
                cc.sendCommitText(cs.toString());
                Toast.makeText(this, "Đã dán vào " + deviceName, Toast.LENGTH_SHORT).show();
            }
        }
    }

    private void copyFromPixel() {
        ControlClient cc = currentControl();
        if (cc != null) cc.sendCopySync();
    }

    private void togglePixelScreen() {
        pixelScreenOn = !pixelScreenOn;
        sheetScreenBtn.setText(pixelScreenOn ? "Màn máy gốc: Bật" : "Màn máy gốc: Tắt");
        ControlClient cc = currentControl();
        if (cc != null) cc.sendScreenPower(pixelScreenOn);
        closeVmSheet();
    }

    private void sendKey(int keyCode) {
        if (surfaceView != null) {
            surfaceView.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
        }
        ControlClient cc = currentControl();
        if (cc != null) cc.sendKeyTap(keyCode);
    }

    private int effectiveRotQuarter() {
        return (orientationMode == ControlClient.ORIENT_INDEPENDENT_REMOTE) ? remoteLocalRot : 0;
    }

    private void selectMediaAudioMode(int mode) {
        mediaAudioMode = mode;
        pushAudioConfig();
        refreshAudioAndOrientControls();
    }

    private void selectCallAudioMode(int mode) {
        callAudioMode = mode;
        pushAudioConfig();
        refreshAudioAndOrientControls();
    }

    private void commitAudioSyncOffset(int delayMs) {
        audioSyncDelayMs = Math.max(0, Math.min(150, delayMs));
        if (boundService != null) {
            boundService.updateAudioSyncOffset(audioSyncDelayMs);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.audioSyncDelayMs = audioSyncDelayMs;
            saveCurrentPrefs(p);
        }
        refreshAudioAndOrientControls();
    }

    private void toggleMicUplink() {
        micUplinkEnabled = !micUplinkEnabled;
        if (micUplinkEnabled && checkSelfPermission("android.permission.RECORD_AUDIO") != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{"android.permission.RECORD_AUDIO"}, REQ_PERM_RECORD_AUDIO);
        }
        pushAudioConfig();
        refreshAudioAndOrientControls();
    }

    private void togglePreferBtHfp() {
        preferBtHfp = !preferBtHfp;
        pushAudioConfig();
        refreshAudioAndOrientControls();
    }

    private void toggleMuteSystemAudioOnSource() {
        keepSystemAudioOnSource = !keepSystemAudioOnSource;
        pushAudioConfig();
        refreshAudioAndOrientControls();
    }

    private void toggleGpsForward() {
        if (watchOnlyMulticast) {
            Toast.makeText(this, "Chế độ Xem Multicast không hỗ trợ Forward GPS", Toast.LENGTH_SHORT).show();
            return;
        }
        boolean next = !gpsForwardEnabled;
        if (next) {
            boolean fine = checkSelfPermission("android.permission.ACCESS_FINE_LOCATION") == PackageManager.PERMISSION_GRANTED;
            boolean coarse = checkSelfPermission("android.permission.ACCESS_COARSE_LOCATION") == PackageManager.PERMISSION_GRANTED;
            if (!fine && !coarse) {
                requestPermissions(
                        new String[]{"android.permission.ACCESS_FINE_LOCATION", "android.permission.ACCESS_COARSE_LOCATION"},
                        REQ_PERM_LOCATION
                );
                return;
            }
        }
        gpsForwardEnabled = next;
        if (boundService != null) {
            boundService.setGpsForwardEnabled(gpsForwardEnabled);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.gpsForwardEnabled = gpsForwardEnabled;
            saveCurrentPrefs(p);
        }
        Toast.makeText(this, gpsForwardEnabled ? ("Đã bật Forward GPS sang " + deviceName) : "Đã tắt Forward GPS", Toast.LENGTH_SHORT).show();
        refreshAudioAndOrientControls();
    }

    private void toggleFollowHandOrient() {
        followHandOrient = !followHandOrient;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.followHandOrient = followHandOrient;
        saveCurrentPrefs(p);
        updateOrientationListenerState();
        refreshAudioAndOrientControls();
    }

    private void toggleAutoCopyOtp() {
        autoCopyOtp = !autoCopyOtp;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.autoCopyOtp = autoCopyOtp;
        saveCurrentPrefs(p);
        Toast.makeText(this, autoCopyOtp ? "Tự động copy OTP khi có thông báo: Bật" : "Đã tắt tự động copy OTP", Toast.LENGTH_SHORT).show();
        refreshAudioAndOrientControls();
    }

    private void initOrientationListener() {
        orientationListener = new OrientationEventListener(this) {
            @Override
            public void onOrientationChanged(int orientation) {
                if (orientation == ORIENTATION_UNKNOWN || !followHandOrient || watchOnlyMulticast) return;
                int mapped = -1;
                if (orientation >= 330 || orientation < 30) {
                    mapped = ControlClient.ORIENT_FORCE_PORTRAIT;
                } else if (orientation >= 60 && orientation < 120) {
                    mapped = ControlClient.ORIENT_FORCE_REV_LANDSCAPE;
                } else if (orientation >= 150 && orientation < 210) {
                    mapped = ControlClient.ORIENT_FORCE_REV_PORTRAIT;
                } else if (orientation >= 240 && orientation < 300) {
                    mapped = ControlClient.ORIENT_FORCE_LANDSCAPE;
                }
                if (mapped < 0 || mapped == orientationMode) {
                    candidateHandOrient = -1;
                    return;
                }
                long now = System.currentTimeMillis();
                if (mapped != candidateHandOrient) {
                    candidateHandOrient = mapped;
                    candidateHandSinceMs = now;
                } else if (now - candidateHandSinceMs >= 450L) {
                    candidateHandOrient = -1;
                    selectOrientationMode(mapped);
                }
            }
        };
        updateOrientationListenerState();
    }

    private void updateOrientationListenerState() {
        if (orientationListener == null) return;
        if (followHandOrient && !watchOnlyMulticast && orientationListener.canDetectOrientation()) {
            orientationListener.enable();
        } else {
            orientationListener.disable();
        }
    }

    private void pushAudioConfig() {
        if (boundService != null) {
            boundService.updateAudioConfig(
                    mediaAudioMode, callAudioMode, audioSyncDelayMs,
                    micUplinkEnabled, preferBtHfp, keepSystemAudioOnSource
            );
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.mediaAudioMode = mediaAudioMode;
            p.callAudioMode = callAudioMode;
            p.audioSyncDelayMs = audioSyncDelayMs;
            p.micUplinkEnabled = micUplinkEnabled;
            p.preferBtHfp = preferBtHfp;
            p.keepSystemAudioOnSource = keepSystemAudioOnSource;
            saveCurrentPrefs(p);
        }
    }

    private void selectOrientationMode(int mode) {
        orientationMode = mode;
        applySurfaceRotationAndPushOrientation();
        refreshAudioAndOrientControls();
    }

    private void stepLocalRotation(int delta) {
        orientationMode = ControlClient.ORIENT_INDEPENDENT_REMOTE;
        remoteLocalRot = ((remoteLocalRot + delta) % 4 + 4) % 4;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.remoteLocalRot = remoteLocalRot;
        saveCurrentPrefs(p);
        applySurfaceRotationAndPushOrientation();
        refreshAudioAndOrientControls();
    }

    private void resetLocalRotation() {
        orientationMode = ControlClient.ORIENT_INDEPENDENT_REMOTE;
        remoteLocalRot = 0;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.remoteLocalRot = 0;
        saveCurrentPrefs(p);
        applySurfaceRotationAndPushOrientation();
        refreshAudioAndOrientControls();
    }

    private void selectFoldLock(int lockMode) {
        lockFoldRotation = lockMode;
        DeviceStore.Prefs p = loadCurrentPrefs();
        p.lockFoldRotation = lockMode;
        saveCurrentPrefs(p);
        applyFoldOrientationLock();
        refreshAudioAndOrientControls();
    }

    private void toggleForceIgnoreApp() {
        forceIgnoreAppOrient = !forceIgnoreAppOrient;
        applySurfaceRotationAndPushOrientation();
        refreshAudioAndOrientControls();
    }

    private void applySurfaceRotationAndPushOrientation() {
        if (surfaceView != null) {
            surfaceView.setRotQuarter(effectiveRotQuarter());
        }
        if (boundService != null) {
            boundService.updateOrientationMode(orientationMode, forceIgnoreAppOrient);
        } else {
            DeviceStore.Prefs p = loadCurrentPrefs();
            p.orientationMode = orientationMode;
            p.forceIgnoreAppOrient = forceIgnoreAppOrient;
            saveCurrentPrefs(p);
        }
    }

    private void applyFoldOrientationLock() {
        int req;
        switch (lockFoldRotation) {
            case 1:
                req = ActivityInfo.SCREEN_ORIENTATION_LOCKED;
                break;
            case 2:
                req = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT;
                break;
            case 3:
                req = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE;
                break;
            case 0:
            default:
                req = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED;
                break;
        }
        setRequestedOrientation(req);
    }

    private void refreshAudioAndOrientControls() {
        if (mediaModeBtns[0] == null) return;
        for (int i = 0; i < 3; i++) {
            setButtonFill(mediaModeBtns[i], mediaAudioMode == i ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            setButtonFill(callModeBtns[i], callAudioMode == i ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (audioSyncLabel != null) {
            audioSyncLabel.setText("Thanh kéo Sync (đồng bộ 2 loa): " + audioSyncDelayMs + " ms");
        }
        if (audioSyncSeekBar != null && audioSyncSeekBar.getProgress() != audioSyncDelayMs) {
            audioSyncSeekBar.setProgress(audioSyncDelayMs);
        }
        if (micUplinkBtn != null) {
            micUplinkBtn.setText(micUplinkEnabled ? "Mic Uplink: Bật" : "Mic Uplink: Tắt");
            setButtonFill(micUplinkBtn, micUplinkEnabled ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (btHfpBtn != null) {
            btHfpBtn.setText(preferBtHfp ? "BT HFP: Bật" : "BT HFP: Tắt");
            setButtonFill(btHfpBtn, preferBtHfp ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (muteSysAudioBtn != null) {
            boolean muteSys = !keepSystemAudioOnSource;
            muteSysAudioBtn.setText(muteSys
                    ? "Tắt tiếng hệ thống máy gốc (REMOTE_ONLY): Bật"
                    : "Tắt tiếng hệ thống máy gốc (REMOTE_ONLY): Tắt");
            UiIcons.applyStartIcon(muteSysAudioBtn,
                    muteSys ? R.drawable.ic_ui_volume_x : R.drawable.ic_ui_bell, 15, Color.WHITE);
            setButtonFill(muteSysAudioBtn, muteSys ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (gpsForwardBtn != null) {
            gpsForwardBtn.setText(gpsForwardEnabled ? "Forward GPS từ máy này: Bật" : "Forward GPS từ máy này: Tắt");
            setButtonFill(gpsForwardBtn, gpsForwardEnabled ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (followHandBtn != null) {
            followHandBtn.setText(followHandOrient ? "Xoay theo tay cầm: Bật" : "Xoay theo tay cầm: Tắt");
            setButtonFill(followHandBtn, followHandOrient ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (autoOtpBtn != null) {
            autoOtpBtn.setText(autoCopyOtp ? "Tự động copy OTP: Bật" : "Tự động copy OTP: Tắt");
            setButtonFill(autoOtpBtn, autoCopyOtp ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        if (audioStatusLabel != null) {
            ControlClient.AudioStatus st = lastAudioStatus;
            if (st == null) {
                audioStatusLabel.setText("Trạng thái Audio: Chưa kết nối / Nguồn: Máy gốc");
                audioStatusLabel.setTextColor(0xFFCBD5E1);
            } else {
                String backendName = formatBackendName(st.backend);
                String micDesc = formatMicState(st.micState);
                String callTag = st.inCall ? "Đang gọi • " : "";
                StringBuilder sb = new StringBuilder();
                sb.append(callTag).append("Backend: ").append(backendName)
                        .append(" • Sync: ").append(st.syncDelayMs).append("ms\n")
                        .append(micDesc);
                if (st.feedbackTripped) {
                    sb.append("\nFeedback Guard: ĐÃ NGẮT loa máy gốc chống hú!");
                    audioStatusLabel.setTextColor(0xFFFCA5A5);
                } else if (st.micState == ControlClient.MIC_NONROOT_USE_BT_HFP) {
                    audioStatusLabel.setTextColor(0xFFFCD34D);
                } else {
                    audioStatusLabel.setTextColor(0xFFCBD5E1);
                }
                audioStatusLabel.setText(sb.toString());
            }
        }
        for (int i = 0; i < 6; i++) {
            if (orientModeBtns[i] != null) {
                setButtonFill(orientModeBtns[i], orientationMode == i ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            }
        }
        if (localRotResetBtn != null) {
            boolean indep = (orientationMode == ControlClient.ORIENT_INDEPENDENT_REMOTE);
            localRotResetBtn.setText("Góc máy này: " + (remoteLocalRot * 90) + "°");
            setButtonFill(localRotResetBtn, indep ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
        }
        for (int i = 0; i < 4; i++) {
            if (foldLockBtns[i] != null) {
                setButtonFill(foldLockBtns[i], lockFoldRotation == i ? COLOR_ACTIVE_BTN : COLOR_IDLE_BTN);
            }
        }
        if (forceIgnoreAppBtn != null) {
            forceIgnoreAppBtn.setText(forceIgnoreAppOrient ? "Ép app cứng đầu: Bật" : "Ép app cứng đầu: Tắt");
            setButtonFill(forceIgnoreAppBtn, forceIgnoreAppOrient ? COLOR_WARN_BTN : COLOR_IDLE_BTN);
        }
    }

    private static String formatBackendName(int backend) {
        switch (backend) {
            case ControlClient.BACKEND_REMOTE_SUBMIX:
                return "RemoteSubmix";
            case ControlClient.BACKEND_AUDIO_POLICY_DUP:
                return "AudioPolicy Dup";
            case ControlClient.BACKEND_VOICE_DOWNLINK:
                return "Voice Downlink";
            case ControlClient.BACKEND_VOICE_CALL:
                return "Voice Call";
            case ControlClient.BACKEND_NONE:
            default:
                return "Chờ nguồn";
        }
    }

    private static String formatMicState(int micState) {
        switch (micState) {
            case ControlClient.MIC_SOFTWARE_INJECTOR:
                return "Mic: Software Injector (Sẵn sàng)";
            case ControlClient.MIC_BT_HFP_ACTIVE:
                return "Mic: Bluetooth HFP đang hoạt động";
            case ControlClient.MIC_NONROOT_USE_BT_HFP:
                return "Android 12+ non-root: Kết nối BT HFP vào máy nguồn để dùng mic";
            case ControlClient.MIC_OFF:
            default:
                return "Mic: Tắt";
        }
    }

    private static void setButtonFill(Button btn, int color) {
        if (btn == null) return;
        if (btn.getBackground() instanceof GradientDrawable) {
            ((GradientDrawable) btn.getBackground()).setColor(color);
        } else {
            btn.setBackgroundColor(color);
        }
    }

    private TextView makeSubLabel(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(0xFFCBD5E1);
        tv.setTextSize(11.5f);
        tv.setPadding(0, dp(2), 0, dp(4));
        return tv;
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (sheetOverlay != null && sheetOverlay.getVisibility() == View.VISIBLE) {
            closeVmSheet();
            return;
        }
        if (imeBar.getVisibility() == View.VISIBLE) {
            toggleImeBar();
            return;
        }
        if (overlayLayout.getVisibility() == View.VISIBLE || currentControl() == null) {
            super.onBackPressed();
            return;
        }
        sendKey(KeyEvent.KEYCODE_BACK);
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        mainHandler.removeCallbacksAndMessages(null);
        bgPool.shutdownNow();
    }

    private TextView makeSectionTitle(String title) {
        return makeSectionTitle(title, 0);
    }

    private TextView makeSectionTitle(String title, int iconRes) {
        TextView tv = new TextView(this);
        tv.setText(title);
        tv.setTextColor(0xFF94A3B8);
        tv.setTextSize(12);
        tv.setGravity(Gravity.CENTER_VERTICAL);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding(0, dp(10), 0, dp(6));
        if (iconRes != 0) {
            UiIcons.applyStartIcon(tv, iconRes, 14, 0xFF94A3B8);
        }
        return tv;
    }

    private LinearLayout makeButtonRow(Button... buttons) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams lpRow = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpRow.bottomMargin = dp(6);
        row.setLayoutParams(lpRow);
        for (int i = 0; i < buttons.length; i++) {
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, dp(38), 1.0f);
            if (i + 1 < buttons.length) lp.rightMargin = dp(6);
            row.addView(buttons[i], lp);
        }
        return row;
    }

    private Button makeSheetButton(String label, int bgColor, View.OnClickListener listener) {
        return makeSheetButton(label, 0, bgColor, listener);
    }

    private Button makeSheetButton(String label, int iconRes, int bgColor, View.OnClickListener listener) {
        Button b = new Button(this);
        b.setAllCaps(false);
        b.setText(label);
        b.setTextColor(Color.WHITE);
        b.setTextSize(12);
        b.setSingleLine(true);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setPadding(dp(8), 0, dp(8), 0);
        if (iconRes != 0) {
            UiIcons.applyStartIcon(b, iconRes, 14, Color.WHITE);
        }
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(bgColor);
        gd.setCornerRadius(dp(9));
        b.setBackground(gd);
        b.setHapticFeedbackEnabled(true);
        b.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
            if (listener != null) listener.onClick(v);
        });
        return b;
    }

    private TextView makeActionChip(String label, int iconRes, int bgColor, View.OnClickListener listener) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextColor(Color.WHITE);
        tv.setTextSize(12.5f);
        tv.setGravity(Gravity.CENTER);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding(dp(10), dp(6), dp(10), dp(6));
        if (iconRes != 0) {
            UiIcons.applyStartIcon(tv, iconRes, 15, Color.WHITE);
        }
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(bgColor);
        gd.setCornerRadius(dp(8));
        tv.setBackground(gd);
        tv.setHapticFeedbackEnabled(true);
        tv.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
            if (listener != null) listener.onClick(v);
        });
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.leftMargin = dp(6);
        tv.setLayoutParams(lp);
        return tv;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
