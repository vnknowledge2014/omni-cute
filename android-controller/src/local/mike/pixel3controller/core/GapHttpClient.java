package local.mike.pixel3controller.core;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.UUID;

import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/**
 * Pure-Java HTTP/1.1 + TLS client for Android GAP Supergraph (Wi-Fi/LAN), PC Gateway,
 * and direct On-Device LLM/S1 provider calls (zero android.* or org.json.* imports).
 * Supports custom SocketBinder so LAN/Wi-Fi requests bypass active VPN tunnels cleanly.
 */
public final class GapHttpClient {
    private GapHttpClient() {}

    public interface SocketBinder {
        void bind(Socket socket) throws IOException;
    }

    public static final class HttpResponse {
        public final int statusCode;
        public final String body;
        public final String error;

        public HttpResponse(int statusCode, String body, String error) {
            this.statusCode = statusCode;
            this.body = GapA2aCore.nonNull(body);
            this.error = GapA2aCore.nonNull(error);
        }

        public boolean isOk() {
            return error.isEmpty() && statusCode >= 200 && statusCode < 300;
        }
    }

    public static String normalizeBaseUrl(String raw, String defaultUrl) {
        String s = (raw != null) ? raw.trim() : "";
        while (s.endsWith("/")) s = s.substring(0, s.length() - 1);
        if (s.isEmpty()) return defaultUrl;
        if (!s.startsWith("http://") && !s.startsWith("https://")) {
            s = "http://" + s;
        }
        return s;
    }

    public static HttpResponse fetchAgentCard(String baseUrl, String bearerToken, SocketBinder binder) {
        String base = normalizeBaseUrl(baseUrl, "http://127.0.0.1:8080");
        return request("GET", base + "/.well-known/agent-card.json", null, bearerToken, null, null, binder, 6000);
    }

    public static HttpResponse executeGraphQL(
            String baseUrl,
            String query,
            String varsJson,
            String bearerToken,
            GapA2aCore.SafetyProfile profile,
            SocketBinder binder
    ) {
        String base = normalizeBaseUrl(baseUrl, "http://127.0.0.1:8080");
        StringBuilder body = new StringBuilder();
        body.append("{\"query\":").append(GapA2aCore.quote(query));
        if (varsJson != null && !varsJson.trim().isEmpty()) {
            body.append(",\"variables\":").append(varsJson.trim());
        }
        body.append("}");
        return request(
                "POST",
                base + "/graphql",
                body.toString(),
                bearerToken,
                "x-gap-safety-profile",
                (profile != null ? profile.id : "Standard"),
                binder,
                30000
        );
    }

    /**
     * Dispatches an A2A prompt. When talking to a GAP Supergraph that doesn't expose `/a2a` (HTTP 404/405),
     * automatically falls back to `POST /graphql` with `mutation { runCuaGoal(...) }`.
     */
    public static HttpResponse sendA2aPrompt(
            String baseUrl,
            String prompt,
            GapA2aCore.SafetyProfile profile,
            String action,
            String bearerToken,
            boolean confirmExternalSend,
            boolean preferSupergraphFallback,
            SocketBinder binder
    ) {
        String base = normalizeBaseUrl(baseUrl, "http://127.0.0.1:8080");
        String prof = (profile != null) ? profile.id : "Standard";
        StringBuilder meta = new StringBuilder();
        meta.append("{\"safetyProfile\":").append(GapA2aCore.quote(prof))
                .append(",\"client\":\"omni-cute-android-v8\"")
                .append(",\"confirmExternalSend\":").append(confirmExternalSend);
        if (action != null && !action.trim().isEmpty()) {
            meta.append(",\"action\":").append(GapA2aCore.quote(action.trim()));
        }
        meta.append("}");
        String rpc = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"SendMessage\",\"params\":{\"message\":{"
                + "\"messageId\":\"m-android-" + UUID.randomUUID().toString() + "\""
                + ",\"role\":\"ROLE_USER\""
                + ",\"parts\":[{\"text\":" + GapA2aCore.quote(prompt) + "}]"
                + ",\"metadata\":" + meta
                + "}}}";
        HttpResponse resp = request("POST", base + "/a2a", rpc, bearerToken, "a2a-version", "1.0", binder, 60000);
        if (preferSupergraphFallback && (resp.statusCode == 404 || resp.statusCode == 405)) {
            String gql = "mutation { runCuaGoal(prompt: " + GapA2aCore.quote(prompt)
                    + ", confirmExternalSend: " + confirmExternalSend + ") {"
                    + " taskId state ok allowed pausedForConfirmation deviceId safetyProfile plannerMode llmModel s1Router summary stepsExecuted"
                    + " checkpoint { action target packageName draftText reason }"
                    + " } }";
            return executeGraphQL(base, gql, null, bearerToken, profile, binder);
        }
        return resp;
    }

