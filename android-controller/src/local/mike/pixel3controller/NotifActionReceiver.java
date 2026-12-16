package local.mike.pixel3controller;

import android.app.NotificationManager;
import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.widget.Toast;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;

/**
 * Handles interactive actions on mirrored notifications:
 * - Swipe-to-dismiss sync (KIND_NOTIF_REMOVE + CMD_DISMISS_NOTIF)
 * - Inline RemoteInput Quick Reply (KIND_NOTIF_ACTION "reply")
 * - 1-tap Copy OTP to clipboard
 * - Open mirrored notification app inside MirrorActivity + notify agent (KIND_NOTIF_ACTION "open")
 */
public final class NotifActionReceiver extends BroadcastReceiver {
    public static final String ACTION_DISMISS_MIRRORED = "local.mike.pixel3controller.ACTION_DISMISS_MIRRORED";
    public static final String ACTION_REPLY_MIRRORED = "local.mike.pixel3controller.ACTION_REPLY_MIRRORED";
    public static final String ACTION_COPY_OTP = "local.mike.pixel3controller.ACTION_COPY_OTP";
    public static final String ACTION_OPEN_MIRRORED = "local.mike.pixel3controller.ACTION_OPEN_MIRRORED";

    public static final String EXTRA_REPLY_REMOTE_KEY = "omni_quick_reply_text";
    public static final String EXTRA_NOTIF_KEY = "notif_key";
    public static final String EXTRA_NOTIF_TAG = "notif_tag";
    public static final String EXTRA_LOCAL_NOTIF_ID = "local_notif_id";
    public static final String EXTRA_PKG = "pkg";
    public static final String EXTRA_APP_NAME = "app_name";
    public static final String EXTRA_OTP = "otp";
    public static final String EXTRA_PEER_IP = "peer_ip";
    public static final String EXTRA_PEER_PORT = "peer_port";
    public static final String EXTRA_ADB_HOST = "adb_host";
    public static final String EXTRA_ADB_PORT = "adb_port";
    public static final String EXTRA_DEVICE_NAME = "device_name";

