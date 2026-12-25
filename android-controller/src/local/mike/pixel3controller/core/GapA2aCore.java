package local.mike.pixel3controller.core;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/**
 * Pure-Java GAP / A2A / Cedar core for Android (zero android.* or org.json.* imports).
 * Supports standalone On-Device execution, Wi-Fi/LAN Supergraph mode, and optional PC Gateway mode.
 */
public final class GapA2aCore {
    private GapA2aCore() {}

    public enum AgentMode {
        ON_DEVICE("on_device", "Độc lập (On-Device)"),
        SUPERGRAPH_LAN("supergraph_lan", "Supergraph (Wi-Fi)"),
        PC_GATEWAY("pc_gateway", "Qua PC (Tuỳ chọn)");

        public final String id;
        public final String label;

        AgentMode(String id, String label) {
            this.id = id;
            this.label = label;
        }

        public static AgentMode parse(String raw) {
            if (raw == null) return ON_DEVICE;
            String s = raw.trim().toLowerCase(Locale.US);
            for (AgentMode m : values()) {
                if (m.id.equals(s)) return m;
            }
            if (s.contains("supergraph") || s.contains("lan")) return SUPERGRAPH_LAN;
            if (s.contains("pc")) return PC_GATEWAY;
            return ON_DEVICE;
        }
    }

    public enum SafetyProfile {
        STRICT("Strict", "Chỉ cho phép đọc telemetry; chặn mọi thao tác mutate chưa duyệt."),
        STANDARD("Standard", "Cho phép điều khiển thường; chặn FLAG_SECURE và nút thanh toán/xóa nhạy cảm."),
        ALLOW_SECURE("AllowSecure", "Cho phép đầy đủ kèm chữ ký audit SHA-256.");

        public final String id;
        public final String summary;

        SafetyProfile(String id, String summary) {
            this.id = id;
            this.summary = summary;
        }

        public static SafetyProfile parse(String raw) {
            if (raw == null) return STANDARD;
            String s = raw.trim().toLowerCase(Locale.US).replace("-", "").replace("_", "");
            if ("strict".equals(s)) return STRICT;
            if ("allowsecure".equals(s) || "allow".equals(s)) return ALLOW_SECURE;
            return STANDARD;
        }
    }

    public static final class DeviceSnapshot {
        public final String deviceId;
        public final String name;
        public final boolean online;
        public final int batteryPct;
        public final int tempTenthsC;
        public final int freeRamMb;
        public final boolean keyguardLocked;
        public final boolean secureScreen;

        public DeviceSnapshot(
                String deviceId,
                String name,
                boolean online,
                int batteryPct,
                int tempTenthsC,
                int freeRamMb,
                boolean keyguardLocked,
                boolean secureScreen
        ) {
            this.deviceId = nonNull(deviceId);
            this.name = nonNull(name);
            this.online = online;
            this.batteryPct = batteryPct;
            this.tempTenthsC = tempTenthsC;
            this.freeRamMb = freeRamMb;
            this.keyguardLocked = keyguardLocked;
            this.secureScreen = secureScreen;
        }
    }

    public static final class UiNode {
        public final int id;
        public final String text;
        public final String desc;
        public final String resId;
        public final boolean clickable;
        public final boolean editable;
        public final int cx;
        public final int cy;

        public UiNode(int id, String text, String desc, String resId, boolean clickable, boolean editable, int cx, int cy) {
            this.id = id;
            this.text = nonNull(text);
            this.desc = nonNull(desc);
            this.resId = nonNull(resId);
            this.clickable = clickable;
            this.editable = editable;
            this.cx = cx;
            this.cy = cy;
        }

        public String bestLabel() {
            if (!text.isEmpty()) return text;
            if (!desc.isEmpty()) return desc;
            return resId;
        }
    }

    public static final class ScreenTree {
        public final String packageName;
        public final boolean secureScreen;
        public final boolean keyguardLocked;
        public final List<UiNode> nodes;

        public ScreenTree(String packageName, boolean secureScreen, boolean keyguardLocked, List<UiNode> nodes) {
            this.packageName = nonNull(packageName);
            this.secureScreen = secureScreen;
            this.keyguardLocked = keyguardLocked;
            this.nodes = (nodes != null) ? new ArrayList<>(nodes) : new ArrayList<>();
        }

