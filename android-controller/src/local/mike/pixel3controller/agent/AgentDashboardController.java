package local.mike.pixel3controller.agent;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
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
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

import local.mike.pixel3controller.R;
import local.mike.pixel3controller.UiIcons;
import local.mike.pixel3controller.VmSessionService;
import local.mike.pixel3controller.WifiNetworkHelper;
import local.mike.pixel3controller.core.ApplianceProtocol;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.OmniPairCode;
import local.mike.pixel3controller.core.PixelHardwareProfile;
import local.mike.pixel3controller.core.PxdrProtocol;
import local.mike.pixel3controller.core.QrCodeEncoder;

/**
 * Embedded dashboard controller for the "Máy nguồn (Agent)" tab inside the unified Omni-Cute APK.
 * Styled to match MainActivity's dark theme and defaults to Agent Mode OFF on controller devices.
 */
public final class AgentDashboardController implements AgentDaemonService.StatusListener {
    public static final int REQ_AGENT_PERMS = 6001;

    private static final int BG_CARD = 0xFF1A1E29;
    private static final int BG_SUBCARD = 0xFF141822;
    private static final int ACCENT_BLUE = 0xFF3B82F6;
    private static final int ACCENT_SLATE = 0xFF2B3245;
    private static final int COLOR_ONLINE = 0xFF22C55E;
    private static final int COLOR_WARN = 0xFFF59E0B;
    private static final int COLOR_DANGER = 0xFF7F1D1D;
    private static final int TEXT_PRIMARY = 0xFFF8FAFC;
    private static final int TEXT_SECONDARY = 0xFF94A3B8;