    private static final ExecutorService IO_POOL = Executors.newCachedThreadPool();
    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    @Override
    public void onReceive(Context context, Intent intent) {
        if (context == null || intent == null || intent.getAction() == null) return;
        final Context appCtx = context.getApplicationContext();
        final String action = intent.getAction();
        final String notifKey = nonNull(intent.getStringExtra(EXTRA_NOTIF_KEY));
        final String notifTag = nonNull(intent.getStringExtra(EXTRA_NOTIF_TAG));
        final int localNotifId = intent.getIntExtra(EXTRA_LOCAL_NOTIF_ID, 0);
        final String pkg = nonNull(intent.getStringExtra(EXTRA_PKG));
        final String appName = nonNull(intent.getStringExtra(EXTRA_APP_NAME));
        final String peerIp = nonNull(intent.getStringExtra(EXTRA_PEER_IP));
        final int peerPort = intent.getIntExtra(EXTRA_PEER_PORT, ContinuityPeer.DEFAULT_PORT);
        final String adbHost = nonNull(intent.getStringExtra(EXTRA_ADB_HOST));
        final int adbPort = intent.getIntExtra(EXTRA_ADB_PORT, 0);
        final String deviceName = nonNull(intent.getStringExtra(EXTRA_DEVICE_NAME));

        if (ACTION_COPY_OTP.equals(action)) {
            String otp = nonNull(intent.getStringExtra(EXTRA_OTP));
            if (!otp.isEmpty()) {
                ClipboardManager cm = (ClipboardManager) appCtx.getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("Omni-Cute OTP", otp));
                }
                String label = appName.isEmpty() ? otp : (otp + " (" + appName + ")");
                Toast.makeText(appCtx, "📋 Đã copy OTP: " + label, Toast.LENGTH_SHORT).show();
            }
            return;
        }

        if (ACTION_DISMISS_MIRRORED.equals(action)) {
            cancelLocalNotification(appCtx, notifTag, localNotifId);
            if (notifKey.isEmpty()) return;
            final PendingResult pr = goAsync();
            IO_POOL.execute(() -> {
                try {
                    VmSessionService svc = VmSessionService.getActiveInstance();
                    if (svc != null) {
                        ControlClient cc = svc.getControlClient();
                        if (cc != null) {
                            cc.sendDismissNotif(notifKey);
                        }
                    }
                    if (!peerIp.isEmpty() && peerPort > 0) {
                        ContinuityPeer cp = VmSessionService.ensureContinuityStarted(appCtx);
                        cp.sendNotifRemove(peerIp, peerPort, notifKey);
                    }
                } catch (Throwable ignored) {
                } finally {
                    pr.finish();
                }
            });
            return;
        }

        if (ACTION_REPLY_MIRRORED.equals(action)) {
            Bundle results = RemoteInput.getResultsFromIntent(intent);
            CharSequence cs = (results != null) ? results.getCharSequence(EXTRA_REPLY_REMOTE_KEY) : null;
            final String replyText = (cs != null) ? cs.toString().trim() : "";
            cancelLocalNotification(appCtx, notifTag, localNotifId);
            if (replyText.isEmpty() || notifKey.isEmpty()) return;

            final PendingResult pr = goAsync();
            IO_POOL.execute(() -> {
                try {
                    if (!peerIp.isEmpty() && peerPort > 0) {
                        ContinuityPeer cp = VmSessionService.ensureContinuityStarted(appCtx);
                        cp.sendNotifAction(peerIp, peerPort, notifKey, pkg, "reply", replyText);
                    }
                    String target = appName.isEmpty() ? pkg : appName;
                    MAIN.post(() -> Toast.makeText(appCtx, "✓ Đã trả lời qua " + target, Toast.LENGTH_SHORT).show());
                } catch (Throwable t) {
                    MAIN.post(() -> Toast.makeText(appCtx, "Lỗi trả lời: " + t.getMessage(), Toast.LENGTH_SHORT).show());
                } finally {
                    pr.finish();
                }
            });
            return;
        }

        if (ACTION_OPEN_MIRRORED.equals(action)) {
            cancelLocalNotification(appCtx, notifTag, localNotifId);
            String host = !adbHost.isEmpty() ? adbHost : peerIp;
            int port = adbPort > 0 ? adbPort : 5555;
            if (!host.isEmpty()) {
                Intent mirrorIntent = new Intent(appCtx, MirrorActivity.class);
                mirrorIntent.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_IP, host);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_PORT, port);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_NAME, deviceName.isEmpty() ? host : deviceName);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_LAUNCH_PKG, pkg);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_NOTIF_KEY, notifKey);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_PEER_IP, peerIp);
                mirrorIntent.putExtra(MirrorActivity.EXTRA_PEER_PORT, peerPort);
                try {
                    appCtx.startActivity(mirrorIntent);
                } catch (Throwable ignored) {}
            }

            if (!notifKey.isEmpty() || !pkg.isEmpty()) {
                final PendingResult pr = goAsync();
                IO_POOL.execute(() -> {
                    try {
                        if (!peerIp.isEmpty() && peerPort > 0) {
                            ContinuityPeer cp = VmSessionService.ensureContinuityStarted(appCtx);
                            cp.sendNotifAction(peerIp, peerPort, notifKey, pkg, "open", "");
                        }
                        VmSessionService svc = VmSessionService.getActiveInstance();
                        if (svc != null && (!pkg.isEmpty() || !notifKey.isEmpty())) {
                            svc.launchRemotePackage(pkg, notifKey);
                        }
                    } catch (Throwable ignored) {
                    } finally {
                        pr.finish();
                    }
                });
            }
        }
    }

    static void cancelLocalNotification(Context ctx, String tag, int id) {
        if (id == 0 && (tag == null || tag.isEmpty())) return;
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null) {
            if (tag != null && !tag.isEmpty()) {
                nm.cancel(tag, id);
            } else {
                nm.cancel(id);
            }
        }
    }

    private static String nonNull(String s) {
        return s != null ? s : "";
    }
}
