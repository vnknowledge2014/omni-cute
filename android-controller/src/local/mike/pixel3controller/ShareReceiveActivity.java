package local.mike.pixel3controller;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;

/**
 * Android System Share target ("OmniDrop (Gửi sang máy khác / PC)"):
 * Sends photos, videos, files, APKs, URLs or text to remote Android devices (over ADB)
 * or directly to any Continuity peer (Mac/Linux/Windows/Android), bypassing VPN via Wi-Fi binding.
 */
public final class ShareReceiveActivity extends Activity {
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService bgPool = Executors.newCachedThreadPool();

    private final ArrayList<Uri> sharedUris = new ArrayList<>();
    private String sharedText = "";
    private ContinuityPeer continuity;
    private DeviceStore store;

    private static final class ShareTarget {
        final String label;
        final int kind; // 0=vm_push, 1=vm_apk, 2=continuity_peer, 3=manual_peer
        final int iconRes;
        final int iconTint;
        final DeviceStore.SavedDevice vmDevice;
        final ContinuityPeer.PeerInfo peer;

        ShareTarget(String label, int kind, int iconRes, int iconTint, DeviceStore.SavedDevice vmDevice, ContinuityPeer.PeerInfo peer) {
            this.label = label;
            this.kind = kind;
            this.iconRes = iconRes;
            this.iconTint = iconTint;
            this.vmDevice = vmDevice;
            this.peer = peer;
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        store = new DeviceStore(this);
        continuity = VmSessionService.ensureContinuityStarted(this);
        continuity.announceNow();

        parseIncomingIntent(getIntent());
        if (sharedUris.isEmpty() && sharedText.isEmpty()) {
            Toast.makeText(this, "Không có nội dung để chia sẻ", Toast.LENGTH_SHORT).show();
            finish();
            return;
        }

        // Give UDP beacons 350ms to answer before showing picker so LAN peers appear right away
        mainHandler.postDelayed(this::showTargetPicker, 350L);
    }

    @SuppressWarnings("deprecation")
    private void parseIncomingIntent(Intent it) {
        if (it == null) return;
        String action = it.getAction();
        String txt = it.getStringExtra(Intent.EXTRA_TEXT);
        if (txt != null && !txt.isEmpty()) {
            sharedText = txt;
        }
        if (Intent.ACTION_SEND.equals(action)) {
            Uri u = it.getParcelableExtra(Intent.EXTRA_STREAM);
            if (u != null) sharedUris.add(u);
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            ArrayList<Uri> list = it.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                for (Uri u : list) {
                    if (u != null) sharedUris.add(u);
                }
            }
        }
    }