        public String compactSummary(int maxNodes) {
            StringBuilder sb = new StringBuilder();
            sb.append("pkg=").append(packageName)
                    .append(" secure=").append(secureScreen)
                    .append(" nodes=").append(nodes.size()).append("\n");
            int count = 0;
            for (UiNode n : nodes) {
                if (count >= maxNodes) break;
                String lbl = n.bestLabel();
                if (lbl.isEmpty() && !n.editable) continue;
                sb.append("#").append(n.id).append(" ")
                        .append(n.editable ? "[EDIT] " : (n.clickable ? "[BTN] " : ""))
                        .append(lbl).append("\n");
                count++;
            }
            return sb.toString();
        }
    }

    public static final class ActionStep {
        public final int stepIndex;
        public final String action;
        public final String target;
        public final boolean ok;
        public final boolean blocked;
        public final String message;
        public final String auditHash;

        public ActionStep(int stepIndex, String action, String target, boolean ok, boolean blocked, String message, String auditHash) {
            this.stepIndex = stepIndex;
            this.action = nonNull(action);
            this.target = nonNull(target);
            this.ok = ok;
            this.blocked = blocked;
            this.message = nonNull(message);
            this.auditHash = nonNull(auditHash);
        }

        public String toJson() {
            return "{"
                    + "\"stepIndex\":" + stepIndex
                    + ",\"action\":" + quote(action)
                    + ",\"target\":" + quote(target)
                    + ",\"ok\":" + ok
                    + ",\"blocked\":" + blocked
                    + ",\"message\":" + quote(message)
                    + ",\"auditHash\":" + quote(auditHash)
                    + "}";
        }
    }

    public static final class Checkpoint {
        public final String action;
        public final String target;
        public final String packageName;
        public final String draftText;
        public final String reason;

        public Checkpoint(String action, String target, String packageName, String draftText, String reason) {
            this.action = nonNull(action);
            this.target = nonNull(target);
            this.packageName = nonNull(packageName);
            this.draftText = nonNull(draftText);
            this.reason = nonNull(reason);
        }

        public String toJson() {
            return "{"
                    + "\"action\":" + quote(action)
                    + ",\"target\":" + quote(target)
                    + ",\"packageName\":" + quote(packageName)
                    + ",\"draftText\":" + quote(draftText)
                    + ",\"reason\":" + quote(reason)
                    + "}";
        }
    }

    public static final class GoalResult {
        public final String taskId;
        public final String state;
        public final boolean ok;
        public final boolean allowed;
        public final boolean pausedForConfirmation;
        public final String plannerMode;
        public final String summary;
        public final List<ActionStep> steps;
        public final Checkpoint checkpoint;
        public final String auditHash;

        public GoalResult(
                String taskId,
                String state,
                boolean ok,
                boolean allowed,
                boolean pausedForConfirmation,
                String plannerMode,
                String summary,
                List<ActionStep> steps,
                Checkpoint checkpoint,
                String auditHash
        ) {
            this.taskId = nonNull(taskId);
            this.state = nonNull(state);
            this.ok = ok;
            this.allowed = allowed;
            this.pausedForConfirmation = pausedForConfirmation;
            this.plannerMode = nonNull(plannerMode);
            this.summary = nonNull(summary);
            this.steps = (steps != null) ? new ArrayList<>(steps) : new ArrayList<>();
            this.checkpoint = checkpoint;
            this.auditHash = nonNull(auditHash);
        }

        public String toJson() {
            StringBuilder sb = new StringBuilder();
            sb.append("{")
                    .append("\"taskId\":").append(quote(taskId))
                    .append(",\"state\":").append(quote(state))
                    .append(",\"ok\":").append(ok)
                    .append(",\"allowed\":").append(allowed)
                    .append(",\"pausedForConfirmation\":").append(pausedForConfirmation)
                    .append(",\"plannerMode\":").append(quote(plannerMode))
                    .append(",\"summary\":").append(quote(summary))
                    .append(",\"auditHash\":").append(quote(auditHash))
                    .append(",\"steps\":[");
            for (int i = 0; i < steps.size(); i++) {
                if (i > 0) sb.append(",");
                sb.append(steps.get(i).toJson());
            }
            sb.append("]");
            if (checkpoint != null) {
                sb.append(",\"checkpoint\":").append(checkpoint.toJson());
            }
            sb.append("}");
            return sb.toString();
        }
    }

    public static final class PendingApproval {
        public final String taskId;
        public final String approvalId;
        public final String action;
        public final String summary;
        public final String sideEffect;

        public PendingApproval(String taskId, String approvalId, String action, String summary, String sideEffect) {
            this.taskId = nonNull(taskId);
            this.approvalId = nonNull(approvalId);
            this.action = nonNull(action);
            this.summary = nonNull(summary);
            this.sideEffect = nonNull(sideEffect);
        }
    }

