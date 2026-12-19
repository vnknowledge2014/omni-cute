package local.mike.pixel3controller.core;

import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Pure-Java parser/encoder for QR payloads scanned or shared by Omni-Cute Controller:
 * - OMNI_PAIR: omnicute://pair?v=1&id=...&name=...&ip=...&adb=5555&pxdr=5567[&rh=...&rp=...&rt=...][&aw=1][&p2ps=...&p2pp=...&p2pi=...]
 * - DIRECT_IP: adb://host[:port] or host[:port]
 * - ADB_TLS_PAIR: WIFI:T:ADB;S:<svc>;P:<pass>;;
 * - WIFI_P2P: WIFI:T:WPA;S:<ssid>;P:<pass>;;
 */
public final class OmniPairCode {
    public enum Kind {
        OMNI_PAIR,
        DIRECT_IP,
        ADB_TLS_PAIR,
        WIFI_P2P,
    }

    public static final String SCHEME_PREFIX = "omnicute://pair?";

    public final Kind kind;
    public final String id;
    public final String name;
    public final String ip;
    public final int adbPort;
    public final int pxdrPort;
    public final String relayHost;
    public final int relayPort;
    public final String relayToken;
    public final boolean awareEnabled;
    public final String p2pSsid;
    public final String p2pPass;
    public final String p2pIp;
    public final String adbTlsService;
    public final String adbTlsPassword;
    public final String raw;

    public OmniPairCode(
            Kind kind,
            String id,
            String name,
            String ip,
            int adbPort,
            int pxdrPort,
            String relayHost,
            int relayPort,
            String relayToken,
            boolean awareEnabled,
            String p2pSsid,
            String p2pPass,
            String p2pIp,
            String adbTlsService,
            String adbTlsPassword,
            String raw
    ) {
        this.kind = kind;
        this.id = safe(id);
        this.name = safe(name);
        this.ip = safe(ip);
        this.adbPort = adbPort;
        this.pxdrPort = pxdrPort > 0 ? pxdrPort : ContinuityPeer.DEFAULT_PORT;
        this.relayHost = safe(relayHost);
        this.relayPort = Math.max(0, relayPort);
        this.relayToken = safe(relayToken);
        this.awareEnabled = awareEnabled;
        this.p2pSsid = safe(p2pSsid);
        this.p2pPass = safe(p2pPass);
        this.p2pIp = safe(p2pIp);
        this.adbTlsService = safe(adbTlsService);
        this.adbTlsPassword = safe(adbTlsPassword);
        this.raw = raw == null ? "" : raw;
    }

    public static String encodeOmniPair(
            String id,
            String name,
            String ip,
            int adbPort,
            int pxdrPort,
            String relayHost,
            int relayPort,
            String relayToken,
            boolean awareEnabled,
            String p2pSsid,
            String p2pPass,
            String p2pIp
    ) {
        StringBuilder sb = new StringBuilder(160);
        sb.append(SCHEME_PREFIX).append("v=1");
        appendParam(sb, "id", id);
        appendParam(sb, "name", name);
        appendParam(sb, "ip", ip);
        if (adbPort > 0) sb.append("&adb=").append(adbPort);
        sb.append("&pxdr=").append(pxdrPort > 0 ? pxdrPort : ContinuityPeer.DEFAULT_PORT);
        if (relayHost != null && !relayHost.trim().isEmpty() && relayPort > 0) {
            appendParam(sb, "rh", relayHost);
            sb.append("&rp=").append(relayPort);
            appendParam(sb, "rt", relayToken);
        }
        if (awareEnabled) sb.append("&aw=1");
        if (p2pSsid != null && !p2pSsid.trim().isEmpty() && p2pPass != null && !p2pPass.trim().isEmpty()) {
            appendParam(sb, "p2ps", p2pSsid);
            appendParam(sb, "p2pp", p2pPass);
            appendParam(sb, "p2pi", p2pIp);
        }
        return sb.toString();
    }

