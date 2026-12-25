package local.mike.pixel3controller;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.GapA2aCore;
import local.mike.pixel3controller.core.GapHttpClient;

/**
 * Android AI Agent (A2A / GAP) Dashboard supporting all 3 modes:
 * 1) Standalone On-Device (no PC or server needed)
 * 2) Direct Wi-Fi/LAN connection to GAP Supergraph (:8080)
 * 3) Optional PC Gateway mode (:5577)
 * Zero emojis — uses crisp vector SVG drawables from UiIcons.
 */
public final class AiAgentDashboardController {
    private static final int BG_CARD = 0xFF1A1E29;
    private static final int BG_SUBCARD = 0xFF141822;
    private static final int BG_CONSOLE = 0xFF0A0D12;
    private static final int ACCENT_BLUE = 0xFF3B82F6;
    private static final int ACCENT_GREEN = 0xFF10B981;
    private static final int ACCENT_AMBER = 0xFFF59E0B;
    private static final int ACCENT_RED = 0xFFEF4444;
    private static final int ACCENT_SLATE = 0xFF2B3245;
    private static final int TEXT_PRIMARY = 0xFFF8FAFC;
    private static final int TEXT_SECONDARY = 0xFF94A3B8;

    private static final String[] LLM_IDS = {"disabled", "ollama_local", "ollama_cloud", "litellm", "openrouter", "9router", "openai", "anthropic", "gemini"};
    private static final String[] LLM_LABELS = {"Off (Rule-only)", "Ollama (Local)", "Ollama (Cloud)", "LiteLLM", "OpenRouter", "9Router", "OpenAI", "Anthropic", "Gemini"};
    private static final String[] S1_IDS = {"disabled", "ollama_local", "ollama_cloud"};
    private static final String[] S1_LABELS = {"Off (Baseline)", "Ollama Laya (Local)", "Ollama Laya (Cloud)"};

    private final Activity activity;
    private final DeviceStore store;
    private final WifiNetworkHelper wifiHelper;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ExecutorService pool = Executors.newSingleThreadExecutor();
    private final GapA2aCore.SafetyGuard safetyGuard;
    private final AiAgentPrefs prefs;
    private final GapHttpClient.SocketBinder socketBinder;

    private List<ContinuityPeer.PeerInfo> discoveredPeers = new ArrayList<>();
    private List<GapA2aCore.PendingApproval> pendingApprovals = new ArrayList<>();
    private String pendingSendPrompt = "";
    private boolean busy = false;

    private Button modeOnDeviceBtn;
    private Button modeSupergraphBtn;
    private Button modePcBtn;
    private TextView modeHintLabel;

    private LinearLayout onDeviceCard;
    private LinearLayout remoteGatewayCard;
    private LinearLayout discoveredHostRow;
    private TextView targetDeviceLabel;
    private Button llmPresetBtn;
    private EditText llmEndpointField;
    private EditText llmModelField;
    private EditText llmKeyField;
    private Button s1PresetBtn;
    private EditText s1EndpointField;
    private EditText s1ModelField;

    private TextView gatewayTitleLabel;
    private EditText gatewayUrlField;
    private EditText gatewayTokenField;

    private Button profStrictBtn;
    private Button profStdBtn;
    private Button profAllowBtn;
    private TextView profDescLabel;
    private CheckBox confirmSendCheck;

    private LinearLayout sendCheckpointCard;
    private TextView sendCheckpointText;
    private LinearLayout approvalsCard;
    private LinearLayout approvalsList;

    private EditText promptInput;
    private Button sendBtn;
    private TextView consoleText;

    public AiAgentDashboardController(Activity activity, DeviceStore store, WifiNetworkHelper wifiHelper) {
        this.activity = activity;
        this.store = store;
        this.wifiHelper = wifiHelper;
        this.prefs = AiAgentPrefs.load(activity);
        this.safetyGuard = new GapA2aCore.SafetyGuard(prefs.resolvedSafetyProfile());
        this.socketBinder = sock -> {
            if (wifiHelper != null) {
                wifiHelper.bindSocket(sock);
            }
        };
    }

