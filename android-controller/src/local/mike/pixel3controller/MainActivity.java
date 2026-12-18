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
import java.text.SimpleDateFormat;
import java.util.Collections;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.LanRelayClient;

/**
 * Mac-inspired responsive Dashboard supporting Fold/Unfold screens, VPN-bypass Wi-Fi
 * reachability probing, mDNS discovery, and pinned Home-Screen VM shortcuts.
 */
public final class MainActivity extends Activity {
    public static final String EXTRA_AUTO_LAUNCH_IP = "auto_launch_ip";
    public static final String EXTRA_AUTO_LAUNCH_PORT = "auto_launch_port";
    public static final String EXTRA_AUTO_LAUNCH_NAME = "auto_launch_name";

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
            if (act.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
                act.requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, 9001);
            }
        }
    }

    private static final int REQ_PICK_CONTINUITY_FILE = 3001;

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
    private TextView mcastSummaryLabel;
    private TextView footerStatusLabel;
    private ContinuityPeer.PeerInfo pendingContinuityPeer;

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
        renderContinuityPeers(peers);
        if (foundAgent) {
            refreshAllDevices(false);
        }
    };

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

        if (Build.VERSION.SDK_INT >= 33) {
            Api33Perms.requestNotifications(this);
        }

        buildUI();
        handleAutoLaunchIntent(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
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
        VmSessionService.addContinuityListener(continuityListener);
        continuity.announceNow();
        updateActiveVmBanner();

        if (mdnsSession == null) {
            mdnsSession = LanScanner.startMdnsDiscovery(this, (name, host, port) -> {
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
        if (mdnsSession != null) {
            mdnsSession.stop();
            mdnsSession = null;
        }
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        mainHandler.removeCallbacksAndMessages(null);
        bgPool.shutdownNow();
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
        lpGuide.rightMargin = dp(6);
        headerRow.addView(guideBtn, lpGuide);

        Button addBtn = makePillButton("Thêm", R.drawable.ic_ui_plus, ACCENT_SLATE, TEXT_PRIMARY);
        addBtn.setOnClickListener(v -> showAddDeviceDialog(null));
        LinearLayout.LayoutParams lpAdd = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(38));
        lpAdd.rightMargin = dp(6);
        headerRow.addView(addBtn, lpAdd);

        refreshBtn = makeIconPillButton(R.drawable.ic_ui_refresh_cw, ACCENT_BLUE, TEXT_PRIMARY);
        refreshBtn.setOnClickListener(v -> refreshAllDevices(true));
        headerRow.addView(refreshBtn, new LinearLayout.LayoutParams(dp(42), dp(38)));
        root.addView(headerRow);

        // Omni-Cute v7.1 feature strip
        TextView modeStrip = new TextView(this);
        modeStrip.setText("Omni-Cute v7.1 • HEVC + Cauchy RS-FEC + Auto LAN Relay + Idle VRR + Virtual Display");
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
        root.addView(modeStrip, lpStrip);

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
        root.addView(vpnBadgeLabel, lpVpn);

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
            } else if (!svc.getTargetIp().isEmpty()) {
                launchMirror(new DeviceStore.SavedDevice(
                        svc.getTargetIp() + ":" + svc.getTargetPort(),
                        svc.getTargetName(),
                        svc.getTargetIp(),
                        svc.getTargetPort(),
                        System.currentTimeMillis()
                ));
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
        root.addView(activeVmCard, lpActiveCard);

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
        root.addView(mcastCard);

        // Device list
        deviceListContainer = new LinearLayout(this);
        deviceListContainer.setOrientation(LinearLayout.VERTICAL);
        root.addView(deviceListContainer);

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
        root.addView(continuityCard);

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
        root.addView(prefCard);

        footerStatusLabel = new TextView(this);
        footerStatusLabel.setText("Tự làm mới mỗi 4s • Giữ nút ⋮ để ghim ra màn hình chính");
        footerStatusLabel.setTextColor(TEXT_SECONDARY);
        footerStatusLabel.setTextSize(11.5f);
        footerStatusLabel.setSingleLine(true);
        footerStatusLabel.setEllipsize(TextUtils.TruncateAt.END);
        footerStatusLabel.setPadding(dp(4), dp(10), dp(4), 0);
        root.addView(footerStatusLabel);

        FrameLayout.LayoutParams lpRoot = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL);
        centerWrap.addView(root, lpRoot);
        scroll.addView(centerWrap);
        outer.addView(scroll, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(outer);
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
            List<DeviceStore.SavedDevice> list = store.loadDevices();
            String sampleTarget = list.isEmpty() ? "" : list.get(0).ip;
            String localIp = LanScanner.localIPv4ForTarget(sampleTarget);

            if (scanSubnet && !"0.0.0.0".equals(localIp)) {
                List<String> discovered = LanScanner.scanLocalSubnet5555(localIp, wifiHelper);
                for (String dip : discovered) {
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
                int agentTcpPort = ContinuityPeer.DEFAULT_PORT;
                boolean beaconAlive = false;
                for (ContinuityPeer.PeerInfo p : livePeers) {
                    if (p.isAgent() && d.ip.equals(p.ip)) {
                        beaconAlive = true;
                        if (p.tcpPort > 0 && p.tcpPort <= 65535) {
                            agentTcpPort = p.tcpPort;
                        }
                        break;
                    }
                }
                d.agentBeaconAlive = beaconAlive;
                if (beaconAlive) anyAgentAlive = true;

                d.relayHost = "";
                d.relayPort = 0;
                d.relayName = "";

                String key = DeviceStore.deviceKey(d.ip, d.port);
                if (activeSvc != null
                        && activeSvc.matchesTarget(d.ip, d.port)
                        && activeSvc.getCurrentState() == VmSessionService.State.STREAMING) {
                    d.online = true;
                    d.vpnBlockedLan = false;
                    d.meshReturnBlocked = false;
                    d.relayHost = activeSvc.getActiveRelayHost();
                    d.relayPort = activeSvc.getActiveRelayPort();
                    d.relayName = activeSvc.getActiveRelayName();
                    consecutiveProbeFails.remove(key);
                    nextProbeAllowedMs.remove(key);
                    cachedProbeStates.put(key, new CachedProbeState(
                            true, false, false, d.relayHost, d.relayPort, d.relayName, d.isViaRelay()));
                } else {
                    Long nextAllowed = nextProbeAllowedMs.get(key);
                    CachedProbeState prevState = cachedProbeStates.get(key);
                    boolean retryForNewRelay = prevState != null
                            && !prevState.online
                            && !prevState.testedWithRelay
                            && !relayPeers.isEmpty();
                    if (!scanSubnet && !retryForNewRelay && nextAllowed != null && nowMs < nextAllowed && prevState != null) {
                        d.online = prevState.online;
                        d.vpnBlockedLan = prevState.vpnBlockedLan;
                        d.meshReturnBlocked = prevState.meshReturnBlocked;
                        d.relayHost = prevState.relayHost;
                        d.relayPort = prevState.relayPort;
                        d.relayName = prevState.relayName;
                    } else {
                        boolean skipped5555ForUnreachableAgent = false;
                        LanScanner.ProbeResult res;
                        if (beaconAlive && agentTcpPort > 0 && agentTcpPort != d.port) {
                            // Probe OmniAgent (:5567, 50-slot backlog) first so offline/dropped Mesh doesn't flood adbd :5555 SYN-RECV
                            LanScanner.ProbeResult agentRes = LanScanner.probeTcpPortDetailed(d.ip, agentTcpPort, 1800, wifiHelper);
                            if (agentRes.reachable) {
                                res = LanScanner.probeTcpPortDetailed(d.ip, d.port, 2000, wifiHelper);
                            } else {
                                res = agentRes;
                                skipped5555ForUnreachableAgent = true;
                            }
                        } else {
                            res = LanScanner.probeTcpPortDetailed(d.ip, d.port, 2000, wifiHelper);
                        }

                        d.online = res.reachable;
                        d.vpnBlockedLan = res.vpnBlocked;
                        d.meshReturnBlocked = false;

                        boolean testedWithRelay = false;
                        if (!d.online && !relayPeers.isEmpty()) {
                            testedWithRelay = true;
                            for (ContinuityPeer.PeerInfo rp : relayPeers) {
                                if (d.ip.equals(rp.ip)) continue;
                                if (LanRelayClient.pingTarget(rp.ip, rp.relayPort, d.ip, d.port, 1800, wifiHelper)) {
                                    d.online = true;
                                    d.vpnBlockedLan = false;
                                    d.meshReturnBlocked = false;
                                    d.relayHost = rp.ip;
                                    d.relayPort = rp.relayPort;
                                    d.relayName = rp.name;
                                    break;
                                }
                            }
                        }

                        if (!d.online && beaconAlive) {
                            if (gatewayReachableCached == null) {
                                gatewayReachableCached = LanScanner.probeGatewayReachable(localIp, wifiHelper);
                            }
                            if (gatewayReachableCached) {
                                d.meshReturnBlocked = true;
                            }
                        }

                        if (d.online) {
                            consecutiveProbeFails.remove(key);
                            nextProbeAllowedMs.remove(key);
                        } else {
                            int prevFails = consecutiveProbeFails.containsKey(key) ? consecutiveProbeFails.get(key) : 0;
                            int nextFails = prevFails + 1;
                            consecutiveProbeFails.put(key, nextFails);
                            long backoffMs = nextFails == 1 ? 8_000L : (nextFails == 2 ? 16_000L : 28_000L);
                            nextProbeAllowedMs.put(key, nowMs + backoffMs);
                        }
                        cachedProbeStates.put(key, new CachedProbeState(
                                d.online, d.vpnBlockedLan, d.meshReturnBlocked,
                                d.relayHost, d.relayPort, d.relayName, testedWithRelay));
                    }
                }
                if (d.vpnBlockedLan) anyVpnBlocked = true;
                if (d.meshReturnBlocked) anyMeshBlocked = true;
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
            info.setText("● " + p.name + "\n   " + osTag + roleTag + " • " + p.ip);
            info.setTextColor(TEXT_PRIMARY);
            info.setTextSize(12.5f);
            info.setSingleLine(false);
            row.addView(info, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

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
            empty.setPadding(dp(8), dp(16), dp(8), dp(16));
            deviceListContainer.addView(empty);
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
            boolean viaRelay = d.online && d.isViaRelay();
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
            String badgeText = viaRelay
                    ? "  ● Relay"
                    : (d.online
                            ? (d.isDiscoveredAgent() ? "  ● Ready" : "  ● Online")
                            : (warnBeacon ? "  ● Chặn TCP" : "  ● Offline"));
            statusBadge.setText(badgeText);
            statusBadge.setTextColor(statusColor);
            statusBadge.setTextSize(12);
            statusBadge.setSingleLine(true);
            statusBadge.setTypeface(Typeface.DEFAULT_BOLD);
            titleRow.addView(statusBadge, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            infoCol.addView(titleRow);

            // Line 2: Android 12 • 192.168.1.196 • OmniAgent (or qua <RelayName>)
            String addr = (d.port == 5555) ? d.ip : (d.ip + ":" + d.port);
            String svcTag;
            if (viaRelay) {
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
        popup.getMenu().add(0, 3, 2, "Sửa IP / Cổng");
        popup.getMenu().add(0, 4, 3, "Reset độ phân giải gốc");
        popup.getMenu().add(0, 5, 4, "Khởi động lại " + d.name);
        popup.getMenu().add(0, 6, 5, "Xóa khỏi danh sách");

        popup.setOnMenuItemClickListener(item -> {
            switch (item.getItemId()) {
                case 1:
                    refreshAllDevices(true);
                    return true;
                case 2:
                    pinVmShortcut(d);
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

    private void runQuickAdbShell(DeviceStore.SavedDevice d, String cmd, String doneToast) {
        bgPool.execute(() -> {
            try {
                AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());
                AdbTcpClient client = null;
                if (d.isViaRelay()) {
                    try {
                        client = AdbTcpClient.connectViaRelay(
                                d.relayHost, d.relayPort, d.ip, d.port, crypto, 15_000, null, wifiHelper);
                    } catch (IOException ignored) {}
                }
                if (client == null) {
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

        new AlertDialog.Builder(this)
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
                .setNegativeButton("Hủy", null)
                .show();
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
                + "• Pin → Không hạn chế cho Omni Agent + bật Tự khởi chạy (Autostart).\n\n"
                + "2. Oppo / Realme / OnePlus (ColorOS / OxygenOS):\n"
                + "• Cuối Developer Options → bật 'Disable permission monitoring' (Tắt giám sát quyền).\n"
                + "• Cho phép Omni Agent chạy nền & khóa ứng dụng trong Đa nhiệm.\n\n"
                + "3. Samsung (One UI):\n"
                + "• Bật Gỡ lỗi USB / Wireless debugging.\n"
                + "• Pin → Không giới hạn (Unrestricted) cho cả Omni-Cute và Omni Agent.\n\n"
                + "4. Android 14 – 16 (Thông báo, GPS & Quyền hạn chế):\n"
                + "• Bật Notification Access (Truy cập thông báo) cho Omni Agent để đồng bộ thông báo, Quick Reply & OTP.\n"
                + "• Nếu bị khóa 'Restricted Settings', vào App Info của Omni Agent → ⋮ góc trên → Cho phép cài đặt bị hạn chế.\n"
                + "• Để dùng Forward GPS: vào Developer Options → Select mock location app → chọn Omni Agent."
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