    private void showTargetPicker() {
        List<ShareTarget> targets = new ArrayList<>();

        boolean hasApk = false;
        for (Uri u : sharedUris) {
            String n = VmSessionService.queryDisplayName(this, u).toLowerCase(Locale.US);
            if (n.endsWith(".apk")) {
                hasApk = true;
                break;
            }
        }

        for (DeviceStore.SavedDevice d : store.loadDevices()) {
            if (!sharedUris.isEmpty()) {
                targets.add(new ShareTarget(d.name + " (" + d.ip + ") — Lưu vào VM /Download", 0, R.drawable.ic_ui_smartphone, 0xFF38BDF8, d, null));
                if (hasApk) {
                    targets.add(new ShareTarget("Cài APK lên " + d.name + " (" + d.ip + ")", 1, R.drawable.ic_ui_package, 0xFF2DD4BF, d, null));
                }
            } else {
                targets.add(new ShareTarget("Dán văn bản sang VM " + d.name + " (" + d.ip + ")", 0, R.drawable.ic_ui_clipboard, 0xFF38BDF8, d, null));
            }
        }

        List<ContinuityPeer.PeerInfo> peers = continuity.getPeers();
        boolean isUrl = sharedUris.isEmpty() && isHttpUrl(sharedText);
        for (ContinuityPeer.PeerInfo p : peers) {
            String modeDesc = !sharedUris.isEmpty() ? "OmniDrop Tệp" : (isUrl ? "Mở URL trên máy kia" : "Gửi Clipboard");
            int iconRes = !sharedUris.isEmpty() ? R.drawable.ic_ui_upload : (isUrl ? R.drawable.ic_ui_globe : R.drawable.ic_ui_laptop);
            targets.add(new ShareTarget(p.name + " (" + p.os + " • " + p.ip + ") — " + modeDesc, 2, iconRes, 0xFF22D3EE, null, p));
        }

        targets.add(new ShareTarget("Nhập IP OmniDrop thủ công...", 3, R.drawable.ic_ui_plus, 0xFFA5B4FC, null, null));

        List<UiIcons.IconChoice> choices = new ArrayList<>(targets.size());
        for (ShareTarget t : targets) {
            choices.add(new UiIcons.IconChoice(t.label, t.iconRes, t.iconTint));
        }

        String summary = !sharedUris.isEmpty()
                ? ("Gửi " + sharedUris.size() + " mục (" + VmSessionService.queryDisplayName(this, sharedUris.get(0)) + ")")
                : "Chia sẻ văn bản / liên kết";

        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(summary)
                .setAdapter(UiIcons.makeDialogAdapter(this, choices), (dlg, idx) -> {
                    ShareTarget chosen = targets.get(idx);
                    if (chosen.kind == 3) {
                        promptManualPeerIp();
                    } else {
                        executeShare(chosen);
                    }
                })
                .setOnCancelListener(d -> finish())
                .setNegativeButton("Hủy", (d, w) -> finish())
                .show();
    }

    private void promptManualPeerIp() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Math.round(18 * getResources().getDisplayMetrics().density);
        box.setPadding(pad, pad / 2, pad, 0);

        TextView hint = new TextView(this);
        hint.setText("Nhập IP máy chạy Omni-Cute / Omni Agent (Mac / Linux / Windows / Android):");
        box.addView(hint);

        EditText input = new EditText(this);
        input.setHint("VD: 192.168.1.100");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        box.addView(input);