    public static OmniPairCode parse(String rawInput) {
        if (rawInput == null) return null;
        String s = rawInput.trim();
        if (s.isEmpty()) return null;

        if (s.regionMatches(true, 0, SCHEME_PREFIX, 0, SCHEME_PREFIX.length())) {
            Map<String, String> q = parseQuery(s.substring(SCHEME_PREFIX.length()));
            String ip = safe(q.get("ip"));
            String id = safe(q.get("id"));
            String rh = safe(q.get("rh"));
            int rp = parseIntSafe(q.get("rp"), 0);
            String p2ps = safe(q.get("p2ps"));
            String p2pp = safe(q.get("p2pp"));
            if (ip.isEmpty() && id.isEmpty() && (rh.isEmpty() || rp <= 0) && (p2ps.isEmpty() || p2pp.isEmpty())) {
                return null;
            }
            int adb = parseIntSafe(q.get("adb"), 5555);
            if (adb <= 0 || adb > 65535) adb = 5555;
            int pxdr = parseIntSafe(q.get("pxdr"), ContinuityPeer.DEFAULT_PORT);
            boolean aw = "1".equals(q.get("aw")) || "true".equalsIgnoreCase(q.get("aw"));
            return new OmniPairCode(
                    Kind.OMNI_PAIR,
                    id,
                    safe(q.get("name")),
                    ip,
                    adb,
                    pxdr,
                    rh,
                    rp,
                    safe(q.get("rt")),
                    aw,
                    p2ps,
                    p2pp,
                    safe(q.get("p2pi")),
                    "",
                    "",
                    s
            );
        }

        if (s.regionMatches(true, 0, "WIFI:", 0, 5)) {
            Map<String, String> kv = parseWifiPayload(s);
            String t = safe(kv.get("T")).toUpperCase();
            String svc = safe(kv.get("S"));
            String pass = safe(kv.get("P"));
            if ("ADB".equals(t) && !svc.isEmpty()) {
                return new OmniPairCode(
                        Kind.ADB_TLS_PAIR, "", "", "", 0, 0, "", 0, "", false,
                        "", "", "", svc, pass, s
                );
            }
            if (("WPA".equals(t) || "WPA2".equals(t) || "WPA3".equals(t)) && !svc.isEmpty() && !pass.isEmpty()) {
                return new OmniPairCode(
                        Kind.WIFI_P2P, "", svc, "192.168.49.1", 5555, ContinuityPeer.DEFAULT_PORT,
                        "", 0, "", false, svc, pass, "192.168.49.1", "", "", s
                );
            }
            return null;
        }

        String addr = s;
        if (addr.regionMatches(true, 0, "adb://", 0, 6)) {
            addr = addr.substring(6).trim();
        }
        if (addr.contains("/") || addr.contains(" ")) {
            return null;
        }
        String[] hp = LanRelayClient.parseHostPort(addr, 5555);
        String host = hp[0];
        int port;
        try {
            port = Integer.parseInt(hp[1]);
        } catch (NumberFormatException ignored) {
            return null;
        }
        if (host.isEmpty() || port <= 0 || port > 65535 || !isPlausibleHost(host)) {
            return null;
        }
        return new OmniPairCode(
                Kind.DIRECT_IP, "", "", host, port, ContinuityPeer.DEFAULT_PORT,
                "", 0, "", false, "", "", "", "", "", s
        );
    }

    private static boolean isPlausibleHost(String h) {
        if (h.contains(":")) return true; // IPv6 literal
        if (!h.contains(".")) return false;
        for (int i = 0; i < h.length(); i++) {
            char c = h.charAt(i);
            boolean ok = (c >= '0' && c <= '9')
                    || (c >= 'a' && c <= 'z')
                    || (c >= 'A' && c <= 'Z')
                    || c == '.' || c == '-' || c == '_';
            if (!ok) return false;
        }
        return true;
    }