    public static final class AuditRecord {
        public final long seq;
        public final long tsMs;
        public final String profile;
        public final String action;
        public final String target;
        public final boolean allowed;
        public final String reason;
        public final String prevHash;
        public final String hash;

        AuditRecord(long seq, long tsMs, String profile, String action, String target, boolean allowed, String reason, String prevHash, String hash) {
            this.seq = seq;
            this.tsMs = tsMs;
            this.profile = profile;
            this.action = action;
            this.target = target;
            this.allowed = allowed;
            this.reason = reason;
            this.prevHash = prevHash;
            this.hash = hash;
        }
    }

    public interface DeviceActionExecutor {
        DeviceSnapshot getHealth() throws Exception;
        ScreenTree getScreenTree() throws Exception;
        String tapLabel(String label) throws Exception;
        String tapCoords(int x, int y) throws Exception;
        String typeText(String text) throws Exception;
        String pressKey(int keycode) throws Exception;
        String launchApp(String pkg) throws Exception;
        String setOrientation(String mode) throws Exception;
        String setClipboard(String text) throws Exception;
        List<String> getNotifications() throws Exception;
    }

    public static final class GuardException extends Exception {
        public final String auditHash;

        public GuardException(String message, String auditHash) {
            super(message);
            this.auditHash = auditHash;
        }
    }

    /**
     * Cedar-equivalent on-device policy guard with immutable SHA-256 hash chain.
     */
    public static final class SafetyGuard {
        private static final String GENESIS_HASH = "0000000000000000000000000000000000000000000000000000000000000000";
        private static final List<String> SENSITIVE_WORDS = Arrays.asList(
                "pay", "payment", "thanh toán", "chuyển tiền", "transfer", "confirm payment",
                "xác nhận giao dịch", "buy now", "mua ngay", "delete account", "xóa tài khoản",
                "factory reset", "khôi phục cài đặt gốc", "uninstall", "gỡ cài đặt", "otp", "passkey"
        );
        private static final int MAX_AUDIT_RECORDS = 256;

        private volatile SafetyProfile profile;
        private final List<AuditRecord> chain = new ArrayList<>();
        private String lastHash = GENESIS_HASH;
        private long nextSeq = 1L;

        public SafetyGuard(SafetyProfile initial) {
            this.profile = (initial != null) ? initial : SafetyProfile.STANDARD;
        }

        public SafetyProfile getProfile() {
            return profile;
        }

        public void setProfile(SafetyProfile p) {
            this.profile = (p != null) ? p : SafetyProfile.STANDARD;
        }

        public synchronized String checkAction(String action, String target, boolean secureScreen, boolean approved) throws GuardException {
            SafetyProfile p = this.profile;
            String safeTarget = redactPotentialSecret(target);
            String targetLc = safeTarget.toLowerCase(Locale.ROOT);
            boolean mutating = isMutatingAction(action);

            if (p == SafetyProfile.STRICT && mutating && !approved) {
                String reason = "Strict safety profile chặn thao tác mutate `" + action + "` chưa được duyệt.";
                String h = appendLocked(p.id, action, safeTarget, false, reason);
                throw new GuardException(reason, h);
            }
            if (p == SafetyProfile.STANDARD && secureScreen && !approved) {
                String reason = "Standard policy chặn truy cập/thao tác trên màn hình FLAG_SECURE (`" + action + "`).";
                String h = appendLocked(p.id, action, safeTarget, false, reason);
                throw new GuardException(reason, h);
            }
            if (p == SafetyProfile.STANDARD && mutating && !approved) {
                for (String kw : SENSITIVE_WORDS) {
                    if (targetLc.contains(kw)) {
                        String reason = "Standard policy chặn nút/nhãn nhạy cảm (`" + kw + "`). Hãy chuyển sang AllowSecure hoặc duyệt thủ công.";
                        String h = appendLocked(p.id, action, safeTarget, false, reason);
                        throw new GuardException(reason, h);
                    }
                }
            }
            return appendLocked(p.id, action, safeTarget, true, "allowed");
        }

        public synchronized String recordInfo(String action, String target, String reason) {
            return appendLocked(profile.id, action, redactPotentialSecret(target), true, nonNull(reason));
        }

        public synchronized List<AuditRecord> getAuditLog() {
            return new ArrayList<>(chain);
        }

