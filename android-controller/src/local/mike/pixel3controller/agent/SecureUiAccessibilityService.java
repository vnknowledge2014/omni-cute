package local.mike.pixel3controller.agent;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.AccessibilityServiceInfo;
import android.accessibilityservice.GestureDescription;
import android.app.KeyguardManager;
import android.content.Intent;
import android.graphics.Path;
import android.graphics.Rect;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.util.DisplayMetrics;
import android.util.Log;
import android.view.KeyEvent;
import android.view.WindowManager;
import android.view.WindowMetrics;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicLong;

import local.mike.pixel3controller.core.PxdrProtocol;

/**
 * Accessibility-based Secure UI bridge for unrooted Android 12+.
 * Extracts interactive node trees during FLAG_SECURE screens (lockscreen PIN/password,
 * passkeys, credential prompts, protected apps) and injects clicks, gestures, and direct
 * ACTION_SET_TEXT input without touching the system clipboard.
 */
public final class SecureUiAccessibilityService extends AccessibilityService {
    private static final String TAG = "OmniSecureA11y";
    private static final int MAX_NODES = 96;
    private static final int MAX_VISITED = 480;
    private static final int MAX_DEPTH = 28;
    private static final long MIN_EXTRACT_INTERVAL_MS = 95L;

    public interface StateListener {
        void onSecureUiJson(String json, boolean force);
    }

    private static final class CapturedNode {
        final int id;
        final String kind;
        final String text;
        final String hint;
        final String desc;
        final String resId;
        final boolean focused;
        final boolean clickable;
        final boolean editable;
        final boolean checked;
        final Rect bounds;
        final AccessibilityNodeInfo liveNode;

        CapturedNode(
                int id,
                String kind,
                String text,
                String hint,
                String desc,
                String resId,
                boolean focused,
                boolean clickable,
                boolean editable,
                boolean checked,
                Rect bounds,
                AccessibilityNodeInfo liveNode
        ) {
            this.id = id;
            this.kind = kind;
            this.text = text;
            this.hint = hint;
            this.desc = desc;
            this.resId = resId;
            this.focused = focused;
            this.clickable = clickable;
            this.editable = editable;
            this.checked = checked;
            this.bounds = bounds;
            this.liveNode = liveNode;
        }
    }

    private static volatile SecureUiAccessibilityService instance;
    private static volatile StateListener stateListener;
    private static volatile boolean serverSecureFlag = false;
    private static volatile boolean serverLockedFlag = false;
    private static volatile int serverDispW = 0;
    private static volatile int serverDispH = 0;
    private static volatile long manualExtractUntilMs = 0L;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final AtomicLong seqGen = new AtomicLong(1L);
    private final Object cacheLock = new Object();
    private final List<CapturedNode> cachedNodes = new ArrayList<>();

    private volatile boolean extractScheduled = false;
    private volatile boolean pendingForceEmit = false;
    private volatile long lastExtractAtMs = 0L;
    private volatile boolean wasEmittingActive = false;
    private volatile String lastBodyFingerprint = "";
    private volatile long lastEmitAtMs = 0L;
    private volatile int cachedDispW = 1080;
    private volatile int cachedDispH = 2160;

    public static void setStateListener(StateListener listener) {
        stateListener = listener;
        SecureUiAccessibilityService svc = instance;
        if (svc != null && listener != null && (serverSecureFlag || serverLockedFlag)) {
            svc.scheduleExtract(true);
        }
    }

    public static boolean isConnected() {
        return instance != null;
    }

    public static void requestForceExtract(long durationMs) {
        manualExtractUntilMs = Math.max(manualExtractUntilMs, System.currentTimeMillis() + Math.max(1000L, durationMs));
        SecureUiAccessibilityService svc = instance;
        if (svc != null) {
            svc.scheduleExtract(true);
        }
    }

    public static void emitIfActiveOrLocked() {
        SecureUiAccessibilityService svc = instance;
        if (svc == null || !AgentModePrefs.isAgentModeEnabled(svc)) return;
        if (serverSecureFlag || serverLockedFlag || svc.isKeyguardLocked()) {
            svc.scheduleExtract(true);
        }
    }

    public static void updateServerOsecState(boolean secure, boolean locked, int w, int h) {
        boolean changed = (secure != serverSecureFlag) || (locked != serverLockedFlag);
        serverSecureFlag = secure;
        serverLockedFlag = locked;
        if (w > 0 && h > 0) {
            serverDispW = w;
            serverDispH = h;
        }
        SecureUiAccessibilityService svc = instance;
        if (svc != null && (changed || secure || locked)) {
            svc.scheduleExtract(changed);
        }
    }

    public static void dispatchRemoteAction(
            String action,
            int nodeId,
            double nx,
            double ny,
            boolean submit,
            int globalAction,
            String secretText
    ) {
        SecureUiAccessibilityService svc = instance;
        if (svc == null) {
            Log.w(TAG, "dispatchRemoteAction dropped: AccessibilityService not bound yet");
            return;
        }
        svc.handler.post(() -> svc.executeRemoteAction(action, nodeId, nx, ny, submit, globalAction, secretText));
    }

