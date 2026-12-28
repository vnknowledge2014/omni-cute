package local.mike.pixel3controller.core;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.EOFException;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URLDecoder;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure Java 11 Zero-ADB Appliance HTTP/1.1 protocol and server (:5579 default).
 * Supports all 4 Omni-Cute device privilege tiers (HEADLESS_ROOT, ADB_SHELL,
 * DEVICE_OWNER_ZERO_ADB, STANDARD_ZERO_ADB) with constant-time Bearer auth
 * and strict media filename validation. ZERO android.* or org.json.* imports.
 */
public final class ApplianceProtocol {
    public static final int DEFAULT_APPLIANCE_PORT = 5579;
    public static final int DEFAULT_HEADLESS_PORT = 5580;
    public static final int MAX_REQUEST_BODY_BYTES = 1024 * 1024;
    public static final int MAX_MEDIA_FILENAME_LEN = 160;

    public enum DevicePrivilegeTier {
        HEADLESS_ROOT("HEADLESS_ROOT"),
        ADB_SHELL("ADB_SHELL"),
        DEVICE_OWNER_ZERO_ADB("DEVICE_OWNER_ZERO_ADB"),
        STANDARD_ZERO_ADB("STANDARD_ZERO_ADB");

        public final String wireName;

        DevicePrivilegeTier(String wireName) {
            this.wireName = wireName;
        }

        public static DevicePrivilegeTier detect(boolean hasRootDaemon, boolean adbEnabled, boolean isDeviceOwner) {
            if (hasRootDaemon) return HEADLESS_ROOT;
            if (adbEnabled) return ADB_SHELL;
            if (isDeviceOwner) return DEVICE_OWNER_ZERO_ADB;
            return STANDARD_ZERO_ADB;
        }

        public static DevicePrivilegeTier parse(String raw) {
            if (raw == null) return STANDARD_ZERO_ADB;
            String norm = raw.trim().toUpperCase(Locale.ROOT);
            for (DevicePrivilegeTier t : values()) {
                if (t.wireName.equals(norm)) return t;
            }
            return STANDARD_ZERO_ADB;
        }
    }

    public static final class HttpResponse {
        public final int status;
        public final String reason;
        public final String contentType;
        public final byte[] body;
        public final File streamFile;

        private HttpResponse(int status, String reason, String contentType, byte[] body, File streamFile) {
            this.status = status;
            this.reason = reason;
            this.contentType = contentType;
            this.body = body;
            this.streamFile = streamFile;
        }

        public static HttpResponse json(int status, String jsonBody) {
            byte[] bytes = (jsonBody == null ? "{}" : jsonBody).getBytes(StandardCharsets.UTF_8);
            return new HttpResponse(status, reasonFor(status), "application/json; charset=utf-8", bytes, null);
        }

        public static HttpResponse bytes(int status, String contentType, byte[] data) {
            byte[] safe = data == null ? new byte[0] : data;
            return new HttpResponse(status, reasonFor(status), contentType, safe, null);
        }

        public static HttpResponse file(File file, String contentType) {
            return new HttpResponse(200, "OK", contentType, null, file);
        }

        public static HttpResponse error(int status, String message) {
            return json(status, "{\"ok\":false,\"error\":" + PixelHardwareProfile.quote(message) + "}");
        }

        private static String reasonFor(int status) {
            switch (status) {
                case 200: return "OK";
                case 400: return "Bad Request";
                case 401: return "Unauthorized";
                case 403: return "Forbidden";
                case 404: return "Not Found";
                case 405: return "Method Not Allowed";
                case 413: return "Payload Too Large";
                case 500: return "Internal Server Error";
                case 503: return "Service Unavailable";
                default: return "OK";
            }
        }
    }

    public interface Handler {
        String getExpectedOwnerToken();

        HttpResponse handleHealth();

        HttpResponse handleCameraPreview(Map<String, String> query);

        HttpResponse handleCameraPhoto(String bodyJson);

        HttpResponse handleCameraRecordStart(String bodyJson);

