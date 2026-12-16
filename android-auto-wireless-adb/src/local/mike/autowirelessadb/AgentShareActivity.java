package local.mike.autowirelessadb;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ArrayAdapter;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Native Android Share target ("OmniDrop (Gửi sang Fold / PC)") allowing users
 * to push photos, videos, files, URLs, or text directly to Fold / Mac / Linux / Windows via PXDR v2.
 */
public final class AgentShareActivity extends Activity {
    private static final int MODE_FILE = 0;
    private static final int MODE_CLIP_IMAGE = 1;
    private static final int MODE_URL_HANDOFF = 2;
    private static final int MODE_CLIP_TEXT = 3;
    private static final int MODE_RESCAN = 4;
    private static final int MODE_MANUAL_IP = 5;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService bgPool = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "omnidrop-share-tx");
        t.setDaemon(true);
        return t;
    });

    private final ArrayList<Uri> sharedUris = new ArrayList<>();
    private String sharedText = "";
    private String sharedSubject = "";
    private AgentContinuityPeer peerEngine;
    private AlertDialog activeDialog;

    private static final class ShareChoice {
        final String label;
        final int mode;
        final int iconRes;
        final int iconTint;
        final List<AgentContinuityPeer.PeerInfo> targets;

        ShareChoice(String label, int mode, int iconRes, int iconTint, List<AgentContinuityPeer.PeerInfo> targets) {
            this.label = label;
            this.mode = mode;
            this.iconRes = iconRes;
            this.iconTint = iconTint;
            this.targets = targets;
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        peerEngine = AgentDaemonService.ensureContinuityPeer(this);
        AgentDaemonService.ensureStarted(this);
        if (peerEngine != null) {
            peerEngine.announceNow();
        }

        parseIncomingIntent(getIntent());
        if (sharedUris.isEmpty() && sharedText.isEmpty()) {
            Toast.makeText(this, "Không có nội dung để gửi qua OmniDrop", Toast.LENGTH_SHORT).show();
            finish();
            return;
        }

        mainHandler.postDelayed(this::showTargetPicker, 350L);
    }

    @SuppressWarnings("deprecation")
    private void parseIncomingIntent(Intent it) {
        if (it == null) return;
        String action = it.getAction();
        String subj = it.getStringExtra(Intent.EXTRA_SUBJECT);
        if (subj != null && !subj.trim().isEmpty()) {
            sharedSubject = subj.trim();
        }
        String txt = it.getStringExtra(Intent.EXTRA_TEXT);
        if (txt != null && !txt.trim().isEmpty()) {
            sharedText = txt.trim();
        }

        Set<Uri> seen = new LinkedHashSet<>();
        if (Intent.ACTION_SEND.equals(action)) {
            Uri u = it.getParcelableExtra(Intent.EXTRA_STREAM);
            if (u != null) seen.add(u);
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            ArrayList<Uri> list = it.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                for (Uri u : list) {
                    if (u != null) seen.add(u);
                }
            }
        }

        if (seen.isEmpty() && it.getClipData() != null) {
            ClipData cd = it.getClipData();
            for (int i = 0; i < cd.getItemCount(); i++) {
                ClipData.Item item = cd.getItemAt(i);
                if (item != null && item.getUri() != null) {
                    seen.add(item.getUri());
                }
            }
        }
        sharedUris.addAll(seen);
    }

    private void showTargetPicker() {
        if (isFinishing() || isDestroyed()) return;
        dismissActiveDialog();

        List<AgentContinuityPeer.PeerInfo> peers = peerEngine != null
                ? peerEngine.getPeers()
                : new ArrayList<>();
        List<ShareChoice> choices = new ArrayList<>();

        boolean hasFiles = !sharedUris.isEmpty();
        boolean singleImage = sharedUris.size() == 1 && isImageUri(sharedUris.get(0));
        String detectedUrl = hasFiles ? "" : PxdrProtocol.extractShareUrl(sharedText);

        if (peers.size() > 1) {
            if (hasFiles) {
                choices.add(new ShareChoice(
                        "Gửi tệp tới tất cả (" + peers.size() + " thiết bị)",
                        MODE_FILE,
                        R.drawable.ic_ui_radio,
                        0xFF22D3EE,
                        peers
                ));
            } else if (!detectedUrl.isEmpty()) {
                choices.add(new ShareChoice(
                        "Mở liên kết trên tất cả (" + peers.size() + " thiết bị)",
                        MODE_URL_HANDOFF,
                        R.drawable.ic_ui_radio,
                        0xFF22D3EE,
                        peers
                ));
            } else {
                choices.add(new ShareChoice(
                        "Gửi Clipboard tới tất cả (" + peers.size() + " thiết bị)",
                        MODE_CLIP_TEXT,
                        R.drawable.ic_ui_radio,
                        0xFF22D3EE,
                        peers
                ));
            }
        }

        for (AgentContinuityPeer.PeerInfo p : peers) {
            List<AgentContinuityPeer.PeerInfo> single = List.of(p);
            String desc = p.name + " (" + p.os + " • " + p.ip + ")";
            if (hasFiles) {
                choices.add(new ShareChoice("OmniDrop -> " + desc, MODE_FILE, R.drawable.ic_ui_upload, 0xFF38BDF8, single));
                if (singleImage) {
                    choices.add(new ShareChoice("Copy ảnh Clipboard -> " + desc, MODE_CLIP_IMAGE, R.drawable.ic_ui_image, 0xFF2DD4BF, single));
                }
            } else if (!detectedUrl.isEmpty()) {
                choices.add(new ShareChoice("Mở liên kết -> " + desc, MODE_URL_HANDOFF, R.drawable.ic_ui_globe, 0xFF38BDF8, single));
                choices.add(new ShareChoice("Copy văn bản -> " + desc, MODE_CLIP_TEXT, R.drawable.ic_ui_clipboard, 0xFF94A3B8, single));
            } else {
                choices.add(new ShareChoice("Gửi Clipboard -> " + desc, MODE_CLIP_TEXT, R.drawable.ic_ui_clipboard, 0xFF38BDF8, single));
            }
        }

        if (peerEngine != null) {
            Set<String> onlineIps = new LinkedHashSet<>();
            for (AgentContinuityPeer.PeerInfo p : peers) onlineIps.add(p.ip);
            for (String hintIp : peerEngine.getHintIps()) {
                if (onlineIps.contains(hintIp)) continue;
                AgentContinuityPeer.PeerInfo hintPeer = new AgentContinuityPeer.PeerInfo(
                        "hint_" + hintIp, hintIp, "lan", hintIp, PxdrProtocol.DEFAULT_PORT, "", 0, System.currentTimeMillis()
                );
                int mode = hasFiles ? MODE_FILE : (!detectedUrl.isEmpty() ? MODE_URL_HANDOFF : MODE_CLIP_TEXT);
                choices.add(new ShareChoice("IP đã lưu: " + hintIp, mode, R.drawable.ic_ui_map_pin, 0xFF94A3B8, List.of(hintPeer)));
            }
        }

        choices.add(new ShareChoice("Quét lại thiết bị PXDR (:5567)", MODE_RESCAN, R.drawable.ic_ui_refresh_cw, 0xFF67E8F9, Collections.emptyList()));
        choices.add(new ShareChoice("Nhập IP đích thủ công...", MODE_MANUAL_IP, R.drawable.ic_ui_plus, 0xFFA5B4FC, Collections.emptyList()));

        float density = getResources().getDisplayMetrics().density;
        ArrayAdapter<ShareChoice> adapter = new ArrayAdapter<ShareChoice>(this, 0, choices) {
            @Override
            public View getView(int position, View convertView, ViewGroup parent) {
                ShareChoice item = getItem(position);
                LinearLayout row;
                ImageView iv;
                TextView tv;
                if (convertView instanceof LinearLayout) {
                    row = (LinearLayout) convertView;
                    iv = (ImageView) row.getChildAt(0);
                    tv = (TextView) row.getChildAt(1);
                } else {
                    row = new LinearLayout(AgentShareActivity.this);
                    row.setOrientation(LinearLayout.HORIZONTAL);
                    row.setGravity(Gravity.CENTER_VERTICAL);
                    int padH = Math.round(18 * density);
                    int padV = Math.round(13 * density);
                    row.setPadding(padH, padV, padH, padV);

                    iv = new ImageView(AgentShareActivity.this);
                    int iconPx = Math.round(20 * density);
                    LinearLayout.LayoutParams lpIcon = new LinearLayout.LayoutParams(iconPx, iconPx);
                    lpIcon.setMarginEnd(Math.round(14 * density));
                    iv.setLayoutParams(lpIcon);
                    iv.setScaleType(ImageView.ScaleType.FIT_CENTER);

                    tv = new TextView(AgentShareActivity.this);
                    tv.setTextSize(15f);
                    tv.setTextColor(0xFFF1F5F9);
                    row.addView(iv);
                    row.addView(tv);
                }
                if (item != null) {
                    Drawable dr = getResources().getDrawable(item.iconRes, getTheme());
                    if (dr != null) {
                        dr = dr.mutate();
                        dr.setTint(item.iconTint);
                        iv.setImageDrawable(dr);
                    }
                    tv.setText(item.label);
                }
                return row;
            }
        };

        String title;
        if (hasFiles) {
            String first = queryDisplayName(sharedUris.get(0));
            title = sharedUris.size() == 1
                    ? ("OmniDrop: " + first)
                    : ("OmniDrop: " + sharedUris.size() + " mục (" + first + ")");
        } else if (!detectedUrl.isEmpty()) {
            title = "OmniDrop Liên kết";
        } else {
            title = "OmniDrop Văn bản";
        }

        activeDialog = new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(title)
                .setAdapter(adapter, (dlg, idx) -> {
                    ShareChoice chosen = choices.get(idx);
                    if (chosen.mode == MODE_RESCAN) {
                        if (peerEngine != null) peerEngine.announceNow();
                        mainHandler.postDelayed(this::showTargetPicker, 450L);
                    } else if (chosen.mode == MODE_MANUAL_IP) {
                        promptManualIp(hasFiles, detectedUrl);
                    } else {
                        executeTransfer(chosen.mode, chosen.targets, detectedUrl);
                    }
                })
                .setNegativeButton("Hủy", (d, w) -> finish())
                .setOnCancelListener(d -> finish())
                .show();
    }

    private void promptManualIp(boolean hasFiles, String detectedUrl) {
        dismissActiveDialog();
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Math.round(18 * getResources().getDisplayMetrics().density);
        box.setPadding(pad, pad / 2, pad, 0);

        TextView hint = new TextView(this);
        hint.setText("Nhập IP LAN của Fold / Mac / Linux / Windows (cổng PXDR 5567):");
        box.addView(hint);

        EditText input = new EditText(this);
        input.setHint("VD: 192.168.1.100");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        box.addView(input);

        activeDialog = new AlertDialog.Builder(this)
                .setTitle("OmniDrop theo IP")
                .setView(box)
                .setPositiveButton("Gửi", (d, w) -> {
                    String ip = input.getText().toString().trim();
                    if (ip.isEmpty()) {
                        finish();
                        return;
                    }
                    if (peerEngine != null) {
                        peerEngine.addHintIp(ip);
                    }
                    AgentContinuityPeer.PeerInfo manual = new AgentContinuityPeer.PeerInfo(
                            "manual_" + ip, ip, "lan", ip, PxdrProtocol.DEFAULT_PORT, "", 0, System.currentTimeMillis()
                    );
                    int mode = hasFiles ? MODE_FILE : (!detectedUrl.isEmpty() ? MODE_URL_HANDOFF : MODE_CLIP_TEXT);
                    executeTransfer(mode, List.of(manual), detectedUrl);
                })
                .setNegativeButton("Hủy", (d, w) -> finish())
                .setOnCancelListener(d -> finish())
                .show();
    }

    private void executeTransfer(int mode, List<AgentContinuityPeer.PeerInfo> targets, String detectedUrl) {
        if (peerEngine == null || targets.isEmpty()) {
            finishWithToast("Chưa có đích gửi OmniDrop");
            return;
        }
        showProgressDialog("Đang gửi qua OmniDrop...");

        bgPool.execute(() -> {
            int okPeers = 0;
            String lastErr = "";
            try {
                peerEngine.refreshWifiNetwork();

                if (mode == MODE_CLIP_IMAGE && sharedUris.size() == 1) {
                    EncodedImage img = encodeUriToPng(sharedUris.get(0));
                    for (AgentContinuityPeer.PeerInfo p : targets) {
                        try {
                            peerEngine.sendClipboardImageTo(p.ip, p.tcpPort, img.pngBytes, img.width, img.height);
                            okPeers++;
                        } catch (Throwable t) {
                            lastErr = t.getMessage();
                        }
                    }
                } else if (mode == MODE_FILE) {
                    for (AgentContinuityPeer.PeerInfo p : targets) {
                        try {
                            for (Uri u : sharedUris) {
                                sendUriFile(u, p.ip, p.tcpPort);
                            }
                            okPeers++;
                        } catch (Throwable t) {
                            lastErr = t.getMessage();
                        }
                    }
                } else if (mode == MODE_URL_HANDOFF && !detectedUrl.isEmpty()) {
                    for (AgentContinuityPeer.PeerInfo p : targets) {
                        try {
                            peerEngine.sendUrlHandoffTo(p.ip, p.tcpPort, detectedUrl, sharedSubject, false);
                            okPeers++;
                        } catch (Throwable t) {
                            lastErr = t.getMessage();
                        }
                    }
                } else {
                    for (AgentContinuityPeer.PeerInfo p : targets) {
                        try {
                            peerEngine.sendClipboardTextTo(p.ip, p.tcpPort, sharedText);
                            okPeers++;
                        } catch (Throwable t) {
                            lastErr = t.getMessage();
                        }
                    }
                }
            } catch (Throwable fatal) {
                lastErr = fatal.getMessage();
            }

            if (okPeers > 0) {
                String dst = targets.size() == 1 ? targets.get(0).name : (okPeers + " thiết bị");
                finishWithToast("Đã gửi OmniDrop tới " + dst);
            } else {
                finishWithToast("Lỗi OmniDrop: " + (lastErr != null && !lastErr.isEmpty() ? lastErr : "Không kết nối được"));
            }
        });
    }

    private void sendUriFile(Uri uri, String ip, int port) throws IOException {
        String name = PxdrProtocol.sanitizeFilename(queryDisplayName(uri));
        long size = queryFileSize(uri);
        ContentResolver cr = getContentResolver();
        if (size >= 0) {
            try (InputStream in = cr.openInputStream(uri)) {
                if (in == null) throw new IOException("Không mở được tệp " + name);
                peerEngine.sendFile(ip, port, name, size, in);
            }
        } else {
            byte[] bytes = readAllUriBytes(uri);
            peerEngine.sendFile(ip, port, name, bytes.length, new ByteArrayInputStream(bytes));
        }
    }

    private static final class EncodedImage {
        final byte[] pngBytes;
        final int width;
        final int height;

        EncodedImage(byte[] pngBytes, int width, int height) {
            this.pngBytes = pngBytes;
            this.width = width;
            this.height = height;
        }
    }

    private EncodedImage encodeUriToPng(Uri uri) throws IOException {
        byte[] raw = readAllUriBytes(uri);
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(raw, 0, raw.length, bounds);
        int width = Math.max(0, bounds.outWidth);
        int height = Math.max(0, bounds.outHeight);

        if ("image/png".equalsIgnoreCase(bounds.outMimeType) && raw.length <= PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
            return new EncodedImage(raw, width, height);
        }

        Bitmap bmp = BitmapFactory.decodeByteArray(raw, 0, raw.length);
        if (bmp == null) {
            throw new IOException("Không giải mã được ảnh");
        }
        try {
            int w = bmp.getWidth();
            int h = bmp.getHeight();
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
            byte[] png = bos.toByteArray();
            if (png.length > PxdrProtocol.MAX_CLIP_IMAGE_LEN) {
                throw new IOException("Ảnh PNG vượt quá giới hạn 12MB");
            }
            return new EncodedImage(png, w, h);
        } finally {
            bmp.recycle();
        }
    }

    private byte[] readAllUriBytes(Uri uri) throws IOException {
        try (InputStream in = getContentResolver().openInputStream(uri);
             ByteArrayOutputStream bos = new ByteArrayOutputStream()) {
            if (in == null) throw new IOException("Không đọc được URI");
            byte[] buf = new byte[32 * 1024];
            int n;
            while ((n = in.read(buf)) != -1) {
                bos.write(buf, 0, n);
            }
            return bos.toByteArray();
        }
    }

    private boolean isImageUri(Uri uri) {
        String mime = getContentResolver().getType(uri);
        if (mime != null && mime.toLowerCase(Locale.US).startsWith("image/")) {
            return true;
        }
        return PxdrProtocol.isImageFilename(queryDisplayName(uri));
    }

    private String queryDisplayName(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    String s = c.getString(idx);
                    if (s != null && !s.isEmpty()) return s;
                }
            }
        } catch (Throwable ignored) {}
        String last = uri.getLastPathSegment();
        return (last != null && !last.isEmpty()) ? last : ("omnidrop_" + System.currentTimeMillis());
    }

    private long queryFileSize(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, new String[]{OpenableColumns.SIZE}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.SIZE);
                if (idx >= 0 && !c.isNull(idx)) return c.getLong(idx);
            }
        } catch (Throwable ignored) {}
        return -1L;
    }

    private void showProgressDialog(String msg) {
        dismissActiveDialog();
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        int pad = Math.round(20 * getResources().getDisplayMetrics().density);
        row.setPadding(pad, pad, pad, pad);

        ProgressBar pb = new ProgressBar(this);
        TextView tv = new TextView(this);
        tv.setText(msg);
        tv.setPadding(pad / 2, pad / 4, 0, 0);

        row.addView(pb);
        row.addView(tv);

        activeDialog = new AlertDialog.Builder(this)
                .setView(row)
                .setCancelable(false)
                .show();
    }

    private void dismissActiveDialog() {
        if (activeDialog != null) {
            try {
                if (activeDialog.isShowing()) activeDialog.dismiss();
            } catch (Throwable ignored) {}
            activeDialog = null;
        }
    }

    private void finishWithToast(String msg) {
        mainHandler.post(() -> {
            dismissActiveDialog();
            Toast.makeText(getApplicationContext(), msg, Toast.LENGTH_LONG).show();
            finish();
        });
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        dismissActiveDialog();
        mainHandler.removeCallbacksAndMessages(null);
        bgPool.shutdownNow();
    }
}