    private static Map<String, String> parseWifiPayload(String payload) {
        Map<String, String> out = new LinkedHashMap<>();
        String body = payload.substring(5);
        StringBuilder cur = new StringBuilder();
        boolean escaped = false;
        for (int i = 0; i < body.length(); i++) {
            char ch = body.charAt(i);
            if (escaped) {
                cur.append(ch);
                escaped = false;
            } else if (ch == '\\') {
                escaped = true;
            } else if (ch == ';') {
                putWifiEntry(out, cur.toString());
                cur.setLength(0);
            } else {
                cur.append(ch);
            }
        }
        if (cur.length() > 0) {
            putWifiEntry(out, cur.toString());
        }
        return out;
    }

    private static void putWifiEntry(Map<String, String> out, String entry) {
        int colon = entry.indexOf(':');
        if (colon > 0) {
            out.put(entry.substring(0, colon).trim().toUpperCase(), entry.substring(colon + 1));
        }
    }

    private static void appendParam(StringBuilder sb, String k, String v) {
        if (v == null || v.trim().isEmpty()) return;
        sb.append('&').append(k).append('=').append(encodeQueryParam(v.trim()));
    }

    private static Map<String, String> parseQuery(String query) {
        Map<String, String> out = new LinkedHashMap<>();
        int start = 0;
        while (start < query.length()) {
            int amp = query.indexOf('&', start);
            String pair = (amp < 0) ? query.substring(start) : query.substring(start, amp);
            int eq = pair.indexOf('=');
            if (eq > 0) {
                out.put(decodeQueryParam(pair.substring(0, eq)), decodeQueryParam(pair.substring(eq + 1)));
            }
            if (amp < 0) break;
            start = amp + 1;
        }
        return out;
    }

    public static String encodeQueryParam(String value) {
        if (value == null || value.isEmpty()) return "";
        byte[] bytes = value.getBytes(StandardCharsets.UTF_8);
        StringBuilder sb = new StringBuilder(bytes.length + 8);
        for (byte b : bytes) {
            int c = b & 0xFF;
            if ((c >= 'A' && c <= 'Z')
                    || (c >= 'a' && c <= 'z')
                    || (c >= '0' && c <= '9')
                    || c == '-' || c == '_' || c == '.' || c == '~') {
                sb.append((char) c);
            } else {
                sb.append('%');
                sb.append(hexChar(c >>> 4));
                sb.append(hexChar(c & 0x0F));
            }
        }
        return sb.toString();
    }

    public static String decodeQueryParam(String encoded) {
        if (encoded == null || encoded.isEmpty()) return "";
        byte[] out = new byte[encoded.length()];
        int len = 0;
        for (int i = 0; i < encoded.length(); i++) {
            char ch = encoded.charAt(i);
            if (ch == '+') {
                out[len++] = (byte) ' ';
            } else if (ch == '%' && i + 2 < encoded.length()) {
                int hi = hexVal(encoded.charAt(i + 1));
                int lo = hexVal(encoded.charAt(i + 2));
                if (hi >= 0 && lo >= 0) {
                    out[len++] = (byte) ((hi << 4) | lo);
                    i += 2;
                } else {
                    out[len++] = (byte) ch;
                }
            } else {
                byte[] utf = String.valueOf(ch).getBytes(StandardCharsets.UTF_8);
                if (len + utf.length > out.length) {
                    byte[] grown = new byte[Math.max(out.length * 2, len + utf.length)];
                    System.arraycopy(out, 0, grown, 0, len);
                    out = grown;
                }
                for (byte u : utf) out[len++] = u;
            }
        }
        return new String(out, 0, len, StandardCharsets.UTF_8);
    }

    private static char hexChar(int nibble) {
        return (char) (nibble < 10 ? ('0' + nibble) : ('A' + (nibble - 10)));
    }

    private static int hexVal(char c) {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        return -1;
    }

    private static int parseIntSafe(String s, int def) {
        if (s == null || s.trim().isEmpty()) return def;
        try {
            return Integer.parseInt(s.trim());
        } catch (NumberFormatException ignored) {
            return def;
        }
    }

    private static String safe(String s) {
        return s == null ? "" : s.trim();
    }
}
