package local.mike.pixel3controller;

import android.app.ActivityManager;
import android.app.KeyguardManager;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.os.BatteryManager;
import android.os.Handler;
import android.os.Looper;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import local.mike.pixel3controller.agent.SecureUiAccessibilityService;
import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.GapA2aCore;

/**
 * Executes GAP/A2A actions directly on Android without requiring any PC or HTTP server:
 * - target "local": uses Android system managers + SecureUiAccessibilityService
 * - target "ip:port": connects straight to peer Android over Wi-Fi via AdbTcpClient
 */
public final class AndroidDeviceAgentBridge implements GapA2aCore.DeviceActionExecutor {
    private static final Pattern NODE_PATTERN = Pattern.compile(
            "text=\"([^\"]*)\"[^>]*content-desc=\"([^\"]*)\"[^>]*resource-id=\"([^\"]*)\"[^>]*clickable=\"(true|false)\"[^>]*bounds=\"\\[(\\d+),(\\d+)\\]\\[(\\d+),(\\d+)\\]\""
    );

    private final Context appContext;
    private final WifiNetworkHelper wifiHelper;
    private final String target; // "local" or "host:port"
    private final Handler mainHandler = new Handler(Looper.getMainLooper());

    public AndroidDeviceAgentBridge(Context context, WifiNetworkHelper wifiHelper, String target) {
        this.appContext = context.getApplicationContext();
        this.wifiHelper = wifiHelper;
        this.target = (target == null || target.trim().isEmpty()) ? "local" : target.trim();
    }

    private boolean isLocal() {
        return "local".equalsIgnoreCase(target);
    }

    @Override
    public GapA2aCore.DeviceSnapshot getHealth() throws Exception {
        if (isLocal()) {
            Intent bat = appContext.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            int pct = 0;
            int tempTenths = 0;
            if (bat != null) {
                int level = bat.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                int scale = bat.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
                if (level >= 0 && scale > 0) pct = (level * 100) / scale;
                tempTenths = bat.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0);
            }
            int freeRamMb = 0;
            ActivityManager am = appContext.getSystemService(ActivityManager.class);
            if (am != null) {
                ActivityManager.MemoryInfo mi = new ActivityManager.MemoryInfo();
                am.getMemoryInfo(mi);
                freeRamMb = (int) (mi.availMem / (1024L * 1024L));
            }
            KeyguardManager km = appContext.getSystemService(KeyguardManager.class);
            boolean locked = (km != null) && km.isKeyguardLocked();
            return new GapA2aCore.DeviceSnapshot("local", "Thiết bị này", true, pct, tempTenths, freeRamMb, locked, false);
        }

