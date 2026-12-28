package local.mike.pixel3controller;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.security.SecureRandom;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Date;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.EncodeHintType;
import com.google.zxing.common.BitMatrix;
import com.google.zxing.qrcode.QRCodeWriter;

import local.mike.pixel3controller.agent.AdbAutoEnabler;
import local.mike.pixel3controller.agent.AgentDaemonService;
import local.mike.pixel3controller.agent.AgentDashboardController;
import local.mike.pixel3controller.agent.AgentModePrefs;
import local.mike.pixel3controller.agent.AppliancePrefs;
import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbPairingClient;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.ApplianceProtocol;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.LanRelayClient;
import local.mike.pixel3controller.core.MdnsUnicastProbe;
import local.mike.pixel3controller.core.OmniPairCode;
import local.mike.pixel3controller.core.QrCodeEncoder;

/**
 * Mac-inspired responsive Dashboard supporting Fold/Unfold screens, VPN-bypass Wi-Fi
 * reachability probing, mDNS discovery, and pinned Home-Screen VM shortcuts.
 */
public final class MainActivity extends Activity {
    public static final String EXTRA_AUTO_LAUNCH_IP = "auto_launch_ip";
    public static final String EXTRA_AUTO_LAUNCH_PORT = "auto_launch_port";
    public static final String EXTRA_AUTO_LAUNCH_NAME = "auto_launch_name";
    public static final String EXTRA_OPEN_TAB = "open_tab";

    private static final int BG_ROOT = 0xFF0F1117;
    private static final int BG_CARD = 0xFF1A1E29;
    private static final int BG_SUBCARD = 0xFF141822;
    private static final int ACCENT_BLUE = 0xFF3B82F6;
    private static final int ACCENT_SLATE = 0xFF2B3245;
    private static final int COLOR_ONLINE = 0xFF22C55E;
    private static final int COLOR_RELAY = 0xFF38BDF8;
    private static final int COLOR_OFFLINE = 0xFF64748B;
    private static final int COLOR_WARN = 0xFFF59E0B;
    private static final int TEXT_PRIMARY = 0xFFF8FAFC;
    private static final int TEXT_SECONDARY = 0xFF94A3B8;

    private static final class MaxWidthLinearLayout extends LinearLayout {
        private final int maxWidthPx;

        MaxWidthLinearLayout(android.content.Context ctx, int maxWidthPx) {
            super(ctx);
            this.maxWidthPx = maxWidthPx;
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int widthSize = MeasureSpec.getSize(widthMeasureSpec);
            int widthMode = MeasureSpec.getMode(widthMeasureSpec);
            if (maxWidthPx > 0 && (widthSize > maxWidthPx || widthMode == MeasureSpec.UNSPECIFIED)) {
                int capped = (widthMode == MeasureSpec.UNSPECIFIED) ? maxWidthPx : Math.min(widthSize, maxWidthPx);
                int newMode = (widthMode == MeasureSpec.UNSPECIFIED) ? MeasureSpec.AT_MOST : widthMode;
                widthMeasureSpec = MeasureSpec.makeMeasureSpec(capped, newMode);
            }
            super.onMeasure(widthMeasureSpec, heightMeasureSpec);
        }
    }

    private static final class Api30Insets {
        static int[] systemAndCutout(WindowInsets insets) {
            Insets ins = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            return new int[]{ins.left, ins.top, ins.right, ins.bottom};
        }
    }

    private static final class Api33Perms {
        static void requestNotifications(Activity act) {
            List<String> perms = new ArrayList<>();
            if (act.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
                perms.add("android.permission.POST_NOTIFICATIONS");
            }
            if (act.checkSelfPermission("android.permission.NEARBY_WIFI_DEVICES") != PackageManager.PERMISSION_GRANTED) {
                perms.add("android.permission.NEARBY_WIFI_DEVICES");
            }
            if (!perms.isEmpty()) {
                act.requestPermissions(perms.toArray(new String[0]), 9001);
            }
        }
    }

    private static final int REQ_PICK_CONTINUITY_FILE = 3001;
    private static final int REQ_SCAN_QR = 3002;
    private volatile long lastFullSubnetScanMs = 0L;

    private DeviceStore store;
    private WifiNetworkHelper wifiHelper;
    private ContinuityPeer continuity;
    private LanScanner.MdnsSession mdnsSession;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService bgPool = Executors.newCachedThreadPool();

    private TextView subtitleLabel;
    private TextView vpnBadgeLabel;
    private LinearLayout activeVmCard;
    private TextView activeVmLabel;
    private ImageButton refreshBtn;
    private LinearLayout deviceListContainer;
    private LinearLayout continuityPeersContainer;
    private CheckBox autoFitCheck;
    private CheckBox screenOffCheck;
    private CheckBox autoClipCheck;
    private CheckBox rsFecCheck;
    private CheckBox vrrCheck;
    private Button codecPrefBtn;
    private Button qualityBtn;
    private Button p2pRelayBtn;
    private TextView mcastSummaryLabel;
    private TextView footerStatusLabel;
    private ContinuityPeer.PeerInfo pendingContinuityPeer;

    private Button tabControllerBtn;
    private Button tabAiBtn;
    private Button tabAgentBtn;
    private LinearLayout controllerTabContainer;
    private LinearLayout aiTabContainer;
    private LinearLayout agentTabContainer;
    private AiAgentDashboardController aiAgentDashboard;
    private AgentDashboardController agentDashboard;
    private BluetoothHidController btHid;
    private int activeTabIndex = 0;

    private final VmSessionService.ContinuityUiListener continuityListener = peers -> {
        boolean foundAgent = false;
        if (peers != null && store != null) {
            for (ContinuityPeer.PeerInfo p : peers) {
                if (p.isAgent()) {
                    store.upsertDiscoveredPeerDevice(p);
                    foundAgent = true;
                }
            }
        }
        if (aiAgentDashboard != null) {
            aiAgentDashboard.updateDiscoveredPeers(peers);
        }
        renderContinuityPeers(peers);
        if (foundAgent) {
            refreshAllDevices(false);
        }
    };

    private static final class DiscoveredV2Agent {
        final String host;
        final int port;
        final String relayName;
        final LanRelayClient.RelayAgentInfo agent;

        DiscoveredV2Agent(String host, int port, String relayName, LanRelayClient.RelayAgentInfo agent) {
            this.host = host;
            this.port = port;
            this.relayName = relayName;
            this.agent = agent;
        }
    }

    private static final class CachedProbeState {
        final boolean online;
        final boolean vpnBlockedLan;
        final boolean meshReturnBlocked;
        final String relayHost;
        final int relayPort;
        final String relayName;
        final boolean testedWithRelay;

        CachedProbeState(
                boolean online,
                boolean vpnBlockedLan,
                boolean meshReturnBlocked,
                String relayHost,
                int relayPort,
                String relayName,
                boolean testedWithRelay
        ) {
            this.online = online;
            this.vpnBlockedLan = vpnBlockedLan;
            this.meshReturnBlocked = meshReturnBlocked;
            this.relayHost = (relayHost != null) ? relayHost : "";
            this.relayPort = Math.max(0, relayPort);
            this.relayName = (relayName != null) ? relayName : "";
            this.testedWithRelay = testedWithRelay;
        }
    }

    private final ConcurrentHashMap<String, Integer> consecutiveProbeFails = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, Long> nextProbeAllowedMs = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, CachedProbeState> cachedProbeStates = new ConcurrentHashMap<>();

    private volatile boolean isProbing = false;
    private volatile boolean isSubnetScanning = false;