        public synchronized boolean verifyChain() {
            String prev = GENESIS_HASH;
            for (AuditRecord r : chain) {
                if (!prev.equals(r.prevHash)) return false;
                String calc = computeHash(r.seq, r.tsMs, r.profile, r.action, r.target, r.allowed, r.reason, r.prevHash);
                if (!calc.equals(r.hash)) return false;
                prev = r.hash;
            }
            return prev.equals(lastHash);
        }

        private String appendLocked(String prof, String action, String target, boolean allowed, String reason) {
            long seq = nextSeq++;
            long ts = System.currentTimeMillis();
            String prev = lastHash;
            String hash = computeHash(seq, ts, prof, action, target, allowed, reason, prev);
            chain.add(new AuditRecord(seq, ts, prof, nonNull(action), nonNull(target), allowed, nonNull(reason), prev, hash));
            lastHash = hash;
            while (chain.size() > MAX_AUDIT_RECORDS) {
                AuditRecord first = chain.remove(0);
                // Keep verifyChain rooted only when unpruned; re-anchor hash link only if still small
                if (first != null && chain.size() == MAX_AUDIT_RECORDS) {
                    break;
                }
            }
            return hash;
        }

        private static String computeHash(long seq, long tsMs, String prof, String action, String target, boolean allowed, String reason, String prev) {
            String material = seq + "|" + tsMs + "|" + prof + "|" + action + "|" + target + "|" + allowed + "|" + reason + "|" + prev;
            return sha256Hex(material);
        }

        public static boolean isMutatingAction(String action) {
            if (action == null) return false;
            String a = action.trim().toLowerCase(Locale.US);
            return !a.equals("health") && !a.equals("screentree") && !a.equals("notifications") && !a.equals("read");
        }
    }

    public static final class PlanStep {
        public final String action;
        public final String target;
        public final String text;
        public final int keycode;
        public final String mode;

        public PlanStep(String action, String target, String text, int keycode, String mode) {
            this.action = nonNull(action);
            this.target = nonNull(target);
            this.text = nonNull(text);
            this.keycode = keycode;
            this.mode = nonNull(mode);
        }
    }

    public static boolean isExternalSendLabel(String label) {
        if (label == null) return false;
        String s = label.trim().toLowerCase(Locale.ROOT);
        if (s.isEmpty()) return false;
        return s.equals("send") || s.equals("gửi") || s.equals("gửi đi")
                || s.equals("reply") || s.equals("trả lời")
                || s.equals("post") || s.equals("đăng") || s.equals("đăng bài")
                || s.contains("send message") || s.contains("gửi tin nhắn");
    }

    public static boolean looksLikeGraphQL(String raw) {
        if (raw == null) return false;
        int i = 0;
        int n = raw.length();
        while (i < n) {
            while (i < n && Character.isWhitespace(raw.charAt(i))) i++;
            if (i < n && raw.charAt(i) == '#') {
                int nl = raw.indexOf('\n', i);
                if (nl < 0) return false;
                i = nl + 1;
                continue;
            }
            break;
        }
        if (i >= n) return false;
        if (raw.charAt(i) == '{') return true;
        String tail = raw.substring(i);
        for (String kw : new String[]{"query", "mutation", "subscription", "fragment"}) {
            if (tail.startsWith(kw)) {
                if (tail.length() == kw.length()) return false;
                char after = tail.charAt(kw.length());
                if (Character.isWhitespace(after) || after == '{' || after == '(') {
                    return true;
                }
            }
        }
        return false;
    }

