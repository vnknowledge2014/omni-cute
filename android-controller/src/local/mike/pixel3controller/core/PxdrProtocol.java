package local.mike.pixel3controller.core;

import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Pure-Java PXDR v2 wire codec, JSON helper, OTP parser, and localhost UDP bridge parser.
 * Wire-compatible bit-for-bit with desktop-rust, desktop-macos-swift, android-controller, and android-server.
 */
public final class PxdrProtocol {
    public static final int DEFAULT_PORT = 5567;
    public static final int LOCAL_BRIDGE_PORT = 5568;

    public static final int MAGIC_PXDR = 0x50584452; // "PXDR"
    public static final int MAGIC_OKAY = 0x4F4B4159; // "OKAY"

    public static final int MAGIC_OGPS = 0x4F475053; // "OGPS"
    public static final int MAGIC_ODIS = 0x4F444953; // "ODIS"
    public static final int MAGIC_OOPN = 0x4F4F504E; // "OOPN"
    public static final int MAGIC_OSEC = 0x4F534543; // "OSEC" (16B: magic, flags, w, h)

    public static final byte KIND_CLIP_TEXT = 1;
    public static final byte KIND_FILE_PUSH = 2;
    public static final byte KIND_PING = 3;
    public static final byte KIND_CLIP_IMAGE = 4;
    public static final byte KIND_URL_HANDOFF = 5;
    public static final byte KIND_NOTIF_POST = 6;
    public static final byte KIND_NOTIF_REMOVE = 7;
    public static final byte KIND_NOTIF_ACTION = 8;
    public static final byte KIND_GPS_FIX = 9;
    public static final byte KIND_HAPTIC_EVENT = 10;
    public static final byte KIND_SECURE_UI = 11;
    public static final byte KIND_SECURE_UI_ACTION = 12;

    public static final int MAX_META_LEN = 65_536;
    public static final int MAX_CLIP_TEXT_LEN = 1_048_576;
    public static final int MAX_CLIP_IMAGE_LEN = 12 * 1024 * 1024;
    public static final int MAX_NOTIF_ICON_LEN = 32 * 1024;
    public static final int MAX_SMALL_PAYLOAD_LEN = 65_536;
    public static final int MAX_SECURE_UI_LEN = 262_144;

    private static final Pattern OTP_KEYWORD_PATTERN = Pattern.compile(
            "(?iu)(?:\\botp\\b|\\bcode\\b|\\bpin\\b|\\bpasscode\\b|\\btoken\\b|\\bverify\\b|\\bverification\\b|"
                    + "\\bconfirmation\\b|\\bsecurity\\b|\\blogin\\b|\\bauth\\b|mã\\s*(?:otp|xác\\s*(?:thực|minh|nhận)|bảo\\s*mật|đăng\\s*nhập)?|"
                    + "xác\\s*(?:thực|minh|nhận)|g-)"
    );
    private static final Pattern OTP_DIGITS_PATTERN = Pattern.compile("(?<![\\d.+:])(?:(?<=[A-Za-z]-)|(?<!-))(\\d{4,8})(?![\\d.%:/\\-])");
    private static final Pattern URL_EXTRACT_PATTERN = Pattern.compile("(?i)\\b(https?://[^\\s<>\"']+)");

    private PxdrProtocol() {}

    public static final class FrameHeader {
        public final byte kind;
        public final String metaJson;
        public final Map<String, String> meta;
        public final long dataLen;

        public FrameHeader(byte kind, String metaJson, Map<String, String> meta, long dataLen) {
            this.kind = kind;
            this.metaJson = metaJson;
            this.meta = meta;
            this.dataLen = dataLen;
        }
    }

    public static final class OgpsFix {
        public final double lat;
        public final double lon;
        public final float accMeters;
        public final float bearingDeg;
        public final boolean enabled;

        public OgpsFix(double lat, double lon, float accMeters, float bearingDeg, boolean enabled) {
            this.lat = lat;
            this.lon = lon;
            this.accMeters = accMeters;
            this.bearingDeg = bearingDeg;
            this.enabled = enabled;
        }
    }