    private final Runnable autoRefreshRunnable = new Runnable() {
        @Override
        public void run() {
            refreshAllDevices(false);
            mainHandler.postDelayed(this, 4000L);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        store = new DeviceStore(this);
        wifiHelper = VmSessionService.getSharedWifiHelper(this);
        continuity = VmSessionService.ensureContinuityStarted(this);
        VmSessionService.ensureAwareClientStarted(this);

        if (Build.VERSION.SDK_INT >= 33) {
            Api33Perms.requestNotifications(this);
        }

        if (AgentModePrefs.isAgentModeEnabled(this)) {
            if (AdbAutoEnabler.hasWriteSecureSettings(this)) {
                AdbAutoEnabler.tryEnableIfWifi(this);
            }
            AdbAutoEnabler.scheduleAllJobs(this);
            AgentDaemonService.ensureStarted(this);
        }

        buildUI();
        int initialTab = (getIntent() != null && getIntent().hasExtra(EXTRA_OPEN_TAB))
                ? getIntent().getIntExtra(EXTRA_OPEN_TAB, 0)
                : AgentModePrefs.getSelectedMainTab(this);
        selectTab(initialTab, false);
        handleAutoLaunchIntent(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (intent != null && intent.hasExtra(EXTRA_OPEN_TAB)) {
            selectTab(intent.getIntExtra(EXTRA_OPEN_TAB, 0), true);
        }
        handleAutoLaunchIntent(intent);
    }

    private void handleAutoLaunchIntent(Intent it) {
        if (it == null) return;
        String ip = it.getStringExtra(EXTRA_AUTO_LAUNCH_IP);
        if (ip != null && !ip.isEmpty()) {
            int port = it.getIntExtra(EXTRA_AUTO_LAUNCH_PORT, 5555);
            String name = it.getStringExtra(EXTRA_AUTO_LAUNCH_NAME);
            it.removeExtra(EXTRA_AUTO_LAUNCH_IP);
            launchMirror(new DeviceStore.SavedDevice(ip + ":" + port, name != null ? name : "Thiết bị", ip, port, 0L));
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        continuity = VmSessionService.ensureContinuityStarted(this);
        VmSessionService.ensureAwareClientStarted(this);
        VmSessionService.addContinuityListener(continuityListener);
        continuity.announceNow();
        updateActiveVmBanner();

        if (mdnsSession == null) {
            java.util.List<String> mdnsHints = new java.util.ArrayList<>();
            for (DeviceStore.SavedDevice saved : store.loadDevices()) {
                if (saved.ip != null && !saved.ip.isEmpty()
                        && !DeviceStore.isSyntheticAgentIp(saved.ip)
                        && !mdnsHints.contains(saved.ip)) {
                    mdnsHints.add(saved.ip);
                }
            }
            if (continuity != null) {
                for (ContinuityPeer.PeerInfo p : continuity.getPeers()) {
                    if (p.ip != null && !p.ip.isEmpty() && !mdnsHints.contains(p.ip)) {
                        mdnsHints.add(p.ip);
                    }
                }
            }
            mdnsSession = LanScanner.startMdnsDiscovery(this, wifiHelper, mdnsHints, (name, host, port) -> {
                String selfIp = wifiHelper != null ? wifiHelper.getLocalWlanIp() : "";
                if (host != null && !host.isEmpty()
                        && (host.equals(selfIp) || host.equals(LanScanner.localIPv4ForTarget(host)))) {
                    return;
                }
                final String friendlyName = resolveMdnsFriendlyName(name, host);
                if (continuity != null && host != null) continuity.addHintIp(host);
                if (port == 5555) {
                    store.upsertDevice(friendlyName, host, 5555);
                    mainHandler.post(() -> refreshAllDevices(false));
                } else if (host != null && !host.isEmpty()) {
                    bgPool.execute(() -> {
                        if (LanScanner.probeTcpPort(host, 5555, 1200, wifiHelper)) {
                            store.upsertDevice(friendlyName, host, 5555);
                            mainHandler.post(() -> refreshAllDevices(false));
                        }
                    });
                }
            });
        }
        mainHandler.removeCallbacks(autoRefreshRunnable);
        mainHandler.post(autoRefreshRunnable);
        if (agentDashboard != null) {
            agentDashboard.onResume();
        }
        updateTabBarVisuals();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            VmSessionService svc = VmSessionService.getActiveInstance();
            if (svc != null && svc.isAutoClipboardEnabled()) {
                svc.syncHostClipboardNow();
            }
        }
    }

    private String resolveMdnsFriendlyName(String mdnsName, String host) {
        for (DeviceStore.SavedDevice existing : store.loadDevices()) {
            if (existing.ip.equals(host) && existing.name != null && !existing.name.isEmpty() && !existing.name.startsWith("Android (")) {
                return existing.name;
            }
        }
        if (mdnsName != null && !mdnsName.isEmpty() && !mdnsName.startsWith("adb-")) {
            return mdnsName;
        }
        return "Android (" + host + ")";
    }

    @Override
    protected void onPause() {
        super.onPause();
        VmSessionService.removeContinuityListener(continuityListener);
        mainHandler.removeCallbacks(autoRefreshRunnable);
        if (agentDashboard != null) {
            agentDashboard.onPause();
        }
        if (mdnsSession != null) {
            mdnsSession.stop();
            mdnsSession = null;
        }
    }

    @Override
    protected void onDestroy() {
        if (aiAgentDashboard != null) {
            aiAgentDashboard.onDestroy();
        }
        if (agentDashboard != null) {
            agentDashboard.onDestroy();
        }
        if (btHid != null) {
            btHid.disconnect();
            btHid = null;
        }
        super.onDestroy();
        mainHandler.removeCallbacksAndMessages(null);
        bgPool.shutdownNow();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (agentDashboard != null) {
            agentDashboard.onRequestPermissionsResult(requestCode);
        }
    }

    private void buildUI() {
        FrameLayout outer = new FrameLayout(this);
        outer.setBackgroundColor(BG_ROOT);
        outer.setFitsSystemWindows(false);
        outer.setOnApplyWindowInsetsListener((v, insets) -> {
            int l, t, r, b;
            if (Build.VERSION.SDK_INT >= 30) {
                int[] box = Api30Insets.systemAndCutout(insets);
                l = box[0];
                t = box[1];
                r = box[2];
                b = box[3];
            } else {
                l = getInsetsCompatLeft(insets);
                t = getInsetsCompatTop(insets);
                r = getInsetsCompatRight(insets);
                b = getInsetsCompatBottom(insets);
            }
            v.setPadding(l, t, r, b);
            return insets;
        });

        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);

        FrameLayout centerWrap = new FrameLayout(this);
        MaxWidthLinearLayout root = new MaxWidthLinearLayout(this, dp(600));
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(dp(18), dp(18), dp(18), dp(22));

        // Header row matching Mac dashboard
        LinearLayout headerRow = new LinearLayout(this);
        headerRow.setOrientation(LinearLayout.HORIZONTAL);
        headerRow.setGravity(Gravity.CENTER_VERTICAL);
        headerRow.setPadding(0, 0, 0, dp(10));

        LinearLayout titleCol = new LinearLayout(this);
        titleCol.setOrientation(LinearLayout.VERTICAL);

        TextView title = new TextView(this);
        title.setText("Omni-Cute");
        title.setTextColor(TEXT_PRIMARY);
        title.setTextSize(22);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        titleCol.addView(title);

        subtitleLabel = new TextView(this);
        subtitleLabel.setText("Đang kiểm tra thiết bị...");
        subtitleLabel.setTextColor(TEXT_SECONDARY);
        subtitleLabel.setTextSize(12.5f);
        subtitleLabel.setPadding(0, dp(2), 0, 0);
        titleCol.addView(subtitleLabel);

        headerRow.addView(titleCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button guideBtn = makePillButton("OEM", R.drawable.ic_ui_book_open, ACCENT_SLATE, TEXT_PRIMARY);
        guideBtn.setOnClickListener(v -> showOemGuideDialog());
        LinearLayout.LayoutParams lpGuide = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(38));
        lpGuide.rightMargin = dp(5);
        headerRow.addView(guideBtn, lpGuide);

        Button qrBtn = makePillButton("QR", R.drawable.ic_ui_qr_code, ACCENT_BLUE, TEXT_PRIMARY);
        qrBtn.setOnClickListener(v -> startActivityForResult(new Intent(this, QrScanActivity.class), REQ_SCAN_QR));
        LinearLayout.LayoutParams lpQr = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(38));
        lpQr.rightMargin = dp(5);
        headerRow.addView(qrBtn, lpQr);

        ImageButton addBtn = makeIconPillButton(R.drawable.ic_ui_plus, ACCENT_SLATE, TEXT_PRIMARY);
        addBtn.setContentDescription("Thêm IP thủ công");
        addBtn.setOnClickListener(v -> showAddDeviceDialog(null));
        LinearLayout.LayoutParams lpAdd = new LinearLayout.LayoutParams(dp(38), dp(38));
        lpAdd.rightMargin = dp(5);
        headerRow.addView(addBtn, lpAdd);

        refreshBtn = makeIconPillButton(R.drawable.ic_ui_refresh_cw, ACCENT_SLATE, TEXT_PRIMARY);
        refreshBtn.setContentDescription("Quét lại mạng");
        refreshBtn.setOnClickListener(v -> refreshAllDevices(true));
        headerRow.addView(refreshBtn, new LinearLayout.LayoutParams(dp(38), dp(38)));
        root.addView(headerRow);

        // Unified 2-tab pill switcher: Điều khiển vs Máy nguồn (Agent)
        LinearLayout tabBar = new LinearLayout(this);
        tabBar.setOrientation(LinearLayout.HORIZONTAL);
        tabBar.setPadding(dp(4), dp(4), dp(4), dp(4));
        GradientDrawable tabBarBg = new GradientDrawable();
        tabBarBg.setColor(BG_SUBCARD);
        tabBarBg.setCornerRadius(dp(12));
        tabBarBg.setStroke(dp(1), 0x22FFFFFF);
        tabBar.setBackground(tabBarBg);
        LinearLayout.LayoutParams lpTabBar = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpTabBar.bottomMargin = dp(10);

        tabControllerBtn = makePillButton("Điều khiển", R.drawable.ic_ui_smartphone, ACCENT_BLUE, TEXT_PRIMARY);
        tabControllerBtn.setOnClickListener(v -> selectTab(0, true));
        LinearLayout.LayoutParams lpTab0 = new LinearLayout.LayoutParams(0, dp(38), 1.0f);
        lpTab0.rightMargin = dp(3);
        tabBar.addView(tabControllerBtn, lpTab0);

        tabAiBtn = makePillButton("AI Agent", R.drawable.ic_ui_zap, 0x00000000, TEXT_SECONDARY);
        tabAiBtn.setOnClickListener(v -> selectTab(1, true));
        LinearLayout.LayoutParams lpTabAi = new LinearLayout.LayoutParams(0, dp(38), 1.0f);
        lpTabAi.leftMargin = dp(2);
        lpTabAi.rightMargin = dp(2);
        tabBar.addView(tabAiBtn, lpTabAi);

        tabAgentBtn = makePillButton("Máy nguồn", R.drawable.ic_ui_radio, 0x00000000, TEXT_SECONDARY);
        tabAgentBtn.setOnClickListener(v -> selectTab(2, true));
        LinearLayout.LayoutParams lpTab1 = new LinearLayout.LayoutParams(0, dp(38), 1.0f);
        lpTab1.leftMargin = dp(3);
        tabBar.addView(tabAgentBtn, lpTab1);
        root.addView(tabBar, lpTabBar);

        controllerTabContainer = new LinearLayout(this);
        controllerTabContainer.setOrientation(LinearLayout.VERTICAL);
        root.addView(controllerTabContainer, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        aiTabContainer = new LinearLayout(this);
        aiTabContainer.setOrientation(LinearLayout.VERTICAL);
        aiTabContainer.setVisibility(View.GONE);
        root.addView(aiTabContainer, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        agentTabContainer = new LinearLayout(this);
        agentTabContainer.setOrientation(LinearLayout.VERTICAL);
        agentTabContainer.setVisibility(View.GONE);
        root.addView(agentTabContainer, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Omni-Cute v8.0 feature strip
        TextView modeStrip = new TextView(this);
        modeStrip.setText("Omni-Cute v8.0 • All-in-One (Điều khiển + Máy nguồn Agent) • Native SPAKE2/TLS 1.3 + ORLY v2 + RS-FEC");
        modeStrip.setTextColor(0xFFBFDBFE);
        modeStrip.setTextSize(12);
        modeStrip.setGravity(Gravity.CENTER_VERTICAL);
        modeStrip.setPadding(dp(12), dp(8), dp(12), dp(8));
        UiIcons.applyStartIcon(modeStrip, R.drawable.ic_ui_zap, 15, 0xFF38BDF8);
        GradientDrawable stripBg = new GradientDrawable();
        stripBg.setColor(0x223B82F6);
        stripBg.setCornerRadius(dp(10));
        stripBg.setStroke(dp(1), 0x443B82F6);
        modeStrip.setBackground(stripBg);
        LinearLayout.LayoutParams lpStrip = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpStrip.bottomMargin = dp(10);
        controllerTabContainer.addView(modeStrip, lpStrip);

        vpnBadgeLabel = new TextView(this);
        vpnBadgeLabel.setText("VPN đang bật — đã tự định tuyến qua Wi-Fi");
        vpnBadgeLabel.setTextColor(COLOR_WARN);
        vpnBadgeLabel.setTextSize(12);
        vpnBadgeLabel.setGravity(Gravity.CENTER_VERTICAL);
        vpnBadgeLabel.setPadding(dp(10), dp(7), dp(10), dp(7));
        UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_shield, 15, COLOR_WARN);
        GradientDrawable vpnBg = new GradientDrawable();
        vpnBg.setColor(0x1AF59E0B);
        vpnBg.setCornerRadius(dp(10));
        vpnBg.setStroke(dp(1), 0x44F59E0B);
        vpnBadgeLabel.setBackground(vpnBg);
        vpnBadgeLabel.setVisibility(View.GONE);
        LinearLayout.LayoutParams lpVpn = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpVpn.bottomMargin = dp(10);
        controllerTabContainer.addView(vpnBadgeLabel, lpVpn);

        // Background VM Resume banner (shown whenever VmSessionService is active)
        activeVmCard = new LinearLayout(this);
        activeVmCard.setOrientation(LinearLayout.HORIZONTAL);
        activeVmCard.setGravity(Gravity.CENTER_VERTICAL);
        activeVmCard.setPadding(dp(12), dp(10), dp(12), dp(10));
        GradientDrawable activeBg = new GradientDrawable();
        activeBg.setColor(0x2222C55E);
        activeBg.setCornerRadius(dp(12));
        activeBg.setStroke(dp(1), 0x6622C55E);
        activeVmCard.setBackground(activeBg);
        activeVmCard.setVisibility(View.GONE);

        activeVmLabel = new TextView(this);
        activeVmLabel.setText("Máy ảo đang chạy nền — Chạm để quay lại ngay");
        activeVmLabel.setTextColor(0xFF86EFAC);
        activeVmLabel.setTextSize(12.5f);
        activeVmLabel.setGravity(Gravity.CENTER_VERTICAL);
        activeVmLabel.setTypeface(Typeface.DEFAULT_BOLD);
        UiIcons.applyStartIcon(activeVmLabel, R.drawable.ic_ui_zap, 15, 0xFF86EFAC);
        activeVmLabel.setOnClickListener(v -> {
            VmSessionService svc = VmSessionService.getActiveInstance();
            if (svc == null) return;
            if (svc.isWatchOnlyMulticast()) {
                launchMulticastWatch(svc.getMcastGroup(), svc.getMcastVideoPort(), svc.getMcastAudioPort());
            } else if (!svc.getTargetIp().isEmpty() || !svc.getTargetAgentId().isEmpty()) {
                DeviceStore.SavedDevice activeDev = new DeviceStore.SavedDevice(
                        svc.getTargetIp() + ":" + svc.getTargetPort(),
                        svc.getTargetName(),
                        svc.getTargetIp(),
                        svc.getTargetPort(),
                        System.currentTimeMillis()
                );
                activeDev.relayHost = svc.getActiveRelayHost();
                activeDev.relayPort = svc.getActiveRelayPort();
                activeDev.relayName = svc.getActiveRelayName();
                activeDev.relayAgentId = svc.getTargetAgentId();
                activeDev.peerId = svc.getTargetAgentId();
                activeDev.transportMode = svc.getActiveTransportMode();
                launchMirror(activeDev);
            }
        });
        activeVmCard.addView(activeVmLabel, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button stopBgBtn = makePillButton("Ngắt", 0xFF5C2323, TEXT_PRIMARY);
        stopBgBtn.setOnClickListener(v -> {
            VmSessionService svc = VmSessionService.getActiveInstance();
            if (svc != null) svc.disconnectAndStop();
            activeVmCard.setVisibility(View.GONE);
        });
        LinearLayout.LayoutParams lpStopBg = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(32));
        lpStopBg.leftMargin = dp(8);
        activeVmCard.addView(stopBgBtn, lpStopBg);

        LinearLayout.LayoutParams lpActiveCard = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpActiveCard.bottomMargin = dp(10);
        controllerTabContainer.addView(activeVmCard, lpActiveCard);

        // Native Wireless Debugging Pairing card (Android 12+ SPAKE2 + TLS 1.3 STLS — zero PC required)
        LinearLayout wirelessPairCard = makeCardLayout(BG_SUBCARD);
        LinearLayout.LayoutParams lpWirelessPair = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpWirelessPair.bottomMargin = dp(10);
        wirelessPairCard.setLayoutParams(lpWirelessPair);

        LinearLayout wpRow = new LinearLayout(this);
        wpRow.setOrientation(LinearLayout.HORIZONTAL);
        wpRow.setGravity(Gravity.CENTER_VERTICAL);

        LinearLayout wpCol = new LinearLayout(this);
        wpCol.setOrientation(LinearLayout.VERTICAL);

        TextView wpTitle = new TextView(this);
        wpTitle.setText("Ghép nối Wireless Debugging (Android 12+)");
        wpTitle.setTextColor(TEXT_PRIMARY);
        wpTitle.setTextSize(13.5f);
        wpTitle.setTypeface(Typeface.DEFAULT_BOLD);
        wpCol.addView(wpTitle);

        TextView wpSub = new TextView(this);
        wpSub.setText(AndroidTlsKeyExporter.isSupported()
                ? "Ghép nối trực tiếp Android 11–16 bằng mã QR hoặc mã 6 số (không cần PC)"
                : "Ghép nối SPAKE2 cần máy điều khiển Android 12+ (STLS hỗ trợ Android 10+)");
        wpSub.setTextColor(TEXT_SECONDARY);
        wpSub.setTextSize(11.5f);
        wpSub.setPadding(0, dp(2), 0, 0);
        wpCol.addView(wpSub);

        wpRow.addView(wpCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button wpBtn = makePillButton(
                "Ghép nối",
                R.drawable.ic_ui_wifi,
                AndroidTlsKeyExporter.isSupported() ? ACCENT_BLUE : ACCENT_SLATE,
                TEXT_PRIMARY
        );
        wpBtn.setOnClickListener(v -> showWirelessPairingDialog(null, null));
        LinearLayout.LayoutParams lpWpBtn = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(36));
        lpWpBtn.leftMargin = dp(8);
        wpRow.addView(wpBtn, lpWpBtn);

        wirelessPairCard.addView(wpRow);
        controllerTabContainer.addView(wirelessPairCard);

        // Watch-Only Multicast 1->N card (no ADB conflict while Mac controls Pixel 3 XL)
        LinearLayout mcastCard = makeCardLayout(BG_SUBCARD);
        LinearLayout.LayoutParams lpMcast = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpMcast.bottomMargin = dp(10);
        mcastCard.setLayoutParams(lpMcast);

        LinearLayout mcastRow = new LinearLayout(this);
        mcastRow.setOrientation(LinearLayout.HORIZONTAL);
        mcastRow.setGravity(Gravity.CENTER_VERTICAL);

        LinearLayout mcastCol = new LinearLayout(this);
        mcastCol.setOrientation(LinearLayout.VERTICAL);

        TextView mcastTitle = new TextView(this);
        mcastTitle.setText("Multicast 1→N (Xem đồng thời với PC / Mac)");
        mcastTitle.setTextColor(TEXT_PRIMARY);
        mcastTitle.setTextSize(13.5f);
        mcastTitle.setTypeface(Typeface.DEFAULT_BOLD);
        mcastCol.addView(mcastTitle);

        DeviceStore.Prefs initPrefs = store.loadPrefs();
        mcastSummaryLabel = new TextView(this);
        mcastSummaryLabel.setText(formatMulticastSummary(initPrefs));
        mcastSummaryLabel.setTextColor(TEXT_SECONDARY);
        mcastSummaryLabel.setTextSize(11.5f);
        mcastSummaryLabel.setPadding(0, dp(2), 0, 0);
        mcastCol.addView(mcastSummaryLabel);

        mcastRow.addView(mcastCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button watchMcastBtn = makePillButton("Xem Multicast (1→N)", R.drawable.ic_ui_radio, 0xFF0F766E, TEXT_PRIMARY);
        watchMcastBtn.setOnClickListener(v -> {
            DeviceStore.Prefs p = store.loadPrefs();
            launchMulticastWatch(p.multicastGroup, p.multicastVideoPort, p.multicastAudioPort);
        });
        LinearLayout.LayoutParams lpWatch = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(36));
        lpWatch.leftMargin = dp(8);
        lpWatch.rightMargin = dp(6);
        mcastRow.addView(watchMcastBtn, lpWatch);

        ImageButton mcastCfgBtn = makeIconPillButton(R.drawable.ic_ui_settings, ACCENT_SLATE, TEXT_PRIMARY);
        mcastCfgBtn.setOnClickListener(v -> showMulticastConfigDialog());
        mcastRow.addView(mcastCfgBtn, new LinearLayout.LayoutParams(dp(38), dp(36)));

        mcastCard.addView(mcastRow);
        controllerTabContainer.addView(mcastCard);

        // Device list
        deviceListContainer = new LinearLayout(this);
        deviceListContainer.setOrientation(LinearLayout.VERTICAL);
        controllerTabContainer.addView(deviceListContainer);

        // Continuity LAN AirDrop + Universal Clipboard card
        LinearLayout continuityCard = makeCardLayout(BG_SUBCARD);
        LinearLayout.LayoutParams lpCont = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpCont.topMargin = dp(4);
        lpCont.bottomMargin = dp(8);
        continuityCard.setLayoutParams(lpCont);

        LinearLayout contHdr = new LinearLayout(this);
        contHdr.setOrientation(LinearLayout.HORIZONTAL);
        contHdr.setGravity(Gravity.CENTER_VERTICAL);

        TextView contTitle = new TextView(this);
        contTitle.setText("OmniDrop & Continuity (Mac / Linux / Windows / Android)");
        contTitle.setTextColor(TEXT_PRIMARY);
        contTitle.setTextSize(13.5f);
        contTitle.setTypeface(Typeface.DEFAULT_BOLD);
        contHdr.addView(contTitle, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        Button pingPeerBtn = makePillButton("Dò", R.drawable.ic_ui_refresh_cw, ACCENT_SLATE, TEXT_PRIMARY);
        pingPeerBtn.setOnClickListener(v -> {
            if (continuity != null) {
                for (DeviceStore.SavedDevice d : store.loadDevices()) {
                    continuity.addHintIp(d.ip);
                }
                continuity.announceNow();
                Toast.makeText(this, "Đang tìm máy Continuity qua Wi-Fi...", Toast.LENGTH_SHORT).show();
            }
        });
        contHdr.addView(pingPeerBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(32)));
        continuityCard.addView(contHdr);

        continuityPeersContainer = new LinearLayout(this);
        continuityPeersContainer.setOrientation(LinearLayout.VERTICAL);
        continuityPeersContainer.setPadding(0, dp(6), 0, 0);
        continuityCard.addView(continuityPeersContainer);

        LinearLayout applianceRow = new LinearLayout(this);
        applianceRow.setOrientation(LinearLayout.HORIZONTAL);
        applianceRow.setPadding(0, dp(8), 0, 0);
        Button apStudioBtn = makePillButton("Headless / Vlog", R.drawable.ic_ui_camera, ACCENT_BLUE, TEXT_PRIMARY);
        apStudioBtn.setOnClickListener(v -> showApplianceRemoteDialog(
                AppliancePrefs.getRemoteHost(this),
                AppliancePrefs.getRemotePort(this),
                "Pixel Appliance"
        ));
        LinearLayout.LayoutParams lpAp1 = new LinearLayout.LayoutParams(0, dp(36), 1.0f);
        lpAp1.rightMargin = dp(6);
        applianceRow.addView(apStudioBtn, lpAp1);

        Button btHidBtn = makePillButton("Chuột/Phím BT HID", R.drawable.ic_ui_keyboard, ACCENT_SLATE, TEXT_PRIMARY);
        btHidBtn.setOnClickListener(v -> showBtHidDialog());
        applianceRow.addView(btHidBtn, new LinearLayout.LayoutParams(0, dp(36), 1.0f));
        continuityCard.addView(applianceRow);

        controllerTabContainer.addView(continuityCard);

        // Preferences card
        LinearLayout prefCard = makeCardLayout(BG_SUBCARD);
        LinearLayout.LayoutParams lpPref = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpPref.topMargin = dp(4);
        prefCard.setLayoutParams(lpPref);

        DeviceStore.Prefs prefs = store.loadPrefs();

        autoFitCheck = new CheckBox(this);
        autoFitCheck.setText("Khớp 100% màn hình máy này (Máy ảo gập/mở)");
        autoFitCheck.setTextColor(TEXT_PRIMARY);
        autoFitCheck.setTextSize(13.5f);
        autoFitCheck.setChecked(prefs.autoFitVmDisplay);
        autoFitCheck.setOnCheckedChangeListener((b, checked) -> {
            DeviceStore.Prefs p = store.loadPrefs();
            p.autoFitVmDisplay = checked;
            store.savePrefs(p);
        });
        prefCard.addView(autoFitCheck);

        screenOffCheck = new CheckBox(this);
        screenOffCheck.setText("Tắt màn hình vật lý máy nguồn khi kết nối");
        screenOffCheck.setTextColor(TEXT_PRIMARY);
        screenOffCheck.setTextSize(13.5f);
        screenOffCheck.setChecked(prefs.turnScreenOff);
        screenOffCheck.setPadding(0, dp(4), 0, dp(4));
        screenOffCheck.setOnCheckedChangeListener((b, checked) -> {
            DeviceStore.Prefs p = store.loadPrefs();
            p.turnScreenOff = checked;
            store.savePrefs(p);
        });
        prefCard.addView(screenOffCheck);

        autoClipCheck = new CheckBox(this);
        autoClipCheck.setText("Đồng bộ Clipboard tự động 2 chiều (Universal Clipboard)");
        autoClipCheck.setTextColor(TEXT_PRIMARY);
        autoClipCheck.setTextSize(13.5f);
        autoClipCheck.setChecked(prefs.autoSyncClipboard);
        autoClipCheck.setPadding(0, 0, 0, dp(8));
        autoClipCheck.setOnCheckedChangeListener((b, checked) -> {
            DeviceStore.Prefs p = store.loadPrefs();
            p.autoSyncClipboard = checked;
            store.savePrefs(p);
        });
        prefCard.addView(autoClipCheck);

        rsFecCheck = new CheckBox(this);
        rsFecCheck.setText("Cauchy GF(2^8) RS-FEC (Chống mất gói burst UDP)");
        rsFecCheck.setTextColor(TEXT_PRIMARY);
        rsFecCheck.setTextSize(13.5f);
        rsFecCheck.setChecked(prefs.rsFecEnabled);
        rsFecCheck.setPadding(0, 0, 0, dp(4));
        rsFecCheck.setOnCheckedChangeListener((b, checked) -> {
            DeviceStore.Prefs p = store.loadPrefs();
            p.rsFecEnabled = checked;
            store.savePrefs(p);
        });
        prefCard.addView(rsFecCheck);

        vrrCheck = new CheckBox(this);
        vrrCheck.setText("Idle-Zero VRR & Thermal Cap 40°C (Tiết kiệm pin khi tĩnh)");
        vrrCheck.setTextColor(TEXT_PRIMARY);
        vrrCheck.setTextSize(13.5f);
        vrrCheck.setChecked(prefs.vrrIdleEnabled);
        vrrCheck.setPadding(0, 0, 0, dp(8));
        vrrCheck.setOnCheckedChangeListener((b, checked) -> {
            DeviceStore.Prefs p = store.loadPrefs();
            p.vrrIdleEnabled = checked;
            store.savePrefs(p);
        });
        prefCard.addView(vrrCheck);

        codecPrefBtn = makePillButton(formatCodecPrefLabel(prefs), R.drawable.ic_ui_film, ACCENT_SLATE, TEXT_PRIMARY);
        LinearLayout.LayoutParams lpCodec = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(38));
        lpCodec.bottomMargin = dp(8);
        codecPrefBtn.setOnClickListener(v -> {
            DeviceStore.Prefs p = store.loadPrefs();
            if (p.videoCodecMode == ControlClient.VIDEO_CODEC_AUTO) {
                p.videoCodecMode = ControlClient.VIDEO_CODEC_HEVC;
            } else if (p.videoCodecMode == ControlClient.VIDEO_CODEC_HEVC) {
                p.videoCodecMode = ControlClient.VIDEO_CODEC_H264;
            } else {
                p.videoCodecMode = ControlClient.VIDEO_CODEC_AUTO;
            }
            store.savePrefs(p);
            codecPrefBtn.setText(formatCodecPrefLabel(p));
        });
        prefCard.addView(codecPrefBtn, lpCodec);

        qualityBtn = makePillButton(formatQualityLabel(prefs), ACCENT_SLATE, TEXT_PRIMARY);
        LinearLayout.LayoutParams lpQual = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(38));
        lpQual.bottomMargin = dp(8);
        qualityBtn.setOnClickListener(v -> {
            DeviceStore.Prefs p = store.loadPrefs();
            if (p.maxSize >= 1920) {
                p.maxSize = 1440;
                p.bitrateBps = 4_000_000;
            } else {
                p.maxSize = 1920;
                p.bitrateBps = 5_000_000;
            }
            store.savePrefs(p);
            qualityBtn.setText(formatQualityLabel(p));
        });
        prefCard.addView(qualityBtn, lpQual);

        p2pRelayBtn = makePillButton(formatP2pRelayLabel(prefs), R.drawable.ic_ui_settings, ACCENT_SLATE, TEXT_PRIMARY);
        LinearLayout.LayoutParams lpP2p = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(38));
        p2pRelayBtn.setOnClickListener(v -> showRelayAndP2pConfigDialog());
        prefCard.addView(p2pRelayBtn, lpP2p);
        controllerTabContainer.addView(prefCard);

