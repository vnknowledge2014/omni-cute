import local.mike.autowirelessadb.OrlyV2Protocol;
import local.mike.autowirelessadb.PxdrProtocol;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Map;

public final class AgentProtocolTest {
    public static void main(String[] args) throws Exception {
        testJsonRoundTrip();
        testPxdrFrameRoundTrip();
        testOtpExtraction();
        testOgpsUnpacking();
        testFilenamesAndUrls();
        testOsecAndSecureUiProtocol();
        testAccessibilityServiceMerge();
        testOrlyV2ProtocolAndBridge();
        System.out.println("OK: AgentProtocolTest ALL PASSED");
    }

    private static void assertTrue(boolean cond, String msg) {
        if (!cond) throw new AssertionError("Assertion failed: " + msg);
    }

    private static void assertEquals(Object expected, Object actual, String msg) {
        if (expected == null ? actual != null : !expected.equals(actual)) {
            throw new AssertionError(msg + " (expected=" + expected + ", actual=" + actual + ")");
        }
    }

    private static void testJsonRoundTrip() {
        String tricky = "Chào \"Omni\" \\ test\nline2 {\"fake\":\"val\"}";
        String json = "{\"v\":2,\"id\":\"agent-1\",\"name\":\"" + PxdrProtocol.escapeJson(tricky)
                + "\",\"lat\":-10.762622,\"lon\":106.660172,\"canReply\":true,\"adbPort\":5555,\"nested\":{\"a\":1}}";
        Map<String, String> parsed = PxdrProtocol.parseJsonObject(json);
        assertEquals("2", parsed.get("v"), "beacon version");
        assertEquals("agent-1", PxdrProtocol.jsonStr(parsed, "id", ""), "id");
        assertEquals(tricky, PxdrProtocol.jsonStr(parsed, "name", ""), "tricky escaped name");
        assertTrue(Math.abs(PxdrProtocol.jsonDouble(parsed, "lat", 0.0) + 10.762622) < 1e-6, "negative lat");
        assertTrue(Math.abs(PxdrProtocol.jsonDouble(parsed, "lon", 0.0) - 106.660172) < 1e-6, "lon");
        assertTrue(PxdrProtocol.jsonBool(parsed, "canReply", false), "canReply");
        assertEquals(5555, PxdrProtocol.jsonInt(parsed, "adbPort", 0), "adbPort");
        assertEquals("", PxdrProtocol.jsonStr(parsed, "a", ""), "nested inner key must not leak");

        assertEquals("a\"b\nc", PxdrProtocol.unescapeJson("a\\\"b\\nc"), "unescapeJson");
        assertEquals("€", PxdrProtocol.unescapeJson("\\u20ac"), "unicode unescape");
    }

    private static void testPxdrFrameRoundTrip() throws Exception {
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        String meta = "{\"id\":\"p1\",\"name\":\"Pixel Fold\",\"os\":\"android\",\"notifKey\":\"0|com.msg|1|null|1000\",\"canReply\":true,\"otp\":\"482910\"}";
        byte[] icon = new byte[]{1, 2, 3, 4, 5, 6};
        PxdrProtocol.writeFrameHeader(bos, PxdrProtocol.KIND_NOTIF_POST, meta, icon.length);
        bos.write(icon);
        PxdrProtocol.writeOkay(bos);

        byte[] raw = bos.toByteArray();
        assertEquals(PxdrProtocol.MAGIC_PXDR, PxdrProtocol.getIntBE(raw, 0), "magic PXDR");
        assertEquals(PxdrProtocol.KIND_NOTIF_POST, raw[4], "kind NOTIF_POST");

        ByteArrayInputStream bis = new ByteArrayInputStream(raw);
        PxdrProtocol.FrameHeader hdr = PxdrProtocol.readFrameHeader(bis);
        assertEquals(PxdrProtocol.KIND_NOTIF_POST, hdr.kind, "decoded kind");
        assertEquals("Pixel Fold", PxdrProtocol.jsonStr(hdr.meta, "name", ""), "decoded name");
        assertEquals("482910", PxdrProtocol.jsonStr(hdr.meta, "otp", ""), "decoded otp");
        assertTrue(PxdrProtocol.jsonBool(hdr.meta, "canReply", false), "decoded canReply");
        assertEquals((long) icon.length, hdr.dataLen, "decoded dataLen");

        byte[] payload = new byte[(int) hdr.dataLen];
        PxdrProtocol.readExact(bis, payload, 0, payload.length);
        assertEquals((byte) 6, payload[5], "payload byte");

        byte[] okay = new byte[4];
        PxdrProtocol.readExact(bis, okay, 0, 4);
        assertEquals(PxdrProtocol.MAGIC_OKAY, PxdrProtocol.getIntBE(okay, 0), "magic OKAY");
    }