    public View buildView() {
        LinearLayout root = new LinearLayout(activity);
        root.setOrientation(LinearLayout.VERTICAL);

        // 1. 3-Mode selector card
        LinearLayout modeCard = makeCard();
        TextView hdr = new TextView(activity);
        hdr.setText("Omni-Cute AI Agent (A2A & GraphProtocol)");
        hdr.setTextColor(TEXT_PRIMARY);
        hdr.setTextSize(14);
        hdr.setTypeface(Typeface.DEFAULT_BOLD);
        UiIcons.applyStartIcon(hdr, R.drawable.ic_ui_zap, 15, 0xFF38BDF8);
        modeCard.addView(hdr);

        LinearLayout modeRow = new LinearLayout(activity);
        modeRow.setOrientation(LinearLayout.HORIZONTAL);
        modeRow.setPadding(0, dp(8), 0, dp(6));

        modeOnDeviceBtn = makeSegBtn("Độc lập");
        modeOnDeviceBtn.setOnClickListener(v -> switchMode(GapA2aCore.AgentMode.ON_DEVICE));
        modeSupergraphBtn = makeSegBtn("Supergraph");
        modeSupergraphBtn.setOnClickListener(v -> switchMode(GapA2aCore.AgentMode.SUPERGRAPH_LAN));
        modePcBtn = makeSegBtn("Qua PC");
        modePcBtn.setOnClickListener(v -> switchMode(GapA2aCore.AgentMode.PC_GATEWAY));

        LinearLayout.LayoutParams lpSeg = new LinearLayout.LayoutParams(0, dp(34), 1.0f);
        lpSeg.rightMargin = dp(4);
        modeRow.addView(modeOnDeviceBtn, lpSeg);
        LinearLayout.LayoutParams lpSeg2 = new LinearLayout.LayoutParams(0, dp(34), 1.0f);
        lpSeg2.rightMargin = dp(4);
        modeRow.addView(modeSupergraphBtn, lpSeg2);
        modeRow.addView(modePcBtn, new LinearLayout.LayoutParams(0, dp(34), 1.0f));
        modeCard.addView(modeRow);

        modeHintLabel = new TextView(activity);
        modeHintLabel.setTextColor(TEXT_SECONDARY);
        modeHintLabel.setTextSize(11.5f);
        modeCard.addView(modeHintLabel);
        root.addView(modeCard, cardLp());

        // 2a. On-Device standalone config card
        onDeviceCard = makeCard();
        LinearLayout targetRow = new LinearLayout(activity);
        targetRow.setOrientation(LinearLayout.HORIZONTAL);
        targetRow.setGravity(Gravity.CENTER_VERTICAL);
        targetDeviceLabel = new TextView(activity);
        targetDeviceLabel.setTextColor(TEXT_PRIMARY);
        targetDeviceLabel.setTextSize(12);
        targetRow.addView(targetDeviceLabel, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));
        Button pickDevBtn = makeActionBtn("Chọn máy đích", R.drawable.ic_ui_smartphone, ACCENT_SLATE);
        pickDevBtn.setOnClickListener(v -> showTargetDevicePicker());
        targetRow.addView(pickDevBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(32)));
        onDeviceCard.addView(targetRow);

        LinearLayout llmHdr = new LinearLayout(activity);
        llmHdr.setOrientation(LinearLayout.HORIZONTAL);
        llmHdr.setGravity(Gravity.CENTER_VERTICAL);
        llmHdr.setPadding(0, dp(8), 0, dp(4));
        llmPresetBtn = makeActionBtn("LLM", R.drawable.ic_ui_sliders, ACCENT_SLATE);
        llmPresetBtn.setOnClickListener(v -> showLlmPicker());
        llmHdr.addView(llmPresetBtn, new LinearLayout.LayoutParams(0, dp(32), 1.0f));
        Button testLlmBtn = makeActionBtn("Test LLM", R.drawable.ic_ui_activity, ACCENT_BLUE);
        testLlmBtn.setOnClickListener(v -> runTestLlm());
        LinearLayout.LayoutParams lpT = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(32));
        lpT.leftMargin = dp(6);
        llmHdr.addView(testLlmBtn, lpT);
        onDeviceCard.addView(llmHdr);

        llmEndpointField = makeField("Endpoint (vd http://192.168.1.189:11434)", prefs.llmEndpoint, false);
        llmModelField = makeField("Model (vd gemma4:31b-cloud)", prefs.llmModel, false);
        llmKeyField = makeField("API Key (tùy chọn, không log)", prefs.llmApiKey, true);
        onDeviceCard.addView(llmEndpointField, fieldLp());
        onDeviceCard.addView(llmModelField, fieldLp());
        onDeviceCard.addView(llmKeyField, fieldLp());

        LinearLayout s1Hdr = new LinearLayout(activity);
        s1Hdr.setOrientation(LinearLayout.HORIZONTAL);
        s1Hdr.setGravity(Gravity.CENTER_VERTICAL);
        s1Hdr.setPadding(0, dp(6), 0, dp(4));
        s1PresetBtn = makeActionBtn("S1", R.drawable.ic_ui_shield, ACCENT_SLATE);
        s1PresetBtn.setOnClickListener(v -> showS1Picker());
        s1Hdr.addView(s1PresetBtn, new LinearLayout.LayoutParams(0, dp(32), 1.0f));
        Button testS1Btn = makeActionBtn("Test S1", R.drawable.ic_ui_check, ACCENT_GREEN);
        testS1Btn.setOnClickListener(v -> runTestS1());
        LinearLayout.LayoutParams lpS1 = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(32));
        lpS1.leftMargin = dp(6);
        s1Hdr.addView(testS1Btn, lpS1);
        onDeviceCard.addView(s1Hdr);

        s1EndpointField = makeField("S1 Endpoint (vd http://192.168.1.189:11434)", prefs.s1Endpoint, false);
        s1ModelField = makeField("S1 Model (vd laya:322m-multilingual-bf16)", prefs.s1Model, false);
        onDeviceCard.addView(s1EndpointField, fieldLp());
        onDeviceCard.addView(s1ModelField, fieldLp());
        root.addView(onDeviceCard, cardLp());

        // 2b. Remote Supergraph / PC Gateway card
        remoteGatewayCard = makeCard();
        gatewayTitleLabel = new TextView(activity);
        gatewayTitleLabel.setTextColor(TEXT_PRIMARY);
        gatewayTitleLabel.setTextSize(12.5f);
        gatewayTitleLabel.setTypeface(Typeface.DEFAULT_BOLD);
        remoteGatewayCard.addView(gatewayTitleLabel);

        gatewayUrlField = makeField("http://192.168.1.189:8080", prefs.supergraphUrl, false);
        gatewayTokenField = makeField("Bearer Token (tùy chọn, không hiển thị)", prefs.supergraphToken, true);
        remoteGatewayCard.addView(gatewayUrlField, fieldLp());
        remoteGatewayCard.addView(gatewayTokenField, fieldLp());

        discoveredHostRow = new LinearLayout(activity);
        discoveredHostRow.setOrientation(LinearLayout.HORIZONTAL);
        discoveredHostRow.setPadding(0, dp(2), 0, dp(4));
        remoteGatewayCard.addView(discoveredHostRow);

        LinearLayout remoteBtns = new LinearLayout(activity);
        remoteBtns.setOrientation(LinearLayout.HORIZONTAL);
        Button cardBtn = makeActionBtn("Agent Card", R.drawable.ic_ui_info, ACCENT_SLATE);
        cardBtn.setOnClickListener(v -> runFetchAgentCard());
        Button subBtn = makeActionBtn("Subgraphs", R.drawable.ic_ui_globe, ACCENT_SLATE);
        subBtn.setOnClickListener(v -> runQuerySubgraphs());
        Button apprBtn = makeActionBtn("Approvals", R.drawable.ic_ui_shield, ACCENT_SLATE);
        apprBtn.setOnClickListener(v -> runRefreshApprovals());
        LinearLayout.LayoutParams lpRb = new LinearLayout.LayoutParams(0, dp(32), 1.0f);
        lpRb.rightMargin = dp(4);
        remoteBtns.addView(cardBtn, lpRb);
        LinearLayout.LayoutParams lpRb2 = new LinearLayout.LayoutParams(0, dp(32), 1.0f);
        lpRb2.rightMargin = dp(4);
        remoteBtns.addView(subBtn, lpRb2);
        remoteBtns.addView(apprBtn, new LinearLayout.LayoutParams(0, dp(32), 1.0f));
        remoteGatewayCard.addView(remoteBtns);
        root.addView(remoteGatewayCard, cardLp());

        // 3. Safety Profile card
        LinearLayout secCard = makeCard();
        TextView secHdr = new TextView(activity);
        secHdr.setText("Cedar Safety Profile");
        secHdr.setTextColor(TEXT_PRIMARY);
        secHdr.setTextSize(12.5f);
        secHdr.setTypeface(Typeface.DEFAULT_BOLD);
        UiIcons.applyStartIcon(secHdr, R.drawable.ic_ui_shield, 14, 0xFF38BDF8);
        secCard.addView(secHdr);

        LinearLayout profRow = new LinearLayout(activity);
        profRow.setOrientation(LinearLayout.HORIZONTAL);
        profRow.setPadding(0, dp(6), 0, dp(4));
        profStrictBtn = makeSegBtn("Strict");
        profStrictBtn.setOnClickListener(v -> setProfile(GapA2aCore.SafetyProfile.STRICT));
        profStdBtn = makeSegBtn("Standard");
        profStdBtn.setOnClickListener(v -> setProfile(GapA2aCore.SafetyProfile.STANDARD));
        profAllowBtn = makeSegBtn("AllowSecure");
        profAllowBtn.setOnClickListener(v -> setProfile(GapA2aCore.SafetyProfile.ALLOW_SECURE));
        profRow.addView(profStrictBtn, lpSeg);
        profRow.addView(profStdBtn, lpSeg2);
        profRow.addView(profAllowBtn, new LinearLayout.LayoutParams(0, dp(32), 1.0f));
        secCard.addView(profRow);

        profDescLabel = new TextView(activity);
        profDescLabel.setTextSize(11.5f);
        secCard.addView(profDescLabel);

        confirmSendCheck = new CheckBox(activity);
        confirmSendCheck.setText("Xác nhận trước khi gửi (Send/Gửi checkpoint)");
        confirmSendCheck.setTextColor(TEXT_PRIMARY);
        confirmSendCheck.setTextSize(12);
        confirmSendCheck.setChecked(prefs.confirmExternalSend);
        confirmSendCheck.setOnCheckedChangeListener((b, chk) -> {
            prefs.confirmExternalSend = chk;
            prefs.save(activity);
        });
        secCard.addView(confirmSendCheck);
        root.addView(secCard, cardLp());

        // 4. Send Confirmation Checkpoint banner (hidden unless paused)
        sendCheckpointCard = makeCard();
        GradientDrawable cpBg = new GradientDrawable();
        cpBg.setColor(0x22F59E0B);
        cpBg.setCornerRadius(dp(10));
        cpBg.setStroke(dp(1), ACCENT_AMBER);
        sendCheckpointCard.setBackground(cpBg);
        sendCheckpointCard.setVisibility(View.GONE);
        sendCheckpointText = new TextView(activity);
        sendCheckpointText.setTextColor(TEXT_PRIMARY);
        sendCheckpointText.setTextSize(12);
        sendCheckpointCard.addView(sendCheckpointText);
        LinearLayout cpBtns = new LinearLayout(activity);
        cpBtns.setOrientation(LinearLayout.HORIZONTAL);
        cpBtns.setPadding(0, dp(6), 0, 0);
        Button okSendBtn = makeActionBtn("Xác nhận gửi", R.drawable.ic_ui_check, ACCENT_GREEN);
        okSendBtn.setOnClickListener(v -> {
            String p = pendingSendPrompt;
            pendingSendPrompt = "";
            sendCheckpointCard.setVisibility(View.GONE);
            if (!p.isEmpty()) submitPrompt(p, false);
        });
        Button cancelSendBtn = makeActionBtn("Hủy", R.drawable.ic_ui_x, ACCENT_RED);
        cancelSendBtn.setOnClickListener(v -> {
            pendingSendPrompt = "";
            sendCheckpointCard.setVisibility(View.GONE);
            appendLog("Checkpoint Cancelled", "{\"status\":\"cancelled\"}");
        });
        LinearLayout.LayoutParams lpCp = new LinearLayout.LayoutParams(0, dp(34), 1.0f);
        lpCp.rightMargin = dp(6);
        cpBtns.addView(okSendBtn, lpCp);
        cpBtns.addView(cancelSendBtn, new LinearLayout.LayoutParams(0, dp(34), 1.0f));
        sendCheckpointCard.addView(cpBtns);
        root.addView(sendCheckpointCard, cardLp());

        // 5. Pending Approvals banner
        approvalsCard = makeCard();
        approvalsCard.setVisibility(View.GONE);
        approvalsList = new LinearLayout(activity);
        approvalsList.setOrientation(LinearLayout.VERTICAL);
        approvalsCard.addView(approvalsList);
        root.addView(approvalsCard, cardLp());

        // 6. Prompt / GraphQL Input + Quick Chips
        LinearLayout promptCard = makeCard();
        promptInput = makeField("Nhập lệnh Vi/En hoặc GraphQL ({ devices { serial } })...", "", false);
        promptCard.addView(promptInput, fieldLp());

        LinearLayout sendRow = new LinearLayout(activity);
        sendRow.setOrientation(LinearLayout.HORIZONTAL);
        sendBtn = makeActionBtn("Gửi A2A", R.drawable.ic_ui_rocket, ACCENT_BLUE);
        sendBtn.setOnClickListener(v -> {
            String txt = promptInput.getText().toString().trim();
            if (!txt.isEmpty()) {
                submitPrompt(txt, prefs.confirmExternalSend);
            }
        });
        sendRow.addView(sendBtn, new LinearLayout.LayoutParams(0, dp(38), 1.0f));
        promptCard.addView(sendRow);

        LinearLayout chipsRow = new LinearLayout(activity);
        chipsRow.setOrientation(LinearLayout.HORIZONTAL);
        chipsRow.setPadding(0, dp(6), 0, 0);
        String[] chipLbls = {"Pin", "Màn hình", "Settings", "Subgraphs"};
        String[] chipCmds = {"kiểm tra pin", "đọc màn hình", "mở com.android.settings", "{ __metaGraph { branches { id operationCount } } }"};
        for (int i = 0; i < chipLbls.length; i++) {
            final String cmd = chipCmds[i];
            Button c = makeSegBtn(chipLbls[i]);
            c.setOnClickListener(v -> {
                promptInput.setText(cmd);
                submitPrompt(cmd, prefs.confirmExternalSend);
            });
            LinearLayout.LayoutParams lpC = new LinearLayout.LayoutParams(0, dp(30), 1.0f);
            if (i < chipLbls.length - 1) lpC.rightMargin = dp(4);
            chipsRow.addView(c, lpC);
        }
        promptCard.addView(chipsRow);
        root.addView(promptCard, cardLp());

        // 7. JSON & Audit Console
        LinearLayout conCard = makeCard();
        LinearLayout conTop = new LinearLayout(activity);
        conTop.setOrientation(LinearLayout.HORIZONTAL);
        conTop.setGravity(Gravity.CENTER_VERTICAL);
        TextView conTitle = new TextView(activity);
        conTitle.setText("Live JSON, LLM & Audit Log");
        conTitle.setTextColor(TEXT_PRIMARY);
        conTitle.setTextSize(12);
        conTitle.setTypeface(Typeface.DEFAULT_BOLD);
        conTop.addView(conTitle, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));
        Button copyBtn = makeActionBtn("Copy", R.drawable.ic_ui_clipboard, ACCENT_SLATE);
        copyBtn.setOnClickListener(v -> {
            ClipboardManager cm = activity.getSystemService(ClipboardManager.class);
            if (cm != null) {
                cm.setPrimaryClip(ClipData.newPlainText("omni-ai-log", consoleText.getText()));
                Toast.makeText(activity, "Đã copy log.", Toast.LENGTH_SHORT).show();
            }
        });
        Button clearBtn = makeActionBtn("Clear", R.drawable.ic_ui_trash_2, ACCENT_SLATE);
        clearBtn.setOnClickListener(v -> consoleText.setText(""));
        LinearLayout.LayoutParams lpCl = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(28));
        lpCl.leftMargin = dp(5);
        conTop.addView(copyBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(28)));
        conTop.addView(clearBtn, lpCl);
        conCard.addView(conTop);

        consoleText = new TextView(activity);
        consoleText.setBackgroundColor(BG_CONSOLE);
        consoleText.setTextColor(0xFFDBEAFE);
        consoleText.setTextSize(11);
        consoleText.setTypeface(Typeface.MONOSPACE);
        consoleText.setPadding(dp(8), dp(8), dp(8), dp(8));
        consoleText.setMinLines(8);
        consoleText.setTextIsSelectable(true);
        LinearLayout.LayoutParams lpCon = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpCon.topMargin = dp(6);
        conCard.addView(consoleText, lpCon);
        root.addView(conCard, cardLp());

        refreshUi();
        appendLog("AI Agent Ready", "{\"modes\":[\"on_device\",\"supergraph_lan\",\"pc_gateway\"],\"serverRequired\":false}");
        return root;
    }

    public void updateDiscoveredPeers(List<ContinuityPeer.PeerInfo> peers) {
        this.discoveredPeers = (peers != null) ? new ArrayList<>(peers) : new ArrayList<>();
        mainHandler.post(this::rebuildDiscoveredHostChips);
    }

    public void onDestroy() {
        persistFields();
        pool.shutdownNow();
    }

    private void switchMode(GapA2aCore.AgentMode next) {
        persistFields();
        prefs.mode = next.id;
        prefs.save(activity);
        refreshUi();
    }

    private void setProfile(GapA2aCore.SafetyProfile prof) {
        prefs.safetyProfile = prof.id;
        safetyGuard.setProfile(prof);
        prefs.save(activity);
        refreshUi();
        appendLog("Safety Profile -> " + prof.id, "{\"rule\":" + GapA2aCore.quote(prof.summary) + "}");
    }

    private void persistFields() {
        if (llmEndpointField != null) prefs.llmEndpoint = llmEndpointField.getText().toString().trim();
        if (llmModelField != null) prefs.llmModel = llmModelField.getText().toString().trim();
        if (llmKeyField != null) prefs.llmApiKey = llmKeyField.getText().toString().trim();
        if (s1EndpointField != null) prefs.s1Endpoint = s1EndpointField.getText().toString().trim();
        if (s1ModelField != null) prefs.s1Model = s1ModelField.getText().toString().trim();
        if (gatewayUrlField != null && gatewayTokenField != null) {
            String url = gatewayUrlField.getText().toString().trim();
            String tok = gatewayTokenField.getText().toString().trim();
            if (prefs.resolvedMode() == GapA2aCore.AgentMode.SUPERGRAPH_LAN) {
                prefs.supergraphUrl = url;
                prefs.supergraphToken = tok;
            } else if (prefs.resolvedMode() == GapA2aCore.AgentMode.PC_GATEWAY) {
                prefs.pcGatewayUrl = url;
                prefs.supergraphToken = tok;
            }
        }
        prefs.save(activity);
    }

    private void refreshUi() {
        GapA2aCore.AgentMode m = prefs.resolvedMode();
        styleSeg(modeOnDeviceBtn, m == GapA2aCore.AgentMode.ON_DEVICE, ACCENT_BLUE);
        styleSeg(modeSupergraphBtn, m == GapA2aCore.AgentMode.SUPERGRAPH_LAN, ACCENT_GREEN);
        styleSeg(modePcBtn, m == GapA2aCore.AgentMode.PC_GATEWAY, ACCENT_AMBER);

        if (m == GapA2aCore.AgentMode.ON_DEVICE) {
            modeHintLabel.setText("Chạy độc lập 100% trên Android — không cần PC hay server. Điều khiển máy này (Accessibility) hoặc máy khác qua Wi-Fi ADB.");
            onDeviceCard.setVisibility(View.VISIBLE);
            remoteGatewayCard.setVisibility(View.GONE);
        } else if (m == GapA2aCore.AgentMode.SUPERGRAPH_LAN) {
            modeHintLabel.setText("Kết nối thẳng tới GAP Supergraph qua Wi-Fi/LAN (:8080). Tự fallback mutation runCuaGoal nếu không có /a2a.");
            onDeviceCard.setVisibility(View.GONE);
            remoteGatewayCard.setVisibility(View.VISIBLE);
            gatewayTitleLabel.setText("GAP Supergraph Endpoint (Wi-Fi/LAN)");
            gatewayUrlField.setText(prefs.supergraphUrl);
            gatewayTokenField.setText(prefs.supergraphToken);
        } else {
            modeHintLabel.setText("Chế độ tuỳ chọn: nối qua máy tính đang chạy Omni-Cute Desktop (:5577).");
            onDeviceCard.setVisibility(View.GONE);
            remoteGatewayCard.setVisibility(View.VISIBLE);
            gatewayTitleLabel.setText("PC Omni-Cute Gateway (Tuỳ chọn)");
            gatewayUrlField.setText(prefs.pcGatewayUrl);
            gatewayTokenField.setText(prefs.supergraphToken);
        }

        targetDeviceLabel.setText("Máy đích: " + ("local".equalsIgnoreCase(prefs.targetDevice) ? "Thiết bị này (Local)" : prefs.targetDevice));
        llmPresetBtn.setText("LLM: " + labelFor(LLM_IDS, LLM_LABELS, prefs.llmProvider));
        s1PresetBtn.setText("S1: " + labelFor(S1_IDS, S1_LABELS, prefs.s1Provider));

        GapA2aCore.SafetyProfile prof = prefs.resolvedSafetyProfile();
        styleSeg(profStrictBtn, prof == GapA2aCore.SafetyProfile.STRICT, ACCENT_AMBER);
        styleSeg(profStdBtn, prof == GapA2aCore.SafetyProfile.STANDARD, ACCENT_BLUE);
        styleSeg(profAllowBtn, prof == GapA2aCore.SafetyProfile.ALLOW_SECURE, ACCENT_GREEN);
        profDescLabel.setText(prof.summary);
        profDescLabel.setTextColor(prof == GapA2aCore.SafetyProfile.STRICT ? ACCENT_AMBER : (prof == GapA2aCore.SafetyProfile.ALLOW_SECURE ? ACCENT_GREEN : 0xFF38BDF8));
        rebuildDiscoveredHostChips();
    }

    private void rebuildDiscoveredHostChips() {
        if (discoveredHostRow == null) return;
        discoveredHostRow.removeAllViews();
        int port = (prefs.resolvedMode() == GapA2aCore.AgentMode.SUPERGRAPH_LAN) ? 8080 : 5577;
        int added = 0;
        for (ContinuityPeer.PeerInfo p : discoveredPeers) {
            if (p.ip == null || p.ip.isEmpty() || p.isAgent()) continue;
            final String candidate = "http://" + p.ip + ":" + port;
            Button chip = makeSegBtn(p.name + " :" + port);
            chip.setOnClickListener(v -> {
                gatewayUrlField.setText(candidate);
                persistFields();
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(28));
            lp.rightMargin = dp(5);
            discoveredHostRow.addView(chip, lp);
            added++;
            if (added >= 3) break;
        }
        discoveredHostRow.setVisibility(added > 0 ? View.VISIBLE : View.GONE);
    }

    private void showTargetDevicePicker() {
        List<String> labels = new ArrayList<>();
        List<String> values = new ArrayList<>();
        labels.add("Thiết bị này (Local Accessibility)");
        values.add("local");
        for (DeviceStore.SavedDevice d : store.loadDevices()) {
            if (d.ip != null && !d.ip.isEmpty() && !DeviceStore.isSyntheticAgentIp(d.ip)) {
                labels.add(d.name + " (" + d.ip + ":" + d.port + ")");
                values.add(d.ip + ":" + d.port);
            }
        }
        new AlertDialog.Builder(activity)
                .setTitle("Chọn thiết bị đích (On-Device)")
                .setItems(labels.toArray(new String[0]), (dlg, which) -> {
                    prefs.targetDevice = values.get(which);
                    prefs.save(activity);
                    refreshUi();
                })
                .show();
    }

    private void showLlmPicker() {
        new AlertDialog.Builder(activity)
                .setTitle("Chọn LLM Planner (S2)")
                .setItems(LLM_LABELS, (dlg, which) -> {
                    prefs.llmProvider = LLM_IDS[which];
                    prefs.save(activity);
                    refreshUi();
                })
                .show();
    }

    private void showS1Picker() {
        new AlertDialog.Builder(activity)
                .setTitle("Chọn Decision Model (S1)")
                .setItems(S1_LABELS, (dlg, which) -> {
                    prefs.s1Provider = S1_IDS[which];
                    prefs.save(activity);
                    refreshUi();
                })
                .show();
    }

    private void submitPrompt(String prompt, boolean confirmExternalSend) {
        if (busy) return;
        persistFields();
        setBusy(true);
        GapA2aCore.AgentMode mode = prefs.resolvedMode();
        GapA2aCore.SafetyProfile prof = prefs.resolvedSafetyProfile();
        boolean isGql = GapA2aCore.looksLikeGraphQL(prompt);

        pool.execute(() -> {
            if (mode == GapA2aCore.AgentMode.ON_DEVICE && !isGql) {
                runOnDeviceGoal(prompt, prof, confirmExternalSend);
            } else {
                String baseUrl = (mode == GapA2aCore.AgentMode.PC_GATEWAY) ? prefs.pcGatewayUrl : prefs.supergraphUrl;
                String tok = prefs.supergraphToken;
                GapHttpClient.HttpResponse resp;
                String title;
                if (isGql) {
                    resp = GapHttpClient.executeGraphQL(baseUrl, prompt, null, tok, prof, socketBinder);
                    title = "POST /graphql (" + mode.id + ") -> HTTP " + resp.statusCode;
                } else {
                    boolean fallback = (mode == GapA2aCore.AgentMode.SUPERGRAPH_LAN);
                    resp = GapHttpClient.sendA2aPrompt(baseUrl, prompt, prof, null, tok, confirmExternalSend, fallback, socketBinder);
                    title = "A2A (" + mode.id + ") -> HTTP " + resp.statusCode;
                }
                String out = resp.error.isEmpty() ? resp.body : ("{\"error\":" + GapA2aCore.quote(resp.error) + "}");
                List<GapA2aCore.PendingApproval> parsed = resp.error.isEmpty() ? GapA2aCore.extractPendingApprovals(resp.body) : new ArrayList<>();
                mainHandler.post(() -> {
                    setBusy(false);
                    appendLog(title, out);
                    if (!parsed.isEmpty()) {
                        pendingApprovals = parsed;
                        rebuildApprovalsUi();
                    }
                    if (resp.isOk() && resp.body.contains("\"pausedForConfirmation\":true")) {
                        String draft = GapA2aCore.extractJsonString(resp.body, "draftText");
                        String reason = GapA2aCore.extractJsonString(resp.body, "reason");
                        showSendCheckpoint(prompt, reason, draft);
                    }
                });
            }
        });
    }

    private void runOnDeviceGoal(String prompt, GapA2aCore.SafetyProfile prof, boolean confirmExternalSend) {
        AndroidDeviceAgentBridge bridge = new AndroidDeviceAgentBridge(activity, wifiHelper, prefs.targetDevice);
        safetyGuard.setProfile(prof);
        List<GapA2aCore.PlanStep> plan = GapA2aCore.planDeterministic(prompt);
        String plannerMode = "deterministic";
        if (plan.isEmpty() && !"disabled".equals(GapHttpClient.canonicalProvider(prefs.llmProvider))) {
            String screenSummary = "";
            try {
                screenSummary = bridge.getScreenTree().compactSummary(24);
            } catch (Throwable ignored) {}
            GapHttpClient.HttpResponse llmResp = GapHttpClient.callLlmPlanner(
                    prefs.llmProvider, prefs.llmEndpoint, prefs.llmModel, prefs.llmApiKey,
                    prompt, screenSummary, socketBinder
            );
            if (llmResp.isOk()) {
                String text = GapHttpClient.extractLlmText(prefs.llmProvider, llmResp.body);
                plan = GapA2aCore.parseLlmPlanJson(text);
                plannerMode = "llm:" + prefs.llmProvider;
            } else {
                String err = llmResp.error.isEmpty() ? ("HTTP " + llmResp.statusCode) : llmResp.error;
                mainHandler.post(() -> {
                    setBusy(false);
                    appendLog("On-Device LLM Error", "{\"error\":" + GapA2aCore.quote(err) + "}");
                });
                return;
            }
        }

        GapA2aCore.GoalResult res = GapA2aCore.executePlan(
                "android-local-" + System.currentTimeMillis(),
                plannerMode,
                plan,
                bridge,
                safetyGuard,
                confirmExternalSend,
                false,
                ""
        );
        mainHandler.post(() -> {
            setBusy(false);
            appendLog("On-Device A2A -> " + res.state, res.toJson());
            if (res.pausedForConfirmation && res.checkpoint != null) {
                showSendCheckpoint(prompt, res.checkpoint.reason, res.checkpoint.draftText);
            }
        });
    }

    private void showSendCheckpoint(String originalPrompt, String reason, String draft) {
        pendingSendPrompt = originalPrompt;
        String msg = reason + (draft != null && !draft.isEmpty() ? ("\nNội dung: \"" + draft + "\"") : "");
        sendCheckpointText.setText(msg);
        sendCheckpointCard.setVisibility(View.VISIBLE);
    }

    private void rebuildApprovalsUi() {
        approvalsList.removeAllViews();
        if (pendingApprovals.isEmpty()) {
            approvalsCard.setVisibility(View.GONE);
            return;
        }
        approvalsCard.setVisibility(View.VISIBLE);
        TextView hdr = new TextView(activity);
        hdr.setText("ApprovalGate (" + pendingApprovals.size() + " đang chờ duyệt)");
        hdr.setTextColor(ACCENT_AMBER);
        hdr.setTextSize(12);
        hdr.setTypeface(Typeface.DEFAULT_BOLD);
        approvalsList.addView(hdr);

        for (GapA2aCore.PendingApproval item : pendingApprovals) {
            LinearLayout row = new LinearLayout(activity);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(0, dp(4), 0, 0);
            TextView lbl = new TextView(activity);
            lbl.setText("[" + item.sideEffect + "] " + item.action);
            lbl.setTextColor(TEXT_PRIMARY);
            lbl.setTextSize(11.5f);
            row.addView(lbl, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

            Button okBtn = makeActionBtn("Duyệt", R.drawable.ic_ui_check, ACCENT_GREEN);
            okBtn.setOnClickListener(v -> decideApproval(item, true));
            Button denyBtn = makeActionBtn("Từ chối", R.drawable.ic_ui_x, ACCENT_RED);
            denyBtn.setOnClickListener(v -> decideApproval(item, false));
            LinearLayout.LayoutParams lpD = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(28));
            lpD.leftMargin = dp(4);
            row.addView(okBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(28)));
            row.addView(denyBtn, lpD);
            approvalsList.addView(row);
        }
    }

    private void decideApproval(GapA2aCore.PendingApproval item, boolean approve) {
        persistFields();
        setBusy(true);
        String baseUrl = (prefs.resolvedMode() == GapA2aCore.AgentMode.PC_GATEWAY) ? prefs.pcGatewayUrl : prefs.supergraphUrl;
        String tok = prefs.supergraphToken;
        GapA2aCore.SafetyProfile prof = prefs.resolvedSafetyProfile();
        pool.execute(() -> {
            GapHttpClient.HttpResponse r = GapHttpClient.decideApproval(baseUrl, item.taskId, item.approvalId, approve, "Android operator", tok, prof, socketBinder);
            mainHandler.post(() -> {
                setBusy(false);
                appendLog("decideApproval " + (approve ? "APPROVE" : "DENY"), r.error.isEmpty() ? r.body : r.error);
                runRefreshApprovals();
            });
        });
    }

    private void runFetchAgentCard() {
        persistFields();
        setBusy(true);
        String baseUrl = (prefs.resolvedMode() == GapA2aCore.AgentMode.PC_GATEWAY) ? prefs.pcGatewayUrl : prefs.supergraphUrl;
        String tok = prefs.supergraphToken;
        pool.execute(() -> {
            GapHttpClient.HttpResponse r = GapHttpClient.fetchAgentCard(baseUrl, tok, socketBinder);
            mainHandler.post(() -> {
                setBusy(false);
                appendLog("Agent Card -> HTTP " + r.statusCode, r.error.isEmpty() ? r.body : r.error);
            });
        });
    }

    private void runQuerySubgraphs() {
        submitPrompt("{ __metaGraph { generation branches { id status operationCount readOnlyCount mutatingCount } } }", true);
    }

    private void runRefreshApprovals() {
        persistFields();
        setBusy(true);
        String baseUrl = (prefs.resolvedMode() == GapA2aCore.AgentMode.PC_GATEWAY) ? prefs.pcGatewayUrl : prefs.supergraphUrl;
        String tok = prefs.supergraphToken;
        GapA2aCore.SafetyProfile prof = prefs.resolvedSafetyProfile();
        pool.execute(() -> {
            GapHttpClient.HttpResponse r = GapHttpClient.fetchPendingApprovals(baseUrl, tok, prof, socketBinder);
            List<GapA2aCore.PendingApproval> parsed = r.error.isEmpty() ? GapA2aCore.extractPendingApprovals(r.body) : new ArrayList<>();
            mainHandler.post(() -> {
                setBusy(false);
                pendingApprovals = parsed;
                rebuildApprovalsUi();
                appendLog("Approvals (" + parsed.size() + ")", r.error.isEmpty() ? r.body : r.error);
            });
        });
    }

    private void runTestLlm() {
        persistFields();
        setBusy(true);
        pool.execute(() -> {
            GapHttpClient.HttpResponse r = GapHttpClient.testLlmConnection(prefs.llmProvider, prefs.llmEndpoint, prefs.llmModel, prefs.llmApiKey, socketBinder);
            mainHandler.post(() -> {
                setBusy(false);
                appendLog("Test LLM -> HTTP " + r.statusCode, r.error.isEmpty() ? r.body : r.error);
            });
        });
    }

    private void runTestS1() {
        persistFields();
        setBusy(true);
        pool.execute(() -> {
            GapHttpClient.HttpResponse r = GapHttpClient.testS1Connection(prefs.s1Provider, prefs.s1Endpoint, prefs.s1Model, prefs.s1ApiKey, socketBinder);
            mainHandler.post(() -> {
                setBusy(false);
                appendLog("Test S1 -> HTTP " + r.statusCode, r.error.isEmpty() ? r.body : r.error);
            });
        });
    }

    private void setBusy(boolean b) {
        busy = b;
        if (sendBtn != null) {
            sendBtn.setEnabled(!b);
            sendBtn.setText(b ? "Đang xử lý..." : "Gửi A2A");
        }
    }

    private void appendLog(String title, String body) {
        String ts = new SimpleDateFormat("HH:mm:ss", Locale.US).format(new Date());
        String prev = consoleText.getText().toString();
        String next = "[" + ts + "] " + title + "\n" + body + "\n\n" + prev;
        if (next.length() > 16000) next = next.substring(0, 16000);
        consoleText.setText(next);
    }

    private LinearLayout makeCard() {
        LinearLayout card = new LinearLayout(activity);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(12), dp(10), dp(12), dp(10));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(BG_CARD);
        bg.setCornerRadius(dp(12));
        bg.setStroke(dp(1), 0x22FFFFFF);
        card.setBackground(bg);
        return card;
    }

    private LinearLayout.LayoutParams cardLp() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = dp(10);
        return lp;
    }

    private LinearLayout.LayoutParams fieldLp() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(4);
        lp.bottomMargin = dp(4);
        return lp;
    }

    private EditText makeField(String hint, String value, boolean secret) {
        EditText et = new EditText(activity);
        et.setHint(hint);
        et.setText(GapA2aCore.nonNull(value));
        et.setHintTextColor(TEXT_SECONDARY);
        et.setTextColor(TEXT_PRIMARY);
        et.setTextSize(12);
        et.setSingleLine(true);
        et.setPadding(dp(10), dp(7), dp(10), dp(7));
        if (secret) {
            et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        }
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(BG_SUBCARD);
        bg.setCornerRadius(dp(8));
        bg.setStroke(dp(1), 0x33FFFFFF);
        et.setBackground(bg);
        return et;
    }

    private Button makeSegBtn(String title) {
        Button b = new Button(activity);
        b.setAllCaps(false);
        b.setText(title);
        b.setTextSize(11);
        b.setSingleLine(true);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setPadding(dp(6), 0, dp(6), 0);
        return b;
    }

    private void styleSeg(Button b, boolean selected, int color) {
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(selected ? color : BG_SUBCARD);
        bg.setCornerRadius(dp(8));
        bg.setStroke(dp(1), selected ? color : 0x22FFFFFF);
        b.setBackground(bg);
        b.setTextColor(selected ? TEXT_PRIMARY : TEXT_SECONDARY);
    }

    private Button makeActionBtn(String title, int iconRes, int fill) {
        Button b = new Button(activity);
        b.setAllCaps(false);
        b.setText(title);
        b.setTextColor(TEXT_PRIMARY);
        b.setTextSize(11.5f);
        b.setSingleLine(true);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setPadding(dp(8), 0, dp(8), 0);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(fill);
        bg.setCornerRadius(dp(8));
        b.setBackground(bg);
        UiIcons.applyStartIcon(b, iconRes, 13, TEXT_PRIMARY);
        return b;
    }

    private static String labelFor(String[] ids, String[] labels, String target) {
        String norm = GapHttpClient.canonicalProvider(target);
        for (int i = 0; i < ids.length; i++) {
            if (ids[i].equals(norm) || ids[i].equals(target)) return labels[i];
        }
        return labels[0];
    }

    private int dp(int v) {
        return Math.round(v * activity.getResources().getDisplayMetrics().density);
    }
}
