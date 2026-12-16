import local.mike.autowirelessadb.PxdrProtocol;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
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
}