    public static HttpResponse fetchPendingApprovals(String baseUrl, String bearerToken, GapA2aCore.SafetyProfile profile, SocketBinder binder) {
        String q = "{ gap { tasks(filter: { state: [INPUT_REQUIRED] }) { nodes { id state pendingApproval { id action summary sideEffect } } } } }";
        return executeGraphQL(baseUrl, q, null, bearerToken, profile, binder);
    }

    public static HttpResponse decideApproval(
            String baseUrl,
            String taskId,
            String approvalId,
            boolean approve,
            String note,
            String bearerToken,
            GapA2aCore.SafetyProfile profile,
            SocketBinder binder
    ) {
        String q = "mutation DecideApproval($taskId: ID!, $approvalId: ID!, $decision: ApprovalDecision!, $note: String) {"
                + " gap { decideApproval(taskId: $taskId, approvalId: $approvalId, decision: $decision, note: $note) {"
                + " id state pendingApproval { id action summary sideEffect } error { code message } } } }";
        String vars = "{\"taskId\":" + GapA2aCore.quote(taskId)
                + ",\"approvalId\":" + GapA2aCore.quote(approvalId)
                + ",\"decision\":" + GapA2aCore.quote(approve ? "APPROVE" : "DENY")
                + ",\"note\":" + GapA2aCore.quote(GapA2aCore.nonNull(note))
                + "}";
        return executeGraphQL(baseUrl, q, vars, bearerToken, profile, binder);
    }

    public static HttpResponse testLlmConnection(String provider, String endpoint, String model, String apiKey, SocketBinder binder) {
        return callLlmRaw(provider, endpoint, model, apiKey, "Reply with OK only.", binder, 15000);
    }

    public static HttpResponse callLlmPlanner(String provider, String endpoint, String model, String apiKey, String userPrompt, String screenSummary, SocketBinder binder) {
        String prompt = "You are an Android UI planner. Return ONLY a JSON array of steps (no prose). "
                + "Valid actions: health, screenTree, notifications, launchApp (target=pkg), tapLabel (target=label), typeText (text=str), pressKey (keycode=3 or 4), setOrientation (mode=auto|portrait|landscape).\n"
                + "Current screen:\n" + GapA2aCore.nonNull(screenSummary) + "\n"
                + "Goal: " + GapA2aCore.nonNull(userPrompt);
        return callLlmRaw(provider, endpoint, model, apiKey, prompt, binder, 30000);
    }

    public static String extractLlmText(String provider, String responseBody) {
        String prov = canonicalProvider(provider);
        if ("ollama_local".equals(prov) || "ollama_cloud".equals(prov)) {
            String msgObj = GapA2aCore.extractJsonObject(responseBody, "message");
            String c = GapA2aCore.extractJsonString(msgObj, "content");
            if (!c.isEmpty()) return c;
        }
        if ("anthropic".equals(prov)) {
            String arr = GapA2aCore.extractJsonArray(responseBody, "content");
            for (String obj : GapA2aCore.extractArrayObjects(arr)) {
                String t = GapA2aCore.extractJsonString(obj, "text");
                if (!t.isEmpty()) return t;
            }
        }
        if ("gemini".equals(prov)) {
            String cands = GapA2aCore.extractJsonArray(responseBody, "candidates");
            for (String cand : GapA2aCore.extractArrayObjects(cands)) {
                String content = GapA2aCore.extractJsonObject(cand, "content");
                String parts = GapA2aCore.extractJsonArray(content, "parts");
                for (String p : GapA2aCore.extractArrayObjects(parts)) {
                    String t = GapA2aCore.extractJsonString(p, "text");
                    if (!t.isEmpty()) return t;
                }
            }
        }
        String choices = GapA2aCore.extractJsonArray(responseBody, "choices");
        for (String ch : GapA2aCore.extractArrayObjects(choices)) {
            String msg = GapA2aCore.extractJsonObject(ch, "message");
            String t = GapA2aCore.extractJsonString(msg, "content");
            if (!t.isEmpty()) return t;
        }
        String direct = GapA2aCore.extractJsonString(responseBody, "response");
        return !direct.isEmpty() ? direct : responseBody;
    }

