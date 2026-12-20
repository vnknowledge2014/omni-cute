package local.mike.pixel3controller.agent;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.Icon;
import android.os.Bundle;
import android.os.Parcelable;
import android.os.PowerManager;
import android.provider.Settings;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

import local.mike.pixel3controller.VmSessionService;
import local.mike.pixel3controller.WifiNetworkHelper;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.PxdrProtocol;

/**
 * NotificationListenerService bridging device notifications to PXDR v2 peers,
 * extracting OTPs, caching RemoteInput + contentIntent in a bounded LRU,
 * and executing remote dismiss / reply / open actions.
 */
public class NotifBridgeService extends NotificationListenerService {
    private static final String TAG = "OmniNotifBridge";
    private static final int MAX_CACHED_NOTIFS = 128;
    private static final int MAX_CACHED_ICONS = 64;
    private static final int MAX_RECENT_SIGS = 128;

    private static volatile NotifBridgeService activeInstance;
    private static final AtomicInteger mirroredCount = new AtomicInteger(0);

    private static final class CachedNotif {
        final String key;
        final String pkg;
        final PendingIntent contentIntent;
        final PendingIntent replyIntent;
        final RemoteInput remoteInput;

        CachedNotif(String key, String pkg, PendingIntent contentIntent, PendingIntent replyIntent, RemoteInput remoteInput) {
            this.key = key;
            this.pkg = pkg;
            this.contentIntent = contentIntent;
            this.replyIntent = replyIntent;
            this.remoteInput = remoteInput;
        }
    }