    public static void writeFrameHeader(OutputStream out, byte kind, String metaJson, long dataLen) throws IOException {
        byte[] metaBytes = (metaJson != null ? metaJson : "{}").getBytes(StandardCharsets.UTF_8);
        if (metaBytes.length > MAX_META_LEN) {
            throw new IOException("PXDR meta too large: " + metaBytes.length);
        }
        byte[] hdr = new byte[9];
        putIntBE(hdr, 0, MAGIC_PXDR);
        hdr[4] = kind;
        putIntBE(hdr, 5, metaBytes.length);
        out.write(hdr);
        out.write(metaBytes);

        byte[] lenBuf = new byte[8];
        putLongBE(lenBuf, 0, dataLen);
        out.write(lenBuf);
    }

    public static FrameHeader readFrameHeader(InputStream in) throws IOException {
        byte[] hdr = new byte[9];
        readExact(in, hdr, 0, 9);
        int magic = getIntBE(hdr, 0);
        if (magic != MAGIC_PXDR) {
            throw new IOException("Invalid PXDR magic: 0x" + Integer.toHexString(magic));
        }
        byte kind = hdr[4];
        int metaLen = getIntBE(hdr, 5);
        if (metaLen < 0 || metaLen > MAX_META_LEN) {
            throw new IOException("Invalid PXDR metaLen: " + metaLen);
        }
        byte[] metaBytes = new byte[metaLen];
        if (metaLen > 0) {
            readExact(in, metaBytes, 0, metaLen);
        }
        String metaJson = new String(metaBytes, StandardCharsets.UTF_8);
        byte[] sizeBytes = new byte[8];
        readExact(in, sizeBytes, 0, 8);
        long dataLen = getLongBE(sizeBytes, 0);
        if (dataLen < 0) {
            throw new IOException("Negative PXDR dataLen: " + dataLen);
        }
        return new FrameHeader(kind, metaJson, parseJsonObject(metaJson), dataLen);
    }

    public static void writeOkay(OutputStream out) throws IOException {
        byte[] ack = new byte[4];
        putIntBE(ack, 0, MAGIC_OKAY);
        out.write(ack);
        out.flush();
    }

    public static OgpsFix parseOgpsPacket(byte[] buf, int len) {
        if (buf == null || len < 16) return null;
        if (getIntBE(buf, 0) != MAGIC_OGPS) return null;
        int latE6 = getIntBE(buf, 4);
        int lonE6 = getIntBE(buf, 8);
        int p3 = getIntBE(buf, 12);
        int acc = p3 & 0xFFFF;
        int bearing = (p3 >>> 16) & 0x1FF;
        boolean enabled = ((p3 >>> 31) & 1) != 0;
        return new OgpsFix(
                latE6 / 1_000_000.0,
                lonE6 / 1_000_000.0,
                acc > 0 ? (float) acc : 5.0f,
                (float) (bearing % 360),
                enabled
        );
    }

    public static String escapeJson(String s) {
        if (s == null || s.isEmpty()) return "";
        StringBuilder sb = new StringBuilder(s.length() + 8);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"': sb.append("\\\""); break;
                case '\b': sb.append("\\b"); break;
                case '\f': sb.append("\\f"); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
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

