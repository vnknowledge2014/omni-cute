package local.mike.pixel3controller;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.List;

import local.mike.pixel3controller.core.ContinuityPeer;

/**
 * Interactive Secure UI Overlay rendered from Omni Agent AccessibilityService node trees
 * whenever FLAG_SECURE blacks out video pixels (lockscreen PIN/password, passkey prompts,
 * credential dialogs, protected banking/incognito views).
 */
public final class SecureUiOverlayView extends LinearLayout {
    public interface ActionCallback {
        void onNodeClick(ContinuityPeer.SecureUiNode node, ContinuityPeer.SecureUiSnapshot snapshot);
        void onSubmitSecretViaAgent(int targetNodeId, String secret, boolean submit);
        void onSubmitSecretViaHardwareKeys(String secret);
        void onGlobalAction(int globalAction);
        void onRefreshRequested();
        void onWakeUnlockRequested();
        void onCloseRequested();
    }

    private final ActionCallback callback;
    private final TextView titleView;
    private final TextView hintBannerView;
    private final FrameLayout canvasContainer;
    private final FrameLayout proportionalCanvas;
    private final EditText secretInput;
    private ContinuityPeer.SecureUiSnapshot currentSnapshot;
    private int selectedInputNodeId = -1;

    public SecureUiOverlayView(Context context, ActionCallback callback) {
        super(context);
        this.callback = callback;
        setOrientation(VERTICAL);
        setBackgroundColor(0xF50B0F17);
        setClickable(true);
        setFocusable(true);

        // Top bar
        LinearLayout topBar = new LinearLayout(context);
        topBar.setOrientation(HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setPadding(dp(12), dp(10), dp(12), dp(8));
        topBar.setBackgroundColor(0xFF131A26);

        ImageView shieldIcon = new ImageView(context);
        shieldIcon.setImageDrawable(UiIcons.getTinted(context, R.drawable.ic_ui_shield, 18, 0xFF38BDF8));
        LinearLayout.LayoutParams lpIcon = new LinearLayout.LayoutParams(dp(20), dp(20));
        lpIcon.rightMargin = dp(8);
        topBar.addView(shieldIcon, lpIcon);

        titleView = new TextView(context);
        titleView.setTextColor(0xFFF1F5F9);
        titleView.setTextSize(13.5f);
        titleView.setTypeface(null, Typeface.BOLD);
        titleView.setMaxLines(1);
        titleView.setEllipsize(TextUtils.TruncateAt.END);
        titleView.setText("Màn hình bảo mật (Accessibility Bridge)");
        topBar.addView(titleView, new LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        topBar.addView(makeSmallIconButton(R.drawable.ic_ui_refresh_cw, 0xFF38BDF8, v -> {
            if (callback != null) callback.onRefreshRequested();
        }));
        topBar.addView(makeSmallIconButton(R.drawable.ic_ui_x, 0xFFCBD5E1, v -> {
            if (callback != null) callback.onCloseRequested();
        }));
        addView(topBar, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Hint banner
        hintBannerView = new TextView(context);
        hintBannerView.setTextColor(0xFFCBD5E1);
        hintBannerView.setTextSize(11.5f);
        hintBannerView.setBackgroundColor(0xFF172033);
        hintBannerView.setPadding(dp(12), dp(6), dp(12), dp(6));
        hintBannerView.setText("Nội dung đang được bảo vệ (FLAG_SECURE). Dùng nút tương tác hoặc nhập mật khẩu bên dưới (với vân tay/khuôn mặt hãy bấm 'Use PIN' / 'Dùng mã PIN').");
        addView(hintBannerView, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Center proportional UI canvas
        canvasContainer = new FrameLayout(context);
        canvasContainer.setPadding(dp(10), dp(10), dp(10), dp(10));
        proportionalCanvas = new FrameLayout(context);
        GradientDrawable canvasBg = new GradientDrawable();
        canvasBg.setColor(0xFF101622);
        canvasBg.setCornerRadius(dp(14));
        canvasBg.setStroke(dp(1), 0x3338BDF8);
        proportionalCanvas.setBackground(canvasBg);
        proportionalCanvas.setClipToPadding(true);
        canvasContainer.addView(proportionalCanvas, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));
        addView(canvasContainer, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        canvasContainer.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, orr, ob) -> {
            if ((r - l) != (orr - ol) || (b - t) != (ob - ot)) {
                renderSnapshotIntoCanvas();
            }
        });

        // Bottom quick-actions + masked secret input bar
        LinearLayout bottomWrap = new LinearLayout(context);
        bottomWrap.setOrientation(VERTICAL);
        bottomWrap.setBackgroundColor(0xFF131A26);
        bottomWrap.setPadding(dp(10), dp(8), dp(10), dp(12));

        HorizontalScrollView actionsScroll = new HorizontalScrollView(context);
        actionsScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout actionsRow = new LinearLayout(context);
        actionsRow.setOrientation(HORIZONTAL);
        actionsRow.addView(makeChip("Mở khóa", R.drawable.ic_ui_lock, 0xFF0F766E, v -> {
            if (callback != null) callback.onWakeUnlockRequested();
        }));
        actionsRow.addView(makeChip("Quay lại", R.drawable.ic_ui_arrow_left, 0xFF232C3F, v -> {
            if (callback != null) callback.onGlobalAction(1);
        }));
        actionsRow.addView(makeChip("Làm mới", R.drawable.ic_ui_refresh_cw, 0xFF232C3F, v -> {
            if (callback != null) callback.onRefreshRequested();
        }));
        actionsScroll.addView(actionsRow);
        LayoutParams lpActions = new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpActions.bottomMargin = dp(8);
        bottomWrap.addView(actionsScroll, lpActions);

        LinearLayout inputRow = new LinearLayout(context);
        inputRow.setOrientation(HORIZONTAL);
        inputRow.setGravity(Gravity.CENTER_VERTICAL);
        GradientDrawable inputBg = new GradientDrawable();
        inputBg.setColor(0xFF1B2436);
        inputBg.setCornerRadius(dp(12));
        inputBg.setStroke(dp(1), 0x4438BDF8);
        inputRow.setBackground(inputBg);
        inputRow.setPadding(dp(10), dp(4), dp(6), dp(4));

        secretInput = new EditText(context);
        secretInput.setHint("PIN / Mật khẩu (ẩn cục bộ)...");
        secretInput.setHintTextColor(0xFF94A3B8);
        secretInput.setTextColor(Color.WHITE);
        secretInput.setTextSize(14);
        secretInput.setBackground(null);
        secretInput.setSingleLine(true);
        secretInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        secretInput.setImeOptions(EditorInfo.IME_ACTION_DONE);
        secretInput.setOnEditorActionListener((v, actionId, ev) -> {
            if (actionId == EditorInfo.IME_ACTION_DONE || actionId == EditorInfo.IME_ACTION_SEND) {
                dispatchSecretViaAgent();
                return true;
            }
            return false;
        });
        inputRow.addView(secretInput, new LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        inputRow.addView(makeChip("Gửi Agent", R.drawable.ic_ui_key, 0xFF2563EB, v -> dispatchSecretViaAgent()));
        inputRow.addView(makeChip("Phím cứng", 0, 0xFF334155, v -> dispatchSecretViaHardwareKeys()));
        bottomWrap.addView(inputRow, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        addView(bottomWrap, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    public void updateSnapshot(ContinuityPeer.SecureUiSnapshot snapshot) {
        this.currentSnapshot = snapshot;
        if (snapshot == null) {
            titleView.setText("Màn hình bảo mật — Chờ dữ liệu Accessibility");
            renderFallbackMessage("Đang đợi Omni Agent trên thiết bị gốc gửi cây giao diện (:5567)...");
            return;
        }
        String pkgShort = snapshot.pkg;
        int lastDot = pkgShort.lastIndexOf('.');
        if (lastDot > 0 && lastDot + 1 < pkgShort.length()) {
            pkgShort = pkgShort.substring(lastDot + 1);
        }
        String tag = snapshot.secure ? "FLAG_SECURE" : (snapshot.locked ? "Màn hình khóa" : "Inspector");
        String heading = !snapshot.title.isEmpty() ? snapshot.title : (!pkgShort.isEmpty() ? pkgShort : "Thiết bị gốc");
        titleView.setText(tag + " • " + heading + " (" + snapshot.nodes.size() + " mục)");

        // Track focused input node id automatically
        for (ContinuityPeer.SecureUiNode n : snapshot.nodes) {
            if (n.editable && n.focused) {
                selectedInputNodeId = n.id;
                break;
            }
        }
        renderSnapshotIntoCanvas();
    }

    private void renderFallbackMessage(String msg) {
        proportionalCanvas.removeAllViews();
        TextView tv = new TextView(getContext());
        tv.setText(msg);
        tv.setTextColor(0xFF94A3B8);
        tv.setTextSize(13);
        tv.setGravity(Gravity.CENTER);
        tv.setPadding(dp(20), dp(20), dp(20), dp(20));
        proportionalCanvas.addView(tv, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
    }

    private void renderSnapshotIntoCanvas() {
        ContinuityPeer.SecureUiSnapshot snap = currentSnapshot;
        if (snap == null) return;
        int availW = canvasContainer.getWidth() - canvasContainer.getPaddingLeft() - canvasContainer.getPaddingRight();
        int availH = canvasContainer.getHeight() - canvasContainer.getPaddingTop() - canvasContainer.getPaddingBottom();
        if (availW <= 40 || availH <= 40) return;

        float srcAspect = (float) snap.width / (float) Math.max(1, snap.height);
        int boxW = availW;
        int boxH = Math.round(boxW / Math.max(0.25f, srcAspect));
        if (boxH > availH) {
            boxH = availH;
            boxW = Math.round(boxH * srcAspect);
        }
        boxW = Math.max(dp(120), boxW);
        boxH = Math.max(dp(180), boxH);

        FrameLayout.LayoutParams lpCanvas = (FrameLayout.LayoutParams) proportionalCanvas.getLayoutParams();
        lpCanvas.width = boxW;
        lpCanvas.height = boxH;
        lpCanvas.gravity = Gravity.CENTER;
        proportionalCanvas.setLayoutParams(lpCanvas);
        proportionalCanvas.removeAllViews();

        List<ContinuityPeer.SecureUiNode> nodes = snap.nodes;
        if (nodes.isEmpty()) {
            renderFallbackMessage("Không phát hiện node tương tác nào.\nBấm 'Làm mới' hoặc kiểm tra Accessibility trên Omni Agent.");
            return;
        }

        final float sx = (float) boxW / (float) Math.max(1, snap.width);
        final float sy = (float) boxH / (float) Math.max(1, snap.height);
        for (ContinuityPeer.SecureUiNode node : nodes) {
            int l = Math.max(0, Math.min(boxW - dp(16), Math.round(node.left * sx)));
            int t = Math.max(0, Math.min(boxH - dp(16), Math.round(node.top * sy)));
            int r = Math.max(l + dp(24), Math.min(boxW, Math.round(node.right * sx)));
            int b = Math.max(t + dp(20), Math.min(boxH, Math.round(node.bottom * sy)));
            int nw = r - l;
            int nh = b - t;

            boolean interactive = node.clickable || node.editable || "button".equals(node.kind)
                    || "input".equals(node.kind) || "password".equals(node.kind)
                    || "switch".equals(node.kind) || "check".equals(node.kind);

            if (interactive) {
                TextView btn = new TextView(getContext());
                String label = node.displayLabel();
                if ("password".equals(node.kind) || "input".equals(node.kind)) {
                    String prefix = node.focused ? "[*] " : "[ ] ";
                    btn.setText(prefix + label);
                } else if ("switch".equals(node.kind) || "check".equals(node.kind)) {
                    btn.setText((node.checked ? "[x] " : "[ ] ") + label);
                } else {
                    btn.setText(label);
                }
                btn.setGravity(Gravity.CENTER);
                btn.setTextColor(0xFFF8FAFC);
                btn.setTextSize(nw < dp(68) ? 11.5f : 12.5f);
                btn.setTypeface(null, node.clickable ? Typeface.BOLD : Typeface.NORMAL);
                btn.setMaxLines(2);
                btn.setEllipsize(TextUtils.TruncateAt.END);
                btn.setPadding(dp(4), dp(2), dp(4), dp(2));

                GradientDrawable bg = new GradientDrawable();
                boolean isInput = node.editable || "password".equals(node.kind) || "input".equals(node.kind);
                if (isInput) {
                    bg.setColor(0xDD162238);
                    bg.setStroke(dp(1), node.focused || node.id == selectedInputNodeId ? 0xFF38BDF8 : 0x8864748B);
                } else {
                    bg.setColor(0xDD1E293B);
                    bg.setStroke(dp(1), node.checked ? 0xFF2DD4BF : 0x6638BDF8);
                }
                bg.setCornerRadius(dp(8));
                btn.setBackground(bg);

                btn.setOnClickListener(v -> {
                    if (isInput) {
                        selectedInputNodeId = node.id;
                        secretInput.requestFocus();
                    }
                    if (callback != null) {
                        callback.onNodeClick(node, snap);
                    }
                });
                FrameLayout.LayoutParams lpNode = new FrameLayout.LayoutParams(nw, nh);
                lpNode.leftMargin = l;
                lpNode.topMargin = t;
                proportionalCanvas.addView(btn, lpNode);
            } else if (!node.text.isEmpty() || !node.roleDesc.isEmpty()) {
                TextView tv = new TextView(getContext());
                tv.setText(!node.text.isEmpty() ? node.text : node.roleDesc);
                tv.setTextColor(0xFFCBD5E1);
                tv.setTextSize(11.5f);
                tv.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
                tv.setMaxLines(3);
                tv.setEllipsize(TextUtils.TruncateAt.END);
                FrameLayout.LayoutParams lpNode = new FrameLayout.LayoutParams(nw, nh);
                lpNode.leftMargin = l;
                lpNode.topMargin = t;
                proportionalCanvas.addView(tv, lpNode);
            }
        }
    }

    private void dispatchSecretViaAgent() {
        String val = secretInput.getText() != null ? secretInput.getText().toString() : "";
        if (val.isEmpty()) return;
        secretInput.setText("");
        if (callback != null) {
            callback.onSubmitSecretViaAgent(selectedInputNodeId, val, true);
        }
    }

    private void dispatchSecretViaHardwareKeys() {
        String val = secretInput.getText() != null ? secretInput.getText().toString() : "";
        if (val.isEmpty()) return;
        secretInput.setText("");
        if (callback != null) {
            callback.onSubmitSecretViaHardwareKeys(val + "\n");
        }
    }

    private ImageButton makeSmallIconButton(int drawableRes, int tint, OnClickListener click) {
        ImageButton btn = new ImageButton(getContext());
        btn.setImageDrawable(UiIcons.getTinted(getContext(), drawableRes, 18, tint));
        btn.setBackgroundColor(Color.TRANSPARENT);
        btn.setPadding(dp(8), dp(6), dp(8), dp(6));
        btn.setOnClickListener(click);
        return btn;
    }

    private Button makeChip(String label, int iconRes, int bgColor, OnClickListener click) {
        Button b = new Button(getContext());
        b.setText(label);
        b.setAllCaps(false);
        b.setTextColor(Color.WHITE);
        b.setTextSize(12);
        b.setMinHeight(0);
        b.setMinimumHeight(0);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setPadding(dp(10), dp(6), dp(10), dp(6));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(bgColor);
        bg.setCornerRadius(dp(9));
        b.setBackground(bg);
        if (iconRes != 0) {
            UiIcons.applyStartIcon(b, iconRes, 14, Color.WHITE);
        }
        LayoutParams lp = new LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = dp(6);
        b.setLayoutParams(lp);
        b.setOnClickListener(click);
        return b;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