    private static void testOtpExtraction() {
        assertEquals("482910", PxdrProtocol.extractOtp("Mã OTP của bạn là: 482910 (hiệu lực 5 phút)"), "VI OTP");
        assertEquals("123456", PxdrProtocol.extractOtp("G-123456 is your Google verification code."), "Google G- OTP");
        assertEquals("849201", PxdrProtocol.extractOtp("FB-849201 is your confirmation code"), "FB- OTP");
        assertEquals("884422", PxdrProtocol.extractOtp("Year 2026 verification code 884422"), "skip year 2026");
        assertEquals("9042", PxdrProtocol.extractOtp("Use verification code 9042 to sign in."), "4-digit OTP");
        assertEquals("77889900", PxdrProtocol.extractOtp("Security token: 77889900"), "8-digit OTP");
        assertEquals("", PxdrProtocol.extractOtp("Hóa đơn 500000 VND ngày 2026-12-16"), "non-OTP invoice");
    }

    private static void testOgpsUnpacking() {
        byte[] pkt = new byte[16];
        PxdrProtocol.putIntBE(pkt, 0, PxdrProtocol.MAGIC_OGPS);
        PxdrProtocol.putIntBE(pkt, 4, 10_762_622);
        PxdrProtocol.putIntBE(pkt, 8, -106_660_172);
        int p3 = (12 & 0xFFFF) | ((275 & 0x1FF) << 16) | (1 << 31);
        PxdrProtocol.putIntBE(pkt, 12, p3);

        PxdrProtocol.OgpsFix fix = PxdrProtocol.parseOgpsPacket(pkt, 16);
        assertTrue(fix != null, "OGPS non-null");
        assertTrue(Math.abs(fix.lat - 10.762622) < 1e-6, "OGPS lat");
        assertTrue(Math.abs(fix.lon + 106.660172) < 1e-6, "OGPS lon");
        assertEquals(12.0f, fix.accMeters, "OGPS acc");
        assertEquals(275.0f, fix.bearingDeg, "OGPS bearing");
        assertTrue(fix.enabled, "OGPS enabled=true");

        int p3Off = (5 & 0xFFFF) | ((90 & 0x1FF) << 16);
        PxdrProtocol.putIntBE(pkt, 12, p3Off);
        PxdrProtocol.OgpsFix fixOff = PxdrProtocol.parseOgpsPacket(pkt, 16);
        assertTrue(fixOff != null && !fixOff.enabled, "OGPS enabled=false");
    }

    private static void testFilenamesAndUrls() {
        assertEquals("photo.png", PxdrProtocol.sanitizeFilename("../../etc/photo.png"), "sanitize path traversal");
        assertTrue(PxdrProtocol.isImageFilename("IMG_001.HEIC"), "HEIC image");
        assertTrue(PxdrProtocol.isVideoFilename("clip.mp4"), "MP4 video");
        assertTrue(!PxdrProtocol.isImageFilename("doc.pdf"), "PDF not image");
        assertTrue(PxdrProtocol.isSafeHttpUrl("https://example.com/a?b=1"), "valid https url");
        assertTrue(!PxdrProtocol.isSafeHttpUrl("javascript:alert(1)"), "reject javascript url");
        assertEquals("https://youtu.be/abc", PxdrProtocol.extractShareUrl("Check this https://youtu.be/abc"), "extract share url");
    }

