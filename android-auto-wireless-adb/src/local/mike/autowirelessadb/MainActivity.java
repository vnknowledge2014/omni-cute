package local.mike.autowirelessadb;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Omni Agent dark status dashboard:
 * - Auto Wireless ADB & JobScheduler state + Self-Heal test
 * - NotifBridgeService listener state + settings shortcut
 * - MockLocationEngine state + Developer Options & permission shortcuts
 * - Live PXDR v2 :5567 peer table + hint IPs + daemon restart + clipboard push
 */
public class MainActivity extends Activity implements AgentDaemonService.StatusListener {
    private static final int REQ_PERMS = 6001;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private TextView headerSubView;
    private TextView adbStatusView;
    private TextView adbCommandHintView;
    private TextView notifStatusView;
    private TextView a11yStatusView;
    private TextView gpsStatusView;
    private TextView pxdrStatusView;
    private TextView peersListView;
    private TextView p2pRelayStatusView;
    private ImageView qrImageView;
    private TextView qrSummaryView;
    private Button wifiDirectToggleBtn;
    private String lastQrPayload = "";
    private Bitmap cachedQrBitmap = null;
    private volatile String selfHealMessage = "";

    private final Runnable uiTicker = new Runnable() {
        @Override
        public void run() {
            refreshStatusText();
            mainHandler.postDelayed(this, 2000L);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        int pad = dp(16);
        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(0xFF0F1117);
        scroll.setFillViewport(true);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(pad, dp(20), pad, dp(28));

        // Header
        TextView title = new TextView(this);
        title.setText("Omni Agent  v7.3");
        title.setTextColor(0xFFE6EDF3);
        title.setTextSize(24);
        title.setTypeface(null, Typeface.BOLD);
        root.addView(title);

        headerSubView = new TextView(this);
        headerSubView.setTextColor(0xFF38BDF8);
        headerSubView.setTextSize(13);
        headerSubView.setPadding(0, dp(4), 0, dp(14));
        root.addView(headerSubView);

        // Card 1: Auto Wireless ADB
        LinearLayout adbCard = makeCard();
        adbCard.addView(makeSectionTitle("Auto Wireless ADB"));
        adbStatusView = makeBodyText();
        adbCard.addView(adbStatusView);

        adbCommandHintView = new TextView(this);
        adbCommandHintView.setTextColor(0xFFFBBF24);
        adbCommandHintView.setTextSize(12);
        adbCommandHintView.setTypeface(Typeface.MONOSPACE);
        adbCommandHintView.setTextIsSelectable(true);
        adbCommandHintView.setPadding(0, dp(4), 0, dp(8));
        adbCommandHintView.setText("adb shell pm grant " + getPackageName() + " android.permission.WRITE_SECURE_SETTINGS");
        adbCard.addView(adbCommandHintView);

        adbCard.addView(makeActionButton("Enable ADB & Schedule Jobs", 0xFF2563EB, v -> applyAndRefresh()));
        adbCard.addView(makeActionButton("Test Self-Heal (ADB Cycle)", 0xFF1E293B, v -> runSelfHealTest()));
        root.addView(adbCard);

        // Card 1B: Quick-Connect QR (1-tap camera scan from Fold / other Android)
        LinearLayout qrCard = makeCard();
        qrCard.addView(makeSectionTitle("Quick-Connect QR (Quét từ Fold / Android khác)"));
        FrameLayout qrFrame = new FrameLayout(this);
        GradientDrawable qrFrameBg = new GradientDrawable();
        qrFrameBg.setColor(0xFFFFFFFF);
        qrFrameBg.setCornerRadius(dp(12));
        qrFrame.setBackground(qrFrameBg);
        qrFrame.setPadding(dp(10), dp(10), dp(10), dp(10));
        qrImageView = new ImageView(this);
        qrImageView.setScaleType(ImageView.ScaleType.FIT_CENTER);
        qrImageView.setAdjustViewBounds(true);
        qrFrame.addView(qrImageView, new FrameLayout.LayoutParams(dp(208), dp(208), Gravity.CENTER));
        LinearLayout.LayoutParams lpQrFrame = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpQrFrame.gravity = Gravity.CENTER_HORIZONTAL;
        lpQrFrame.topMargin = dp(4);
        lpQrFrame.bottomMargin = dp(8);
        qrCard.addView(qrFrame, lpQrFrame);

        qrSummaryView = new TextView(this);
        qrSummaryView.setTextColor(0xFFCBD5E1);
        qrSummaryView.setTextSize(11.5f);
        qrSummaryView.setTypeface(Typeface.MONOSPACE);
        qrSummaryView.setGravity(Gravity.CENTER_HORIZONTAL);
        qrSummaryView.setPadding(0, 0, 0, dp(6));
        qrCard.addView(qrSummaryView);

        qrCard.addView(makeActionButton("Copy Pairing Link", 0xFF2563EB, v -> copyPairingLink()));
        wifiDirectToggleBtn = makeActionButton("Start Wi-Fi Direct P2P (No Router)", 0xFF0F766E, v -> {
            AgentDaemonService.toggleWifiDirectGroup(this);
            mainHandler.postDelayed(this::refreshStatusText, 400L);
        });
        qrCard.addView(wifiDirectToggleBtn);
        root.addView(qrCard);

        // Card 2: Notification Mirroring
        LinearLayout notifCard = makeCard();
        notifCard.addView(makeSectionTitle("Notification Mirroring"));
        notifStatusView = makeBodyText();
        notifCard.addView(notifStatusView);
        notifCard.addView(makeActionButton("Open Notification Access Settings", 0xFF0EA5E9, v -> openNotificationAccessSettings()));
        root.addView(notifCard);

        // Card 2B: Secure UI Accessibility Bridge (FLAG_SECURE + Lockscreen)
        LinearLayout a11yCard = makeCard();
        a11yCard.addView(makeSectionTitle("Secure UI Accessibility Bridge (FLAG_SECURE)"));
        a11yStatusView = makeBodyText();
        a11yCard.addView(a11yStatusView);
        a11yCard.addView(makeActionButton("Auto-Enable Secure UI Accessibility", 0xFF0EA5E9, v -> {
            boolean ok = AdbAutoEnabler.ensureSecureAccessibilityEnabled(this);
            refreshStatusText();
            Toast.makeText(this, ok ? "Secure UI Bridge enabled" : "Grant WRITE_SECURE_SETTINGS or enable in Accessibility Settings", Toast.LENGTH_SHORT).show();
        }));
        a11yCard.addView(makeActionButton("Open Accessibility Settings", 0xFF1E293B, v -> openAccessibilitySettings()));
        root.addView(a11yCard);

        // Card 3: Mock GPS Injection
        LinearLayout gpsCard = makeCard();
        gpsCard.addView(makeSectionTitle("Mock GPS Injection"));
        gpsStatusView = makeBodyText();
        gpsCard.addView(gpsStatusView);
        gpsCard.addView(makeActionButton("Grant Location / Notification Permissions", 0xFF1E293B, v -> requestRuntimePermissions()));
        gpsCard.addView(makeActionButton("Open Developer Options (Select Mock App)", 0xFF1E293B, v -> openDeveloperSettings()));
        gpsCard.addView(makeActionButton("Stop Mock GPS", 0xFF7F1D1D, v -> {
            MockLocationEngine gps = AgentDaemonService.getMockLocationEngine();
            if (gps != null) gps.stopMocking();
            refreshStatusText();
            Toast.makeText(this, "Mock GPS stopped", Toast.LENGTH_SHORT).show();
        }));
        root.addView(gpsCard);

        // Card 4: PXDR v2 Continuity & Peers
        LinearLayout pxdrCard = makeCard();
        pxdrCard.addView(makeSectionTitle("PXDR v2 Continuity (:5567) & Bridge (:5568)"));
        pxdrStatusView = makeBodyText();
        pxdrCard.addView(pxdrStatusView);

        peersListView = new TextView(this);
        peersListView.setTextColor(0xFFCBD5E1);
        peersListView.setTextSize(13);
        peersListView.setTypeface(Typeface.MONOSPACE);
        peersListView.setPadding(0, dp(6), 0, dp(10));
        pxdrCard.addView(peersListView);

        pxdrCard.addView(makeActionButton("Restart Daemon & Announce PXDR", 0xFF059669, v -> {
            AgentDaemonService.restartDaemon(this);
            mainHandler.postDelayed(this::refreshStatusText, 400L);
            Toast.makeText(this, "Omni Agent daemon restarted", Toast.LENGTH_SHORT).show();
        }));
        pxdrCard.addView(makeActionButton("Broadcast Current Clipboard to Peers", 0xFF1E293B, v -> broadcastClipboardNow()));
        pxdrCard.addView(makeActionButton("Add Hint IP (Manual LAN Peer)", 0xFF1E293B, v -> promptAddHintIp()));
        pxdrCard.addView(makeActionButton("Clear Hint IPs", 0xFF334155, v -> clearHintIps()));
        pxdrCard.addView(makeActionButton("Open App Info Settings", 0xFF1E293B, v -> openAppInfoSettings()));
        root.addView(pxdrCard);

        // Card 5: Wi-Fi Aware P2P & Outbound Relay (ORLY v2)
        LinearLayout p2pCard = makeCard();
        p2pCard.addView(makeSectionTitle("Wi-Fi Aware P2P & Outbound Relay (ORLY v2)"));
        p2pRelayStatusView = makeBodyText();
        p2pCard.addView(p2pRelayStatusView);
        p2pCard.addView(makeActionButton("Configure Cloud Relay (ORLY v2)", 0xFF2563EB, v -> promptConfigureCloudRelay()));
        root.addView(p2pCard);

        scroll.addView(root);
        setContentView(scroll);

        if (AdbAutoEnabler.hasWriteSecureSettings(this)) {
            AdbAutoEnabler.tryEnableIfWifi(this);
        }
        AdbAutoEnabler.scheduleAllJobs(this);
        AgentDaemonService.ensureStarted(this);
        refreshStatusText();
    }

    @Override
    protected void onResume() {
        super.onResume();
        AgentDaemonService.addStatusListener(this);
        AgentDaemonService.ensureStarted(this);
        refreshStatusText();
        mainHandler.removeCallbacks(uiTicker);
        mainHandler.postDelayed(uiTicker, 2000L);
    }

    @Override
    protected void onPause() {
        super.onPause();
        AgentDaemonService.removeStatusListener(this);
        mainHandler.removeCallbacks(uiTicker);
    }

    @Override
    public void onAgentStatusChanged() {
        mainHandler.post(this::refreshStatusText);
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        refreshStatusText();
    }

    private void applyAndRefresh() {
        if (AdbAutoEnabler.hasWriteSecureSettings(this)) {
            AdbAutoEnabler.setAdbWifiEnabled(this, true);
        } else {
            Toast.makeText(this, "WRITE_SECURE_SETTINGS not granted yet", Toast.LENGTH_SHORT).show();
        }
        AdbAutoEnabler.scheduleAllJobs(this);
        AgentDaemonService.ensureStarted(this);
        refreshStatusText();
    }

    private void runSelfHealTest() {
        if (!AdbAutoEnabler.hasWriteSecureSettings(this)) {
            Toast.makeText(this, "Requires WRITE_SECURE_SETTINGS", Toast.LENGTH_SHORT).show();
            return;
        }
        selfHealMessage = "Running self-heal ADB cycle...";
        refreshStatusText();
        AdbAutoEnabler.suppressAutoWatchForMs(10_000L);
        new Thread(() -> {
            boolean offOk = AdbAutoEnabler.setAdbWifiEnabled(getApplicationContext(), false);
            AdbAutoEnabler.sleepQuietly(3500L);
            boolean onOk = AdbAutoEnabler.setAdbWifiEnabled(getApplicationContext(), true);
            AdbAutoEnabler.sleepQuietly(1000L);
            boolean nowOn = AdbAutoEnabler.isAdbWifiEnabled(getApplicationContext());
            selfHealMessage = (offOk && onOk && nowOn)
                    ? "Self-Heal Result: OK"
                    : ("Self-Heal Result: FAIL (off=" + offOk + " on=" + onOk + " now=" + nowOn + ")");
            mainHandler.post(this::refreshStatusText);
        }, "ui-self-heal").start();
    }

    private void refreshStatusText() {
        AgentContinuityPeer peer = AgentDaemonService.getContinuityPeer();
        MockLocationEngine gps = AgentDaemonService.getMockLocationEngine();

        String model = Build.MODEL != null ? Build.MODEL : "Android";
        String wlanIp = peer != null ? peer.getLocalWlanIp() : "";
        headerSubView.setText(model
                + " • Android " + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + ")"
                + (wlanIp.isEmpty() ? "" : (" • WLAN " + wlanIp)));

        boolean writeSecure = AdbAutoEnabler.hasWriteSecureSettings(this);
        boolean wifi = AdbAutoEnabler.isWifiConnected(this);
        boolean adbWifi = AdbAutoEnabler.isAdbWifiEnabled(this);
        int adbPort = AdbAutoEnabler.detectAdbPort(this);
        int pendingJobs = AdbAutoEnabler.countPendingJobs(this);

        StringBuilder adbSb = new StringBuilder();
        adbSb.append("WRITE_SECURE_SETTINGS: ").append(writeSecure ? "GRANTED" : "NOT GRANTED").append('\n');
        adbSb.append("adb_wifi_enabled: ").append(adbWifi ? "1 (ON)" : "0 (OFF)");
        if (adbPort > 0) adbSb.append(" • Port ").append(adbPort);
        adbSb.append('\n');
        adbSb.append("Wi-Fi connected: ").append(wifi ? "YES" : "NO").append('\n');
        adbSb.append("Scheduled persisted jobs: ").append(pendingJobs);
        if (!selfHealMessage.isEmpty()) {
            adbSb.append('\n').append(selfHealMessage);
        }
        adbStatusView.setText(adbSb.toString());
        adbCommandHintView.setVisibility(writeSecure ? View.GONE : View.VISIBLE);

        boolean listenerEnabled = NotifBridgeService.isListenerEnabled(this);
        boolean listenerBound = NotifBridgeService.isListenerConnected();
        notifStatusView.setText(
                "Listener Permission: " + (listenerEnabled ? "ENABLED" : "NOT ENABLED") + "\n"
                        + "Service Connection: " + (listenerBound ? "CONNECTED" : "WAITING") + "\n"
                        + "Mirrored Sent: " + NotifBridgeService.getMirroredCount()
                        + " • Action Cache: " + NotifBridgeService.getCachedCount()
        );

        boolean a11yEnabled = AdbAutoEnabler.isSecureAccessibilityEnabled(this);
        boolean a11yBound = SecureUiAccessibilityService.isConnected();
        if (a11yStatusView != null) {
            a11yStatusView.setText(
                    "Secure Accessibility Setting: " + (a11yEnabled ? "ENABLED" : "NOT ENABLED") + "\n"
                            + "Service Binding: " + (a11yBound ? "CONNECTED" : "WAITING") + "\n"
                            + "Extracts UI nodes during PIN / Password / Passkey prompts without root."
            );
        }

        boolean fineLoc = MockLocationEngine.hasFineLocationPermission(this);
        boolean mockApp = MockLocationEngine.isMockLocationAllowed(this);
        boolean gpsActive = gps != null && gps.isActive();
        StringBuilder gpsSb = new StringBuilder();
        gpsSb.append("Mock Location AppOps: ").append(mockApp ? "ALLOWED" : "NOT SELECTED").append('\n');
        gpsSb.append("ACCESS_FINE_LOCATION: ").append(fineLoc ? "GRANTED" : "NOT GRANTED").append('\n');
        if (gpsActive) {
            long ageSec = Math.max(0L, (System.currentTimeMillis() - gps.getLastUpdateMs()) / 1000L);
            gpsSb.append(String.format(Locale.US, "State: ACTIVE (%.5f, %.5f • %ds ago)",
                    gps.getLastLat(), gps.getLastLon(), ageSec));
        } else {
            gpsSb.append("State: IDLE (auto-removes after 30s idle)");
        }
        if (gps != null && !gps.getLastError().isEmpty()) {
            gpsSb.append('\n').append("Last Error: ").append(gps.getLastError());
        }
        gpsStatusView.setText(gpsSb.toString());

        boolean daemonUp = AgentDaemonService.isServiceRunning();
        String ports = peer != null
                ? ("TCP :" + peer.getBoundTcpPort() + " / UDP :" + peer.getBoundUdpPort())
                : "Not started";
        List<String> hints = peer != null ? peer.getHintIps() : new ArrayList<>();
        pxdrStatusView.setText(
                "Daemon Service: " + (daemonUp ? "RUNNING" : "STARTING") + "\n"
                        + "PXDR Bind: " + ports + " • Bridge: 127.0.0.1:" + PxdrProtocol.LOCAL_BRIDGE_PORT + "\n"
                        + "Hint IPs: " + (hints.isEmpty() ? "(none)" : String.join(", ", hints))
        );

        List<AgentContinuityPeer.PeerInfo> peers = peer != null ? peer.getPeers() : new ArrayList<>();
        if (peers.isEmpty()) {
            peersListView.setText("Live Peers (<=20s): None discovered yet");
        } else {
            long now = System.currentTimeMillis();
            StringBuilder pb = new StringBuilder();
            pb.append("Live Peers (").append(peers.size()).append("):\n");
            for (AgentContinuityPeer.PeerInfo p : peers) {
                long ageSec = Math.max(0L, (now - p.lastSeenMs) / 1000L);
                pb.append("• ").append(p.name)
                        .append(" (").append(p.os);
                if (!p.role.isEmpty()) pb.append('/').append(p.role);
                pb.append(") ").append(p.ip).append(':').append(p.tcpPort);
                if (p.adbPort > 0) pb.append(" [ADB:").append(p.adbPort).append(']');
                pb.append(" • ").append(ageSec).append("s\n");
            }
            peersListView.setText(pb.toString().trim());
        }

        if (p2pRelayStatusView != null) {
            AwareP2pBridge ab = AgentDaemonService.getAwareBridge();
            OutboundRelayClient rc = AgentDaemonService.getOutboundRelayClient();
            OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(this);
            WifiDirectGroupBridge wd = AgentDaemonService.getDirectBridge();
            String selfId = peer != null ? peer.getSelfId() : "-";
            String awareStr = ab != null ? ab.getStatusSummary() : "Stopped";
            String lanStr = rc != null ? rc.getLanStatus() : "Stopped";
            String cloudStr = rc != null ? rc.getCloudStatus()
                    : (cfg.isConfigured() ? (cfg.host + ":" + cfg.port) : "Not configured");
            String directStr = wd != null ? wd.getStatusSummary() : "Stopped";
            p2pRelayStatusView.setText(
                    "Agent ID: " + selfId + "\n"
                            + "Wi-Fi Aware P2P: " + awareStr + "\n"
                            + "Wi-Fi Direct P2P: " + directStr + "\n"
                            + "LAN ORLY v2: " + lanStr + "\n"
                            + "Cloud ORLY v2: " + cloudStr
            );
        }
        updateQuickConnectQr(peer, wlanIp, adbPort);
    }

    private String buildCurrentPairingUri(AgentContinuityPeer peer, String wlanIp, int adbPort) {
        OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(this);
        AwareP2pBridge ab = AgentDaemonService.getAwareBridge();
        WifiDirectGroupBridge wd = AgentDaemonService.getDirectBridge();
        String selfId = peer != null ? peer.getSelfId() : "";
        String selfName = peer != null ? peer.getSelfName() : (Build.MODEL != null ? Build.MODEL : "Android");
        int pxdrPort = (peer != null && peer.getBoundTcpPort() > 0) ? peer.getBoundTcpPort() : PxdrProtocol.DEFAULT_PORT;
        boolean awareOn = ab != null && ab.getStatusSummary() != null
                && !ab.getStatusSummary().toLowerCase(Locale.US).contains("not supported")
                && !ab.getStatusSummary().equalsIgnoreCase("Stopped");
        String p2pSsid = (wd != null && wd.isActive()) ? wd.getSsid() : "";
        String p2pPass = (wd != null && wd.isActive()) ? wd.getPassphrase() : "";
        String p2pIp = (wd != null && wd.isActive()) ? wd.getGroupOwnerIp() : "";
        OmniPairUri uri = new OmniPairUri(
                1,
                selfId,
                selfName,
                wlanIp != null ? wlanIp : "",
                adbPort > 0 ? adbPort : 5555,
                pxdrPort,
                cfg.isConfigured() ? cfg.host : "",
                cfg.isConfigured() ? cfg.port : 0,
                cfg.isConfigured() ? cfg.token : "",
                awareOn,
                p2pSsid,
                p2pPass,
                p2pIp
        );
        return uri.encode();
    }

    private void updateQuickConnectQr(AgentContinuityPeer peer, String wlanIp, int adbPort) {
        if (qrImageView == null || qrSummaryView == null) return;
        WifiDirectGroupBridge wd = AgentDaemonService.getDirectBridge();
        boolean directRunning = wd != null && wd.isStartingOrActive();
        if (wifiDirectToggleBtn != null) {
            wifiDirectToggleBtn.setText(directRunning
                    ? "Stop Wi-Fi Direct P2P"
                    : "Start Wi-Fi Direct P2P (No Router)");
        }

        String payload = buildCurrentPairingUri(peer, wlanIp, adbPort);
        if (!payload.equals(lastQrPayload)) {
            try {
                boolean[][] matrix = QrCodeEncoder.encode(payload);
                int n = matrix.length;
                int quiet = 3;
                int scale = Math.max(4, 208 / Math.max(1, n + quiet * 2));
                int side = (n + quiet * 2) * scale;
                int[] pixels = QrCodeEncoder.renderPixels(matrix, quiet, scale);
                Bitmap bmp = Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888);
                Bitmap old = cachedQrBitmap;
                cachedQrBitmap = bmp;
                lastQrPayload = payload;
                qrImageView.setImageBitmap(bmp);
                if (old != null && !old.isRecycled()) {
                    old.recycle();
                }
            } catch (Throwable t) {
                qrSummaryView.setText("QR error: " + t.getMessage());
                return;
            }
        }
        StringBuilder sb = new StringBuilder();
        sb.append("IP: ").append((wlanIp != null && !wlanIp.isEmpty()) ? wlanIp : "(no Wi-Fi)");
        sb.append(" • ADB: ").append(adbPort > 0 ? adbPort : 5555);
        OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(this);
        if (cfg.isConfigured()) {
            sb.append("\nRelay: ").append(cfg.host).append(':').append(cfg.port);
        }
        if (wd != null && wd.isActive()) {
            sb.append("\nDirect P2P: ").append(wd.getSsid()).append(" (").append(wd.getGroupOwnerIp()).append(')');
        }
        qrSummaryView.setText(sb.toString());
    }