    /** Captures a compact local UI snapshot for on-device AI Agent / A2A execution. */
    public static local.mike.pixel3controller.core.GapA2aCore.ScreenTree captureCurrentTreeSummary() {
        SecureUiAccessibilityService svc = instance;
        if (svc == null) {
            return new local.mike.pixel3controller.core.GapA2aCore.ScreenTree(
                    "accessibility-off", false, false, new ArrayList<>());
        }
        List<local.mike.pixel3controller.core.GapA2aCore.UiNode> out = new ArrayList<>();
        synchronized (svc.cacheLock) {
            for (CapturedNode n : svc.cachedNodes) {
                out.add(new local.mike.pixel3controller.core.GapA2aCore.UiNode(
                        n.id, n.text, n.desc, n.resId, n.clickable, n.editable,
                        n.bounds.centerX(), n.bounds.centerY()));
            }
        }
        boolean locked = false;
        try {
            KeyguardManager km = svc.getSystemService(KeyguardManager.class);
            locked = (km != null) && km.isKeyguardLocked();
        } catch (Throwable ignored) {}
        return new local.mike.pixel3controller.core.GapA2aCore.ScreenTree("local", serverSecureFlag, locked, out);
    }

    /** Clicks the first cached node whose text, desc, or resource id matches label (case-insensitive). */
    public static boolean clickNodeByLabel(String label) {
        SecureUiAccessibilityService svc = instance;
        if (svc == null || label == null || label.trim().isEmpty()) return false;
        String needle = label.trim().toLowerCase(Locale.ROOT);
        CapturedNode match = null;
        AccessibilityNodeInfo obtained = null;
        synchronized (svc.cacheLock) {
            for (CapturedNode n : svc.cachedNodes) {
                if ((n.text != null && n.text.toLowerCase(Locale.ROOT).contains(needle))
                        || (n.desc != null && n.desc.toLowerCase(Locale.ROOT).contains(needle))
                        || (n.resId != null && n.resId.toLowerCase(Locale.ROOT).contains(needle))) {
                    match = n;
                    if (n.liveNode != null) {
                        obtained = AccessibilityNodeInfo.obtain(n.liveNode);
                    }
                    break;
                }
            }
        }
        if (match == null) return false;
        boolean clicked = false;
        if (obtained != null) {
            try {
                clicked = performClickOnNodeOrAncestor(obtained);
            } finally {
                safeRecycle(obtained);
            }
        }
        if (!clicked) {
            clicked = svc.dispatchTapGesture(match.bounds.centerX(), match.bounds.centerY());
        }
        if (clicked) {
            svc.handler.postDelayed(() -> svc.scheduleExtract(true), 150L);
        }
        return clicked;
    }