    private static void testOsecAndSecureUiProtocol() throws Exception {
        byte[] pkt = new byte[16];
        PxdrProtocol.putIntBE(pkt, 0, PxdrProtocol.MAGIC_OSEC);
        PxdrProtocol.putIntBE(pkt, 4, 0b11); // secureScreen + keyguardLocked
        PxdrProtocol.putIntBE(pkt, 8, 1440);
        PxdrProtocol.putIntBE(pkt, 12, 2960);
        PxdrProtocol.OsecState osec = PxdrProtocol.parseOsecPacket(pkt, 16);
        assertTrue(osec != null, "OSEC parsed");
        assertTrue(osec.secureScreen, "OSEC secureScreen=true");
        assertTrue(osec.keyguardLocked, "OSEC keyguardLocked=true");
        assertEquals(1440, osec.dispW, "OSEC width");
        assertEquals(2960, osec.dispH, "OSEC height");

        PxdrProtocol.putIntBE(pkt, 4, 0b01);
        PxdrProtocol.OsecState secureOnly = PxdrProtocol.parseOsecPacket(pkt, 16);
        assertTrue(secureOnly != null && secureOnly.secureScreen && !secureOnly.keyguardLocked, "OSEC secure only");
        assertTrue(PxdrProtocol.parseOsecPacket(pkt, 12) == null, "short OSEC ignored");
        PxdrProtocol.putIntBE(pkt, 0, 0x12345678);
        assertTrue(PxdrProtocol.parseOsecPacket(pkt, 16) == null, "bad OSEC magic ignored");

        byte[] uiBody = "{\"secure\":true,\"locked\":true,\"nodes\":[]}".getBytes(StandardCharsets.UTF_8);
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        PxdrProtocol.writeFrameHeader(bos, PxdrProtocol.KIND_SECURE_UI, "{\"id\":\"a1\",\"name\":\"Pixel 3 XL\",\"os\":\"android\"}", uiBody.length);
        bos.write(uiBody);
        PxdrProtocol.writeOkay(bos);

        ByteArrayInputStream bis = new ByteArrayInputStream(bos.toByteArray());
        PxdrProtocol.FrameHeader uiHdr = PxdrProtocol.readFrameHeader(bis);
        assertEquals(PxdrProtocol.KIND_SECURE_UI, uiHdr.kind, "KIND_SECURE_UI == 11");
        byte[] readBody = new byte[(int) uiHdr.dataLen];
        PxdrProtocol.readExact(bis, readBody, 0, readBody.length);
        assertTrue(new String(readBody, StandardCharsets.UTF_8).contains("\"secure\":true"), "KIND_SECURE_UI body");
        byte[] ack = new byte[4];
        PxdrProtocol.readExact(bis, ack, 0, 4);
        assertEquals(PxdrProtocol.MAGIC_OKAY, PxdrProtocol.getIntBE(ack, 0), "KIND_SECURE_UI OKAY");

        byte[] secret = "123456".getBytes(StandardCharsets.UTF_8);
        ByteArrayOutputStream abos = new ByteArrayOutputStream();
        PxdrProtocol.writeFrameHeader(
                abos,
                PxdrProtocol.KIND_SECURE_UI_ACTION,
                "{\"id\":\"c1\",\"name\":\"Fold\",\"os\":\"android\",\"tcpPort\":5567,\"action\":\"set_text\",\"nodeId\":3,\"submit\":true}",
                secret.length
        );
        abos.write(secret);
        ByteArrayInputStream abis = new ByteArrayInputStream(abos.toByteArray());
        PxdrProtocol.FrameHeader actHdr = PxdrProtocol.readFrameHeader(abis);
        assertEquals(PxdrProtocol.KIND_SECURE_UI_ACTION, actHdr.kind, "KIND_SECURE_UI_ACTION == 12");
        assertEquals("set_text", PxdrProtocol.jsonStr(actHdr.meta, "action", ""), "action meta");
        assertEquals(3, PxdrProtocol.jsonInt(actHdr.meta, "nodeId", -1), "nodeId meta");
        assertEquals(5567, PxdrProtocol.jsonInt(actHdr.meta, "tcpPort", 0), "tcpPort meta");
        assertTrue(PxdrProtocol.jsonBool(actHdr.meta, "submit", false), "submit meta");
    }