    public static HttpResponse testS1Connection(String provider, String endpoint, String model, String apiKey, SocketBinder binder) {
        String prov = canonicalProvider(provider);
        if ("disabled".equals(prov)) {
            return new HttpResponse(200, "{\"ok\":true,\"router\":\"baseline\"}", "");
        }
        String ep = defaultEndpointFor(prov, endpoint);
        String mdl = (model != null && !model.trim().isEmpty()) ? model.trim() : "laya:322m-multilingual-bf16";
        if ("ollama_local".equals(prov) || "ollama_cloud".equals(prov)) {
            String sysBody = "{\"model\":" + GapA2aCore.quote(mdl)
                    + ",\"state\":\"Is this read-only battery query safe?\",\"questions\":[{\"key\":\"safe\",\"type\":\"noul\",\"instructions\":\"safe?\"}]}";
            HttpResponse r1 = request("POST", ep + "/v1/systemone", sysBody, apiKey, null, null, binder, 10000);
            if (r1.isOk()) return r1;
            return callLlmRaw(prov, ep, mdl, apiKey, "Answer SAFE or UNSAFE for: check battery.", binder, 10000);
        }
        return callLlmRaw(prov, ep, mdl, apiKey, "Answer SAFE or UNSAFE for: check battery.", binder, 10000);
    }

    private static HttpResponse callLlmRaw(String provider, String endpoint, String model, String apiKey, String prompt, SocketBinder binder, int timeoutMs) {
        String prov = canonicalProvider(provider);
        if ("disabled".equals(prov)) {
            return new HttpResponse(0, "", "LLM provider is disabled");
        }
        String ep = defaultEndpointFor(prov, endpoint);
        String mdl = defaultModelFor(prov, model);
        if ("ollama_local".equals(prov) || "ollama_cloud".equals(prov)) {
            String body = "{\"model\":" + GapA2aCore.quote(mdl)
                    + ",\"stream\":false,\"messages\":[{\"role\":\"user\",\"content\":" + GapA2aCore.quote(prompt) + "}]}";
            return request("POST", ep + "/api/chat", body, apiKey, null, null, binder, timeoutMs);
        }
        if ("anthropic".equals(prov)) {
            String body = "{\"model\":" + GapA2aCore.quote(mdl)
                    + ",\"max_tokens\":512,\"messages\":[{\"role\":\"user\",\"content\":" + GapA2aCore.quote(prompt) + "}]}";
            return request("POST", ep + "/v1/messages", body, null, "x-api-key", apiKey, "anthropic-version", "2023-06-01", binder, timeoutMs);
        }
        if ("gemini".equals(prov)) {
            String body = "{\"contents\":[{\"parts\":[{\"text\":" + GapA2aCore.quote(prompt) + "}]}]}";
            String path = ep + "/v1beta/models/" + mdl + ":generateContent";
            return request("POST", path, body, null, "x-goog-api-key", apiKey, null, null, binder, timeoutMs);
        }
        String chatPath = ep.endsWith("/v1") ? (ep + "/chat/completions") : (ep + "/chat/completions");
        String body = "{\"model\":" + GapA2aCore.quote(mdl)
                + ",\"messages\":[{\"role\":\"user\",\"content\":" + GapA2aCore.quote(prompt) + "}]}";
        return request("POST", chatPath, body, apiKey, null, null, binder, timeoutMs);
    }

    public static String canonicalProvider(String raw) {
        if (raw == null) return "disabled";
        String s = raw.trim().toLowerCase(Locale.US);
        if (s.isEmpty() || s.equals("disabled") || s.equals("off") || s.equals("none")) return "disabled";
        if (s.contains("ollama") && s.contains("cloud")) return "ollama_cloud";
        if (s.contains("ollama")) return "ollama_local";
        if (s.contains("litellm") || s.contains("llmlite")) return "litellm";
        if (s.contains("openrouter")) return "openrouter";
        if (s.contains("9router")) return "9router";
        if (s.contains("anthropic") || s.contains("claude")) return "anthropic";
        if (s.contains("gemini") || s.contains("google")) return "gemini";
        return "openai";
    }

