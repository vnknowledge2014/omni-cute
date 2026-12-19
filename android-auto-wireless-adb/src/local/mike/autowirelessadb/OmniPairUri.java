package local.mike.autowirelessadb;

import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Pure-Java encoder/parser for Omni-Cute 1-tap pairing URIs:
 * omnicute://pair?v=1&id=<id>&name=<name>&ip=<ip>&adb=<port>&pxdr=5567[&rh=...&rp=...&rt=...][&aw=1][&p2ps=...&p2pp=...&p2pi=...]
 */
public final class OmniPairUri {
    public static final String SCHEME_PREFIX = "omnicute://pair?";

    public final int version;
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

    public OmniPairUri(
            int version,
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
        this.version = version;
        this.id = safe(id);
        this.name = safe(name);
        this.ip = safe(ip);
        this.adbPort = Math.max(0, adbPort);
        this.pxdrPort = pxdrPort > 0 ? pxdrPort : PxdrProtocol.DEFAULT_PORT;
        this.relayHost = safe(relayHost);
        this.relayPort = Math.max(0, relayPort);
        this.relayToken = safe(relayToken);
        this.awareEnabled = awareEnabled;
        this.p2pSsid = safe(p2pSsid);
        this.p2pPass = safe(p2pPass);
        this.p2pIp = safe(p2pIp);
    }

    public String encode() {
        StringBuilder sb = new StringBuilder(160);
        sb.append(SCHEME_PREFIX).append("v=1");
        appendParam(sb, "id", id);
        appendParam(sb, "name", name);
        appendParam(sb, "ip", ip);
        if (adbPort > 0) {
            sb.append("&adb=").append(adbPort);
        }
        sb.append("&pxdr=").append(pxdrPort);
        if (!relayHost.isEmpty() && relayPort > 0) {
            appendParam(sb, "rh", relayHost);
            sb.append("&rp=").append(relayPort);
            appendParam(sb, "rt", relayToken);
        }
        if (awareEnabled) {
            sb.append("&aw=1");
        }
        if (!p2pSsid.isEmpty() && !p2pPass.isEmpty()) {
            appendParam(sb, "p2ps", p2pSsid);
            appendParam(sb, "p2pp", p2pPass);
            appendParam(sb, "p2pi", p2pIp);
        }
        return sb.toString();
    }

    public static OmniPairUri parse(String raw) {
        if (raw == null) return null;
        String s = raw.trim();
        if (!s.regionMatches(true, 0, SCHEME_PREFIX, 0, SCHEME_PREFIX.length())) {
            return null;
        }
        String query = s.substring(SCHEME_PREFIX.length());
        Map<String, String> params = parseQuery(query);
        int ver = parseIntSafe(params.get("v"), 1);
        int adb = parseIntSafe(params.get("adb"), 5555);
        int pxdr = parseIntSafe(params.get("pxdr"), PxdrProtocol.DEFAULT_PORT);
        int rp = parseIntSafe(params.get("rp"), 0);
        boolean aw = "1".equals(params.get("aw")) || "true".equalsIgnoreCase(params.get("aw"));
        return new OmniPairUri(
                ver,
                params.get("id"),
                params.get("name"),
                params.get("ip"),
                adb,
                pxdr,
                params.get("rh"),
                rp,
                params.get("rt"),
                aw,
                params.get("p2ps"),
                params.get("p2pp"),
                params.get("p2pi")
        );
    }

    private static void appendParam(StringBuilder sb, String k, String v) {
        if (v == null || v.isEmpty()) return;
        sb.append('&').append(k).append('=').append(encodeQueryParam(v));
    }

    private static Map<String, String> parseQuery(String query) {
        Map<String, String> out = new LinkedHashMap<>();
        if (query == null || query.isEmpty()) return out;
        int start = 0;
        while (start < query.length()) {
            int amp = query.indexOf('&', start);
            String pair = (amp < 0) ? query.substring(start) : query.substring(start, amp);
            int eq = pair.indexOf('=');
            if (eq > 0) {
                String key = decodeQueryParam(pair.substring(0, eq));
                String val = decodeQueryParam(pair.substring(eq + 1));
                out.put(key, val);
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
                for (byte u : utf) {
                    out[len++] = u;
                }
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