    public static List<PlanStep> planDeterministic(String prompt) {
        List<PlanStep> out = new ArrayList<>();
        if (prompt == null) return out;
        String trimmed = prompt.trim();
        if (trimmed.isEmpty()) return out;
        String lc = trimmed.toLowerCase(Locale.ROOT);

        if (lc.contains("kiểm tra pin") || lc.contains("xem pin") || lc.equals("pin") || lc.contains("battery") || lc.contains("health")) {
            out.add(new PlanStep("health", "device", "", 0, ""));
            return out;
        }
        if (lc.contains("đọc màn hình") || lc.contains("xem màn hình") || lc.contains("screen tree") || lc.equals("screen")) {
            out.add(new PlanStep("screenTree", "screen", "", 0, ""));
            return out;
        }
        if (lc.contains("đọc thông báo") || lc.contains("xem thông báo") || lc.contains("notification") || lc.equals("notif")) {
            out.add(new PlanStep("notifications", "notifications", "", 0, ""));
            return out;
        }
        if (lc.contains("nút home") || lc.equals("home") || lc.contains("về màn hình chính")) {
            out.add(new PlanStep("pressKey", "HOME", "", 3, ""));
            return out;
        }
        if (lc.contains("quay lại") || lc.equals("back") || lc.contains("nút back")) {
            out.add(new PlanStep("pressKey", "BACK", "", 4, ""));
            return out;
        }
        if (lc.contains("xoay ngang") || lc.contains("landscape")) {
            out.add(new PlanStep("setOrientation", "landscape", "", 0, "landscape"));
            return out;
        }
        if (lc.contains("xoay dọc") || lc.contains("portrait")) {
            out.add(new PlanStep("setOrientation", "portrait", "", 0, "portrait"));
            return out;
        }
        if (lc.contains("xoay tự động") || lc.contains("auto rotate")) {
            out.add(new PlanStep("setOrientation", "auto", "", 0, "auto"));
            return out;
        }
        if (lc.startsWith("mở ") || lc.startsWith("open ") || lc.startsWith("launch ")) {
            String target = firstArgAfterPrefix(trimmed, "mở ", "open ", "launch ");
            String pkg = mapFriendlyPackage(target);
            if (!pkg.isEmpty()) {
                out.add(new PlanStep("launchApp", pkg, "", 0, ""));
                return out;
            }
        }
        if (lc.startsWith("bấm vào ") || lc.startsWith("chạm vào ") || lc.startsWith("bấm ") || lc.startsWith("chạm ") || lc.startsWith("tap ")) {
            String label = firstArgAfterPrefix(trimmed, "bấm vào ", "chạm vào ", "bấm ", "chạm ", "tap ");
            if (!label.isEmpty()) {
                out.add(new PlanStep("tapLabel", label, "", 0, ""));
                return out;
            }
        }
        if (lc.startsWith("nhập ") || lc.startsWith("gõ ") || lc.startsWith("type ")) {
            String text = firstArgAfterPrefix(trimmed, "nhập ", "gõ ", "type ");
            if (!text.isEmpty()) {
                out.add(new PlanStep("typeText", "focused", text, 0, ""));
                return out;
            }
        }
        return out;
    }

    public static List<PlanStep> parseLlmPlanJson(String rawText) {
        List<PlanStep> out = new ArrayList<>();
        if (rawText == null || rawText.trim().isEmpty()) return out;
        String json = stripCodeFence(rawText.trim());
        int start = json.indexOf('[');
        int end = json.lastIndexOf(']');
        if (start < 0 || end <= start) return out;
        String arr = json.substring(start, end + 1);
        for (String obj : extractArrayObjects(arr)) {
            String action = extractJsonString(obj, "action");
            if (action.isEmpty()) continue;
            String target = extractJsonString(obj, "target");
            if (target.isEmpty()) target = extractJsonString(obj, "label");
            if (target.isEmpty()) target = extractJsonString(obj, "pkg");
            String text = extractJsonString(obj, "text");
            int keycode = extractJsonInt(obj, "keycode", 0);
            String mode = extractJsonString(obj, "mode");
            out.add(new PlanStep(action, target, text, keycode, mode));
            if (out.size() >= 16) break;
        }
        return out;
    }