    public static String unescapeJson(String s) {
        if (s == null || s.isEmpty() || s.indexOf('\\') < 0) return s == null ? "" : s;
        StringBuilder out = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '\\' && i + 1 < s.length()) {
                char next = s.charAt(++i);
                switch (next) {
                    case '"': out.append('"'); break;
                    case '\\': out.append('\\'); break;
                    case '/': out.append('/'); break;
                    case 'b': out.append('\b'); break;
                    case 'f': out.append('\f'); break;
                    case 'n': out.append('\n'); break;
                    case 'r': out.append('\r'); break;
                    case 't': out.append('\t'); break;
                    case 'u':
                        if (i + 4 < s.length()) {
                            try {
                                out.append((char) Integer.parseInt(s.substring(i + 1, i + 5), 16));
                                i += 4;
                            } catch (NumberFormatException ignored) {
                                out.append("\\u");
                            }
                        } else {
                            out.append("\\u");
                        }
                        break;
                    default:
                        out.append(next);
                        break;
                }
            } else {
                out.append(c);
            }
        }
        return out.toString();
    }

    /**
     * Parses a JSON object into a flat key->value map without misreading nested objects or quoted braces.
     */
    public static Map<String, String> parseJsonObject(String json) {
        Map<String, String> out = new LinkedHashMap<>();
        if (json == null) return out;
        int n = json.length();
        int i = skipWs(json, 0, n);
        if (i >= n || json.charAt(i) != '{') return out;
        i++;

        while (i < n) {
            i = skipWs(json, i, n);
            if (i >= n || json.charAt(i) == '}') break;
            if (json.charAt(i) == ',') {
                i++;
                continue;
            }
            if (json.charAt(i) != '"') break;
            int[] nextPos = new int[1];
            String key = readJsonString(json, i, n, nextPos);
            i = skipWs(json, nextPos[0], n);
            if (i >= n || json.charAt(i) != ':') break;
            i = skipWs(json, i + 1, n);
            if (i >= n) break;

            char c = json.charAt(i);
            if (c == '"') {
                String val = readJsonString(json, i, n, nextPos);
                out.put(key, val);
                i = nextPos[0];
            } else if (c == '{' || c == '[') {
                i = skipBalancedComposite(json, i, n);
            } else {
                int start = i;
                while (i < n) {
                    char vc = json.charAt(i);
                    if (vc == ',' || vc == '}' || Character.isWhitespace(vc)) break;
                    i++;
                }
                String raw = json.substring(start, i);
                if (!"null".equals(raw)) {
                    out.put(key, raw);
                }
            }
        }
        return out;
    }

    private static int skipWs(String s, int i, int n) {
        while (i < n && Character.isWhitespace(s.charAt(i))) i++;
        return i;
    }

    private static String readJsonString(String s, int startQuote, int n, int[] outNext) {
        StringBuilder sb = new StringBuilder();
        int i = startQuote + 1;
        while (i < n) {
            char c = s.charAt(i++);
            if (c == '"') {
                outNext[0] = i;
                return sb.toString();
            }
            if (c == '\\' && i < n) {
                char esc = s.charAt(i++);
                switch (esc) {
                    case '"': sb.append('"'); break;
                    case '\\': sb.append('\\'); break;
                    case '/': sb.append('/'); break;
                    case 'b': sb.append('\b'); break;
                    case 'f': sb.append('\f'); break;
                    case 'n': sb.append('\n'); break;
                    case 'r': sb.append('\r'); break;
                    case 't': sb.append('\t'); break;
                    case 'u':
                        if (i + 4 <= n) {
                            try {
                                sb.append((char) Integer.parseInt(s.substring(i, i + 4), 16));
                                i += 4;
                            } catch (NumberFormatException ignored) {
                                sb.append("\\u");
                            }
                        } else {
                            sb.append("\\u");
                        }
                        break;
                    default:
                        sb.append(esc);
                        break;
                }
            } else {
                sb.append(c);
            }
        }
        outNext[0] = n;
        return sb.toString();
    }

    private static int skipBalancedComposite(String s, int i, int n) {
        int depth = 0;
        boolean inStr = false;
        while (i < n) {
            char c = s.charAt(i++);
            if (inStr) {
                if (c == '\\' && i < n) {
                    i++;
                } else if (c == '"') {
                    inStr = false;
                }
            } else {
                if (c == '"') {
                    inStr = true;
                } else if (c == '{' || c == '[') {
                    depth++;
                } else if (c == '}' || c == ']') {
                    depth--;
                    if (depth <= 0) return i;
                }
            }
        }
        return n;
    }

    public static String jsonStr(Map<String, String> m, String key, String fallback) {
        if (m == null) return fallback;
        String v = m.get(key);
        return v != null ? v : fallback;
    }

    public static long jsonLong(Map<String, String> m, String key, long fallback) {
        if (m == null) return fallback;
        String v = m.get(key);
        if (v == null || v.isEmpty()) return fallback;
        try {
            return Long.parseLong(v);
        } catch (NumberFormatException e) {
            try {
                return (long) Double.parseDouble(v);
            } catch (NumberFormatException ignored) {
                return fallback;
            }
        }
    }

    public static int jsonInt(Map<String, String> m, String key, int fallback) {
        return (int) jsonLong(m, key, fallback);
    }

    public static double jsonDouble(Map<String, String> m, String key, double fallback) {
        if (m == null) return fallback;
        String v = m.get(key);
        if (v == null || v.isEmpty()) return fallback;
        try {
            return Double.parseDouble(v);
        } catch (NumberFormatException ignored) {
            return fallback;
        }
    }

    public static boolean jsonBool(Map<String, String> m, String key, boolean fallback) {
        if (m == null) return fallback;
        String v = m.get(key);
        if (v == null) return fallback;
        if ("true".equalsIgnoreCase(v) || "1".equals(v)) return true;
        if ("false".equalsIgnoreCase(v) || "0".equals(v)) return false;
        return fallback;
    }

    /**
     * Extracts a 4-8 digit OTP/verification code if context indicates a verification code.
     */
    public static String extractOtp(String text) {
        if (text == null || text.isEmpty()) return "";

        Matcher kw = OTP_KEYWORD_PATTERN.matcher(text);
        String bestNear = "";
        int bestScore = -1;
        boolean hasKeyword = false;

        while (kw.find()) {
            hasKeyword = true;
            int winStart = Math.max(0, kw.start() - 24);
            int winEnd = Math.min(text.length(), kw.end() + 48);
            String window = text.substring(winStart, winEnd);
            Matcher dm = OTP_DIGITS_PATTERN.matcher(window);
            while (dm.find()) {
                String code = dm.group(1);
                if (isLikelyNonOtpNumber(window, dm.start(1), dm.end(1), code)) continue;
                int score = scoreOtpCandidate(code, dm.start(1) >= (kw.start() - winStart));
                if (score > bestScore) {
                    bestScore = score;
                    bestNear = code;
                }
            }
        }
        if (!bestNear.isEmpty()) return bestNear;
        if (!hasKeyword) return "";

        Matcher fallback = OTP_DIGITS_PATTERN.matcher(text);
        while (fallback.find()) {
            String code = fallback.group(1);
            if (!isLikelyNonOtpNumber(text, fallback.start(1), fallback.end(1), code)) {
                return code;
            }
        }
        return "";
    }

    private static int scoreOtpCandidate(String code, boolean afterKeyword) {
        int score = afterKeyword ? 20 : 10;
        if (code.length() == 6) score += 15;
        else if (code.length() == 4 || code.length() == 8) score += 10;
        else score += 6;
        return score;
    }

    private static boolean isLikelyNonOtpNumber(String src, int start, int end, String code) {
        if (code.length() == 4) {
            int val = Integer.parseInt(code);
            if (val >= 2020 && val <= 2035) {
                // Only reject likely year if not immediately preceded by ':' or '#'
                if (start == 0 || (src.charAt(start - 1) != ':' && src.charAt(start - 1) != ' ')) {
                    return true;
                }
                if (start > 0 && src.substring(Math.max(0, start - 6), start).toLowerCase(Locale.US).contains("year")) {
                    return true;
                }
            }
        }
        if (start > 0 && (src.charAt(start - 1) == '+' || src.charAt(start - 1) == '$')) {
            return true;
        }
        if (end < src.length()) {
            String tail = src.substring(end, Math.min(src.length(), end + 4)).toLowerCase(Locale.US).trim();
            if (tail.startsWith("vnd") || tail.startsWith("usd") || tail.startsWith("đ")
                    || tail.startsWith("₫") || tail.startsWith("gb") || tail.startsWith("mb")
                    || tail.startsWith("kb") || tail.startsWith("ms")) {
                return true;
            }
        }
        return false;
    }

    public static boolean isSafeHttpUrl(String text) {
        if (text == null) return false;
        String t = text.trim();
        String lower = t.toLowerCase(Locale.US);
        if (!lower.startsWith("http://") && !lower.startsWith("https://")) return false;
        for (int i = 0; i < t.length(); i++) {
            if (Character.isWhitespace(t.charAt(i))) return false;
        }
        return t.length() >= 10;
    }

    public static String extractShareUrl(String text) {
        if (text == null) return "";
        String t = text.trim();
        if (isSafeHttpUrl(t)) return t;
        Matcher m = URL_EXTRACT_PATTERN.matcher(t);
        if (m.find()) {
            String candidate = m.group(1);
            if (isSafeHttpUrl(candidate)) return candidate;
        }
        return "";
    }

    public static String sanitizeFilename(String raw) {
        if (raw == null) return "shared_" + System.currentTimeMillis() + ".bin";
        String base = raw.replace('\\', '/');
        int slash = base.lastIndexOf('/');
        if (slash >= 0) base = base.substring(slash + 1);
        base = base.replaceAll("[^a-zA-Z0-9._ -]", "_").trim();
        if (base.equals(".") || base.equals("..")) base = "";
        return base.isEmpty() ? ("shared_" + System.currentTimeMillis() + ".bin") : base;
    }

    public static boolean isImageFilename(String filename) {
        if (filename == null) return false;
        String lower = filename.toLowerCase(Locale.US);
        return lower.endsWith(".jpg") || lower.endsWith(".jpeg") || lower.endsWith(".png")
                || lower.endsWith(".webp") || lower.endsWith(".gif") || lower.endsWith(".heic")
                || lower.endsWith(".heif") || lower.endsWith(".bmp") || lower.endsWith(".avif");
    }

    public static boolean isVideoFilename(String filename) {
        if (filename == null) return false;
        String lower = filename.toLowerCase(Locale.US);
        return lower.endsWith(".mp4") || lower.endsWith(".mov") || lower.endsWith(".m4v")
                || lower.endsWith(".mkv") || lower.endsWith(".webm") || lower.endsWith(".3gp")
                || lower.endsWith(".avi");
    }

    public static String guessMimeType(String filename) {
        if (filename == null) return "application/octet-stream";
        String lower = filename.toLowerCase(Locale.US);
        if (lower.endsWith(".png")) return "image/png";
        if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
        if (lower.endsWith(".webp")) return "image/webp";
        if (lower.endsWith(".gif")) return "image/gif";
        if (lower.endsWith(".heic")) return "image/heic";
        if (lower.endsWith(".heif")) return "image/heif";
        if (lower.endsWith(".bmp")) return "image/bmp";
        if (lower.endsWith(".avif")) return "image/avif";
        if (lower.endsWith(".mp4")) return "video/mp4";
        if (lower.endsWith(".mov")) return "video/quicktime";
        if (lower.endsWith(".m4v")) return "video/x-m4v";
        if (lower.endsWith(".mkv")) return "video/x-matroska";
        if (lower.endsWith(".webm")) return "video/webm";
        if (lower.endsWith(".3gp")) return "video/3gpp";
        if (lower.endsWith(".avi")) return "video/x-msvideo";
        if (lower.endsWith(".pdf")) return "application/pdf";
        if (lower.endsWith(".txt")) return "text/plain";
        if (lower.endsWith(".apk")) return "application/vnd.android.package-archive";
        if (lower.endsWith(".zip")) return "application/zip";
        return "application/octet-stream";
    }

    public static void readExact(InputStream in, byte[] dst, int off, int len) throws IOException {
        int got = 0;
        while (got < len) {
            int n = in.read(dst, off + got, len - got);
            if (n < 0) throw new EOFException("PXDR EOF after " + got + "/" + len + " bytes");
            got += n;
        }
    }

    public static void putIntBE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 24) & 0xFF);
        b[off + 1] = (byte) ((v >>> 16) & 0xFF);
        b[off + 2] = (byte) ((v >>> 8) & 0xFF);
        b[off + 3] = (byte) (v & 0xFF);
    }

    public static int getIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }

    public static void putLongBE(byte[] b, int off, long v) {
        b[off] = (byte) ((v >>> 56) & 0xFF);
        b[off + 1] = (byte) ((v >>> 48) & 0xFF);
        b[off + 2] = (byte) ((v >>> 40) & 0xFF);
        b[off + 3] = (byte) ((v >>> 32) & 0xFF);
        b[off + 4] = (byte) ((v >>> 24) & 0xFF);
        b[off + 5] = (byte) ((v >>> 16) & 0xFF);
        b[off + 6] = (byte) ((v >>> 8) & 0xFF);
        b[off + 7] = (byte) (v & 0xFF);
    }

    public static long getLongBE(byte[] b, int off) {
        return ((b[off] & 0xFFL) << 56)
                | ((b[off + 1] & 0xFFL) << 48)
                | ((b[off + 2] & 0xFFL) << 40)
                | ((b[off + 3] & 0xFFL) << 32)
                | ((b[off + 4] & 0xFFL) << 24)
                | ((b[off + 5] & 0xFFL) << 16)
                | ((b[off + 6] & 0xFFL) << 8)
                | (b[off + 7] & 0xFFL);
    }

    public static final class BoundedInputStream extends InputStream {
        private final InputStream in;
        private long remaining;

        public BoundedInputStream(InputStream in, long remaining) {
            this.in = in;
            this.remaining = remaining;
        }

        @Override
        public int read() throws IOException {
            if (remaining <= 0) return -1;
            int b = in.read();
            if (b >= 0) remaining--;
            return b;
        }

        @Override
        public int read(byte[] b, int off, int len) throws IOException {
            if (remaining <= 0) return -1;
            int take = (int) Math.min(len, remaining);
            int n = in.read(b, off, take);
            if (n > 0) remaining -= n;
            return n;
        }

        public void drainRemaining() throws IOException {
            byte[] skipBuf = new byte[8192];
            while (remaining > 0) {
                int n = read(skipBuf, 0, skipBuf.length);
                if (n < 0) break;
            }
        }
    }

    public static final class OsecState {
        public final boolean secureScreen;
        public final boolean keyguardLocked;
        public final int dispW;
        public final int dispH;

        public OsecState(boolean secureScreen, boolean keyguardLocked, int dispW, int dispH) {
            this.secureScreen = secureScreen;
            this.keyguardLocked = keyguardLocked;
            this.dispW = dispW;
            this.dispH = dispH;
        }
    }

    public static OsecState parseOsecPacket(byte[] pkt, int len) {
        if (pkt == null || len < 16) return null;
        if (getIntBE(pkt, 0) != MAGIC_OSEC) return null;
        int flags = getIntBE(pkt, 4);
        int w = Math.max(0, getIntBE(pkt, 8));
        int h = Math.max(0, getIntBE(pkt, 12));
        return new OsecState((flags & 1) != 0, (flags & 2) != 0, w, h);
    }

    public static String shortComponentForm(String fullComponent) {
        if (fullComponent == null) return "";
        int slash = fullComponent.indexOf('/');
        if (slash <= 0) return fullComponent;
        String pkg = fullComponent.substring(0, slash);
        String cls = fullComponent.substring(slash + 1);
        if (cls.startsWith(pkg + ".")) {
            return pkg + "/." + cls.substring(pkg.length() + 1);
        }
        return fullComponent;
    }

    public static boolean containsColonComponent(String enabledList, String component) {
        if (enabledList == null || enabledList.trim().isEmpty() || component == null || component.isEmpty()) {
            return false;
        }
        String shortForm = shortComponentForm(component);
        for (String raw : enabledList.split(":")) {
            String item = raw.trim();
            if (item.isEmpty()) continue;
            if (item.equals(component) || item.equals(shortForm)) {
                return true;
            }
            if (shortComponentForm(item).equals(shortForm)) {
                return true;
            }
        }
        return false;
    }

    public static String mergeColonComponent(String existing, String component) {
        if (component == null || component.trim().isEmpty()) {
            return existing == null ? "" : existing.trim();
        }
        String target = component.trim();
        String targetShort = shortComponentForm(target);
        StringBuilder sb = new StringBuilder();
        boolean found = false;
        if (existing != null && !existing.trim().isEmpty()) {
            for (String raw : existing.split(":")) {
                String item = raw.trim();
                if (item.isEmpty()) continue;
                if (item.equals(target) || item.equals(targetShort) || shortComponentForm(item).equals(targetShort)) {
                    if (found) continue;
                    found = true;
                }
                if (sb.length() > 0) sb.append(':');
                sb.append(item);
            }
        }
        if (!found) {
            if (sb.length() > 0) sb.append(':');
            sb.append(target);
        }
        return sb.toString();
    }
}