        new AlertDialog.Builder(this)
                .setTitle("Gửi OmniDrop theo IP")
                .setView(box)
                .setPositiveButton("Gửi", (d, w) -> {
                    String ip = input.getText().toString().trim();
                    if (ip.isEmpty()) {
                        finish();
                        return;
                    }
                    ContinuityPeer.PeerInfo manual = new ContinuityPeer.PeerInfo(
                            "manual_" + ip, ip, "lan", ip, ContinuityPeer.DEFAULT_PORT, System.currentTimeMillis());
                    executeShare(new ShareTarget(ip, 2, R.drawable.ic_ui_upload, 0xFF38BDF8, null, manual));
                })
                .setNegativeButton("Hủy", (d, w) -> finish())
                .setOnCancelListener(d -> finish())
                .show();
    }

    private void executeShare(ShareTarget target) {
        Toast.makeText(getApplicationContext(), "Đang gửi tới " + target.label + "...", Toast.LENGTH_SHORT).show();
        bgPool.execute(() -> {
            try {
                WifiNetworkHelper wifi = VmSessionService.getSharedWifiHelper(this);
                wifi.refreshCachedNetwork();

                if (target.kind == 2 && target.peer != null) {
                    if (!sharedUris.isEmpty()) {
                        for (Uri u : sharedUris) {
                            sendUriToContinuity(u, target.peer.ip, target.peer.tcpPort);
                        }
                        finishWithToast("Đã gửi " + sharedUris.size() + " tệp tới " + target.peer.name);
                    } else if (!sharedText.isEmpty()) {
                        if (isHttpUrl(sharedText)) {
                            continuity.sendUrlHandoff(target.peer, sharedText.trim(), "", false);
                            finishWithToast("Đã gửi liên kết tới " + target.peer.name);
                        } else {
                            continuity.sendClipboardToPeer(target.peer, sharedText);
                            finishWithToast("Đã gửi văn bản tới " + target.peer.name);
                        }
                    }
                    return;
                }

                // ADB push/install/paste to VM
                DeviceStore.SavedDevice dev = target.vmDevice;
                VmSessionService liveSvc = VmSessionService.getActiveInstance();
                if (liveSvc != null && liveSvc.matchesTarget(dev.ip, dev.port) && sharedUris.isEmpty() && !sharedText.isEmpty()) {
                    ControlClient cc = liveSvc.getControlClient();
                    if (cc != null) {
                        cc.sendSetClipboard(sharedText);
                        finishWithToast("Đã gửi văn bản sang clipboard " + dev.name);
                        return;
                    }
                }

                AdbCrypto crypto = AdbCrypto.loadOrCreate(getFilesDir());
                try (AdbTcpClient adb = AdbTcpClient.connect(dev.ip, dev.port, crypto, 15_000, null, wifi)) {
                    if (!sharedUris.isEmpty()) {
                        for (Uri u : sharedUris) {
                            byte[] bytes = VmSessionService.readUriBytes(this, u);
                            String name = ContinuityPeer.sanitizeFilename(VmSessionService.queryDisplayName(this, u));
                            if (target.kind == 1 && name.toLowerCase(Locale.US).endsWith(".apk")) {
                                adb.pushFileSync(bytes, "/data/local/tmp/share_install.apk", 0644);
                                String out = adb.execShellCommand("pm install -r /data/local/tmp/share_install.apk; rm -f /data/local/tmp/share_install.apk", 60_000L);
                                finishWithToast("Cài APK " + dev.name + ": " + out.trim());
                                return;
                            } else {
                                String remote = "/sdcard/Download/" + name;
                                adb.pushFileSync(bytes, remote, 0644);
                                try {
                                    adb.execShellCommand("am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://" + VmSessionService.safeShellArg(remote) + "'", 3000L);
                                } catch (Throwable ignored) {}
                            }
                        }
                        finishWithToast("Đã gửi " + sharedUris.size() + " tệp vào " + dev.name + " (/sdcard/Download)");
                    } else if (!sharedText.isEmpty()) {
                        String safeB64 = android.util.Base64.encodeToString(
                                sharedText.getBytes(java.nio.charset.StandardCharsets.UTF_8), android.util.Base64.NO_WRAP);
                        adb.execShellCommand("service call clipboard 2 i32 0 s16 com.android.shell s16 \"$(echo " + safeB64 + " | base64 -d)\" || true", 3000L);
                        finishWithToast("Đã gửi văn bản tới " + dev.name);
                    }
                }
            } catch (Throwable t) {
                finishWithToast("Lỗi gửi: " + t.getMessage());
            }
        });
    }

    private void sendUriToContinuity(Uri uri, String ip, int port) throws Exception {
        String name = VmSessionService.queryDisplayName(this, uri);
        long size = VmSessionService.queryFileSize(this, uri);
        if (size >= 0) {
            try (InputStream in = getContentResolver().openInputStream(uri)) {
                if (in == null) throw new IllegalStateException("Không mở được tệp");
                continuity.sendFile(ip, port, name, size, in);
            }
        } else {
            byte[] bytes = VmSessionService.readUriBytes(this, uri);
            continuity.sendFile(ip, port, name, bytes.length, new ByteArrayInputStream(bytes));
        }
    }

    private static boolean isHttpUrl(String text) {
        if (text == null) return false;
        String lower = text.trim().toLowerCase(Locale.US);
        return lower.startsWith("http://") || lower.startsWith("https://");
    }

    private void finishWithToast(String msg) {
        mainHandler.post(() -> {
            Toast.makeText(getApplicationContext(), msg, Toast.LENGTH_LONG).show();
            finish();
        });
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        mainHandler.removeCallbacksAndMessages(null);
        bgPool.shutdownNow();
    }
}