    public static GoalResult executePlan(
            String taskId,
            String plannerMode,
            List<PlanStep> plan,
            DeviceActionExecutor executor,
            SafetyGuard guard,
            boolean confirmExternalSend,
            boolean approved,
            String draftTextHint
    ) {
        if (plan == null || plan.isEmpty()) {
            String h = guard.recordInfo("planEmpty", taskId, "No matching action plan");
            return new GoalResult(
                    taskId, "TASK_STATE_FAILED", false, true, false,
                    plannerMode, "Không khớp quy tắc tích hợp và chưa có kế hoạch LLM.",
                    Collections.emptyList(), null, h
            );
        }

        List<ActionStep> executed = new ArrayList<>();
        String lastHash = "";
        boolean secureScreen = false;
        String activePkg = "";
        try {
            DeviceSnapshot health = executor.getHealth();
            secureScreen = health.secureScreen;
        } catch (Throwable ignored) {}

        StringBuilder summary = new StringBuilder();
        for (int i = 0; i < plan.size(); i++) {
            PlanStep step = plan.get(i);
            String targetForGuard = !step.target.isEmpty() ? step.target : (!step.mode.isEmpty() ? step.mode : step.text);
            if ("tapLabel".equalsIgnoreCase(step.action) && confirmExternalSend && isExternalSendLabel(step.target)) {
                String draft = nonNull(draftTextHint);
                try {
                    ScreenTree t = executor.getScreenTree();
                    activePkg = t.packageName;
                    if (draft.isEmpty()) {
                        for (UiNode n : t.nodes) {
                            if (n.editable && !n.text.isEmpty()) {
                                draft = n.text;
                                break;
                            }
                        }
                    }
                } catch (Throwable ignored) {}
                String reason = "Tạm dừng trước khi bấm nút gửi `" + step.target + "` để bạn xác nhận nội dung.";
                String h = guard.recordInfo("checkpointSend", step.target, reason);
                Checkpoint cp = new Checkpoint(step.action, step.target, activePkg, draft, reason);
                return new GoalResult(
                        taskId, "TASK_STATE_INPUT_REQUIRED", true, true, true,
                        plannerMode, reason, executed, cp, h
                );
            }

            String auditHash;
            try {
                auditHash = guard.checkAction(step.action, targetForGuard, secureScreen, approved);
                lastHash = auditHash;
            } catch (GuardException ge) {
                executed.add(new ActionStep(i, step.action, targetForGuard, false, true, ge.getMessage(), ge.auditHash));
                return new GoalResult(
                        taskId, "TASK_STATE_REJECTED", false, false, false,
                        plannerMode, ge.getMessage(), executed, null, ge.auditHash
                );
            }

            try {
                String msg;
                String actLc = step.action.toLowerCase(Locale.US);
                if ("health".equals(actLc)) {
                    DeviceSnapshot h = executor.getHealth();
                    secureScreen = h.secureScreen;
                    msg = h.online
                            ? ("Pin " + h.batteryPct + "% • Nhiệt " + (h.tempTenthsC / 10.0) + "°C • RAM trống " + h.freeRamMb + "MB" + (h.secureScreen ? " • FLAG_SECURE" : ""))
                            : ("Thiết bị " + h.name + " đang Offline.");
                } else if ("screentree".equals(actLc)) {
                    ScreenTree t = executor.getScreenTree();
                    secureScreen = t.secureScreen;
                    activePkg = t.packageName;
                    msg = "Màn hình " + t.packageName + " (" + t.nodes.size() + " nút): " + firstLineSummary(t.compactSummary(12));
                } else if ("notifications".equals(actLc)) {
                    List<String> notifs = executor.getNotifications();
                    msg = notifs.isEmpty() ? "Không có thông báo mới." : ("Thông báo (" + notifs.size() + "): " + String.join(" | ", notifs));
                } else if ("taplabel".equals(actLc)) {
                    msg = executor.tapLabel(step.target);
                } else if ("typetext".equals(actLc)) {
                    msg = executor.typeText(step.text.isEmpty() ? step.target : step.text);
                } else if ("presskey".equals(actLc)) {
                    int kc = step.keycode > 0 ? step.keycode : ("HOME".equalsIgnoreCase(step.target) ? 3 : 4);
                    msg = executor.pressKey(kc);
                } else if ("launchapp".equals(actLc)) {
                    msg = executor.launchApp(step.target);
                    activePkg = step.target;
                } else if ("setorientation".equals(actLc)) {
                    msg = executor.setOrientation(step.mode.isEmpty() ? step.target : step.mode);
                } else if ("setclipboard".equals(actLc)) {
                    msg = executor.setClipboard(step.text.isEmpty() ? step.target : step.text);
                } else {
                    throw new IllegalArgumentException("Unsupported action: " + step.action);
                }
                executed.add(new ActionStep(i, step.action, targetForGuard, true, false, msg, auditHash));
                if (summary.length() > 0) summary.append(" | ");
                summary.append(msg);
            } catch (Exception ex) {
                String em = ex.getMessage() != null ? ex.getMessage() : ex.getClass().getSimpleName();
                executed.add(new ActionStep(i, step.action, targetForGuard, false, false, em, auditHash));
                return new GoalResult(
                        taskId, "TASK_STATE_FAILED", false, true, false,
                        plannerMode, em, executed, null, auditHash
                );
            }
        }
        return new GoalResult(
                taskId, "TASK_STATE_COMPLETED", true, true, false,
                plannerMode, summary.toString(), executed, null, lastHash
        );
    }

    public static String mapFriendlyPackage(String raw) {
        if (raw == null) return "";
        String t = raw.trim();
        if (t.contains(".")) return t;
        String lc = t.toLowerCase(Locale.ROOT);
        if (lc.contains("setting") || lc.contains("cài đặt")) return "com.android.settings";
        if (lc.contains("telegram")) return "org.telegram.messenger";
        if (lc.contains("chrome")) return "com.android.chrome";
        if (lc.contains("zalo")) return "com.zing.zalo";
        if (lc.contains("youtube")) return "com.google.android.youtube";
        return t;
    }

