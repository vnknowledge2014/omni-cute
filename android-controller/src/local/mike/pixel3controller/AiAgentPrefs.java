package local.mike.pixel3controller;

import android.content.Context;
import android.content.SharedPreferences;

import local.mike.pixel3controller.core.GapA2aCore;

/**
 * Stores Android AI Agent configuration (3 modes: ON_DEVICE, SUPERGRAPH_LAN, PC_GATEWAY)
 * inside private app-only SharedPreferences. Never logs secret tokens or API keys.
 */
public final class AiAgentPrefs {
    private static final String PREFS_NAME = "omni_ai_agent_prefs";

    public String mode = GapA2aCore.AgentMode.ON_DEVICE.id;
    public String supergraphUrl = "http://192.168.1.189:8080";
    public String supergraphToken = "";
    public String pcGatewayUrl = "http://192.168.1.189:5577";
    public String targetDevice = "local";
    public String safetyProfile = GapA2aCore.SafetyProfile.STANDARD.id;
    public boolean confirmExternalSend = true;
    public String llmProvider = "disabled";
    public String llmEndpoint = "http://192.168.1.189:11434";
    public String llmModel = "gemma4:31b-cloud";
    public String llmApiKey = "";
    public String s1Provider = "disabled";
    public String s1Endpoint = "http://192.168.1.189:11434";
    public String s1Model = "laya:322m-multilingual-bf16";
    public String s1ApiKey = "";

    public static AiAgentPrefs load(Context ctx) {
        AiAgentPrefs p = new AiAgentPrefs();
        if (ctx == null) return p;
        SharedPreferences sp = ctx.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        p.mode = sp.getString("mode", p.mode);
        p.supergraphUrl = sp.getString("supergraph_url", p.supergraphUrl);
        p.supergraphToken = sp.getString("supergraph_token", p.supergraphToken);
        p.pcGatewayUrl = sp.getString("pc_gateway_url", p.pcGatewayUrl);
        p.targetDevice = sp.getString("target_device", p.targetDevice);
        p.safetyProfile = sp.getString("safety_profile", p.safetyProfile);
        p.confirmExternalSend = sp.getBoolean("confirm_external_send", true);
        p.llmProvider = sp.getString("llm_provider", p.llmProvider);
        p.llmEndpoint = sp.getString("llm_endpoint", p.llmEndpoint);
        p.llmModel = sp.getString("llm_model", p.llmModel);
        p.llmApiKey = sp.getString("llm_api_key", p.llmApiKey);
        p.s1Provider = sp.getString("s1_provider", p.s1Provider);
        p.s1Endpoint = sp.getString("s1_endpoint", p.s1Endpoint);
        p.s1Model = sp.getString("s1_model", p.s1Model);
        p.s1ApiKey = sp.getString("s1_api_key", p.s1ApiKey);
        return p;
    }

    public void save(Context ctx) {
        if (ctx == null) return;
        SharedPreferences sp = ctx.getApplicationContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        sp.edit()
                .putString("mode", GapA2aCore.nonNull(mode))
                .putString("supergraph_url", GapA2aCore.nonNull(supergraphUrl))
                .putString("supergraph_token", GapA2aCore.nonNull(supergraphToken))
                .putString("pc_gateway_url", GapA2aCore.nonNull(pcGatewayUrl))
                .putString("target_device", GapA2aCore.nonNull(targetDevice))
                .putString("safety_profile", GapA2aCore.nonNull(safetyProfile))
                .putBoolean("confirm_external_send", confirmExternalSend)
                .putString("llm_provider", GapA2aCore.nonNull(llmProvider))
                .putString("llm_endpoint", GapA2aCore.nonNull(llmEndpoint))
                .putString("llm_model", GapA2aCore.nonNull(llmModel))
                .putString("llm_api_key", GapA2aCore.nonNull(llmApiKey))
                .putString("s1_provider", GapA2aCore.nonNull(s1Provider))
                .putString("s1_endpoint", GapA2aCore.nonNull(s1Endpoint))
                .putString("s1_model", GapA2aCore.nonNull(s1Model))
                .putString("s1_api_key", GapA2aCore.nonNull(s1ApiKey))
                .apply();
    }

    public GapA2aCore.AgentMode resolvedMode() {
        return GapA2aCore.AgentMode.parse(mode);
    }

    public GapA2aCore.SafetyProfile resolvedSafetyProfile() {
        return GapA2aCore.SafetyProfile.parse(safetyProfile);
    }
}