        footerStatusLabel = new TextView(this);
        footerStatusLabel.setText("Tự làm mới mỗi 4s • Giữ nút ⋮ để ghim ra màn hình chính");
        footerStatusLabel.setTextColor(TEXT_SECONDARY);
        footerStatusLabel.setTextSize(11.5f);
        footerStatusLabel.setSingleLine(true);
        footerStatusLabel.setEllipsize(TextUtils.TruncateAt.END);
        footerStatusLabel.setPadding(dp(4), dp(10), dp(4), 0);
        controllerTabContainer.addView(footerStatusLabel);

        aiAgentDashboard = new AiAgentDashboardController(this, store, wifiHelper);
        aiTabContainer.addView(aiAgentDashboard.buildView(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        agentDashboard = new AgentDashboardController(this, wifiHelper, continuity, this::updateTabBarVisuals);
        agentTabContainer.addView(agentDashboard.buildView(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        updateTabBarVisuals();

        FrameLayout.LayoutParams lpRoot = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL);
        centerWrap.addView(root, lpRoot);
        scroll.addView(centerWrap);
        outer.addView(scroll, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(outer);
    }

    private void selectTab(int idx, boolean persist) {
        activeTabIndex = (idx >= 0 && idx <= 2) ? idx : 0;
        if (persist) {
            AgentModePrefs.setSelectedMainTab(this, activeTabIndex);
        }
        if (controllerTabContainer != null) {
            controllerTabContainer.setVisibility(activeTabIndex == 0 ? View.VISIBLE : View.GONE);
        }
        if (aiTabContainer != null) {
            aiTabContainer.setVisibility(activeTabIndex == 1 ? View.VISIBLE : View.GONE);
        }
        if (agentTabContainer != null) {
            agentTabContainer.setVisibility(activeTabIndex == 2 ? View.VISIBLE : View.GONE);
        }
        if (agentDashboard != null) {
            agentDashboard.setTabVisible(activeTabIndex == 2);
        }
        updateTabBarVisuals();
    }

    private void updateTabBarVisuals() {
        if (tabControllerBtn == null || tabAgentBtn == null) return;
        boolean agentOn = AgentModePrefs.isAgentModeEnabled(this);
        boolean ctrlActive = activeTabIndex == 0;
        boolean aiActive = activeTabIndex == 1;
        boolean srcActive = activeTabIndex == 2;
        tabAgentBtn.setText(agentOn ? "Máy nguồn • Bật" : "Máy nguồn");

        GradientDrawable ctrlBg = new GradientDrawable();
        ctrlBg.setColor(ctrlActive ? ACCENT_BLUE : 0x00000000);
        ctrlBg.setCornerRadius(dp(9));
        tabControllerBtn.setBackground(ctrlBg);
        tabControllerBtn.setTextColor(ctrlActive ? TEXT_PRIMARY : TEXT_SECONDARY);
        UiIcons.applyStartIcon(tabControllerBtn, R.drawable.ic_ui_smartphone, 14, ctrlActive ? TEXT_PRIMARY : TEXT_SECONDARY);

        if (tabAiBtn != null) {
            GradientDrawable aiBg = new GradientDrawable();
            aiBg.setColor(aiActive ? ACCENT_BLUE : 0x00000000);
            aiBg.setCornerRadius(dp(9));
            tabAiBtn.setBackground(aiBg);
            tabAiBtn.setTextColor(aiActive ? TEXT_PRIMARY : TEXT_SECONDARY);
            UiIcons.applyStartIcon(tabAiBtn, R.drawable.ic_ui_zap, 14, aiActive ? TEXT_PRIMARY : TEXT_SECONDARY);
        }

        GradientDrawable agBg = new GradientDrawable();
        agBg.setColor(srcActive ? (agentOn ? 0xFF059669 : ACCENT_BLUE) : 0x00000000);
        agBg.setCornerRadius(dp(9));
        tabAgentBtn.setBackground(agBg);
        int agTint = srcActive ? TEXT_PRIMARY : (agentOn ? 0xFF86EFAC : TEXT_SECONDARY);
        tabAgentBtn.setTextColor(agTint);
        UiIcons.applyStartIcon(tabAgentBtn, R.drawable.ic_ui_radio, 14, agTint);
    }

    @SuppressWarnings("deprecation")
    private static int getInsetsCompatLeft(WindowInsets insets) {
        return insets.getSystemWindowInsetLeft();
    }

    @SuppressWarnings("deprecation")
    private static int getInsetsCompatTop(WindowInsets insets) {
        return insets.getSystemWindowInsetTop();
    }

    @SuppressWarnings("deprecation")
    private static int getInsetsCompatRight(WindowInsets insets) {
        return insets.getSystemWindowInsetRight();
    }

    @SuppressWarnings("deprecation")
    private static int getInsetsCompatBottom(WindowInsets insets) {
        return insets.getSystemWindowInsetBottom();
    }

    private String formatCodecPrefLabel(DeviceStore.Prefs p) {
        String name;
        if (p.videoCodecMode == ControlClient.VIDEO_CODEC_HEVC) {
            name = "HEVC (H.265)";
        } else if (p.videoCodecMode == ControlClient.VIDEO_CODEC_H264) {
            name = "H.264 (AVC)";
        } else {
            name = "Auto (Ưu tiên HEVC HW)";
        }
        return "Codec mặc định: " + name + " (Chạm để đổi)";
    }

    private String formatQualityLabel(DeviceStore.Prefs p) {
        if (p.maxSize >= 1920) {
            return "Chất lượng VM: 1920p • 5 Mbps (Chạm đổi 1440p)";
        }
        return "Chất lượng VM: 1440p • 4 Mbps (Chạm đổi 1920p)";
    }

    private String formatP2pRelayLabel(DeviceStore.Prefs p) {
        String awareTag = p.wifiAwareEnabled ? "Aware P2P: Bật" : "Aware P2P: Tắt";
        String cloudTag = (p.cloudRelayHost != null && !p.cloudRelayHost.isEmpty())
                ? ("Cloud: " + p.cloudRelayHost + ":" + p.cloudRelayPort)
                : "Cloud Relay: Chưa cấu hình";
        return "P2P / Relay (" + awareTag + " • " + cloudTag + ")";
    }

    private void showRelayAndP2pConfigDialog() {
        DeviceStore.Prefs cur = store.loadPrefs();
        OmniAwareClient aware = VmSessionService.getSharedAwareClient();

        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(20), dp(12), dp(20), dp(4));

        CheckBox awareBox = new CheckBox(this);
        awareBox.setText("Bật Wi-Fi Aware (NAN) P2P trực tiếp giữa 2 điện thoại");
        awareBox.setChecked(cur.wifiAwareEnabled);
        form.addView(awareBox);

        TextView awareStatus = new TextView(this);
        awareStatus.setText("Trạng thái Aware: " + (aware != null ? aware.getStatusSummary() : "Đang tắt"));
        awareStatus.setTextSize(12);
        awareStatus.setPadding(0, dp(2), 0, dp(10));
        form.addView(awareStatus);

        EditText cloudHostInput = new EditText(this);
        cloudHostInput.setHint("Cloud Relay Host[:Port] (VD: relay.example.com:5579, trống = tắt)");
        cloudHostInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        cloudHostInput.setText((cur.cloudRelayHost != null && !cur.cloudRelayHost.isEmpty())
                ? (cur.cloudRelayHost + ":" + cur.cloudRelayPort)
                : "");
        form.addView(cloudHostInput);

        EditText cloudTokenInput = new EditText(this);
        cloudTokenInput.setHint("Token xác thực ORLY v2 (tùy chọn)");
        cloudTokenInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        cloudTokenInput.setText(cur.cloudRelayToken != null ? cur.cloudRelayToken : "");
        form.addView(cloudTokenInput);

        new AlertDialog.Builder(this)
                .setTitle("Wi-Fi Aware P2P & Cloud Relay (ORLY v2)")
                .setMessage("Tự động vượt chặn Wi-Fi Mesh / AP Isolation / khác mạng mà không cần chỉnh router.")
                .setView(form)
                .setPositiveButton("Lưu", (dlg, w) -> {
                    String rawHost = cloudHostInput.getText().toString().trim();
                    String[] hp = LanRelayClient.parseHostPort(rawHost, LanRelayClient.DEFAULT_CLOUD_RELAY_PORT);
                    int cPort = LanRelayClient.DEFAULT_CLOUD_RELAY_PORT;
                    try {
                        cPort = Integer.parseInt(hp[1]);
                    } catch (NumberFormatException ignored) {}

                    DeviceStore.Prefs p = store.loadPrefs();
                    p.wifiAwareEnabled = awareBox.isChecked();
                    p.cloudRelayHost = hp[0];
                    p.cloudRelayPort = cPort;
                    p.cloudRelayToken = cloudTokenInput.getText().toString().trim();
                    store.savePrefs(p);
                    VmSessionService.setAwareEnabled(this, p.wifiAwareEnabled);
                    AgentDaemonService.reloadCloudRelayConfig();
                    if (p2pRelayBtn != null) {
                        p2pRelayBtn.setText(formatP2pRelayLabel(p));
                    }
                    cachedProbeStates.clear();
                    refreshAllDevices(false);
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void refreshAllDevices(boolean scanSubnet) {
        if (isProbing && !scanSubnet) return;
        if (scanSubnet && isSubnetScanning) return;

        isProbing = true;
        if (scanSubnet) {
            isSubnetScanning = true;
            refreshBtn.setEnabled(false);
            if (footerStatusLabel != null) {
                footerStatusLabel.setText("Đang quét Wi-Fi (:5555)...");
            }
            Toast.makeText(this, "Đang quét Wi-Fi (:5555)...", Toast.LENGTH_SHORT).show();
        }

        bgPool.execute(() -> {
            wifiHelper.refreshCachedNetwork();
            boolean vpnOn = wifiHelper.isVpnActive();

            if (scanSubnet) {
                consecutiveProbeFails.clear();
                nextProbeAllowedMs.clear();
                cachedProbeStates.clear();
            }

            DeviceStore.Prefs curPrefs = store.loadPrefs();
            OmniAwareClient awareClient = VmSessionService.getSharedAwareClient();
            List<OmniAwareClient.AwarePeer> awarePeers = (awareClient != null)
                    ? awareClient.getDiscoveredPeers()
                    : Collections.emptyList();
            for (OmniAwareClient.AwarePeer ap : awarePeers) {
                store.upsertDiscoveredRemoteAgent(ap.deviceId, ap.name, "", ap.adbPort, ap.pxdrPort);
            }

            List<ContinuityPeer.PeerInfo> livePeers = Collections.emptyList();
            List<ContinuityPeer.PeerInfo> relayPeers = Collections.emptyList();
            if (continuity != null) {
                livePeers = continuity.getPeers();
                relayPeers = continuity.getRelayPeers();
                for (ContinuityPeer.PeerInfo p : livePeers) {
                    if (p.isAgent()) {
                        store.upsertDiscoveredPeerDevice(p);
                    }
                }
            }

            String selfNodeId = store.getOrCreateNodeId();
            List<DiscoveredV2Agent> lanV2Agents = new ArrayList<>();
            for (ContinuityPeer.PeerInfo rp : relayPeers) {
                try {
                    List<LanRelayClient.RelayAgentInfo> ags = LanRelayClient.listAgents(
                            rp.ip, rp.relayPort, "", 1200, wifiHelper);
                    for (LanRelayClient.RelayAgentInfo ag : ags) {
                        if (ag.deviceId != null && ag.deviceId.equals(selfNodeId)) continue;
                        lanV2Agents.add(new DiscoveredV2Agent(rp.ip, rp.relayPort, rp.name, ag));
                        store.upsertDiscoveredRemoteAgent(ag.deviceId, ag.name, "", ag.adbPort, ag.pxdrPort);
                    }
                } catch (Throwable ignored) {}
            }

            List<DiscoveredV2Agent> cloudV2Agents = new ArrayList<>();
            if (curPrefs.cloudRelayHost != null && !curPrefs.cloudRelayHost.trim().isEmpty()) {
                try {
                    List<LanRelayClient.RelayAgentInfo> cAgs = LanRelayClient.listAgents(
                            curPrefs.cloudRelayHost.trim(),
                            curPrefs.cloudRelayPort,
                            curPrefs.cloudRelayToken,
                            1800,
                            wifiHelper
                    );
                    for (LanRelayClient.RelayAgentInfo ag : cAgs) {
                        if (ag.deviceId != null && ag.deviceId.equals(selfNodeId)) continue;
                        cloudV2Agents.add(new DiscoveredV2Agent(
                                curPrefs.cloudRelayHost.trim(), curPrefs.cloudRelayPort, "Cloud Relay", ag));
                        store.upsertDiscoveredRemoteAgent(ag.deviceId, ag.name, "", ag.adbPort, ag.pxdrPort);
                    }
                } catch (Throwable ignored) {}
            }

            List<DeviceStore.SavedDevice> list = store.loadDevices();
            String sampleTarget = "";
            for (DeviceStore.SavedDevice item : list) {
                if (!DeviceStore.isSyntheticAgentIp(item.ip)) {
                    sampleTarget = item.ip;
                    break;
                }
            }
            String localIp = LanScanner.localIPv4ForTarget(sampleTarget);

            boolean foundSmartPeer = !awarePeers.isEmpty() || !lanV2Agents.isEmpty() || !cloudV2Agents.isEmpty();
            for (ContinuityPeer.PeerInfo p : livePeers) {
                if (p.isAgent()) {
                    foundSmartPeer = true;
                    break;
                }
            }
            long subnetNow = System.currentTimeMillis();
            if (scanSubnet && !"0.0.0.0".equals(localIp)
                    && (!foundSmartPeer || (subnetNow - lastFullSubnetScanMs) >= 20_000L)) {
                lastFullSubnetScanMs = subnetNow;
                Set<String> skipIps = new HashSet<>();
                for (DeviceStore.SavedDevice item : list) {
                    if (!DeviceStore.isSyntheticAgentIp(item.ip)) {
                        skipIps.add(item.ip);
                    }
                }
                List<String> discovered = LanScanner.scanLocalSubnet5555(localIp, wifiHelper, skipIps);
                for (String dip : discovered) {
                    if (store.isDismissed(dip + ":5555", "", dip)) {
                        continue;
                    }
                    String name = "Android (" + dip + ")";
                    store.upsertDevice(name, dip, 5555);
                }
                list = store.loadDevices();
            }

            VmSessionService activeSvc = VmSessionService.getActiveInstance();
            long nowMs = System.currentTimeMillis();
            Boolean gatewayReachableCached = null;
            int onlineCount = 0;
            boolean anyVpnBlocked = false;
            boolean anyAgentAlive = false;
            boolean anyMeshBlocked = false;

            for (DeviceStore.SavedDevice d : list) {
                boolean synthetic = DeviceStore.isSyntheticAgentIp(d.ip);
                int agentTcpPort = ContinuityPeer.DEFAULT_PORT;
                boolean beaconAlive = false;
                if (!synthetic) {
                    for (ContinuityPeer.PeerInfo p : livePeers) {
                        if (p.isAgent() && d.ip.equals(p.ip)) {
                            beaconAlive = true;
                            if (p.tcpPort > 0 && p.tcpPort <= 65535) {
                                agentTcpPort = p.tcpPort;
                            }
                            break;
                        }
                    }
                }
                d.agentBeaconAlive = beaconAlive;
                if (beaconAlive) anyAgentAlive = true;

                d.relayHost = "";
                d.relayPort = 0;
                d.relayName = "";
                d.transportMode = "";
                d.relayAgentId = (d.peerId != null) ? d.peerId : "";
                d.relayToken = "";
                d.awareAvailable = false;

                OmniAwareClient.AwarePeer awareMatch = findMatchingAwarePeer(d, awarePeers);
                if (awareMatch != null) {
                    d.awareAvailable = true;
                }
                DiscoveredV2Agent lanV2Match = findMatchingV2Agent(d, lanV2Agents);
                DiscoveredV2Agent cloudV2Match = findMatchingV2Agent(d, cloudV2Agents);

                String key = DeviceStore.deviceKey(d.ip, d.port);
                if (activeSvc != null
                        && activeSvc.matchesTargetOrAgent(d.ip, d.port, d.peerId)
                        && activeSvc.getCurrentState() == VmSessionService.State.STREAMING) {
                    d.online = true;
                    d.vpnBlockedLan = false;
                    d.meshReturnBlocked = false;
                    d.transportMode = activeSvc.getActiveTransportMode();
                    d.relayHost = activeSvc.getActiveRelayHost();
                    d.relayPort = activeSvc.getActiveRelayPort();
                    d.relayName = activeSvc.getActiveRelayName();
                    if (!activeSvc.getTargetAgentId().isEmpty()) {
                        d.relayAgentId = activeSvc.getTargetAgentId();
                    }
                    if ("cloud_v2".equals(d.transportMode)) {
                        d.relayToken = curPrefs.cloudRelayToken;
                    }
                    consecutiveProbeFails.remove(key);
                    nextProbeAllowedMs.remove(key);
                    cachedProbeStates.put(key, new CachedProbeState(
                            true, false, false, d.relayHost, d.relayPort, d.relayName, d.isViaRelay()));
                } else {
                    boolean directOnline = false;
                    boolean directVpnBlocked = false;

                    if (!synthetic) {
                        Long nextAllowed = nextProbeAllowedMs.get(key);
                        CachedProbeState prevState = cachedProbeStates.get(key);
                        if (!scanSubnet && nextAllowed != null && nowMs < nextAllowed && prevState != null) {
                            directOnline = "direct".equals(prevState.relayName) ? prevState.online : prevState.online && !prevState.testedWithRelay;
                            directVpnBlocked = prevState.vpnBlockedLan;
                        } else {
                            LanScanner.ProbeResult res;
                            if (beaconAlive && agentTcpPort > 0 && agentTcpPort != d.port) {
                                LanScanner.ProbeResult agentRes = LanScanner.probeTcpPortDetailed(d.ip, agentTcpPort, 1600, wifiHelper);
                                if (agentRes.reachable) {
                                    res = LanScanner.probeTcpPortDetailed(d.ip, d.port, 1800, wifiHelper);
                                } else {
                                    res = agentRes;
                                }
                            } else {
                                res = LanScanner.probeTcpPortDetailed(d.ip, d.port, 1800, wifiHelper);
                            }
                            directOnline = res.reachable;
                            directVpnBlocked = res.vpnBlocked;
                            if (directOnline) {
                                consecutiveProbeFails.remove(key);
                                nextProbeAllowedMs.remove(key);
                                cachedProbeStates.put(key, new CachedProbeState(true, false, false, "", 0, "direct", false));
                            } else {
                                int prevFails = consecutiveProbeFails.containsKey(key) ? consecutiveProbeFails.get(key) : 0;
                                int nextFails = prevFails + 1;
                                consecutiveProbeFails.put(key, nextFails);
                                long backoffMs = nextFails == 1 ? 8_000L : (nextFails == 2 ? 16_000L : 28_000L);
                                nextProbeAllowedMs.put(key, nowMs + backoffMs);
                                cachedProbeStates.put(key, new CachedProbeState(false, directVpnBlocked, false, "", 0, "", false));
                            }
                        }
                    }

                    d.online = directOnline;
                    d.vpnBlockedLan = directVpnBlocked;
                    d.meshReturnBlocked = false;

                    if (d.online) {
                        d.transportMode = "direct";
                    } else if (awareMatch != null) {
                        d.online = true;
                        d.vpnBlockedLan = false;
                        d.transportMode = "aware";
                        d.relayAgentId = awareMatch.deviceId;
                        if (awareMatch.adbPort > 0) d.port = awareMatch.adbPort;
                    } else if (lanV2Match != null) {
                        d.online = true;
                        d.vpnBlockedLan = false;
                        d.transportMode = "lan_v2";
                        d.relayHost = lanV2Match.host;
                        d.relayPort = lanV2Match.port;
                        d.relayName = lanV2Match.relayName;
                        d.relayAgentId = lanV2Match.agent.deviceId;
                        if (lanV2Match.agent.adbPort > 0) d.port = lanV2Match.agent.adbPort;
                    } else if (!synthetic && !relayPeers.isEmpty()) {
                        for (ContinuityPeer.PeerInfo rp : relayPeers) {
                            if (d.ip.equals(rp.ip)) continue;
                            if (LanRelayClient.pingTarget(rp.ip, rp.relayPort, d.ip, d.port, 1600, wifiHelper)) {
                                d.online = true;
                                d.vpnBlockedLan = false;
                                d.transportMode = "lan_v1";
                                d.relayHost = rp.ip;
                                d.relayPort = rp.relayPort;
                                d.relayName = rp.name;
                                break;
                            }
                        }
                    }

                    if (!d.online && cloudV2Match != null) {
                        d.online = true;
                        d.vpnBlockedLan = false;
                        d.transportMode = "cloud_v2";
                        d.relayHost = cloudV2Match.host;
                        d.relayPort = cloudV2Match.port;
                        d.relayName = "Cloud Relay";
                        d.relayAgentId = cloudV2Match.agent.deviceId;
                        d.relayToken = curPrefs.cloudRelayToken != null ? curPrefs.cloudRelayToken : "";
                        if (cloudV2Match.agent.adbPort > 0) d.port = cloudV2Match.agent.adbPort;
                    }

                    if (!d.online && beaconAlive && !synthetic) {
                        if (gatewayReachableCached == null) {
                            gatewayReachableCached = LanScanner.probeGatewayReachable(localIp, wifiHelper);
                        }
                        if (gatewayReachableCached) {
                            d.meshReturnBlocked = true;
                        }
                    }
                }
                if (!d.online && d.vpnBlockedLan) anyVpnBlocked = true;
                if (!d.online && d.meshReturnBlocked) anyMeshBlocked = true;
                if (d.online) onlineCount++;
            }

            final List<DeviceStore.SavedDevice> finalList = list;
            final int finalOnline = onlineCount;
            final int finalOffline = Math.max(0, list.size() - onlineCount);
            final boolean finalAnyVpnBlocked = anyVpnBlocked;
            final boolean finalAnyAgentAlive = anyAgentAlive;
            final boolean finalAnyMeshBlocked = anyMeshBlocked;
            final String ts = new SimpleDateFormat("HH:mm:ss", Locale.US).format(new Date());
            mainHandler.post(() -> {
                subtitleLabel.setText(finalOnline + " Online • " + finalOffline + " Offline • Wi-Fi: " + localIp);
                updateVpnBanner(vpnOn, finalOnline, finalAnyVpnBlocked, finalAnyAgentAlive, finalAnyMeshBlocked);
                updateActiveVmBanner();
                renderDevices(finalList);
                if (continuity != null) {
                    renderContinuityPeers(continuity.getPeers());
                }
                if (footerStatusLabel != null) {
                    footerStatusLabel.setText("Tự làm mới mỗi 4s • Lần cuối: " + ts + " • Ảnh/Video lưu ở Pictures/OmniDrop");
                }
                isProbing = false;
                if (scanSubnet) {
                    isSubnetScanning = false;
                    refreshBtn.setEnabled(true);
                }
            });
        });
    }

    private void updateActiveVmBanner() {
        if (activeVmCard == null || activeVmLabel == null) return;
        VmSessionService svc = VmSessionService.getActiveInstance();
        if (svc != null && VmSessionService.isSessionActive()) {
            if (svc.isWatchOnlyMulticast()) {
                activeVmLabel.setText("Đang xem Multicast (" + svc.getLastFps() + " fps) — Chạm quay lại ngay");
                UiIcons.applyStartIcon(activeVmLabel, R.drawable.ic_ui_radio, 15, 0xFF86EFAC);
            } else {
                activeVmLabel.setText(svc.getTargetName() + " đang chạy nền (" + svc.getLastFps() + " fps) — Chạm quay lại ngay");
                UiIcons.applyStartIcon(activeVmLabel, R.drawable.ic_ui_zap, 15, 0xFF86EFAC);
            }
            activeVmCard.setVisibility(View.VISIBLE);
        } else {
            activeVmCard.setVisibility(View.GONE);
        }
    }

    private void renderContinuityPeers(List<ContinuityPeer.PeerInfo> peers) {
        if (continuityPeersContainer == null) return;
        continuityPeersContainer.removeAllViews();
        if (peers == null || peers.isEmpty()) {
            TextView empty = new TextView(this);
            empty.setText("Chưa thấy máy Mac/Linux/Windows/Android khác. Mở Omni-Cute / Omni Agent ở máy kia hoặc chia sẻ từ Gallery → 'OmniDrop'.");
            empty.setTextColor(TEXT_SECONDARY);
            empty.setTextSize(12);
            continuityPeersContainer.addView(empty);
            return;
        }
        for (ContinuityPeer.PeerInfo p : peers) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(0, dp(4), 0, dp(4));

            TextView info = new TextView(this);
            String osTag = p.os != null && !p.os.isEmpty() ? p.os : "lan";
            String roleTag = p.isAgent() ? (" • OmniAgent:" + p.adbPort)
                    : (p.role != null && !p.role.isEmpty() ? (" • " + p.role) : "");
            if (p.isRelayCapable()) {
                roleTag += " • Relay:" + p.relayPort;
            }
            if (p.isApplianceCapable()) {
                roleTag += " • Vlog:" + p.appliancePort;
            }
            if (p.privilegeTier != null && !p.privilegeTier.isEmpty()) {
                roleTag += " [" + p.privilegeTier + "]";
            }
            info.setText("● " + p.name + "\n   " + osTag + roleTag + " • " + p.ip);
            info.setTextColor(TEXT_PRIMARY);
            info.setTextSize(12.5f);
            info.setSingleLine(false);
            row.addView(info, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

            if (p.isApplianceCapable()) {
                Button vlogBtn = makePillButton("Vlog", R.drawable.ic_ui_camera, 0xFF0F766E, TEXT_PRIMARY);
                vlogBtn.setOnClickListener(v -> showApplianceRemoteDialog(p.ip, p.appliancePort, p.name));
                LinearLayout.LayoutParams lpV = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(34));
                lpV.rightMargin = dp(6);
                row.addView(vlogBtn, lpV);
            }

            Button fileBtn = makePillButton("Tệp", R.drawable.ic_ui_folder, ACCENT_BLUE, TEXT_PRIMARY);
            fileBtn.setOnClickListener(v -> {
                pendingContinuityPeer = p;
                Intent it = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                it.addCategory(Intent.CATEGORY_OPENABLE);
                it.setType("*/*");
                startActivityForResult(it, REQ_PICK_CONTINUITY_FILE);
            });
            LinearLayout.LayoutParams lpF = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(34));
            lpF.rightMargin = dp(6);
            row.addView(fileBtn, lpF);

            Button clipBtn = makePillButton("Clip", R.drawable.ic_ui_clipboard, ACCENT_SLATE, TEXT_PRIMARY);
            clipBtn.setOnClickListener(v -> sendClipboardToPeer(p));
            row.addView(clipBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(34)));

            continuityPeersContainer.addView(row);
        }
    }

    private void showApplianceRemoteDialog(String initialHost, int initialPort, String label) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(12), dp(16), dp(8));

        EditText hostIn = new EditText(this);
        hostIn.setHint("IP máy Pixel (vd: 192.168.1.196)");
        hostIn.setText(initialHost != null ? initialHost : "");
        hostIn.setTextColor(TEXT_PRIMARY);
        hostIn.setHintTextColor(TEXT_SECONDARY);
        box.addView(hostIn);

        EditText portIn = new EditText(this);
        portIn.setHint("Cổng (mặc định 5579)");
        portIn.setInputType(android.text.InputType.TYPE_CLASS_NUMBER);
        portIn.setText(String.valueOf(initialPort > 0 ? initialPort : ApplianceProtocol.DEFAULT_APPLIANCE_PORT));
        portIn.setTextColor(TEXT_PRIMARY);
        portIn.setHintTextColor(TEXT_SECONDARY);
        box.addView(portIn);

        EditText tokenIn = new EditText(this);
        tokenIn.setHint("Owner Bearer Token (copy từ tab Máy nguồn)");
        tokenIn.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
        tokenIn.setText(AppliancePrefs.getRemoteToken(this));
        tokenIn.setTextColor(TEXT_PRIMARY);
        tokenIn.setHintTextColor(TEXT_SECONDARY);
        box.addView(tokenIn);

        ImageView preview = new ImageView(this);
        preview.setAdjustViewBounds(true);
        preview.setMaxHeight(dp(180));
        preview.setBackgroundColor(0xFF0A0C10);
        box.addView(preview, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(160)));