    private void copyPairingLink() {
        AgentContinuityPeer peer = AgentDaemonService.getContinuityPeer();
        String wlanIp = peer != null ? peer.getLocalWlanIp() : "";
        int adbPort = AdbAutoEnabler.detectAdbPort(this);
        String link = buildCurrentPairingUri(peer, wlanIp, adbPort);
        ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute Pairing Link", link));
            Toast.makeText(this, "Copied pairing link", Toast.LENGTH_SHORT).show();
        }
    }

    @Override
    protected void onDestroy() {
        if (cachedQrBitmap != null && !cachedQrBitmap.isRecycled()) {
            cachedQrBitmap.recycle();
            cachedQrBitmap = null;
        }
        super.onDestroy();
    }

    private void openNotificationAccessSettings() {
        try {
            Intent detail = new Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS);
            detail.putExtra(
                    Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME,
                    new ComponentName(this, NotifBridgeService.class).flattenToString()
            );
            startActivity(detail);
            return;
        } catch (Throwable ignored) {}
        try {
            startActivity(new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(this, "Cannot open Notification Access settings", Toast.LENGTH_SHORT).show();
        }
    }

    private void openAccessibilitySettings() {
        try {
            startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(this, "Cannot open Accessibility settings", Toast.LENGTH_SHORT).show();
        }
    }

    private void requestRuntimePermissions() {
        List<String> needed = new ArrayList<>();
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.ACCESS_FINE_LOCATION);
        }
        if (checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.ACCESS_COARSE_LOCATION);
        }
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.POST_NOTIFICATIONS);
        }
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission("android.permission.NEARBY_WIFI_DEVICES") != PackageManager.PERMISSION_GRANTED) {
            needed.add("android.permission.NEARBY_WIFI_DEVICES");
        }
        if (needed.isEmpty()) {
            Toast.makeText(this, "Location, Nearby Wi-Fi & Notification permissions already granted", Toast.LENGTH_SHORT).show();
        } else {
            requestPermissions(needed.toArray(new String[0]), REQ_PERMS);
        }
    }

    private void openDeveloperSettings() {
        try {
            startActivity(new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(this, "Enable Developer Options in System Settings first", Toast.LENGTH_SHORT).show();
        }
    }

    private void openAppInfoSettings() {
        try {
            Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
            intent.setData(Uri.parse("package:" + getPackageName()));
            startActivity(intent);
        } catch (Throwable ignored) {}
    }

    private void promptConfigureCloudRelay() {
        OutboundRelayClient.CloudRelayConfig cur = OutboundRelayClient.loadCloudConfig(this);
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(18), dp(10), dp(18), dp(4));

        EditText hostInput = new EditText(this);
        hostInput.setHint("Cloud Relay Host (blank to disable)");
        hostInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        hostInput.setText(cur.host);
        form.addView(hostInput);

        EditText portInput = new EditText(this);
        portInput.setHint("Port (default 5579)");
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        portInput.setText(String.valueOf(cur.port));
        form.addView(portInput);

        EditText tokenInput = new EditText(this);
        tokenInput.setHint("ORLY v2 Auth Token (optional)");
        tokenInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        tokenInput.setText(cur.token);
        form.addView(tokenInput);

        new AlertDialog.Builder(this)
                .setTitle("Configure Cloud Relay (ORLY v2)")
                .setMessage("Agent registers outbound TCP so Mac / Fold can reach this device across routers or 4G:")
                .setView(form)
                .setPositiveButton("Save", (d, w) -> {
                    String host = hostInput.getText().toString().trim();
                    int port = OutboundRelayClient.DEFAULT_CLOUD_PORT;
                    try {
                        port = Integer.parseInt(portInput.getText().toString().trim());
                    } catch (NumberFormatException ignored) {}
                    if (port <= 0 || port > 65535) port = OutboundRelayClient.DEFAULT_CLOUD_PORT;
                    String token = tokenInput.getText().toString().trim();
                    OutboundRelayClient.saveCloudConfig(this, host, port, token);
                    OutboundRelayClient rc = AgentDaemonService.getOutboundRelayClient();
                    if (rc != null) {
                        rc.reloadCloudConfig();
                    }
                    refreshStatusText();
                })
                .setNegativeButton("Cancel", null)
                .show();
    }

    private void promptAddHintIp() {
        EditText input = new EditText(this);
        input.setHint("e.g. 192.168.1.100");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);

        new AlertDialog.Builder(this)
                .setTitle("Add Manual PXDR Peer IP")
                .setMessage("Used when router AP isolation blocks UDP broadcast discovery:")
                .setView(input)
                .setPositiveButton("Add", (d, w) -> {
                    String ip = input.getText().toString().trim();
                    AgentContinuityPeer peer = AgentDaemonService.ensureContinuityPeer(this);
                    if (peer != null && !ip.isEmpty()) {
                        peer.addHintIp(ip);
                        peer.announceNow();
                        refreshStatusText();
                    }
                })
                .setNegativeButton("Cancel", null)
                .show();
    }

    private void clearHintIps() {
        AgentContinuityPeer peer = AgentDaemonService.getContinuityPeer();
        if (peer == null) return;
        for (String ip : peer.getHintIps()) {
            peer.removeHintIp(ip);
        }
        refreshStatusText();
    }

    private void broadcastClipboardNow() {
        AgentContinuityPeer peer = AgentDaemonService.ensureContinuityPeer(this);
        if (peer == null) return;
        ClipboardManager cm = getSystemService(ClipboardManager.class);
        if (cm == null) return;
        ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) {
            Toast.makeText(this, "Clipboard is empty", Toast.LENGTH_SHORT).show();
            return;
        }
        ClipData.Item item = clip.getItemAt(0);
        CharSequence text = item.getText();
        if (text != null && text.length() > 0) {
            peer.broadcastClipboardText(text.toString());
            Toast.makeText(this, "Broadcasted clipboard text to peers", Toast.LENGTH_SHORT).show();
            return;
        }
        Uri uri = item.getUri();
        if (uri != null) {
            new Thread(() -> {
                try (InputStream in = getContentResolver().openInputStream(uri)) {
                    if (in == null) return;
                    Bitmap bmp = BitmapFactory.decodeStream(in);
                    if (bmp == null) return;
                    try {
                        ByteArrayOutputStream bos = new ByteArrayOutputStream();
                        bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
                        byte[] png = bos.toByteArray();
                        if (png.length <= PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
                            peer.broadcastClipboardImage(png, bmp.getWidth(), bmp.getHeight());
                            mainHandler.post(() -> Toast.makeText(this, "Broadcasted clipboard image", Toast.LENGTH_SHORT).show());
                        }
                    } finally {
                        bmp.recycle();
                    }
                } catch (Throwable t) {
                    mainHandler.post(() -> Toast.makeText(this, "Clipboard image error: " + t.getMessage(), Toast.LENGTH_SHORT).show());
                }
            }, "clip-img-push").start();
            return;
        }
        Toast.makeText(this, "No text or image in clipboard", Toast.LENGTH_SHORT).show();
    }

    // --- UI Builders ---

    private LinearLayout makeCard() {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        int pad = dp(14);
        card.setPadding(pad, pad, pad, pad);

        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF161B26);
        bg.setCornerRadius(dp(12));
        bg.setStroke(dp(1), 0xFF263044);
        card.setBackground(bg);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
        );
        lp.bottomMargin = dp(12);
        card.setLayoutParams(lp);
        return card;
    }

    private TextView makeSectionTitle(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(0xFF22D3EE);
        tv.setTextSize(15);
        tv.setTypeface(null, Typeface.BOLD);
        tv.setPadding(0, 0, 0, dp(6));
        return tv;
    }

    private TextView makeBodyText() {
        TextView tv = new TextView(this);
        tv.setTextColor(0xFFE6EDF3);
        tv.setTextSize(13.5f);
        tv.setLineSpacing(dp(3), 1.0f);
        tv.setPadding(0, 0, 0, dp(8));
        return tv;
    }

    private Button makeActionButton(String label, int color, View.OnClickListener click) {
        Button btn = new Button(this);
        btn.setText(label);
        btn.setAllCaps(false);
        btn.setTextColor(0xFFFFFFFF);
        btn.setTextSize(14);

        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(dp(8));
        btn.setBackground(bg);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
        );
        lp.topMargin = dp(6);
        btn.setLayoutParams(lp);
        btn.setPadding(dp(12), dp(10), dp(12), dp(10));
        btn.setOnClickListener(click);
        return btn;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