    private static void testAccessibilityServiceMerge() {
        String full = "local.mike.autowirelessadb/local.mike.autowirelessadb.SecureUiAccessibilityService";
        String shortForm = PxdrProtocol.shortComponentForm(full);
        assertEquals("local.mike.autowirelessadb/.SecureUiAccessibilityService", shortForm, "short form");

        assertEquals(full, PxdrProtocol.mergeColonComponent("", full), "merge empty");
        assertEquals(
                "com.google.android.marvin.talkback/.TalkBackService:" + full,
                PxdrProtocol.mergeColonComponent("com.google.android.marvin.talkback/.TalkBackService", full),
                "preserve existing TalkBack"
        );
        assertEquals(
                "com.google.android.marvin.talkback/.TalkBackService:" + shortForm,
                PxdrProtocol.mergeColonComponent(
                        "com.google.android.marvin.talkback/.TalkBackService:" + shortForm,
                        full
                ),
                "deduplicate short equivalent"
        );
        assertTrue(PxdrProtocol.containsColonComponent(shortForm, full), "contains short");
        assertTrue(PxdrProtocol.containsColonComponent("a/.A:" + full, full), "contains full");
        assertTrue(!PxdrProtocol.containsColonComponent("com.other/.Svc", full), "does not match unrelated");
    }