        TextView statusOut = new TextView(this);
        statusOut.setTextColor(0xFFCBD5E1);
        statusOut.setTextSize(11.5f);
        statusOut.setPadding(0, dp(6), 0, dp(6));
        statusOut.setText("Nhấn 'Kiểm tra' hoặc 'Viewfinder' để kết nối.");
        box.addView(statusOut);

        LinearLayout row1 = new LinearLayout(this);
        row1.setOrientation(LinearLayout.HORIZONTAL);
        Button btnHealth = makePillButton("Kiểm tra", R.drawable.ic_ui_refresh_cw, ACCENT_SLATE, TEXT_PRIMARY);
        Button btnPrev = makePillButton("Viewfinder", R.drawable.ic_ui_camera, ACCENT_BLUE, TEXT_PRIMARY);
        LinearLayout.LayoutParams lp1 = new LinearLayout.LayoutParams(0, dp(36), 1.0f);
        lp1.rightMargin = dp(6);
        row1.addView(btnHealth, lp1);
        row1.addView(btnPrev, new LinearLayout.LayoutParams(0, dp(36), 1.0f));
        box.addView(row1);

        LinearLayout row2 = new LinearLayout(this);
        row2.setOrientation(LinearLayout.HORIZONTAL);
        row2.setPadding(0, dp(6), 0, 0);
        Button btnPhoto = makePillButton("Chụp", R.drawable.ic_ui_camera, ACCENT_SLATE, TEXT_PRIMARY);
        Button btnRec = makePillButton("Quay 1080p", R.drawable.ic_ui_film, 0xFF0F766E, TEXT_PRIMARY);
        Button btnStop = makePillButton("Dừng", R.drawable.ic_ui_power, 0xFF7F1D1D, TEXT_PRIMARY);
        LinearLayout.LayoutParams lp2a = new LinearLayout.LayoutParams(0, dp(36), 1.0f);
        lp2a.rightMargin = dp(4);
        LinearLayout.LayoutParams lp2b = new LinearLayout.LayoutParams(0, dp(36), 1.0f);
        lp2b.rightMargin = dp(4);
        row2.addView(btnPhoto, lp2a);
        row2.addView(btnRec, lp2b);
        row2.addView(btnStop, new LinearLayout.LayoutParams(0, dp(36), 1.0f));
        box.addView(row2);

        Runnable saveInputs = () -> {
            AppliancePrefs.setRemoteHost(this, hostIn.getText().toString());
            try {
                AppliancePrefs.setRemotePort(this, Integer.parseInt(portIn.getText().toString().trim()));
            } catch (Throwable ignored) {}
            AppliancePrefs.setRemoteToken(this, tokenIn.getText().toString());
        };

        java.util.function.BiConsumer<String, String> execPost = (path, body) -> {
            saveInputs.run();
            String h = hostIn.getText().toString().trim();
            int p = AppliancePrefs.getRemotePort(this);
            String tok = tokenIn.getText().toString().trim();
            statusOut.setText("Đang gọi " + path + "...");
            bgPool.execute(() -> {
                String out;
                try {
                    out = applianceHttpRequest("POST", h, p, path, tok, body);
                } catch (Throwable t) {
                    out = "Lỗi: " + t.getMessage();
                }
                final String fOut = out;
                mainHandler.post(() -> statusOut.setText(fOut));
            });
        };

        btnHealth.setOnClickListener(v -> {
            saveInputs.run();
            String h = hostIn.getText().toString().trim();
            int p = AppliancePrefs.getRemotePort(this);
            String tok = tokenIn.getText().toString().trim();
            statusOut.setText("Đang kiểm tra /api/v1/health...");
            bgPool.execute(() -> {
                String out;
                try {
                    out = applianceHttpRequest("GET", h, p, "/api/v1/health", tok, null);
                } catch (Throwable t) {
                    out = "Lỗi: " + t.getMessage();
                }
                final String fOut = out;
                mainHandler.post(() -> statusOut.setText(fOut));
            });
        });