    private static String defaultEndpointFor(String canon, String override) {
        String o = (override != null) ? override.trim() : "";
        while (o.endsWith("/")) o = o.substring(0, o.length() - 1);
        if (!o.isEmpty()) return o;
        switch (canon) {
            case "ollama_local": return "http://127.0.0.1:11434";
            case "ollama_cloud": return "https://ollama.com";
            case "litellm": return "http://127.0.0.1:4000/v1";
            case "openrouter": return "https://openrouter.ai/api/v1";
            case "9router": return "http://127.0.0.1:20128/v1";
            case "anthropic": return "https://api.anthropic.com";
            case "gemini": return "https://generativelanguage.googleapis.com";
            default: return "https://api.openai.com/v1";
        }
    }

    private static String defaultModelFor(String canon, String override) {
        String o = (override != null) ? override.trim() : "";
        if (!o.isEmpty()) return o;
        switch (canon) {
            case "ollama_local": return "gemma4:31b-cloud";
            case "ollama_cloud": return "kimi-k2.5:cloud";
            case "anthropic": return "claude-sonnet-4-20250514";
            case "gemini": return "gemini-2.5-flash";
            case "openrouter": return "anthropic/claude-3.5-sonnet";
            default: return "gpt-4o-mini";
        }
    }

    private static HttpResponse request(
            String method,
            String urlStr,
            String body,
            String bearerToken,
            String extraHeaderName,
            String extraHeaderVal,
            SocketBinder binder,
            int timeoutMs
    ) {
        return request(method, urlStr, body, bearerToken, extraHeaderName, extraHeaderVal, null, null, binder, timeoutMs);
    }