    private final Activity activity;
    private final WifiNetworkHelper wifiHelper;
    private final ContinuityPeer continuity;
    private final Runnable onModeChangedCallback;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());

    private LinearLayout rootView;
    private TextView modeBadgeView;
    private TextView modeDescView;
    private Button modeToggleBtn;
    private TextView deviceInfoView;

    private LinearLayout qrCard;
    private ImageView qrImageView;
    private TextView qrSummaryView;
    private Button wifiDirectToggleBtn;

    private TextView adbStatusView;
    private TextView adbCommandHintView;
    private TextView notifStatusView;
    private TextView a11yStatusView;
    private TextView gpsStatusView;
    private TextView pxdrStatusView;
    private TextView peersListView;
    private TextView p2pRelayStatusView;
    private TextView applianceStatusView;
    private TextView applianceTokenView;
    private Button applianceRecBtn;
    private android.widget.CheckBox volumeTriggerCheck;

    private String lastQrPayload = "";
    private Bitmap cachedQrBitmap = null;
    private volatile String selfHealMessage = "";
    private boolean tabVisible = false;
    private boolean resumed = false;

    private final Runnable uiTicker = new Runnable() {
        @Override
        public void run() {
            if (!resumed || !tabVisible) return;
            refreshNow();
            mainHandler.postDelayed(this, 2000L);
        }
    };

    public AgentDashboardController(
            Activity activity,
            WifiNetworkHelper wifiHelper,
            ContinuityPeer continuity,
            Runnable onModeChangedCallback
    ) {
        this.activity = activity;
        this.wifiHelper = wifiHelper;
        this.continuity = continuity;
        this.onModeChangedCallback = onModeChangedCallback;
    }

    public LinearLayout buildView() {
        if (rootView != null) return rootView;

        LinearLayout root = new LinearLayout(activity);
        root.setOrientation(LinearLayout.VERTICAL);

        // Card 0: Master Toggle (Agent Mode ON / OFF)
        LinearLayout masterCard = makeCard(BG_CARD);
        LinearLayout masterHdr = new LinearLayout(activity);
        masterHdr.setOrientation(LinearLayout.HORIZONTAL);
        masterHdr.setGravity(Gravity.CENTER_VERTICAL);

        TextView masterTitle = makeSectionTitle("Chế độ Máy nguồn — Omni Agent");
        masterHdr.addView(masterTitle, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        modeBadgeView = new TextView(activity);
        modeBadgeView.setTextSize(11);
        modeBadgeView.setTypeface(Typeface.DEFAULT_BOLD);
        modeBadgeView.setPadding(dp(10), dp(4), dp(10), dp(4));
        masterHdr.addView(modeBadgeView);
        masterCard.addView(masterHdr);

        deviceInfoView = new TextView(activity);
        deviceInfoView.setTextColor(0xFF38BDF8);
        deviceInfoView.setTextSize(12.5f);
        deviceInfoView.setPadding(0, dp(2), 0, dp(6));
        masterCard.addView(deviceInfoView);

        modeDescView = makeBodyText();
        masterCard.addView(modeDescView);

        modeToggleBtn = makeActionButton("Bật chế độ Máy nguồn", ACCENT_BLUE, R.drawable.ic_ui_power, v -> toggleAgentMode());
        masterCard.addView(modeToggleBtn);
        root.addView(masterCard);

        // Card 1: Quick-Connect QR
        qrCard = makeCard(BG_SUBCARD);
        qrCard.addView(makeSectionTitle("QR Kết nối nhanh (Quét từ Fold / Mac / Android)"));
        FrameLayout qrFrame = new FrameLayout(activity);
        GradientDrawable qrFrameBg = new GradientDrawable();
        qrFrameBg.setColor(0xFFFFFFFF);
        qrFrameBg.setCornerRadius(dp(12));
        qrFrame.setBackground(qrFrameBg);
        qrFrame.setPadding(dp(10), dp(10), dp(10), dp(10));
        qrImageView = new ImageView(activity);
        qrImageView.setScaleType(ImageView.ScaleType.FIT_CENTER);
        qrImageView.setAdjustViewBounds(true);
        qrFrame.addView(qrImageView, new FrameLayout.LayoutParams(dp(208), dp(208), Gravity.CENTER));
        LinearLayout.LayoutParams lpQrFrame = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpQrFrame.gravity = Gravity.CENTER_HORIZONTAL;
        lpQrFrame.topMargin = dp(4);
        lpQrFrame.bottomMargin = dp(8);
        qrCard.addView(qrFrame, lpQrFrame);

        qrSummaryView = new TextView(activity);
        qrSummaryView.setTextColor(0xFFCBD5E1);
        qrSummaryView.setTextSize(11.5f);
        qrSummaryView.setTypeface(Typeface.MONOSPACE);
        qrSummaryView.setGravity(Gravity.CENTER_HORIZONTAL);
        qrSummaryView.setPadding(0, 0, 0, dp(6));
        qrCard.addView(qrSummaryView);

        qrCard.addView(makeActionButton("Sao chép link ghép nối", ACCENT_BLUE, R.drawable.ic_ui_link, v -> copyPairingLink()));
        wifiDirectToggleBtn = makeActionButton(
                "Bật Wi-Fi Direct P2P (Không cần router)",
                0xFF0F766E,
                R.drawable.ic_ui_wifi,
                v -> {
                    if (!AgentModePrefs.isAgentModeEnabled(activity)) {
                        Toast.makeText(activity, "Hãy bật chế độ Máy nguồn trước", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    AgentDaemonService.toggleWifiDirectGroup(activity);
                    mainHandler.postDelayed(this::refreshNow, 400L);
                }
        );
        qrCard.addView(wifiDirectToggleBtn);
        root.addView(qrCard);

        // Card 2: Auto Wireless ADB
        LinearLayout adbCard = makeCard(BG_SUBCARD);
        adbCard.addView(makeSectionTitle("Auto Wireless ADB"));
        adbStatusView = makeBodyText();
        adbCard.addView(adbStatusView);

        adbCommandHintView = new TextView(activity);
        adbCommandHintView.setTextColor(COLOR_WARN);
        adbCommandHintView.setTextSize(11.5f);
        adbCommandHintView.setTypeface(Typeface.MONOSPACE);
        adbCommandHintView.setTextIsSelectable(true);
        adbCommandHintView.setPadding(0, dp(2), 0, dp(8));
        adbCommandHintView.setText("adb shell pm grant " + activity.getPackageName() + " android.permission.WRITE_SECURE_SETTINGS");
        adbCard.addView(adbCommandHintView);

        adbCard.addView(makeActionButton("Bật ADB & Lên lịch tự động", ACCENT_BLUE, R.drawable.ic_ui_zap, v -> applyAndRefresh()));
        adbCard.addView(makeActionButton("Kiểm tra Self-Heal (ADB Cycle)", ACCENT_SLATE, R.drawable.ic_ui_refresh_cw, v -> runSelfHealTest()));
        root.addView(adbCard);

        // Card 2.5: Headless & Zero-ADB Appliance (Pixel 1..10 / Wallet Safe)
        LinearLayout apCard = makeCard(BG_SUBCARD);
        apCard.addView(makeSectionTitle("Headless & Zero-ADB Appliance (Quay Vlog / Micro-Server)"));
        applianceStatusView = makeBodyText();
        apCard.addView(applianceStatusView);

        applianceTokenView = new TextView(activity);
        applianceTokenView.setTextColor(0xFF93C5FD);
        applianceTokenView.setTextSize(11.5f);
        applianceTokenView.setTypeface(Typeface.MONOSPACE);
        applianceTokenView.setPadding(0, dp(2), 0, dp(6));
        apCard.addView(applianceTokenView);

        LinearLayout tokRow = new LinearLayout(activity);
        tokRow.setOrientation(LinearLayout.HORIZONTAL);
        Button copyTokBtn = makeActionButton("Sao chép Token", ACCENT_SLATE, R.drawable.ic_ui_clipboard, v -> {
            String tok = AppliancePrefs.getOrCreateOwnerToken(activity);
            ClipboardManager cm = (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null) {
                cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute Owner Token", tok));
                Toast.makeText(activity, "Đã chép Owner Token", Toast.LENGTH_SHORT).show();
            }
        });
        LinearLayout.LayoutParams lpT1 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f);
        lpT1.rightMargin = dp(6);
        tokRow.addView(copyTokBtn, lpT1);
        Button rotTokBtn = makeActionButton("Đổi Token", COLOR_DANGER, R.drawable.ic_ui_refresh_cw, v -> {
            AppliancePrefs.rotateOwnerToken(activity);
            refreshNow();
            Toast.makeText(activity, "Đã xoay vòng Owner Token mới", Toast.LENGTH_SHORT).show();
        });
        tokRow.addView(rotTokBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));
        apCard.addView(tokRow);

        LinearLayout camRow = new LinearLayout(activity);
        camRow.setOrientation(LinearLayout.HORIZONTAL);
        Button photoBtn = makeActionButton("Chụp ảnh Cam2", ACCENT_BLUE, R.drawable.ic_ui_camera, v -> {
            new Thread(() -> {
                String msg;
                try {
                    ApplianceCameraController cam = AgentDaemonService.ensureCameraController(activity);
                    String res = cam.capturePhotoJson("back", false);
                    msg = "Đã chụp: " + ApplianceProtocol.jsonStringField(res, "name", "OK");
                } catch (Throwable t) {
                    msg = "Lỗi chụp: " + t.getMessage();
                }
                final String out = msg;
                mainHandler.post(() -> {
                    Toast.makeText(activity, out, Toast.LENGTH_SHORT).show();
                    refreshNow();
                });
            }, "ap-photo").start();
        });
        LinearLayout.LayoutParams lpC1 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f);
        lpC1.rightMargin = dp(6);
        camRow.addView(photoBtn, lpC1);
        applianceRecBtn = makeActionButton("Quay 1080p", 0xFF0F766E, R.drawable.ic_ui_film, v -> {
            new Thread(() -> {
                String msg;
                try {
                    ApplianceCameraController cam = AgentDaemonService.ensureCameraController(activity);
                    if (cam.isRecording()) {
                        String res = cam.stopRecordingJson();
                        msg = "Đã dừng: " + ApplianceProtocol.jsonStringField(res, "name", "MP4");
                    } else {
                        String res = cam.startRecordingJson("back", 1920, 1080, 30, 16, true, 0, 1.0, false);
                        msg = "Đang quay: " + ApplianceProtocol.jsonStringField(res, "name", "MP4");
                    }
                } catch (Throwable t) {
                    msg = "Lỗi quay: " + t.getMessage();
                }
                final String out = msg;
                mainHandler.post(() -> {
                    Toast.makeText(activity, out, Toast.LENGTH_SHORT).show();
                    refreshNow();
                });
            }, "ap-rec").start();
        });
        camRow.addView(applianceRecBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));
        apCard.addView(camRow);

        volumeTriggerCheck = new android.widget.CheckBox(activity);
        volumeTriggerCheck.setText("Nhấn giữ Volume+ (>=0.8s) để Bật/Tắt quay Vlog (rung phản hồi)");
        volumeTriggerCheck.setTextColor(TEXT_PRIMARY);
        volumeTriggerCheck.setTextSize(12);
        volumeTriggerCheck.setChecked(AppliancePrefs.isVolumeTriggerEnabled(activity));
        volumeTriggerCheck.setOnCheckedChangeListener((b, checked) ->
                AppliancePrefs.setVolumeTriggerEnabled(activity, checked));
        apCard.addView(volumeTriggerCheck);

        apCard.addView(makeActionButton("Cấp quyền Camera / Mic / Bluetooth", ACCENT_SLATE, R.drawable.ic_ui_lock, v -> requestRuntimePermissions()));
        root.addView(apCard);

        // Card 3: Notification Mirroring
        LinearLayout notifCard = makeCard(BG_SUBCARD);
        notifCard.addView(makeSectionTitle("Chuyển tiếp Thông báo (Notification Bridge)"));
        notifStatusView = makeBodyText();
        notifCard.addView(notifStatusView);
        notifCard.addView(makeActionButton("Mở Cài đặt Truy cập Thông báo", 0xFF0EA5E9, R.drawable.ic_ui_bell, v -> openNotificationAccessSettings()));
        root.addView(notifCard);

        // Card 4: Secure UI Accessibility Bridge
        LinearLayout a11yCard = makeCard(BG_SUBCARD);
        a11yCard.addView(makeSectionTitle("Cầu nối Màn hình Bảo mật (FLAG_SECURE / Passkey)"));
        a11yStatusView = makeBodyText();
        a11yCard.addView(a11yStatusView);
        a11yCard.addView(makeActionButton("Tự bật Secure UI Bridge", 0xFF0EA5E9, R.drawable.ic_ui_shield, v -> {
            boolean ok = AdbAutoEnabler.ensureSecureAccessibilityEnabled(activity);
            refreshNow();
            Toast.makeText(
                    activity,
                    ok ? "Đã bật Secure UI Bridge" : "Cần cấp WRITE_SECURE_SETTINGS hoặc bật thủ công trong Trợ năng",
                    Toast.LENGTH_SHORT
            ).show();
        }));
        a11yCard.addView(makeActionButton("Mở Cài đặt Trợ năng (Accessibility)", ACCENT_SLATE, R.drawable.ic_ui_settings, v -> openAccessibilitySettings()));
        root.addView(a11yCard);

        // Card 5: Mock GPS Injection
        LinearLayout gpsCard = makeCard(BG_SUBCARD);
        gpsCard.addView(makeSectionTitle("Nhận GPS Giả lập (Mock GPS Injection)"));
        gpsStatusView = makeBodyText();
        gpsCard.addView(gpsStatusView);
        gpsCard.addView(makeActionButton("Cấp quyền Vị trí / Thông báo / Wi-Fi", ACCENT_SLATE, R.drawable.ic_ui_map_pin, v -> requestRuntimePermissions()));
        gpsCard.addView(makeActionButton("Mở Tùy chọn nhà phát triển (Chọn Mock App)", ACCENT_SLATE, R.drawable.ic_ui_wrench, v -> openDeveloperSettings()));
        gpsCard.addView(makeActionButton("Dừng Mock GPS", COLOR_DANGER, R.drawable.ic_ui_square, v -> {
            MockLocationEngine gps = AgentDaemonService.getMockLocationEngine();
            if (gps != null) gps.stopMocking();
            refreshNow();
            Toast.makeText(activity, "Đã dừng Mock GPS", Toast.LENGTH_SHORT).show();
        }));
        root.addView(gpsCard);

        // Card 6: PXDR v2 Continuity + Relay
        LinearLayout pxdrCard = makeCard(BG_SUBCARD);
        pxdrCard.addView(makeSectionTitle("PXDR v2 (:5567), Bridge (:5568) & Relay (ORLY v2)"));
        pxdrStatusView = makeBodyText();
        pxdrCard.addView(pxdrStatusView);

        peersListView = new TextView(activity);
        peersListView.setTextColor(0xFFCBD5E1);
        peersListView.setTextSize(12);
        peersListView.setTypeface(Typeface.MONOSPACE);
        peersListView.setPadding(0, dp(4), 0, dp(8));
        pxdrCard.addView(peersListView);

        p2pRelayStatusView = makeBodyText();
        pxdrCard.addView(p2pRelayStatusView);

        pxdrCard.addView(makeActionButton("Khởi động lại Daemon & Phát PXDR", 0xFF059669, R.drawable.ic_ui_refresh_cw, v -> {
            if (!AgentModePrefs.isAgentModeEnabled(activity)) {
                Toast.makeText(activity, "Chế độ Máy nguồn đang tắt", Toast.LENGTH_SHORT).show();
                return;
            }
            AgentDaemonService.restartDaemon(activity);
            mainHandler.postDelayed(this::refreshNow, 400L);
            Toast.makeText(activity, "Đã khởi động lại daemon Máy nguồn", Toast.LENGTH_SHORT).show();
        }));
        pxdrCard.addView(makeActionButton("Gửi Clipboard tới tất cả máy", ACCENT_SLATE, R.drawable.ic_ui_clipboard, v -> broadcastClipboardNow()));
        pxdrCard.addView(makeActionButton("Thêm IP thủ công (Hint IP)", ACCENT_SLATE, R.drawable.ic_ui_plus, v -> promptAddHintIp()));
        pxdrCard.addView(makeActionButton("Xóa danh sách IP thủ công", 0xFF334155, R.drawable.ic_ui_trash_2, v -> clearHintIps()));
        pxdrCard.addView(makeActionButton("Cấu hình Cloud Relay (ORLY v2)", ACCENT_BLUE, R.drawable.ic_ui_globe, v -> promptConfigureCloudRelay()));
        pxdrCard.addView(makeActionButton("Thông tin ứng dụng (App Info)", ACCENT_SLATE, R.drawable.ic_ui_info, v -> openAppInfoSettings()));
        root.addView(pxdrCard);

        rootView = root;
        refreshNow();
        return root;
    }

    public void setTabVisible(boolean visible) {
        this.tabVisible = visible;
        mainHandler.removeCallbacks(uiTicker);
        if (visible && resumed) {
            refreshNow();
            mainHandler.postDelayed(uiTicker, 2000L);
        }
    }

    public void onResume() {
        resumed = true;
        AgentDaemonService.addStatusListener(this);
        if (AgentModePrefs.isAgentModeEnabled(activity)) {
            AgentDaemonService.ensureStarted(activity);
        }
        mainHandler.removeCallbacks(uiTicker);
        if (tabVisible) {
            refreshNow();
            mainHandler.postDelayed(uiTicker, 2000L);
        }
    }

    public void onPause() {
        resumed = false;
        AgentDaemonService.removeStatusListener(this);
        mainHandler.removeCallbacks(uiTicker);
    }

    public void onDestroy() {
        mainHandler.removeCallbacksAndMessages(null);
        if (cachedQrBitmap != null && !cachedQrBitmap.isRecycled()) {
            cachedQrBitmap.recycle();
            cachedQrBitmap = null;
        }
    }

    public void onRequestPermissionsResult(int requestCode) {
        if (requestCode == REQ_AGENT_PERMS) {
            refreshNow();
        }
    }

    @Override
    public void onAgentStatusChanged() {
        if (resumed && tabVisible) {
            mainHandler.post(this::refreshNow);
        }
    }

    private ContinuityPeer activePeer() {
        ContinuityPeer live = VmSessionService.getSharedContinuityPeer();
        return live != null ? live : continuity;
    }

    private void toggleAgentMode() {
        boolean next = !AgentModePrefs.isAgentModeEnabled(activity);
        AgentModePrefs.setAgentModeEnabled(activity, next);
        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(activity);
        if (next) {
            int adbPort = AdbAutoEnabler.detectAdbPort(activity);
            if (peer != null) {
                peer.setAgentAdvertising(true, adbPort);
            }
            if (AdbAutoEnabler.hasWriteSecureSettings(activity)) {
                AdbAutoEnabler.tryEnableIfWifi(activity);
                AdbAutoEnabler.ensureSecureAccessibilityEnabled(activity);
            }
            AdbAutoEnabler.scheduleAllJobs(activity);
            AgentDaemonService.ensureStarted(activity);
            Toast.makeText(activity, "Đã bật chế độ Máy nguồn (Agent)", Toast.LENGTH_SHORT).show();
        } else {
            AdbAutoEnabler.cancelAllJobs(activity);
            AgentDaemonService.stopDaemon(activity);
            Toast.makeText(activity, "Đã tắt chế độ Máy nguồn — không chạy nền", Toast.LENGTH_SHORT).show();
        }
        if (onModeChangedCallback != null) {
            onModeChangedCallback.run();
        }
        refreshNow();
    }

    private void applyAndRefresh() {
        if (!AgentModePrefs.isAgentModeEnabled(activity)) {
            AgentModePrefs.setAgentModeEnabled(activity, true);
            if (onModeChangedCallback != null) onModeChangedCallback.run();
        }
        if (AdbAutoEnabler.hasWriteSecureSettings(activity)) {
            AdbAutoEnabler.setAdbWifiEnabled(activity, true);
        } else {
            Toast.makeText(activity, "Chưa được cấp quyền WRITE_SECURE_SETTINGS", Toast.LENGTH_SHORT).show();
        }
        AdbAutoEnabler.scheduleAllJobs(activity);
        AgentDaemonService.ensureStarted(activity);
        refreshNow();
    }

    private void runSelfHealTest() {
        if (!AdbAutoEnabler.hasWriteSecureSettings(activity)) {
            Toast.makeText(activity, "Cần cấp quyền WRITE_SECURE_SETTINGS", Toast.LENGTH_SHORT).show();
            return;
        }
        selfHealMessage = "Đang chạy kiểm tra tự phục hồi ADB...";
        refreshNow();
        AdbAutoEnabler.suppressAutoWatchForMs(10_000L);
        new Thread(() -> {
            boolean offOk = AdbAutoEnabler.setAdbWifiEnabled(activity.getApplicationContext(), false);
            AdbAutoEnabler.sleepQuietly(3500L);
            boolean onOk = AdbAutoEnabler.setAdbWifiEnabled(activity.getApplicationContext(), true);
            AdbAutoEnabler.sleepQuietly(1000L);
            boolean nowOn = AdbAutoEnabler.isAdbWifiEnabled(activity.getApplicationContext());
            selfHealMessage = (offOk && onOk && nowOn)
                    ? "Self-Heal: OK"
                    : ("Self-Heal: LỖI (off=" + offOk + " on=" + onOk + " now=" + nowOn + ")");
            mainHandler.post(this::refreshNow);
        }, "ui-self-heal").start();
    }

    public void refreshNow() {
        if (rootView == null) return;

        boolean agentOn = AgentModePrefs.isAgentModeEnabled(activity);
        ContinuityPeer peer = activePeer();
        WifiNetworkHelper wh = wifiHelper != null ? wifiHelper : VmSessionService.getSharedWifiHelper(activity);
        String wlanIp = wh != null ? wh.getLocalWlanIp() : "";

        // Master status card
        modeBadgeView.setText(agentOn ? "ĐANG BẬT" : "ĐANG TẮT");
        modeBadgeView.setTextColor(agentOn ? 0xFF86EFAC : TEXT_SECONDARY);
        GradientDrawable badgeBg = new GradientDrawable();
        badgeBg.setColor(agentOn ? 0x2222C55E : 0x2264748B);
        badgeBg.setCornerRadius(dp(999));
        badgeBg.setStroke(dp(1), agentOn ? 0x6622C55E : 0x4464748B);
        modeBadgeView.setBackground(badgeBg);

        String model = Build.MODEL != null ? Build.MODEL : "Android";
        deviceInfoView.setText(model
                + " • Android " + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + ")"
                + (wlanIp.isEmpty() ? "" : (" • WLAN " + wlanIp)));

        modeDescView.setText(agentOn
                ? "Máy này đang phát tín hiệu PXDR v2 (:5567), chạy nền tự bật Wireless ADB, cầu nối Secure UI / Notification / GPS & Relay."
                : "Mặc định TẮT trên máy điều khiển (như Pixel Fold) để không chạy daemon nền, không giữ WakeLock và không tự bật ADB khi khởi động lại.");

        modeToggleBtn.setText(agentOn ? "Tắt chế độ Máy nguồn (Agent)" : "Bật chế độ Máy nguồn (Agent)");
        GradientDrawable tBg = new GradientDrawable();
        tBg.setColor(agentOn ? COLOR_DANGER : ACCENT_BLUE);
        tBg.setCornerRadius(dp(10));
        modeToggleBtn.setBackground(tBg);

        // Auto Wireless ADB card
        boolean writeSecure = AdbAutoEnabler.hasWriteSecureSettings(activity);
        boolean wifi = AdbAutoEnabler.isWifiConnected(activity);
        boolean adbWifi = AdbAutoEnabler.isAdbWifiEnabled(activity);
        int adbPort = AdbAutoEnabler.detectAdbPort(activity);
        int pendingJobs = AdbAutoEnabler.countPendingJobs(activity);

        StringBuilder adbSb = new StringBuilder();
        adbSb.append("WRITE_SECURE_SETTINGS: ").append(writeSecure ? "ĐÃ CẤP" : "CHƯA CẤP").append('\n');
        adbSb.append("adb_wifi_enabled: ").append(adbWifi ? "1 (BẬT)" : "0 (TẮT)");
        if (adbPort > 0) adbSb.append(" • Port ").append(adbPort);
        adbSb.append('\n');
        adbSb.append("Wi-Fi: ").append(wifi ? "Đã kết nối" : "Chưa kết nối").append('\n');
        adbSb.append("Job tự phục hồi: ").append(pendingJobs);
        if (!selfHealMessage.isEmpty()) {
            adbSb.append('\n').append(selfHealMessage);
        }
        adbStatusView.setText(adbSb.toString());
        adbCommandHintView.setVisibility(writeSecure ? View.GONE : View.VISIBLE);

        // Notification Bridge card
        boolean listenerEnabled = NotifBridgeService.isListenerEnabled(activity);
        boolean listenerBound = NotifBridgeService.isListenerConnected();
        notifStatusView.setText(
                "Quyền đọc thông báo: " + (listenerEnabled ? "ĐÃ BẬT" : "CHƯA BẬT") + "\n"
                        + "Trạng thái kết nối: " + (listenerBound ? (agentOn ? "ĐANG HOẠT ĐỘNG" : "TẠM DỪNG (Agent tắt)") : "CHỜ") + "\n"
                        + "Đã chuyển tiếp: " + NotifBridgeService.getMirroredCount()
                        + " • Action Cache: " + NotifBridgeService.getCachedCount()
        );

        // Secure UI Accessibility card
        boolean a11yEnabled = AdbAutoEnabler.isSecureAccessibilityEnabled(activity);
        boolean a11yBound = SecureUiAccessibilityService.isConnected();
        a11yStatusView.setText(
                "Quyền Trợ năng Secure UI: " + (a11yEnabled ? "ĐÃ BẬT" : "CHƯA BẬT") + "\n"
                        + "Kết nối dịch vụ: " + (a11yBound ? (agentOn ? "ĐANG HOẠT ĐỘNG" : "TẠM DỪNG (Agent tắt)") : "CHỜ") + "\n"
                        + "Trích xuất nút UI khi khóa màn hình, PIN, mật khẩu & Passkey (không cần root)."
        );

        // Mock GPS card
        MockLocationEngine gps = AgentDaemonService.getMockLocationEngine();
        boolean fineLoc = MockLocationEngine.hasFineLocationPermission(activity);
        boolean mockApp = MockLocationEngine.isMockLocationAllowed(activity);
        boolean gpsActive = gps != null && gps.isActive();
        StringBuilder gpsSb = new StringBuilder();
        gpsSb.append("Mock Location AppOps: ").append(mockApp ? "ĐÃ CHỌN" : "CHƯA CHỌN").append('\n');
        gpsSb.append("ACCESS_FINE_LOCATION: ").append(fineLoc ? "ĐÃ CẤP" : "CHƯA CẤP").append('\n');
        if (gpsActive) {
            long ageSec = Math.max(0L, (System.currentTimeMillis() - gps.getLastUpdateMs()) / 1000L);
            gpsSb.append(String.format(Locale.US, "Trạng thái: ĐANG GIẢ LẬP (%.5f, %.5f • %ds trước)",
                    gps.getLastLat(), gps.getLastLon(), ageSec));
        } else {
            gpsSb.append("Trạng thái: CHỜ (tự tắt sau 30s không nhận tọa độ)");
        }
        if (gps != null && !gps.getLastError().isEmpty()) {
            gpsSb.append('\n').append("Lỗi gần nhất: ").append(gps.getLastError());
        }
        gpsStatusView.setText(gpsSb.toString());

        // PXDR v2 + Relay card
        boolean daemonUp = AgentDaemonService.isServiceRunning();
        if (applianceStatusView != null) {
            PixelHardwareProfile hw = AgentDaemonService.currentHardwareProfile();
            ApplianceProtocol.DevicePrivilegeTier tier = AgentDaemonService.currentPrivilegeTier(activity);
            int apPort = AgentDaemonService.getBoundAppliancePort();
            boolean isDo = DeviceOwnerManager.isDeviceOwner(activity);
            ApplianceCameraController cam = AgentDaemonService.ensureCameraController(activity);
            boolean rec = cam != null && cam.isRecording();
            applianceStatusView.setText(
                    "Thiết bị: " + hw.marketingName + " (" + hw.codename + ")\n"
                            + "Bậc quyền: " + tier.wireName + " • Google Wallet: "
                            + (tier == ApplianceProtocol.DevicePrivilegeTier.HEADLESS_ROOT ? "Cần chú ý (Root)" : "AN TOÀN") + "\n"
                            + "Xuất hình: " + (hw.hasUsbCDpAltMode ? "USB-C DP Alt Mode (DeX)" : "Virtual Display / DisplayLink")
                            + " • Vân tay lưng: " + (hw.hasRearFingerprint ? "Có" : "Không") + "\n"
                            + "Server :5579: " + (apPort > 0 ? ("ĐANG CHẠY :" + apPort) : (agentOn ? "CHỜ" : "TẮT"))
                            + " • Device Owner: " + (isDo ? "ĐÃ KÍCH HOẠT" : "Không (Tùy chọn)") + "\n"
                            + "Camera2: " + (rec ? ("ĐANG QUAY " + cam.getActiveFileName()) : "Sẵn sàng")
            );
            if (applianceTokenView != null) {
                applianceTokenView.setText("Owner Token: " + AppliancePrefs.maskToken(AppliancePrefs.getOrCreateOwnerToken(activity)));
            }
            if (applianceRecBtn != null) {
                applianceRecBtn.setText(rec ? "Dừng quay" : "Quay 1080p");
            }
            if (volumeTriggerCheck != null && volumeTriggerCheck.isChecked() != AppliancePrefs.isVolumeTriggerEnabled(activity)) {
                volumeTriggerCheck.setChecked(AppliancePrefs.isVolumeTriggerEnabled(activity));
            }
        }
        String ports = peer != null
                ? ("TCP :" + peer.getBoundTcpPort() + " / UDP :" + peer.getBoundUdpPort())
                : "Chưa mở";
        List<String> hints = AgentModePrefs.loadHintIps(activity);
        pxdrStatusView.setText(
                "Daemon Máy nguồn: " + (agentOn ? (daemonUp ? "ĐANG CHẠY" : "ĐANG KHỞI ĐỘNG") : "ĐÃ TẮT") + "\n"
                        + "PXDR dùng chung: " + ports + " • Vai trò: " + (peer != null ? peer.getSelfRole() : "-") + "\n"
                        + "Bridge nội bộ: 127.0.0.1:" + PxdrProtocol.LOCAL_BRIDGE_PORT + "\n"
                        + "IP thủ công (Hints): " + (hints.isEmpty() ? "(trống)" : String.join(", ", hints))
        );

        List<ContinuityPeer.PeerInfo> peers = peer != null ? peer.getPeers() : new ArrayList<>();
        if (peers.isEmpty()) {
            peersListView.setText("Thiết bị LAN (≤20s): Chưa phát hiện");
        } else {
            long now = System.currentTimeMillis();
            StringBuilder pb = new StringBuilder();
            pb.append("Thiết bị LAN (").append(peers.size()).append("):\n");
            for (ContinuityPeer.PeerInfo p : peers) {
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

        AwareP2pBridge ab = AgentDaemonService.getAwareBridge();
        OutboundRelayClient rc = AgentDaemonService.getOutboundRelayClient();
        OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(activity);
        WifiDirectGroupBridge wd = AgentDaemonService.getDirectBridge();
        String selfId = peer != null ? peer.getSelfId() : "-";
        String awareStr = ab != null ? ab.getStatusSummary() : (agentOn ? "Đang chờ..." : "Đã tắt");
        String lanStr = rc != null ? rc.getLanStatus() : (agentOn ? "Đang chờ..." : "Đã tắt");
        String cloudStr = rc != null ? rc.getCloudStatus()
                : (cfg.isConfigured() ? (cfg.host + ":" + cfg.port + (agentOn ? "" : " (tắt)")) : "Chưa cấu hình");
        String directStr = wd != null ? wd.getStatusSummary() : "Đã tắt";
        p2pRelayStatusView.setText(
                "Agent ID: " + selfId + "\n"
                        + "Wi-Fi Aware P2P: " + awareStr + "\n"
                        + "Wi-Fi Direct P2P: " + directStr + "\n"
                        + "LAN ORLY v2: " + lanStr + "\n"
                        + "Cloud ORLY v2: " + cloudStr
        );

        qrCard.setVisibility(agentOn ? View.VISIBLE : View.GONE);
        if (agentOn) {
            updateQuickConnectQr(peer, wlanIp, adbPort);
        }
    }

    private String buildCurrentPairingUri(ContinuityPeer peer, String wlanIp, int adbPort) {
        OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(activity);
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
        return OmniPairCode.encodeOmniPair(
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
    }

    private void updateQuickConnectQr(ContinuityPeer peer, String wlanIp, int adbPort) {
        if (qrImageView == null || qrSummaryView == null) return;
        WifiDirectGroupBridge wd = AgentDaemonService.getDirectBridge();
        boolean directRunning = wd != null && wd.isStartingOrActive();
        if (wifiDirectToggleBtn != null) {
            wifiDirectToggleBtn.setText(directRunning
                    ? "Tắt Wi-Fi Direct P2P"
                    : "Bật Wi-Fi Direct P2P (Không cần router)");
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
                qrSummaryView.setText("Lỗi tạo QR: " + t.getMessage());
                return;
            }
        }
        StringBuilder sb = new StringBuilder();
        sb.append("IP: ").append((wlanIp != null && !wlanIp.isEmpty()) ? wlanIp : "(chưa có Wi-Fi)");
        sb.append(" • ADB: ").append(adbPort > 0 ? adbPort : 5555);
        OutboundRelayClient.CloudRelayConfig cfg = OutboundRelayClient.loadCloudConfig(activity);
        if (cfg.isConfigured()) {
            sb.append("\nRelay: ").append(cfg.host).append(':').append(cfg.port);
        }
        if (wd != null && wd.isActive()) {
            sb.append("\nDirect P2P: ").append(wd.getSsid()).append(" (").append(wd.getGroupOwnerIp()).append(')');
        }
        qrSummaryView.setText(sb.toString());
    }

    private void copyPairingLink() {
        ContinuityPeer peer = activePeer();
        WifiNetworkHelper wh = wifiHelper != null ? wifiHelper : VmSessionService.getSharedWifiHelper(activity);
        String wlanIp = wh != null ? wh.getLocalWlanIp() : "";
        int adbPort = AdbAutoEnabler.detectAdbPort(activity);
        String link = buildCurrentPairingUri(peer, wlanIp, adbPort);
        ClipboardManager cm = (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute Pairing Link", link));
            Toast.makeText(activity, "Đã sao chép link ghép nối", Toast.LENGTH_SHORT).show();
        }
    }

    private void openNotificationAccessSettings() {
        try {
            Intent detail = new Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS);
            detail.putExtra(
                    Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME,
                    new ComponentName(activity, NotifBridgeService.class).flattenToString()
            );
            activity.startActivity(detail);
            return;
        } catch (Throwable ignored) {}
        try {
            activity.startActivity(new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(activity, "Không mở được Cài đặt Truy cập Thông báo", Toast.LENGTH_SHORT).show();
        }
    }

    private void openAccessibilitySettings() {
        try {
            activity.startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(activity, "Không mở được Cài đặt Trợ năng", Toast.LENGTH_SHORT).show();
        }
    }

    private void requestRuntimePermissions() {
        List<String> needed = new ArrayList<>();
        if (activity.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.ACCESS_FINE_LOCATION);
        }
        if (activity.checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.ACCESS_COARSE_LOCATION);
        }
        if (Build.VERSION.SDK_INT >= 33
                && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.POST_NOTIFICATIONS);
        }
        if (Build.VERSION.SDK_INT >= 33
                && activity.checkSelfPermission("android.permission.NEARBY_WIFI_DEVICES") != PackageManager.PERMISSION_GRANTED) {
            needed.add("android.permission.NEARBY_WIFI_DEVICES");
        }
        if (activity.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.CAMERA);
        }
        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.RECORD_AUDIO);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
                && activity.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.BLUETOOTH_CONNECT);
        }
        if (needed.isEmpty()) {
            Toast.makeText(activity, "Đã cấp đủ quyền Vị trí, Nearby Wi-Fi, Thông báo, Camera, Mic & Bluetooth", Toast.LENGTH_SHORT).show();
        } else {
            activity.requestPermissions(needed.toArray(new String[0]), REQ_AGENT_PERMS);
        }
    }

    private void openDeveloperSettings() {
        try {
            activity.startActivity(new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS));
        } catch (Throwable t) {
            Toast.makeText(activity, "Hãy bật Tùy chọn nhà phát triển trong Cài đặt trước", Toast.LENGTH_SHORT).show();
        }
    }

    private void openAppInfoSettings() {
        try {
            Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
            intent.setData(Uri.parse("package:" + activity.getPackageName()));
            activity.startActivity(intent);
        } catch (Throwable ignored) {}
    }

    private void promptConfigureCloudRelay() {
        OutboundRelayClient.CloudRelayConfig cur = OutboundRelayClient.loadCloudConfig(activity);
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(18), dp(10), dp(18), dp(4));

        EditText hostInput = new EditText(activity);
        hostInput.setHint("Cloud Relay Host (để trống để tắt)");
        hostInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        hostInput.setText(cur.host);
        form.addView(hostInput);

        EditText portInput = new EditText(activity);
        portInput.setHint("Port (mặc định 5579)");
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        portInput.setText(String.valueOf(cur.port));
        form.addView(portInput);

        EditText tokenInput = new EditText(activity);
        tokenInput.setHint("ORLY v2 Auth Token (tùy chọn)");
        tokenInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        tokenInput.setText(cur.token);
        form.addView(tokenInput);

        new AlertDialog.Builder(activity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("Cấu hình Cloud Relay (ORLY v2)")
                .setMessage("Agent đăng ký TCP ngược để Mac / Fold kết nối xuyên router hoặc 4G:")
                .setView(form)
                .setPositiveButton("Lưu", (d, w) -> {
                    String host = hostInput.getText().toString().trim();
                    int port = OutboundRelayClient.DEFAULT_CLOUD_PORT;
                    try {
                        port = Integer.parseInt(portInput.getText().toString().trim());
                    } catch (NumberFormatException ignored) {}
                    if (port <= 0 || port > 65535) port = OutboundRelayClient.DEFAULT_CLOUD_PORT;
                    String token = tokenInput.getText().toString().trim();
                    OutboundRelayClient.saveCloudConfig(activity, host, port, token);
                    AgentDaemonService.reloadCloudRelayConfig();
                    refreshNow();
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void promptAddHintIp() {
        EditText input = new EditText(activity);
        input.setHint("vd: 192.168.1.100");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);

        new AlertDialog.Builder(activity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("Thêm IP PXDR thủ công")
                .setMessage("Dùng khi router bật AP isolation chặn broadcast UDP:")
                .setView(input)
                .setPositiveButton("Thêm", (d, w) -> {
                    String ip = input.getText().toString().trim();
                    if (!ip.isEmpty()) {
                        AgentModePrefs.addHintIp(activity, ip);
                        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(activity);
                        if (peer != null) {
                            peer.addHintIp(ip);
                            peer.announceNow();
                        }
                        refreshNow();
                    }
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void clearHintIps() {
        List<String> old = AgentModePrefs.loadHintIps(activity);
        AgentModePrefs.clearHintIps(activity);
        ContinuityPeer peer = activePeer();
        if (peer != null) {
            for (String ip : old) {
                peer.removeHintIp(ip);
            }
        }
        refreshNow();
    }

    private void broadcastClipboardNow() {
        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(activity);
        if (peer == null) return;
        ClipboardManager cm = activity.getSystemService(ClipboardManager.class);
        if (cm == null) return;
        ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) {
            Toast.makeText(activity, "Clipboard trống", Toast.LENGTH_SHORT).show();
            return;
        }
        ClipData.Item item = clip.getItemAt(0);
        CharSequence text = item.getText();
        if (text != null && text.length() > 0) {
            peer.broadcastClipboard(text.toString());
            Toast.makeText(activity, "Đã phát clipboard văn bản tới các máy", Toast.LENGTH_SHORT).show();
            return;
        }
        Uri uri = item.getUri();
        if (uri != null) {
            new Thread(() -> {
                try (InputStream in = activity.getContentResolver().openInputStream(uri)) {
                    if (in == null) return;
                    Bitmap bmp = BitmapFactory.decodeStream(in);
                    if (bmp == null) return;
                    try {
                        ByteArrayOutputStream bos = new ByteArrayOutputStream();
                        bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
                        byte[] png = bos.toByteArray();
                        if (png.length <= PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
                            peer.broadcastImageClipboard(png, bmp.getWidth(), bmp.getHeight());
                            mainHandler.post(() -> Toast.makeText(activity, "Đã phát ảnh clipboard", Toast.LENGTH_SHORT).show());
                        }
                    } finally {
                        bmp.recycle();
                    }
                } catch (Throwable t) {
                    mainHandler.post(() -> Toast.makeText(activity, "Lỗi gửi ảnh clipboard: " + t.getMessage(), Toast.LENGTH_SHORT).show());
                }
            }, "clip-img-push").start();
            return;
        }
        Toast.makeText(activity, "Clipboard không có văn bản hoặc ảnh", Toast.LENGTH_SHORT).show();
    }

    // --- UI Builders ---

    private LinearLayout makeCard(int bgColor) {
        LinearLayout card = new LinearLayout(activity);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(14), dp(14), dp(14), dp(14));

        GradientDrawable bg = new GradientDrawable();
        bg.setColor(bgColor);
        bg.setCornerRadius(dp(14));
        bg.setStroke(dp(1), 0x22FFFFFF);
        card.setBackground(bg);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
        );
        lp.bottomMargin = dp(10);
        card.setLayoutParams(lp);
        return card;
    }

    private TextView makeSectionTitle(String text) {
        TextView tv = new TextView(activity);
        tv.setText(text);
        tv.setTextColor(0xFF38BDF8);
        tv.setTextSize(14);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding(0, 0, 0, dp(6));
        return tv;
    }

    private TextView makeBodyText() {
        TextView tv = new TextView(activity);
        tv.setTextColor(TEXT_PRIMARY);
        tv.setTextSize(12.5f);
        tv.setLineSpacing(dp(3), 1.0f);
        tv.setPadding(0, 0, 0, dp(6));
        return tv;
    }

    private Button makeActionButton(String label, int color, int iconRes, View.OnClickListener click) {
        Button btn = new Button(activity);
        btn.setText(label);
        btn.setAllCaps(false);
        btn.setTextColor(0xFFFFFFFF);
        btn.setTextSize(13);
        btn.setGravity(Gravity.CENTER);
        if (iconRes != 0) {
            UiIcons.applyStartIcon(btn, iconRes, 15, 0xFFFFFFFF);
        }
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(dp(10));
        btn.setBackground(bg);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
        );
        lp.topMargin = dp(6);
        btn.setLayoutParams(lp);
        btn.setPadding(dp(12), dp(10), dp(12), dp(10));
        btn.setOnClickListener(click);
        return btn;
    }

    private int dp(int v) {
        return Math.round(v * activity.getResources().getDisplayMetrics().density);
    }
}