        btnPrev.setOnClickListener(v -> {
            saveInputs.run();
            String h = hostIn.getText().toString().trim();
            int p = AppliancePrefs.getRemotePort(this);
            String tok = tokenIn.getText().toString().trim();
            statusOut.setText("Đang chụp viewfinder...");
            bgPool.execute(() -> {
                try {
                    byte[] jpg = applianceHttpBytes(h, p, "/api/v1/camera/preview.jpg?w=640", tok);
                    final android.graphics.Bitmap bmp = android.graphics.BitmapFactory.decodeByteArray(jpg, 0, jpg.length);
                    mainHandler.post(() -> {
                        if (bmp != null) preview.setImageBitmap(bmp);
                        statusOut.setText("Viewfinder OK (" + jpg.length + " B)");
                    });
                } catch (Throwable t) {
                    mainHandler.post(() -> statusOut.setText("Lỗi viewfinder: " + t.getMessage()));
                }
            });
        });

        btnPhoto.setOnClickListener(v -> execPost.accept("/api/v1/camera/photo", "{\"lens\":\"back\"}"));
        btnRec.setOnClickListener(v -> execPost.accept("/api/v1/camera/record/start", "{\"lens\":\"back\",\"width\":1920,\"height\":1080,\"fps\":30,\"audio\":true}"));
        btnStop.setOnClickListener(v -> execPost.accept("/api/v1/camera/record/stop", "{}"));