    private static void testOrlyV2ProtocolAndBridge() throws Exception {
        // 1. Token hashing matches SHA-256("orly-v2-auth:" || token.trim()), [0;32] for blank
        byte[] zeroHash = OrlyV2Protocol.tokenHash("   ");
        assertEquals(32, zeroHash.length, "zero tokenHash length");
        assertTrue(Arrays.equals(new byte[32], zeroHash), "blank token must yield 32 zero bytes");

        byte[] th1 = OrlyV2Protocol.tokenHash("secret123");
        byte[] th2 = OrlyV2Protocol.tokenHash(" secret123 ");
        assertTrue(Arrays.equals(th1, th2), "trimmed tokenHash equality");
        byte[] expectedDigest = MessageDigest.getInstance("SHA-256")
                .digest("orly-v2-auth:secret123".getBytes(StandardCharsets.UTF_8));
        assertTrue(Arrays.equals(expectedDigest, th1), "SHA-256('orly-v2-auth:secret123') mismatch");

        // 2. REGISTER_AGENT wire format matches Rust/Swift byte-for-byte
        byte[] reg = OrlyV2Protocol.buildRegisterAgentPacket(th1, "pixel-3xl-1", "Pixel 3 XL", 5555, 5567);
        assertEquals(OrlyV2Protocol.MAGIC_ORLY, PxdrProtocol.getIntBE(reg, 0), "ORLY magic");
        assertEquals((byte) OrlyV2Protocol.VERSION_V2, reg[4], "ORLY version 2");
        assertEquals((byte) OrlyV2Protocol.CMD_REGISTER_AGENT, reg[5], "CMD_REGISTER_AGENT");
        assertEquals(44 + "pixel-3xl-1".length() + "Pixel 3 XL".length(), reg.length, "register packet length");
        int off = 38;
        assertEquals((byte) "pixel-3xl-1".length(), reg[off], "deviceId len");
        off += 1 + "pixel-3xl-1".length();
        assertEquals((byte) "Pixel 3 XL".length(), reg[off], "name len");
        off += 1 + "Pixel 3 XL".length();
        assertEquals(5555, ((reg[off] & 0xFF) << 8) | (reg[off + 1] & 0xFF), "adbPort BE");
        assertEquals(5567, ((reg[off + 2] & 0xFF) << 8) | (reg[off + 3] & 0xFF), "pxdrPort BE");

        // 3. ACCEPT_STREAM & open-stream payload parsing
        byte[] acc = OrlyV2Protocol.buildAcceptStreamPacket(th1, 0x0102030405060708L);
        assertEquals(46, acc.length, "ACCEPT_STREAM length");
        assertEquals((byte) OrlyV2Protocol.CMD_ACCEPT_STREAM, acc[5], "CMD_ACCEPT_STREAM");
        assertEquals(0x0102030405060708L, PxdrProtocol.getLongBE(acc, 38), "sessionId BE");

        byte[] openPayload = new byte[10];
        PxdrProtocol.putLongBE(openPayload, 0, 999_001L);
        openPayload[8] = (byte) (5555 >>> 8);
        openPayload[9] = (byte) (5555 & 0xFF);
        OrlyV2Protocol.OpenStreamRequest openReq = OrlyV2Protocol.parseOpenStreamPayload(openPayload);
        assertEquals(999_001L, openReq.sessionId, "parsed open sessionId");
        assertEquals(5555, openReq.targetPort, "parsed open targetPort");

        // 4. Port whitelist strictly allows adbPort & pxdrPort only
        assertTrue(OrlyV2Protocol.isPortWhitelisted(5555, 5555, 5567), "allow adbPort");
        assertTrue(OrlyV2Protocol.isPortWhitelisted(5567, 5555, 5567), "allow pxdrPort");
        assertTrue(!OrlyV2Protocol.isPortWhitelisted(22, 5555, 5567), "reject privileged port");
        assertTrue(!OrlyV2Protocol.isPortWhitelisted(8080, 5555, 5567), "reject arbitrary port");

        // 5. V1 request parser + loopback bidirectional splice
        ByteArrayOutputStream pingRaw = new ByteArrayOutputStream();
        byte[] ph = new byte[6];
        PxdrProtocol.putIntBE(ph, 0, OrlyV2Protocol.MAGIC_ORLY);
        ph[4] = OrlyV2Protocol.VERSION_V1;
        ph[5] = OrlyV2Protocol.CMD_PING_TARGET;
        pingRaw.write(ph);
        byte[] ipb = "127.0.0.1".getBytes(StandardCharsets.UTF_8);
        pingRaw.write(ipb.length);
        pingRaw.write(ipb);
        pingRaw.write((5555 >>> 8) & 0xFF);
        pingRaw.write(5555 & 0xFF);
        pingRaw.write((1200 >>> 8) & 0xFF);
        pingRaw.write(1200 & 0xFF);
        OrlyV2Protocol.V1Request v1Ping = OrlyV2Protocol.readV1Request(new ByteArrayInputStream(pingRaw.toByteArray()));
        assertEquals(OrlyV2Protocol.CMD_PING_TARGET, v1Ping.cmd, "v1 ping cmd");
        assertEquals("127.0.0.1", v1Ping.targetIp, "v1 ping ip");
        assertEquals(5555, v1Ping.targetPort, "v1 ping port");
        assertEquals(1200, v1Ping.timeoutMs, "v1 ping timeout");

        try (ServerSocket echoSrv = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
             ServerSocket bridgeSrv = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"))) {
            Thread echoAccept = new Thread(() -> {
                try (Socket s = echoSrv.accept()) {
                    InputStream in = s.getInputStream();
                    OutputStream out = s.getOutputStream();
                    byte[] b = new byte[64];
                    int n = in.read(b);
                    if (n > 0) out.write(b, 0, n);
                    out.flush();
                } catch (Throwable ignored) {}
            });
            echoAccept.setDaemon(true);
            echoAccept.start();

            Thread spliceSrv = new Thread(() -> {
                try {
                    Socket c = bridgeSrv.accept();
                    Socket l = new Socket("127.0.0.1", echoSrv.getLocalPort());
                    OrlyV2Protocol.spliceBidirectional(c, l);
                } catch (Throwable ignored) {}
            });
            spliceSrv.setDaemon(true);
            spliceSrv.start();

            try (Socket client = new Socket("127.0.0.1", bridgeSrv.getLocalPort())) {
                client.setSoTimeout(2000);
                client.getOutputStream().write("SPLICE_OK".getBytes(StandardCharsets.UTF_8));
                client.getOutputStream().flush();
                byte[] got = new byte[9];
                PxdrProtocol.readExact(client.getInputStream(), got, 0, 9);
                assertEquals("SPLICE_OK", new String(got, StandardCharsets.UTF_8), "bidirectional splice echo");
            }
        }
    }
}