    public static String redactPotentialSecret(String input) {
        if (input == null) return "";
        String s = input;
        if (s.startsWith("sk-") || s.startsWith("AIza") || s.startsWith("Bearer ")) {
            return "<REDACTED>";
        }
        return s.replaceAll("(?i)(bearer\\s+)[A-Za-z0-9._\\-]{8,}", "$1<REDACTED>")
                .replaceAll("(sk-[A-Za-z0-9_\\-]{8,})", "<REDACTED>")
                .replaceAll("(AIza[A-Za-z0-9_\\-]{8,})", "<REDACTED>");
    }

    public static String sha256Hex(String input) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] dig = md.digest(nonNull(input).getBytes(StandardCharsets.UTF_8));
            StringBuilder sb = new StringBuilder(dig.length * 2);
            for (byte b : dig) {
                sb.append(String.format(Locale.US, "%02x", b & 0xFF));
            }
            return sb.toString();
        } catch (Exception e) {
            return "00000000";
        }
    }

    private static String firstArgAfterPrefix(String text, String... prefixes) {
        String lc = text.toLowerCase(Locale.ROOT);
        for (String p : prefixes) {
            if (lc.startsWith(p)) {
                return text.substring(p.length()).trim();
            }
        }
        return "";
    }

    private static String firstLineSummary(String s) {
        if (s == null) return "";
        String compact = s.replace('\n', ' ').trim();
        return compact.length() > 140 ? compact.substring(0, 140) + "..." : compact;
    }

    private static String stripCodeFence(String s) {
        if (!s.startsWith("```")) return s;
        int firstNl = s.indexOf('\n');
        int lastFence = s.lastIndexOf("```");
        if (firstNl > 0 && lastFence > firstNl) {
            return s.substring(firstNl + 1, lastFence).trim();
        }
        return s;
    }

    public static String nonNull(String s) {
        return (s != null) ? s : "";
    }

    public static String quote(String s) {
        return "\"" + jsonEscape(nonNull(s)) + "\"";
    }

    public static String jsonEscape(String s) {
        StringBuilder sb = new StringBuilder(s.length() + 8);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"': sb.append("\\\""); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                case '\b': sb.append("\\b"); break;
                case '\f': sb.append("\\f"); break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format(Locale.US, "\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        return sb.toString();
    }

    public static String extractJsonString(String json, String key) {
        if (json == null || key == null) return "";
        int valStart = findJsonValueStart(json, key);
        if (valStart < 0 || valStart >= json.length()) return "";
        if (json.charAt(valStart) != '"') return "";
        int[] endPos = new int[1];
        return readJsonString(json, valStart, endPos);
    }

    public static boolean extractJsonBool(String json, String key, boolean fallback) {
        if (json == null || key == null) return fallback;
        int valStart = findJsonValueStart(json, key);
        if (valStart < 0 || valStart >= json.length()) return fallback;
        if (json.startsWith("true", valStart)) return true;
        if (json.startsWith("false", valStart)) return false;
        return fallback;
    }

    public static int extractJsonInt(String json, String key, int fallback) {
        if (json == null || key == null) return fallback;
        int valStart = findJsonValueStart(json, key);
        if (valStart < 0 || valStart >= json.length()) return fallback;
        int i = valStart;
        if (json.charAt(i) == '-') i++;
        int startDigits = i;
        while (i < json.length() && Character.isDigit(json.charAt(i))) i++;
        if (i == startDigits) return fallback;
        try {
            return Integer.parseInt(json.substring(valStart, i));
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    public static String extractJsonObject(String json, String key) {
        if (json == null || key == null) return "";
        int valStart = findJsonValueStart(json, key);
        if (valStart < 0 || valStart >= json.length() || json.charAt(valStart) != '{') return "";
        return readBalanced(json, valStart, '{', '}');
    }

    public static String extractJsonArray(String json, String key) {
        if (json == null || key == null) return "";
        int valStart = findJsonValueStart(json, key);
        if (valStart < 0 || valStart >= json.length() || json.charAt(valStart) != '[') return "";
        return readBalanced(json, valStart, '[', ']');
    }

    public static List<String> extractArrayObjects(String arrJson) {
        List<String> out = new ArrayList<>();
        if (arrJson == null) return out;
        int i = 0;
        int n = arrJson.length();
        while (i < n) {
            char c = arrJson.charAt(i);
            if (c == '"') {
                int[] next = new int[1];
                readJsonString(arrJson, i, next);
                i = Math.max(i + 1, next[0]);
                continue;
            }
            if (c == '{') {
                String obj = readBalanced(arrJson, i, '{', '}');
                if (!obj.isEmpty()) {
                    out.add(obj);
                    i += obj.length();
                    continue;
                }
            }
            i++;
        }
        return out;
    }

    public static List<PendingApproval> extractPendingApprovals(String json) {
        List<PendingApproval> out = new ArrayList<>();
        if (json == null || json.isEmpty()) return out;
        String nodes = extractJsonArray(json, "nodes");
        if (!nodes.isEmpty()) {
            for (String task : extractArrayObjects(nodes)) {
                String tid = extractJsonString(task, "id");
                String pa = extractJsonObject(task, "pendingApproval");
                if (!pa.isEmpty()) {
                    String aid = extractJsonString(pa, "id");
                    if (aid.isEmpty()) aid = extractJsonString(pa, "approvalId");
                    if (!tid.isEmpty() && !aid.isEmpty()) {
                        out.add(new PendingApproval(
                                tid, aid,
                                extractJsonString(pa, "action"),
                                extractJsonString(pa, "summary"),
                                nonNullOr(extractJsonString(pa, "sideEffect"), "IRREVERSIBLE")
                        ));
                    }
                }
            }
        }
        if (out.isEmpty()) {
            String pa = extractJsonObject(json, "pendingApproval");
            if (!pa.isEmpty()) {
                String tid = extractJsonString(pa, "taskId");
                if (tid.isEmpty()) tid = extractJsonString(json, "id");
                String aid = extractJsonString(pa, "id");
                if (aid.isEmpty()) aid = extractJsonString(pa, "approvalId");
                if (!tid.isEmpty() && !aid.isEmpty()) {
                    out.add(new PendingApproval(
                            tid, aid,
                            extractJsonString(pa, "action"),
                            extractJsonString(pa, "summary"),
                            nonNullOr(extractJsonString(pa, "sideEffect"), "IRREVERSIBLE")
                    ));
                }
            }
        }
        return out;
    }

    private static String nonNullOr(String s, String def) {
        return (s != null && !s.isEmpty()) ? s : def;
    }

    private static int findJsonValueStart(String json, String key) {
        String needle = "\"" + key + "\"";
        int idx = 0;
        while (idx < json.length()) {
            int pos = json.indexOf(needle, idx);
            if (pos < 0) return -1;
            int after = pos + needle.length();
            while (after < json.length() && Character.isWhitespace(json.charAt(after))) after++;
            if (after < json.length() && json.charAt(after) == ':') {
                after++;
                while (after < json.length() && Character.isWhitespace(json.charAt(after))) after++;
                return after;
            }
            idx = after;
        }
        return -1;
    }

    private static String readJsonString(String json, int openQuote, int[] outEnd) {
        StringBuilder sb = new StringBuilder();
        int i = openQuote + 1;
        while (i < json.length()) {
            char c = json.charAt(i++);
            if (c == '"') {
                outEnd[0] = i;
                return sb.toString();
            }
            if (c == '\\' && i < json.length()) {
                char esc = json.charAt(i++);
                switch (esc) {
                    case '"': sb.append('"'); break;
                    case '\\': sb.append('\\'); break;
                    case '/': sb.append('/'); break;
                    case 'n': sb.append('\n'); break;
                    case 'r': sb.append('\r'); break;
                    case 't': sb.append('\t'); break;
                    case 'b': sb.append('\b'); break;
                    case 'f': sb.append('\f'); break;
                    case 'u':
                        if (i + 4 <= json.length()) {
                            String hex = json.substring(i, i + 4);
                            try {
                                sb.append((char) Integer.parseInt(hex, 16));
                            } catch (NumberFormatException ignored) {}
                            i += 4;
                        }
                        break;
                    default: sb.append(esc); break;
                }
            } else {
                sb.append(c);
            }
        }
        outEnd[0] = json.length();
        return sb.toString();
    }

    private static String readBalanced(String json, int start, char open, char close) {
        int depth = 0;
        boolean inStr = false;
        boolean esc = false;
        for (int i = start; i < json.length(); i++) {
            char c = json.charAt(i);
            if (inStr) {
                if (esc) {
                    esc = false;
                } else if (c == '\\') {
                    esc = true;
                } else if (c == '"') {
                    inStr = false;
                }
                continue;
            }
            if (c == '"') {
                inStr = true;
            } else if (c == open) {
                depth++;
            } else if (c == close) {
                depth--;
                if (depth == 0) {
                    return json.substring(start, i + 1);
                }
            }
        }
        return "";
    }
}