        try (AdbTcpClient adb = connectRemoteAdb()) {
            String batOut = adb.execShellCommand("dumpsys battery", 6000);
            int pct = parseIntAfterKey(batOut, "level:", -1);
            int temp = parseIntAfterKey(batOut, "temperature:", 0);
            String memOut = adb.execShellCommand("cat /proc/meminfo | head -n 5", 4000);
            int availKb = parseMemAvailKb(memOut);
            return new GapA2aCore.DeviceSnapshot(target, target, true, Math.max(0, pct), temp, availKb / 1024, false, false);
        }
    }

    @Override
    public GapA2aCore.ScreenTree getScreenTree() throws Exception {
        if (isLocal()) {
            return SecureUiAccessibilityService.captureCurrentTreeSummary();
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            String xml = adb.execShellCommand("uiautomator dump /dev/tty 2>/dev/null || (uiautomator dump /sdcard/omni_ui.xml >/dev/null && cat /sdcard/omni_ui.xml)", 9000);
            List<GapA2aCore.UiNode> nodes = parseUiAutomatorXml(xml);
            return new GapA2aCore.ScreenTree(target, false, false, nodes);
        }
    }

    @Override
    public String tapLabel(String label) throws Exception {
        if (isLocal()) {
            if (!SecureUiAccessibilityService.isConnected()) {
                throw new IllegalStateException("Chưa bật Omni-Cute Secure UI Accessibility Service (vào tab Máy nguồn để bật).");
            }
            boolean ok = SecureUiAccessibilityService.clickNodeByLabel(label);
            if (!ok) throw new IllegalStateException("Không tìm thấy nút `" + label + "` trên màn hình.");
            return "Đã chạm nút `" + label + "` trên máy này.";
        }
        GapA2aCore.ScreenTree tree = getScreenTree();
        String needle = label.trim().toLowerCase(Locale.ROOT);
        for (GapA2aCore.UiNode n : tree.nodes) {
            if (n.text.toLowerCase(Locale.ROOT).contains(needle)
                    || n.desc.toLowerCase(Locale.ROOT).contains(needle)
                    || n.resId.toLowerCase(Locale.ROOT).contains(needle)) {
                return tapCoords(n.cx, n.cy);
            }
        }
        throw new IllegalStateException("Không tìm thấy `" + label + "` trên " + target);
    }

    @Override
    public String tapCoords(int x, int y) throws Exception {
        if (isLocal()) {
            throw new IllegalStateException("Trên máy này hãy dùng bấm theo nhãn (tapLabel) thay vì tọa độ.");
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            adb.execShellCommand("input tap " + Math.max(0, x) + " " + Math.max(0, y), 5000);
            return "Đã chạm (" + x + "," + y + ") trên " + target;
        }
    }

    @Override
    public String typeText(String text) throws Exception {
        if (isLocal()) {
            if (!SecureUiAccessibilityService.isConnected()) {
                throw new IllegalStateException("Chưa bật Omni-Cute Secure UI Accessibility Service.");
            }
            boolean ok = SecureUiAccessibilityService.inputTextToFocusedNode(text);
            if (!ok) throw new IllegalStateException("Không tìm thấy ô nhập liệu đang focus.");
            return "Đã nhập nội dung trên máy này.";
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            String escaped = escapeShellInputText(text);
            adb.execShellCommand("input text " + escaped, 6000);
            return "Đã nhập nội dung trên " + target;
        }
    }

    @Override
    public String pressKey(int keycode) throws Exception {
        if (isLocal()) {
            boolean ok = SecureUiAccessibilityService.performNavigationKeycode(keycode);
            if (!ok) throw new IllegalStateException("Keycode " + keycode + " cần bật Accessibility Service (hỗ trợ HOME=3, BACK=4, RECENTS=187).");
            return "Đã nhấn keycode " + keycode + " trên máy này.";
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            adb.execShellCommand("input keyevent " + keycode, 5000);
            return "Đã nhấn keycode " + keycode + " trên " + target;
        }
    }

    @Override
    public String launchApp(String pkg) throws Exception {
        if (isLocal()) {
            PackageManager pm = appContext.getPackageManager();
            Intent it = pm.getLaunchIntentForPackage(pkg);
            if (it == null) throw new IllegalStateException("Không tìm thấy ứng dụng `" + pkg + "` trên máy này.");
            it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            appContext.startActivity(it);
            return "Đã mở ứng dụng `" + pkg + "` trên máy này.";
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            adb.execShellCommand("monkey -p " + sanitizePackage(pkg) + " -c android.intent.category.LAUNCHER 1", 7000);
            return "Đã mở ứng dụng `" + pkg + "` trên " + target;
        }
    }

    @Override
    public String setOrientation(String mode) throws Exception {
        if (isLocal()) {
            throw new IllegalStateException("Xoay màn hình hệ thống cục bộ cần quyền WRITE_SETTINGS hoặc chọn máy đích qua Wi-Fi ADB.");
        }
        String m = mode.trim().toLowerCase(Locale.US);
        String cmd;
        if ("landscape".equals(m)) {
            cmd = "settings put system accelerometer_rotation 0 && settings put system user_rotation 1";
        } else if ("portrait".equals(m)) {
            cmd = "settings put system accelerometer_rotation 0 && settings put system user_rotation 0";
        } else {
            cmd = "settings put system accelerometer_rotation 1";
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            adb.execShellCommand(cmd, 5000);
            return "Đã đặt chế độ xoay `" + m + "` trên " + target;
        }
    }

    @Override
    public String setClipboard(String text) throws Exception {
        if (isLocal()) {
            CountDownLatch latch = new CountDownLatch(1);
            mainHandler.post(() -> {
                try {
                    ClipboardManager cm = appContext.getSystemService(ClipboardManager.class);
                    if (cm != null) {
                        cm.setPrimaryClip(ClipData.newPlainText("omni-cute", text));
                    }
                } finally {
                    latch.countDown();
                }
            });
            latch.await(2, TimeUnit.SECONDS);
            return "Đã sao chép vào Clipboard trên máy này.";
        }
        throw new IllegalStateException("Đặt clipboard từ xa qua ADB shell chưa được hỗ trợ trực tiếp trên Android 12+; hãy mở Mirror để đồng bộ clipboard.");
    }

    @Override
    public List<String> getNotifications() throws Exception {
        if (isLocal()) {
            return Collections.singletonList("Xem thông báo trực tiếp trong thanh hệ thống hoặc bật NotificationListener.");
        }
        try (AdbTcpClient adb = connectRemoteAdb()) {
            String out = adb.execShellCommand("dumpsys notification --noredact | grep -E 'android\\.title=|android\\.text=' | head -n 12", 6000);
            List<String> lines = new ArrayList<>();
            for (String line : out.split("\n")) {
                String t = line.trim();
                if (!t.isEmpty()) lines.add(t);
            }
            return lines;
        }
    }

    private AdbTcpClient connectRemoteAdb() throws Exception {
        String host = target;
        int port = 5555;
        int colon = target.lastIndexOf(':');
        if (colon > 0 && colon < target.length() - 1) {
            host = target.substring(0, colon);
            port = Integer.parseInt(target.substring(colon + 1));
        }
        AdbCrypto crypto = AdbCrypto.loadOrCreate(appContext.getFilesDir());
        return AdbTcpClient.connect(host, port, crypto, 6000, 10000, null, wifiHelper);
    }

    private static List<GapA2aCore.UiNode> parseUiAutomatorXml(String xml) {
        List<GapA2aCore.UiNode> out = new ArrayList<>();
        if (xml == null || xml.isEmpty()) return out;
        Matcher m = NODE_PATTERN.matcher(xml);
        int id = 1;
        while (m.find() && out.size() < 96) {
            String text = m.group(1);
            String desc = m.group(2);
            String resId = m.group(3);
            boolean clickable = "true".equals(m.group(4));
            int x1 = Integer.parseInt(m.group(5));
            int y1 = Integer.parseInt(m.group(6));
            int x2 = Integer.parseInt(m.group(7));
            int y2 = Integer.parseInt(m.group(8));
            out.add(new GapA2aCore.UiNode(id++, text, desc, resId, clickable, false, (x1 + x2) / 2, (y1 + y2) / 2));
        }
        return out;
    }

    private static int parseIntAfterKey(String src, String key, int def) {
        if (src == null) return def;
        int idx = src.indexOf(key);
        if (idx < 0) return def;
        int i = idx + key.length();
        while (i < src.length() && Character.isWhitespace(src.charAt(i))) i++;
        int start = i;
        if (i < src.length() && src.charAt(i) == '-') i++;
        while (i < src.length() && Character.isDigit(src.charAt(i))) i++;
        if (i == start) return def;
        try { return Integer.parseInt(src.substring(start, i)); } catch (Exception e) { return def; }
    }

    private static int parseMemAvailKb(String src) {
        int avail = parseIntAfterKey(src, "MemAvailable:", -1);
        if (avail > 0) return avail;
        return Math.max(0, parseIntAfterKey(src, "MemFree:", 0));
    }

    private static String sanitizePackage(String pkg) {
        return pkg.replaceAll("[^A-Za-z0-9._]", "");
    }

    private static String escapeShellInputText(String s) {
        if (s == null) return "";
        return s.replace(" ", "%s").replaceAll("([\"'\\\\$`;&|<>()])", "\\\\$1");
    }
}