        ScrollView sc = new ScrollView(this);
        sc.addView(box);
        new AlertDialog.Builder(this)
                .setTitle("Headless / Vlog: " + (label == null ? "Pixel" : label))
                .setView(sc)
                .setNeutralButton("Rung tìm máy", (d, w) -> execPost.accept("/api/v1/system/haptic", "{\"pattern\":\"locate\"}"))
                .setPositiveButton("Đóng", null)
                .show();
    }

    private String applianceHttpRequest(String method, String host, int port, String path, String token, String body) throws Exception {
        java.net.URL url = new java.net.URL("http://" + host + ":" + port + path);
        java.net.HttpURLConnection conn = (java.net.HttpURLConnection) url.openConnection();
        conn.setConnectTimeout(4500);
        conn.setReadTimeout(8000);
        conn.setRequestMethod(method);
        if (token != null && !token.isEmpty()) {
            conn.setRequestProperty("Authorization", "Bearer " + token);
        }
        if ("POST".equals(method) && body != null) {
            conn.setDoOutput(true);
            conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
            byte[] bb = body.getBytes(java.nio.charset.StandardCharsets.UTF_8);
            try (java.io.OutputStream out = conn.getOutputStream()) {
                out.write(bb);
            }
        }
        int code = conn.getResponseCode();
        java.io.InputStream in = (code >= 400) ? conn.getErrorStream() : conn.getInputStream();
        if (in == null) return "HTTP " + code;
        java.io.ByteArrayOutputStream baos = new java.io.ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        int n;
        while ((n = in.read(buf)) != -1) baos.write(buf, 0, n);
        in.close();
        String txt = baos.toString("UTF-8");
        if (txt.length() > 600) txt = txt.substring(0, 600) + "...";
        return "HTTP " + code + "\n" + txt;
    }

    private byte[] applianceHttpBytes(String host, int port, String path, String token) throws Exception {
        java.net.URL url = new java.net.URL("http://" + host + ":" + port + path);
        java.net.HttpURLConnection conn = (java.net.HttpURLConnection) url.openConnection();
        conn.setConnectTimeout(4500);
        conn.setReadTimeout(8000);
        if (token != null && !token.isEmpty()) {
            conn.setRequestProperty("Authorization", "Bearer " + token);
        }
        int code = conn.getResponseCode();
        if (code != 200) throw new IllegalStateException("HTTP " + code);
        try (java.io.InputStream in = conn.getInputStream();
             java.io.ByteArrayOutputStream baos = new java.io.ByteArrayOutputStream()) {
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) != -1) baos.write(buf, 0, n);
            return baos.toByteArray();
        }
    }

    private void showBtHidDialog() {
        if (!BluetoothHidController.isSupported()) {
            Toast.makeText(this, "Máy này không hỗ trợ Bluetooth HID (cần Android 9+).", Toast.LENGTH_SHORT).show();
            return;
        }
        TextView status = new TextView(this);
        status.setTextColor(0xFF93C5FD);
        status.setTextSize(12);
        status.setText("Trạng thái: Chưa nối HID (0 cần ADB/Root — dùng mở PIN Google Wallet & DeX)");
        if (btHid == null) {
            btHid = new BluetoothHidController(this, (msg, connected) -> mainHandler.post(() -> status.setText(msg)));
        }
        if (!btHid.hasConnectPermission()) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                requestPermissions(new String[] { android.Manifest.permission.BLUETOOTH_CONNECT }, AgentDashboardController.REQ_AGENT_PERMS);
            }
            Toast.makeText(this, "Hãy cấp quyền BLUETOOTH_CONNECT rồi mở lại.", Toast.LENGTH_SHORT).show();
            return;
        }

        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(12), dp(16), dp(8));
        box.addView(status);

        List<android.bluetooth.BluetoothDevice> bonded = btHid.getBondedDevices();
        if (bonded.isEmpty()) {
            TextView empty = new TextView(this);
            empty.setText("Chưa có thiết bị Bluetooth đã ghép nối. Hãy pair trong Settings → Bluetooth trước.");
            empty.setTextColor(TEXT_SECONDARY);
            empty.setPadding(0, dp(8), 0, dp(8));
            box.addView(empty);
        } else {
            for (android.bluetooth.BluetoothDevice dev : bonded) {
                String label;
                try {
                    label = (dev.getName() != null && !dev.getName().isEmpty() ? dev.getName() : dev.getAddress())
                            + " (" + dev.getAddress() + ")";
                } catch (SecurityException e) {
                    continue;
                }
                Button b = makePillButton("Nối: " + label, R.drawable.ic_ui_link, ACCENT_BLUE, TEXT_PRIMARY);
                b.setOnClickListener(v -> btHid.connect(dev.getAddress()));
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(36));
                lp.topMargin = dp(4);
                box.addView(b, lp);
            }
        }

        EditText pinIn = new EditText(this);
        pinIn.setHint("Nhập PIN mở khóa hoặc văn bản (ASCII)");
        pinIn.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
        pinIn.setTextColor(TEXT_PRIMARY);
        pinIn.setHintTextColor(TEXT_SECONDARY);
        box.addView(pinIn);

        Button sendBtn = makePillButton("Gửi văn bản + Enter", R.drawable.ic_ui_keyboard, 0xFF0F766E, TEXT_PRIMARY);
        sendBtn.setOnClickListener(v -> {
            final String txt = pinIn.getText().toString();
            bgPool.execute(() -> btHid.sendText(txt, true));
            pinIn.setText("");
        });
        box.addView(sendBtn);

        LinearLayout padRow = new LinearLayout(this);
        padRow.setOrientation(LinearLayout.HORIZONTAL);
        padRow.setPadding(0, dp(8), 0, 0);
        Button mLeft = makePillButton("Click trái", R.drawable.ic_ui_crosshair, ACCENT_SLATE, TEXT_PRIMARY);
        mLeft.setOnClickListener(v -> bgPool.execute(() -> {
            btHid.sendMouseMove(0, 0, 1, 0);
            btHid.sendMouseMove(0, 0, 0, 0);
        }));
        Button mRight = makePillButton("Click phải", R.drawable.ic_ui_crosshair, ACCENT_SLATE, TEXT_PRIMARY);
        mRight.setOnClickListener(v -> bgPool.execute(() -> {
            btHid.sendMouseMove(0, 0, 2, 0);
            btHid.sendMouseMove(0, 0, 0, 0);
        }));
        Button mEsc = makePillButton("ESC", R.drawable.ic_ui_arrow_left, ACCENT_SLATE, TEXT_PRIMARY);
        mEsc.setOnClickListener(v -> bgPool.execute(() -> btHid.sendKeycode(0x29, 0)));
        LinearLayout.LayoutParams lpm = new LinearLayout.LayoutParams(0, dp(34), 1.0f);
        lpm.rightMargin = dp(4);
        padRow.addView(mLeft, lpm);
        LinearLayout.LayoutParams lpm2 = new LinearLayout.LayoutParams(0, dp(34), 1.0f);
        lpm2.rightMargin = dp(4);
        padRow.addView(mRight, lpm2);
        padRow.addView(mEsc, new LinearLayout.LayoutParams(0, dp(34), 1.0f));
        box.addView(padRow);

        ScrollView sc = new ScrollView(this);
        sc.addView(box);
        new AlertDialog.Builder(this)
                .setTitle("Chuột / Bàn phím Bluetooth HID")
                .setView(sc)
                .setNegativeButton("Ngắt HID", (d, w) -> {
                    if (btHid != null) btHid.disconnect();
                })
                .setPositiveButton("Đóng", null)
                .show();
    }

    private void sendClipboardToPeer(ContinuityPeer.PeerInfo peer) {
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm == null || !cm.hasPrimaryClip()) {
            Toast.makeText(this, "Clipboard máy này đang trống", Toast.LENGTH_SHORT).show();
            return;
        }
        ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return;
        CharSequence cs = clip.getItemAt(0).coerceToText(this);
        if (cs == null || cs.length() == 0) return;
        final String text = cs.toString();
        bgPool.execute(() -> {
            try {
                if (continuity != null) {
                    continuity.sendClipboardToPeer(peer, text);
                }
                mainHandler.post(() -> Toast.makeText(this, "Đã gửi clipboard tới " + peer.name, Toast.LENGTH_SHORT).show());
            } catch (Throwable t) {
                mainHandler.post(() -> Toast.makeText(this, "Lỗi gửi clipboard: " + t.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_SCAN_QR && resultCode == RESULT_OK && data != null) {
            String raw = data.getStringExtra(QrScanActivity.EXTRA_QR_RESULT);
            if (raw != null && !raw.trim().isEmpty()) {
                handleScannedQrPayload(raw.trim());
            }
            return;
        }
        if (requestCode == REQ_PICK_CONTINUITY_FILE && resultCode == RESULT_OK
                && data != null && data.getData() != null && pendingContinuityPeer != null) {
            final ContinuityPeer.PeerInfo peer = pendingContinuityPeer;
            pendingContinuityPeer = null;
            final Uri uri = data.getData();
            Toast.makeText(this, "Đang gửi tệp tới " + peer.name + "...", Toast.LENGTH_SHORT).show();
            bgPool.execute(() -> {
                try {
                    String name = VmSessionService.queryDisplayName(this, uri);
                    long size = VmSessionService.queryFileSize(this, uri);
                    if (size >= 0) {
                        try (InputStream in = getContentResolver().openInputStream(uri)) {
                            if (in == null) throw new IllegalStateException("Không đọc được tệp");
                            continuity.sendFile(peer.ip, peer.tcpPort, name, size, in);
                        }
                    } else {
                        byte[] bytes = VmSessionService.readUriBytes(this, uri);
                        continuity.sendFile(peer.ip, peer.tcpPort, name, bytes.length, new ByteArrayInputStream(bytes));
                    }
                    mainHandler.post(() -> Toast.makeText(this, "Đã gửi " + name + " -> " + peer.name, Toast.LENGTH_LONG).show());
                } catch (Throwable t) {
                    mainHandler.post(() -> Toast.makeText(this, "Lỗi gửi tệp: " + t.getMessage(), Toast.LENGTH_LONG).show());
                }
            });
        }
    }

    private void updateVpnBanner(
            boolean vpnOn,
            int onlineCount,
            boolean anyVpnBlocked,
            boolean anyAgentAlive,
            boolean anyMeshReturnBlocked
    ) {
        if (vpnBadgeLabel == null) return;
        if (!vpnOn && !(onlineCount == 0 && (anyAgentAlive || anyMeshReturnBlocked))) {
            vpnBadgeLabel.setVisibility(View.GONE);
            return;
        }
        GradientDrawable vpnBg = new GradientDrawable();
        vpnBg.setCornerRadius(dp(10));
        if (vpnOn && anyVpnBlocked) {
            vpnBadgeLabel.setText("VPN đang chặn kết nối LAN (EPERM) — hãy tắt VPN hoặc thêm Omni-Cute vào 'Bypass LAN / Split Tunnel' trong app VPN");
            vpnBadgeLabel.setTextColor(COLOR_WARN);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_alert_triangle, 15, COLOR_WARN);
            vpnBg.setColor(0x1AF59E0B);
            vpnBg.setStroke(dp(1), 0x44F59E0B);
        } else if (anyMeshReturnBlocked) {
            String vpnNote = vpnOn ? " (và bật 'Bypass LAN' nếu dùng VPN)" : "";
            vpnBadgeLabel.setText("Thấy OmniAgent qua UDP nhưng Router/Mesh Wi-Fi đang chặn gói phản hồi từ máy nguồn — mở Omni-Cute trên Mac/PC cùng Wi-Fi để tự động bật LAN Relay, hoặc tắt Wi-Fi modem FPT" + vpnNote);
            vpnBadgeLabel.setTextColor(COLOR_WARN);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_alert_triangle, 15, COLOR_WARN);
            vpnBg.setColor(0x1AF59E0B);
            vpnBg.setStroke(dp(1), 0x44F59E0B);
        } else if (vpnOn && onlineCount == 0 && anyAgentAlive) {
            vpnBadgeLabel.setText("Thấy OmniAgent trên Wi-Fi (:5567) nhưng VPN chặn TCP :5555 — hãy bật 'Bypass LAN / Loại trừ Omni-Cute' trong app VPN");
            vpnBadgeLabel.setTextColor(COLOR_WARN);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_alert_triangle, 15, COLOR_WARN);
            vpnBg.setColor(0x1AF59E0B);
            vpnBg.setStroke(dp(1), 0x44F59E0B);
        } else if (vpnOn && onlineCount > 0) {
            vpnBadgeLabel.setText("Đang bật VPN — đã tự định tuyến LAN trực tiếp qua Wi-Fi");
            vpnBadgeLabel.setTextColor(COLOR_ONLINE);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_shield, 15, COLOR_ONLINE);
            vpnBg.setColor(0x1A22C55E);
            vpnBg.setStroke(dp(1), 0x4422C55E);
        } else if (vpnOn) {
            vpnBadgeLabel.setText("Đang bật VPN & chưa thấy máy — thử bật 'Bypass LAN' trong VPN hoặc kiểm tra Wi-Fi");
            vpnBadgeLabel.setTextColor(COLOR_WARN);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_alert_triangle, 15, COLOR_WARN);
            vpnBg.setColor(0x1AF59E0B);
            vpnBg.setStroke(dp(1), 0x44F59E0B);
        } else {
            vpnBadgeLabel.setText("Thấy OmniAgent (:5567) nhưng TCP chưa vào được — kiểm tra Wi-Fi (tránh AP Isolation / 2 modem cùng SSID) hoặc bấm Quét lại");
            vpnBadgeLabel.setTextColor(COLOR_WARN);
            UiIcons.applyStartIcon(vpnBadgeLabel, R.drawable.ic_ui_alert_triangle, 15, COLOR_WARN);
            vpnBg.setColor(0x1AF59E0B);
            vpnBg.setStroke(dp(1), 0x44F59E0B);
        }
        vpnBadgeLabel.setBackground(vpnBg);
        vpnBadgeLabel.setVisibility(View.VISIBLE);
    }

    private void renderDevices(List<DeviceStore.SavedDevice> devices) {
        deviceListContainer.removeAllViews();
        if (devices.isEmpty()) {
            TextView empty = new TextView(this);
            empty.setText("Chưa có thiết bị nào. Cài Omni Agent trên máy kia hoặc bấm '+ Thêm' để nhập IP Wi-Fi ADB.");
            empty.setTextColor(TEXT_SECONDARY);
            empty.setPadding(dp(8), dp(16), dp(8), dp(8));
            deviceListContainer.addView(empty);
            int hidden = store.getDismissedCount();
            if (hidden > 0) {
                Button restoreBtn = makePillButton(
                        "Hiện lại thiết bị đã xóa (" + hidden + ")",
                        R.drawable.ic_ui_refresh_cw,
                        ACCENT_SLATE,
                        TEXT_PRIMARY
                );
                restoreBtn.setOnClickListener(v -> {
                    store.clearDismissedDevices();
                    refreshAllDevices(true);
                });
                LinearLayout.LayoutParams lpRestore = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, dp(36));
                lpRestore.gravity = Gravity.CENTER_HORIZONTAL;
                lpRestore.topMargin = dp(4);
                lpRestore.bottomMargin = dp(12);
                deviceListContainer.addView(restoreBtn, lpRestore);
            }
            return;
        }

        for (DeviceStore.SavedDevice d : devices) {
            LinearLayout card = makeCardLayout(BG_CARD);
            LinearLayout.LayoutParams lpCard = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lpCard.bottomMargin = dp(10);
            card.setLayoutParams(lpCard);

            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);

            // Left rounded phone vector badge matching Mac card
            FrameLayout phoneBadge = new FrameLayout(this);
            GradientDrawable badgeBg = new GradientDrawable();
            badgeBg.setCornerRadius(dp(10));
            boolean viaAware = d.online && d.isViaAware();
            boolean viaRelay = d.online && !viaAware && (d.isViaRelay() || "lan_v2".equals(d.transportMode) || "cloud_v2".equals(d.transportMode));
            boolean warnBeacon = !d.online && d.agentBeaconAlive;
            int statusColor = viaRelay ? COLOR_RELAY : (d.online ? COLOR_ONLINE : (warnBeacon ? COLOR_WARN : COLOR_OFFLINE));
            badgeBg.setColor(viaRelay ? 0x1A38BDF8 : (d.online ? 0x1A22C55E : (warnBeacon ? 0x1AF59E0B : 0x14FFFFFF)));
            badgeBg.setStroke(dp(1), viaRelay ? 0x6638BDF8 : (d.online ? 0x6622C55E : (warnBeacon ? 0x66F59E0B : 0x22FFFFFF)));
            phoneBadge.setBackground(badgeBg);

            ImageView handsetIcon = UiIcons.makeIconView(
                    this,
                    R.drawable.ic_ui_smartphone,
                    20,
                    statusColor
            );
            FrameLayout.LayoutParams lpBody = new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER);
            phoneBadge.addView(handsetIcon, lpBody);

            LinearLayout.LayoutParams lpPhone = new LinearLayout.LayoutParams(dp(38), dp(38));
            lpPhone.rightMargin = dp(12);
            row.addView(phoneBadge, lpPhone);

            LinearLayout infoCol = new LinearLayout(this);
            infoCol.setOrientation(LinearLayout.VERTICAL);

            // Line 1: Title + compact Status pill (never clips on Fold narrow cover screen)
            LinearLayout titleRow = new LinearLayout(this);
            titleRow.setOrientation(LinearLayout.HORIZONTAL);
            titleRow.setGravity(Gravity.CENTER_VERTICAL);

            TextView nameView = new TextView(this);
            nameView.setText(d.name);
            nameView.setTextColor(TEXT_PRIMARY);
            nameView.setTextSize(15.5f);
            nameView.setSingleLine(true);
            nameView.setEllipsize(TextUtils.TruncateAt.END);
            nameView.setTypeface(Typeface.DEFAULT_BOLD);
            titleRow.addView(nameView, new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

            TextView statusBadge = new TextView(this);
            String badgeText;
            if (viaAware) {
                badgeText = "  ● P2P Aware";
            } else if ("cloud_v2".equals(d.transportMode)) {
                badgeText = "  ● Cloud";
            } else if ("lan_v2".equals(d.transportMode)) {
                badgeText = "  ● Relay v2";
            } else if (viaRelay) {
                badgeText = "  ● Relay";
            } else if (d.online) {
                badgeText = d.isDiscoveredAgent() ? "  ● Ready" : "  ● Online";
            } else {
                badgeText = warnBeacon ? "  ● Chặn TCP" : "  ● Offline";
            }
            statusBadge.setText(badgeText);
            statusBadge.setTextColor(statusColor);
            statusBadge.setTextSize(12);
            statusBadge.setSingleLine(true);
            statusBadge.setTypeface(Typeface.DEFAULT_BOLD);
            titleRow.addView(statusBadge, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            infoCol.addView(titleRow);

            // Line 2: Android 12 • 192.168.1.196 • OmniAgent (or P2P Aware / qua <RelayName>)
            String addr = DeviceStore.isSyntheticAgentIp(d.ip)
                    ? (d.peerId != null && !d.peerId.isEmpty() ? d.peerId : "Remote")
                    : ((d.port == 5555) ? d.ip : (d.ip + ":" + d.port));
            String svcTag;
            if (viaAware) {
                svcTag = "Wi-Fi Aware P2P";
            } else if ("cloud_v2".equals(d.transportMode)) {
                svcTag = "qua Cloud Relay";
            } else if (viaRelay) {
                String rn = (d.relayName != null && !d.relayName.isEmpty()) ? d.relayName : d.relayHost;
                svcTag = "qua " + rn;
            } else {
                svcTag = d.isDiscoveredAgent() ? "OmniAgent" : "Wi-Fi";
            }
            String metaLine = (d.androidVersion != null && !d.androidVersion.isEmpty())
                    ? (d.androidVersion + " • " + addr + " • " + svcTag)
                    : (addr + " • " + svcTag);
            TextView ipView = new TextView(this);
            ipView.setText(metaLine);
            ipView.setTextColor(TEXT_SECONDARY);
            ipView.setTextSize(12.0f);
            ipView.setSingleLine(true);
            ipView.setEllipsize(TextUtils.TruncateAt.END);
            ipView.setPadding(0, dp(4), 0, 0);
            infoCol.addView(ipView);

            row.addView(infoCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

            Button openBtn = makePillButton("Kết nối", ACCENT_BLUE, TEXT_PRIMARY);
            openBtn.setOnClickListener(v -> launchMirror(d));
            LinearLayout.LayoutParams lpOpen = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, dp(38));
            lpOpen.leftMargin = dp(8);
            lpOpen.rightMargin = dp(6);
            row.addView(openBtn, lpOpen);

            Button menuBtn = makePillButton("⋮", ACCENT_SLATE, TEXT_PRIMARY);
            menuBtn.setOnClickListener(v -> showDeviceMenu(v, d));
            row.addView(menuBtn, new LinearLayout.LayoutParams(dp(38), dp(38)));

            card.addView(row);
            deviceListContainer.addView(card);
        }
    }

    private void showDeviceMenu(View anchor, DeviceStore.SavedDevice d) {
        PopupMenu popup = new PopupMenu(this, anchor);
        popup.getMenu().add(0, 1, 0, "Quét lại Wi-Fi (:5555)");
        popup.getMenu().add(0, 2, 1, "Ghim ra màn hình chính");
        popup.getMenu().add(0, 7, 2, "Hiển thị QR chia sẻ");
        popup.getMenu().add(0, 3, 3, "Sửa IP / Cổng");
        popup.getMenu().add(0, 4, 4, "Reset độ phân giải gốc");
        popup.getMenu().add(0, 5, 5, "Khởi động lại " + d.name);
        popup.getMenu().add(0, 6, 6, "Xóa khỏi danh sách");

        popup.setOnMenuItemClickListener(item -> {
            switch (item.getItemId()) {
                case 1:
                    refreshAllDevices(true);
                    return true;
                case 2:
                    pinVmShortcut(d);
                    return true;
                case 7:
                    showDeviceQrDialog(d);
                    return true;
                case 3:
                    showAddDeviceDialog(d);
                    return true;
                case 4:
                    runQuickAdbShell(d, "wm size reset; wm density reset; wm user-rotation free; cmd overlay disable com.android.internal.display.cutout.emulation.noCutout || true",
                            "Đã reset " + d.name + " về màn hình gốc");
                    return true;
                case 5:
                    new AlertDialog.Builder(this)
                            .setTitle("Khởi động lại " + d.name + "?")
                            .setMessage("Omni Agent sẽ tự bật lại ADB Wi-Fi sau khi máy khởi động xong.")
                            .setPositiveButton("Khởi động lại", (dlg, w) ->
                                    runQuickAdbShell(d, "svc power reboot || reboot", "Đang khởi động lại " + d.name + "..."))
                            .setNegativeButton("Hủy", null)
                            .show();
                    return true;
                case 6:
                    store.removeDevice(d.id);
                    Toast.makeText(this, "Đã xóa " + d.name, Toast.LENGTH_SHORT).show();
                    refreshAllDevices(false);
                    return true;
                default:
                    return false;
            }
        });
        popup.show();
    }

    private void pinVmShortcut(DeviceStore.SavedDevice d) {
        if (Build.VERSION.SDK_INT < 26) {
            Toast.makeText(this, "Android 8.0+ mới hỗ trợ ghim shortcut", Toast.LENGTH_SHORT).show();
            return;
        }
        ShortcutManager sm = getSystemService(ShortcutManager.class);
        if (sm == null || !sm.isRequestPinShortcutSupported()) {
            Toast.makeText(this, "Launcher hiện tại không hỗ trợ ghim shortcut", Toast.LENGTH_SHORT).show();
            return;
        }
        Intent launch = new Intent(this, MainActivity.class);
        launch.setAction(Intent.ACTION_VIEW);
        launch.putExtra(EXTRA_AUTO_LAUNCH_IP, d.ip);
        launch.putExtra(EXTRA_AUTO_LAUNCH_PORT, d.port);
        launch.putExtra(EXTRA_AUTO_LAUNCH_NAME, d.name);

        int iconId = getResources().getIdentifier("ic_launcher", "drawable", getPackageName());
        Icon icon = iconId != 0
                ? Icon.createWithResource(this, iconId)
                : Icon.createWithResource(this, android.R.drawable.sym_def_app_icon);

        ShortcutInfo info = new ShortcutInfo.Builder(this, "vm_" + d.id)
                .setShortLabel(d.name + " VM")
                .setLongLabel("Mở máy ảo " + d.name)
                .setIcon(icon)
                .setIntent(launch)
                .build();
        sm.requestPinShortcut(info, null);
        Toast.makeText(this, "Đã gửi yêu cầu ghim " + d.name + " VM ra màn hình chính", Toast.LENGTH_SHORT).show();
    }

    private static boolean matchesAgent(DeviceStore.SavedDevice d, String agentId, String agentName) {
        if (d == null) return false;
        if (agentId != null && !agentId.isEmpty() && agentId.equals(d.peerId)) {
            return true;
        }
        return (d.peerId == null || d.peerId.isEmpty())
                && agentName != null && !agentName.isEmpty()
                && agentName.equalsIgnoreCase(d.name);
    }

    private static OmniAwareClient.AwarePeer findMatchingAwarePeer(
            DeviceStore.SavedDevice d,
            List<OmniAwareClient.AwarePeer> awarePeers
    ) {
        if (d == null || awarePeers == null) return null;
        for (OmniAwareClient.AwarePeer ap : awarePeers) {
            if (matchesAgent(d, ap.deviceId, ap.name)) {
                return ap;
            }
        }
        return null;
    }

    private static DiscoveredV2Agent findMatchingV2Agent(
            DeviceStore.SavedDevice d,
            List<DiscoveredV2Agent> agents
    ) {
        if (d == null || agents == null) return null;
        for (DiscoveredV2Agent ag : agents) {
            if (matchesAgent(d, ag.agent.deviceId, ag.agent.name)) {
                return ag;
            }
        }
        return null;
    }

    private void runQuickAdbShell(DeviceStore.SavedDevice d, String cmd, String doneToast) {
        bgPool.execute(() -> {
            try {
                AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());
                AdbTcpClient client = null;
                String aid = (d.relayAgentId != null && !d.relayAgentId.isEmpty()) ? d.relayAgentId : d.peerId;
                if (d.isViaAware()) {
                    OmniAwareClient aware = VmSessionService.getSharedAwareClient();
                    OmniAwareClient.AwarePeer ap = aware != null ? aware.findPeer(aid, d.name) : null;
                    if (ap != null) {
                        try {
                            client = AdbTcpClient.connectWithSocketConnector(
                                    () -> aware.openTunnel(ap, d.port, 6000), crypto, 15_000, null);
                        } catch (IOException ignored) {}
                    }
                }
                if (client == null && ("lan_v2".equals(d.transportMode) || "cloud_v2".equals(d.transportMode))
                        && d.isViaRelay() && !aid.isEmpty()) {
                    try {
                        client = AdbTcpClient.connectViaRelayAgent(
                                d.relayHost, d.relayPort, d.relayToken, aid, d.port, crypto, 15_000, null, wifiHelper);
                    } catch (IOException ignored) {}
                }
                if (client == null && d.isViaRelay() && !DeviceStore.isSyntheticAgentIp(d.ip)) {
                    try {
                        client = AdbTcpClient.connectViaRelay(
                                d.relayHost, d.relayPort, d.ip, d.port, crypto, 15_000, null, wifiHelper);
                    } catch (IOException ignored) {}
                }
                if (client == null) {
                    if (!DeviceStore.isSyntheticAgentIp(d.ip)) {
                        try {
                            client = AdbTcpClient.connect(d.ip, d.port, crypto, 15_000, null, wifiHelper);
                        } catch (IOException directErr) {
                            List<ContinuityPeer.PeerInfo> rps = (continuity != null)
                                    ? continuity.getRelayPeers() : Collections.emptyList();
                            for (ContinuityPeer.PeerInfo rp : rps) {
                                if (d.ip.equals(rp.ip)) continue;
                                try {
                                    client = AdbTcpClient.connectViaRelay(
                                            rp.ip, rp.relayPort, d.ip, d.port, crypto, 15_000, null, wifiHelper);
                                    break;
                                } catch (IOException ignored) {}
                            }
                            if (client == null) throw directErr;
                        }
                    } else {
                        throw new IOException("Không tìm thấy tuyến P2P/Relay tới " + d.name);
                    }
                }
                try (AdbTcpClient c = client) {
                    c.execShellCommand(cmd, 5000L);
                }
                mainHandler.post(() -> Toast.makeText(this, doneToast, Toast.LENGTH_SHORT).show());
            } catch (Throwable t) {
                mainHandler.post(() -> Toast.makeText(this, "Lỗi ADB: " + t.getMessage(), Toast.LENGTH_SHORT).show());
            }
        });
    }

    private void launchMirror(DeviceStore.SavedDevice d) {
        Intent it = new Intent(this, MirrorActivity.class);
        it.putExtra(MirrorActivity.EXTRA_NAME, d.name);
        it.putExtra(MirrorActivity.EXTRA_IP, d.ip);
        it.putExtra(MirrorActivity.EXTRA_PORT, d.port);
        String effAgentId = (d.relayAgentId != null && !d.relayAgentId.isEmpty())
                ? d.relayAgentId
                : (d.peerId != null ? d.peerId : "");
        it.putExtra(MirrorActivity.EXTRA_AGENT_ID, effAgentId);
        if (d.transportMode != null && !d.transportMode.isEmpty()) {
            it.putExtra(MirrorActivity.EXTRA_TRANSPORT_MODE, d.transportMode);
        }
        if (d.relayToken != null && !d.relayToken.isEmpty()) {
            it.putExtra(MirrorActivity.EXTRA_RELAY_TOKEN, d.relayToken);
        }
        if (d.isViaRelay()) {
            it.putExtra(MirrorActivity.EXTRA_RELAY_HOST, d.relayHost);
            it.putExtra(MirrorActivity.EXTRA_RELAY_PORT, d.relayPort);
            it.putExtra(MirrorActivity.EXTRA_RELAY_NAME, d.relayName);
        }
        startActivity(it);
    }

    private void launchMulticastWatch(String group, int vPort, int aPort) {
        Intent it = new Intent(this, MirrorActivity.class);
        it.putExtra(MirrorActivity.EXTRA_MULTICAST_WATCH, true);
        it.putExtra(MirrorActivity.EXTRA_MCAST_GROUP, group);
        it.putExtra(MirrorActivity.EXTRA_MCAST_VPORT, vPort);
        it.putExtra(MirrorActivity.EXTRA_MCAST_APORT, aPort);
        it.putExtra(MirrorActivity.EXTRA_NAME, "Multicast 1→N");
        startActivity(it);
    }

    private String formatMulticastSummary(DeviceStore.Prefs p) {
        return p.multicastGroup + ":" + p.multicastVideoPort + " / Audio :" + p.multicastAudioPort + " • Không cần ADB";
    }

    private void showMulticastConfigDialog() {
        DeviceStore.Prefs cur = store.loadPrefs();
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(20), dp(12), dp(20), dp(4));

        EditText groupInput = new EditText(this);
        groupInput.setHint("Multicast Group IPv4 (VD: 239.255.42.1)");
        groupInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        groupInput.setText(cur.multicastGroup);
        form.addView(groupInput);

        EditText vPortInput = new EditText(this);
        vPortInput.setHint("Cổng Video UDP (mặc định 5600)");
        vPortInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        vPortInput.setText(String.valueOf(cur.multicastVideoPort));
        form.addView(vPortInput);

        EditText aPortInput = new EditText(this);
        aPortInput.setHint("Cổng Audio UDP (mặc định 5601)");
        aPortInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        aPortInput.setText(String.valueOf(cur.multicastAudioPort));
        form.addView(aPortInput);

        new AlertDialog.Builder(this)
                .setTitle("Cấu hình LAN Multicast 1→N")
                .setView(form)
                .setPositiveButton("Lưu", (dlg, w) -> {
                    String g = groupInput.getText().toString().trim();
                    if (ControlClient.parseIpv4BE(g) == 0) {
                        Toast.makeText(this, "Địa chỉ Multicast không hợp lệ", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    int vp = ControlClient.DEFAULT_MCAST_VIDEO_PORT;
                    int ap = ControlClient.DEFAULT_MCAST_AUDIO_PORT;
                    try { vp = Integer.parseInt(vPortInput.getText().toString().trim()); } catch (NumberFormatException ignored) {}
                    try { ap = Integer.parseInt(aPortInput.getText().toString().trim()); } catch (NumberFormatException ignored) {}
                    if (vp <= 0 || vp > 65535 || ap <= 0 || ap > 65535) {
                        Toast.makeText(this, "Cổng UDP không hợp lệ", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    DeviceStore.Prefs p = store.loadPrefs();
                    p.multicastGroup = g;
                    p.multicastVideoPort = vp;
                    p.multicastAudioPort = ap;
                    store.savePrefs(p);
                    if (mcastSummaryLabel != null) {
                        mcastSummaryLabel.setText(formatMulticastSummary(p));
                    }
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void showAddDeviceDialog(DeviceStore.SavedDevice existing) {
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(20), dp(12), dp(20), dp(4));

        EditText nameInput = new EditText(this);
        nameInput.setHint("Tên máy (VD: Android VM)");
        nameInput.setText(existing != null ? existing.name : "");
        form.addView(nameInput);

        EditText ipInput = new EditText(this);
        ipInput.setHint("Địa chỉ IP (VD: 192.168.1.100)");
        ipInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        ipInput.setText(existing != null ? existing.ip : "");
        form.addView(ipInput);

        EditText portInput = new EditText(this);
        portInput.setHint("Cổng ADB (mặc định 5555)");
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        portInput.setText(existing != null ? String.valueOf(existing.port) : "5555");
        form.addView(portInput);

        AlertDialog.Builder addDlg = new AlertDialog.Builder(this)
                .setTitle(existing != null ? "Sửa thiết bị" : "Thêm thiết bị Wi-Fi ADB")
                .setView(form)
                .setPositiveButton("Lưu", (dlg, which) -> {
                    String name = nameInput.getText().toString().trim();
                    String ip = ipInput.getText().toString().trim();
                    String portStr = portInput.getText().toString().trim();
                    int port = 5555;
                    try {
                        port = Integer.parseInt(portStr);
                    } catch (NumberFormatException ignored) {}
                    if (ip.isEmpty() || port <= 0 || port > 65535) {
                        Toast.makeText(this, "IP hoặc cổng không hợp lệ", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    if (existing != null) {
                        store.removeDevice(existing.id);
                    }
                    store.upsertDevice(name, ip, port);
                    refreshAllDevices(false);
                })
                .setNegativeButton("Hủy", null);
        if (existing == null) {
            addDlg.setNeutralButton("Ghép nối Wi-Fi (12+)", (dlg, which) -> showWirelessPairingDialog(null, null));
        }
        addDlg.show();
    }

    private void handleScannedQrPayload(String raw) {
        OmniPairCode parsed = OmniPairCode.parse(raw);
        if (parsed == null) {
            Toast.makeText(this, "Mã QR không hợp lệ", Toast.LENGTH_SHORT).show();
            return;
        }
        switch (parsed.kind) {
            case OMNI_PAIR: {
                if (!parsed.relayHost.isEmpty() && parsed.relayPort > 0) {
                    DeviceStore.Prefs p = store.loadPrefs();
                    p.cloudRelayHost = parsed.relayHost;
                    p.cloudRelayPort = parsed.relayPort;
                    if (!parsed.relayToken.isEmpty()) p.cloudRelayToken = parsed.relayToken;
                    store.savePrefs(p);
                    if (p2pRelayBtn != null) {
                        p2pRelayBtn.setText(formatP2pRelayLabel(p));
                    }
                }
                String devIp = !parsed.ip.isEmpty() ? parsed.ip : (!parsed.p2pIp.isEmpty() ? parsed.p2pIp : "");
                String devName = !parsed.name.isEmpty()
                        ? parsed.name
                        : (!devIp.isEmpty() ? ("Android (" + devIp + ")") : parsed.id);
                if (!devIp.isEmpty()) {
                    store.upsertDevice(devName, devIp, parsed.adbPort);
                    if (continuity != null && !DeviceStore.isSyntheticAgentIp(devIp)) {
                        continuity.addHintIp(devIp);
                    }
                }
                if (!parsed.id.isEmpty()) {
                    store.upsertDiscoveredRemoteAgent(parsed.id, devName, devIp, parsed.adbPort, parsed.pxdrPort, true);
                }
                if (!parsed.p2pSsid.isEmpty() && !parsed.p2pPass.isEmpty() && parsed.ip.isEmpty()) {
                    joinWifiDirectAndConnect(devName, parsed.p2pSsid, parsed.p2pPass,
                            parsed.p2pIp.isEmpty() ? "192.168.49.1" : parsed.p2pIp, parsed.adbPort);
                    return;
                }
                DeviceStore.SavedDevice target = new DeviceStore.SavedDevice(
                        DeviceStore.deviceKey(devIp.isEmpty() ? ("agent:" + parsed.id) : devIp, parsed.adbPort),
                        devName,
                        devIp.isEmpty() ? ("agent:" + parsed.id) : devIp,
                        parsed.adbPort,
                        System.currentTimeMillis(),
                        "",
                        parsed.id,
                        "agent",
                        "android",
                        parsed.pxdrPort
                );
                target.relayAgentId = parsed.id;
                if (!parsed.relayHost.isEmpty() && parsed.relayPort > 0) {
                    target.relayHost = parsed.relayHost;
                    target.relayPort = parsed.relayPort;
                    target.relayToken = parsed.relayToken;
                    target.relayName = "Cloud Relay";
                }
                if (parsed.awareEnabled) {
                    target.transportMode = "aware";
                }
                Toast.makeText(this, "Đã ghép nối QR: " + devName, Toast.LENGTH_SHORT).show();
                refreshAllDevices(false);
                launchMirror(target);
                break;
            }
            case DIRECT_IP: {
                String name = "Android (" + parsed.ip + ")";
                store.upsertDevice(name, parsed.ip, parsed.adbPort);
                if (continuity != null) {
                    continuity.addHintIp(parsed.ip);
                }
                DeviceStore.SavedDevice target = new DeviceStore.SavedDevice(
                        DeviceStore.deviceKey(parsed.ip, parsed.adbPort),
                        name, parsed.ip, parsed.adbPort, System.currentTimeMillis());
                Toast.makeText(this, "Đã thêm " + parsed.ip + ":" + parsed.adbPort, Toast.LENGTH_SHORT).show();
                refreshAllDevices(false);
                launchMirror(target);
                break;
            }
            case WIFI_P2P: {
                joinWifiDirectAndConnect(parsed.name, parsed.p2pSsid, parsed.p2pPass, "192.168.49.1", 5555);
                break;
            }
            case ADB_TLS_PAIR: {
                if (AndroidTlsKeyExporter.isSupported()) {
                    showWirelessPairingDialog(parsed.adbTlsService, parsed.adbTlsPassword);
                } else {
                    new AlertDialog.Builder(this)
                            .setTitle("Ghép nối Wireless Debugging cần Android 12+")
                            .setMessage("Thiết bị điều khiển này đang chạy Android API " + Build.VERSION.SDK_INT
                                    + " (Android 8–11). Ghép nối trực tiếp SPAKE2 qua mã QR WIFI:T:ADB ("
                                    + parsed.adbTlsService
                                    + ") yêu cầu Android 12+ (API 31) để dùng API công khai SSLSockets.exportKeyingMaterial.\n\n"
                                    + "Giải pháp thay thế không cần PC: mở app Omni-Cute → tab 'Máy nguồn (Agent)' trên điện thoại nguồn để tạo mã Quick-Connect QR (omnicute://pair), hoặc kết nối trực tiếp cổng :5555.")
                            .setPositiveButton("Đã hiểu", null)
                            .show();
                }
                break;
            }
        }
    }

    private void showWirelessPairingDialog(String prefilledService, String prefilledPassword) {
        if (!AndroidTlsKeyExporter.isSupported()) {
            new AlertDialog.Builder(this)
                    .setTitle("Ghép nối Wireless Debugging (Android 12+)")
                    .setMessage("Thiết bị điều khiển này đang chạy Android API " + Build.VERSION.SDK_INT
                            + ". Ghép nối Wireless Debugging trực tiếp bằng SPAKE2 + TLS 1.3 yêu cầu máy điều khiển chạy Android 12+ (API 31+).\n\n"
                            + "• Android 10–11 (API 29–30): vẫn hỗ trợ kết nối TLS 1.3 (STLS) nếu đã ghép nối trước, hoặc dùng Quick-Connect QR từ tab 'Máy nguồn (Agent)'.\n"
                            + "• Android 8–9 (API 26–28): dùng ADB TCP :5555, Quick-Connect QR, Wi-Fi Direct hoặc Relay.")
                    .setPositiveButton("Đã hiểu", null)
                    .show();
            return;
        }

        final AtomicBoolean dialogActive = new AtomicBoolean(true);
        final AtomicBoolean pairingInFlight = new AtomicBoolean(false);
        final AtomicReference<String> activeQrService = new AtomicReference<>("");
        final AtomicReference<String> activeQrPassword = new AtomicReference<>("");
        final AtomicReference<Bitmap> activeQrBitmap = new AtomicReference<>(null);
        final Map<String, MdnsUnicastProbe.ServiceRecord> discoveredEndpoints = new LinkedHashMap<>();
        final Set<String> attemptedQrKeys = Collections.synchronizedSet(new HashSet<>());

        final boolean fromScannedQr = prefilledService != null && !prefilledService.trim().isEmpty()
                && prefilledPassword != null && !prefilledPassword.trim().isEmpty();
        if (fromScannedQr) {
            activeQrService.set(prefilledService.trim());
            activeQrPassword.set(prefilledPassword.trim());
        } else {
            activeQrService.set("studio-" + randomPairingToken(10, false));
            activeQrPassword.set(randomPairingToken(22, true));
        }

        ScrollView sv = new ScrollView(this);
        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(dp(18), dp(12), dp(18), dp(10));
        sv.addView(content);

        TextView statusTv = new TextView(this);
        statusTv.setText(fromScannedQr
                ? ("Đang tìm dịch vụ ghép nối " + activeQrService.get() + " qua mDNS...")
                : "Đang chờ máy nguồn quét mã QR hoặc nhập mã 6 chữ số bên dưới...");
        statusTv.setTextColor(0xFF93C5FD);
        statusTv.setTextSize(12.5f);
        statusTv.setPadding(dp(10), dp(8), dp(10), dp(8));
        GradientDrawable stBg = new GradientDrawable();
        stBg.setColor(0x223B82F6);
        stBg.setCornerRadius(dp(8));
        stBg.setStroke(dp(1), 0x443B82F6);
        statusTv.setBackground(stBg);
        LinearLayout.LayoutParams lpStatus = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpStatus.bottomMargin = dp(12);
        content.addView(statusTv, lpStatus);

        // Section 1: Display WIFI:T:ADB QR for target phone to scan
        TextView qrHdr = new TextView(this);
        qrHdr.setText("Cách 1: Quét mã QR từ máy nguồn (Android 11–16)");
        qrHdr.setTextColor(TEXT_PRIMARY);
        qrHdr.setTextSize(13.5f);
        qrHdr.setTypeface(Typeface.DEFAULT_BOLD);
        content.addView(qrHdr);

        TextView qrHint = new TextView(this);
        qrHint.setText("Trên điện thoại nguồn: Cài đặt → Tùy chọn nhà phát triển → Gỡ lỗi không dây → Ghép nối thiết bị bằng mã QR.");
        qrHint.setTextColor(TEXT_SECONDARY);
        qrHint.setTextSize(11.5f);
        qrHint.setPadding(0, dp(3), 0, dp(8));
        content.addView(qrHint);

        LinearLayout qrWrap = new LinearLayout(this);
        qrWrap.setOrientation(LinearLayout.VERTICAL);
        qrWrap.setGravity(Gravity.CENTER_HORIZONTAL);

        FrameLayout qrFrame = new FrameLayout(this);
        GradientDrawable qrFrameBg = new GradientDrawable();
        qrFrameBg.setColor(0xFFFFFFFF);
        qrFrameBg.setCornerRadius(dp(12));
        qrFrame.setBackground(qrFrameBg);
        qrFrame.setPadding(dp(10), dp(10), dp(10), dp(10));

        ImageView qrImg = new ImageView(this);
        qrImg.setScaleType(ImageView.ScaleType.FIT_CENTER);
        qrFrame.addView(qrImg, new FrameLayout.LayoutParams(dp(192), dp(192)));
        qrWrap.addView(qrFrame);

        TextView qrSvcLabel = new TextView(this);
        qrSvcLabel.setTextColor(TEXT_SECONDARY);
        qrSvcLabel.setTextSize(11.5f);
        qrSvcLabel.setPadding(0, dp(6), 0, dp(6));
        qrWrap.addView(qrSvcLabel);

        Runnable renderQrNow = () -> {
            String svc = activeQrService.get();
            String pwd = activeQrPassword.get();
            String payload = "WIFI:T:ADB;S:" + svc + ";P:" + pwd + ";;";
            try {
                boolean[][] matrix = QrCodeEncoder.encode(payload);
                int quiet = 2;
                int scale = 10;
                int side = (matrix.length + quiet * 2) * scale;
                int[] pixels = QrCodeEncoder.renderPixels(matrix, quiet, scale);
                Bitmap bmp = Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888);
                Bitmap old = activeQrBitmap.getAndSet(bmp);
                qrImg.setImageBitmap(bmp);
                if (old != null && !old.isRecycled()) {
                    old.recycle();
                }
                qrSvcLabel.setText("Dịch vụ mDNS: " + svc);
            } catch (Throwable t) {
                qrSvcLabel.setText("Lỗi tạo mã QR: " + t.getMessage());
            }
        };
        renderQrNow.run();

        Button regenQrBtn = makePillButton("Tạo mã QR mới", R.drawable.ic_ui_refresh_cw, ACCENT_SLATE, TEXT_PRIMARY);
        regenQrBtn.setOnClickListener(v -> {
            if (pairingInFlight.get()) return;
            attemptedQrKeys.clear();
            activeQrService.set("studio-" + randomPairingToken(10, false));
            activeQrPassword.set(randomPairingToken(22, true));
            renderQrNow.run();
            statusTv.setText("Đã tạo mã QR mới — đang lắng nghe _adb-tls-pairing._tcp...");
        });
        LinearLayout.LayoutParams lpRegen = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(34));
        lpRegen.bottomMargin = dp(12);
        qrWrap.addView(regenQrBtn, lpRegen);
        content.addView(qrWrap);

        // Section 2: Manual 6-digit pairing code + auto-discovered or manually typed ip:port
        TextView codeHdr = new TextView(this);
        codeHdr.setText("Cách 2: Nhập mã ghép nối 6 chữ số");
        codeHdr.setTextColor(TEXT_PRIMARY);
        codeHdr.setTextSize(13.5f);
        codeHdr.setTypeface(Typeface.DEFAULT_BOLD);
        codeHdr.setPadding(0, dp(4), 0, dp(4));
        content.addView(codeHdr);

        TextView codeHint = new TextView(this);
        codeHint.setText("Chọn 'Ghép nối thiết bị bằng mã ghép nối' trên máy nguồn. Hệ thống tự dò IP:Cổng qua mDNS Unicast (không TCP-probe cổng ghép nối).");
        codeHint.setTextColor(TEXT_SECONDARY);
        codeHint.setTextSize(11.5f);
        codeHint.setPadding(0, 0, 0, dp(6));
        content.addView(codeHint);

        LinearLayout discoveredList = new LinearLayout(this);
        discoveredList.setOrientation(LinearLayout.VERTICAL);
        content.addView(discoveredList);

        EditText addrInput = new EditText(this);
        addrInput.setHint("IP:Cổng ghép nối (VD: 192.168.1.50:37123)");
        addrInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        content.addView(addrInput);

        EditText codeInput = new EditText(this);
        codeInput.setHint("Mã ghép nối 6 chữ số (VD: 123456)");
        codeInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        content.addView(codeInput);

        Button pairManualBtn = makePillButton("Ghép nối bằng mã 6 số", R.drawable.ic_ui_key, ACCENT_BLUE, TEXT_PRIMARY);
        LinearLayout.LayoutParams lpPairBtn = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(40));
        lpPairBtn.topMargin = dp(8);
        content.addView(pairManualBtn, lpPairBtn);

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("Ghép nối Wireless Debugging (Android 12+)")
                .setView(sv)
                .setNegativeButton("Đóng", null)
                .create();

        final java.util.function.BiConsumer<String, String> setStatusSafe = (msg, mode) -> mainHandler.post(() -> {
            if (!dialogActive.get()) return;
            statusTv.setText(msg);
            if ("ok".equals(mode)) {
                statusTv.setTextColor(0xFF86EFAC);
            } else if ("err".equals(mode)) {
                statusTv.setTextColor(0xFFFCA5A5);
            } else {
                statusTv.setTextColor(0xFF93C5FD);
            }
        });

        final java.util.function.Consumer<Boolean> setInputsEnabled = enabled -> mainHandler.post(() -> {
            pairManualBtn.setEnabled(enabled);
            regenQrBtn.setEnabled(enabled);
            addrInput.setEnabled(enabled);
            codeInput.setEnabled(enabled);
        });

        final TriConsumer<String, Integer, String> launchPairPipeline = (pairHost, pairPort, secretCode) -> {
            if (!pairingInFlight.compareAndSet(false, true)) {
                return;
            }
            setInputsEnabled.accept(false);
            setStatusSafe.accept("Đang ghép nối SPAKE2 + TLS 1.3 tới " + pairHost + ":" + pairPort + "...", "info");
            bgPool.execute(() -> {
                try {
                    AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());
                    AdbPairingClient.PairingResult pairRes = AdbPairingClient.pair(
                            pairHost,
                            pairPort,
                            secretCode,
                            "omni-cute-android",
                            crypto,
                            new AndroidTlsKeyExporter(),
                            wifiHelper,
                            AdbPairingClient.DEFAULT_TIMEOUT_MS
                    );
                    if (continuity != null) {
                        continuity.addHintIp(pairHost);
                    }
                    setStatusSafe.accept(
                            "Ghép nối SPAKE2 thành công! Đang dò cổng kết nối Wireless Debugging (_adb-tls-connect._tcp)...",
                            "info"
                    );

                    // Discover _adb-tls-connect._tcp via unicast mDNS (up to ~12s)
                    MdnsUnicastProbe.ServiceRecord connectRec = discoverAdbTlsConnect(
                            pairHost, pairRes.peerGuid, dialogActive);

                    if (connectRec != null) {
                        setStatusSafe.accept(
                                "Đang kết nối TLS 1.3 (STLS) tới " + connectRec.host + ":" + connectRec.port + "...",
                                "info"
                        );
                        String modelName = "";
                        String androidVer = "";
                        boolean tcpipRequested = false;
                        try (AdbTcpClient tlsClient = AdbTcpClient.connect(
                                connectRec.host, connectRec.port, crypto, 10_000, 15_000, null, wifiHelper)) {
                            try {
                                modelName = tlsClient.execShellCommand("getprop ro.product.model", 3500L).trim();
                            } catch (Throwable ignored) {}
                            try {
                                androidVer = tlsClient.execShellCommand("getprop ro.build.version.release", 3500L).trim();
                            } catch (Throwable ignored) {}
                            setStatusSafe.accept("Đã kết nối STLS! Đang bật cầu nối tcpip:5555...", "info");
                            try {
                                tlsClient.enableTcpip5555(5000L);
                                tcpipRequested = true;
                            } catch (Throwable ignored) {}
                        }

                        int finalPort = connectRec.port;
                        if (tcpipRequested) {
                            for (int i = 0; i < 4; i++) {
                                try { Thread.sleep(600L); } catch (InterruptedException ie) {
                                    Thread.currentThread().interrupt();
                                    break;
                                }
                                if (LanScanner.probeTcpPort(connectRec.host, 5555, 1500, wifiHelper)) {
                                    finalPort = 5555;
                                    break;
                                }
                            }
                        }

                        String devName = !modelName.isEmpty() ? modelName : ("Android (" + connectRec.host + ")");
                        store.upsertDevice(devName, connectRec.host, finalPort);
                        store.updateDeviceMetadata(connectRec.host, finalPort, devName, androidVer);
                        final int savedPort = finalPort;
                        final String savedHost = connectRec.host;
                        final String savedName = devName;

                        setStatusSafe.accept(
                                "Hoàn tất! Đã lưu " + savedName + " (" + savedHost + ":" + savedPort
                                        + (savedPort == 5555 ? " • tcpip:5555" : " • STLS TLS 1.3") + ")",
                                "ok"
                        );
                        mainHandler.post(() -> {
                            refreshAllDevices(false);
                            Toast.makeText(MainActivity.this,
                                    "Đã ghép nối thành công: " + savedName + " (" + savedHost + ":" + savedPort + ")",
                                    Toast.LENGTH_LONG).show();
                            if (dialogActive.get() && !isFinishing() && !isDestroyed() && dialog.isShowing()) {
                                dialog.dismiss();
                            }
                        });
                    } else {
                        // Pairing succeeded even if connect service was not yet advertising
                        int fallbackPort = 0;
                        if (LanScanner.probeTcpPort(pairHost, 5555, 1500, wifiHelper)) {
                            fallbackPort = 5555;
                            store.upsertDevice("Android (" + pairHost + ")", pairHost, 5555);
                        }
                        final int fPort = fallbackPort;
                        setStatusSafe.accept(
                                fPort == 5555
                                        ? ("Ghép nối SPAKE2 thành công & đã lưu " + pairHost + ":5555!")
                                        : ("Ghép nối SPAKE2 thành công với " + pairHost
                                        + "! Chưa thấy _adb-tls-connect._tcp — hãy giữ bật Gỡ lỗi không dây rồi bấm Quét lại."),
                                "ok"
                        );
                        mainHandler.post(() -> {
                            refreshAllDevices(false);
                            pairingInFlight.set(false);
                            setInputsEnabled.accept(true);
                        });
                    }
                } catch (Throwable err) {
                    String msg = (err.getMessage() != null && !err.getMessage().isEmpty())
                            ? err.getMessage()
                            : err.getClass().getSimpleName();
                    setStatusSafe.accept("Ghép nối thất bại: " + msg, "err");
                    pairingInFlight.set(false);
                    setInputsEnabled.accept(true);
                }
            });
        };

        pairManualBtn.setOnClickListener(v -> {
            String rawAddr = addrInput.getText().toString().trim();
            String code = codeInput.getText().toString().trim();
            if (rawAddr.isEmpty() || !rawAddr.contains(":")) {
                Toast.makeText(this, "Vui lòng nhập IP:Cổng ghép nối (VD: 192.168.1.50:37123)", Toast.LENGTH_SHORT).show();
                return;
            }
            String[] hp = LanRelayClient.parseHostPort(rawAddr, 0);
            int port = 0;
            try { port = Integer.parseInt(hp[1]); } catch (NumberFormatException ignored) {}
            if (hp[0].isEmpty() || port <= 0 || port > 65535) {
                Toast.makeText(this, "IP hoặc cổng ghép nối không hợp lệ", Toast.LENGTH_SHORT).show();
                return;
            }
            if (code.length() != 6 || !code.matches("\\d{6}")) {
                Toast.makeText(this, "Mã ghép nối phải gồm đúng 6 chữ số", Toast.LENGTH_SHORT).show();
                return;
            }
            launchPairPipeline.accept(hp[0], port, code);
        });

        // Background mDNS unicast poller for _adb-tls-pairing._tcp (NEVER TCP-probing pairing port!)
        bgPool.execute(() -> {
            String selfIp = (wifiHelper != null) ? wifiHelper.getLocalWlanIp() : "";
            while (dialogActive.get()) {
                if (pairingInFlight.get()) {
                    try { Thread.sleep(300L); } catch (InterruptedException ie) { break; }
                    continue;
                }
                List<String> hints = collectLanHintIps();
                List<MdnsUnicastProbe.ServiceRecord> records = MdnsUnicastProbe.probeServices(
                        new String[]{"_adb-tls-pairing._tcp."}, hints, 900, wifiHelper);
                if (!dialogActive.get()) break;

                String wantedSvc = activeQrService.get();
                boolean listChanged = false;
                MdnsUnicastProbe.ServiceRecord qrMatch = null;
                for (MdnsUnicastProbe.ServiceRecord rec : records) {
                    if (rec.host.isEmpty() || rec.port <= 0) continue;
                    if (!selfIp.isEmpty() && selfIp.equals(rec.host)) continue;
                    String key = rec.host + ":" + rec.port;
                    if (!discoveredEndpoints.containsKey(key)) {
                        discoveredEndpoints.put(key, rec);
                        listChanged = true;
                    }
                    if (!wantedSvc.isEmpty() && wantedSvc.equalsIgnoreCase(rec.instanceName)) {
                        qrMatch = rec;
                    }
                }

                if (listChanged) {
                    final List<MdnsUnicastProbe.ServiceRecord> snapshot = new ArrayList<>(discoveredEndpoints.values());
                    mainHandler.post(() -> {
                        if (!dialogActive.get()) return;
                        discoveredList.removeAllViews();
                        for (MdnsUnicastProbe.ServiceRecord rec : snapshot) {
                            String ep = rec.host + ":" + rec.port;
                            if (addrInput.getText().toString().trim().isEmpty()) {
                                addrInput.setText(ep);
                            }
                            Button chip = makePillButton(
                                    "Phát hiện: " + ep + (rec.instanceName.isEmpty() ? "" : (" (" + rec.instanceName + ")")),
                                    R.drawable.ic_ui_wifi,
                                    ACCENT_SLATE,
                                    0xFF93C5FD
                            );
                            chip.setOnClickListener(v -> addrInput.setText(ep));
                            LinearLayout.LayoutParams lpChip = new LinearLayout.LayoutParams(
                                    ViewGroup.LayoutParams.MATCH_PARENT, dp(34));
                            lpChip.bottomMargin = dp(4);
                            discoveredList.addView(chip, lpChip);
                        }
                    });
                }

                if (qrMatch != null && !pairingInFlight.get()) {
                    String qrKey = qrMatch.host + ":" + qrMatch.port + ":" + wantedSvc.toLowerCase(Locale.US);
                    if (attemptedQrKeys.add(qrKey)) {
                        launchPairPipeline.accept(qrMatch.host, qrMatch.port, activeQrPassword.get());
                    }
                }

                try {
                    Thread.sleep(450L);
                } catch (InterruptedException ie) {
                    break;
                }
            }
        });

        dialog.setOnDismissListener(d -> {
            dialogActive.set(false);
            attemptedQrKeys.clear();
            activeQrPassword.set("");
            codeInput.setText("");
            qrImg.setImageDrawable(null);
            Bitmap bmp = activeQrBitmap.getAndSet(null);
            if (bmp != null && !bmp.isRecycled()) {
                bmp.recycle();
            }
        });
        dialog.show();
    }

    private interface TriConsumer<A, B, C> {
        void accept(A a, B b, C c);
    }

    private MdnsUnicastProbe.ServiceRecord discoverAdbTlsConnect(
            String targetHost,
            String peerGuid,
            AtomicBoolean activeFlag
    ) {
        List<String> hints = Collections.singletonList(targetHost);
        for (int attempt = 0; attempt < 12 && (activeFlag == null || activeFlag.get()); attempt++) {
            List<MdnsUnicastProbe.ServiceRecord> records = MdnsUnicastProbe.probeServices(
                    new String[]{"_adb-tls-connect._tcp."}, hints, 900, wifiHelper);
            MdnsUnicastProbe.ServiceRecord hostMatch = null;
            for (MdnsUnicastProbe.ServiceRecord rec : records) {
                if (rec.host.isEmpty() || rec.port <= 0) continue;
                if (peerGuid != null && !peerGuid.isEmpty()
                        && rec.instanceName.contains(peerGuid)
                        && targetHost.equals(rec.host)) {
                    return rec;
                }
                if (targetHost.equals(rec.host) && hostMatch == null) {
                    hostMatch = rec;
                }
            }
            if (hostMatch != null) {
                return hostMatch;
            }
            try {
                Thread.sleep(350L);
            } catch (InterruptedException ie) {
                Thread.currentThread().interrupt();
                break;
            }
        }
        return null;
    }

    private List<String> collectLanHintIps() {
        List<String> hints = new ArrayList<>();
        if (store != null) {
            for (DeviceStore.SavedDevice saved : store.loadDevices()) {
                if (saved.ip != null && !saved.ip.isEmpty()
                        && !DeviceStore.isSyntheticAgentIp(saved.ip)
                        && !hints.contains(saved.ip)) {
                    hints.add(saved.ip);
                }
            }
        }
        if (continuity != null) {
            for (ContinuityPeer.PeerInfo p : continuity.getPeers()) {
                if (p.ip != null && !p.ip.isEmpty() && !hints.contains(p.ip)) {
                    hints.add(p.ip);
                }
            }
        }
        return hints;
    }

    private static String randomPairingToken(int len, boolean includeUpper) {
        final String alphabet = includeUpper
                ? "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789"
                : "abcdefghijkmnopqrstuvwxyz0123456789";
        SecureRandom rng = new SecureRandom();
        StringBuilder sb = new StringBuilder(len);
        for (int i = 0; i < len; i++) {
            sb.append(alphabet.charAt(rng.nextInt(alphabet.length())));
        }
        return sb.toString();
    }

    private void joinWifiDirectAndConnect(String label, String ssid, String pass, String goIp, int adbPort) {
        Toast.makeText(this, "Đang nối Wi-Fi Direct " + ssid + "...", Toast.LENGTH_SHORT).show();
        wifiHelper.requestWifiDirectGroup(ssid, pass, new WifiNetworkHelper.DirectP2pCallback() {
            @Override
            public void onConnected(android.net.Network network) {
                mainHandler.post(() -> {
                    String name = (label != null && !label.isEmpty()) ? label : ("Direct (" + ssid + ")");
                    store.upsertDevice(name, goIp, adbPort);
                    DeviceStore.SavedDevice target = new DeviceStore.SavedDevice(
                            DeviceStore.deviceKey(goIp, adbPort),
                            name, goIp, adbPort, System.currentTimeMillis());
                    Toast.makeText(MainActivity.this, "Đã nối Wi-Fi Direct -> " + goIp, Toast.LENGTH_SHORT).show();
                    refreshAllDevices(false);
                    launchMirror(target);
                });
            }

            @Override
            public void onUnavailable(String reason) {
                mainHandler.post(() -> Toast.makeText(MainActivity.this, reason, Toast.LENGTH_LONG).show());
            }
        });
    }

    private void showDeviceQrDialog(DeviceStore.SavedDevice d) {
        DeviceStore.Prefs cur = store.loadPrefs();
        String id = (d.relayAgentId != null && !d.relayAgentId.isEmpty()) ? d.relayAgentId : d.peerId;
        String ip = DeviceStore.isSyntheticAgentIp(d.ip) ? "" : d.ip;
        String rh = !d.relayHost.isEmpty() ? d.relayHost : (cur.cloudRelayHost != null ? cur.cloudRelayHost : "");
        int rp = d.relayPort > 0 ? d.relayPort : (rh.isEmpty() ? 0 : cur.cloudRelayPort);
        String rt = !d.relayToken.isEmpty() ? d.relayToken : (cur.cloudRelayToken != null ? cur.cloudRelayToken : "");
        String uri = OmniPairCode.encodeOmniPair(
                id, d.name, ip, d.port, d.continuityPort > 0 ? d.continuityPort : ContinuityPeer.DEFAULT_PORT,
                rh, rp, rt, d.awareAvailable, "", "", ""
        );
        try {
            Map<EncodeHintType, Object> hints = new java.util.EnumMap<>(EncodeHintType.class);
            hints.put(EncodeHintType.CHARACTER_SET, "UTF-8");
            hints.put(EncodeHintType.MARGIN, 2);
            BitMatrix bm = new QRCodeWriter().encode(uri, BarcodeFormat.QR_CODE, 640, 640, hints);
            int w = bm.getWidth();
            int h = bm.getHeight();
            int[] pixels = new int[w * h];
            for (int y = 0; y < h; y++) {
                int row = y * w;
                for (int x = 0; x < w; x++) {
                    pixels[row + x] = bm.get(x, y) ? 0xFF000000 : 0xFFFFFFFF;
                }
            }
            Bitmap bmp = Bitmap.createBitmap(pixels, w, h, Bitmap.Config.ARGB_8888);
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setGravity(Gravity.CENTER_HORIZONTAL);
            box.setPadding(dp(20), dp(16), dp(20), dp(8));

            FrameLayout frame = new FrameLayout(this);
            GradientDrawable bg = new GradientDrawable();
            bg.setColor(0xFFFFFFFF);
            bg.setCornerRadius(dp(12));
            frame.setBackground(bg);
            frame.setPadding(dp(10), dp(10), dp(10), dp(10));
            ImageView iv = new ImageView(this);
            iv.setImageBitmap(bmp);
            frame.addView(iv, new FrameLayout.LayoutParams(dp(220), dp(220)));
            box.addView(frame);

            TextView info = new TextView(this);
            info.setText(d.name + " • " + (ip.isEmpty() ? id : (ip + ":" + d.port)));
            info.setTextColor(TEXT_SECONDARY);
            info.setTextSize(12);
            info.setPadding(0, dp(10), 0, 0);
            box.addView(info);

            new AlertDialog.Builder(this)
                    .setTitle("QR chia sẻ thiết bị")
                    .setView(box)
                    .setPositiveButton("Copy link", (dlg, wIdx) -> {
                        ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                        if (cm != null) {
                            cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute Link", uri));
                            Toast.makeText(this, "Đã copy link chia sẻ", Toast.LENGTH_SHORT).show();
                        }
                    })
                    .setNegativeButton("Đóng", null)
                    .setOnDismissListener(dlg -> {
                        if (!bmp.isRecycled()) bmp.recycle();
                    })
                    .show();
        } catch (Throwable t) {
            Toast.makeText(this, "Không tạo được QR: " + t.getMessage(), Toast.LENGTH_SHORT).show();
        }
    }

    private void showOemGuideDialog() {
        ScrollView sv = new ScrollView(this);
        TextView tv = new TextView(this);
        tv.setPadding(dp(20), dp(14), dp(20), dp(14));
        tv.setTextSize(13);
        tv.setTextColor(TEXT_PRIMARY);
        tv.setLineSpacing(dp(3), 1.0f);
        tv.setText(
                "Hướng dẫn cài đặt nhanh cho điện thoại nguồn (Android 10 – 16):\n\n"
                + "1. Xiaomi / Redmi / POCO (MIUI / HyperOS):\n"
                + "• Bật Tùy chọn nhà phát triển → Gỡ lỗi USB + Gỡ lỗi qua Wi-Fi.\n"
                + "• BẮT BUỘC bật 'Gỡ lỗi USB (Cài đặt bảo mật)' / 'USB debugging (Security settings)' để chạm & gõ từ xa.\n"
                + "• Pin → Không hạn chế cho Omni-Cute + bật Tự khởi chạy (Autostart).\n\n"
                + "2. Oppo / Realme / OnePlus (ColorOS / OxygenOS):\n"
                + "• Cuối Developer Options → bật 'Disable permission monitoring' (Tắt giám sát quyền).\n"
                + "• Cho phép Omni-Cute chạy nền & khóa ứng dụng trong Đa nhiệm.\n\n"
                + "3. Samsung (One UI):\n"
                + "• Bật Gỡ lỗi USB / Wireless debugging.\n"
                + "• Pin → Không giới hạn (Unrestricted) cho Omni-Cute.\n\n"
                + "4. Android 14 – 16 (Thông báo, GPS & Quyền hạn chế):\n"
                + "• Trên máy nguồn: mở tab 'Máy nguồn (Agent)' → bật chế độ Máy nguồn và cấp Notification Access.\n"
                + "• Nếu bị khóa 'Restricted Settings', vào App Info của Omni-Cute → ⋮ góc trên → Cho phép cài đặt bị hạn chế.\n"
                + "• Để dùng Forward GPS: vào Developer Options → Select mock location app → chọn Omni-Cute."
        );
        sv.addView(tv);
        new AlertDialog.Builder(this)
                .setTitle("Hướng dẫn OEM (Android 10–16)")
                .setView(sv)
                .setPositiveButton("Đã hiểu", null)
                .show();
    }

    private LinearLayout makeCardLayout(int bgColor) {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setPadding(dp(14), dp(14), dp(14), dp(14));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(bgColor);
        bg.setCornerRadius(dp(14));
        bg.setStroke(dp(1), 0x22FFFFFF);
        layout.setBackground(bg);
        return layout;
    }

    private Button makePillButton(String text, int bgColor, int textColor) {
        return makePillButton(text, 0, bgColor, textColor);
    }

    private Button makePillButton(String text, int iconRes, int bgColor, int textColor) {
        Button btn = new Button(this);
        btn.setAllCaps(false);
        btn.setText(text);
        btn.setTextColor(textColor);
        btn.setTextSize(13);
        btn.setPadding(dp(12), 0, dp(12), 0);
        if (iconRes != 0) {
            UiIcons.applyStartIcon(btn, iconRes, 15, textColor);
        }
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(bgColor);
        bg.setCornerRadius(dp(10));
        btn.setBackground(bg);
        return btn;
    }

    private ImageButton makeIconPillButton(int iconRes, int bgColor, int iconTint) {
        ImageButton btn = new ImageButton(this);
        btn.setScaleType(ImageView.ScaleType.CENTER_INSIDE);
        btn.setPadding(dp(9), dp(9), dp(9), dp(9));
        btn.setImageDrawable(UiIcons.getTinted(this, iconRes, 18, iconTint));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(bgColor);
        bg.setCornerRadius(dp(10));
        btn.setBackground(bg);
        return btn;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