        HttpResponse handleCameraRecordStop();

        HttpResponse handleCameraConfig(String bodyJson);

        HttpResponse handleFilesList();

        HttpResponse handleFileDownload(String safeName);

        HttpResponse handleFileDelete(String safeName);

        HttpResponse handleSystemHaptic(String bodyJson);

        HttpResponse handleSystemReboot(String bodyJson);

        HttpResponse handleSystemWifi(String bodyJson);

        HttpResponse handleSystemPower(String bodyJson);

        HttpResponse handleA11yTree();

        HttpResponse handleA11yAction(String bodyJson);
    }

    private ApplianceProtocol() {}

    public static String generateOwnerTokenHex() {
        byte[] raw = new byte[32];
        new SecureRandom().nextBytes(raw);
        StringBuilder sb = new StringBuilder(64);
        for (byte b : raw) {
            sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
        }
        return sb.toString();
    }

    public static boolean verifyBearerToken(String authHeader, String expectedToken) {
        if (authHeader == null || expectedToken == null) return false;
        String exp = expectedToken.trim();
        if (exp.isEmpty()) return false;
        String hdr = authHeader.trim();
        if (hdr.length() <= 7) return false;
        if (!hdr.regionMatches(true, 0, "Bearer ", 0, 7)) return false;
        String provided = hdr.substring(7).trim();
        if (provided.isEmpty()) return false;
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] a = md.digest(provided.getBytes(StandardCharsets.UTF_8));
            md.reset();
            byte[] b = md.digest(exp.getBytes(StandardCharsets.UTF_8));
            return MessageDigest.isEqual(a, b);
        } catch (Exception e) {
            return false;
        }
    }

    public static boolean isSafeMediaFilename(String name) {
        if (name == null) return false;
        if (name.isEmpty() || name.length() > MAX_MEDIA_FILENAME_LEN) return false;
        if (name.startsWith(".")) return false;
        if (name.contains("..") || name.contains("/") || name.contains("\\")) return false;
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            if (c < 0x20 || c == 0x7F || c == ':' || c == '*' || c == '?' || c == '"' || c == '<' || c == '>' || c == '|') {
                return false;
            }
        }
        return true;
    }

    public static String contentTypeForMedia(String filename) {
        String lower = filename == null ? "" : filename.toLowerCase(Locale.ROOT);
        if (lower.endsWith(".mp4") || lower.endsWith(".mov")) return "video/mp4";
        if (lower.endsWith(".mkv")) return "video/x-matroska";
        if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
        if (lower.endsWith(".png")) return "image/png";
        if (lower.endsWith(".json")) return "application/json; charset=utf-8";
        return "application/octet-stream";
    }

    public static Map<String, String> parseQuery(String rawQuery) {
        Map<String, String> out = new HashMap<>();
        if (rawQuery == null || rawQuery.isEmpty()) return out;
        for (String pair : rawQuery.split("&")) {
            if (pair.isEmpty()) continue;
            int eq = pair.indexOf('=');
            try {
                if (eq >= 0) {
                    String k = URLDecoder.decode(pair.substring(0, eq), "UTF-8");
                    String v = URLDecoder.decode(pair.substring(eq + 1), "UTF-8");
                    out.put(k, v);
                } else {
                    out.put(URLDecoder.decode(pair, "UTF-8"), "");
                }
            } catch (Exception ignored) {}
        }
        return out;
    }

    public static String jsonStringField(String json, String key, String fallback) {
        if (json == null || key == null || key.isEmpty()) return fallback;
        String needle = "\"" + key + "\"";
        int idx = json.indexOf(needle);
        if (idx < 0) return fallback;
        int colon = json.indexOf(':', idx + needle.length());
        if (colon < 0) return fallback;
        int i = colon + 1;
        while (i < json.length() && Character.isWhitespace(json.charAt(i))) i++;
        if (i >= json.length() || json.charAt(i) != '"') return fallback;
        i++;
        StringBuilder sb = new StringBuilder();
        while (i < json.length()) {
            char c = json.charAt(i++);
            if (c == '\\' && i < json.length()) {
                char esc = json.charAt(i++);
                switch (esc) {
                    case '"': sb.append('"'); break;
                    case '\\': sb.append('\\'); break;
                    case '/': sb.append('/'); break;
                    case 'n': sb.append('\n'); break;
                    case 'r': sb.append('\r'); break;
                    case 't': sb.append('\t'); break;
                    case 'u':
                        if (i + 4 <= json.length()) {
                            try {
                                sb.append((char) Integer.parseInt(json.substring(i, i + 4), 16));
                                i += 4;
                            } catch (NumberFormatException ignored) {}
                        }
                        break;
                    default: sb.append(esc); break;
                }
            } else if (c == '"') {
                return sb.toString();
            } else {
                sb.append(c);
            }
        }
        return fallback;
    }

    public static int jsonIntField(String json, String key, int fallback) {
        String raw = jsonScalarField(json, key);
        if (raw == null) return fallback;
        try {
            return (int) Math.round(Double.parseDouble(raw));
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    public static double jsonDoubleField(String json, String key, double fallback) {
        String raw = jsonScalarField(json, key);
        if (raw == null) return fallback;
        try {
            return Double.parseDouble(raw);
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    public static boolean jsonBoolField(String json, String key, boolean fallback) {
        String raw = jsonScalarField(json, key);
        if (raw == null) return fallback;
        if ("true".equalsIgnoreCase(raw)) return true;
        if ("false".equalsIgnoreCase(raw)) return false;
        return fallback;
    }

    private static String jsonScalarField(String json, String key) {
        if (json == null || key == null || key.isEmpty()) return null;
        String needle = "\"" + key + "\"";
        int idx = json.indexOf(needle);
        if (idx < 0) return null;
        int colon = json.indexOf(':', idx + needle.length());
        if (colon < 0) return null;
        int i = colon + 1;
        while (i < json.length() && Character.isWhitespace(json.charAt(i))) i++;
        if (i >= json.length()) return null;
        int start = i;
        while (i < json.length()) {
            char c = json.charAt(i);
            if (c == ',' || c == '}' || c == ']' || Character.isWhitespace(c)) break;
            i++;
        }
        if (start == i) return null;
        return json.substring(start, i);
    }

    public static final class ApplianceHttpServer implements Closeable {
        private final InetAddress bindAddress;
        private final int requestedPort;
        private final Handler handler;
        private final AtomicBoolean running = new AtomicBoolean(false);
        private volatile ServerSocket serverSocket;
        private volatile int boundPort = 0;
        private Thread acceptThread;
        private ExecutorService workers;

        public ApplianceHttpServer(int port, Handler handler) {
            this(null, port, handler);
        }

        public ApplianceHttpServer(InetAddress bindAddress, int port, Handler handler) {
            this.bindAddress = bindAddress;
            this.requestedPort = port;
            this.handler = handler;
        }

        public synchronized void start() throws IOException {
            if (running.get()) return;
            ServerSocket ss = new ServerSocket();
            ss.setReuseAddress(true);
            if (bindAddress != null) {
                ss.bind(new InetSocketAddress(bindAddress, requestedPort), 32);
            } else {
                ss.bind(new InetSocketAddress(requestedPort), 32);
            }
            this.serverSocket = ss;
            this.boundPort = ss.getLocalPort();
            this.running.set(true);
            this.workers = Executors.newCachedThreadPool(r -> {
                Thread t = new Thread(r, "omni-appliance-http-w");
                t.setDaemon(true);
                return t;
            });
            this.acceptThread = new Thread(this::acceptLoop, "omni-appliance-http");
            this.acceptThread.setDaemon(true);
            this.acceptThread.start();
        }

        public boolean isRunning() {
            return running.get();
        }

        public int getBoundPort() {
            return boundPort;
        }

        @Override
        public synchronized void close() {
            running.set(false);
            ServerSocket ss = this.serverSocket;
            this.serverSocket = null;
            if (ss != null) {
                try { ss.close(); } catch (IOException ignored) {}
            }
            ExecutorService ex = this.workers;
            this.workers = null;
            if (ex != null) {
                ex.shutdownNow();
            }
            this.boundPort = 0;
        }

        private void acceptLoop() {
            while (running.get()) {
                ServerSocket ss = this.serverSocket;
                if (ss == null) break;
                try {
                    Socket sock = ss.accept();
                    ExecutorService ex = this.workers;
                    if (ex == null) {
                        sock.close();
                        break;
                    }
                    ex.submit(() -> serveClient(sock));
                } catch (IOException e) {
                    if (!running.get()) break;
                }
            }
        }

        private void serveClient(Socket sock) {
            try (Socket s = sock) {
                s.setSoTimeout(10_000);
                InputStream in = new BufferedInputStream(s.getInputStream());
                OutputStream out = s.getOutputStream();

                String reqLine = readAsciiLine(in, 4096);
                if (reqLine == null || reqLine.isEmpty()) return;
                String[] parts = reqLine.split(" ");
                if (parts.length < 2) {
                    writeResponse(out, HttpResponse.error(400, "Malformed request line"));
                    return;
                }
                String method = parts[0].trim().toUpperCase(Locale.ROOT);
                String rawTarget = parts[1].trim();
                String path = rawTarget;
                String rawQuery = "";
                int qIdx = rawTarget.indexOf('?');
                if (qIdx >= 0) {
                    path = rawTarget.substring(0, qIdx);
                    rawQuery = rawTarget.substring(qIdx + 1);
                }

                Map<String, String> headers = new HashMap<>();
                int contentLength = 0;
                for (int h = 0; h < 64; h++) {
                    String line = readAsciiLine(in, 8192);
                    if (line == null || line.isEmpty()) break;
                    int colon = line.indexOf(':');
                    if (colon > 0) {
                        String k = line.substring(0, colon).trim().toLowerCase(Locale.ROOT);
                        String v = line.substring(colon + 1).trim();
                        headers.put(k, v);
                        if ("content-length".equals(k)) {
                            try {
                                contentLength = Integer.parseInt(v);
                            } catch (NumberFormatException ignored) {
                                writeResponse(out, HttpResponse.error(400, "Invalid Content-Length"));
                                return;
                            }
                        }
                    }
                }
                if (contentLength < 0 || contentLength > MAX_REQUEST_BODY_BYTES) {
                    writeResponse(out, HttpResponse.error(413, "Request body too large"));
                    return;
                }
                String body = "";
                if (contentLength > 0) {
                    byte[] buf = readFully(in, contentLength);
                    body = new String(buf, StandardCharsets.UTF_8);
                }

                HttpResponse resp = dispatch(method, path, parseQuery(rawQuery), headers, body);
                writeResponse(out, resp);
            } catch (Throwable ignored) {}
        }

        private HttpResponse dispatch(
                String method,
                String path,
                Map<String, String> query,
                Map<String, String> headers,
                String body
        ) {
            try {
                if ("GET".equals(method) && "/api/v1/health".equals(path)) {
                    return handler.handleHealth();
                }

                if (!verifyBearerToken(headers.get("authorization"), handler.getExpectedOwnerToken())) {
                    return HttpResponse.error(401, "Missing or invalid owner Bearer token");
                }

                if ("GET".equals(method) && "/api/v1/camera/preview.jpg".equals(path)) {
                    return handler.handleCameraPreview(query);
                }
                if ("POST".equals(method) && "/api/v1/camera/photo".equals(path)) {
                    return handler.handleCameraPhoto(body);
                }
                if ("POST".equals(method) && "/api/v1/camera/record/start".equals(path)) {
                    return handler.handleCameraRecordStart(body);
                }
                if ("POST".equals(method) && "/api/v1/camera/record/stop".equals(path)) {
                    return handler.handleCameraRecordStop();
                }
                if ("POST".equals(method) && "/api/v1/camera/config".equals(path)) {
                    return handler.handleCameraConfig(body);
                }
                if ("GET".equals(method) && "/api/v1/files".equals(path)) {
                    return handler.handleFilesList();
                }
                if (path.startsWith("/api/v1/files/")) {
                    String rawName = path.substring("/api/v1/files/".length());
                    String decoded;
                    try {
                        decoded = URLDecoder.decode(rawName, "UTF-8");
                    } catch (Exception e) {
                        return HttpResponse.error(400, "Invalid filename encoding");
                    }
                    if (!isSafeMediaFilename(decoded)) {
                        return HttpResponse.error(400, "Invalid or unsafe media filename");
                    }
                    if ("GET".equals(method)) {
                        return handler.handleFileDownload(decoded);
                    }
                    if ("DELETE".equals(method)) {
                        return handler.handleFileDelete(decoded);
                    }
                    return HttpResponse.error(405, "Method not allowed");
                }
                if ("POST".equals(method) && "/api/v1/system/haptic".equals(path)) {
                    return handler.handleSystemHaptic(body);
                }
                if ("POST".equals(method) && "/api/v1/system/reboot".equals(path)) {
                    return handler.handleSystemReboot(body);
                }
                if ("POST".equals(method) && "/api/v1/system/wifi".equals(path)) {
                    return handler.handleSystemWifi(body);
                }
                if ("POST".equals(method) && "/api/v1/system/power".equals(path)) {
                    return handler.handleSystemPower(body);
                }
                if ("GET".equals(method) && "/api/v1/a11y/tree".equals(path)) {
                    return handler.handleA11yTree();
                }
                if ("POST".equals(method) && "/api/v1/a11y/action".equals(path)) {
                    return handler.handleA11yAction(body);
                }
                return HttpResponse.error(404, "Unknown endpoint: " + path);
            } catch (Throwable t) {
                return HttpResponse.error(500, t.getMessage() == null ? "Internal error" : t.getMessage());
            }
        }

        private static String readAsciiLine(InputStream in, int maxLen) throws IOException {
            ByteArrayOutputStream buf = new ByteArrayOutputStream(128);
            int prev = -1;
            while (buf.size() < maxLen) {
                int b = in.read();
                if (b < 0) {
                    if (buf.size() == 0) return null;
                    break;
                }
                if (b == '\n') {
                    byte[] arr = buf.toByteArray();
                    int end = (prev == '\r' && arr.length > 0) ? arr.length - 1 : arr.length;
                    return new String(arr, 0, end, StandardCharsets.US_ASCII);
                }
                buf.write(b);
                prev = b;
            }
            return new String(buf.toByteArray(), StandardCharsets.US_ASCII);
        }

        private static byte[] readFully(InputStream in, int len) throws IOException {
            byte[] buf = new byte[len];
            int off = 0;
            while (off < len) {
                int n = in.read(buf, off, len - off);
                if (n < 0) throw new EOFException("Unexpected EOF reading HTTP body");
                off += n;
            }
            return buf;
        }

        private static void writeResponse(OutputStream out, HttpResponse resp) throws IOException {
            long contentLen = resp.streamFile != null ? resp.streamFile.length() : resp.body.length;
            String hdr = "HTTP/1.1 " + resp.status + " " + resp.reason + "\r\n"
                    + "Content-Type: " + resp.contentType + "\r\n"
                    + "Content-Length: " + contentLen + "\r\n"
                    + "Cache-Control: no-store\r\n"
                    + "Connection: close\r\n\r\n";
            out.write(hdr.getBytes(StandardCharsets.US_ASCII));
            if (resp.streamFile != null) {
                try (FileInputStream fis = new FileInputStream(resp.streamFile)) {
                    byte[] chunk = new byte[32 * 1024];
                    int n;
                    while ((n = fis.read(chunk)) != -1) {
                        out.write(chunk, 0, n);
                    }
                }
            } else if (resp.body.length > 0) {
                out.write(resp.body);
            }
            out.flush();
        }
    }
}