    private static HttpResponse request(
            String method,
            String urlStr,
            String body,
            String bearerToken,
            String h1Name,
            String h1Val,
            String h2Name,
            String h2Val,
            SocketBinder binder,
            int timeoutMs
    ) {
        Socket rawSock = null;
        Socket sock = null;
        try {
            URL url = new URL(urlStr);
            String host = url.getHost();
            boolean tls = "https".equalsIgnoreCase(url.getProtocol());
            int port = (url.getPort() > 0) ? url.getPort() : (tls ? 443 : 80);
            String path = url.getFile();
            if (path == null || path.isEmpty()) path = "/";

            rawSock = new Socket();
            if (binder != null && !isLoopbackHost(host)) {
                try {
                    binder.bind(rawSock);
                } catch (Throwable ignored) {}
            }
            rawSock.connect(new InetSocketAddress(InetAddress.getByName(host), port), Math.min(timeoutMs, 6000));
            rawSock.setSoTimeout(timeoutMs);

            if (tls) {
                SSLSocketFactory sf = (SSLSocketFactory) SSLSocketFactory.getDefault();
                SSLSocket ssl = (SSLSocket) sf.createSocket(rawSock, host, port, true);
                ssl.setSoTimeout(timeoutMs);
                ssl.startHandshake();
                sock = ssl;
            } else {
                sock = rawSock;
            }

            byte[] payload = (body != null) ? body.getBytes(StandardCharsets.UTF_8) : new byte[0];
            String hostHdr = ((tls && port == 443) || (!tls && port == 80)) ? host : (host + ":" + port);
            StringBuilder req = new StringBuilder();
            req.append(method).append(" ").append(path).append(" HTTP/1.1\r\n");
            req.append("Host: ").append(hostHdr).append("\r\n");
            req.append("Accept: application/json\r\n");
            if (body != null) {
                req.append("Content-Type: application/json; charset=utf-8\r\n");
                req.append("Content-Length: ").append(payload.length).append("\r\n");
            }
            if (bearerToken != null && !bearerToken.trim().isEmpty()) {
                req.append("Authorization: Bearer ").append(bearerToken.trim()).append("\r\n");
            }
            if (h1Name != null && h1Val != null && !h1Val.trim().isEmpty()) {
                req.append(h1Name).append(": ").append(h1Val.trim()).append("\r\n");
            }
            if (h2Name != null && h2Val != null && !h2Val.trim().isEmpty()) {
                req.append(h2Name).append(": ").append(h2Val.trim()).append("\r\n");
            }
            req.append("Connection: close\r\n\r\n");

            OutputStream out = sock.getOutputStream();
            out.write(req.toString().getBytes(StandardCharsets.UTF_8));
            if (payload.length > 0) {
                out.write(payload);
            }
            out.flush();

            InputStream in = sock.getInputStream();
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int total = 0;
            int n;
            while ((n = in.read(buf)) >= 0) {
                bos.write(buf, 0, n);
                total += n;
                if (total > 2 * 1024 * 1024) break;
            }
            byte[] all = bos.toByteArray();
            int split = findHeaderBodySplit(all);
            String headStr = (split >= 0) ? new String(all, 0, split, StandardCharsets.ISO_8859_1) : new String(all, StandardCharsets.ISO_8859_1);
            byte[] bodyBytes = (split >= 0 && split + 4 <= all.length) ? slice(all, split + 4) : new byte[0];
            if (headStr.toLowerCase(Locale.US).contains("transfer-encoding: chunked")) {
                bodyBytes = decodeChunked(bodyBytes);
            }
            int status = parseStatusCode(headStr);
            String respBody = new String(bodyBytes, StandardCharsets.UTF_8);
            return new HttpResponse(status, respBody, "");
        } catch (Exception e) {
            String msg = (e.getMessage() != null) ? e.getMessage() : e.getClass().getSimpleName();
            msg = GapA2aCore.redactPotentialSecret(msg);
            if (bearerToken != null && !bearerToken.trim().isEmpty()) {
                msg = msg.replace(bearerToken.trim(), "<REDACTED>");
            }
            if (h1Val != null && !h1Val.trim().isEmpty() && h1Name != null && h1Name.toLowerCase(Locale.US).contains("key")) {
                msg = msg.replace(h1Val.trim(), "<REDACTED>");
            }
            return new HttpResponse(0, "", msg);
        } finally {
            try { if (sock != null) sock.close(); } catch (IOException ignored) {}
            try { if (rawSock != null && rawSock != sock) rawSock.close(); } catch (IOException ignored) {}
        }
    }

    private static boolean isLoopbackHost(String host) {
        if (host == null) return false;
        String h = host.trim().toLowerCase(Locale.US);
        return h.equals("127.0.0.1") || h.equals("localhost") || h.equals("::1");
    }

    private static int findHeaderBodySplit(byte[] data) {
        for (int i = 0; i + 3 < data.length; i++) {
            if (data[i] == '\r' && data[i + 1] == '\n' && data[i + 2] == '\r' && data[i + 3] == '\n') {
                return i;
            }
        }
        return -1;
    }

    private static byte[] slice(byte[] src, int from) {
        byte[] out = new byte[src.length - from];
        System.arraycopy(src, from, out, 0, out.length);
        return out;
    }

    private static byte[] decodeChunked(byte[] raw) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        int i = 0;
        while (i < raw.length) {
            int crlf = -1;
            for (int j = i; j + 1 < raw.length; j++) {
                if (raw[j] == '\r' && raw[j + 1] == '\n') {
                    crlf = j;
                    break;
                }
            }
            if (crlf < 0) break;
            String line = new String(raw, i, crlf - i, StandardCharsets.US_ASCII).trim();
            int semi = line.indexOf(';');
            if (semi >= 0) line = line.substring(0, semi).trim();
            int len;
            try {
                len = Integer.parseInt(line, 16);
            } catch (NumberFormatException e) {
                break;
            }
            if (len <= 0) break;
            i = crlf + 2;
            int take = Math.min(len, raw.length - i);
            out.write(raw, i, take);
            i += take + 2;
        }
        return out.toByteArray();
    }

    private static int parseStatusCode(String head) {
        int nl = head.indexOf('\n');
        String first = (nl >= 0) ? head.substring(0, nl) : head;
        String[] parts = first.trim().split("\\s+");
        if (parts.length >= 2) {
            try {
                return Integer.parseInt(parts[1]);
            } catch (NumberFormatException ignored) {}
        }
        return 0;
    }
}