    /** Sets text into the focused or first editable node without touching the clipboard. */
    public static boolean inputTextToFocusedNode(String text) {
        SecureUiAccessibilityService svc = instance;
        if (svc == null || text == null) return false;
        AccessibilityNodeInfo target = null;
        synchronized (svc.cacheLock) {
            for (CapturedNode n : svc.cachedNodes) {
                if (n.editable && n.focused && n.liveNode != null) {
                    target = AccessibilityNodeInfo.obtain(n.liveNode);
                    break;
                }
            }
            if (target == null) {
                for (CapturedNode n : svc.cachedNodes) {
                    if (n.editable && n.liveNode != null) {
                        target = AccessibilityNodeInfo.obtain(n.liveNode);
                        break;
                    }
                }
            }
        }
        if (target == null) return false;
        try {
            Bundle args = new Bundle();
            args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
            return target.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args);
        } finally {
            safeRecycle(target);
        }
    }

    /** Executes navigation keycodes locally (3=HOME, 4=BACK, 187=RECENTS). */
    public static boolean performNavigationKeycode(int keycode) {
        SecureUiAccessibilityService svc = instance;
        if (svc == null) return false;
        int ga;
        if (keycode == 3) {
            ga = GLOBAL_ACTION_HOME;
        } else if (keycode == 4) {
            ga = GLOBAL_ACTION_BACK;
        } else if (keycode == 187) {
            ga = GLOBAL_ACTION_RECENTS;
        } else {
            return false;
        }
        return svc.performGlobalAction(ga);
    }

    private volatile long volumeUpDownAtMs = 0L;
    private volatile boolean volumeUpTriggered = false;

    @Override
    protected boolean onKeyEvent(KeyEvent event) {
        if (event == null || !AppliancePrefs.isVolumeTriggerEnabled(this)) {
            return false;
        }
        if (event.getKeyCode() != KeyEvent.KEYCODE_VOLUME_UP) {
            return false;
        }
        if (event.getAction() == KeyEvent.ACTION_DOWN) {
            if (volumeUpDownAtMs == 0L) {
                volumeUpDownAtMs = System.currentTimeMillis();
                volumeUpTriggered = false;
            } else if (!volumeUpTriggered && (System.currentTimeMillis() - volumeUpDownAtMs) >= 800L) {
                volumeUpTriggered = true;
                new Thread(() -> {
                    try {
                        ApplianceCameraController cam = AgentDaemonService.ensureCameraController(getApplicationContext());
                        if (cam == null) return;
                        if (cam.isRecording()) {
                            cam.stopRecordingJson();
                        } else {
                            cam.startRecordingJson("back", 1920, 1080, 30, 16, true, 0, 1.0, false);
                        }
                    } catch (Throwable t) {
                        Log.w(TAG, "Volume trigger vlog error: " + t.getMessage());
                    }
                }, "omni-vol-vlog").start();
                return true;
            }
            return false;
        }
        if (event.getAction() == KeyEvent.ACTION_UP) {
            boolean consumed = volumeUpTriggered;
            volumeUpDownAtMs = 0L;
            volumeUpTriggered = false;
            return consumed;
        }
        return false;
    }

    @Override
    protected void onServiceConnected() {
        super.onServiceConnected();
        instance = this;
        try {
            AccessibilityServiceInfo info = getServiceInfo();
            if (info == null) {
                info = new AccessibilityServiceInfo();
            }
            info.eventTypes = AccessibilityEvent.TYPES_ALL_MASK;
            info.feedbackType = AccessibilityServiceInfo.FEEDBACK_GENERIC;
            info.notificationTimeout = 80;
            info.flags = AccessibilityServiceInfo.DEFAULT
                    | AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                    | AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS
                    | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
                    | AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS;
            setServiceInfo(info);
        } catch (Throwable t) {
            Log.w(TAG, "setServiceInfo warning: " + t.getMessage());
        }
        refreshDisplayBounds();
        Log.i(TAG, "SecureUiAccessibilityService connected");
        scheduleExtract(true);
    }

    @Override
    public boolean onUnbind(Intent intent) {
        if (instance == this) {
            instance = null;
        }
        clearCachedNodes();
        return super.onUnbind(intent);
    }

    @Override
    public void onDestroy() {
        if (instance == this) {
            instance = null;
        }
        clearCachedNodes();
        super.onDestroy();
    }

    @Override
    public void onInterrupt() {
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        if (event == null || !AgentModePrefs.isAgentModeEnabled(this)) return;
        boolean manualActive = System.currentTimeMillis() < manualExtractUntilMs;
        boolean kmLocked = isKeyguardLocked();
        boolean activeMode = serverSecureFlag || serverLockedFlag || kmLocked || manualActive;
        if (!activeMode && !wasEmittingActive) {
            return;
        }
        int type = event.getEventType();
        if (type == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED
                || type == AccessibilityEvent.TYPE_WINDOWS_CHANGED
                || type == AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
                || type == AccessibilityEvent.TYPE_VIEW_FOCUSED
                || type == AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED) {
            scheduleExtract(type == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED);
        }
    }

    private void scheduleExtract(boolean force) {
        if (force) {
            pendingForceEmit = true;
        }
        if (extractScheduled) {
            return;
        }
        extractScheduled = true;
        long elapsed = System.currentTimeMillis() - lastExtractAtMs;
        long delay = elapsed >= MIN_EXTRACT_INTERVAL_MS ? 20L : (MIN_EXTRACT_INTERVAL_MS - elapsed);
        handler.postDelayed(() -> {
            extractScheduled = false;
            boolean doForce = pendingForceEmit;
            pendingForceEmit = false;
            lastExtractAtMs = System.currentTimeMillis();
            extractAndEmit(doForce);
        }, delay);
    }

    private void refreshDisplayBounds() {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                WindowManager wm = getSystemService(WindowManager.class);
                if (wm != null) {
                    WindowMetrics metrics = wm.getMaximumWindowMetrics();
                    if (metrics != null) {
                        Rect b = metrics.getBounds();
                        if (b.width() > 0 && b.height() > 0) {
                            cachedDispW = b.width();
                            cachedDispH = b.height();
                            return;
                        }
                    }
                }
            }
        } catch (Throwable ignored) {}
        try {
            DisplayMetrics dm = getResources().getDisplayMetrics();
            if (dm != null && dm.widthPixels > 0 && dm.heightPixels > 0) {
                cachedDispW = dm.widthPixels;
                cachedDispH = dm.heightPixels;
            }
        } catch (Throwable ignored) {}
    }

    private boolean isKeyguardLocked() {
        try {
            KeyguardManager km = getSystemService(KeyguardManager.class);
            return km != null && km.isKeyguardLocked();
        } catch (Throwable t) {
            return false;
        }
    }

    private void extractAndEmit(boolean forceEmit) {
        refreshDisplayBounds();
        int dispW = Math.max(1, cachedDispW);
        int dispH = Math.max(1, cachedDispH);

        boolean kmLocked = isKeyguardLocked();
        boolean locked = serverLockedFlag || kmLocked;
        boolean secure = serverSecureFlag;
        boolean manualActive = System.currentTimeMillis() < manualExtractUntilMs;
        boolean wantActive = secure || locked || manualActive;

        if (!wantActive) {
            if (wasEmittingActive) {
                wasEmittingActive = false;
                clearCachedNodes();
                String closing = buildSnapshotJson(false, false, "", "", dispW, dispH, seqGen.incrementAndGet(), new ArrayList<>());
                lastBodyFingerprint = "";
                StateListener l = stateListener;
                if (l != null) {
                    l.onSecureUiJson(closing, true);
                }
            }
            return;
        }

        List<CapturedNode> fresh = new ArrayList<>();
        String[] activePkgTitle = new String[]{"", ""};
        int[] visitBudget = new int[]{MAX_VISITED};
        Rect screenRect = new Rect(0, 0, dispW, dispH);

        try {
            List<AccessibilityWindowInfo> windows = getWindows();
            if (windows != null && !windows.isEmpty()) {
                for (AccessibilityWindowInfo win : windows) {
                    if (win == null) continue;
                    int wType = win.getType();
                    if (wType == AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY
                            || wType == AccessibilityWindowInfo.TYPE_INPUT_METHOD) {
                        continue;
                    }
                    AccessibilityNodeInfo root = win.getRoot();
                    if (root == null) continue;
                    if (activePkgTitle[0].isEmpty() && root.getPackageName() != null) {
                        activePkgTitle[0] = root.getPackageName().toString();
                    }
                    if (activePkgTitle[1].isEmpty() && win.getTitle() != null) {
                        activePkgTitle[1] = win.getTitle().toString();
                    }
                    try {
                        collectNodes(root, 0, visitBudget, screenRect, fresh);
                    } finally {
                        safeRecycle(root);
                    }
                }
            }
        } catch (Throwable ignored) {}

        if (fresh.isEmpty()) {
            AccessibilityNodeInfo root = getRootInActiveWindow();
            if (root != null) {
                if (root.getPackageName() != null) {
                    activePkgTitle[0] = root.getPackageName().toString();
                }
                try {
                    collectNodes(root, 0, visitBudget, screenRect, fresh);
                } finally {
                    safeRecycle(root);
                }
            }
        }

        replaceCachedNodes(fresh);
        wasEmittingActive = true;

        long seq = seqGen.incrementAndGet();
        String json = buildSnapshotJson(secure, locked, activePkgTitle[0], activePkgTitle[1], dispW, dispH, seq, fresh);
        String bodyFingerprint = secure + "|" + locked + "|" + activePkgTitle[0] + "|" + dispW + "x" + dispH + "|" + fresh.size() + "|" + summarizeNodes(fresh);
        long now = System.currentTimeMillis();
        boolean changed = forceEmit || !bodyFingerprint.equals(lastBodyFingerprint) || (now - lastEmitAtMs > 2500L);
        if (changed) {
            lastBodyFingerprint = bodyFingerprint;
            lastEmitAtMs = now;
            StateListener l = stateListener;
            if (l != null) {
                l.onSecureUiJson(json, forceEmit);
            }
        }
    }

    private void collectNodes(
            AccessibilityNodeInfo node,
            int depth,
            int[] visitBudget,
            Rect screenRect,
            List<CapturedNode> out
    ) {
        if (node == null || depth > MAX_DEPTH || visitBudget[0] <= 0 || out.size() >= MAX_NODES) {
            return;
        }
        visitBudget[0]--;
        if (!node.isVisibleToUser()) {
            return;
        }

        Rect bounds = new Rect();
        node.getBoundsInScreen(bounds);
        bounds.intersect(screenRect);
        boolean hasValidBounds = bounds.width() > 2 && bounds.height() > 2;

        boolean editable = node.isEditable();
        boolean password = node.isPassword();
        boolean clickable = node.isClickable() || node.isLongClickable();
        boolean checkable = node.isCheckable();
        boolean focused = node.isFocused() || node.isAccessibilityFocused();
        boolean checked = checkable && node.isChecked();

        String cls = node.getClassName() != null ? node.getClassName().toString() : "";
        String resId = shortResId(node.getViewIdResourceName());
        String rawText = node.getText() != null ? node.getText().toString().trim() : "";
        if (password && !rawText.isEmpty()) {
            rawText = maskPasswordText(rawText);
        }
        String hint = "";
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && node.getHintText() != null) {
            hint = node.getHintText().toString().trim();
        }
        String desc = node.getContentDescription() != null ? node.getContentDescription().toString().trim() : "";

        // On AOSP PIN/Lockscreen and Material buttons, a clickable container wraps a TextView label.
        String absorbedLabel = rawText;
        if (clickable && absorbedLabel.isEmpty() && desc.isEmpty()) {
            absorbedLabel = extractNestedShortLabel(node, 0);
        }

        String kind = classifyNode(cls, resId, editable, password, checkable, clickable);
        boolean interesting = hasValidBounds && (editable || password || clickable || checkable
                || !rawText.isEmpty() || !hint.isEmpty() || !desc.isEmpty());

        if (interesting) {
            String effectiveText = !absorbedLabel.isEmpty() ? absorbedLabel : rawText;
            String effectiveDesc = !desc.isEmpty() ? desc : resId;
            boolean keep = editable || password || clickable || checkable
                    || !effectiveText.isEmpty() || !hint.isEmpty() || !desc.isEmpty();
            if (keep && !isDuplicateWrapper(out, bounds, effectiveText, effectiveDesc, clickable, editable)) {
                AccessibilityNodeInfo retained = AccessibilityNodeInfo.obtain(node);
                out.add(new CapturedNode(
                        out.size(),
                        kind,
                        truncate(effectiveText, 120),
                        truncate(hint, 96),
                        truncate(effectiveDesc, 64),
                        resId,
                        focused,
                        clickable,
                        editable,
                        checked,
                        bounds,
                        retained
                ));
            }
        }

        int childCount = node.getChildCount();
        for (int i = 0; i < childCount && out.size() < MAX_NODES && visitBudget[0] > 0; i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null) {
                try {
                    collectNodes(child, depth + 1, visitBudget, screenRect, out);
                } finally {
                    safeRecycle(child);
                }
            }
        }
    }

    private static boolean isDuplicateWrapper(
            List<CapturedNode> existing,
            Rect bounds,
            String text,
            String desc,
            boolean clickable,
            boolean editable
    ) {
        if (existing.isEmpty() || editable || text.isEmpty()) {
            return false;
        }
        CapturedNode prev = existing.get(existing.size() - 1);
        if (prev.clickable && !clickable && prev.text.equals(text)) {
            return Math.abs(prev.bounds.centerX() - bounds.centerX()) <= 24
                    && Math.abs(prev.bounds.centerY() - bounds.centerY()) <= 24;
        }
        if (clickable && prev.clickable && prev.bounds.equals(bounds) && prev.text.equals(text) && prev.desc.equals(desc)) {
            return true;
        }
        return false;
    }

    private static String extractNestedShortLabel(AccessibilityNodeInfo node, int depth) {
        if (node == null || depth > 2) return "";
        int count = node.getChildCount();
        for (int i = 0; i < count; i++) {
            AccessibilityNodeInfo c = node.getChild(i);
            if (c == null) continue;
            try {
                CharSequence t = c.getText();
                if (t != null) {
                    String s = t.toString().trim();
                    if (!s.isEmpty() && s.length() <= 48) {
                        return c.isPassword() ? maskPasswordText(s) : s;
                    }
                }
                CharSequence d = c.getContentDescription();
                if (d != null) {
                    String s = d.toString().trim();
                    if (!s.isEmpty() && s.length() <= 48) {
                        return s;
                    }
                }
                String nested = extractNestedShortLabel(c, depth + 1);
                if (!nested.isEmpty()) return nested;
            } finally {
                safeRecycle(c);
            }
        }
        return "";
    }

    private static String classifyNode(
            String cls,
            String resId,
            boolean editable,
            boolean password,
            boolean checkable,
            boolean clickable
    ) {
        String lowerCls = cls.toLowerCase(Locale.US);
        String lowerRes = resId.toLowerCase(Locale.US);
        if (password || lowerRes.contains("pin") || lowerRes.contains("password")) {
            if (editable || lowerCls.contains("edittext") || lowerRes.contains("entry")) {
                return "password";
            }
        }
        if (editable || lowerCls.contains("edittext")) return "input";
        if (lowerCls.contains("switch") || lowerCls.contains("toggle")) return "switch";
        if (checkable || lowerCls.contains("checkbox") || lowerCls.contains("radiobutton")) return "check";
        if (lowerCls.contains("tab")) return "tab";
        if (clickable || lowerCls.contains("button") || lowerRes.contains("key")) return "button";
        return "text";
    }

    private static String shortResId(String fullId) {
        if (fullId == null || fullId.isEmpty()) return "";
        int slash = fullId.indexOf(":id/");
        if (slash >= 0) {
            return fullId.substring(slash + 4);
        }
        int lastColon = fullId.lastIndexOf(':');
        return lastColon >= 0 ? fullId.substring(lastColon + 1) : fullId;
    }

    private static String maskPasswordText(String s) {
        StringBuilder sb = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            sb.append('*');
        }
        return sb.toString();
    }

    private static String truncate(String s, int maxLen) {
        if (s == null || s.length() <= maxLen) return s == null ? "" : s;
        return s.substring(0, maxLen);
    }

    private static String summarizeNodes(List<CapturedNode> nodes) {
        StringBuilder sb = new StringBuilder();
        int lim = Math.min(nodes.size(), 24);
        for (int i = 0; i < lim; i++) {
            CapturedNode n = nodes.get(i);
            sb.append(n.kind).append(':').append(n.text).append(':').append(n.hint)
                    .append(':').append(n.focused ? '1' : '0').append(';');
        }
        return sb.toString();
    }

    private static String buildSnapshotJson(
            boolean secure,
            boolean locked,
            String pkg,
            String title,
            int dispW,
            int dispH,
            long seq,
            List<CapturedNode> nodes
    ) {
        StringBuilder sb = new StringBuilder(256 + nodes.size() * 96);
        sb.append("{\"secure\":").append(secure)
                .append(",\"locked\":").append(locked)
                .append(",\"pkg\":\"").append(PxdrProtocol.escapeJson(pkg)).append('"')
                .append(",\"title\":\"").append(PxdrProtocol.escapeJson(title)).append('"')
                .append(",\"w\":").append(dispW)
                .append(",\"h\":").append(dispH)
                .append(",\"seq\":").append(seq)
                .append(",\"nodes\":[");
        for (int i = 0; i < nodes.size(); i++) {
            if (i > 0) sb.append(',');
            CapturedNode n = nodes.get(i);
            sb.append("{\"id\":").append(n.id)
                    .append(",\"k\":\"").append(PxdrProtocol.escapeJson(n.kind)).append('"')
                    .append(",\"t\":\"").append(PxdrProtocol.escapeJson(n.text)).append('"')
                    .append(",\"h\":\"").append(PxdrProtocol.escapeJson(n.hint)).append('"')
                    .append(",\"r\":\"").append(PxdrProtocol.escapeJson(n.desc)).append('"')
                    .append(",\"f\":").append(n.focused)
                    .append(",\"c\":").append(n.clickable)
                    .append(",\"e\":").append(n.editable)
                    .append(",\"ck\":").append(n.checked)
                    .append(",\"b\":[").append(n.bounds.left).append(',').append(n.bounds.top)
                    .append(',').append(n.bounds.right).append(',').append(n.bounds.bottom).append("]}");
        }
        sb.append("]}");
        return sb.toString();
    }

    private void executeRemoteAction(
            String action,
            int nodeId,
            double nx,
            double ny,
            boolean submit,
            int globalAction,
            String secretText
    ) {
        String act = action != null ? action.trim().toLowerCase(Locale.US) : "";
        Log.i(TAG, "executeRemoteAction action=" + act + " nodeId=" + nodeId + " submit=" + submit);

        if ("wake_unlock".equals(act)) {
            wakeScreenBrief();
            scheduleExtract(true);
            return;
        }
        if ("refresh".equals(act)) {
            manualExtractUntilMs = Math.max(manualExtractUntilMs, System.currentTimeMillis() + 15_000L);
            extractAndEmit(true);
            return;
        }
        if ("global".equals(act)) {
            if (globalAction > 0) {
                performGlobalAction(globalAction);
            }
            handler.postDelayed(() -> scheduleExtract(true), 160L);
            return;
        }
        if ("scroll_up".equals(act) || "scroll_down".equals(act)) {
            float cx = clampNorm(nx, 0.5f) * Math.max(1, cachedDispW);
            float cy = clampNorm(ny, 0.5f) * Math.max(1, cachedDispH);
            float dy = "scroll_up".equals(act) ? (cachedDispH * 0.25f) : (-cachedDispH * 0.25f);
            dispatchSwipeGesture(cx, cy, cx, Math.max(60f, Math.min(cachedDispH - 60f, cy + dy)), 180L);
            handler.postDelayed(() -> scheduleExtract(true), 220L);
            return;
        }
        if ("set_text".equals(act)) {
            handleSetTextAction(nodeId, secretText != null ? secretText : "", submit);
            return;
        }
        if ("tap_norm".equals(act)) {
            float px = clampNorm(nx, 0.5f) * Math.max(1, cachedDispW);
            float py = clampNorm(ny, 0.5f) * Math.max(1, cachedDispH);
            dispatchTapGesture(px, py);
            handler.postDelayed(() -> scheduleExtract(true), 160L);
            return;
        }

        // Default: click captured node by id, fallback to tap at normalized coordinates.
        boolean clicked = false;
        CapturedNode target = findCachedNodeById(nodeId);
        if (target != null) {
            clicked = performClickOnNodeOrAncestor(target.liveNode);
            if (!clicked && target.bounds.width() > 0 && target.bounds.height() > 0) {
                clicked = dispatchTapGesture(target.bounds.centerX(), target.bounds.centerY());
            }
        }
        if (!clicked && nx >= 0.0 && ny >= 0.0) {
            float px = clampNorm(nx, 0.5f) * Math.max(1, cachedDispW);
            float py = clampNorm(ny, 0.5f) * Math.max(1, cachedDispH);
            dispatchTapGesture(px, py);
        }
        handler.postDelayed(() -> scheduleExtract(true), 160L);
    }

    private void handleSetTextAction(int nodeId, String secret, boolean submit) {
        wakeScreenBrief();

        // Strategy A: Direct PIN pad button clicking on Keyguard / Bank PIN screens when digits match keypad buttons.
        if (isDigitsOnly(secret) && !secret.isEmpty()) {
            CapturedNode targetNode = findCachedNodeById(nodeId);
            boolean explicitNonEditableOrSystemPin = (targetNode == null) || !targetNode.editable || isPinPadPresent();
            if (explicitNonEditableOrSystemPin && tryTapDigitPad(secret, submit)) {
                return;
            }
        }

        // Strategy B: AccessibilityNodeInfo.ACTION_SET_TEXT (zero clipboard).
        AccessibilityNodeInfo editableNode = null;
        boolean needRecycleEditable = false;

        CapturedNode chosen = findCachedNodeById(nodeId);
        if (chosen != null && chosen.editable) {
            editableNode = chosen.liveNode;
        }
        if (editableNode == null) {
            try {
                AccessibilityNodeInfo focused = findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
                if (focused != null) {
                    if (focused.isEditable()) {
                        editableNode = focused;
                        needRecycleEditable = true;
                    } else {
                        safeRecycle(focused);
                    }
                }
            } catch (Throwable ignored) {}
        }
        if (editableNode == null) {
            synchronized (cacheLock) {
                for (CapturedNode n : cachedNodes) {
                    if ("password".equals(n.kind) && n.editable) {
                        editableNode = n.liveNode;
                        break;
                    }
                }
                if (editableNode == null) {
                    for (CapturedNode n : cachedNodes) {
                        if (n.editable) {
                            editableNode = n.liveNode;
                            break;
                        }
                    }
                }
            }
        }

        try {
            if (editableNode != null) {
                editableNode.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                editableNode.performAction(AccessibilityNodeInfo.ACTION_FOCUS);
                Bundle args = new Bundle();
                args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, secret);
                boolean ok = editableNode.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args);
                if (ok && submit) {
                    boolean submitted = false;
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        submitted = editableNode.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.getId());
                    }
                    if (!submitted) {
                        clickLikelySubmitButton();
                    }
                }
                handler.postDelayed(() -> scheduleExtract(true), 180L);
                return;
            }
        } catch (Throwable t) {
            Log.w(TAG, "ACTION_SET_TEXT warning: " + t.getMessage());
        } finally {
            if (needRecycleEditable && editableNode != null) {
                safeRecycle(editableNode);
            }
        }

        // Strategy C: If digits-only keypad exists even with editable view present.
        if (isDigitsOnly(secret) && !secret.isEmpty()) {
            tryTapDigitPad(secret, submit);
        }
        handler.postDelayed(() -> scheduleExtract(true), 200L);
    }

    private boolean isPinPadPresent() {
        int foundDigits = 0;
        synchronized (cacheLock) {
            for (CapturedNode n : cachedNodes) {
                if (n.clickable && n.text.length() == 1 && Character.isDigit(n.text.charAt(0))) {
                    foundDigits++;
                } else if (n.clickable && n.resId.startsWith("key") && n.resId.length() == 4
                        && Character.isDigit(n.resId.charAt(3))) {
                    foundDigits++;
                }
            }
        }
        return foundDigits >= 6;
    }

    private boolean tryTapDigitPad(String digits, boolean submit) {
        final List<Character> chars = new ArrayList<>(digits.length());
        final List<Float> fallbackX = new ArrayList<>(digits.length());
        final List<Float> fallbackY = new ArrayList<>(digits.length());
        synchronized (cacheLock) {
            for (int i = 0; i < digits.length(); i++) {
                char d = digits.charAt(i);
                CapturedNode btn = findDigitButtonLocked(d);
                if (btn == null) {
                    return false;
                }
                chars.add(d);
                fallbackX.add((float) btn.bounds.centerX());
                fallbackY.add((float) btn.bounds.centerY());
            }
        }
        long delayMs = 0L;
        for (int i = 0; i < chars.size(); i++) {
            final char digit = chars.get(i);
            final float fx = fallbackX.get(i);
            final float fy = fallbackY.get(i);
            handler.postDelayed(() -> {
                AccessibilityNodeInfo freshNode = null;
                synchronized (cacheLock) {
                    CapturedNode fresh = findDigitButtonLocked(digit);
                    if (fresh != null && fresh.liveNode != null) {
                        freshNode = AccessibilityNodeInfo.obtain(fresh.liveNode);
                    }
                }
                boolean tapped = false;
                if (freshNode != null) {
                    try {
                        tapped = performClickOnNodeOrAncestor(freshNode);
                    } finally {
                        safeRecycle(freshNode);
                    }
                }
                if (!tapped && fx > 0f && fy > 0f) {
                    dispatchTapGesture(fx, fy);
                }
            }, delayMs);
            delayMs += 65L;
        }
        if (submit) {
            handler.postDelayed(() -> {
                clickLikelySubmitButton();
                handler.postDelayed(() -> scheduleExtract(true), 180L);
            }, delayMs + 40L);
        } else {
            handler.postDelayed(() -> scheduleExtract(true), delayMs + 90L);
        }
        return true;
    }

    private CapturedNode findDigitButtonLocked(char digit) {
        String sDigit = String.valueOf(digit);
        String keyId = "key" + digit;
        for (CapturedNode n : cachedNodes) {
            if (n.clickable && (sDigit.equals(n.text) || keyId.equalsIgnoreCase(n.resId))) {
                return n;
            }
        }
        for (CapturedNode n : cachedNodes) {
            if (n.clickable && sDigit.equals(n.desc)) {
                return n;
            }
        }
        return null;
    }

    private boolean clickLikelySubmitButton() {
        CapturedNode candidate = null;
        synchronized (cacheLock) {
            for (CapturedNode n : cachedNodes) {
                if (!n.clickable) continue;
                String lbl = (n.text + " " + n.desc + " " + n.resId).toLowerCase(Locale.US);
                if (lbl.contains("key_enter") || lbl.equals("enter") || lbl.equals("ok")
                        || lbl.contains("confirm") || lbl.contains("submit") || lbl.contains("sign in")
                        || lbl.contains("continue") || lbl.contains("next") || lbl.contains("unlock")
                        || lbl.contains("done") || lbl.contains("tiếp") || lbl.contains("xác nhận")
                        || lbl.contains("đăng nhập") || lbl.contains("mở khóa") || lbl.contains("xong")) {
                    candidate = n;
                    break;
                }
            }
        }
        if (candidate == null) return false;
        if (!performClickOnNodeOrAncestor(candidate.liveNode)) {
            return dispatchTapGesture(candidate.bounds.centerX(), candidate.bounds.centerY());
        }
        return true;
    }

    private static boolean performClickOnNodeOrAncestor(AccessibilityNodeInfo start) {
        AccessibilityNodeInfo cur = start;
        int hops = 0;
        List<AccessibilityNodeInfo> ancestors = new ArrayList<>();
        try {
            while (cur != null && hops < 5) {
                if (cur.isClickable() && cur.performAction(AccessibilityNodeInfo.ACTION_CLICK)) {
                    return true;
                }
                AccessibilityNodeInfo p = cur.getParent();
                if (p == null) break;
                ancestors.add(p);
                cur = p;
                hops++;
            }
        } catch (Throwable ignored) {
        } finally {
            for (AccessibilityNodeInfo a : ancestors) {
                safeRecycle(a);
            }
        }
        return false;
    }

    private boolean dispatchTapGesture(float x, float y) {
        return dispatchSwipeGesture(x, y, x, y, 45L);
    }

    private boolean dispatchSwipeGesture(float x1, float y1, float x2, float y2, long durationMs) {
        try {
            Path p = new Path();
            p.moveTo(Math.max(1f, x1), Math.max(1f, y1));
            if (Math.abs(x2 - x1) > 1f || Math.abs(y2 - y1) > 1f) {
                p.lineTo(Math.max(1f, x2), Math.max(1f, y2));
            }
            GestureDescription.StrokeDescription stroke =
                    new GestureDescription.StrokeDescription(p, 0L, Math.max(30L, durationMs));
            GestureDescription gd = new GestureDescription.Builder().addStroke(stroke).build();
            return dispatchGesture(gd, null, null);
        } catch (Throwable t) {
            Log.w(TAG, "dispatchGesture failed: " + t.getMessage());
            return false;
        }
    }

    @SuppressWarnings("deprecation")
    private void wakeScreenBrief() {
        try {
            PowerManager pm = getSystemService(PowerManager.class);
            if (pm != null && !pm.isInteractive()) {
                PowerManager.WakeLock wl = pm.newWakeLock(
                        PowerManager.FULL_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP | PowerManager.ON_AFTER_RELEASE,
                        "OmniAgent:SecureWake"
                );
                wl.acquire(1500L);
            }
        } catch (Throwable ignored) {}
    }

    private CapturedNode findCachedNodeById(int nodeId) {
        if (nodeId < 0) return null;
        synchronized (cacheLock) {
            for (CapturedNode n : cachedNodes) {
                if (n.id == nodeId) {
                    return n;
                }
            }
        }
        return null;
    }

    private void replaceCachedNodes(List<CapturedNode> next) {
        synchronized (cacheLock) {
            for (CapturedNode old : cachedNodes) {
                safeRecycle(old.liveNode);
            }
            cachedNodes.clear();
            cachedNodes.addAll(next);
        }
    }

    private void clearCachedNodes() {
        synchronized (cacheLock) {
            for (CapturedNode old : cachedNodes) {
                safeRecycle(old.liveNode);
            }
            cachedNodes.clear();
        }
    }

    private static void safeRecycle(AccessibilityNodeInfo node) {
        if (node != null) {
            try {
                node.recycle();
            } catch (Throwable ignored) {}
        }
    }

    private static boolean isDigitsOnly(String s) {
        if (s == null || s.isEmpty()) return false;
        for (int i = 0; i < s.length(); i++) {
            if (!Character.isDigit(s.charAt(i))) return false;
        }
        return true;
    }

    private static float clampNorm(double v, float fallback) {
        if (Double.isNaN(v) || Double.isInfinite(v) || v < 0.0) return fallback;
        if (v > 1.0) return 1.0f;
        return (float) v;
    }
}