    private static final Map<String, CachedNotif> notifCache = Collections.synchronizedMap(
            new LinkedHashMap<String, CachedNotif>(64, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, CachedNotif> eldest) {
                    return size() > MAX_CACHED_NOTIFS;
                }
            }
    );

    private static final Map<String, byte[]> iconCache = Collections.synchronizedMap(
            new LinkedHashMap<String, byte[]>(32, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, byte[]> eldest) {
                    return size() > MAX_CACHED_ICONS;
                }
            }
    );

    private static final Map<String, String> appNameCache = Collections.synchronizedMap(
            new LinkedHashMap<String, String>(32, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, String> eldest) {
                    return size() > MAX_CACHED_ICONS;
                }
            }
    );

    private static final Map<String, String> recentSignatures = Collections.synchronizedMap(
            new LinkedHashMap<String, String>(64, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, String> eldest) {
                    return size() > MAX_RECENT_SIGS;
                }
            }
    );

    public static boolean isListenerEnabled(Context context) {
        try {
            String flat = Settings.Secure.getString(context.getContentResolver(), "enabled_notification_listeners");
            if (flat == null || flat.isEmpty()) return false;
            ComponentName target = new ComponentName(context, NotifBridgeService.class);
            String full = target.flattenToString();
            String shortName = target.flattenToShortString();
            for (String item : flat.split(":")) {
                if (full.equals(item) || shortName.equals(item)) {
                    return true;
                }
            }
            return false;
        } catch (Throwable ignored) {
            return false;
        }
    }

    public static boolean isListenerConnected() {
        return activeInstance != null;
    }

    public static int getMirroredCount() {
        return mirroredCount.get();
    }

    public static int getCachedCount() {
        return notifCache.size();
    }

    @Override
    public void onListenerConnected() {
        super.onListenerConnected();
        activeInstance = this;
        Log.i(TAG, "NotificationListener connected");
        if (!AgentModePrefs.isAgentModeEnabled(this)) {
            return;
        }
        AgentDaemonService.ensureStarted(this);

        // Warm up LRU cache with currently active notifications for immediate reply/open/dismiss.
        try {
            StatusBarNotification[] active = getActiveNotifications();
            if (active != null) {
                String selfPkg = getPackageName();
                for (StatusBarNotification sbn : active) {
                    if (sbn != null && sbn.getNotification() != null && !selfPkg.equals(sbn.getPackageName())) {
                        cacheNotifActions(sbn);
                    }
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Warmup active notifications failed: " + t.getMessage());
        }
    }

    @Override
    public void onListenerDisconnected() {
        if (activeInstance == this) {
            activeInstance = null;
        }
        Log.i(TAG, "NotificationListener disconnected");
        super.onListenerDisconnected();
    }

    @Override
    public void onNotificationPosted(StatusBarNotification sbn, RankingMap rankingMap) {
        if (!AgentModePrefs.isAgentModeEnabled(this)) return;
        if (sbn == null || sbn.getNotification() == null) return;
        String pkg = sbn.getPackageName();
        if (pkg == null || pkg.isEmpty() || getPackageName().equals(pkg)) return;

        Notification n = sbn.getNotification();
        if ((n.flags & Notification.FLAG_GROUP_SUMMARY) != 0) return;

        String category = n.category != null ? n.category : "";
        boolean isCall = Notification.CATEGORY_CALL.equals(category);
        if (Notification.CATEGORY_PROGRESS.equals(category)
                || Notification.CATEGORY_TRANSPORT.equals(category)
                || ((n.flags & Notification.FLAG_ONGOING_EVENT) != 0 && !isCall)) {
            return;
        }

        CachedNotif cached = cacheNotifActions(sbn);
        Bundle extras = n.extras != null ? n.extras : Bundle.EMPTY;

        String title = charSeqToString(extras.getCharSequence(Notification.EXTRA_TITLE));
        if (title.isEmpty()) {
            title = charSeqToString(extras.getCharSequence(Notification.EXTRA_TITLE_BIG));
        }
        if (title.isEmpty()) {
            title = charSeqToString(extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE));
        }

        String text = extractBestText(extras);
        String subText = charSeqToString(extras.getCharSequence(Notification.EXTRA_SUB_TEXT));
        if (title.isEmpty() && text.isEmpty()) return;

        boolean canReply = cached.replyIntent != null && cached.remoteInput != null;
        String sig = title + "\u0000" + text + "\u0000" + subText + "\u0000" + canReply;
        String key = sbn.getKey();
        String prevSig = recentSignatures.put(key, sig);
        if (sig.equals(prevSig)) {
            return;
        }

        boolean vibrate = determineShouldVibrate(n, key, rankingMap);
        String appName = resolveAppName(pkg);
        byte[] iconPng = resolveAppIconPng(pkg, n);
        String otp = PxdrProtocol.extractOtp(title + "\n" + text + "\n" + subText);

        ContinuityPeer peer = VmSessionService.ensureContinuityStarted(this);
        if (peer == null) return;
        WifiNetworkHelper wh = VmSessionService.getSharedWifiHelper(this);
        String wlanIp = wh != null ? wh.getLocalWlanIp() : "";

        ContinuityPeer.NotificationPayload payload = new ContinuityPeer.NotificationPayload(
                peer.getSelfId(),
                peer.getSelfName(),
                wlanIp,
                key,
                pkg,
                appName,
                title,
                text,
                subText,
                sbn.getPostTime(),
                canReply,
                otp,
                vibrate,
                category,
                wlanIp,
                AdbAutoEnabler.detectAdbPort(this),
                iconPng
        );
        peer.broadcastNotifPost(payload);
        mirroredCount.incrementAndGet();
    }

    @Override
    public void onNotificationRemoved(StatusBarNotification sbn, RankingMap rankingMap) {
        if (!AgentModePrefs.isAgentModeEnabled(this)) return;
        if (sbn == null) return;
        String pkg = sbn.getPackageName();
        if (getPackageName().equals(pkg)) return;

        String key = sbn.getKey();
        if (key == null || key.isEmpty()) return;

        notifCache.remove(key);
        recentSignatures.remove(key);

        ContinuityPeer peer = VmSessionService.getSharedContinuityPeer();
        if (peer != null) {
            peer.broadcastNotifRemove(key);
        }
    }

    // --- Remote Action Execution ---

    public static boolean dismissByKey(String notifKey) {
        if (notifKey == null || notifKey.isEmpty()) return false;
        notifCache.remove(notifKey);
        recentSignatures.remove(notifKey);
        NotifBridgeService svc = activeInstance;
        if (svc == null) return false;
        try {
            svc.cancelNotification(notifKey);
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "dismissByKey failed: " + t.getMessage());
            return false;
        }
    }

    public static boolean replyByKey(String notifKey, String replyText) {
        if (notifKey == null || notifKey.isEmpty()) return false;
        NotifBridgeService svc = activeInstance;
        CachedNotif cached = findOrRefreshCachedNotif(svc, notifKey);
        if (cached == null || cached.replyIntent == null || cached.remoteInput == null) {
            Log.w(TAG, "replyByKey: no RemoteInput cached for " + notifKey);
            return false;
        }
        Context ctx = svc != null ? svc : AgentDaemonService.getAppContext();
        if (ctx == null) return false;

        try {
            Intent fillIn = new Intent();
            Bundle results = new Bundle();
            results.putCharSequence(cached.remoteInput.getResultKey(), replyText != null ? replyText : "");
            RemoteInput.addResultsToIntent(new RemoteInput[]{cached.remoteInput}, fillIn, results);
            cached.replyIntent.send(ctx, 0, fillIn);
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "replyByKey failed: " + t.getMessage());
            return false;
        }
    }

    public static boolean openByKey(String notifKey, String pkg) {
        NotifBridgeService svc = activeInstance;
        Context ctx = svc != null ? svc : AgentDaemonService.getAppContext();
        if (ctx == null) return false;

        wakeScreen(ctx);

        String effectiveKey = notifKey != null ? notifKey.trim() : "";
        String effectivePkg = pkg != null ? pkg.trim() : "";
        if (effectiveKey.isEmpty() && effectivePkg.contains("|")) {
            effectiveKey = effectivePkg;
            effectivePkg = "";
        }

        CachedNotif cached = !effectiveKey.isEmpty() ? findOrRefreshCachedNotif(svc, effectiveKey) : null;
        if (cached != null && cached.contentIntent != null) {
            try {
                cached.contentIntent.send();
                return true;
            } catch (Throwable t) {
                Log.w(TAG, "contentIntent.send() failed: " + t.getMessage());
            }
        }

        String targetPkg = !effectivePkg.isEmpty() ? effectivePkg : (cached != null ? cached.pkg : "");
        if (targetPkg.isEmpty() && !effectiveKey.isEmpty()) {
            // Standard Android notif keys are "<userId>|<pkg>|<id>|<tag>|<uid>"
            String[] parts = effectiveKey.split("\\|");
            if (parts.length >= 2 && !parts[1].isEmpty()) {
                targetPkg = parts[1];
            }
        }
        if (targetPkg.isEmpty()) return false;

        try {
            Intent launch = ctx.getPackageManager().getLaunchIntentForPackage(targetPkg);
            if (launch == null) return false;
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
            ctx.startActivity(launch);
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "launch package failed for " + targetPkg + ": " + t.getMessage());
            return false;
        }
    }

    @SuppressWarnings("deprecation")
    public static void wakeScreen(Context context) {
        if (context == null) return;
        try {
            PowerManager pm = context.getSystemService(PowerManager.class);
            if (pm != null && !pm.isInteractive()) {
                PowerManager.WakeLock wl = pm.newWakeLock(
                        PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP,
                        "omniagent:WakeScreen"
                );
                wl.setReferenceCounted(false);
                wl.acquire(1500L);
            }
        } catch (Throwable ignored) {}
    }

    // --- Helpers ---

    private static CachedNotif findOrRefreshCachedNotif(NotifBridgeService svc, String key) {
        CachedNotif cached = notifCache.get(key);
        if (cached != null) return cached;
        if (svc == null) return null;
        try {
            StatusBarNotification[] active = svc.getActiveNotifications();
            if (active != null) {
                for (StatusBarNotification sbn : active) {
                    if (sbn != null && key.equals(sbn.getKey()) && sbn.getNotification() != null) {
                        return cacheNotifActions(sbn);
                    }
                }
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static CachedNotif cacheNotifActions(StatusBarNotification sbn) {
        Notification n = sbn.getNotification();
        PendingIntent replyIntent = null;
        RemoteInput remoteInput = null;
        if (n.actions != null) {
            for (Notification.Action act : n.actions) {
                if (act == null || act.actionIntent == null) continue;
                RemoteInput[] inputs = act.getRemoteInputs();
                if (inputs == null || inputs.length == 0) continue;
                for (RemoteInput ri : inputs) {
                    if (ri != null && ri.getAllowFreeFormInput()) {
                        replyIntent = act.actionIntent;
                        remoteInput = ri;
                        break;
                    }
                }
                if (remoteInput == null && inputs[0] != null) {
                    replyIntent = act.actionIntent;
                    remoteInput = inputs[0];
                }
                if (remoteInput != null) break;
            }
        }
        CachedNotif cached = new CachedNotif(
                sbn.getKey(),
                sbn.getPackageName(),
                n.contentIntent,
                replyIntent,
                remoteInput
        );
        notifCache.put(sbn.getKey(), cached);
        return cached;
    }

    private boolean determineShouldVibrate(Notification n, String key, RankingMap rankingMap) {
        if ((n.flags & Notification.FLAG_ONLY_ALERT_ONCE) != 0 && recentSignatures.containsKey(key)) {
            return false;
        }
        if (rankingMap != null) {
            try {
                Ranking ranking = new Ranking();
                if (rankingMap.getRanking(key, ranking)) {
                    return ranking.getImportance() >= NotificationManager.IMPORTANCE_DEFAULT;
                }
            } catch (Throwable ignored) {}
        }
        return true;
    }

    private String resolveAppName(String pkg) {
        String cached = appNameCache.get(pkg);
        if (cached != null) return cached;
        String resolved = pkg;
        try {
            PackageManager pm = getPackageManager();
            ApplicationInfo ai = pm.getApplicationInfo(pkg, 0);
            CharSequence label = pm.getApplicationLabel(ai);
            if (label != null && label.length() > 0) {
                resolved = label.toString();
            }
        } catch (Throwable ignored) {}
        appNameCache.put(pkg, resolved);
        return resolved;
    }

    private byte[] resolveAppIconPng(String pkg, Notification n) {
        byte[] cached = iconCache.get(pkg);
        if (cached != null) return cached;

        byte[] result = new byte[0];
        try {
            PackageManager pm = getPackageManager();
            Drawable drawable = null;
            try {
                drawable = pm.getApplicationIcon(pkg);
            } catch (Throwable ignored) {}
            if (drawable == null) {
                Icon small = n.getSmallIcon();
                if (small != null) {
                    drawable = small.loadDrawable(this);
                }
            }
            if (drawable != null) {
                result = renderDrawableToPng(drawable, 48, PxdrProtocol.MAX_NOTIF_ICON_LEN);
                if (result.length > PxdrProtocol.MAX_NOTIF_ICON_LEN) {
                    result = renderDrawableToPng(drawable, 32, PxdrProtocol.MAX_NOTIF_ICON_LEN);
                }
            }
        } catch (Throwable ignored) {}

        if (result.length > 0 && result.length <= PxdrProtocol.MAX_NOTIF_ICON_LEN) {
            iconCache.put(pkg, result);
        }
        return result.length <= PxdrProtocol.MAX_NOTIF_ICON_LEN ? result : new byte[0];
    }

    private static byte[] renderDrawableToPng(Drawable drawable, int sizePx, int maxBytes) {
        Bitmap bmp = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888);
        try {
            Canvas canvas = new Canvas(bmp);
            drawable.setBounds(0, 0, sizePx, sizePx);
            drawable.draw(canvas);
            ByteArrayOutputStream bos = new ByteArrayOutputStream(2048);
            bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
            byte[] bytes = bos.toByteArray();
            return bytes.length <= maxBytes ? bytes : new byte[0];
        } finally {
            bmp.recycle();
        }
    }

    private static String extractBestText(Bundle extras) {
        String big = charSeqToString(extras.getCharSequence(Notification.EXTRA_BIG_TEXT));
        String plain = charSeqToString(extras.getCharSequence(Notification.EXTRA_TEXT));
        String best = big.length() > plain.length() ? big : plain;
        if (!best.isEmpty()) return best;

        CharSequence[] lines = extras.getCharSequenceArray(Notification.EXTRA_TEXT_LINES);
        if (lines != null && lines.length > 0) {
            StringBuilder sb = new StringBuilder();
            for (CharSequence line : lines) {
                if (line == null || line.length() == 0) continue;
                if (sb.length() > 0) sb.append('\n');
                sb.append(line);
            }
            if (sb.length() > 0) return sb.toString();
        }

        return extractMessagingText(extras);
    }

    @SuppressWarnings("deprecation")
    private static String extractMessagingText(Bundle extras) {
        Parcelable[] msgs = extras.getParcelableArray(Notification.EXTRA_MESSAGES);
        if (msgs == null || msgs.length == 0) return "";
        StringBuilder sb = new StringBuilder();
        int start = Math.max(0, msgs.length - 3);
        for (int i = start; i < msgs.length; i++) {
            if (!(msgs[i] instanceof Bundle)) continue;
            Bundle m = (Bundle) msgs[i];
            String mText = charSeqToString(m.getCharSequence("text"));
            if (mText.isEmpty()) continue;
            if (sb.length() > 0) sb.append('\n');
            sb.append(mText);
        }
        return sb.toString();
    }

    private static String charSeqToString(CharSequence cs) {
        return cs != null ? cs.toString().trim() : "";
    }
}
