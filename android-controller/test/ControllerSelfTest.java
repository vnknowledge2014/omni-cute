import local.mike.pixel3controller.core.AdbCrypto;
import local.mike.pixel3controller.core.AdbPairingClient;
import local.mike.pixel3controller.core.AdbSpake2;
import local.mike.pixel3controller.core.AdbTcpClient;
import local.mike.pixel3controller.core.AdbX509Cert;
import local.mike.pixel3controller.core.AudioStreamClient;
import local.mike.pixel3controller.core.ContinuityPeer;
import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.ControlEventRing;
import local.mike.pixel3controller.core.CoordinateMapper;
import local.mike.pixel3controller.core.DismissedDeviceSet;
import local.mike.pixel3controller.core.GapA2aCore;
import local.mike.pixel3controller.core.GapHttpClient;
import local.mike.pixel3controller.core.PixelHardwareProfile;
import local.mike.pixel3controller.core.HappyEyeballsRacer;
import local.mike.pixel3controller.core.LanRelayClient;
import local.mike.pixel3controller.core.MdnsUnicastProbe;
import local.mike.pixel3controller.core.NetworkSocketBinder;
import local.mike.pixel3controller.core.OmniPairCode;
import local.mike.pixel3controller.core.OrlyV2Protocol;
import local.mike.pixel3controller.core.PxdrProtocol;
import local.mike.pixel3controller.core.QrCodeEncoder;
import local.mike.pixel3controller.core.ReedSolomonGf256;
import local.mike.pixel3controller.core.StreamVideoReader;
import local.mike.pixel3controller.core.UdpVideoReceiver;
import local.mike.pixel3controller.core.VideoBitstreamParser;
import local.mike.pixel3controller.core.VideoReassemblySlot;

import javax.crypto.Cipher;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLServerSocket;
import javax.net.ssl.SSLSocket;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.EOFException;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.math.BigInteger;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SignatureException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.interfaces.RSAPublicKey;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

public final class ControllerSelfTest {
    public static void main(String[] args) throws Exception {
        testAdbCrypto();
        testControlEventRing();
        testXorFecAndSequenceGate();
        testCauchyReedSolomonFec();
        testVideoBitstreamParserHevcAndH264();
        testV7ControlOpcodesAndExtendedUdpt();
        testAeronSelectiveIdrNackAndStatusReport();
        testCoordinateMapper();
        testCoordinateMapperRotations();
        testAudioStreamClientAndImaAdpcm();
        testAdbMockServerSyncAndControl();
        testNetworkBinderAndReconnectResilience();
        testContinuityPeerLoopback();
        testLanRelayClientAndAdbViaRelay();
        testStreamVideoReaderLocal0();
        testAudioStreamClientAdbStream();
        testLanRelayClientOrlyV2AndHandshake();
        testOmniPairCodeAndZxingRoundTrip();
        testHappyEyeballsRacer();
        testDismissedDeviceSet();
        testAgentPxdrJsonAndFrameRoundTrip();
        testAgentOtpOgpsFilenamesAndUrls();
        testAgentOsecAndAccessibilityMerge();
        testAgentOrlyV2ProtocolAndBridge();
        testAgentQrCodeEncoderVersionsAndZxingCrossCheck();
        testUnifiedDualRoleContinuityPeer();
        testMdnsUnicastProbeBuildAndParse();
        testAdbX509AndSpake2PairingAndStls();
        testGapA2aCoreAndHttpClient();
        testPixelHardwareProfileAndApplianceHttpServer();
        System.out.println("OK: Omni-Cute v8.2 Unified All-in-One tests ALL PASSED (Controller + Agent Protocol + Headless/Zero-ADB Appliance + Pixel Matrix + Dual-Role ContinuityPeer + Unicast-mDNS + Native SPAKE2/TLS1.3 Pairing & STLS + RS-FEC + ORLY v1/v2 + QR V1-V12 + DismissedDeviceSet + GapA2aCore/GapHttpClient)");
    }

    private static void assertTrue(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    private static void testAdbCrypto() throws Exception {
        File tmpDir = Files.createTempDirectory("adb-crypto-test").toFile();
        AdbCrypto c1 = AdbCrypto.loadOrCreate(tmpDir);
        AdbCrypto c2 = AdbCrypto.loadOrCreate(tmpDir);
        assertTrue(c1.getPublicKey().getModulus().equals(c2.getPublicKey().getModulus()), "Keypair persistence mismatch");

        RSAPublicKey pub = c1.getPublicKey();
        byte[] struct = AdbCrypto.encodeAdbPublicKeyStruct(pub);
        assertTrue(struct.length == 524, "Expected 524-byte ADB RSA struct, got " + struct.length);
        assertTrue(readIntLE(struct, 0) == 64, "words != 64");

        long n0inv = readIntLE(struct, 4) & 0xFFFFFFFFL;
        long n0 = readIntLE(struct, 8) & 0xFFFFFFFFL;
        assertTrue(((n0 * n0inv) & 0xFFFFFFFFL) == 0xFFFFFFFFL, "Montgomery n0inv check failed");

        BigInteger rrDecoded = BigInteger.ZERO;
        for (int i = 63; i >= 0; i--) {
            long limb = readIntLE(struct, 8 + 256 + i * 4) & 0xFFFFFFFFL;
            rrDecoded = rrDecoded.shiftLeft(32).or(BigInteger.valueOf(limb));
        }
        BigInteger expectedRR = BigInteger.ONE.shiftLeft(4096).mod(pub.getModulus());
        assertTrue(rrDecoded.equals(expectedRR), "R^2 mod N mismatch");
        assertTrue(readIntLE(struct, 520) == pub.getPublicExponent().intValue(), "exponent mismatch");

        byte[] payload = c1.encodeAdbPublicKeyPayload("pixel3-controller");
        String payloadStr = new String(payload, StandardCharsets.US_ASCII);
        assertTrue(payloadStr.endsWith(" pixel3-controller\0"), "pubkey suffix mismatch");

        byte[] token = new byte[20];
        for (int i = 0; i < 20; i++) token[i] = (byte) (i * 7 + 3);
        byte[] sig = c1.signToken(token);
        assertTrue(sig.length == 256, "RSA-2048 signature must be 256 bytes");

        Cipher verifyCipher = Cipher.getInstance("RSA/ECB/PKCS1Padding");
        verifyCipher.init(Cipher.DECRYPT_MODE, pub);
        byte[] recovered = verifyCipher.doFinal(sig);
        byte[] expectedDigestInfo = new byte[35];
        System.arraycopy(AdbCrypto.SHA1_ASN1_PREFIX, 0, expectedDigestInfo, 0, 15);
        System.arraycopy(token, 0, expectedDigestInfo, 15, 20);
        assertTrue(Arrays.equals(recovered, expectedDigestInfo), "Signature DigestInfo round-trip mismatch");
    }

    private static void testControlEventRing() {
        List<ControlEventRing.Event> drained = ControlEventRing.makeDrainList();
        List<ControlEventRing.Event> coalesced = ControlEventRing.makeDrainList();
        byte[][] txBufRef = new byte[][]{new byte[4096]};

        // 1. Touch drag conflation
        ControlEventRing r1 = new ControlEventRing();
        r1.push(1, ControlEventRing.CMD_DOWN, 1000, 2000, 0, null);
        r1.push(2, ControlEventRing.CMD_MOVE, 1100, 2100, 0, null);
        r1.push(3, ControlEventRing.CMD_MOVE, 1200, 2200, 0, null);
        r1.push(4, ControlEventRing.CMD_MOVE, 1300, 2300, 0, null);
        r1.push(5, ControlEventRing.CMD_UP, 1300, 2300, 0, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 3, "Expected 3 events after MOVE coalescing");
        assertTrue(coalesced.get(0).cmd == ControlEventRing.CMD_DOWN, "first != DOWN");
        assertTrue(coalesced.get(1).cmd == ControlEventRing.CMD_MOVE && coalesced.get(1).p1 == 1300 && coalesced.get(1).seq == 4, "coalesced MOVE mismatch");
        assertTrue(coalesced.get(2).cmd == ControlEventRing.CMD_UP, "last != UP");

        // 2. Scroll delta summation around discrete KEY barrier
        drained.clear();
        r1.push(10, ControlEventRing.CMD_SCROLL, 0x1000_1000, 100, -50, null);
        r1.push(11, ControlEventRing.CMD_SCROLL, 0x2000_2000, 250, 20, null);
        r1.push(12, ControlEventRing.CMD_KEY, 4, 2, 0, null);
        r1.push(13, ControlEventRing.CMD_SCROLL, 0x3000_3000, -40, 0, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 3, "Expected 3 events after SCROLL barrier check");
        assertTrue(coalesced.get(0).p2 == 350 && coalesced.get(0).p3 == -30, "scroll summation mismatch");
        assertTrue(coalesced.get(1).cmd == ControlEventRing.CMD_KEY, "KEY barrier lost");
        assertTrue(coalesced.get(2).p2 == -40, "trailing scroll mismatch");

        // 3. Pinch conflation + 300-event ring wrap-around + wire sizes
        drained.clear();
        r1.push(20, ControlEventRing.CMD_PINCH_DOWN, 1, 2, 0, null);
        r1.push(21, ControlEventRing.CMD_PINCH_MOVE, 3, 4, 0, null);
        r1.push(22, ControlEventRing.CMD_PINCH_MOVE, 5, 6, 0, null);
        r1.push(23, ControlEventRing.CMD_PINCH_UP, 5, 6, 0, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 3 && coalesced.get(1).p1 == 5 && coalesced.get(1).p2 == 6, "pinch coalescing failed");

        drained.clear();
        for (int i = 1; i <= 150; i++) r1.push(i, ControlEventRing.CMD_MOVE, i, i, 0, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 1 && coalesced.get(0).p1 == 150, "wrap batch 1 failed");

        drained.clear();
        for (int i = 151; i <= 300; i++) r1.push(i, ControlEventRing.CMD_KEY, i, 2, 0, null);
        r1.drain(drained);
        assertTrue(drained.size() == 150 && drained.get(0).seq == 151 && drained.get(149).seq == 300, "wrap batch 2 failed");

        drained.clear();
        r1.push(301, ControlEventRing.CMD_KEY, 3, 2, 0, null);
        r1.push(302, ControlEventRing.CMD_SET_CLIPBOARD, 3, 0, 0, new byte[]{0x61, 0x62, 0x63});
        int packedFold = (2208 & 0xFFFF) | ((1840 & 0xFFFF) << 16);
        r1.push(303, ControlEventRing.CMD_SET_VM_DISPLAY, packedFold, 420, 1, null);
        r1.drain(drained);
        int wireLen = ControlEventRing.serialize(drained, txBufRef);
        assertTrue(wireLen == 24 + 16 + 3 + 24, "wire size mismatch: " + wireLen);
        assertTrue(readIntBE(txBufRef[0], 43 + 8) == ControlEventRing.CMD_SET_VM_DISPLAY, "CMD_SET_VM_DISPLAY cmd mismatch");
        assertTrue((readIntBE(txBufRef[0], 43 + 12) & 0xFFFF) == 2208, "VM width unpack mismatch");
        assertTrue(((readIntBE(txBufRef[0], 43 + 12) >>> 16) & 0xFFFF) == 1840, "VM height unpack mismatch");
        assertTrue(readIntBE(txBufRef[0], 43 + 16) == 420, "VM dpi mismatch");
        assertTrue(readIntBE(txBufRef[0], 43 + 20) == 1, "VM enable flag mismatch");

        // 4. Audio & Orientation v4.0 commands + sync offset coalescing
        drained.clear();
        r1.push(304, ControlEventRing.CMD_SET_AUDIO_CONFIG, 1, 2, (45 & 0xFFFF) | (0x0D << 16), null);
        r1.push(305, ControlEventRing.CMD_SET_AUDIO_SYNC_OFFSET, 30, 0, 0, null);
        r1.push(306, ControlEventRing.CMD_SET_AUDIO_SYNC_OFFSET, 85, 0, 0, null);
        r1.push(307, ControlEventRing.CMD_SET_ORIENTATION, 3, 1, 0, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 3, "Expected sync offset coalescing -> 3 events");
        int v4Len = ControlEventRing.serialize(coalesced, txBufRef);
        assertTrue(v4Len == 72, "Expected 3 * 24B = 72B, got " + v4Len);
        assertTrue(readIntBE(txBufRef[0], 8) == ControlEventRing.CMD_SET_AUDIO_CONFIG, "cmd 20 mismatch");
        assertTrue(readIntBE(txBufRef[0], 24 + 8) == ControlEventRing.CMD_SET_AUDIO_SYNC_OFFSET
                && readIntBE(txBufRef[0], 24 + 12) == 85, "coalesced cmd 21 mismatch");
        assertTrue(readIntBE(txBufRef[0], 48 + 8) == ControlEventRing.CMD_SET_ORIENTATION
                && readIntBE(txBufRef[0], 48 + 12) == 3
                && readIntBE(txBufRef[0], 48 + 16) == 1, "cmd 22 mismatch");

        // 5. Aeron v5.0 commands (23/24/25) + CMD_RECEIVER_STATUS coalescing + IPv4 BE helpers
        assertTrue(ControlClient.parseIpv4BE("239.255.42.1") == ControlClient.DEFAULT_MCAST_GROUP_BE, "parseIpv4BE mismatch");
        assertTrue("239.255.42.1".equals(ControlClient.formatIpv4BE(ControlClient.DEFAULT_MCAST_GROUP_BE)), "formatIpv4BE mismatch");

        drained.clear();
        r1.push(308, ControlEventRing.CMD_RECEIVER_STATUS, 10 | (50 << 16), 5 | (12 << 16), 1 | (1 << 16), null);
        r1.push(309, ControlEventRing.CMD_RECEIVER_STATUS, 25 | (120 << 16), 18 | (12 << 16), 2 | (1 << 16), null);
        r1.push(310, ControlEventRing.CMD_NACK_IDR, 42, 3, 0x05, null);
        int mcastPorts = (5600 & 0xFFFF) | ((5601 & 0xFFFF) << 16);
        r1.push(311, ControlEventRing.CMD_SET_MULTICAST, 1, ControlClient.DEFAULT_MCAST_GROUP_BE, mcastPorts, null);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 3, "Expected CMD_RECEIVER_STATUS coalescing -> 3 events");
        int v5Len = ControlEventRing.serialize(coalesced, txBufRef);
        assertTrue(v5Len == 72, "Expected 3 * 24B = 72B, got " + v5Len);
        assertTrue(readIntBE(txBufRef[0], 8) == ControlEventRing.CMD_RECEIVER_STATUS
                && readIntBE(txBufRef[0], 12) == (25 | (120 << 16))
                && readIntBE(txBufRef[0], 16) == (18 | (12 << 16))
                && readIntBE(txBufRef[0], 20) == (2 | (1 << 16)), "coalesced cmd 23 mismatch");
        assertTrue(readIntBE(txBufRef[0], 24 + 8) == ControlEventRing.CMD_NACK_IDR
                && readIntBE(txBufRef[0], 24 + 12) == 42
                && readIntBE(txBufRef[0], 24 + 16) == 3
                && readIntBE(txBufRef[0], 24 + 20) == 0x05, "cmd 24 mismatch");
        assertTrue(readIntBE(txBufRef[0], 48 + 8) == ControlEventRing.CMD_SET_MULTICAST
                && readIntBE(txBufRef[0], 48 + 12) == 1
                && readIntBE(txBufRef[0], 48 + 16) == ControlClient.DEFAULT_MCAST_GROUP_BE
                && readIntBE(txBufRef[0], 48 + 20) == mcastPorts, "cmd 25 mismatch");

        // 6. Omni-Cute v6.0 commands (26/27/29/30), audio flags 0x10, HapticEvent, DeviceHealth signed fields
        assertTrue(ControlClient.buildAudioFlags(true, true, true, false) == 0x0D, "audio flags keepSys=false mismatch");
        assertTrue(ControlClient.buildAudioFlags(true, true, true, true) == 0x1D, "audio flags keepSys=true mismatch");

        ControlClient.HapticEvent he = ControlClient.HapticEvent.fromWords(
                ControlClient.HAPTIC_HEAVY_CLICK, (32 & 0xFFFF) | ((220 & 0xFF) << 16));
        assertTrue(he.kind == ControlClient.HAPTIC_HEAVY_CLICK && he.durationMs == 32 && he.intensity == 220,
                "HapticEvent decode mismatch");

        int dhW0 = (83 & 0xFF) | (1 << 8) | (((-45) & 0xFFFF) << 16);
        int dhW1 = ((-63) & 0xFF) | ((3 & 0x0F) << 8) | (1 << 12) | (1 << 13) | (1 << 14) | (1 << 15) | ((34 & 0xFF) << 16);
        int dhW2 = 1792;
        ControlClient.DeviceHealth dh = ControlClient.DeviceHealth.fromWords(dhW0, dhW1, dhW2);
        assertTrue(dh.batteryPct == 83 && dh.charging && dh.tempTenthsC == -45
                && Math.abs(dh.tempCelsius() - (-4.5f)) < 0.01f
                && dh.wifiRssi == -63 && dh.signalLevel == 3 && dh.screenOn
                && dh.keyguardLocked && dh.secureScreen && dh.interactive
                && dh.androidSdk == 34 && dh.freeRamMb == 1792,
                "DeviceHealth signed decode mismatch");

        assertTrue(ControlEventRing.isVariablePayloadCmd(ControlEventRing.CMD_TYPE_SECRET),
                "CMD_TYPE_SECRET must be variable text cmd");
        assertTrue(!ControlEventRing.isVariablePayloadCmd(ControlEventRing.CMD_WAKE_UNLOCK),
                "CMD_WAKE_UNLOCK must be fixed 24B cmd");

        byte[] wakeBytes = new byte[128];
        byte[] secretBytes = "s3cr3t!".getBytes(StandardCharsets.UTF_8);
        r1.push(310, ControlEventRing.CMD_TYPE_SECRET, secretBytes.length, 0, 0, secretBytes);
        r1.push(311, ControlEventRing.CMD_WAKE_UNLOCK, 0, 0, 0, null);
        drained.clear();
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        int wakeLen = ControlEventRing.serialize(coalesced, new byte[][]{wakeBytes});
        assertTrue(wakeLen == (16 + secretBytes.length) + 24
                && readIntBE(wakeBytes, 8) == ControlEventRing.CMD_TYPE_SECRET
                && readIntBE(wakeBytes, 16 + secretBytes.length + 8) == ControlEventRing.CMD_WAKE_UNLOCK,
                "CMD_TYPE_SECRET / CMD_WAKE_UNLOCK serialize mismatch");

        drained.clear();
        int lat1 = (int) Math.round(10.7769 * 1_000_000.0);
        int lon1 = (int) Math.round(106.7009 * 1_000_000.0);
        int locP3_1 = (12 & 0xFFFF) | ((90 & 0x1FF) << 16) | (1 << 31);
        int lat2 = (int) Math.round(-33.8688 * 1_000_000.0);
        int lon2 = (int) Math.round(151.2093 * 1_000_000.0);
        int locP3_2 = (5 & 0xFFFF) | ((275 & 0x1FF) << 16) | (1 << 31);
        r1.push(312, ControlEventRing.CMD_INJECT_LOCATION, lat1, lon1, locP3_1, null);
        r1.push(313, ControlEventRing.CMD_INJECT_LOCATION, lat2, lon2, locP3_2, null);

        byte[] pkgBytes = "com.example.chat\n0|com.example.chat|99".getBytes(StandardCharsets.UTF_8);
        byte[] dismissBytes = "0|com.example.chat|99".getBytes(StandardCharsets.UTF_8);
        byte[] commitBytes = "Xin chào Việt Nam 🇻🇳".getBytes(StandardCharsets.UTF_8);
        r1.push(314, ControlEventRing.CMD_LAUNCH_PACKAGE, pkgBytes.length, 0, 0, pkgBytes);
        r1.push(315, ControlEventRing.CMD_DISMISS_NOTIF, dismissBytes.length, 0, 0, dismissBytes);
        r1.push(316, ControlEventRing.CMD_COMMIT_TEXT, commitBytes.length, 0, 0, commitBytes);
        r1.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 4, "Expected CMD_INJECT_LOCATION coalescing -> 4 events, got " + coalesced.size());
        int v6Len = ControlEventRing.serialize(coalesced, txBufRef);
        int expectedV6Len = 24 + (16 + pkgBytes.length) + (16 + dismissBytes.length) + (16 + commitBytes.length);
        assertTrue(v6Len == expectedV6Len, "v6 wire length mismatch: " + v6Len + " != " + expectedV6Len);
        assertTrue(readIntBE(txBufRef[0], 8) == ControlEventRing.CMD_INJECT_LOCATION
                && readIntBE(txBufRef[0], 12) == lat2
                && readIntBE(txBufRef[0], 16) == lon2
                && readIntBE(txBufRef[0], 20) == locP3_2, "coalesced CMD_INJECT_LOCATION mismatch");
        assertTrue(readIntBE(txBufRef[0], 24 + 8) == ControlEventRing.CMD_LAUNCH_PACKAGE
                && readIntBE(txBufRef[0], 24 + 12) == pkgBytes.length, "CMD_LAUNCH_PACKAGE wire mismatch");
    }

    private static void testCauchyReedSolomonFec() throws Exception {
        // 1. GF(2^8) field axioms & Cauchy matrix non-zero entries
        for (int a = 1; a < 256; a++) {
            int inv = ReedSolomonGf256.gfInv(a);
            assertTrue(ReedSolomonGf256.gfMul(a, inv) == 1, "gfInv mismatch for " + a);
            assertTrue(ReedSolomonGf256.gfDiv(a, a) == 1, "gfDiv self mismatch for " + a);
            assertTrue(ReedSolomonGf256.gfMul(a, 0) == 0, "gfMul zero mismatch");
        }
        for (int p = 0; p < 4; p++) {
            for (int d = 0; d < 250; d++) {
                assertTrue(ReedSolomonGf256.cauchyCoeff(p, d) != 0, "Cauchy coeff zero at p=" + p + ", d=" + d);
            }
        }

        // 2. ReedSolomonGf256 1, 2, 3, and 4 consecutive burst losses + short tail chunks
        Random rng = new Random(0x7007L);
        int[] shardCounts = {1, 2, 4, 8, 17, 64, 250};
        for (int dataCount : shardCounts) {
            for (int fecCount = 1; fecCount <= 4; fecCount++) {
                byte[][] orig = new byte[dataCount][];
                int[] origLens = new int[dataCount];
                for (int d = 0; d < dataCount; d++) {
                    int len;
                    if (d == dataCount - 1) {
                        len = 1 + (d * 13 + fecCount * 7) % 73; // short variable tail shard
                    } else if (dataCount <= 8 && (d % 3 == 1)) {
                        len = 250 + d * 41;
                    } else {
                        len = VideoReassemblySlot.MAX_CHUNK_SIZE;
                    }
                    origLens[d] = len;
                    orig[d] = new byte[len];
                    rng.nextBytes(orig[d]);
                }

                byte[][] parity = ReedSolomonGf256.encode(orig, origLens, dataCount, fecCount);
                assertTrue(parity.length == fecCount, "RS parity count mismatch");

                int maxBurst = Math.min(fecCount, dataCount);
                for (int burst = 1; burst <= maxBurst; burst++) {
                    int[] startCandidates = {
                            0,
                            Math.max(0, dataCount / 2 - burst / 2),
                            dataCount - burst
                    };
                    for (int start : startCandidates) {
                        byte[][] rxData = new byte[dataCount][];
                        int[] rxLens = new int[dataCount];
                        for (int d = 0; d < dataCount; d++) {
                            if (d >= start && d < start + burst) {
                                rxData[d] = null;
                                rxLens[d] = -1;
                            } else {
                                rxData[d] = Arrays.copyOf(orig[d], origLens[d]);
                                rxLens[d] = origLens[d];
                            }
                        }
                        byte[][] rxParity = new byte[fecCount][];
                        for (int p = 0; p < fecCount; p++) {
                            rxParity[p] = Arrays.copyOf(parity[p], parity[p].length);
                        }
                        boolean ok = ReedSolomonGf256.decode(rxData, rxLens, dataCount, rxParity, null, fecCount);
                        assertTrue(ok, "RS decode failed dc=" + dataCount + " fc=" + fecCount
                                + " burst=" + burst + " start=" + start);
                        for (int d = 0; d < dataCount; d++) {
                            assertTrue(rxLens[d] == origLens[d], "RS recovered length mismatch at " + d);
                            assertTrue(Arrays.equals(rxData[d], orig[d]), "RS recovered payload mismatch at " + d);
                        }
                    }
                }
            }
        }

        // 3. VideoReassemblySlot in-place RS recovery for 1..4 consecutive burst losses + short tail (1342B parity)
        VideoReassemblySlot slot = new VideoReassemblySlot();
        byte[][] outRef = new byte[][]{new byte[64 * VideoReassemblySlot.MAX_CHUNK_SIZE]};
        int[] rsLens = new int[12];
        for (int i = 0; i < 11; i++) rsLens[i] = VideoReassemblySlot.MAX_CHUNK_SIZE;
        rsLens[11] = 23; // short tail chunk
        for (int burst = 1; burst <= 4; burst++) {
            int[] drops = new int[burst];
            for (int k = 0; k < burst; k++) {
                drops[k] = 12 - burst + k; // consecutive burst covering the 23B short tail
            }
            verifyRsBurstSlot(slot, outRef, 100 + burst, rsLens, 4, drops);
            for (int k = 0; k < burst; k++) {
                drops[k] = 3 + k; // middle consecutive burst
            }
            verifyRsBurstSlot(slot, outRef, 110 + burst, rsLens, 4, drops);
        }

        // 4. Verify dataCount > 250 falls back cleanly to legacy XOR FEC without FLAG_RS_FEC
        int[] big251 = new int[251];
        Arrays.fill(big251, VideoReassemblySlot.MAX_CHUNK_SIZE);
        big251[250] = 97;
        verifyBurstFec(slot, outRef, 199, big251, 4, new int[]{247, 248, 249, 250});

        // 5. UdpVideoReceiver end-to-end RS-FEC + HEVC/AV1/Camera flags + DSCP check
        List<byte[]> rxFrames = new ArrayList<>();
        List<Integer> rxCodecs = new ArrayList<>();
        List<Boolean> rxCamera = new ArrayList<>();
        List<UdpVideoReceiver.Telemetry> rxTelem = new ArrayList<>();

        UdpVideoReceiver rx = new UdpVideoReceiver(0, new UdpVideoReceiver.Listener() {
            @Override
            public void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey) {}

            @Override
            public void onVideoFrame(
                    byte[] data, int length, int vidW, int vidH,
                    boolean isConfig, boolean isKey, int codecId, boolean isCameraStream
            ) {
                rxFrames.add(Arrays.copyOf(data, length));
                rxCodecs.add(codecId);
                rxCamera.add(isCameraStream);
            }

            @Override public void onRequestIDR() {}

            @Override
            public void onTelemetry(UdpVideoReceiver.Telemetry telemetry) {
                rxTelem.add(telemetry);
            }
        }, null);
        try {
            int dscp = rx.getAppliedDscpTrafficClass();
            assertTrue(dscp == 0,
                    "Expected AC_BE DSCP TOS 0, got: " + dscp);

            // Frame 1: HEVC + Camera + RS-FEC with 12 chunks (11*1340 + 23B tail), drop 4 consecutive [3,4,5,6]
            byte[][] f1Chunks = new byte[12][];
            int[] f1Lens = new int[12];
            ByteArrayOutputStream f1Expected = new ByteArrayOutputStream();
            for (int i = 0; i < 12; i++) {
                int len = (i == 11) ? 23 : VideoReassemblySlot.MAX_CHUNK_SIZE;
                f1Lens[i] = len;
                f1Chunks[i] = new byte[len];
                rng.nextBytes(f1Chunks[i]);
                if (i == 0) {
                    f1Chunks[0][0] = 0; f1Chunks[0][1] = 0; f1Chunks[0][2] = 0; f1Chunks[0][3] = 1;
                    f1Chunks[0][4] = 0x40; f1Chunks[0][5] = 0x01; // HEVC VPS
                }
                f1Expected.write(f1Chunks[i]);
            }
            byte[][] f1Parities = ReedSolomonGf256.encode(f1Chunks, f1Lens, 12, 4);
            assertTrue(f1Parities[0].length == VideoReassemblySlot.MAX_RS_FEC_PAYLOAD,
                    "Expected 1342B RS parity payload, got " + f1Parities[0].length);

            int f1Flags = UdpVideoReceiver.FLAG_CONFIG | UdpVideoReceiver.FLAG_KEYFRAME
                    | UdpVideoReceiver.FLAG_CODEC_HEVC | UdpVideoReceiver.FLAG_CAMERA_STREAM;
            long tNs = 1_000_000_000L;
            for (int i = 0; i < 12; i++) {
                if (i >= 3 && i <= 6) continue;
                rx.feedRawPacketForTest(makeUdpPkt(1, i, 12, f1Flags, 4, f1Lens[i], f1Chunks[i]), tNs);
            }
            for (int p = 0; p < 4; p++) {
                rx.feedRawPacketForTest(
                        makeUdpPkt(1, 12 + p, 12, f1Flags | UdpVideoReceiver.FLAG_FEC | UdpVideoReceiver.FLAG_RS_FEC,
                                4, f1Parities[p].length, f1Parities[p]),
                        tNs
                );
            }
            assertTrue(rxFrames.size() == 1 && Arrays.equals(rxFrames.get(0), f1Expected.toByteArray()),
                    "UdpVideoReceiver RS-FEC frame 1 recovery mismatch");
            assertTrue(rxCodecs.get(0) == UdpVideoReceiver.CODEC_HEVC && rxCamera.get(0),
                    "Frame 1 HEVC/Camera flags mismatch");
            assertTrue(rx.getRsFecRecoveredTotal() == 1L, "Expected rsFecRecoveredTotal == 1");

            // Frame 2: HEVC P-frame, 8 chunks (7*1340 + 19B tail), lose tail + 3 preceding [4,5,6,7]
            byte[][] f2Chunks = new byte[8][];
            int[] f2Lens = new int[8];
            ByteArrayOutputStream f2Expected = new ByteArrayOutputStream();
            for (int i = 0; i < 8; i++) {
                int len = (i == 7) ? 19 : VideoReassemblySlot.MAX_CHUNK_SIZE;
                f2Lens[i] = len;
                f2Chunks[i] = new byte[len];
                rng.nextBytes(f2Chunks[i]);
                f2Expected.write(f2Chunks[i]);
            }
            byte[][] f2Parities = ReedSolomonGf256.encode(f2Chunks, f2Lens, 8, 4);
            tNs += 16_000_000L;
            for (int i = 0; i < 4; i++) {
                rx.feedRawPacketForTest(makeUdpPkt(2, i, 8, UdpVideoReceiver.FLAG_CODEC_HEVC, 4, f2Lens[i], f2Chunks[i]), tNs);
            }
            for (int p = 0; p < 4; p++) {
                rx.feedRawPacketForTest(
                        makeUdpPkt(2, 8 + p, 8,
                                UdpVideoReceiver.FLAG_CODEC_HEVC | UdpVideoReceiver.FLAG_FEC | UdpVideoReceiver.FLAG_RS_FEC,
                                4, f2Parities[p].length, f2Parities[p]),
                        tNs
                );
            }
            assertTrue(rxFrames.size() == 2 && Arrays.equals(rxFrames.get(1), f2Expected.toByteArray()),
                    "UdpVideoReceiver RS-FEC frame 2 tail burst recovery mismatch");
            assertTrue(rx.getRsFecRecoveredTotal() == 2L, "Expected rsFecRecoveredTotal == 2");

            // Frame 3: AV1 frame without FLAG_RS_FEC uses legacy XOR fallback cleanly
            byte[] a0 = new byte[]{0x12, 0x00, 0x0A, 0x10, 0x20, 0x30};
            byte[] a1 = new byte[]{0x44, 0x55, 0x66};
            byte[] aXor = new byte[a0.length];
            for (int b = 0; b < a0.length; b++) {
                aXor[b] = (byte) (a0[b] ^ (b < a1.length ? a1[b] : 0));
            }
            tNs += 16_000_000L;
            rx.feedRawPacketForTest(makeUdpPkt(3, 0, 2, UdpVideoReceiver.FLAG_CODEC_AV1, 1, a0.length, a0), tNs);
            rx.feedRawPacketForTest(makeUdpPkt(3, 2, 2, UdpVideoReceiver.FLAG_CODEC_AV1 | UdpVideoReceiver.FLAG_FEC, 1, a0.length ^ a1.length, aXor), tNs);
            assertTrue(rxFrames.size() == 3 && rxCodecs.get(2) == UdpVideoReceiver.CODEC_AV1 && !rxCamera.get(2),
                    "AV1 XOR fallback delivery mismatch");
            assertTrue(rx.getFecTotal() == 3L && rx.getRsFecRecoveredTotal() == 2L,
                    "FEC/RS-FEC counters mismatch");

            tNs += 1_100_000_000L;
            rx.feedRawPacketForTest(new byte[0], tNs);
            assertTrue(!rxTelem.isEmpty(), "Expected telemetry emission");
            UdpVideoReceiver.Telemetry lastT = rxTelem.get(rxTelem.size() - 1);
            assertTrue(lastT.rsFecRecovered == 2L && lastT.activeCodec == UdpVideoReceiver.CODEC_AV1,
                    "Telemetry v7 fields mismatch");
        } finally {
            rx.stop();
        }
    }

    private static void verifyRsBurstSlot(
            VideoReassemblySlot slot,
            byte[][] outRef,
            long seq,
            int[] lens,
            int fecCount,
            int[] drops
    ) {
        Random rng = new Random(seq * 1337L + 99L);
        byte[][] chunks = new byte[lens.length][];
        ByteArrayOutputStream orig = new ByteArrayOutputStream();
        for (int i = 0; i < lens.length; i++) {
            chunks[i] = new byte[lens[i]];
            rng.nextBytes(chunks[i]);
            orig.write(chunks[i], 0, lens[i]);
        }
        byte[][] parities = ReedSolomonGf256.encode(chunks, lens, lens.length, fecCount);
        slot.begin(seq, lens.length, fecCount, UdpVideoReceiver.FLAG_RS_FEC | UdpVideoReceiver.FLAG_CODEC_HEVC, 1080, 2160, 0L);
        boolean[] dropFlags = new boolean[lens.length];
        for (int d : drops) dropFlags[d] = true;
        for (int i = 0; i < lens.length; i++) {
            if (!dropFlags[i]) slot.storeDataChunk(i, chunks[i], 0, lens[i]);
        }
        for (int p = 0; p < fecCount; p++) {
            slot.storeFecChunk(p, parities[p].length, parities[p], 0, parities[p].length);
        }
        assertTrue(slot.tryCompleteInPlace() && slot.wasLastFecRecovered() && slot.wasLastRsFecRecovered(),
                "RS VideoReassemblySlot failed for seq=" + seq);
        int len = slot.copyAssembledBytes(outRef);
        byte[] expected = orig.toByteArray();
        assertTrue(len == expected.length, "RS VideoReassemblySlot length mismatch");
        for (int i = 0; i < len; i++) {
            assertTrue(outRef[0][i] == expected[i], "RS VideoReassemblySlot byte mismatch at " + i);
        }
        slot.reset();
    }

    private static void testVideoBitstreamParserHevcAndH264() {
        // HEVC Annex-B frame: VPS (32 -> 0x40), SPS (33 -> 0x42), PPS (34 -> 0x44), IDR_W_RADL (19 -> 0x26)
        byte[] hevcIdrFrame = new byte[]{
                0, 0, 0, 1, 0x40, 0x01, 0x0C, 0x01,
                0, 0, 0, 1, 0x42, 0x01, 0x01, 0x02, 0x20,
                0, 0, 0, 1, 0x44, 0x01, (byte) 0xC1,
                0, 0, 1, 0x26, 0x01, (byte) 0xAF, 0x11
        };
        VideoBitstreamParser.ParsedFrame hevcIdr = VideoBitstreamParser.parseFrame(
                hevcIdrFrame, hevcIdrFrame.length, UdpVideoReceiver.CODEC_HEVC, true, false);
        assertTrue(hevcIdr.vpsWithStart != null && (hevcIdr.vpsWithStart[4] & 0xFF) == 0x40, "HEVC VPS parse mismatch");
        assertTrue(hevcIdr.spsWithStart != null && (hevcIdr.spsWithStart[4] & 0xFF) == 0x42, "HEVC SPS parse mismatch");
        assertTrue(hevcIdr.ppsWithStart != null && (hevcIdr.ppsWithStart[4] & 0xFF) == 0x44, "HEVC PPS parse mismatch");
        assertTrue(hevcIdr.hasIDR && hevcIdr.hasSlice, "HEVC IDR_W_RADL detection mismatch");
        byte[] csd0 = VideoBitstreamParser.concat(hevcIdr.vpsWithStart, hevcIdr.spsWithStart, hevcIdr.ppsWithStart);
        assertTrue(csd0.length == hevcIdr.vpsWithStart.length + hevcIdr.spsWithStart.length + hevcIdr.ppsWithStart.length,
                "HEVC csd-0 concat mismatch");

        // HEVC non-IRAP P-slice (TRAIL_R = 1 -> 0x02) + AUD (35 -> 0x46)
        byte[] hevcPFrame = new byte[]{0, 0, 0, 1, 0x46, 0x01, 0x10, 0, 0, 0, 1, 0x02, 0x01, 0x55};
        VideoBitstreamParser.ParsedFrame hevcP = VideoBitstreamParser.parseFrame(
                hevcPFrame, hevcPFrame.length, UdpVideoReceiver.CODEC_HEVC, false, false);
        assertTrue(!hevcP.hasIDR && hevcP.hasSlice, "HEVC P-frame slice detection mismatch");

        // H.264 Annex-B SPS (7 -> 0x67), PPS (8 -> 0x68), IDR (5 -> 0x65)
        byte[] avcFrame = new byte[]{
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A,
                0, 0, 0, 1, 0x68, (byte) 0xEE, 0x3C,
                0, 0, 0, 1, 0x65, (byte) 0x88, (byte) 0x84
        };
        VideoBitstreamParser.ParsedFrame avc = VideoBitstreamParser.parseFrame(
                avcFrame, avcFrame.length, UdpVideoReceiver.CODEC_H264, true, false);
        assertTrue(avc.spsWithStart != null && avc.ppsWithStart != null && avc.hasIDR && avc.hasSlice,
                "H.264 NALU parse mismatch");
    }

    private static void testV7ControlOpcodesAndExtendedUdpt() {
        assertTrue(ControlEventRing.isVariablePayloadCmd(ControlEventRing.CMD_SET_VIRTUAL_DISPLAY),
                "CMD_SET_VIRTUAL_DISPLAY must be variable-text");
        assertTrue(!ControlEventRing.isVariablePayloadCmd(ControlEventRing.CMD_SET_VIDEO_CODEC),
                "CMD_SET_VIDEO_CODEC must be fixed 24B");
        assertTrue(!ControlEventRing.isVariablePayloadCmd(ControlEventRing.CMD_SET_THERMAL_POLICY),
                "CMD_SET_THERMAL_POLICY must be fixed 24B");

        ControlEventRing ring = new ControlEventRing();
        List<ControlEventRing.Event> drained = ControlEventRing.makeDrainList();
        List<ControlEventRing.Event> coalesced = ControlEventRing.makeDrainList();
        byte[][] txBufRef = new byte[][]{new byte[4096]};

        int featMask = ControlClient.buildCodecFeatureMask(true, true, true, true, true);
        assertTrue(featMask == 0x1F, "Codec featureMask mismatch: " + featMask);
        ring.push(1, ControlEventRing.CMD_SET_VIDEO_CODEC, ControlClient.VIDEO_CODEC_HEVC, featMask, 0, null);
        byte[] vdBytes = "1|1080|2160|420|com.android.settings".getBytes(StandardCharsets.UTF_8);
        ring.push(2, ControlEventRing.CMD_SET_VIRTUAL_DISPLAY, vdBytes.length, 0, 0, vdBytes);
        ring.push(3, ControlEventRing.CMD_SET_CAMERA_STREAM, ControlClient.CAMERA_STREAM_REAR, (1280 & 0xFFFF) | (720 << 16), 30, null);
        ring.push(4, ControlEventRing.CMD_GAMEPAD_EVENT, ControlClient.GAMEPAD_KIND_AXES, ((-12345 & 0xFFFF) << 16) | (20000 & 0xFFFF), ((32767 & 0xFFFF) << 16) | ((-32767) & 0xFFFF), null);
        ring.push(5, ControlEventRing.CMD_SET_THERMAL_POLICY, 400, 1, 0, null);
        ring.push(6, ControlEventRing.CMD_SET_RELAY_TARGET, ControlClient.parseIpv4BE("192.168.42.129"), 5570, 0, null);

        ring.drain(drained);
        ControlEventRing.coalesce(drained, coalesced);
        assertTrue(coalesced.size() == 6, "Expected 6 v7 events");
        int wireLen = ControlEventRing.serialize(coalesced, txBufRef);
        int expectedLen = 24 + (16 + vdBytes.length) + 24 + 24 + 24 + 24;
        assertTrue(wireLen == expectedLen, "v7 opcodes serialized length mismatch: " + wireLen + " != " + expectedLen);

        byte[] b = txBufRef[0];
        assertTrue(readIntBE(b, 8) == ControlEventRing.CMD_SET_VIDEO_CODEC
                && readIntBE(b, 12) == ControlClient.VIDEO_CODEC_HEVC
                && readIntBE(b, 16) == 0x1F, "CMD_SET_VIDEO_CODEC wire mismatch");
        int off = 24;
        assertTrue(readIntBE(b, off + 8) == ControlEventRing.CMD_SET_VIRTUAL_DISPLAY
                && readIntBE(b, off + 12) == vdBytes.length
                && "1|1080|2160|420|com.android.settings".equals(
                        new String(b, off + 16, vdBytes.length, StandardCharsets.UTF_8)),
                "CMD_SET_VIRTUAL_DISPLAY wire mismatch");
        off += 16 + vdBytes.length;
        assertTrue(readIntBE(b, off + 8) == ControlEventRing.CMD_SET_CAMERA_STREAM
                && readIntBE(b, off + 12) == ControlClient.CAMERA_STREAM_REAR
                && readIntBE(b, off + 20) == 30, "CMD_SET_CAMERA_STREAM wire mismatch");
        off += 24;
        assertTrue(readIntBE(b, off + 8) == ControlEventRing.CMD_GAMEPAD_EVENT
                && readIntBE(b, off + 12) == ControlClient.GAMEPAD_KIND_AXES,
                "CMD_GAMEPAD_EVENT wire mismatch");
        off += 24;
        assertTrue(readIntBE(b, off + 8) == ControlEventRing.CMD_SET_THERMAL_POLICY
                && readIntBE(b, off + 12) == 400
                && readIntBE(b, off + 16) == 1, "CMD_SET_THERMAL_POLICY wire mismatch");
        off += 24;
        assertTrue(readIntBE(b, off + 8) == ControlEventRing.CMD_SET_RELAY_TARGET
                && "192.168.42.129".equals(ControlClient.formatIpv4BE(readIntBE(b, off + 12)))
                && readIntBE(b, off + 16) == 5570, "CMD_SET_RELAY_TARGET wire mismatch");

        // Extended UDPT w1 bit-unpacking verification
        int w0 = 8400;
        int w1 = (ControlClient.FEC_HIGH & 0x03)
                | ((ControlClient.VIDEO_CODEC_HEVC & 0x03) << 2)
                | 0x10 // rsFecActive
                | 0x20 // thermalThrottled
                | 0x40 // vrrIdle
                | 0x80 // virtualDisplayActive
                | (19 << 8);
        int w2 = 1 | (5600 << 8) | (24 << 24);
        int w3 = ControlClient.DEFAULT_MCAST_GROUP_BE;
        ControlClient.TransportStats ts = ControlClient.TransportStats.fromWords(w0, w1, w2, w3);
        assertTrue(ts.appliedBitrateKbps == 8400
                && ts.fecLevel == ControlClient.FEC_HIGH
                && ts.activeCodec == ControlClient.VIDEO_CODEC_HEVC
                && "HEVC".equals(ts.codecLabel())
                && ts.rsFecActive
                && ts.thermalThrottled
                && ts.vrrIdle
                && ts.virtualDisplayActive
                && ts.nackRetransmits == 19
                && ts.multicastActive
                && ts.multicastVideoPort == 5600
                && ts.pacingUsPerPkt == 24,
                "Extended UDPT v7 TransportStats unpack mismatch");
    }

    private static void testXorFecAndSequenceGate() throws Exception {
        VideoReassemblySlot slot = new VideoReassemblySlot();
        byte[][] outRef = new byte[][]{new byte[64 * VideoReassemblySlot.MAX_CHUNK_SIZE]};

        verifyBurstFec(slot, outRef, 42, new int[]{777}, 1, new int[]{0});
        verifyBurstFec(slot, outRef, 43, new int[]{1340, 1340, 1340, 517}, 2, new int[]{1, 2});
        verifyBurstFec(slot, outRef, 44, new int[]{1340, 1340, 1340, 517}, 2, new int[]{2, 3});
        int[] big = new int[16];
        for (int i = 0; i < 15; i++) big[i] = 1340;
        big[15] = 433;
        verifyBurstFec(slot, outRef, 45, big, 4, new int[]{5, 6, 7, 8});
        verifyBurstFec(slot, outRef, 46, big, 4, new int[]{12, 13, 14, 15});

        AtomicInteger emitted = new AtomicInteger(0);
        AtomicInteger idrReqs = new AtomicInteger(0);
        UdpVideoReceiver rx = new UdpVideoReceiver(false, new UdpVideoReceiver.Listener() {
            @Override
            public void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey) {
                emitted.incrementAndGet();
            }

            @Override
            public void onRequestIDR() {
                idrReqs.incrementAndGet();
            }

            @Override
            public void onTelemetry(UdpVideoReceiver.Telemetry telemetry) {}
        });

        byte[] idrBody = new byte[]{0, 0, 0, 1, 0x65, 1, 2, 3, 4};
        byte[] pBody = new byte[]{0, 0, 0, 1, 0x41, 9, 8, 7};

        long tNs = 1_000_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(1, 0, 1, UdpVideoReceiver.FLAG_CONFIG | UdpVideoReceiver.FLAG_KEYFRAME, 1, idrBody.length, idrBody), tNs);
        assertTrue(emitted.get() == 1, "seq 1 IDR not emitted");

        tNs += 16_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(2, 0, 1, 0, 1, pBody.length, pBody), tNs);
        assertTrue(emitted.get() == 2, "seq 2 P-frame not emitted");

        // seq 3 lost (1 of 4)
        tNs += 16_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(3, 0, 4, 0, 2, 4, new byte[]{1, 2, 3, 4}), tNs);

        // seq 4 P-frame must hold & NOT corrupt decoder
        tNs += 5_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(4, 0, 1, 0, 1, pBody.length, pBody), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(4, 1, 1, UdpVideoReceiver.FLAG_FEC, 1, pBody.length, pBody), tNs);
        assertTrue(emitted.get() == 2, "seq 4 emitted across gap!");

        tNs += 110_000_000L;
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(emitted.get() == 2 && idrReqs.get() >= 1 && rx.getCorruptGapsPrevented() >= 1, "stale gap recovery didn't trigger");

        // seq 5 ignored while unsynced
        tNs += 16_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(5, 0, 1, 0, 1, pBody.length, pBody), tNs);
        assertTrue(emitted.get() == 2, "seq 5 emitted while unsynced");

        // seq 6 fresh 2-chunk IDR preserved across +30ms prune
        tNs += 20_000_000L;
        byte[] h1 = Arrays.copyOfRange(idrBody, 0, 4);
        byte[] h2 = Arrays.copyOfRange(idrBody, 4, idrBody.length);
        rx.feedRawPacketForTest(makeUdpPkt(6, 0, 2, UdpVideoReceiver.FLAG_KEYFRAME, 1, h1.length, h1), tNs);
        tNs += 30_000_000L;
        rx.feedRawPacketForTest(new byte[0], tNs);
        tNs += 5_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(6, 1, 2, UdpVideoReceiver.FLAG_KEYFRAME, 1, h2.length, h2), tNs);
        assertTrue(emitted.get() == 3, "fresh seq 6 IDR lost during prune");

        for (int s = 7; s <= 26; s++) {
            tNs += 16_000_000L;
            rx.feedRawPacketForTest(makeUdpPkt(s, 0, 1, 0, 1, pBody.length, pBody), tNs);
        }
        assertTrue(emitted.get() == 23, "16-slot ring wrap-around emitted=" + emitted.get());
    }

    private static void verifyBurstFec(
            VideoReassemblySlot slot,
            byte[][] outRef,
            long seq,
            int[] lens,
            int fecCount,
            int[] drops
    ) {
        int total = 0;
        for (int l : lens) total += l;
        byte[] orig = new byte[total];
        byte[][] chunks = new byte[lens.length][];
        int pos = 0;
        for (int i = 0; i < lens.length; i++) {
            chunks[i] = new byte[lens[i]];
            for (int b = 0; b < lens[i]; b++) {
                chunks[i][b] = (byte) ((b * 31 + i * 17 + 7) & 0xFF);
            }
            System.arraycopy(chunks[i], 0, orig, pos, lens[i]);
            pos += lens[i];
        }
        byte[][] fecBufs = new byte[fecCount][VideoReassemblySlot.MAX_CHUNK_SIZE];
        int[] fecLenXors = new int[fecCount];
        int[] fecMaxLens = new int[fecCount];
        for (int i = 0; i < chunks.length; i++) {
            int g = i % fecCount;
            for (int b = 0; b < chunks[i].length; b++) fecBufs[g][b] ^= chunks[i][b];
            fecLenXors[g] ^= chunks[i].length;
            fecMaxLens[g] = Math.max(fecMaxLens[g], chunks[i].length);
        }

        slot.begin(seq, lens.length, fecCount, 0, 928, 1920, 0L);
        boolean[] dropFlags = new boolean[lens.length];
        for (int d : drops) dropFlags[d] = true;
        for (int i = 0; i < chunks.length; i++) {
            if (!dropFlags[i]) slot.storeDataChunk(i, chunks[i], 0, chunks[i].length);
        }
        for (int g = 0; g < fecCount; g++) {
            if (fecMaxLens[g] > 0) slot.storeFecChunk(g, fecLenXors[g], fecBufs[g], 0, fecMaxLens[g]);
        }
        assertTrue(slot.tryCompleteInPlace() && slot.wasLastFecRecovered(), "FEC failed for seq=" + seq);
        int len = slot.copyAssembledBytes(outRef);
        assertTrue(len == orig.length, "FEC length mismatch");
        for (int i = 0; i < len; i++) {
            assertTrue(outRef[0][i] == orig[i], "FEC payload mismatch at " + i);
        }
        slot.reset();
    }

    private static void testAeronSelectiveIdrNackAndStatusReport() throws Exception {
        List<long[]> nacks = new ArrayList<>();
        List<int[]> statusReports = new ArrayList<>();
        List<byte[]> frames = new ArrayList<>();
        AtomicInteger idrReqs = new AtomicInteger(0);

        UdpVideoReceiver rx = new UdpVideoReceiver(false, new UdpVideoReceiver.Listener() {
            @Override
            public void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey) {
                frames.add(Arrays.copyOf(data, length));
            }

            @Override
            public void onRequestIDR() {
                idrReqs.incrementAndGet();
            }

            @Override
            public void onTelemetry(UdpVideoReceiver.Telemetry telemetry) {}

            @Override
            public void onNackIDR(long frameSeq, int baseFragIdx, int missingMask32) {
                nacks.add(new long[]{frameSeq, baseFragIdx, missingMask32});
            }

            @Override
            public void onStatusReport(int lossPermille, int fecPermille, int jitterMs, int nackDelta) {
                statusReports.add(new int[]{lossPermille, fecPermille, jitterMs, nackDelta});
            }
        });

        // 1. Selective IDR NAK on 5-chunk IDR when chunks 1 & 3 (same odd FEC group) are missing
        byte[][] idrChunks = new byte[5][];
        ByteArrayOutputStream expectedIdr10 = new ByteArrayOutputStream();
        for (int i = 0; i < 5; i++) {
            int len = (i < 4) ? 64 : 33;
            idrChunks[i] = new byte[len];
            for (int b = 0; b < len; b++) {
                idrChunks[i][b] = (byte) ((i * 23 + b * 7 + 5) & 0xFF);
            }
            if (i == 0) {
                idrChunks[0][0] = 0; idrChunks[0][1] = 0; idrChunks[0][2] = 0; idrChunks[0][3] = 1; idrChunks[0][4] = 0x65;
            }
            expectedIdr10.write(idrChunks[i]);
        }
        byte[][] fec2 = new byte[2][64];
        int[] fecLenXors = new int[2];
        int[] fecMaxLens = new int[2];
        for (int i = 0; i < 5; i++) {
            int g = i % 2;
            for (int b = 0; b < idrChunks[i].length; b++) fec2[g][b] ^= idrChunks[i][b];
            fecLenXors[g] ^= idrChunks[i].length;
            fecMaxLens[g] = Math.max(fecMaxLens[g], idrChunks[i].length);
        }

        long tNs = 1_000_000_000L;
        int keyFlags = UdpVideoReceiver.FLAG_CONFIG | UdpVideoReceiver.FLAG_KEYFRAME;
        rx.feedRawPacketForTest(makeUdpPkt(10, 0, 5, keyFlags, 2, idrChunks[0].length, idrChunks[0]), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(10, 2, 5, keyFlags, 2, idrChunks[2].length, idrChunks[2]), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(10, 4, 5, keyFlags, 2, idrChunks[4].length, idrChunks[4]), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(10, 5, 5, keyFlags | UdpVideoReceiver.FLAG_FEC, 2, fecLenXors[0], Arrays.copyOf(fec2[0], fecMaxLens[0])), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(10, 6, 5, keyFlags | UdpVideoReceiver.FLAG_FEC, 2, fecLenXors[1], Arrays.copyOf(fec2[1], fecMaxLens[1])), tNs);

        assertTrue(nacks.size() == 1, "Expected immediate Selective IDR NAK on incomplete FEC/tail, got " + nacks.size());
        assertTrue(nacks.get(0)[0] == 10L && nacks.get(0)[1] == 1L && nacks.get(0)[2] == 5L,
                "IDR NAK bitmap mismatch: seq=" + nacks.get(0)[0] + " base=" + nacks.get(0)[1] + " mask=" + nacks.get(0)[2]);

        // Cooldown 18ms check + max 2 retries check
        tNs += 10_000_000L;
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(nacks.size() == 1, "NAK cooldown 18ms violated");

        tNs += 10_000_000L; // +20ms from first NAK
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(nacks.size() == 2, "Expected 2nd NAK retry after 18ms cooldown");

        tNs += 25_000_000L;
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(nacks.size() == 2, "Expected max 2 NAK retries per frameSeq");

        // Feed FLAG_RETRANSMIT chunks 1 & 3 -> complete frame & increment nackRecovered
        int retxFlags = keyFlags | UdpVideoReceiver.FLAG_RETRANSMIT;
        rx.feedRawPacketForTest(makeUdpPkt(10, 1, 5, retxFlags, 2, idrChunks[1].length, idrChunks[1]), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(10, 3, 5, retxFlags, 2, idrChunks[3].length, idrChunks[3]), tNs);
        assertTrue(frames.size() == 1 && Arrays.equals(frames.get(0), expectedIdr10.toByteArray()),
                "Retransmitted IDR frame assembly mismatch");
        assertTrue(rx.getNackRecoveredTotal() == 1L, "Expected nackRecoveredTotal == 1");

        // 2. Age >= 12ms NAK trigger when tail chunks drop
        tNs += 16_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(11, 0, 3, UdpVideoReceiver.FLAG_KEYFRAME, 1, idrChunks[0].length, idrChunks[0]), tNs);
        tNs += 6_000_000L;
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(nacks.size() == 2, "NAK must not fire before 12ms when tail not seen");

        tNs += 7_000_000L; // age = 13ms >= 12ms
        rx.feedRawPacketForTest(new byte[0], tNs);
        assertTrue(nacks.size() == 3, "Expected NAK after >= 12ms age");
        assertTrue(nacks.get(2)[0] == 11L && nacks.get(2)[1] == 1L && nacks.get(2)[2] == 3L,
                "Tail-loss NAK bitmap mismatch");

        rx.feedRawPacketForTest(makeUdpPkt(11, 1, 3, UdpVideoReceiver.FLAG_KEYFRAME | UdpVideoReceiver.FLAG_RETRANSMIT, 1, idrChunks[1].length, idrChunks[1]), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(11, 2, 3, UdpVideoReceiver.FLAG_KEYFRAME | UdpVideoReceiver.FLAG_RETRANSMIT, 1, idrChunks[2].length, idrChunks[2]), tNs);
        assertTrue(frames.size() == 2 && rx.getNackRecoveredTotal() == 2L, "Second retransmitted IDR failed");

        // 3. 200ms StatusReport metrics (FEC recovery, jitter, dropped frame loss)
        byte[] pBody = new byte[]{0, 0, 0, 1, 0x41, 9, 8, 7, 6, 5};
        // Seq 12 via FEC recovery (2 chunks, drop chunk 0, feed chunk 1 + FEC)
        tNs += 16_000_000L;
        byte[] c0 = Arrays.copyOfRange(pBody, 0, 5);
        byte[] c1 = Arrays.copyOfRange(pBody, 5, 10);
        byte[] pFec = new byte[5];
        for (int b = 0; b < 5; b++) pFec[b] = (byte) (c0[b] ^ c1[b]);
        rx.feedRawPacketForTest(makeUdpPkt(12, 1, 2, 0, 1, c1.length, c1), tNs);
        rx.feedRawPacketForTest(makeUdpPkt(12, 2, 2, UdpVideoReceiver.FLAG_FEC, 1, c0.length ^ c1.length, pFec), tNs);

        // Seq 13 & 14 with jittered intervals (30ms then 12ms then 40ms)
        tNs += 30_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(13, 0, 1, 0, 1, pBody.length, pBody), tNs);
        tNs += 12_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(14, 0, 1, 0, 1, pBody.length, pBody), tNs);

        // Seq 15 incomplete P-frame overwritten by Seq 16 IDR -> creates 1 dropped frame in status window
        tNs += 40_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(15, 0, 2, 0, 1, c0.length, c0), tNs);
        tNs += 20_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(16, 0, 1, UdpVideoReceiver.FLAG_KEYFRAME, 1, idrChunks[0].length, idrChunks[0]), tNs);
        tNs += 20_000_000L;
        rx.feedRawPacketForTest(makeUdpPkt(17, 0, 1, 0, 1, pBody.length, pBody), tNs);

        // Advance beyond 200ms since tNs0=1_000_000_000L (currently 1_212_000_000L)
        assertTrue(!statusReports.isEmpty(), "Expected 200ms onStatusReport emission");
        int[] sr = statusReports.get(statusReports.size() - 1);
        assertTrue(sr[0] > 0 && sr[1] > 0 && sr[2] > 0 && sr[3] >= 1,
                "Expected non-zero loss/fec/jitter/nack in onStatusReport, got " + Arrays.toString(sr));

        // 4. Real UDP socket burst-drain loopback check + Multicast socket constructor smoke check
        CountDownLatch udpBurstLatch = new CountDownLatch(1);
        AtomicReference<byte[]> gotBurstFrame = new AtomicReference<>();
        UdpVideoReceiver burstRx = new UdpVideoReceiver(0, new UdpVideoReceiver.Listener() {
            @Override
            public void onAnnexBFrame(byte[] d, int l, int w, int h, boolean c, boolean k) {
                gotBurstFrame.set(Arrays.copyOf(d, l));
                udpBurstLatch.countDown();
            }

            @Override public void onRequestIDR() {}
            @Override public void onTelemetry(UdpVideoReceiver.Telemetry t) {}
        }, null);
        burstRx.start();
        try (DatagramSocket txSock = new DatagramSocket(0)) {
            InetAddress lo = InetAddress.getByName("127.0.0.1");
            for (int i = 0; i < 5; i++) {
                byte[] pkt = makeUdpPkt(1, i, 5, keyFlags, 2, idrChunks[i].length, idrChunks[i]);
                txSock.send(new DatagramPacket(pkt, pkt.length, lo, burstRx.localPort));
            }
            assertTrue(udpBurstLatch.await(3, TimeUnit.SECONDS), "UDP burst drain loopback timeout");
            assertTrue(Arrays.equals(gotBurstFrame.get(), expectedIdr10.toByteArray()),
                    "UDP burst drain assembled bytes mismatch");
        } finally {
            burstRx.stop();
        }

        try {
            UdpVideoReceiver mRx = UdpVideoReceiver.forMulticast("239.255.42.1", 15600, null, new UdpVideoReceiver.Listener() {
                @Override public void onAnnexBFrame(byte[] d, int l, int w, int h, boolean c, boolean k) {}
                @Override public void onRequestIDR() {}
                @Override public void onTelemetry(UdpVideoReceiver.Telemetry t) {}
            });
            assertTrue(mRx.isMulticast && mRx.localPort == 15600, "Multicast receiver port mismatch");
            mRx.stop();

            AudioStreamClient aRx = AudioStreamClient.forMulticast("239.255.42.1", 15601, null, null);
            assertTrue(aRx.isMulticast && aRx.localPort == 15601, "Multicast audio port mismatch");
            aRx.stop();
        } catch (IOException ignoredInSandbox) {
            // Host sandbox without multicast route may reject IP_ADD_MEMBERSHIP; Android Wi-Fi has full multicast
        }
    }

    private static void testCoordinateMapper() {
        float portraitAspect = 1440f / 2960f;
        CoordinateMapper.VideoRect pRect = CoordinateMapper.computeVideoRect(1080, 2220, portraitAspect);
        CoordinateMapper.NormPoint center = CoordinateMapper.mapTouchToNormalized(540f, 1110f, 1080, 2220, portraitAspect);
        assertTrue(center.inside && Math.abs(center.nx - 32768) <= 1 && Math.abs(center.ny - 32768) <= 1, "portrait center mismatch");

        CoordinateMapper.NormPoint topLeft = CoordinateMapper.mapTouchToNormalized(pRect.x, pRect.y, 1080, 2220, portraitAspect);
        assertTrue(topLeft.inside && topLeft.nx == 0 && topLeft.ny == 0, "top-left must be (0,0)");

        CoordinateMapper.NormPoint bottomRight = CoordinateMapper.mapTouchToNormalized(
                pRect.x + pRect.width, pRect.y + pRect.height, 1080, 2220, portraitAspect);
        assertTrue(bottomRight.inside && bottomRight.nx == 65535 && bottomRight.ny == 65535, "bottom-right must be (65535,65535)");

        CoordinateMapper.NormPoint letterbox = CoordinateMapper.mapTouchToNormalized(20f, 500f, 1500, 1000, portraitAspect);
        assertTrue(!letterbox.inside, "outside letterbox should be inside=false");

        // Pixel Fold outer screen 1:1 VM fit (1080x2092)
        float foldOuterAspect = 1080f / 2092f;
        CoordinateMapper.VideoRect outerRect = CoordinateMapper.computeVideoRect(1080, 2092, foldOuterAspect);
        assertTrue(Math.abs(outerRect.x) < 1f && Math.abs(outerRect.y) < 1f
                && Math.abs(outerRect.width - 1080f) < 1f && Math.abs(outerRect.height - 2092f) < 1f,
                "Fold outer VM 1:1 fill mismatch");

        // Pixel Fold inner unfolded screen 1:1 VM fit (2208x1840)
        float foldInnerAspect = 2208f / 1840f;
        CoordinateMapper.VideoRect innerRect = CoordinateMapper.computeVideoRect(2208, 1840, foldInnerAspect);
        assertTrue(Math.abs(innerRect.x) < 1f && Math.abs(innerRect.y) < 1f
                && Math.abs(innerRect.width - 2208f) < 1f && Math.abs(innerRect.height - 1840f) < 1f,
                "Fold inner VM 1:1 fill mismatch");
        CoordinateMapper.NormPoint innerBR = CoordinateMapper.mapTouchToNormalized(2208f, 1840f, 2208, 1840, foldInnerAspect);
        assertTrue(innerBR.inside && innerBR.nx == 65535 && innerBR.ny == 65535, "Fold inner corner mismatch");

        // 16px-aligned VM full-bleed snap (0px hairline black bars within 3% tolerance)
        float tol = CoordinateMapper.DEFAULT_VM_SNAP_TOLERANCE;
        CoordinateMapper.VideoRect snapOuterHi = CoordinateMapper.computeVideoRect(1080, 2092, 992f / 1920f, tol);
        assertTrue(snapOuterHi.x == 0f && snapOuterHi.y == 0f
                && snapOuterHi.width == 1080f && snapOuterHi.height == 2092f,
                "Fold outer 992x1920 snap mismatch");

        CoordinateMapper.VideoRect snapOuterMid = CoordinateMapper.computeVideoRect(1080, 2092, 736f / 1440f, tol);
        assertTrue(snapOuterMid.x == 0f && snapOuterMid.y == 0f
                && snapOuterMid.width == 1080f && snapOuterMid.height == 2092f,
                "Fold outer 736x1440 snap mismatch");
        CoordinateMapper.NormPoint snapOuterTL = CoordinateMapper.mapTouchToNormalized(0f, 0f, 1080, 2092, 736f / 1440f, tol);
        CoordinateMapper.NormPoint snapOuterBR = CoordinateMapper.mapTouchToNormalized(1080f, 2092f, 1080, 2092, 736f / 1440f, tol);
        assertTrue(snapOuterTL.inside && snapOuterTL.nx == 0 && snapOuterTL.ny == 0, "Snap outer top-left mismatch");
        assertTrue(snapOuterBR.inside && snapOuterBR.nx == 65535 && snapOuterBR.ny == 65535, "Snap outer bottom-right mismatch");

        CoordinateMapper.VideoRect snapInner1920 = CoordinateMapper.computeVideoRect(2208, 1840, 1920f / 1600f, tol);
        assertTrue(snapInner1920.x == 0f && snapInner1920.y == 0f
                && snapInner1920.width == 2208f && snapInner1920.height == 1840f,
                "Fold inner 1920x1600 snap mismatch");

        // Native 1440x2960 on unfolded 2208x1840 must still letterbox cleanly even with snap tolerance
        CoordinateMapper.VideoRect nativeOnUnfolded = CoordinateMapper.computeVideoRect(2208, 1840, portraitAspect, tol);
        assertTrue(nativeOnUnfolded.width < 1100f && nativeOnUnfolded.x > 500f,
                "Native 1440x2960 stretched unexpectedly on unfolded screen: w=" + nativeOnUnfolded.width + " x=" + nativeOnUnfolded.x);
    }

    private static void testCoordinateMapperRotations() {
        float portraitAspect = 1440f / 2960f;
        assertTrue(Math.abs(CoordinateMapper.effectiveAspect(portraitAspect, 0) - portraitAspect) < 1e-5f, "rot0 aspect");
        assertTrue(Math.abs(CoordinateMapper.effectiveAspect(portraitAspect, 1) - (2960f / 1440f)) < 1e-5f, "rot1 aspect swap");
        assertTrue(Math.abs(CoordinateMapper.effectiveAspect(portraitAspect, 2) - portraitAspect) < 1e-5f, "rot2 aspect");
        assertTrue(Math.abs(CoordinateMapper.effectiveAspect(portraitAspect, 3) - (2960f / 1440f)) < 1e-5f, "rot3 aspect swap");

        // When rotated 90deg on landscape 2208x1840, displayed rect must be wider than tall
        CoordinateMapper.VideoRect r90 = CoordinateMapper.computeVideoRect(2208, 1840, portraitAspect, 0f, 1);
        assertTrue(r90.width > r90.height && Math.abs(r90.width - 2208f) < 1f, "rot1 rect should fill width on landscape");

        for (int rot = 0; rot < 4; rot++) {
            CoordinateMapper.VideoRect rect = CoordinateMapper.computeVideoRect(2208, 1840, portraitAspect, 0f, rot);
            CoordinateMapper.NormPoint center = CoordinateMapper.mapTouchToNormalized(
                    rect.x + rect.width * 0.5f, rect.y + rect.height * 0.5f, 2208, 1840, portraitAspect, 0f, rot);
            assertTrue(center.inside && Math.abs(center.nx - 32768) <= 1 && Math.abs(center.ny - 32768) <= 1,
                    "center mismatch at rot=" + rot);

            CoordinateMapper.NormPoint tl = CoordinateMapper.mapTouchToNormalized(rect.x, rect.y, 2208, 1840, portraitAspect, 0f, rot);
            CoordinateMapper.NormPoint tr = CoordinateMapper.mapTouchToNormalized(rect.x + rect.width, rect.y, 2208, 1840, portraitAspect, 0f, rot);
            CoordinateMapper.NormPoint bl = CoordinateMapper.mapTouchToNormalized(rect.x, rect.y + rect.height, 2208, 1840, portraitAspect, 0f, rot);
            CoordinateMapper.NormPoint br = CoordinateMapper.mapTouchToNormalized(rect.x + rect.width, rect.y + rect.height, 2208, 1840, portraitAspect, 0f, rot);
            assertTrue(tl.inside && tr.inside && bl.inside && br.inside, "corners must be inside at rot=" + rot);

            if (rot == 0) {
                assertTrue(tl.nx == 0 && tl.ny == 0 && tr.nx == 65535 && tr.ny == 0
                        && bl.nx == 0 && bl.ny == 65535 && br.nx == 65535 && br.ny == 65535, "rot0 corners mismatch");
            } else if (rot == 1) {
                assertTrue(tl.nx == 0 && tl.ny == 65535 && tr.nx == 0 && tr.ny == 0
                        && bl.nx == 65535 && bl.ny == 65535 && br.nx == 65535 && br.ny == 0, "rot1 corners mismatch");
            } else if (rot == 2) {
                assertTrue(tl.nx == 65535 && tl.ny == 65535 && tr.nx == 0 && tr.ny == 65535
                        && bl.nx == 65535 && bl.ny == 0 && br.nx == 0 && br.ny == 0, "rot2 corners mismatch");
            } else {
                assertTrue(tl.nx == 65535 && tl.ny == 0 && tr.nx == 65535 && tr.ny == 65535
                        && bl.nx == 0 && bl.ny == 0 && br.nx == 0 && br.ny == 65535, "rot3 corners mismatch");
            }
        }

        // Outside letterbox check for rotated portrait (top/bottom bars on 1080x2092)
        CoordinateMapper.NormPoint outLetterbox = CoordinateMapper.mapTouchToNormalized(540f, 10f, 1080, 2092, portraitAspect, 0f, 1);
        assertTrue(!outLetterbox.inside, "top letterbox bar at rot=1 should have inside=false");

        // Scroll delta rotation (Android +H=right, +V=up -> source frame)
        CoordinateMapper.ScrollDelta s0 = CoordinateMapper.rotateScrollDelta(100, -250, 0);
        CoordinateMapper.ScrollDelta s1 = CoordinateMapper.rotateScrollDelta(100, -250, 1);
        CoordinateMapper.ScrollDelta s2 = CoordinateMapper.rotateScrollDelta(100, -250, 2);
        CoordinateMapper.ScrollDelta s3 = CoordinateMapper.rotateScrollDelta(100, -250, 3);
        assertTrue(s0.hDelta == 100 && s0.vDelta == -250, "scroll rot0");
        assertTrue(s1.hDelta == 250 && s1.vDelta == 100, "scroll rot1");
        assertTrue(s2.hDelta == -100 && s2.vDelta == 250, "scroll rot2");
        assertTrue(s3.hDelta == -250 && s3.vDelta == -100, "scroll rot3");
    }

    private static void testAudioStreamClientAndImaAdpcm() throws Exception {
        // 1. Stereo 48kHz 10ms (480 frames) IMA-ADPCM round-trip SNR > 28dB
        int stereoFrames = 480;
        short[] srcStereo = new short[stereoFrames * 2];
        for (int f = 0; f < stereoFrames; f++) {
            srcStereo[f * 2] = (short) Math.round(14000.0 * Math.sin(2.0 * Math.PI * 440.0 * f / 48000.0));
            srcStereo[f * 2 + 1] = (short) Math.round(12000.0 * Math.sin(2.0 * Math.PI * 880.0 * f / 48000.0));
        }
        byte[] encStereo = new byte[AudioStreamClient.ImaAdpcmDecoder.maxEncodedBytes(stereoFrames, 2)];
        int encLen = AudioStreamClient.ImaAdpcmDecoder.encodeBlock(srcStereo, stereoFrames, 2, encStereo, 0);
        assertTrue(encLen == 8 + 479, "stereo ADPCM encoded size mismatch: " + encLen);
        assertTrue(encStereo[3] == 0 && encStereo[7] == 0, "stereo ADPCM header pad bytes must be 0");

        short[] decStereo = new short[stereoFrames * 2];
        int decFrames = AudioStreamClient.ImaAdpcmDecoder.decodeBlock(encStereo, 0, encLen, 2, decStereo);
        assertTrue(decFrames == stereoFrames, "stereo decoded frames mismatch: " + decFrames);
        double snrStereo = computeSnrDb(srcStereo, decStereo, stereoFrames * 2);
        assertTrue(snrStereo > 28.0, "stereo ADPCM SNR too low: " + snrStereo);

        // 2. Mono 16kHz 10ms (160 frames) IMA-ADPCM round-trip SNR > 28dB
        int monoFrames = 160;
        short[] srcMono = new short[monoFrames];
        for (int f = 0; f < monoFrames; f++) {
            srcMono[f] = (short) Math.round(13000.0 * Math.sin(2.0 * Math.PI * 520.0 * f / 16000.0));
        }
        byte[] encMono = new byte[AudioStreamClient.ImaAdpcmDecoder.maxEncodedBytes(monoFrames, 1)];
        int encMonoLen = AudioStreamClient.ImaAdpcmDecoder.encodeBlock(srcMono, monoFrames, 1, encMono, 0);
        assertTrue(encMonoLen == 4 + 80, "mono ADPCM encoded size mismatch: " + encMonoLen);
        short[] decMono = new short[monoFrames];
        int decMonoFrames = AudioStreamClient.ImaAdpcmDecoder.decodeBlock(encMono, 0, encMonoLen, 1, decMono);
        assertTrue(decMonoFrames == monoFrames, "mono decoded frames mismatch: " + decMonoFrames);
        double snrMono = computeSnrDb(srcMono, decMono, monoFrames);
        assertTrue(snrMono > 28.0, "mono ADPCM SNR too low: " + snrMono);

        // 3. Audio packet header (AUDS / AUDU 20B BE) parse & round-trip
        byte[] pkt = new byte[AudioStreamClient.HEADER_SIZE + encLen];
        AudioStreamClient.writeHeader(
                pkt, 0,
                AudioStreamClient.MAGIC_AUDS,
                42,
                12345,
                AudioStreamClient.CODEC_IMA_ADPCM,
                2,
                480,
                encLen,
                AudioStreamClient.STREAM_CALL,
                AudioStreamClient.FLAG_SOURCE_MUTED
        );
        System.arraycopy(encStereo, 0, pkt, AudioStreamClient.HEADER_SIZE, encLen);
        AudioStreamClient.AudioHeader hdr = AudioStreamClient.parseHeader(pkt, 0, pkt.length);
        assertTrue(hdr != null
                && hdr.magic == AudioStreamClient.MAGIC_AUDS
                && hdr.seq == 42L
                && hdr.ptsMs == 12345L
                && hdr.codec == AudioStreamClient.CODEC_IMA_ADPCM
                && hdr.channels == 2
                && hdr.sampleRateDiv100 == 480
                && hdr.sampleRateHz == 48000
                && hdr.payloadLen == encLen
                && hdr.streamKind == AudioStreamClient.STREAM_CALL
                && hdr.flags == AudioStreamClient.FLAG_SOURCE_MUTED,
                "AudioHeader AUDS round-trip mismatch");

        // 4. Jitter buffer >60ms drift clamping via feedRawPacketForTest
        AudioStreamClient jitterClient = new AudioStreamClient(false, null, null);
        for (int seq = 1; seq <= 10; seq++) {
            byte[] burst = new byte[AudioStreamClient.HEADER_SIZE + encLen];
            AudioStreamClient.writeHeader(
                    burst, 0,
                    AudioStreamClient.MAGIC_AUDS,
                    seq,
                    seq * 10,
                    AudioStreamClient.CODEC_IMA_ADPCM,
                    2,
                    480,
                    encLen,
                    AudioStreamClient.STREAM_MEDIA,
                    0
            );
            System.arraycopy(encStereo, 0, burst, AudioStreamClient.HEADER_SIZE, encLen);
            jitterClient.feedRawPacketForTest(burst, burst.length);
        }
        assertTrue(jitterClient.getJitterBuffer().getQueuedMs() <= AudioStreamClient.JITTER_MAX_MS,
                "Jitter buffer exceeded 60ms cap: " + jitterClient.getJitterBuffer().getQueuedMs());
        assertTrue(jitterClient.getJitterBuffer().getDroppedDriftFrames() > 0,
                "Expected drift drop count > 0 on 100ms burst");
        jitterClient.stop();

        // 5. Real UDP loopback AudioStreamClient: streamKind MEDIA -> CALL dynamic sink switch + AUDU uplink
        List<Integer> observedKinds = new ArrayList<>();
        CountDownLatch callSinkLatch = new CountDownLatch(1);
        AtomicInteger playedSamplesTotal = new AtomicInteger(0);
        AudioStreamClient udpClient = new AudioStreamClient(true, new AudioStreamClient.AudioOutputSink() {
            @Override
            public void onFormatChanged(int sampleRateHz, int channels, int streamKind) {
                synchronized (observedKinds) {
                    observedKinds.add(streamKind);
                }
                if (streamKind == AudioStreamClient.STREAM_CALL) {
                    callSinkLatch.countDown();
                }
            }

            @Override
            public void writePcm16(short[] pcm, int sampleCount, int sampleRateHz, int channels, int streamKind) {
                playedSamplesTotal.addAndGet(sampleCount);
            }

            @Override
            public void onIdle() {}

            @Override
            public void close() {}
        }, null);
        udpClient.start();

        try (DatagramSocket peerSock = new DatagramSocket(0)) {
            peerSock.setSoTimeout(2000);
            InetAddress lo = InetAddress.getByName("127.0.0.1");

            // Send 3 MEDIA packets (30ms >= 20ms prime threshold), then 3 CALL packets
            for (int s = 1; s <= 6; s++) {
                int kind = (s <= 3) ? AudioStreamClient.STREAM_MEDIA : AudioStreamClient.STREAM_CALL;
                byte[] udpPkt = new byte[AudioStreamClient.HEADER_SIZE + encLen];
                AudioStreamClient.writeHeader(
                        udpPkt, 0,
                        AudioStreamClient.MAGIC_AUDS,
                        s,
                        s * 10,
                        AudioStreamClient.CODEC_IMA_ADPCM,
                        2,
                        480,
                        encLen,
                        kind,
                        0
                );
                System.arraycopy(encStereo, 0, udpPkt, AudioStreamClient.HEADER_SIZE, encLen);
                peerSock.send(new DatagramPacket(udpPkt, udpPkt.length, lo, udpClient.localPort));
                Thread.sleep(6L);
            }
            assertTrue(callSinkLatch.await(3, TimeUnit.SECONDS), "AudioOutputSink never switched to STREAM_CALL");
            synchronized (observedKinds) {
                assertTrue(observedKinds.size() >= 2
                        && observedKinds.get(0) == AudioStreamClient.STREAM_MEDIA
                        && observedKinds.get(observedKinds.size() - 1) == AudioStreamClient.STREAM_CALL,
                        "Expected MEDIA -> CALL sink switch, got " + observedKinds);
            }
            assertTrue(playedSamplesTotal.get() >= stereoFrames * 2, "Played PCM sample count too small");

            // Symmetric AUDU uplink back to peerSock
            assertTrue(udpClient.sendUplinkPcm16(srcMono, monoFrames, 1, 16000, true), "sendUplinkPcm16 failed");
            byte[] rxUplink = new byte[512];
            DatagramPacket upDp = new DatagramPacket(rxUplink, rxUplink.length);
            peerSock.receive(upDp);
            AudioStreamClient.AudioHeader upHdr = AudioStreamClient.parseHeader(rxUplink, 0, upDp.getLength());
            assertTrue(upHdr != null && upHdr.magic == AudioStreamClient.MAGIC_AUDU
                    && upHdr.channels == 1 && upHdr.sampleRateHz == 16000 && upHdr.streamKind == AudioStreamClient.STREAM_CALL,
                    "AUDU uplink header mismatch");
        } finally {
            udpClient.stop();
        }
    }

    private static double computeSnrDb(short[] orig, short[] dec, int len) {
        double sig = 0.0;
        double err = 0.0;
        for (int i = 0; i < len; i++) {
            double s = orig[i];
            double d = orig[i] - dec[i];
            sig += s * s;
            err += d * d;
        }
        return err <= 0.0 ? 99.0 : (10.0 * Math.log10(sig / err));
    }

    private static void testAdbMockServerSyncAndControl() throws Exception {
        byte[] testJar = new byte[18432];
        for (int i = 0; i < testJar.length; i++) testJar[i] = (byte) ((i * 13 + 5) & 0xFF);
        AtomicReference<byte[]> receivedJar = new AtomicReference<>();
        AtomicBoolean sawAuthPubKey = new AtomicBoolean(false);
        AtomicBoolean sawStopCmd = new AtomicBoolean(false);
        AtomicReference<int[]> gotAudioCfg = new AtomicReference<>();
        AtomicInteger gotSyncOffset = new AtomicInteger(-1);
        AtomicReference<int[]> gotOrient = new AtomicReference<>();
        AtomicReference<int[]> gotRecvStatus = new AtomicReference<>();
        AtomicReference<int[]> gotNackIdr = new AtomicReference<>();
        AtomicReference<int[]> gotSetMcast = new AtomicReference<>();
        AtomicReference<int[]> gotInjectLoc = new AtomicReference<>();
        AtomicReference<String> gotLaunchPkg = new AtomicReference<>();
        AtomicReference<String> gotDismissNotif = new AtomicReference<>();
        AtomicReference<String> gotCommitText = new AtomicReference<>();
        AtomicReference<int[]> gotSetVideoCodec = new AtomicReference<>();
        AtomicReference<String> gotSetVirtualDisplay = new AtomicReference<>();
        AtomicReference<int[]> gotSetThermalPolicy = new AtomicReference<>();
        CountDownLatch waitingAuthLatch = new CountDownLatch(1);

        try (ServerSocket ss = new ServerSocket(0)) {
            int port = ss.getLocalPort();
            Thread serverThread = new Thread(() -> runMockAdbd(
                    ss, receivedJar, sawAuthPubKey, sawStopCmd,
                    gotAudioCfg, gotSyncOffset, gotOrient,
                    gotRecvStatus, gotNackIdr, gotSetMcast,
                    gotInjectLoc, gotLaunchPkg, gotDismissNotif, gotCommitText,
                    gotSetVideoCodec, gotSetVirtualDisplay, gotSetThermalPolicy));
            serverThread.setDaemon(true);
            serverThread.start();

            AdbCrypto crypto = AdbCrypto.generateEphemeral();
            AdbTcpClient client = AdbTcpClient.connect("127.0.0.1", port, crypto, 5000, waitingAuthLatch::countDown);
            assertTrue(waitingAuthLatch.await(2, TimeUnit.SECONDS), "Auth listener was not called on unknown key");
            assertTrue(sawAuthPubKey.get(), "Server did not receive AUTH_RSAPUBLICKEY");

            client.pushFileSync(testJar, "/data/local/tmp/udp-mirror-server.jar", 0644);
            assertTrue(Arrays.equals(receivedJar.get(), testJar), "Pushed JAR binary mismatch");

            List<AdbTcpClient.RemoteFile> listed = client.listDirSync("/sdcard/Download");
            assertTrue(listed.size() == 2 && listed.get(0).isDir && "Photos".equals(listed.get(0).name)
                    && !listed.get(1).isDir && "notes.txt".equals(listed.get(1).name), "ADB LIST parse/sort mismatch");

            ByteArrayOutputStream pulled = new ByteArrayOutputStream();
            client.pullFileSync("/sdcard/Download/notes.txt", pulled);
            assertTrue("hello_pull_sync_ok".equals(new String(pulled.toByteArray(), StandardCharsets.UTF_8)), "ADB RECV mismatch");

            AdbTcpClient.AdbStream ctrlStream = client.openLocalAbstractWithRetry("udpmirror_mock", 3000);
            CountDownLatch pongLatch = new CountDownLatch(1);
            String secureJson = "{\"secure\":true,\"locked\":true,\"pkg\":\"com.android.systemui\",\"title\":\"Keyguard\",\"w\":1440,\"h\":2960,\"seq\":7,"
                + "\"nodes\":[{\"id\":0,\"k\":\"password\",\"t\":\"\",\"h\":\"Enter PIN\",\"r\":\"pinEntry\",\"f\":true,\"c\":true,\"e\":true,\"ck\":false,\"b\":[120,400,1320,520]},"
                + "{\"id\":1,\"k\":\"button\",\"t\":\"1\",\"h\":\"\",\"r\":\"key1\",\"f\":false,\"c\":true,\"e\":false,\"ck\":false,\"b\":[180,1200,420,1400]}]}";
        ContinuityPeer.SecureUiSnapshot parsedUi = ContinuityPeer.SecureUiSnapshot.fromJson(secureJson);
        assertTrue(parsedUi != null && parsedUi.secure && parsedUi.locked && parsedUi.width == 1440 && parsedUi.height == 2960
                && parsedUi.seq == 7 && parsedUi.nodes.size() == 2
                && "password".equals(parsedUi.nodes.get(0).kind)
                && "Enter PIN".equals(parsedUi.nodes.get(0).hint)
                && parsedUi.nodes.get(0).editable
                && parsedUi.nodes.get(1).left == 180 && parsedUi.nodes.get(1).bottom == 1400,
                "SecureUiSnapshot.fromJson mismatch");

        CountDownLatch clipLatch = new CountDownLatch(1);
            CountDownLatch audioStatusLatch = new CountDownLatch(1);
            CountDownLatch transportStatsLatch = new CountDownLatch(1);
            CountDownLatch hapticLatch = new CountDownLatch(1);
        CountDownLatch secureUiLatch = new CountDownLatch(1);
            CountDownLatch healthLatch = new CountDownLatch(1);
            AtomicInteger gotPong = new AtomicInteger(-1);
            AtomicReference<String> gotClip = new AtomicReference<>();
            AtomicReference<ControlClient.AudioStatus> gotAudioStatus = new AtomicReference<>();
            AtomicReference<ControlClient.TransportStats> gotTransportStats = new AtomicReference<>();
            AtomicReference<ControlClient.HapticEvent> gotHaptic = new AtomicReference<>();
            AtomicReference<ControlClient.DeviceHealth> gotHealth = new AtomicReference<>();

            ControlClient cc = new ControlClient(ctrlStream, new ControlClient.Listener() {
                @Override
                public void onClipboardReceived(String text) {
                    gotClip.set(text);
                    clipLatch.countDown();
                }

                @Override
                public void onPongReceived(int seq) {
                    gotPong.set(seq);
                    pongLatch.countDown();
                }

                @Override
                public void onAudioStatusReceived(ControlClient.AudioStatus status) {
                    gotAudioStatus.set(status);
                    audioStatusLatch.countDown();
                }

                @Override
                public void onTransportStatsReceived(ControlClient.TransportStats stats) {
                    gotTransportStats.set(stats);
                    transportStatsLatch.countDown();
                }

                @Override
                public void onHapticReceived(ControlClient.HapticEvent haptic) {
                    gotHaptic.set(haptic);
                    hapticLatch.countDown();
                }

                @Override
                public void onDeviceHealthReceived(ControlClient.DeviceHealth health) {
                    gotHealth.set(health);
                    healthLatch.countDown();
                }

                @Override
                public void onDisconnected() {}
            });

            int pSeq = cc.sendPing();
            cc.sendGetClipboard();
            int flags = ControlClient.buildAudioFlags(true, true, true, true);
            cc.sendAudioConfig(1, 2, 45, flags);
            cc.sendAudioSyncOffset(80);
            cc.sendOrientation(ControlClient.ORIENT_FORCE_LANDSCAPE, true);
            cc.sendReceiverStatus(25, 120, 18, 12, 2, true);
            cc.sendNackIDR(42L, 3, 0x05);
            cc.sendSetMulticast(true, "239.255.42.1", 5600, 5601);
            cc.sendInjectLocation(10.776900, 106.700900, 7f, 185f, true);
            cc.sendLaunchPackage("com.zing.zalo", "0|com.zing.zalo|42");
            cc.sendDismissNotif("0|com.zing.zalo|42");
            cc.sendCommitText("Tiếng Việt chuẩn 100%");
            cc.sendSetVideoCodec(ControlClient.VIDEO_CODEC_HEVC,
                    ControlClient.buildCodecFeatureMask(true, true, true, true, true));
            cc.sendSetVirtualDisplay(true, 1080, 2160, 420, "com.android.settings");
            cc.sendSetThermalPolicy(380, 1);
            assertTrue(pongLatch.await(3, TimeUnit.SECONDS) && gotPong.get() == pSeq, "Ping pong failed over ADB stream");
            assertTrue(clipLatch.await(3, TimeUnit.SECONDS) && "clip_from_mock".equals(gotClip.get()), "Clipboard reply mismatch");
            assertTrue(audioStatusLatch.await(3, TimeUnit.SECONDS) && gotAudioStatus.get() != null, "REPLY_AUDIO_STATUS timeout");
            assertTrue(transportStatsLatch.await(3, TimeUnit.SECONDS) && gotTransportStats.get() != null, "REPLY_TRANSPORT_STATS timeout");
            assertTrue(hapticLatch.await(3, TimeUnit.SECONDS) && gotHaptic.get() != null, "REPLY_HAPTIC timeout");
            assertTrue(healthLatch.await(3, TimeUnit.SECONDS) && gotHealth.get() != null, "REPLY_DEVICE_HEALTH timeout");

            ControlClient.HapticEvent he = gotHaptic.get();
            assertTrue(he.kind == ControlClient.HAPTIC_NOTIF && he.durationMs == 65 && he.intensity == 210,
                    "REPLY_HAPTIC wire mismatch");
            ControlClient.DeviceHealth dh = gotHealth.get();
            assertTrue(dh.batteryPct == 87 && dh.charging && dh.tempTenthsC == 345
                    && dh.wifiRssi == -58 && dh.signalLevel == 3 && !dh.screenOn
                    && dh.androidSdk == 34 && dh.freeRamMb == 1640,
                    "REPLY_DEVICE_HEALTH wire mismatch");

            ControlClient.AudioStatus st = gotAudioStatus.get();
            assertTrue(st.mediaMode == 1 && st.callMode == 2 && st.inCall
                    && st.micState == ControlClient.MIC_NONROOT_USE_BT_HFP
                    && st.feedbackTripped && st.backend == ControlClient.BACKEND_AUDIO_POLICY_DUP
                    && st.syncDelayMs == 45 && st.sourceRotation == 3,
                    "REPLY_AUDIO_STATUS fields mismatch");

            ControlClient.TransportStats ts = gotTransportStats.get();
            assertTrue(ts.appliedBitrateKbps == 6250
                    && ts.fecLevel == ControlClient.FEC_HIGH
                    && ts.nackRetransmits == 7
                    && ts.multicastActive
                    && ts.multicastVideoPort == 5600
                    && ts.pacingUsPerPkt == 42
                    && ts.multicastGroupIpv4BE == ControlClient.DEFAULT_MCAST_GROUP_BE
                    && "239.255.42.1".equals(ts.multicastGroupString()),
                    "REPLY_TRANSPORT_STATS fields mismatch");

            cc.sendStopAndClose();
            client.close();
            serverThread.join(2000);
            assertTrue(sawStopCmd.get(), "CMD_STOP did not reach server before teardown");
            assertTrue(gotAudioCfg.get() != null
                    && gotAudioCfg.get()[0] == 1
                    && gotAudioCfg.get()[1] == 2
                    && (gotAudioCfg.get()[2] & 0xFFFF) == 45
                    && ((gotAudioCfg.get()[2] >>> 16) & 0xFFFF) == 0x1D,
                    "CMD_SET_AUDIO_CONFIG mismatch on mock server");
            assertTrue(gotSyncOffset.get() == 80, "CMD_SET_AUDIO_SYNC_OFFSET mismatch on mock server");
            assertTrue(gotOrient.get() != null
                    && gotOrient.get()[0] == ControlClient.ORIENT_FORCE_LANDSCAPE
                    && gotOrient.get()[1] == 1,
                    "CMD_SET_ORIENTATION mismatch on mock server");
            assertTrue(gotRecvStatus.get() != null
                    && gotRecvStatus.get()[0] == (25 | (120 << 16))
                    && gotRecvStatus.get()[1] == (18 | (12 << 16))
                    && gotRecvStatus.get()[2] == (2 | (1 << 16)),
                    "CMD_RECEIVER_STATUS mismatch on mock server");
            assertTrue(gotNackIdr.get() != null
                    && gotNackIdr.get()[0] == 42
                    && gotNackIdr.get()[1] == 3
                    && gotNackIdr.get()[2] == 0x05,
                    "CMD_NACK_IDR mismatch on mock server");
            assertTrue(gotSetMcast.get() != null
                    && gotSetMcast.get()[0] == 1
                    && gotSetMcast.get()[1] == ControlClient.DEFAULT_MCAST_GROUP_BE
                    && gotSetMcast.get()[2] == (5600 | (5601 << 16)),
                    "CMD_SET_MULTICAST mismatch on mock server");
            assertTrue(gotInjectLoc.get() != null
                    && gotInjectLoc.get()[0] == 10_776_900
                    && gotInjectLoc.get()[1] == 106_700_900
                    && (gotInjectLoc.get()[2] & 0xFFFF) == 7
                    && ((gotInjectLoc.get()[2] >>> 16) & 0x1FF) == 185
                    && ((gotInjectLoc.get()[2] >>> 31) & 1) == 1,
                    "CMD_INJECT_LOCATION mismatch on mock server");
            assertTrue("com.zing.zalo\n0|com.zing.zalo|42".equals(gotLaunchPkg.get()),
                    "CMD_LAUNCH_PACKAGE mismatch: " + gotLaunchPkg.get());
            assertTrue("0|com.zing.zalo|42".equals(gotDismissNotif.get()),
                    "CMD_DISMISS_NOTIF mismatch: " + gotDismissNotif.get());
            assertTrue("Tiếng Việt chuẩn 100%".equals(gotCommitText.get()),
                    "CMD_COMMIT_TEXT mismatch: " + gotCommitText.get());
            assertTrue(gotSetVideoCodec.get() != null
                    && gotSetVideoCodec.get()[0] == ControlClient.VIDEO_CODEC_HEVC
                    && gotSetVideoCodec.get()[1] == 0x1F,
                    "CMD_SET_VIDEO_CODEC mock server mismatch");
            assertTrue("1|1080|2160|420|com.android.settings".equals(gotSetVirtualDisplay.get()),
                    "CMD_SET_VIRTUAL_DISPLAY mock server mismatch: " + gotSetVirtualDisplay.get());
            assertTrue(gotSetThermalPolicy.get() != null
                    && gotSetThermalPolicy.get()[0] == 380
                    && gotSetThermalPolicy.get()[1] == 1,
                    "CMD_SET_THERMAL_POLICY mock server mismatch");
        }
    }

    private static void runMockAdbd(
            ServerSocket ss,
            AtomicReference<byte[]> receivedJar,
            AtomicBoolean sawAuthPubKey,
            AtomicBoolean sawStopCmd,
            AtomicReference<int[]> gotAudioCfg,
            AtomicInteger gotSyncOffset,
            AtomicReference<int[]> gotOrient,
            AtomicReference<int[]> gotRecvStatus,
            AtomicReference<int[]> gotNackIdr,
            AtomicReference<int[]> gotSetMcast,
            AtomicReference<int[]> gotInjectLoc,
            AtomicReference<String> gotLaunchPkg,
            AtomicReference<String> gotDismissNotif,
            AtomicReference<String> gotCommitText,
            AtomicReference<int[]> gotSetVideoCodec,
            AtomicReference<String> gotSetVirtualDisplay,
            AtomicReference<int[]> gotSetThermalPolicy
    ) {
        try (Socket s = ss.accept()) {
            InputStream in = s.getInputStream();
            OutputStream out = s.getOutputStream();

            int[] cnxn = readAdbPkt(in); // CNXN
            assertTrue(cnxn[0] == AdbTcpClient.A_CNXN, "Expected CNXN");
            byte[] token = new byte[20];
            for (int i = 0; i < 20; i++) token[i] = (byte) (i + 10);
            writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, token);

            readAdbPkt(in); // AUTH_SIGNATURE (unknown -> re-challenge)
            writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, token);

            byte[][] authPub = readAdbPktWithData(in);
            assertTrue(readIntLE(authPub[0], 0) == AdbTcpClient.A_AUTH && readIntLE(authPub[0], 4) == AdbTcpClient.AUTH_RSAPUBLICKEY, "Expected AUTH_RSAPUBLICKEY");
            sawAuthPubKey.set(true);
            writeAdbPkt(out, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536, "device::ro.product.model=Pixel_3_XL;\0".getBytes(StandardCharsets.UTF_8));

            ByteArrayOutputStream syncBuf = new ByteArrayOutputStream();
            ByteArrayOutputStream jarBuf = new ByteArrayOutputStream();
            int syncRemote = 100;
            int ctrlRemote = 200;
            int syncClientId = -1;
            int ctrlClientId = -1;
            ByteArrayOutputStream ctrlAccum = new ByteArrayOutputStream();
            boolean helloSent = false;

            while (true) {
                byte[][] pkt;
                try {
                    pkt = readAdbPktWithData(in);
                } catch (EOFException eof) {
                    break;
                }
                int cmd = readIntLE(pkt[0], 0);
                int arg0 = readIntLE(pkt[0], 4);
                int arg1 = readIntLE(pkt[0], 8);
                byte[] data = pkt[1];

                if (cmd == AdbTcpClient.A_OPEN) {
                    String dest = new String(data, StandardCharsets.UTF_8).replace("\0", "");
                    if ("sync:".equals(dest)) {
                        syncClientId = arg0;
                        syncBuf.reset();
                        writeAdbPkt(out, AdbTcpClient.A_OKAY, syncRemote, syncClientId, null);
                    } else if (dest.startsWith("localabstract:")) {
                        ctrlClientId = arg0;
                        writeAdbPkt(out, AdbTcpClient.A_OKAY, ctrlRemote, ctrlClientId, null);
                        if (!helloSent) {
                            helloSent = true;
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, new byte[]{0x55, 0x44, 0x50, 0x41});
                        }
                    }
                } else if (cmd == AdbTcpClient.A_WRTE && arg1 == syncRemote) {
                    writeAdbPkt(out, AdbTcpClient.A_OKAY, syncRemote, syncClientId, null);
                    syncBuf.write(data);
                    byte[] all = syncBuf.toByteArray();
                    // Check RECV/LIST/SEND/QUIT
                    int pos = 0;
                    jarBuf.reset();
                    boolean gotDone = false;
                    boolean gotQuit = false;
                    boolean gotRecv = false;
                    boolean gotList = false;
                    while (pos + 8 <= all.length) {
                        String tag = new String(all, pos, 4, StandardCharsets.US_ASCII);
                        int val = readIntLE(all, pos + 4);
                        pos += 8;
                        if ("SEND".equals(tag) || "DATA".equals(tag)) {
                            if (pos + val > all.length) break;
                            if ("DATA".equals(tag)) jarBuf.write(all, pos, val);
                            pos += val;
                        } else if ("LIST".equals(tag)) {
                            if (pos + val > all.length) break;
                            pos += val;
                            gotList = true;
                        } else if ("RECV".equals(tag)) {
                            if (pos + val > all.length) break;
                            pos += val;
                            gotRecv = true;
                        } else if ("DONE".equals(tag)) {
                            gotDone = true;
                        } else if ("QUIT".equals(tag)) {
                            gotQuit = true;
                        }
                    }
                    if (gotList) {
                        ByteArrayOutputStream listOut = new ByteArrayOutputStream();
                        writeDentry(listOut, 0x81A4, 18, 1700000100, "notes.txt");
                        writeDentry(listOut, 0x41ED, 4096, 1700000050, "Photos");
                        writeSyncTag(listOut, 'D', 'O', 'N', 'E', 0);
                        writeAdbPkt(out, AdbTcpClient.A_WRTE, syncRemote, syncClientId, listOut.toByteArray());
                        syncBuf.reset();
                    }
                    if (gotRecv) {
                        byte[] payload = "hello_pull_sync_ok".getBytes(StandardCharsets.UTF_8);
                        ByteArrayOutputStream recvOut = new ByteArrayOutputStream();
                        writeSyncTag(recvOut, 'D', 'A', 'T', 'A', payload.length);
                        recvOut.write(payload);
                        writeSyncTag(recvOut, 'D', 'O', 'N', 'E', 0);
                        writeAdbPkt(out, AdbTcpClient.A_WRTE, syncRemote, syncClientId, recvOut.toByteArray());
                        syncBuf.reset();
                    }
                    if (gotDone && receivedJar.get() == null && jarBuf.size() > 0) {
                        receivedJar.set(jarBuf.toByteArray());
                        writeAdbPkt(out, AdbTcpClient.A_WRTE, syncRemote, syncClientId, new byte[]{'O', 'K', 'A', 'Y', 0, 0, 0, 0});
                    }
                    if (gotQuit) {
                        syncBuf.reset();
                        writeAdbPkt(out, AdbTcpClient.A_CLSE, syncRemote, syncClientId, null);
                    }
                } else if (cmd == AdbTcpClient.A_WRTE && arg1 == ctrlRemote) {
                    writeAdbPkt(out, AdbTcpClient.A_OKAY, ctrlRemote, ctrlClientId, null);
                    ctrlAccum.write(data);
                    byte[] ca = ctrlAccum.toByteArray();
                    int off = 0;
                    while (off + 16 <= ca.length) {
                        int m = readIntBE(ca, off);
                        int seq = readIntBE(ca, off + 4);
                        int c = readIntBE(ca, off + 8);
                        int p1 = readIntBE(ca, off + 12);
                        if (m != ControlEventRing.CTRL_MAGIC) break;
                        boolean isVarLen = (c == ControlEventRing.CMD_TEXT_PASTE
                                || c == ControlEventRing.CMD_SET_CLIPBOARD
                                || c == ControlEventRing.CMD_LAUNCH_PACKAGE
                                || c == ControlEventRing.CMD_DISMISS_NOTIF
                                || c == ControlEventRing.CMD_COMMIT_TEXT
                                || c == ControlEventRing.CMD_SET_VIRTUAL_DISPLAY);
                        if (isVarLen) {
                            if (p1 < 0 || p1 > 65536 || off + 16 + p1 > ca.length) break;
                            String txt = new String(ca, off + 16, p1, StandardCharsets.UTF_8);
                            if (c == ControlEventRing.CMD_LAUNCH_PACKAGE) {
                                gotLaunchPkg.set(txt);
                                byte[] dhRep = new byte[16];
                                int w0 = (87 & 0xFF) | (1 << 8) | ((345 & 0xFFFF) << 16);
                                int w1 = ((-58) & 0xFF) | ((3 & 0x0F) << 8) | (0 << 12) | ((34 & 0xFF) << 16);
                                putIntBE(dhRep, 0, ControlClient.REPLY_DEVICE_HEALTH);
                                putIntBE(dhRep, 4, w0);
                                putIntBE(dhRep, 8, w1);
                                putIntBE(dhRep, 12, 1640);
                                writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, dhRep);
                            } else if (c == ControlEventRing.CMD_DISMISS_NOTIF) {
                                gotDismissNotif.set(txt);
                            } else if (c == ControlEventRing.CMD_COMMIT_TEXT) {
                                gotCommitText.set(txt);
                            } else if (c == ControlEventRing.CMD_SET_VIRTUAL_DISPLAY) {
                                gotSetVirtualDisplay.set(txt);
                            }
                            off += 16 + p1;
                            continue;
                        }
                        if (off + 24 > ca.length) break;
                        int p2 = readIntBE(ca, off + 16);
                        int p3 = readIntBE(ca, off + 20);
                        if (c == ControlEventRing.CMD_PING) {
                            byte[] pong = new byte[8];
                            putIntBE(pong, 0, ControlClient.REPLY_PONG);
                            putIntBE(pong, 4, seq);
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, pong);
                        } else if (c == ControlEventRing.CMD_GET_CLIPBOARD) {
                            byte[] clipBytes = "clip_from_mock".getBytes(StandardCharsets.UTF_8);
                            byte[] rep = new byte[8 + clipBytes.length];
                            putIntBE(rep, 0, ControlClient.REPLY_CLIPBOARD);
                            putIntBE(rep, 4, clipBytes.length);
                            System.arraycopy(clipBytes, 0, rep, 8, clipBytes.length);
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, rep);
                        } else if (c == ControlEventRing.CMD_SET_AUDIO_CONFIG) {
                            gotAudioCfg.set(new int[]{p1, p2, p3});
                            byte[] audRep = new byte[20];
                            int w0 = 1 | (2 << 8) | (1 << 16) | (ControlClient.MIC_NONROOT_USE_BT_HFP << 24);
                            int w1 = 1 | (ControlClient.BACKEND_AUDIO_POLICY_DUP << 8) | ((p3 & 0xFFFF) << 16);
                            int w2 = 3;
                            putIntBE(audRep, 0, ControlClient.REPLY_AUDIO_STATUS);
                            putIntBE(audRep, 4, w0);
                            putIntBE(audRep, 8, w1);
                            putIntBE(audRep, 12, w2);
                            putIntBE(audRep, 16, 0);
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, audRep);
                        } else if (c == ControlEventRing.CMD_SET_AUDIO_SYNC_OFFSET) {
                            gotSyncOffset.set(p1);
                        } else if (c == ControlEventRing.CMD_SET_ORIENTATION) {
                            gotOrient.set(new int[]{p1, p2, p3});
                        } else if (c == ControlEventRing.CMD_RECEIVER_STATUS) {
                            gotRecvStatus.set(new int[]{p1, p2, p3});
                        } else if (c == ControlEventRing.CMD_NACK_IDR) {
                            gotNackIdr.set(new int[]{p1, p2, p3});
                        } else if (c == ControlEventRing.CMD_SET_MULTICAST) {
                            gotSetMcast.set(new int[]{p1, p2, p3});
                            byte[] udptRep = new byte[20];
                            int w0 = 6250;
                            int w1 = ControlClient.FEC_HIGH | (7 << 8);
                            int w2 = 1 | (5600 << 8) | (42 << 24);
                            int w3 = ControlClient.DEFAULT_MCAST_GROUP_BE;
                            putIntBE(udptRep, 0, ControlClient.REPLY_TRANSPORT_STATS);
                            putIntBE(udptRep, 4, w0);
                            putIntBE(udptRep, 8, w1);
                            putIntBE(udptRep, 12, w2);
                            putIntBE(udptRep, 16, w3);
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, udptRep);
                        } else if (c == ControlEventRing.CMD_INJECT_LOCATION) {
                            gotInjectLoc.set(new int[]{p1, p2, p3});
                            byte[] hapRep = new byte[12];
                            putIntBE(hapRep, 0, ControlClient.REPLY_HAPTIC);
                            putIntBE(hapRep, 4, ControlClient.HAPTIC_NOTIF);
                            putIntBE(hapRep, 8, (65 & 0xFFFF) | ((210 & 0xFF) << 16));
                            writeAdbPkt(out, AdbTcpClient.A_WRTE, ctrlRemote, ctrlClientId, hapRep);
                        } else if (c == ControlEventRing.CMD_SET_VIDEO_CODEC) {
                            gotSetVideoCodec.set(new int[]{p1, p2, p3});
                        } else if (c == ControlEventRing.CMD_SET_THERMAL_POLICY) {
                            gotSetThermalPolicy.set(new int[]{p1, p2, p3});
                        } else if (c == ControlEventRing.CMD_STOP) {
                            sawStopCmd.set(true);
                        }
                        off += 24;
                    }
                    if (off > 0) {
                        byte[] rem = Arrays.copyOfRange(ca, off, ca.length);
                        ctrlAccum.reset();
                        ctrlAccum.write(rem);
                    }
                }
            }
        } catch (Throwable ignored) {}
    }

    private static int[] readAdbPkt(InputStream in) throws IOException {
        byte[][] res = readAdbPktWithData(in);
        return new int[]{readIntLE(res[0], 0), readIntLE(res[0], 4), readIntLE(res[0], 8)};
    }

    private static byte[][] readAdbPktWithData(InputStream in) throws IOException {
        byte[] hdr = new byte[24];
        readExact(in, hdr, 24);
        int len = readIntLE(hdr, 12);
        byte[] data = new byte[len];
        if (len > 0) readExact(in, data, len);
        return new byte[][]{hdr, data};
    }

    private static void writeAdbPkt(OutputStream out, int cmd, int arg0, int arg1, byte[] data) throws IOException {
        int len = (data == null) ? 0 : data.length;
        int sum = 0;
        if (data != null) for (byte b : data) sum += (b & 0xFF);
        byte[] hdr = new byte[24];
        putIntLE(hdr, 0, cmd);
        putIntLE(hdr, 4, arg0);
        putIntLE(hdr, 8, arg1);
        putIntLE(hdr, 12, len);
        putIntLE(hdr, 16, sum);
        putIntLE(hdr, 20, ~cmd);
        synchronized (out) {
            out.write(hdr);
            if (len > 0) out.write(data);
            out.flush();
        }
    }

    private static void readExact(InputStream in, byte[] dst, int len) throws IOException {
        int got = 0;
        while (got < len) {
            int n = in.read(dst, got, len - got);
            if (n < 0) throw new EOFException();
            got += n;
        }
    }

    private static byte[] makeUdpPkt(int seq, int fragIdx, int dc, int flags, int fc, int plen, byte[] body) {
        byte[] p = new byte[UdpVideoReceiver.HEADER_SIZE + body.length];
        putIntBE(p, 0, UdpVideoReceiver.MAGIC_VIDEO);
        putIntBE(p, 4, seq);
        p[8] = (byte) ((fragIdx >>> 8) & 0xFF);
        p[9] = (byte) (fragIdx & 0xFF);
        p[10] = (byte) ((dc >>> 8) & 0xFF);
        p[11] = (byte) (dc & 0xFF);
        p[12] = (byte) (flags & 0xFF);
        p[13] = (byte) ((fc & 0xF) << 4);
        p[14] = (byte) ((plen >>> 8) & 0xFF);
        p[15] = (byte) (plen & 0xFF);
        p[16] = (byte) (928 >>> 8);
        p[17] = (byte) (928 & 0xFF);
        p[18] = (byte) (1920 >>> 8);
        p[19] = (byte) (1920 & 0xFF);
        System.arraycopy(body, 0, p, UdpVideoReceiver.HEADER_SIZE, body.length);
        return p;
    }

    private static int readIntLE(byte[] b, int off) {
        return (b[off] & 0xFF)
                | ((b[off + 1] & 0xFF) << 8)
                | ((b[off + 2] & 0xFF) << 16)
                | ((b[off + 3] & 0xFF) << 24);
    }

    private static void putIntLE(byte[] b, int off, int v) {
        b[off] = (byte) (v & 0xFF);
        b[off + 1] = (byte) ((v >>> 8) & 0xFF);
        b[off + 2] = (byte) ((v >>> 16) & 0xFF);
        b[off + 3] = (byte) ((v >>> 24) & 0xFF);
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }

    private static void testContinuityPeerLoopback() throws Exception {
        // Beacon JSON v2 + flat JSON parser edge-case check
        String beaconJson = "{\"v\":2,\"id\":\"agent_99\",\"name\":\"Remote\\\"Phone\\\"\",\"os\":\"android\",\"tcpPort\":5567,\"role\":\"agent\",\"adbPort\":5555}";
        Map<String, String> parsed = ContinuityPeer.parseFlatJsonObject(beaconJson);
        assertTrue("agent_99".equals(parsed.get("id"))
                && "Remote\"Phone\"".equals(parsed.get("name"))
                && "agent".equals(parsed.get("role"))
                && "5555".equals(parsed.get("adbPort")), "PXDR v2 beacon JSON parse mismatch: " + parsed);
        ContinuityPeer.PeerInfo agentPeer = new ContinuityPeer.PeerInfo(
                "agent_99", "RemotePhone", "android", "192.0.2.50", 5567, System.currentTimeMillis(), "agent", 5555);
        assertTrue(agentPeer.isAgent(), "PeerInfo.isAgent() should be true");

        String secureJson = "{\"secure\":true,\"locked\":true,\"pkg\":\"com.android.systemui\",\"title\":\"Keyguard\",\"w\":1440,\"h\":2960,\"seq\":7,"
                + "\"nodes\":[{\"id\":0,\"k\":\"password\",\"t\":\"\",\"h\":\"Enter PIN\",\"r\":\"pinEntry\",\"f\":true,\"c\":true,\"e\":true,\"ck\":false,\"b\":[120,400,1320,520]},"
                + "{\"id\":1,\"k\":\"button\",\"t\":\"1\",\"h\":\"\",\"r\":\"key1\",\"f\":false,\"c\":true,\"e\":false,\"ck\":false,\"b\":[180,1200,420,1400]}]}";
        ContinuityPeer.SecureUiSnapshot parsedUi = ContinuityPeer.SecureUiSnapshot.fromJson(secureJson);
        assertTrue(parsedUi != null && parsedUi.secure && parsedUi.locked && parsedUi.width == 1440 && parsedUi.height == 2960
                && parsedUi.seq == 7 && parsedUi.nodes.size() == 2
                && "password".equals(parsedUi.nodes.get(0).kind)
                && "Enter PIN".equals(parsedUi.nodes.get(0).hint)
                && parsedUi.nodes.get(0).editable
                && parsedUi.nodes.get(1).left == 180 && parsedUi.nodes.get(1).bottom == 1400,
                "SecureUiSnapshot.fromJson mismatch");

        CountDownLatch clipLatch = new CountDownLatch(1);
        CountDownLatch fileLatch = new CountDownLatch(1);
        CountDownLatch imgClipLatch = new CountDownLatch(1);
        CountDownLatch urlLatch = new CountDownLatch(1);
        CountDownLatch notifPostLatch = new CountDownLatch(1);
        CountDownLatch notifRemoveLatch = new CountDownLatch(1);
        CountDownLatch notifActionReplyLatch = new CountDownLatch(1);
        CountDownLatch notifActionOpenLatch = new CountDownLatch(1);
        CountDownLatch gpsLatch = new CountDownLatch(1);
        CountDownLatch hapticLatch = new CountDownLatch(1);
        CountDownLatch secureUiLatch = new CountDownLatch(1);

        AtomicReference<String> gotClip = new AtomicReference<>();
        AtomicReference<String> gotFilename = new AtomicReference<>();
        AtomicReference<byte[]> gotFileData = new AtomicReference<>();
        AtomicReference<byte[]> gotImgBytes = new AtomicReference<>();
        AtomicReference<int[]> gotImgDims = new AtomicReference<>();
        AtomicReference<String> gotUrl = new AtomicReference<>();
        AtomicReference<String> gotUrlTitle = new AtomicReference<>();
        AtomicBoolean gotUrlAuto = new AtomicBoolean(false);
        AtomicReference<ContinuityPeer.NotificationPayload> gotNotif = new AtomicReference<>();
        AtomicReference<String> gotRemovedKey = new AtomicReference<>();
        AtomicReference<String> gotActionReply = new AtomicReference<>();
        AtomicReference<String> gotActionOpen = new AtomicReference<>();
        AtomicReference<ContinuityPeer.GpsFix> gotGps = new AtomicReference<>();
        AtomicReference<int[]> gotHapticEvt = new AtomicReference<>();
        AtomicReference<ContinuityPeer.SecureUiSnapshot> gotSecureUi = new AtomicReference<>();

        ContinuityPeer peerB = new ContinuityPeer("node_b", "LinuxBox", "linux", 0, 0, null, new ContinuityPeer.Listener() {
            @Override
            public void onPeersChanged(List<ContinuityPeer.PeerInfo> peers) {}

            @Override
            public void onClipboardReceived(String fromName, String text) {
                gotClip.set(fromName + ":" + text);
                clipLatch.countDown();
            }

            @Override
            public void onIncomingFile(String fromName, String filename, long size, InputStream stream) throws IOException {
                ByteArrayOutputStream bos = new ByteArrayOutputStream();
                byte[] buf = new byte[4096];
                int n;
                while ((n = stream.read(buf)) != -1) bos.write(buf, 0, n);
                gotFilename.set(filename);
                gotFileData.set(bos.toByteArray());
                fileLatch.countDown();
            }

            @Override
            public void onImageClipboardReceived(String fromName, byte[] pngBytes, int width, int height) {
                gotImgBytes.set(pngBytes);
                gotImgDims.set(new int[]{width, height});
                imgClipLatch.countDown();
            }

            @Override
            public void onUrlHandoffReceived(String fromName, String url, String title, boolean autoOpen) {
                gotUrl.set(url);
                gotUrlTitle.set(title);
                gotUrlAuto.set(autoOpen);
                urlLatch.countDown();
            }

            @Override
            public void onNotifPosted(ContinuityPeer.NotificationPayload notif) {
                gotNotif.set(notif);
                notifPostLatch.countDown();
            }

            @Override
            public void onNotifRemoved(String fromName, String notifKey) {
                gotRemovedKey.set(notifKey);
                notifRemoveLatch.countDown();
            }

            @Override
            public void onNotifAction(String fromName, String notifKey, String pkg, String action, String replyText) {
                if ("reply".equals(action)) {
                    gotActionReply.set(notifKey + "|" + pkg + "|" + replyText);
                    notifActionReplyLatch.countDown();
                } else if ("open".equals(action)) {
                    gotActionOpen.set(notifKey + "|" + pkg);
                    notifActionOpenLatch.countDown();
                }
            }

            @Override
            public void onGpsFixReceived(String fromName, ContinuityPeer.GpsFix fix) {
                gotGps.set(fix);
                gpsLatch.countDown();
            }

            @Override
            public void onHapticEventReceived(String fromName, int kind, int durationMs, int intensity) {
                gotHapticEvt.set(new int[]{kind, durationMs, intensity});
                hapticLatch.countDown();
            }

            @Override
            public void onSecureUiReceived(String fromName, String fromIp, ContinuityPeer.SecureUiSnapshot snapshot) {
                gotSecureUi.set(snapshot);
                secureUiLatch.countDown();
            }
        });
        ContinuityPeer peerA = new ContinuityPeer("node_a", "PixelFold", "android", 0, 0, null, null);
        peerB.start();
        peerA.start();
        try {
            int bPort = peerB.getBoundTcpPort();
            peerA.addOrUpdateManualPeer("node_b", "LinuxBox", "linux", "127.0.0.1", bPort);
            peerA.broadcastClipboard("Xin chào Omni-Cute 🚀");
            assertTrue(clipLatch.await(3, TimeUnit.SECONDS), "Continuity clip timeout");
            assertTrue("PixelFold:Xin chào Omni-Cute 🚀".equals(gotClip.get()), "Continuity clip mismatch: " + gotClip.get());

            byte[] payload = new byte[24576];
            for (int i = 0; i < payload.length; i++) payload[i] = (byte) ((i * 29 + 11) & 0xFF);
            peerA.sendFile("127.0.0.1", bPort, "../photo/test.jpg", payload.length, new ByteArrayInputStream(payload));
            assertTrue(fileLatch.await(3, TimeUnit.SECONDS), "Continuity file timeout");
            assertTrue("test.jpg".equals(gotFilename.get()), "Continuity sanitized filename mismatch: " + gotFilename.get());
            assertTrue(Arrays.equals(payload, gotFileData.get()), "Continuity file bytes mismatch");

            // PXDR v2: CLIP_IMAGE
            byte[] fakePng = new byte[]{(byte) 0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6};
            peerA.sendImageClipboard("127.0.0.1", bPort, fakePng, 320, 240);
            assertTrue(imgClipLatch.await(3, TimeUnit.SECONDS), "PXDR v2 CLIP_IMAGE timeout");
            assertTrue(Arrays.equals(fakePng, gotImgBytes.get())
                    && gotImgDims.get()[0] == 320 && gotImgDims.get()[1] == 240, "CLIP_IMAGE mismatch");

            // PXDR v2: URL_HANDOFF
            peerA.sendUrlHandoff("127.0.0.1", bPort, "https://example.org/omni?q=1", "Omni Docs", true);
            assertTrue(urlLatch.await(3, TimeUnit.SECONDS), "PXDR v2 URL_HANDOFF timeout");
            assertTrue("https://example.org/omni?q=1".equals(gotUrl.get())
                    && "Omni Docs".equals(gotUrlTitle.get()) && gotUrlAuto.get(), "URL_HANDOFF mismatch");

            // PXDR v2: NOTIF_POST + OTP + icon PNG
            byte[] iconPng = new byte[128];
            for (int i = 0; i < iconPng.length; i++) iconPng[i] = (byte) (i ^ 0x5A);
            ContinuityPeer.NotificationPayload np = new ContinuityPeer.NotificationPayload(
                    "node_a", "PixelFold", "",
                    "0|com.bank.app|77|null|1001",
                    "com.bank.app", "BankApp",
                    "Mã OTP giao dịch",
                    "Mã xác thực của bạn là 482910. \"otp\":\"fake\" không được đánh lừa!",
                    "Tài khoản chính",
                    1734330000000L, true, "482910", true, "msg",
                    "192.0.2.42", 5555, iconPng
            );
            peerA.sendNotifPost("127.0.0.1", bPort, np);
            assertTrue(notifPostLatch.await(3, TimeUnit.SECONDS), "PXDR v2 NOTIF_POST timeout");
            ContinuityPeer.NotificationPayload rxNotif = gotNotif.get();
            assertTrue(rxNotif != null
                    && "0|com.bank.app|77|null|1001".equals(rxNotif.notifKey)
                    && "com.bank.app".equals(rxNotif.pkg)
                    && "BankApp".equals(rxNotif.appName)
                    && "482910".equals(rxNotif.otp)
                    && rxNotif.canReply && rxNotif.vibrate
                    && "192.0.2.42".equals(rxNotif.adbHost)
                    && rxNotif.adbPort == 5555
                    && Arrays.equals(iconPng, rxNotif.iconPng),
                    "NOTIF_POST fields/icon/OTP mismatch");

            // PXDR v2: NOTIF_REMOVE
            peerA.sendNotifRemove("127.0.0.1", bPort, "0|com.bank.app|77|null|1001");
            assertTrue(notifRemoveLatch.await(3, TimeUnit.SECONDS), "PXDR v2 NOTIF_REMOVE timeout");
            assertTrue("0|com.bank.app|77|null|1001".equals(gotRemovedKey.get()), "NOTIF_REMOVE key mismatch");

            // PXDR v2: NOTIF_ACTION ("reply" + "open")
            peerA.sendNotifAction("127.0.0.1", bPort, "0|com.chat|88", "com.chat", "reply", "Ok bạn nhé!");
            peerA.sendNotifAction("127.0.0.1", bPort, "0|com.chat|88", "com.chat", "open", "");
            assertTrue(notifActionReplyLatch.await(3, TimeUnit.SECONDS), "PXDR v2 NOTIF_ACTION reply timeout");
            assertTrue(notifActionOpenLatch.await(3, TimeUnit.SECONDS), "PXDR v2 NOTIF_ACTION open timeout");
            assertTrue("0|com.chat|88|com.chat|Ok bạn nhé!".equals(gotActionReply.get()), "NOTIF_ACTION reply mismatch");
            assertTrue("0|com.chat|88|com.chat".equals(gotActionOpen.get()), "NOTIF_ACTION open mismatch");

            // PXDR v2: GPS_FIX
            ContinuityPeer.GpsFix fix = new ContinuityPeer.GpsFix(10.7769, 106.7009, 12.5, 4.2f, 1.5f, 180.0f, true);
            peerA.sendGpsFix("127.0.0.1", bPort, fix);
            assertTrue(gpsLatch.await(3, TimeUnit.SECONDS), "PXDR v2 GPS_FIX timeout");
            ContinuityPeer.GpsFix rxFix = gotGps.get();
            assertTrue(rxFix != null
                    && Math.abs(rxFix.lat - 10.7769) < 1e-5
                    && Math.abs(rxFix.lon - 106.7009) < 1e-5
                    && Math.abs(rxFix.acc - 4.2f) < 0.05f
                    && rxFix.enabled,
                    "GPS_FIX mismatch");

            // PXDR v2: HAPTIC_EVENT
            peerA.sendHapticEvent("127.0.0.1", bPort, ControlClient.HAPTIC_HEAVY_CLICK, 45, 225);
            assertTrue(hapticLatch.await(3, TimeUnit.SECONDS), "PXDR v2 HAPTIC_EVENT timeout");
            assertTrue(gotHapticEvt.get()[0] == ControlClient.HAPTIC_HEAVY_CLICK
                    && gotHapticEvt.get()[1] == 45
                    && gotHapticEvt.get()[2] == 225,
                    "HAPTIC_EVENT mismatch");

            // PXDR v2: KIND_SECURE_UI inbound + KIND_SECURE_UI_ACTION outbound (must return OKAY from dummy/self)
            byte[] uiBody = secureJson.getBytes(StandardCharsets.UTF_8);
            byte[] metaBytes = "{\"id\":\"agent_1\",\"name\":\"Pixel 3 XL\",\"os\":\"android\"}"
                    .getBytes(StandardCharsets.UTF_8);
            try (Socket s = new Socket("127.0.0.1", bPort)) {
                OutputStream os = s.getOutputStream();
                InputStream is = s.getInputStream();
                byte[] hdr = new byte[9];
                putIntBE(hdr, 0, ContinuityPeer.MAGIC_PXDR);
                hdr[4] = ContinuityPeer.KIND_SECURE_UI;
                putIntBE(hdr, 5, metaBytes.length);
                os.write(hdr);
                os.write(metaBytes);
                byte[] len8 = new byte[8];
                long dl = uiBody.length;
                for (int bi = 7; bi >= 0; bi--) {
                    len8[bi] = (byte) (dl & 0xFFL);
                    dl >>>= 8;
                }
                os.write(len8);
                os.write(uiBody);
                os.flush();
                byte[] ack = new byte[4];
                int rTot = 0;
                while (rTot < 4) {
                    int n = is.read(ack, rTot, 4 - rTot);
                    if (n < 0) break;
                    rTot += n;
                }
                assertTrue(rTot == 4, "KIND_SECURE_UI ack short");
            }
            assertTrue(secureUiLatch.await(3, TimeUnit.SECONDS), "PXDR v2 KIND_SECURE_UI timeout");
            ContinuityPeer.SecureUiSnapshot rxUi = gotSecureUi.get();
            assertTrue(rxUi != null && rxUi.secure && rxUi.nodes.size() == 2
                    && "1".equals(rxUi.nodes.get(1).text),
                    "KIND_SECURE_UI loopback payload mismatch");
            peerA.sendSecureUiAction("127.0.0.1", bPort, "set_text", 0, 0.5, 0.25, true, 0, "4321");
        } finally {
            peerA.stop();
            peerB.stop();
        }
    }

    private static void testNetworkBinderAndReconnectResilience() throws Exception {
        // 1. Verify NetworkSocketBinder default createBoundSocketForTarget delegates to bindSocket
        AtomicBoolean binderCalled = new AtomicBoolean(false);
        NetworkSocketBinder testBinder = new NetworkSocketBinder() {
            @Override
            public void bindSocket(Socket socket) {
                binderCalled.set(socket != null);
            }

            @Override
            public void bindDatagramSocket(DatagramSocket socket) {}
        };
        try (Socket boundSock = testBinder.createBoundSocketForTarget("127.0.0.1")) {
            assertTrue(boundSock != null && binderCalled.get() && !testBinder.lastCreateUsedUnboundFallback(),
                    "createBoundSocketForTarget did not invoke bindSocket");
        }

        // 2. Verify AdbTcpClient.connect retries cleanly once when first A_CNXN handshake gets EOF
        File tmpDir = Files.createTempDirectory("adb-eof-retry-test").toFile();
        AdbCrypto crypto = AdbCrypto.loadOrCreate(tmpDir);
        AtomicInteger acceptCount = new AtomicInteger(0);
        try (ServerSocket ss = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"))) {
            Thread srv = new Thread(() -> {
                try {
                    // Attempt 1: read A_CNXN then close immediately (simulates adbd kicking stale session)
                    try (Socket s1 = ss.accept()) {
                        readAdbPkt(s1.getInputStream());
                    }
                    acceptCount.incrementAndGet();
                    // Attempt 2: complete handshake + control loopback
                    try (Socket s2 = ss.accept()) {
                        acceptCount.incrementAndGet();
                        InputStream in2 = s2.getInputStream();
                        OutputStream out2 = s2.getOutputStream();
                        readAdbPkt(in2);
                        byte[] token = new byte[]{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20};
                        writeAdbPkt(out2, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, token);
                        readAdbPktWithData(in2); // AUTH_SIGNATURE
                        writeAdbPkt(out2, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, token);
                        readAdbPktWithData(in2); // AUTH_RSAPUBLICKEY
                        writeAdbPkt(out2, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536,
                                "device::ro.product.model=Pixel_3_XL;\0".getBytes(StandardCharsets.UTF_8));
                        // Handle one openStream for localabstract:test_ctrl
                        byte[][] openPkt = readAdbPktWithData(in2);
                        int cid = readIntLE(openPkt[0], 4);
                        writeAdbPkt(out2, AdbTcpClient.A_OKAY, 501, cid, null);
                        writeAdbPkt(out2, AdbTcpClient.A_WRTE, 501, cid, new byte[]{0x55, 0x44, 0x50, 0x41});
                        // Wait briefly then drop socket to test ControlClient.onDisconnected()
                        try { Thread.sleep(180L); } catch (InterruptedException ignored) {}
                    }
                } catch (Throwable ignored) {}
            }, "mock-eof-retry-adbd");
            srv.setDaemon(true);
            srv.start();

            CountDownLatch dcLatch = new CountDownLatch(1);
            AtomicInteger dcCount = new AtomicInteger(0);
            try (AdbTcpClient client = AdbTcpClient.connect(
                    "127.0.0.1", ss.getLocalPort(), crypto, 5000, null, testBinder)) {
                assertTrue(acceptCount.get() >= 2, "Expected EOF retry on second socket accept");
                assertTrue(client.getDeviceBanner().contains("Pixel_3_XL"), "Banner mismatch after retry");

                AdbTcpClient.AdbStream ctrlStream = client.openLocalAbstractWithRetry("test_ctrl", 3000L);
                ControlClient cc = new ControlClient(ctrlStream, new ControlClient.Listener() {
                    @Override
                    public void onClipboardReceived(String text) {}

                    @Override
                    public void onPongReceived(int seq) {}

                    @Override
                    public void onDisconnected() {
                        dcCount.incrementAndGet();
                        dcLatch.countDown();
                    }
                });
                assertTrue(cc.getLastRxAgeMs() >= 0L, "getLastRxAgeMs must be non-negative");
                assertTrue(dcLatch.await(3, TimeUnit.SECONDS), "ControlClient onDisconnected not called");
                assertTrue(dcCount.get() == 1, "ControlClient onDisconnected called more than once: " + dcCount.get());
            }
        }
    }

    private static void testLanRelayClientAndAdbViaRelay() throws Exception {
        // Verify PeerInfo.isRelayCapable()
        ContinuityPeer.PeerInfo nonRelay = new ContinuityPeer.PeerInfo("p1", "Phone", "android", "192.168.1.50", 5567, 1L, "agent", 5555);
        assertTrue(!nonRelay.isRelayCapable(), "nonRelay PeerInfo must not be relay capable");
        ContinuityPeer.PeerInfo macRelay = new ContinuityPeer.PeerInfo("p2", "Mac", "macos", "192.168.1.188", 5567, 1L, "", 0, 5571);
        assertTrue(macRelay.isRelayCapable(), "Mac PeerInfo with relayPort=5571 must be relay capable");

        // Spin up mock ADB target on 127.0.0.1 and mock ORLY v1 relay on 127.0.0.1
        File tmpDir = Files.createTempDirectory("orly-adb-relay-test").toFile();
        AdbCrypto crypto = AdbCrypto.loadOrCreate(tmpDir);
        try (ServerSocket adbSrv = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
             ServerSocket relaySrv = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))) {
            final int adbPort = adbSrv.getLocalPort();
            final int relayPort = relaySrv.getLocalPort();
            final AtomicInteger udpBridgeClosedCheck = new AtomicInteger(0);

            Thread adbThread = new Thread(() -> {
                try {
                    while (!adbSrv.isClosed()) {
                        final Socket s = adbSrv.accept();
                        Thread conn = new Thread(() -> {
                            try (Socket cs = s) {
                                InputStream in = cs.getInputStream();
                                OutputStream out = cs.getOutputStream();
                                readAdbPkt(in); // A_CNXN
                                byte[] token = new byte[]{1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20};
                                writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, token);
                                readAdbPktWithData(in); // AUTH_SIGNATURE
                                writeAdbPkt(out, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536,
                                        "device::ro.product.model=Pixel_3_XL;\0".getBytes(StandardCharsets.UTF_8));
                                int nextRemoteId = 601;
                                while (true) {
                                    byte[][] pkt = readAdbPktWithData(in);
                                    int cmd = readIntLE(pkt[0], 0);
                                    int arg0 = readIntLE(pkt[0], 4);
                                    if (cmd == AdbTcpClient.A_OPEN) {
                                        int rid = nextRemoteId++;
                                        writeAdbPkt(out, AdbTcpClient.A_OKAY, rid, arg0, null);
                                        writeAdbPkt(out, AdbTcpClient.A_WRTE, rid, arg0, "RELAY_SHELL_OK\n".getBytes(StandardCharsets.UTF_8));
                                        writeAdbPkt(out, AdbTcpClient.A_CLSE, rid, arg0, null);
                                    }
                                }
                            } catch (Throwable ignored) {}
                        }, "mock-adb-conn");
                        conn.setDaemon(true);
                        conn.start();
                    }
                } catch (Throwable ignored) {}
            }, "mock-adb-relay-target");
            adbThread.setDaemon(true);
            adbThread.start();

            Thread relayThread = new Thread(() -> {
                try {
                    while (!relaySrv.isClosed()) {
                        final Socket cs = relaySrv.accept();
                        Thread h = new Thread(() -> {
                            try (Socket clientSock = cs) {
                                java.io.DataInputStream dis = new java.io.DataInputStream(clientSock.getInputStream());
                                OutputStream cos = clientSock.getOutputStream();
                                int magic = dis.readInt();
                                int ver = dis.readUnsignedByte();
                                int cmd = dis.readUnsignedByte();
                                if (magic != 0x4F524C59 || ver != 1) {
                                    cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                    return;
                                }
                                if (cmd == 1) { // CMD_PING_TARGET
                                    int ipLen = dis.readUnsignedByte();
                                    byte[] ipB = new byte[ipLen];
                                    dis.readFully(ipB);
                                    int tPort = dis.readUnsignedShort();
                                    int tmo = dis.readUnsignedShort();
                                    String tIp = new String(ipB, StandardCharsets.UTF_8);
                                    try (Socket probe = new Socket()) {
                                        probe.connect(new java.net.InetSocketAddress(tIp, tPort), tmo);
                                        cos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                    } catch (IOException err) {
                                        cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                    }
                                    cos.flush();
                                } else if (cmd == 2) { // CMD_TCP_TUNNEL
                                    int ipLen = dis.readUnsignedByte();
                                    byte[] ipB = new byte[ipLen];
                                    dis.readFully(ipB);
                                    int tPort = dis.readUnsignedShort();
                                    String tIp = new String(ipB, StandardCharsets.UTF_8);
                                    try (Socket target = new Socket(tIp, tPort)) {
                                        cos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                        cos.flush();
                                        InputStream cIn = clientSock.getInputStream();
                                        OutputStream tOut = target.getOutputStream();
                                        Thread pump = new Thread(() -> {
                                            try {
                                                byte[] b = new byte[8192];
                                                int n;
                                                while ((n = cIn.read(b)) != -1) {
                                                    tOut.write(b, 0, n);
                                                    tOut.flush();
                                                }
                                            } catch (Throwable ignored) {}
                                        }, "mock-orly-c2t");
                                        pump.setDaemon(true);
                                        pump.start();
                                        InputStream tIn = target.getInputStream();
                                        byte[] b = new byte[8192];
                                        int n;
                                        while ((n = tIn.read(b)) != -1) {
                                            cos.write(b, 0, n);
                                            cos.flush();
                                        }
                                    } catch (IOException err) {
                                        cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                        cos.flush();
                                    }
                                } else if (cmd == 3) { // CMD_UDP_BRIDGE
                                    int cvp = dis.readUnsignedShort();
                                    int cap = dis.readUnsignedShort();
                                    int sLen = dis.readUnsignedByte();
                                    byte[] sB = new byte[sLen];
                                    dis.readFully(sB);
                                    if (cvp < 1024 || cap < 1024 || sB.length == 0) {
                                        cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                        cos.flush();
                                        return;
                                    }
                                    byte[] rb = "127.0.0.1".getBytes(StandardCharsets.UTF_8);
                                    ByteArrayOutputStream bos = new ByteArrayOutputStream();
                                    bos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                    bos.write(rb.length);
                                    bos.write(rb);
                                    bos.write((45001 >>> 8) & 0xFF);
                                    bos.write(45001 & 0xFF);
                                    bos.write((45002 >>> 8) & 0xFF);
                                    bos.write(45002 & 0xFF);
                                    cos.write(bos.toByteArray());
                                    cos.flush();
                                    byte[] hold = new byte[16];
                                    while (dis.read(hold) != -1) {}
                                    udpBridgeClosedCheck.set(1);
                                }
                            } catch (Throwable ignored) {}
                        }, "mock-orly-h");
                        h.setDaemon(true);
                        h.start();
                    }
                } catch (Throwable ignored) {}
            }, "mock-orly-srv");
            relayThread.setDaemon(true);
            relayThread.start();

            // 1. Ping reachable target via relay & reject unreachable port via relay
            assertTrue(LanRelayClient.pingTarget("127.0.0.1", relayPort, "127.0.0.1", adbPort, 1500, null),
                    "pingTarget must return true for reachable ADB port");
            int deadPort;
            try (ServerSocket dead = new ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))) {
                deadPort = dead.getLocalPort();
            }
            assertTrue(!LanRelayClient.pingTarget("127.0.0.1", relayPort, "127.0.0.1", deadPort, 800, null),
                    "pingTarget must return false for closed port");

            // 2. Full ADB RSA handshake + 5 back-to-back execShellCommand bursts tunneled via ORLY CMD_TCP_TUNNEL
            try (AdbTcpClient viaRelay = AdbTcpClient.connectViaRelay(
                    "127.0.0.1", relayPort, "127.0.0.1", adbPort, crypto, 5000, null, null)) {
                assertTrue(viaRelay.getDeviceBanner().contains("Pixel_3_XL"),
                        "connectViaRelay banner mismatch");
                for (int burst = 0; burst < 5; burst++) {
                    String shellOut = viaRelay.execShellCommand("echo RELAY_SHELL_OK", 3000L);
                    assertTrue(shellOut.contains("RELAY_SHELL_OK"),
                            "connectViaRelay execShellCommand burst " + burst + " mismatch: " + shellOut);
                }
            }

            // 3. Open UDP bridge & verify response parsing + close notification
            try (LanRelayClient.UdpBridgeSession bridge = LanRelayClient.openUdpBridge(
                    "127.0.0.1", relayPort, "127.0.0.1", 40001, 40002, 2000, null)) {
                assertTrue("127.0.0.1".equals(bridge.relayIp), "UDP bridge relayIp mismatch: " + bridge.relayIp);
                assertTrue(bridge.relayVideoPort == 45001, "UDP bridge video port mismatch: " + bridge.relayVideoPort);
                assertTrue(bridge.relayAudioPort == 45002, "UDP bridge audio port mismatch: " + bridge.relayAudioPort);
                assertTrue(bridge.isAlive(), "UDP bridge control socket must stay alive before close");
            }
            long waitDeadline = System.currentTimeMillis() + 1500L;
            while (udpBridgeClosedCheck.get() == 0 && System.currentTimeMillis() < waitDeadline) {
                Thread.sleep(20L);
            }
            assertTrue(udpBridgeClosedCheck.get() == 1, "Closing UdpBridgeSession did not close control socket");
        }
    }

    private static void testStreamVideoReaderLocal0() throws Exception {
        File tmpDir = Files.createTempDirectory("stream-vid-test").toFile();
        AdbCrypto crypto = AdbCrypto.loadOrCreate(tmpDir);

        final byte[] h264Cfg = new byte[]{0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1F, 0, 0, 0, 1, 0x68, (byte) 0xEE};
        final byte[] hevcKey = new byte[]{0, 0, 0, 1, 0x40, 0x01, 0, 0, 0, 1, 0x26, 0x01, (byte) 0xAF, 0x11, 0x22};

        try (ServerSocket adbSrv = new ServerSocket(0, 2, InetAddress.getByName("127.0.0.1"))) {
            Thread srvThread = new Thread(() -> {
                try (Socket s = adbSrv.accept()) {
                    InputStream in = s.getInputStream();
                    OutputStream out = s.getOutputStream();
                    readAdbPkt(in); // A_CNXN
                    writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, new byte[20]);
                    readAdbPktWithData(in); // AUTH_SIGNATURE
                    writeAdbPkt(out, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536,
                            "device::ro.product.model=Test;\0".getBytes(StandardCharsets.UTF_8));
                    byte[][] openPkt = readAdbPktWithData(in);
                    int lid = readIntLE(openPkt[0], 4);
                    writeAdbPkt(out, AdbTcpClient.A_OKAY, 777, lid, null);

                    ByteArrayOutputStream vidStreamBytes = new ByteArrayOutputStream();
                    byte[] h1 = new byte[18];
                    putIntBE(h1, 0, StreamVideoReader.VIDEO_STREAM_MAGIC);
                    putIntBE(h1, 4, 1);
                    h1[8] = (byte) UdpVideoReceiver.FLAG_CONFIG;
                    h1[9] = 0;
                    h1[10] = (byte) (1080 >>> 8); h1[11] = (byte) (1080 & 0xFF);
                    h1[12] = (byte) (2160 >>> 8); h1[13] = (byte) (2160 & 0xFF);
                    putIntBE(h1, 14, h264Cfg.length);
                    vidStreamBytes.write(h1);
                    vidStreamBytes.write(h264Cfg);

                    byte[] h2 = new byte[18];
                    putIntBE(h2, 0, StreamVideoReader.VIDEO_STREAM_MAGIC);
                    putIntBE(h2, 4, 2);
                    h2[8] = (byte) (UdpVideoReceiver.FLAG_KEYFRAME | UdpVideoReceiver.FLAG_CODEC_HEVC | UdpVideoReceiver.FLAG_CAMERA_STREAM);
                    h2[9] = 1;
                    h2[10] = (byte) (1440 >>> 8); h2[11] = (byte) (1440 & 0xFF);
                    h2[12] = (byte) (2960 >>> 8); h2[13] = (byte) (2960 & 0xFF);
                    putIntBE(h2, 14, hevcKey.length);
                    vidStreamBytes.write(h2);
                    vidStreamBytes.write(hevcKey);

                    writeAdbPkt(out, AdbTcpClient.A_WRTE, 777, lid, vidStreamBytes.toByteArray());
                    writeAdbPkt(out, AdbTcpClient.A_CLSE, 777, lid, null);
                } catch (Throwable ignored) {}
            }, "mock-adb-vid-srv");
            srvThread.setDaemon(true);
            srvThread.start();

            CountDownLatch gotTwo = new CountDownLatch(2);
            List<byte[]> frames = new ArrayList<>();
            List<Integer> codecs = new ArrayList<>();
            List<Boolean> keys = new ArrayList<>();
            List<Boolean> cams = new ArrayList<>();
            List<int[]> dims = new ArrayList<>();

            try (AdbTcpClient adb = AdbTcpClient.connect("127.0.0.1", adbSrv.getLocalPort(), crypto, 3000, null)) {
                AdbTcpClient.AdbStream vidStream = adb.openRawLocalAbstractWithRetry("udpmirror_test_vid", 3000L);
                StreamVideoReader reader = new StreamVideoReader(vidStream, new UdpVideoReceiver.Listener() {
                    @Override
                    public void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey) {}

                    @Override
                    public void onVideoFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey, int codecId, boolean isCameraStream) {
                        frames.add(Arrays.copyOf(data, length));
                        codecs.add(codecId);
                        keys.add(isKey);
                        cams.add(isCameraStream);
                        dims.add(new int[]{vidW, vidH});
                        gotTwo.countDown();
                    }

                    @Override
                    public void onRequestIDR() {}

                    @Override
                    public void onTelemetry(UdpVideoReceiver.Telemetry telemetry) {}
                });
                reader.start();
                assertTrue(gotTwo.await(3, TimeUnit.SECONDS), "Timed out reading StreamVideoReader local 0 frames");
                reader.stop();
            }

            assertTrue(Arrays.equals(h264Cfg, frames.get(0)), "StreamVideoReader frame 0 payload mismatch");
            assertTrue(codecs.get(0) == UdpVideoReceiver.CODEC_H264 && !keys.get(0), "Frame 0 codec/key mismatch");
            assertTrue(Arrays.equals(hevcKey, frames.get(1)), "StreamVideoReader frame 1 payload mismatch");
            assertTrue(codecs.get(1) == UdpVideoReceiver.CODEC_HEVC && keys.get(1) && cams.get(1), "Frame 1 HEVC/key/cam mismatch");
            assertTrue(dims.get(1)[0] == 1440 && dims.get(1)[1] == 2960, "Frame 1 dimension mismatch");
        }
    }

    private static void testAudioStreamClientAdbStream() throws Exception {
        File tmpDir = Files.createTempDirectory("stream-aud-test").toFile();
        AdbCrypto crypto = AdbCrypto.loadOrCreate(tmpDir);
        final CountDownLatch gotAudu = new CountDownLatch(1);
        final AtomicReference<byte[]> receivedAudu = new AtomicReference<>();

        short[] srcPcm = new short[160];
        for (int i = 0; i < srcPcm.length; i++) srcPcm[i] = (short) ((i % 20 - 10) * 800);
        byte[] adpcmOut = new byte[AudioStreamClient.HEADER_SIZE + 512];
        int encLen = AudioStreamClient.ImaAdpcmDecoder.encodeBlock(srcPcm, 160, 1, adpcmOut, AudioStreamClient.HEADER_SIZE);
        AudioStreamClient.writeHeader(
                adpcmOut, 0, AudioStreamClient.MAGIC_AUDS, 1, 10,
                AudioStreamClient.CODEC_IMA_ADPCM, 1, 160, encLen, AudioStreamClient.STREAM_MEDIA, 0);
        final byte[] audsFrame = Arrays.copyOf(adpcmOut, AudioStreamClient.HEADER_SIZE + encLen);

        try (ServerSocket adbSrv = new ServerSocket(0, 2, InetAddress.getByName("127.0.0.1"))) {
            Thread srvThread = new Thread(() -> {
                try (Socket s = adbSrv.accept()) {
                    InputStream in = s.getInputStream();
                    OutputStream out = s.getOutputStream();
                    readAdbPkt(in);
                    writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, new byte[20]);
                    readAdbPktWithData(in);
                    writeAdbPkt(out, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536, "device::test\0".getBytes(StandardCharsets.UTF_8));
                    byte[][] openPkt = readAdbPktWithData(in);
                    int lid = readIntLE(openPkt[0], 4);
                    writeAdbPkt(out, AdbTcpClient.A_OKAY, 888, lid, null);
                    for (int seq = 1; seq <= 3; seq++) {
                        byte[] pktSeq = Arrays.copyOf(audsFrame, audsFrame.length);
                        AudioStreamClient.writeHeader(
                                pktSeq, 0, AudioStreamClient.MAGIC_AUDS, seq, seq * 10,
                                AudioStreamClient.CODEC_IMA_ADPCM, 1, 160, encLen, AudioStreamClient.STREAM_MEDIA, 0);
                        writeAdbPkt(out, AdbTcpClient.A_WRTE, 888, lid, pktSeq);
                    }

                    while (true) {
                        byte[][] pkt = readAdbPktWithData(in);
                        int cmd = readIntLE(pkt[0], 0);
                        if (cmd == AdbTcpClient.A_WRTE && pkt[1].length >= AudioStreamClient.HEADER_SIZE) {
                            receivedAudu.set(pkt[1]);
                            gotAudu.countDown();
                            writeAdbPkt(out, AdbTcpClient.A_OKAY, 888, lid, null);
                            break;
                        }
                    }
                } catch (Throwable ignored) {}
            }, "mock-adb-aud-srv");
            srvThread.setDaemon(true);
            srvThread.start();

            CountDownLatch playedAudio = new CountDownLatch(1);
            try (AdbTcpClient adb = AdbTcpClient.connect("127.0.0.1", adbSrv.getLocalPort(), crypto, 3000, null)) {
                AdbTcpClient.AdbStream audStream = adb.openRawLocalAbstractWithRetry("udpmirror_test_aud", 3000L);
                AudioStreamClient ac = AudioStreamClient.forAdbStream(audStream, new AudioStreamClient.AudioOutputSink() {
                    @Override
                    public void onFormatChanged(int sampleRateHz, int channels, int streamKind) {}

                    @Override
                    public void writePcm16(short[] pcm, int sampleCount, int sampleRateHz, int channels, int streamKind) {
                        if (sampleCount > 0 && sampleRateHz == 16000) playedAudio.countDown();
                    }

                    @Override
                    public void onIdle() {}

                    @Override
                    public void close() {}
                });
                ac.start();
                assertTrue(playedAudio.await(3, TimeUnit.SECONDS), "AudioStreamClient.forAdbStream did not decode AUDS");
                assertTrue(ac.sendUplinkPcm16(srcPcm, 160, 1, 16000, true), "sendUplinkPcm16 over AdbStream failed");
                assertTrue(gotAudu.await(3, TimeUnit.SECONDS), "Did not receive AUDU uplink frame on mock ADB server");
                byte[] audu = receivedAudu.get();
                AudioStreamClient.AudioHeader h = AudioStreamClient.parseHeader(audu, 0, audu.length);
                assertTrue(h != null && h.magic == AudioStreamClient.MAGIC_AUDU && h.payloadLen > 0, "AUDU header mismatch");
                ac.stop();
            }
        }
    }

    private static void testLanRelayClientOrlyV2AndHandshake() throws Exception {
        byte[] z = LanRelayClient.sha256TokenHash("  ");
        assertTrue(z.length == 32 && Arrays.equals(new byte[32], z), "Blank ORLY v2 tokenHash must be 32 zero bytes");
        byte[] h = LanRelayClient.sha256TokenHash("top-secret-42");
        byte[] expH = MessageDigest.getInstance("SHA-256").digest("orly-v2-auth:top-secret-42".getBytes(StandardCharsets.UTF_8));
        assertTrue(Arrays.equals(expH, h), "ORLY v2 SHA-256 mismatch");

        String[] hp1 = LanRelayClient.parseHostPort("relay.omni.test:7788", 5579);
        assertTrue("relay.omni.test".equals(hp1[0]) && "7788".equals(hp1[1]), "parseHostPort host:port mismatch");
        String[] hp2 = LanRelayClient.parseHostPort("relay.omni.test", 5579);
        assertTrue("relay.omni.test".equals(hp2[0]) && "5579".equals(hp2[1]), "parseHostPort bare host mismatch");

        File tmpDir = Files.createTempDirectory("orly-v2-test").toFile();
        AdbCrypto crypto = AdbCrypto.loadOrCreate(tmpDir);

        try (ServerSocket adbSrv = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
             ServerSocket relaySrv = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))) {
            final int adbPort = adbSrv.getLocalPort();
            final int relayPort = relaySrv.getLocalPort();

            Thread adbThread = new Thread(() -> {
                try {
                    while (!adbSrv.isClosed()) {
                        Socket s = adbSrv.accept();
                        Thread c = new Thread(() -> {
                            try (Socket cs = s) {
                                InputStream in = cs.getInputStream();
                                OutputStream out = cs.getOutputStream();
                                readAdbPkt(in);
                                writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, new byte[20]);
                                readAdbPktWithData(in);
                                writeAdbPkt(out, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536,
                                        "device::ro.product.model=Pixel_3_XL;\0".getBytes(StandardCharsets.UTF_8));
                                byte[][] openPkt = readAdbPktWithData(in);
                                int lid = readIntLE(openPkt[0], 4);
                                writeAdbPkt(out, AdbTcpClient.A_OKAY, 901, lid, null);
                                writeAdbPkt(out, AdbTcpClient.A_WRTE, 901, lid, "ORLY_V2_ADB_OK\n".getBytes(StandardCharsets.UTF_8));
                                writeAdbPkt(out, AdbTcpClient.A_CLSE, 901, lid, null);
                            } catch (Throwable ignored) {}
                        });
                        c.setDaemon(true);
                        c.start();
                    }
                } catch (Throwable ignored) {}
            }, "mock-adb-v2");
            adbThread.setDaemon(true);
            adbThread.start();

            Thread relayThread = new Thread(() -> {
                try {
                    while (!relaySrv.isClosed()) {
                        Socket cs = relaySrv.accept();
                        Thread hThread = new Thread(() -> {
                            try (Socket clientSock = cs) {
                                java.io.DataInputStream dis = new java.io.DataInputStream(clientSock.getInputStream());
                                OutputStream cos = clientSock.getOutputStream();
                                int magic = dis.readInt();
                                int ver = dis.readUnsignedByte();
                                int cmd = dis.readUnsignedByte();
                                if (magic != 0x4F524C59) return;
                                if (ver == 1 && cmd == 2) {
                                    int ipLen = dis.readUnsignedByte();
                                    byte[] ipb = new byte[ipLen];
                                    dis.readFully(ipb);
                                    int tPort = dis.readUnsignedShort();
                                    try (Socket t = new Socket(new String(ipb, StandardCharsets.UTF_8), tPort)) {
                                        cos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                        cos.flush();
                                        t.getOutputStream().write("P2P_V1_OK".getBytes(StandardCharsets.UTF_8));
                                        t.getOutputStream().flush();
                                    }
                                    return;
                                }
                                if (ver != 2) return;
                                byte[] tok = new byte[32];
                                dis.readFully(tok);
                                if (!Arrays.equals(tok, h)) {
                                    cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                    cos.flush();
                                    return;
                                }
                                if (cmd == 5) { // CMD_LIST_AGENTS
                                    byte[] idb = "agent-p3xl".getBytes(StandardCharsets.UTF_8);
                                    byte[] nmb = "Pixel 3 XL".getBytes(StandardCharsets.UTF_8);
                                    ByteArrayOutputStream bos = new ByteArrayOutputStream();
                                    bos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                    bos.write(0); bos.write(1);
                                    bos.write(idb.length); bos.write(idb);
                                    bos.write(nmb.length); bos.write(nmb);
                                    bos.write((adbPort >>> 8) & 0xFF); bos.write(adbPort & 0xFF);
                                    bos.write((5567 >>> 8) & 0xFF); bos.write(5567 & 0xFF);
                                    cos.write(bos.toByteArray());
                                    cos.flush();
                                } else if (cmd == 6) { // CMD_DIAL_AGENT
                                    int idLen = dis.readUnsignedByte();
                                    byte[] idb = new byte[idLen];
                                    dis.readFully(idb);
                                    int tPort = dis.readUnsignedShort();
                                    if (!"agent-p3xl".equals(new String(idb, StandardCharsets.UTF_8))) {
                                        cos.write(new byte[]{0x52, 0x45, 0x52, 0x52});
                                        cos.flush();
                                        return;
                                    }
                                    try (Socket target = new Socket("127.0.0.1", tPort)) {
                                        cos.write(new byte[]{0x52, 0x4F, 0x4B, 0x31});
                                        cos.flush();
                                        InputStream cIn = clientSock.getInputStream();
                                        OutputStream tOut = target.getOutputStream();
                                        Thread pump = new Thread(() -> {
                                            try {
                                                byte[] b = new byte[8192];
                                                int n;
                                                while ((n = cIn.read(b)) != -1) {
                                                    tOut.write(b, 0, n);
                                                    tOut.flush();
                                                }
                                            } catch (Throwable ignored) {}
                                        });
                                        pump.setDaemon(true);
                                        pump.start();
                                        InputStream tIn = target.getInputStream();
                                        byte[] b = new byte[8192];
                                        int n;
                                        while ((n = tIn.read(b)) != -1) {
                                            cos.write(b, 0, n);
                                            cos.flush();
                                        }
                                    }
                                }
                            } catch (Throwable ignored) {}
                        });
                        hThread.setDaemon(true);
                        hThread.start();
                    }
                } catch (Throwable ignored) {}
            }, "mock-orly-v2-srv");
            relayThread.setDaemon(true);
            relayThread.start();

            boolean rejectedBadTok = false;
            try {
                LanRelayClient.listAgents("127.0.0.1", relayPort, "wrong", 1500, null);
            } catch (IOException expected) {
                rejectedBadTok = true;
            }
            assertTrue(rejectedBadTok, "Wrong ORLY v2 token must fail listAgents");

            List<LanRelayClient.RelayAgentInfo> listed = LanRelayClient.listAgents(
                    "127.0.0.1", relayPort, "top-secret-42", 2000, null);
            assertTrue(listed.size() == 1 && "agent-p3xl".equals(listed.get(0).deviceId)
                    && "Pixel 3 XL".equals(listed.get(0).name) && listed.get(0).adbPort == adbPort,
                    "ORLY v2 LIST_AGENTS parsed data mismatch");

            try (AdbTcpClient viaV2 = AdbTcpClient.connectViaRelayAgent(
                    "127.0.0.1", relayPort, "top-secret-42", "agent-p3xl", adbPort, crypto, 4000, null, null)) {
                assertTrue(viaV2.getDeviceBanner().contains("Pixel_3_XL"), "ORLY v2 ADB banner mismatch");
                String out = viaV2.execShellCommand("echo ORLY_V2_ADB_OK", 3000L);
                assertTrue(out.contains("ORLY_V2_ADB_OK"), "ORLY v2 ADB shell mismatch");
            }

            try (ServerSocket rawEcho = new ServerSocket(0, 2, InetAddress.getByName("127.0.0.1"));
                 Socket preConn = new Socket("127.0.0.1", relayPort)) {
                Thread accEcho = new Thread(() -> {
                    try (Socket s = rawEcho.accept()) {
                        byte[] b = new byte[9];
                        new java.io.DataInputStream(s.getInputStream()).readFully(b);
                        assertTrue("P2P_V1_OK".equals(new String(b, StandardCharsets.UTF_8)), "rawEcho P2P_V1_OK mismatch");
                    } catch (Throwable ignored) {}
                });
                accEcho.setDaemon(true);
                accEcho.start();
                Socket tun = LanRelayClient.handshakeTcpTunnelOnSocket(preConn, "127.0.0.1", rawEcho.getLocalPort(), 2000);
                assertTrue(tun == preConn, "handshakeTcpTunnelOnSocket must return socket on ROK1");
                accEcho.join(1500);
            }
        }
    }

    private static void testOmniPairCodeAndZxingRoundTrip() throws Exception {
        String encoded = OmniPairCode.encodeOmniPair(
                "agent-1", "Pixel 3 XL", "192.168.1.196", 5555, 5567,
                "relay.example.com", 5579, "tok=1+2", true,
                "DIRECT-AB-Pixel3", "secret99", "192.168.49.1");
        OmniPairCode p = OmniPairCode.parse(encoded);
        assertTrue(p != null && p.kind == OmniPairCode.Kind.OMNI_PAIR, "OMNI_PAIR kind");
        assertTrue("agent-1".equals(p.id) && "Pixel 3 XL".equals(p.name)
                && "192.168.1.196".equals(p.ip) && p.adbPort == 5555 && p.pxdrPort == 5567
                && "relay.example.com".equals(p.relayHost) && p.relayPort == 5579
                && "tok=1+2".equals(p.relayToken) && p.awareEnabled
                && "DIRECT-AB-Pixel3".equals(p.p2pSsid) && "secret99".equals(p.p2pPass),
                "OMNI_PAIR round-trip mismatch");

        OmniPairCode ip = OmniPairCode.parse("192.168.1.196:5555");
        assertTrue(ip != null && ip.kind == OmniPairCode.Kind.DIRECT_IP && ip.adbPort == 5555, "DIRECT_IP");
        OmniPairCode adbUrl = OmniPairCode.parse("adb://10.0.0.5:41234");
        assertTrue(adbUrl != null && adbUrl.kind == OmniPairCode.Kind.DIRECT_IP && adbUrl.adbPort == 41234, "adb:// URL");
        OmniPairCode tls = OmniPairCode.parse("WIFI:T:ADB;S:studio-abc;P:pass123;;");
        assertTrue(tls != null && tls.kind == OmniPairCode.Kind.ADB_TLS_PAIR
                && "studio-abc".equals(tls.adbTlsService) && "pass123".equals(tls.adbTlsPassword), "ADB_TLS_PAIR");
        OmniPairCode p2p = OmniPairCode.parse("WIFI:T:WPA;S:DIRECT-XY;P:pw456;;");
        assertTrue(p2p != null && p2p.kind == OmniPairCode.Kind.WIFI_P2P
                && "DIRECT-XY".equals(p2p.p2pSsid) && "pw456".equals(p2p.p2pPass), "WIFI_P2P");
        assertTrue(OmniPairCode.parse("https://example.com/foo") == null, "reject http URL");

        // ZXing encode -> decode round-trip
        com.google.zxing.common.BitMatrix bm = new com.google.zxing.qrcode.QRCodeWriter()
                .encode(encoded, com.google.zxing.BarcodeFormat.QR_CODE, 320, 320);
        int w = bm.getWidth();
        int h = bm.getHeight();
        int[] pixels = new int[w * h];
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                pixels[y * w + x] = bm.get(x, y) ? 0xFF000000 : 0xFFFFFFFF;
            }
        }
        com.google.zxing.RGBLuminanceSource src = new com.google.zxing.RGBLuminanceSource(w, h, pixels);
        com.google.zxing.BinaryBitmap bb = new com.google.zxing.BinaryBitmap(new com.google.zxing.common.HybridBinarizer(src));
        String decoded = new com.google.zxing.qrcode.QRCodeReader().decode(bb).getText();
        assertTrue(encoded.equals(decoded), "ZXing QR round-trip mismatch");
    }

    private static void testHappyEyeballsRacer() throws Exception {
        AtomicInteger closedLosers = new AtomicInteger(0);
        List<HappyEyeballsRacer.Attempt<String>> attempts = new ArrayList<>();
        attempts.add(new HappyEyeballsRacer.Attempt<String>() {
            public String label() { return "slow"; }
            public String run() throws Exception {
                Thread.sleep(600L);
                return "SLOW_WINNER";
            }
        });
        attempts.add(new HappyEyeballsRacer.Attempt<String>() {
            public String label() { return "fast"; }
            public String run() throws Exception {
                Thread.sleep(30L);
                return "FAST_WINNER";
            }
        });
        long t0 = System.currentTimeMillis();
        HappyEyeballsRacer.RaceResult<String> res = HappyEyeballsRacer.race(
                attempts, 80L, 100L, () -> false, s -> closedLosers.incrementAndGet());
        long elapsed = System.currentTimeMillis() - t0;
        assertTrue(res != null && res.index == 1 && "FAST_WINNER".equals(res.value),
                "Expected fast route #1 to win, got " + (res == null ? "null" : res.value));
        assertTrue(elapsed < 450L, "Expected racer to return fast (<450ms), took " + elapsed + "ms");
        Thread.sleep(700L);
        assertTrue(closedLosers.get() == 1, "Expected slow loser to be closed, closed=" + closedLosers.get());

        // All fail -> throws error
        boolean threw = false;
        try {
            HappyEyeballsRacer.race(
                    java.util.Collections.singletonList(new HappyEyeballsRacer.Attempt<String>() {
                        public String label() { return "fail"; }
                        public String run() throws Exception { throw new IOException("boom"); }
                    }),
                    50L, 50L, () -> false, null
            );
        } catch (IOException expected) {
            threw = true;
        }
        assertTrue(threw, "Expected IOException when all attempts fail");
    }

    private static void testDismissedDeviceSet() {
        DismissedDeviceSet set = new DismissedDeviceSet();
        set.addDevice("192.168.1.196:5555", "pixel-agent-1", "192.168.1.196");
        assertTrue(set.matches("192.168.1.196:5555", "", ""), "Should match by id");
        assertTrue(set.matches("agent:pixel-agent-1", "pixel-agent-1", "agent:pixel-agent-1"), "Should match by peerId");
        assertTrue(set.matches("192.168.1.196:5556", "", "192.168.1.196"), "Should match by real IP");
        assertTrue(!set.matches("192.168.1.200:5555", "other-agent", "192.168.1.200"), "Should not match unrelated device");

        // Synthetic agent: IP must not be stored as an ip: key that could over-match
        DismissedDeviceSet synth = new DismissedDeviceSet();
        synth.addDevice("agent:abc", "abc", "agent:abc");
        assertTrue(synth.matches("agent:abc", "abc", "agent:abc"), "Synthetic agent should match by id/peer");
        assertTrue(!synth.matches("other:5555", "xyz", "agent:abc"), "Synthetic agent IP must not over-match");

        String ser = set.serialize();
        DismissedDeviceSet loaded = DismissedDeviceSet.deserialize(ser);
        assertTrue(loaded.size() == set.size(), "Roundtrip size mismatch");
        assertTrue(loaded.matches("192.168.1.196:5555", "pixel-agent-1", "192.168.1.196"), "Roundtrip match failed");

        loaded.removeMatching("192.168.1.196:5555", "pixel-agent-1", "192.168.1.196");
        assertTrue(!loaded.matches("192.168.1.196:5555", "pixel-agent-1", "192.168.1.196"), "Unhide should remove matching keys");
        assertTrue(loaded.size() == 0, "Unhide should empty set");

        set.clear();
        assertTrue(set.size() == 0, "Clear should empty set");
    }

    private static void assertEq(Object expected, Object actual, String msg) {
        if (expected == null ? actual != null : !expected.equals(actual)) {
            throw new AssertionError(msg + " (expected=" + expected + ", actual=" + actual + ")");
        }
    }

    private static void testAgentPxdrJsonAndFrameRoundTrip() throws Exception {
        String tricky = "Chào \"Omni\" \\ test\nline2 {\"fake\":\"val\"}";
        String json = "{\"v\":2,\"id\":\"agent-1\",\"name\":\"" + PxdrProtocol.escapeJson(tricky)
                + "\",\"lat\":-10.762622,\"lon\":106.660172,\"canReply\":true,\"adbPort\":5555,\"nested\":{\"a\":1}}";
        Map<String, String> parsed = PxdrProtocol.parseJsonObject(json);
        assertEq("2", parsed.get("v"), "beacon version");
        assertEq("agent-1", PxdrProtocol.jsonStr(parsed, "id", ""), "id");
        assertEq(tricky, PxdrProtocol.jsonStr(parsed, "name", ""), "tricky escaped name");
        assertTrue(Math.abs(PxdrProtocol.jsonDouble(parsed, "lat", 0.0) + 10.762622) < 1e-6, "negative lat");
        assertTrue(Math.abs(PxdrProtocol.jsonDouble(parsed, "lon", 0.0) - 106.660172) < 1e-6, "lon");
        assertTrue(PxdrProtocol.jsonBool(parsed, "canReply", false), "canReply");
        assertEq(5555, PxdrProtocol.jsonInt(parsed, "adbPort", 0), "adbPort");
        assertEq("", PxdrProtocol.jsonStr(parsed, "a", ""), "nested inner key must not leak");
        assertEq("a\"b\nc", PxdrProtocol.unescapeJson("a\\\"b\\nc"), "unescapeJson");
        assertEq("€", PxdrProtocol.unescapeJson("\\u20ac"), "unicode unescape");

        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        String meta = "{\"id\":\"p1\",\"name\":\"Pixel Fold\",\"os\":\"android\",\"notifKey\":\"0|com.msg|1|null|1000\",\"canReply\":true,\"otp\":\"482910\"}";
        byte[] icon = new byte[]{1, 2, 3, 4, 5, 6};
        PxdrProtocol.writeFrameHeader(bos, PxdrProtocol.KIND_NOTIF_POST, meta, icon.length);
        bos.write(icon);
        PxdrProtocol.writeOkay(bos);

        byte[] raw = bos.toByteArray();
        assertEq(PxdrProtocol.MAGIC_PXDR, PxdrProtocol.getIntBE(raw, 0), "magic PXDR");
        assertEq(PxdrProtocol.KIND_NOTIF_POST, raw[4], "kind NOTIF_POST");

        ByteArrayInputStream bis = new ByteArrayInputStream(raw);
        PxdrProtocol.FrameHeader hdr = PxdrProtocol.readFrameHeader(bis);
        assertEq(PxdrProtocol.KIND_NOTIF_POST, hdr.kind, "decoded kind");
        assertEq("Pixel Fold", PxdrProtocol.jsonStr(hdr.meta, "name", ""), "decoded name");
        assertEq("482910", PxdrProtocol.jsonStr(hdr.meta, "otp", ""), "decoded otp");
        assertTrue(PxdrProtocol.jsonBool(hdr.meta, "canReply", false), "decoded canReply");
        assertEq((long) icon.length, hdr.dataLen, "decoded dataLen");
        byte[] payload = new byte[(int) hdr.dataLen];
        PxdrProtocol.readExact(bis, payload, 0, payload.length);
        assertEq((byte) 6, payload[5], "payload byte");
        byte[] okay = new byte[4];
        PxdrProtocol.readExact(bis, okay, 0, 4);
        assertEq(PxdrProtocol.MAGIC_OKAY, PxdrProtocol.getIntBE(okay, 0), "magic OKAY");
    }

    private static void testAgentOtpOgpsFilenamesAndUrls() {
        assertEq("482910", PxdrProtocol.extractOtp("Mã OTP của bạn là: 482910 (hiệu lực 5 phút)"), "VI OTP");
        assertEq("123456", PxdrProtocol.extractOtp("G-123456 is your Google verification code."), "Google G- OTP");
        assertEq("849201", PxdrProtocol.extractOtp("FB-849201 is your confirmation code"), "FB- OTP");
        assertEq("884422", PxdrProtocol.extractOtp("Year 2026 verification code 884422"), "skip year 2026");
        assertEq("9042", PxdrProtocol.extractOtp("Use verification code 9042 to sign in."), "4-digit OTP");
        assertEq("77889900", PxdrProtocol.extractOtp("Security token: 77889900"), "8-digit OTP");
        assertEq("", PxdrProtocol.extractOtp("Hóa đơn 500000 VND ngày 2026-12-16"), "non-OTP invoice");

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
        assertEq(12.0f, fix.accMeters, "OGPS acc");
        assertEq(275.0f, fix.bearingDeg, "OGPS bearing");
        assertTrue(fix.enabled, "OGPS enabled=true");

        int p3Off = (5 & 0xFFFF) | ((90 & 0x1FF) << 16);
        PxdrProtocol.putIntBE(pkt, 12, p3Off);
        PxdrProtocol.OgpsFix fixOff = PxdrProtocol.parseOgpsPacket(pkt, 16);
        assertTrue(fixOff != null && !fixOff.enabled, "OGPS enabled=false");

        assertEq("photo.png", PxdrProtocol.sanitizeFilename("../../etc/photo.png"), "sanitize path traversal");
        assertTrue(PxdrProtocol.isImageFilename("IMG_001.HEIC"), "HEIC image");
        assertTrue(PxdrProtocol.isVideoFilename("clip.mp4"), "MP4 video");
        assertTrue(!PxdrProtocol.isImageFilename("doc.pdf"), "PDF not image");
        assertTrue(PxdrProtocol.isSafeHttpUrl("https://example.com/a?b=1"), "valid https url");
        assertTrue(!PxdrProtocol.isSafeHttpUrl("javascript:alert(1)"), "reject javascript url");
        assertEq("https://youtu.be/abc", PxdrProtocol.extractShareUrl("Check this https://youtu.be/abc"), "extract share url");
    }

    private static void testAgentOsecAndAccessibilityMerge() throws Exception {
        byte[] pkt = new byte[16];
        PxdrProtocol.putIntBE(pkt, 0, PxdrProtocol.MAGIC_OSEC);
        PxdrProtocol.putIntBE(pkt, 4, 0b11);
        PxdrProtocol.putIntBE(pkt, 8, 1440);
        PxdrProtocol.putIntBE(pkt, 12, 2960);
        PxdrProtocol.OsecState osec = PxdrProtocol.parseOsecPacket(pkt, 16);
        assertTrue(osec != null && osec.secureScreen && osec.keyguardLocked, "OSEC parsed");
        assertEq(1440, osec.dispW, "OSEC width");
        assertEq(2960, osec.dispH, "OSEC height");

        PxdrProtocol.putIntBE(pkt, 4, 0b01);
        PxdrProtocol.OsecState secureOnly = PxdrProtocol.parseOsecPacket(pkt, 16);
        assertTrue(secureOnly != null && secureOnly.secureScreen && !secureOnly.keyguardLocked, "OSEC secure only");
        assertTrue(PxdrProtocol.parseOsecPacket(pkt, 12) == null, "short OSEC ignored");
        PxdrProtocol.putIntBE(pkt, 0, 0x12345678);
        assertTrue(PxdrProtocol.parseOsecPacket(pkt, 16) == null, "bad OSEC magic ignored");

        String full = "local.mike.pixel3controller/local.mike.pixel3controller.agent.SecureUiAccessibilityService";
        String shortForm = PxdrProtocol.shortComponentForm(full);
        assertEq("local.mike.pixel3controller/.agent.SecureUiAccessibilityService", shortForm, "short form");
        assertEq(full, PxdrProtocol.mergeColonComponent("", full), "merge empty");
        assertEq(
                "com.google.android.marvin.talkback/.TalkBackService:" + full,
                PxdrProtocol.mergeColonComponent("com.google.android.marvin.talkback/.TalkBackService", full),
                "preserve existing TalkBack"
        );
        assertEq(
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

    private static void testAgentOrlyV2ProtocolAndBridge() throws Exception {
        byte[] zeroHash = OrlyV2Protocol.tokenHash("   ");
        assertEq(32, zeroHash.length, "zero tokenHash length");
        assertTrue(Arrays.equals(new byte[32], zeroHash), "blank token zero bytes");

        byte[] th1 = OrlyV2Protocol.tokenHash("secret123");
        byte[] th2 = OrlyV2Protocol.tokenHash(" secret123 ");
        assertTrue(Arrays.equals(th1, th2), "trimmed tokenHash equality");
        byte[] expectedDigest = MessageDigest.getInstance("SHA-256")
                .digest("orly-v2-auth:secret123".getBytes(StandardCharsets.UTF_8));
        assertTrue(Arrays.equals(expectedDigest, th1), "SHA-256 digest mismatch");

        byte[] reg = OrlyV2Protocol.buildRegisterAgentPacket(th1, "pixel-3xl-1", "Pixel 3 XL", 5555, 5567);
        assertEq(OrlyV2Protocol.MAGIC_ORLY, PxdrProtocol.getIntBE(reg, 0), "ORLY magic");
        assertEq((byte) OrlyV2Protocol.VERSION_V2, reg[4], "ORLY version 2");
        assertEq((byte) OrlyV2Protocol.CMD_REGISTER_AGENT, reg[5], "CMD_REGISTER_AGENT");
        assertEq(44 + "pixel-3xl-1".length() + "Pixel 3 XL".length(), reg.length, "register pkt len");

        byte[] acc = OrlyV2Protocol.buildAcceptStreamPacket(th1, 0x0102030405060708L);
        assertEq(46, acc.length, "ACCEPT_STREAM length");
        assertEq((byte) OrlyV2Protocol.CMD_ACCEPT_STREAM, acc[5], "CMD_ACCEPT_STREAM");
        assertEq(0x0102030405060708L, PxdrProtocol.getLongBE(acc, 38), "sessionId BE");

        byte[] openPayload = new byte[10];
        PxdrProtocol.putLongBE(openPayload, 0, 999_001L);
        openPayload[8] = (byte) (5555 >>> 8);
        openPayload[9] = (byte) (5555 & 0xFF);
        OrlyV2Protocol.OpenStreamRequest openReq = OrlyV2Protocol.parseOpenStreamPayload(openPayload);
        assertEq(999_001L, openReq.sessionId, "parsed open sessionId");
        assertEq(5555, openReq.targetPort, "parsed open targetPort");

        assertTrue(OrlyV2Protocol.isPortWhitelisted(5555, 5555, 5567), "allow adbPort");
        assertTrue(OrlyV2Protocol.isPortWhitelisted(5567, 5555, 5567), "allow pxdrPort");
        assertTrue(!OrlyV2Protocol.isPortWhitelisted(22, 5555, 5567), "reject privileged port");
        assertTrue(!OrlyV2Protocol.isPortWhitelisted(8080, 5555, 5567), "reject arbitrary port");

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
        assertEq(OrlyV2Protocol.CMD_PING_TARGET, v1Ping.cmd, "v1 ping cmd");
        assertEq("127.0.0.1", v1Ping.targetIp, "v1 ping ip");
        assertEq(5555, v1Ping.targetPort, "v1 ping port");
        assertEq(1200, v1Ping.timeoutMs, "v1 ping timeout");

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
                assertEq("SPLICE_OK", new String(got, StandardCharsets.UTF_8), "bidirectional splice echo");
            }
        }
    }

    private static void testAgentQrCodeEncoderVersionsAndZxingCrossCheck() throws Exception {
        String encodedPair = OmniPairCode.encodeOmniPair(
                "agent-pixel-3xl",
                "Pixel 3 XL (Đen)",
                "192.168.1.196",
                5555,
                5567,
                "relay.example.com",
                5579,
                "tok+1/2=3",
                true,
                "DIRECT-AB-Pixel3",
                "pass1234",
                "192.168.49.1"
        );
        String[] samples = {
                "hi",
                "omnicute://pair?v=1&ip=192.168.1.196&adb=5555&pxdr=5567",
                encodedPair,
                "omnicute://pair?v=1&id=pixel-3xl-abcdef012345&name=Pixel%203%20XL&ip=192.168.1.196&adb=5555&pxdr=5567&rh=relay.omni-cute.example.com&rp=5579&rt=secret_token_xyz_123456&aw=1&p2ps=DIRECT-XY-Pixel3XL&p2pp=AbCdEfGh1234&p2pi=192.168.49.1"
        };
        for (String s : samples) {
            boolean[][] m = QrCodeEncoder.encode(s);
            assertTrue(m.length >= 21 && (m.length - 17) % 4 == 0, "valid QR size");
            assertTrue(m[0][0] && m[0][6] && m[6][0] && m[3][3], "top-left finder");
            assertTrue(m[0][m.length - 1] && m[0][m.length - 7] && m[3][m.length - 4], "top-right finder");
            assertTrue(m[m.length - 1][0] && m[m.length - 7][0] && m[m.length - 4][3], "bottom-left finder");
            verifyQrDecodeWithZxing(m, s, "auto");
        }
        int[] capM = {0, 14, 26, 42, 62, 84, 106, 122, 152, 180, 213, 251, 287};
        for (int v = 1; v <= 12; v++) {
            StringBuilder sb = new StringBuilder(capM[v]);
            for (int i = 0; i < capM[v]; i++) sb.append((char) ('A' + (i % 26)));
            String payload = sb.toString();
            boolean[][] mm = QrCodeEncoder.encodeVersionForTest(payload, v, false);
            assertEq(17 + v * 4, mm.length, "V" + v + "M dimension");
            verifyQrDecodeWithZxing(mm, payload, "V" + v + "M");
            boolean[][] ml = QrCodeEncoder.encodeVersionForTest(payload, v, true);
            assertEq(17 + v * 4, ml.length, "V" + v + "L dimension");
            verifyQrDecodeWithZxing(ml, payload, "V" + v + "L");
        }
    }

    private static void verifyQrDecodeWithZxing(boolean[][] matrix, String expected, String label) throws Exception {
        int quiet = 4;
        int scale = 3;
        int side = (matrix.length + quiet * 2) * scale;
        int[] pixels = QrCodeEncoder.renderPixels(matrix, quiet, scale);
        com.google.zxing.RGBLuminanceSource lum = new com.google.zxing.RGBLuminanceSource(side, side, pixels);
        com.google.zxing.BinaryBitmap bmp = new com.google.zxing.BinaryBitmap(new com.google.zxing.common.HybridBinarizer(lum));
        com.google.zxing.Result result = new com.google.zxing.qrcode.QRCodeReader().decode(bmp);
        assertEq(expected, result.getText(), "ZXing decode mismatch for " + label);
    }

    private static void testUnifiedDualRoleContinuityPeer() throws Exception {
        CountDownLatch notifLatch = new CountDownLatch(1);
        CountDownLatch secureUiLatch = new CountDownLatch(1);
        CountDownLatch secureActionLatch = new CountDownLatch(1);
        AtomicReference<ContinuityPeer.NotificationPayload> gotNotif = new AtomicReference<>();
        AtomicReference<ContinuityPeer.SecureUiSnapshot> gotSnap = new AtomicReference<>();
        AtomicReference<String> gotActionSummary = new AtomicReference<>();

        ContinuityPeer agentPeer = new ContinuityPeer(
                "agent-node-1",
                "Pixel 3 XL",
                "android",
                0,
                0,
                null,
                new ContinuityPeer.Listener() {
                    @Override public void onPeersChanged(List<ContinuityPeer.PeerInfo> peers) {}
                    @Override public void onClipboardReceived(String fromName, String text) {}
                    @Override public void onIncomingFile(String fromName, String filename, long size, InputStream stream) {}
                    @Override public void onSecureUiActionReceived(
                            String fromName,
                            String action,
                            int nodeId,
                            double nx,
                            double ny,
                            boolean submit,
                            int globalAction,
                            String secretText
                    ) {
                        gotActionSummary.set(action + "|" + nodeId + "|" + submit + "|" + secretText);
                        secureActionLatch.countDown();
                    }
                }
        );

        ContinuityPeer ctrlPeer = new ContinuityPeer(
                "ctrl-node-1",
                "Pixel Fold",
                "android",
                0,
                0,
                null,
                new ContinuityPeer.Listener() {
                    @Override public void onPeersChanged(List<ContinuityPeer.PeerInfo> peers) {}
                    @Override public void onClipboardReceived(String fromName, String text) {}
                    @Override public void onIncomingFile(String fromName, String filename, long size, InputStream stream) {}
                    @Override public void onNotifPosted(ContinuityPeer.NotificationPayload notif) {
                        gotNotif.set(notif);
                        notifLatch.countDown();
                    }
                    @Override public void onSecureUiReceived(String fromName, String fromIp, ContinuityPeer.SecureUiSnapshot snapshot) {
                        gotSnap.set(snapshot);
                        secureUiLatch.countDown();
                    }
                }
        );

        agentPeer.start();
        ctrlPeer.start();
        try {
            assertEq("controller", agentPeer.getSelfRole(), "default role must be controller");
            assertEq(0, agentPeer.getSelfAdbPort(), "default adbPort must be 0");

            agentPeer.setAgentAdvertising(true, 5555);
            assertEq("agent", agentPeer.getSelfRole(), "advertising ON role");
            assertEq(5555, agentPeer.getSelfAdbPort(), "advertising ON adbPort");

            agentPeer.addOrUpdateManualPeer("ctrl-node-1", "Pixel Fold", "android", "127.0.0.1", ctrlPeer.getBoundTcpPort(), "controller", 0);
            agentPeer.addHintIp("192.168.1.99");
            assertTrue(agentPeer.getHintIps().contains("192.168.1.99"), "hint IP added");
            agentPeer.removeHintIp("192.168.1.99");
            assertTrue(agentPeer.getHintIps().isEmpty(), "hint IP removed");

            ContinuityPeer.NotificationPayload np = new ContinuityPeer.NotificationPayload(
                    "agent-node-1", "Pixel 3 XL", "127.0.0.1", "k1", "org.test", "TestApp",
                    "OTP", "Code 482910", "", 123456L, true, "482910", true, "msg",
                    "127.0.0.1", 5555, new byte[]{1, 2, 3, 4}
            );
            agentPeer.broadcastNotifPost(np);
            assertTrue(notifLatch.await(3, TimeUnit.SECONDS), "broadcastNotifPost timed out");
            assertEq("482910", gotNotif.get().otp, "notif otp");
            assertTrue(gotNotif.get().canReply, "notif canReply");
            assertEq(4, gotNotif.get().iconPng.length, "notif icon len");

            String snapJson = "{\"secure\":true,\"locked\":true,\"pkg\":\"com.android.systemui\",\"title\":\"PIN\",\"w\":1440,\"h\":2960,\"seq\":7,\"nodes\":[]}";
            agentPeer.broadcastSecureUi(snapJson);
            assertTrue(secureUiLatch.await(3, TimeUnit.SECONDS), "broadcastSecureUi timed out");
            assertTrue(gotSnap.get().secure && gotSnap.get().locked, "secure snapshot flags");

            ctrlPeer.sendSecureUiAction("127.0.0.1", agentPeer.getBoundTcpPort(), "set_text", 12, 0.5, 0.5, true, 0, "pw-99");
            assertTrue(secureActionLatch.await(3, TimeUnit.SECONDS), "sendSecureUiAction timed out");
            assertEq("set_text|12|true|pw-99", gotActionSummary.get(), "secure ui action payload");

            agentPeer.setAgentAdvertising(false, 0);
            assertEq("controller", agentPeer.getSelfRole(), "advertising OFF role");
            assertEq(0, agentPeer.getSelfAdbPort(), "advertising OFF adbPort");
        } finally {
            agentPeer.stop();
            ctrlPeer.stop();
        }
    }

    private static void testMdnsUnicastProbeBuildAndParse() throws Exception {
        byte[] q = MdnsUnicastProbe.buildQueryPacket(0x5151, "_adb-tls-connect._tcp.local.", MdnsUnicastProbe.DNS_TYPE_PTR);
        assertTrue(q.length >= 12 && q[0] == 0x51 && q[1] == 0x51 && q[4] == 0 && q[5] == 1, "mDNS query header mismatch");
        assertTrue(q[q.length - 4] == 0 && q[q.length - 3] == 12 && q[q.length - 2] == 0 && q[q.length - 1] == 1,
                "mDNS query qtype/qclass mismatch");

        byte[] reply = buildMockCompressedMdnsReply(
                "_adb-tls-connect._tcp", "adb-8B2Y0SWD9-vJpVJf", "Android.local.", 42131,
                new byte[]{(byte) 192, 0, 2, (byte) 199}
        );
        MdnsUnicastProbe.ParseResult parsed = MdnsUnicastProbe.parseResponsePacket(
                reply, reply.length, "_adb-tls-connect._tcp", "192.168.1.196");
        assertTrue(parsed.missingSrvInstances.isEmpty(), "expected no missing SRV");
        assertTrue(!parsed.records.isEmpty(), "expected parsed records");
        MdnsUnicastProbe.ServiceRecord first = parsed.records.get(0);
        assertEq("adb-8B2Y0SWD9-vJpVJf", first.instanceName, "parsed instance");
        assertEq("192.168.1.196", first.host, "senderIp prioritized over Android.local.");
        assertEq(42131, first.port, "parsed port");

        // Malformed cyclic compression pointer must not loop or throw.
        byte[] cyclic = new byte[20];
        cyclic[2] = (byte) 0x84;
        cyclic[7] = 1;
        cyclic[12] = (byte) 0xC0;
        cyclic[13] = 12;
        MdnsUnicastProbe.ParseResult bad = MdnsUnicastProbe.parseResponsePacket(
                cyclic, cyclic.length, "_adb._tcp", "192.168.1.196");
        assertTrue(bad.records.isEmpty() && bad.missingSrvInstances.isEmpty(), "cyclic DNS pointer guard");

        // Loopback UDP mock responder round-trip.
        try (DatagramSocket srv = new DatagramSocket(0, InetAddress.getByName("127.0.0.1"))) {
            int port = srv.getLocalPort();
            srv.setSoTimeout(800);
            byte[] pairReply = buildMockCompressedMdnsReply(
                    "_adb._tcp", "adb-LOOPBACK-abc", "Android.local.", 5555,
                    new byte[]{127, 0, 0, 1}
            );
            Thread t = new Thread(() -> {
                try {
                    byte[] rx = new byte[1024];
                    DatagramPacket p = new DatagramPacket(rx, rx.length);
                    srv.receive(p);
                    srv.send(new DatagramPacket(pairReply, pairReply.length, p.getAddress(), p.getPort()));
                } catch (Throwable ignored) {}
            });
            t.start();
            List<MdnsUnicastProbe.ServiceRecord> hits = MdnsUnicastProbe.probeServicesOnPort(
                    new String[]{"_adb._tcp."},
                    java.util.Collections.singletonList("127.0.0.1"),
                    port,
                    false,
                    700,
                    null
            );
            t.join(1000L);
            assertTrue(!hits.isEmpty(), "loopback unicast mDNS returned no hits");
            assertEq("adb-LOOPBACK-abc", hits.get(0).instanceName, "loopback instance");
            assertEq("127.0.0.1", hits.get(0).host, "loopback host");
            assertEq(5555, hits.get(0).port, "loopback port");
        }
    }

    private static void testAdbX509AndSpake2PairingAndStls() throws Exception {
        // 1. Self-signed X.509v3 DER certificate generation, JDK CertificateFactory parse, and RSA signature verification
        AdbCrypto clientCrypto = AdbCrypto.generateEphemeral();
        AdbCrypto otherCrypto = AdbCrypto.generateEphemeral();
        byte[] der = AdbX509Cert.generateSelfSignedDer(clientCrypto);
        assertTrue(der.length > 400 && der[0] == 0x30, "DER cert must start with ASN.1 SEQUENCE");

        CertificateFactory cf = CertificateFactory.getInstance("X.509");
        X509Certificate cert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(der));
        assertEq(3, cert.getVersion(), "X.509 version must be v3");
        assertTrue(cert.getSigAlgName().toUpperCase(java.util.Locale.US).contains("SHA256"),
                "Unexpected X.509 signature algorithm: " + cert.getSigAlgName());
        assertTrue(cert.getPublicKey().equals(clientCrypto.getPublicKey()), "X.509 public key mismatch");
        assertTrue(cert.getBasicConstraints() >= 0, "BasicConstraints CA must be set");
        boolean[] ku = cert.getKeyUsage();
        assertTrue(ku != null && ku.length > 5 && ku[0] && ku[2] && ku[5], "KeyUsage bits mismatch");
        cert.checkValidity();
        cert.verify(clientCrypto.getPublicKey());

        boolean rejectedWrongKey = false;
        try {
            cert.verify(otherCrypto.getPublicKey());
        } catch (SignatureException expected) {
            rejectedWrongKey = true;
        }
        assertTrue(rejectedWrongKey, "X.509 verify must reject unrelated public key");

        // 2. BoringSSL Ed25519 SPAKE2 constants & Alice <-> Bob round-trip + wrong-password + DoS header cap
        assertEq(16, AdbSpake2.ADB_CLIENT_NAME.length, "ADB_CLIENT_NAME len (incl. NUL)");
        assertEq(0, AdbSpake2.ADB_CLIENT_NAME[15] & 0xFF, "ADB_CLIENT_NAME trailing NUL");
        assertEq(16, AdbSpake2.ADB_SERVER_NAME.length, "ADB_SERVER_NAME len (incl. NUL)");
        assertEq(0, AdbSpake2.ADB_SERVER_NAME[15] & 0xFF, "ADB_SERVER_NAME trailing NUL");
        assertEq(32, AdbSpake2.HKDF_INFO.length, "HKDF_INFO len (no NUL)");
        assertEq(32, AdbSpake2.K_M_BYTES.length, "K_M_BYTES len");
        assertEq(32, AdbSpake2.K_N_BYTES.length, "K_N_BYTES len");
        assertEq(10, AdbPairingClient.ADB_EXPORT_LABEL.getBytes(StandardCharsets.US_ASCII).length,
                "ADB_EXPORT_LABEL must be 10 ASCII bytes incl. NUL");

        // 2a. Exact BoringSSL spake25519.cc deterministic vector (cross-verified with live Pixel 3 XL)
        {
            byte[] vecPw = new byte[6 + 64];
            System.arraycopy("123456".getBytes(StandardCharsets.US_ASCII), 0, vecPw, 0, 6);
            for (int i = 0; i < 64; i++) vecPw[6 + i] = (byte) i;
            byte[] xa = new byte[64];
            byte[] xb = new byte[64];
            Arrays.fill(xa, (byte) 0x11);
            Arrays.fill(xb, (byte) 0x22);

            byte[] expPa = hexToBytes("e24a22e895375f3449ee318faf0a57b6cbdc7e2cac90354f2e988316099c6615");
            byte[] expPb = hexToBytes("e972fae2cb51943c37f0f2f1ad744fa092ea8802051e338df70f70a91f1e967b");
            byte[] expKey = hexToBytes(
                    "e64b8c8a760d86d048bcf7dfa0c8140eb81948ff49524cc8eba15950cb73ff7d"
                    + "69a068d424db0bfa9487bb887759275f1e1bd496277b00fc204739eb1dedd9e0");

            try (AdbSpake2 aliceVec = AdbSpake2.forAdbClient();
                 AdbSpake2 bobVec = AdbSpake2.forAdbServer()) {
                byte[] pa = aliceVec.generateMessageDeterministicForTest(vecPw, xa);
                byte[] pb = bobVec.generateMessageDeterministicForTest(vecPw, xb);
                assertTrue(Arrays.equals(expPa, pa), "BoringSSL SPAKE2 deterministic Alice msg mismatch");
                assertTrue(Arrays.equals(expPb, pb), "BoringSSL SPAKE2 deterministic Bob msg mismatch");
                byte[] kA = aliceVec.processMessage(pb);
                byte[] kB = bobVec.processMessage(pa);
                assertTrue(Arrays.equals(expKey, kA), "BoringSSL SPAKE2 deterministic Alice key mismatch");
                assertTrue(Arrays.equals(expKey, kB), "BoringSSL SPAKE2 deterministic Bob key mismatch");
            }
        }

        byte[] exportedMock = new byte[64];
        for (int i = 0; i < 64; i++) exportedMock[i] = (byte) (0xA0 ^ (i * 3 + 7));
        byte[] pwGood = "482913".getBytes(StandardCharsets.UTF_8);
        byte[] pwBad = "482914".getBytes(StandardCharsets.UTF_8);
        byte[] combinedGood = new byte[pwGood.length + exportedMock.length];
        System.arraycopy(pwGood, 0, combinedGood, 0, pwGood.length);
        System.arraycopy(exportedMock, 0, combinedGood, pwGood.length, exportedMock.length);
        byte[] combinedBad = new byte[pwBad.length + exportedMock.length];
        System.arraycopy(pwBad, 0, combinedBad, 0, pwBad.length);
        System.arraycopy(exportedMock, 0, combinedBad, pwBad.length, exportedMock.length);
        byte[] combinedReversed = new byte[exportedMock.length + pwGood.length];
        System.arraycopy(exportedMock, 0, combinedReversed, 0, exportedMock.length);
        System.arraycopy(pwGood, 0, combinedReversed, exportedMock.length, pwGood.length);

        byte[] keyAlice;
        byte[] keyBob;
        try (AdbSpake2 alice = AdbSpake2.forAdbClient();
             AdbSpake2 bob = AdbSpake2.forAdbServer()) {
            byte[] msgA = alice.generateMessage(combinedGood);
            byte[] msgB = bob.generateMessage(combinedGood);
            assertEq(32, msgA.length, "Alice SPAKE2 msg len");
            assertEq(32, msgB.length, "Bob SPAKE2 msg len");
            assertTrue(!Arrays.equals(msgA, msgB), "Alice & Bob SPAKE2 messages must differ");
            keyAlice = alice.processMessage(msgB);
            keyBob = bob.processMessage(msgA);
            assertEq(64, keyAlice.length, "SPAKE2 derived key len");
            assertTrue(Arrays.equals(keyAlice, keyBob), "Alice & Bob SPAKE2 shared key mismatch");
        }

        // AES-128-GCM PeerInfo round-trip & monotonic nonce check
        try (AdbSpake2.PairingCipher cA = new AdbSpake2.PairingCipher(keyAlice);
             AdbSpake2.PairingCipher cB = new AdbSpake2.PairingCipher(keyBob)) {
            byte[] pubPayload = clientCrypto.encodeAdbPublicKeyPayload("test-device");
            byte[] peerPlain = AdbSpake2.PeerInfo.encodeRsaPublicKey(pubPayload);
            assertEq(AdbSpake2.PEER_INFO_SIZE, peerPlain.length, "PeerInfo size must be 8192");
            byte[] ct1 = cA.encrypt(peerPlain);
            assertEq(AdbSpake2.PEER_INFO_SIZE + 16, ct1.length, "AES-GCM ciphertext overhead must be 16B");
            byte[] pt1 = cB.decrypt(ct1);
            assertTrue(Arrays.equals(peerPlain, pt1), "PeerInfo AES-GCM round-trip mismatch");
            AdbSpake2.PeerInfo decoded = AdbSpake2.PeerInfo.decode(pt1);
            assertEq(AdbSpake2.PEER_INFO_TYPE_RSA_PUB_KEY, decoded.type, "PeerInfo RSA type mismatch");
            assertTrue(decoded.value.endsWith(" test-device"), "PeerInfo RSA pubkey label mismatch");

            byte[] ct2 = cA.encrypt(peerPlain);
            assertTrue(!Arrays.equals(ct1, ct2), "Monotonic AES-GCM nonce must produce distinct ciphertext");
            byte[] pt2 = cB.decrypt(ct2);
            assertTrue(Arrays.equals(peerPlain, pt2), "Second AES-GCM packet decrypt mismatch");
        }

        // Wrong password rejection
        try (AdbSpake2 alice = AdbSpake2.forAdbClient();
             AdbSpake2 bob = AdbSpake2.forAdbServer()) {
            byte[] msgA = alice.generateMessage(combinedGood);
            byte[] msgB = bob.generateMessage(combinedBad);
            byte[] kA = alice.processMessage(msgB);
            byte[] kB = bob.processMessage(msgA);
            assertTrue(!Arrays.equals(kA, kB), "Wrong password must derive distinct SPAKE2 keys");
            try (AdbSpake2.PairingCipher cA = new AdbSpake2.PairingCipher(kA);
                 AdbSpake2.PairingCipher cB = new AdbSpake2.PairingCipher(kB)) {
                byte[] ct = cA.encrypt(AdbSpake2.PeerInfo.encodeDeviceGuid("guid-1"));
                boolean badTag = false;
                try {
                    cB.decrypt(ct);
                } catch (GeneralSecurityException expected) {
                    badTag = true;
                }
                assertTrue(badTag, "Wrong SPAKE2 password must fail AES-128-GCM auth tag");
            }
        }

        // Reversed concatenation rejection
        try (AdbSpake2 alice = AdbSpake2.forAdbClient();
             AdbSpake2 bob = AdbSpake2.forAdbServer()) {
            byte[] msgA = alice.generateMessage(combinedGood);
            byte[] msgB = bob.generateMessage(combinedReversed);
            byte[] kA = alice.processMessage(msgB);
            byte[] kB = bob.processMessage(msgA);
            assertTrue(!Arrays.equals(kA, kB), "Reversed password||exported concatenation must mismatch");
        }

        // Malformed / off-curve SPAKE2 point rejection
        try (AdbSpake2 alice = AdbSpake2.forAdbClient()) {
            alice.generateMessage(combinedGood);
            byte[] badPt = new byte[32];
            Arrays.fill(badPt, (byte) 0xFF);
            boolean badPointRejected = false;
            try {
                alice.processMessage(badPt);
            } catch (GeneralSecurityException expected) {
                badPointRejected = true;
            }
            assertTrue(badPointRejected, "Non-canonical y >= p SPAKE2 point must be rejected");
        }

        // Oversized PairingPacketHeader DoS rejection (> 16384 BEFORE allocation)
        byte[] oversizedHdr = new byte[]{1, 1, 0, 0, 0x40, 0x01}; // 16385 > 16384
        boolean oversizedRejected = false;
        try {
            AdbSpake2.readHeader(new ByteArrayInputStream(oversizedHdr));
        } catch (IOException expected) {
            oversizedRejected = true;
        }
        assertTrue(oversizedRejected, "PairingPacketHeader > 16384 must be rejected before allocation");

        byte[] u32MaxHdr = new byte[]{1, 1, (byte) 0xFF, (byte) 0xFF, (byte) 0xFF, (byte) 0xFF};
        boolean u32MaxRejected = false;
        try {
            AdbSpake2.PairingPacketHeader.decode(u32MaxHdr);
        } catch (IOException expected) {
            u32MaxRejected = true;
        }
        assertTrue(u32MaxRejected, "PairingPacketHeader u32 max must be rejected");

        byte[] badVerHdr = new byte[]{2, 0, 0, 0, 0, 32};
        boolean badVerRejected = false;
        try {
            AdbSpake2.PairingPacketHeader.decode(badVerHdr);
        } catch (IOException expected) {
            badVerRejected = true;
        }
        assertTrue(badVerRejected, "PairingPacketHeader version != 1 must be rejected");

        // 3. Full Loopback TLS 1.3 AdbPairingClient round-trip (happy path + wrong PIN + TLS 1.2 downgrade rejection)
        final String testPin = "739204";
        final String expectedGuid = "adb-PIXEL_FOLD_TEST_GUID_99";
        AdbPairingClient.TlsKeyExporter mockExporter = (sock, label, context, length) -> {
            assertEq(AdbPairingClient.ADB_EXPORT_LABEL, label, "Exporter label mismatch");
            assertTrue(context == null, "Exporter context must be null");
            assertEq(64, length, "Exporter length must be 64");
            assertEq("TLSv1.3", sock.getSession().getProtocol(), "Exporter socket must be TLSv1.3");
            return exportedMock.clone();
        };

        SSLContext serverSslCtx = AdbX509Cert.createAdbTls13Context(otherCrypto);
        try (SSLServerSocket pairingSs = (SSLServerSocket) serverSslCtx.getServerSocketFactory()
                .createServerSocket(0, 4, InetAddress.getByName("127.0.0.1"))) {
            pairingSs.setEnabledProtocols(new String[]{"TLSv1.3"});
            int pairPort = pairingSs.getLocalPort();
            AtomicReference<String> serverSawPubKey = new AtomicReference<>("");
            AtomicReference<Throwable> serverErr = new AtomicReference<>(null);

            Thread srvThread = new Thread(() -> {
                // Handle 2 connections: #1 valid PIN, #2 wrong PIN
                for (int conn = 0; conn < 2; conn++) {
                    try (SSLSocket s = (SSLSocket) pairingSs.accept()) {
                        s.setSoTimeout(5000);
                        s.startHandshake();
                        InputStream in = s.getInputStream();
                        OutputStream out = s.getOutputStream();

                        byte[] srvPin = testPin.getBytes(StandardCharsets.UTF_8);
                        byte[] srvCombined = new byte[srvPin.length + exportedMock.length];
                        System.arraycopy(srvPin, 0, srvCombined, 0, srvPin.length);
                        System.arraycopy(exportedMock, 0, srvCombined, srvPin.length, exportedMock.length);

                        try (AdbSpake2 bob = AdbSpake2.forAdbServer()) {
                            AdbSpake2.PairingPacketHeader cliHdr = AdbSpake2.readHeader(in);
                            assertEq(AdbSpake2.PACKET_TYPE_SPAKE2_MSG, cliHdr.type, "Server expected SPAKE2_MSG");
                            byte[] cliMsg = AdbSpake2.readPayload(in, cliHdr);

                            byte[] srvMsg = bob.generateMessage(srvCombined);
                            AdbSpake2.writePacket(out, AdbSpake2.PACKET_TYPE_SPAKE2_MSG, srvMsg);

                            byte[] shared = bob.processMessage(cliMsg);
                            try (AdbSpake2.PairingCipher cipher = new AdbSpake2.PairingCipher(shared)) {
                                AdbSpake2.PairingPacketHeader peerHdr = AdbSpake2.readHeader(in);
                                assertEq(AdbSpake2.PACKET_TYPE_PEER_INFO, peerHdr.type, "Server expected PEER_INFO");
                                byte[] cliEncPeer = AdbSpake2.readPayload(in, peerHdr);
                                byte[] cliPlain;
                                try {
                                    cliPlain = cipher.decrypt(cliEncPeer);
                                } catch (GeneralSecurityException wrongPin) {
                                    // Send bogus/encrypted reply with server key so client fails AEAD decryption too
                                    byte[] srvEnc = cipher.encrypt(AdbSpake2.PeerInfo.encodeDeviceGuid(expectedGuid));
                                    AdbSpake2.writePacket(out, AdbSpake2.PACKET_TYPE_PEER_INFO, srvEnc);
                                    continue;
                                }
                                AdbSpake2.PeerInfo cliInfo = AdbSpake2.PeerInfo.decode(cliPlain);
                                assertEq(AdbSpake2.PEER_INFO_TYPE_RSA_PUB_KEY, cliInfo.type, "Client PeerInfo type");
                                serverSawPubKey.set(cliInfo.value);

                                byte[] srvEnc = cipher.encrypt(AdbSpake2.PeerInfo.encodeDeviceGuid(expectedGuid));
                                AdbSpake2.writePacket(out, AdbSpake2.PACKET_TYPE_PEER_INFO, srvEnc);
                            }
                        }
                    } catch (Throwable t) {
                        if (conn == 0) {
                            serverErr.set(t);
                        }
                    }
                }
            }, "mock-adb-pairing-srv");
            srvThread.setDaemon(true);
            srvThread.start();

            AdbPairingClient.PairingResult res = AdbPairingClient.pair(
                    "127.0.0.1", pairPort, testPin, "pixel-fold-unit",
                    clientCrypto, mockExporter, null, 5000);
            assertEq(expectedGuid, res.peerGuid, "PairingResult peerGuid mismatch");
            assertTrue(serverErr.get() == null, "Mock pairing server error: " + serverErr.get());
            assertTrue(serverSawPubKey.get().endsWith(" pixel-fold-unit"),
                    "Server did not receive client ADB RSA public key: " + serverSawPubKey.get());

            boolean wrongPinFailed = false;
            try {
                AdbPairingClient.pair("127.0.0.1", pairPort, "000000", "pixel-fold-unit",
                        clientCrypto, mockExporter, null, 5000);
            } catch (GeneralSecurityException | IOException expected) {
                wrongPinFailed = true;
            }
            assertTrue(wrongPinFailed, "AdbPairingClient must reject wrong pairing code");
            srvThread.join(3000L);
        }

        // TLS 1.2 downgrade rejection test
        try (SSLServerSocket tls12Ss = (SSLServerSocket) serverSslCtx.getServerSocketFactory()
                .createServerSocket(0, 2, InetAddress.getByName("127.0.0.1"))) {
            tls12Ss.setEnabledProtocols(new String[]{"TLSv1.2"});
            int tls12Port = tls12Ss.getLocalPort();
            Thread t12 = new Thread(() -> {
                try (SSLSocket s = (SSLSocket) tls12Ss.accept()) {
                    s.setSoTimeout(3000);
                    s.startHandshake();
                } catch (Throwable ignored) {}
            });
            t12.setDaemon(true);
            t12.start();
            boolean downgradedRejected = false;
            try {
                AdbPairingClient.pair("127.0.0.1", tls12Port, testPin, clientCrypto, mockExporter, null, 4000);
            } catch (IOException | GeneralSecurityException expected) {
                downgradedRejected = true;
            }
            assertTrue(downgradedRejected, "AdbPairingClient must reject TLS 1.2 downgrade");
            t12.join(2000L);
        }

        // 4. Full Loopback AdbTcpClient A_STLS TLS 1.3 mock server round-trip
        try (ServerSocket stlsSs = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"))) {
            int stlsPort = stlsSs.getLocalPort();
            AtomicBoolean serverVerifiedClientCert = new AtomicBoolean(false);
            AtomicReference<Throwable> stlsSrvErr = new AtomicReference<>(null);

            Thread stlsThread = new Thread(() -> {
                try (Socket raw = stlsSs.accept()) {
                    raw.setSoTimeout(5000);
                    InputStream rawIn = raw.getInputStream();
                    OutputStream rawOut = raw.getOutputStream();

                    int[] cnxn = readAdbPkt(rawIn);
                    assertEq(AdbTcpClient.A_CNXN, cnxn[0], "STLS mock expected initial plaintext A_CNXN");

                    // Trigger TLS 1.3 upgrade via A_STLS (advertise STLS_VERSION + 1 to verify forward-compat negotiation)
                    writeAdbPkt(rawOut, AdbTcpClient.A_STLS, AdbTcpClient.STLS_VERSION + 1, 0, null);

                    int[] clientStls = readAdbPkt(rawIn);
                    assertEq(AdbTcpClient.A_STLS, clientStls[0], "STLS mock expected client A_STLS ack");
                    assertEq(AdbTcpClient.STLS_VERSION, clientStls[1], "STLS mock expected STLS_VERSION");

                    SSLSocket tlsSock = (SSLSocket) serverSslCtx.getSocketFactory()
                            .createSocket(raw, "127.0.0.1", raw.getPort(), true);
                    tlsSock.setUseClientMode(false);
                    tlsSock.setNeedClientAuth(true);
                    tlsSock.setEnabledProtocols(new String[]{"TLSv1.3"});
                    tlsSock.startHandshake();

                    java.security.cert.Certificate[] peerCerts = tlsSock.getSession().getPeerCertificates();
                    assertTrue(peerCerts != null && peerCerts.length >= 1, "STLS server expected client cert");
                    assertTrue(peerCerts[0].getPublicKey().equals(clientCrypto.getPublicKey()),
                            "STLS client cert public key mismatch");
                    serverVerifiedClientCert.set(true);

                    InputStream tlsIn = tlsSock.getInputStream();
                    OutputStream tlsOut = tlsSock.getOutputStream();
                    writeAdbPkt(tlsOut, AdbTcpClient.A_CNXN, AdbTcpClient.CONNECT_VERSION, 65536,
                            "device::ro.product.model=Pixel_9_Pro;\0".getBytes(StandardCharsets.UTF_8));

                    int nextRemote = 500;
                    while (true) {
                        byte[][] pkt;
                        try {
                            pkt = readAdbPktWithData(tlsIn);
                        } catch (EOFException done) {
                            break;
                        }
                        int cmd = readIntLE(pkt[0], 0);
                        int arg0 = readIntLE(pkt[0], 4);
                        if (cmd == AdbTcpClient.A_OPEN) {
                            String dest = new String(pkt[1], StandardCharsets.UTF_8).replace("\0", "");
                            int rid = nextRemote++;
                            writeAdbPkt(tlsOut, AdbTcpClient.A_OKAY, rid, arg0, null);
                            if ("shell:getprop ro.product.model".equals(dest)) {
                                writeAdbPkt(tlsOut, AdbTcpClient.A_WRTE, rid, arg0,
                                        "Pixel 9 Pro\n".getBytes(StandardCharsets.UTF_8));
                                writeAdbPkt(tlsOut, AdbTcpClient.A_CLSE, rid, arg0, null);
                            } else if ("tcpip:5555".equals(dest)) {
                                writeAdbPkt(tlsOut, AdbTcpClient.A_WRTE, rid, arg0,
                                        "restarting in TCP mode port: 5555\n".getBytes(StandardCharsets.UTF_8));
                                writeAdbPkt(tlsOut, AdbTcpClient.A_CLSE, rid, arg0, null);
                            }
                        }
                    }
                } catch (Throwable t) {
                    stlsSrvErr.set(t);
                }
            }, "mock-adb-stls-srv");
            stlsThread.setDaemon(true);
            stlsThread.start();

            try (AdbTcpClient tlsClient = AdbTcpClient.connect("127.0.0.1", stlsPort, clientCrypto, 5000, null)) {
                assertTrue(tlsClient.isTlsUpgraded(), "AdbTcpClient must report tlsUpgraded == true");
                assertTrue(serverVerifiedClientCert.get(), "STLS server must verify client X.509 certificate");
                assertTrue(tlsClient.getDeviceBanner().contains("Pixel_9_Pro"), "STLS banner mismatch");
                String model = tlsClient.execShellCommand("getprop ro.product.model", 3000L).trim();
                assertEq("Pixel 9 Pro", model, "STLS encrypted shell output mismatch");
                String tcpipOut = tlsClient.enableTcpip5555(3000L);
                assertTrue(tcpipOut.contains("5555"), "STLS tcpip:5555 output mismatch: " + tcpipOut);
            }
            stlsThread.join(3000L);
            assertTrue(stlsSrvErr.get() == null, "Mock STLS server error: " + stlsSrvErr.get());
        }

        // 5. Repeated A_AUTH AUTH_TOKEN DoS rejection in AdbTcpClient
        try (ServerSocket authLoopSs = new ServerSocket(0, 2, InetAddress.getByName("127.0.0.1"))) {
            int authLoopPort = authLoopSs.getLocalPort();
            Thread tLoop = new Thread(() -> {
                try (Socket s = authLoopSs.accept()) {
                    s.setSoTimeout(3000);
                    InputStream in = s.getInputStream();
                    OutputStream out = s.getOutputStream();
                    readAdbPkt(in); // CNXN
                    byte[] tok = new byte[20];
                    for (int i = 0; i < 4; i++) {
                        writeAdbPkt(out, AdbTcpClient.A_AUTH, AdbTcpClient.AUTH_TOKEN, 0, tok);
                        readAdbPktWithData(in);
                    }
                } catch (Throwable ignored) {}
            });
            tLoop.setDaemon(true);
            tLoop.start();
            boolean loopRejected = false;
            try {
                AdbTcpClient.connect("127.0.0.1", authLoopPort, clientCrypto, 3000, null);
            } catch (IOException expected) {
                loopRejected = expected.getMessage() != null && expected.getMessage().contains("Repeated");
            }
            assertTrue(loopRejected, "AdbTcpClient must reject repeated AUTH_TOKEN DoS loop");
            tLoop.join(2000L);
        }

        // 6. Slowloris wall-clock deadline enforcement in AdbPairingClient
        try (SSLServerSocket slowSs = (SSLServerSocket) serverSslCtx.getServerSocketFactory()
                .createServerSocket(0, 2, InetAddress.getByName("127.0.0.1"))) {
            slowSs.setEnabledProtocols(new String[]{"TLSv1.3"});
            int slowPort = slowSs.getLocalPort();
            Thread tSlow = new Thread(() -> {
                try (SSLSocket s = (SSLSocket) slowSs.accept()) {
                    s.setSoTimeout(3000);
                    s.startHandshake();
                    InputStream in = s.getInputStream();
                    AdbSpake2.PairingPacketHeader h = AdbSpake2.readHeader(in);
                    AdbSpake2.readPayload(in, h);
                    OutputStream out = s.getOutputStream();
                    // Trickle 1 byte every 200ms so total > 700ms deadline
                    byte[] hdr = new byte[]{1, 0, 0, 0, 0, 32};
                    for (byte b : hdr) {
                        out.write(b);
                        out.flush();
                        Thread.sleep(200L);
                    }
                } catch (Throwable ignored) {}
            });
            tSlow.setDaemon(true);
            tSlow.start();
            long t0 = System.currentTimeMillis();
            boolean slowTimedOut = false;
            try {
                AdbPairingClient.pair("127.0.0.1", slowPort, testPin, clientCrypto, mockExporter, null, 700);
            } catch (IOException expected) {
                slowTimedOut = true;
            }
            long elapsed = System.currentTimeMillis() - t0;
            assertTrue(slowTimedOut && elapsed < 2500L,
                    "AdbPairingClient slowloris deadline failed (timedOut=" + slowTimedOut + ", elapsed=" + elapsed + "ms)");
            tSlow.join(2000L);
        }
    }

    private static byte[] buildMockCompressedMdnsReply(
            String svcType, String instance, String host, int port, byte[] ipv4
    ) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        b.write(0x51); b.write(0x51); // txId
        b.write(0x84); b.write(0x00); // QR=1, AA=1
        b.write(0); b.write(1); // QD=1
        b.write(0); b.write(1); // AN=1
        b.write(0); b.write(0); // NS=0
        b.write(0); b.write(2); // AR=2 (SRV + A)

        int svcOff = b.size();
        writeDnsNamePlain(b, MdnsUnicastProbe.normalizeServiceFqdn(svcType));
        b.write(0); b.write(12); b.write(0); b.write(1);

        // AN PTR
        b.write(0xC0 | ((svcOff >>> 8) & 0x3F)); b.write(svcOff & 0xFF);
        b.write(0); b.write(12); b.write(0); b.write(1);
        b.write(0); b.write(0); b.write(0); b.write(120);
        byte[] instBytes = instance.getBytes(StandardCharsets.UTF_8);
        int ptrLen = 1 + instBytes.length + 2;
        b.write((ptrLen >>> 8) & 0xFF); b.write(ptrLen & 0xFF);
        int instOff = b.size();
        b.write(instBytes.length);
        b.write(instBytes, 0, instBytes.length);
        b.write(0xC0 | ((svcOff >>> 8) & 0x3F)); b.write(svcOff & 0xFF);

        // AR SRV
        b.write(0xC0 | ((instOff >>> 8) & 0x3F)); b.write(instOff & 0xFF);
        b.write(0); b.write(33); b.write(0); b.write(1);
        b.write(0); b.write(0); b.write(0); b.write(120);
        ByteArrayOutputStream srvBody = new ByteArrayOutputStream();
        srvBody.write(0); srvBody.write(0); // prio
        srvBody.write(0); srvBody.write(0); // weight
        srvBody.write((port >>> 8) & 0xFF); srvBody.write(port & 0xFF);
        int hostOffRel = srvBody.size();
        writeDnsNamePlain(srvBody, host);
        byte[] sb = srvBody.toByteArray();
        b.write((sb.length >>> 8) & 0xFF); b.write(sb.length & 0xFF);
        int hostOff = b.size() + hostOffRel;
        b.write(sb, 0, sb.length);

        // AR A
        b.write(0xC0 | ((hostOff >>> 8) & 0x3F)); b.write(hostOff & 0xFF);
        b.write(0); b.write(1); b.write(0); b.write(1);
        b.write(0); b.write(0); b.write(0); b.write(120);
        b.write(0); b.write(4);
        b.write(ipv4, 0, 4);
        return b.toByteArray();
    }

    private static void writeDnsNamePlain(ByteArrayOutputStream b, String name) {
        for (String label : name.split("\\.")) {
            if (label.isEmpty()) continue;
            byte[] lb = label.getBytes(StandardCharsets.UTF_8);
            b.write(lb.length);
            b.write(lb, 0, lb.length);
        }
        b.write(0);
    }

    private static void writeDentry(ByteArrayOutputStream bos, int mode, int size, int mtime, String name) throws IOException {
        byte[] nb = name.getBytes(StandardCharsets.UTF_8);
        writeSyncTag(bos, 'D', 'E', 'N', 'T', mode);
        byte[] rest = new byte[12 + nb.length];
        putIntLE(rest, 0, size);
        putIntLE(rest, 4, mtime);
        putIntLE(rest, 8, nb.length);
        System.arraycopy(nb, 0, rest, 12, nb.length);
        bos.write(rest);
    }

    private static void writeSyncTag(ByteArrayOutputStream bos, char a, char b, char c, char d, int val) throws IOException {
        byte[] h = new byte[8];
        h[0] = (byte) a;
        h[1] = (byte) b;
        h[2] = (byte) c;
        h[3] = (byte) d;
        putIntLE(h, 4, val);
        bos.write(h);
    }

    private static void putIntBE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 24) & 0xFF);
        b[off + 1] = (byte) ((v >>> 16) & 0xFF);
        b[off + 2] = (byte) ((v >>> 8) & 0xFF);
        b[off + 3] = (byte) (v & 0xFF);
    }

    private static void testGapA2aCoreAndHttpClient() throws Exception {
        // 1. Mode/Profile parsing & GraphQL detection
        assertTrue(GapA2aCore.AgentMode.parse("on_device") == GapA2aCore.AgentMode.ON_DEVICE, "mode on_device");
        assertTrue(GapA2aCore.AgentMode.parse("supergraph_lan") == GapA2aCore.AgentMode.SUPERGRAPH_LAN, "mode supergraph");
        assertTrue(GapA2aCore.AgentMode.parse("pc_gateway") == GapA2aCore.AgentMode.PC_GATEWAY, "mode pc");
        assertTrue(GapA2aCore.looksLikeGraphQL("{ devices { serial } }"), "gql braces");
        assertTrue(GapA2aCore.looksLikeGraphQL(" # comment\nmutation { tapLabel(deviceId:\"d\", label:\"x\") { ok } }"), "gql mutation");
        assertTrue(!GapA2aCore.looksLikeGraphQL("Mở Telegram nhắn cho Anna"), "plain vi not gql");
        assertTrue(!GapA2aCore.looksLikeGraphQL("querying battery"), "querying not gql");

        // 2. Deterministic planner + LLM JSON plan parser + secret redaction
        List<GapA2aCore.PlanStep> batPlan = GapA2aCore.planDeterministic("kiểm tra pin");
        assertTrue(batPlan.size() == 1 && "health".equals(batPlan.get(0).action), "battery deterministic plan");
        List<GapA2aCore.PlanStep> openPlan = GapA2aCore.planDeterministic("mở Telegram");
        assertTrue(openPlan.size() == 1 && "org.telegram.messenger".equals(openPlan.get(0).target), "open telegram plan");
        List<GapA2aCore.PlanStep> llmPlan = GapA2aCore.parseLlmPlanJson("```json\n[{\"action\":\"tapLabel\",\"target\":\"Send\"}]\n```");
        assertTrue(llmPlan.size() == 1 && "tapLabel".equals(llmPlan.get(0).action) && "Send".equals(llmPlan.get(0).target), "llm fence parse");
        assertTrue(!GapA2aCore.redactPotentialSecret("sk-supersecretkey123456").contains("supersecret"), "secret redaction");

        // 3. SafetyGuard (Strict / Standard / AllowSecure) + SHA-256 chain + Send checkpoint pause/resume
        final AtomicInteger sendTaps = new AtomicInteger(0);
        GapA2aCore.DeviceActionExecutor fakeExec = new GapA2aCore.DeviceActionExecutor() {
            @Override public GapA2aCore.DeviceSnapshot getHealth() {
                return new GapA2aCore.DeviceSnapshot("local", "Mock", true, 88, 320, 2048, false, false);
            }
            @Override public GapA2aCore.ScreenTree getScreenTree() {
                List<GapA2aCore.UiNode> nodes = new ArrayList<>();
                nodes.add(new GapA2aCore.UiNode(1, "Xin chào Anna", "", "", false, true, 100, 100));
                nodes.add(new GapA2aCore.UiNode(2, "Send", "Send", "", true, false, 900, 100));
                return new GapA2aCore.ScreenTree("org.telegram.messenger", false, false, nodes);
            }
            @Override public String tapLabel(String label) {
                if ("Send".equalsIgnoreCase(label)) sendTaps.incrementAndGet();
                return "Tapped " + label;
            }
            @Override public String tapCoords(int x, int y) { return "Tap(" + x + "," + y + ")"; }
            @Override public String typeText(String text) { return "Typed"; }
            @Override public String pressKey(int keycode) { return "Key " + keycode; }
            @Override public String launchApp(String pkg) { return "Launched " + pkg; }
            @Override public String setOrientation(String mode) { return "Rot " + mode; }
            @Override public String setClipboard(String text) { return "Clip"; }
            @Override public List<String> getNotifications() { return Arrays.asList("Telegram: hi"); }
        };

        GapA2aCore.SafetyGuard guard = new GapA2aCore.SafetyGuard(GapA2aCore.SafetyProfile.STRICT);
        GapA2aCore.GoalResult strictRead = GapA2aCore.executePlan("t1", "det", batPlan, fakeExec, guard, true, false, "");
        assertTrue(strictRead.ok && strictRead.allowed && strictRead.summary.contains("88%"), "strict allows read");
        GapA2aCore.GoalResult strictDeny = GapA2aCore.executePlan("t2", "det", openPlan, fakeExec, guard, true, false, "");
        assertTrue(!strictDeny.allowed && "TASK_STATE_REJECTED".equals(strictDeny.state), "strict denies mutate");

        guard.setProfile(GapA2aCore.SafetyProfile.STANDARD);
        GapA2aCore.GoalResult payDeny = GapA2aCore.executePlan("t3", "det", GapA2aCore.planDeterministic("bấm Thanh toán"), fakeExec, guard, true, false, "");
        assertTrue(!payDeny.allowed && "TASK_STATE_REJECTED".equals(payDeny.state), "standard denies payment button");

        GapA2aCore.GoalResult paused = GapA2aCore.executePlan("t4", "det", llmPlan, fakeExec, guard, true, false, "");
        assertTrue(paused.pausedForConfirmation && "TASK_STATE_INPUT_REQUIRED".equals(paused.state), "send checkpoint paused");
        assertTrue(paused.checkpoint != null && "Xin chào Anna".equals(paused.checkpoint.draftText), "checkpoint draftText captured");
        assertTrue(sendTaps.get() == 0, "send must not fire while paused");

        GapA2aCore.GoalResult resumed = GapA2aCore.executePlan("t5", "det", llmPlan, fakeExec, guard, false, false, "");
        assertTrue(resumed.ok && "TASK_STATE_COMPLETED".equals(resumed.state) && sendTaps.get() == 1, "send executes after confirmation");
        assertTrue(guard.verifyChain(), "SHA-256 audit chain intact");

        // 4. Local mock HTTP server testing GapHttpClient (/agent-card, /graphql, /a2a -> 404 fallback to runCuaGoal, LLM extract)
        try (ServerSocket ss = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))) {
            final int port = ss.getLocalPort();
            final AtomicReference<String> lastPath = new AtomicReference<>("");
            final AtomicBoolean sawRunCuaGoal = new AtomicBoolean(false);
            Thread srv = new Thread(() -> {
                try {
                    for (int i = 0; i < 4; i++) {
                        try (Socket s = ss.accept()) {
                            s.setSoTimeout(3000);
                            InputStream in = s.getInputStream();
                            ByteArrayOutputStream reqBuf = new ByteArrayOutputStream();
                            byte[] tmp = new byte[2048];
                            int contentLen = -1;
                            int headerEnd = -1;
                            while (true) {
                                int n = in.read(tmp);
                                if (n < 0) break;
                                reqBuf.write(tmp, 0, n);
                                byte[] all = reqBuf.toByteArray();
                                if (headerEnd < 0) {
                                    String asStr = new String(all, StandardCharsets.ISO_8859_1);
                                    int split = asStr.indexOf("\r\n\r\n");
                                    if (split >= 0) {
                                        headerEnd = split + 4;
                                        contentLen = 0;
                                        for (String line : asStr.substring(0, split).split("\r\n")) {
                                            if (line.toLowerCase(java.util.Locale.US).startsWith("content-length:")) {
                                                contentLen = Integer.parseInt(line.substring(15).trim());
                                            }
                                        }
                                    }
                                }
                                if (headerEnd >= 0 && all.length >= headerEnd + contentLen) break;
                            }
                            String reqAll = reqBuf.toString(StandardCharsets.UTF_8.name());
                            String firstLine = reqAll.split("\r\n")[0];
                            String path = firstLine.split(" ")[1];
                            lastPath.set(path);
                            String bodyOut;
                            int code = 200;
                            if (path.contains("agent-card")) {
                                bodyOut = "{\"name\":\"MockGAP\",\"protocolVersion\":\"1.0\"}";
                            } else if (path.equals("/a2a")) {
                                code = 404;
                                bodyOut = "{\"error\":\"not found\"}";
                            } else if (path.equals("/graphql")) {
                                if (reqAll.contains("runCuaGoal")) sawRunCuaGoal.set(true);
                                bodyOut = "{\"data\":{\"runCuaGoal\":{\"state\":\"TASK_STATE_COMPLETED\",\"ok\":true,\"summary\":\"ok\"}}}";
                            } else {
                                bodyOut = "{\"message\":{\"content\":\"[{\\\"action\\\":\\\"health\\\"}]\"}}";
                            }
                            byte[] bb = bodyOut.getBytes(StandardCharsets.UTF_8);
                            OutputStream out = s.getOutputStream();
                            String hdr = "HTTP/1.1 " + code + " OK\r\nContent-Type: application/json\r\nContent-Length: " + bb.length + "\r\nConnection: close\r\n\r\n";
                            out.write(hdr.getBytes(StandardCharsets.ISO_8859_1));
                            out.write(bb);
                            out.flush();
                        }
                    }
                } catch (Throwable ignored) {}
            }, "mock-gap-http");
            srv.setDaemon(true);
            srv.start();

            String base = "http://127.0.0.1:" + port;
            GapHttpClient.HttpResponse card = GapHttpClient.fetchAgentCard(base, "", null);
            assertTrue(card.isOk() && card.body.contains("MockGAP"), "fetchAgentCard ok");
            GapHttpClient.HttpResponse a2a = GapHttpClient.sendA2aPrompt(base, "kiểm tra pin", GapA2aCore.SafetyProfile.STANDARD, null, "tok-test", true, true, null);
            assertTrue(a2a.isOk() && sawRunCuaGoal.get(), "Supergraph 404 on /a2a must fall back to runCuaGoal");
            GapHttpClient.HttpResponse llm = GapHttpClient.testLlmConnection("ollama_local", base, "gemma4:31b-cloud", "", null);
            assertTrue(llm.isOk() && GapHttpClient.extractLlmText("ollama_local", llm.body).contains("health"), "ollama chat extract ok");
            srv.join(2000);
        }
    }

    private static void testPixelHardwareProfileAndApplianceHttpServer() throws Exception {
        PixelHardwareProfile n5x = PixelHardwareProfile.lookup("bullhead");
        assertTrue("Nexus 5X".equals(n5x.marketingName) && n5x.hasRearFingerprint && !n5x.hasUsbCDpAltMode, "Nexus 5X profile");
        PixelHardwareProfile p3xl = PixelHardwareProfile.lookup("crosshatch");
        assertTrue("Pixel 3 XL".equals(p3xl.marketingName) && p3xl.hasRearFingerprint && p3xl.supportsProjectMediaOnA10To13 && !p3xl.hasUsbCDpAltMode, "Pixel 3 XL profile");
        PixelHardwareProfile p7 = PixelHardwareProfile.lookup("panther");
        assertTrue("Pixel 7".equals(p7.marketingName) && !p7.hasRearFingerprint && !p7.hasUsbCDpAltMode, "Pixel 7 profile");
        PixelHardwareProfile p8 = PixelHardwareProfile.lookup("shiba");
        assertTrue("Pixel 8".equals(p8.marketingName) && p8.hasUsbCDpAltMode && PixelHardwareProfile.DISPLAY_USB_C_DP_DEX.equals(p8.externalDisplayMode), "Pixel 8 DP Alt Mode profile");
        PixelHardwareProfile p10 = PixelHardwareProfile.lookup("frankel");
        assertTrue("Pixel 10".equals(p10.marketingName) && p10.hasUsbCDpAltMode, "Pixel 10 profile");
        PixelHardwareProfile gen = PixelHardwareProfile.lookup("custom-board-x");
        assertTrue("generic".equals(gen.generation), "Generic fallback profile");

        local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier tRoot =
                local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.detect(true, true, true);
        assertTrue(tRoot == local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.HEADLESS_ROOT, "root tier precedence");
        assertTrue(local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.detect(false, true, true)
                == local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.ADB_SHELL, "adb tier precedence");
        assertTrue(local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.detect(false, false, true)
                == local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.DEVICE_OWNER_ZERO_ADB, "device owner tier");
        assertTrue(local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.detect(false, false, false)
                == local.mike.pixel3controller.core.ApplianceProtocol.DevicePrivilegeTier.STANDARD_ZERO_ADB, "standard zero-adb tier");

        assertTrue(local.mike.pixel3controller.core.ApplianceProtocol.isSafeMediaFilename("VID_20261229_010000.mp4"), "valid mp4");
        assertTrue(!local.mike.pixel3controller.core.ApplianceProtocol.isSafeMediaFilename("../secret"), "reject traversal");
        assertTrue(!local.mike.pixel3controller.core.ApplianceProtocol.isSafeMediaFilename("a/b.mp4"), "reject slash");
        assertTrue(!local.mike.pixel3controller.core.ApplianceProtocol.isSafeMediaFilename(".hidden"), "reject dotfile");
        assertTrue(local.mike.pixel3controller.core.ApplianceProtocol.verifyBearerToken("Bearer tok123456", "tok123456"), "bearer match");
        assertTrue(!local.mike.pixel3controller.core.ApplianceProtocol.verifyBearerToken("Bearer wrong", "tok123456"), "bearer mismatch");
        assertTrue(!local.mike.pixel3controller.core.ApplianceProtocol.verifyBearerToken(null, "tok123456"), "bearer missing");

        final String secret = "test-owner-secret-abcdef1234567890";
        final AtomicBoolean recState = new AtomicBoolean(false);
        try (local.mike.pixel3controller.core.ApplianceProtocol.ApplianceHttpServer srv =
                     new local.mike.pixel3controller.core.ApplianceProtocol.ApplianceHttpServer(
                             InetAddress.getLoopbackAddress(),
                             0,
                             new local.mike.pixel3controller.core.ApplianceProtocol.Handler() {
                                 @Override public String getExpectedOwnerToken() { return secret; }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleHealth() {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(
                                             200, "{\"ok\":true,\"privilegeTier\":\"STANDARD_ZERO_ADB\",\"profile\":" + p3xl.toJson() + "}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleCameraPreview(Map<String, String> q) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.bytes(200, "image/jpeg", new byte[] { (byte) 0xFF, (byte) 0xD8, (byte) 0xFF, (byte) 0xD9 });
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleCameraPhoto(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"name\":\"IMG_1.jpg\"}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleCameraRecordStart(String b) {
                                     recState.set(true);
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"name\":\"VID_1.mp4\"}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleCameraRecordStop() {
                                     recState.set(false);
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"name\":\"VID_1.mp4\"}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleCameraConfig(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleFilesList() {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"files\":[{\"name\":\"VID_1.mp4\",\"sizeBytes\":42}]}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleFileDownload(String n) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.bytes(200, "video/mp4", new byte[] { 1, 2, 3, 4 });
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleFileDelete(String n) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleSystemHaptic(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleSystemReboot(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.error(403, "needs device owner");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleSystemWifi(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleSystemPower(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleA11yTree() {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true,\"nodeCount\":0}");
                                 }
                                 @Override public local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse handleA11yAction(String b) {
                                     return local.mike.pixel3controller.core.ApplianceProtocol.HttpResponse.json(200, "{\"ok\":true}");
                                 }
                             })) {
            srv.start();
            int port = srv.getBoundPort();
            String health = rawHttpCall(port, "GET", "/api/v1/health", null, "");
            assertTrue(health.startsWith("200:") && health.contains("crosshatch") && !health.contains(secret), "health ok and no secret leak");
            String unauth = rawHttpCall(port, "GET", "/api/v1/files", null, "");
            assertTrue(unauth.startsWith("401:"), "unauthenticated files must return 401");
            String badFile = rawHttpCall(port, "GET", "/api/v1/files/..%2Fsecret", "Bearer " + secret, "");
            assertTrue(badFile.startsWith("400:"), "traversal filename must return 400");
            String photo = rawHttpCall(port, "POST", "/api/v1/camera/photo", "Bearer " + secret, "{\"lens\":\"back\"}");
            assertTrue(photo.startsWith("200:") && photo.contains("IMG_1.jpg"), "photo ok");
            String rStart = rawHttpCall(port, "POST", "/api/v1/camera/record/start", "Bearer " + secret, "{\"width\":1920,\"height\":1080,\"fps\":30}");
            assertTrue(rStart.startsWith("200:") && recState.get(), "record start ok");
            String rStop = rawHttpCall(port, "POST", "/api/v1/camera/record/stop", "Bearer " + secret, "{}");
            assertTrue(rStop.startsWith("200:") && !recState.get(), "record stop ok");
            String files = rawHttpCall(port, "GET", "/api/v1/files", "Bearer " + secret, "");
            assertTrue(files.startsWith("200:") && files.contains("VID_1.mp4"), "files list ok");
            String hap = rawHttpCall(port, "POST", "/api/v1/system/haptic", "Bearer " + secret, "{\"pattern\":\"locate\"}");
            assertTrue(hap.startsWith("200:"), "haptic ok");
        }
    }

    private static String rawHttpCall(int port, String method, String path, String auth, String body) throws IOException {
        try (Socket s = new Socket("127.0.0.1", port)) {
            s.setSoTimeout(3000);
            byte[] bb = body == null ? new byte[0] : body.getBytes(StandardCharsets.UTF_8);
            StringBuilder req = new StringBuilder();
            req.append(method).append(' ').append(path).append(" HTTP/1.1\r\nHost: 127.0.0.1\r\n");
            if (auth != null) req.append("Authorization: ").append(auth).append("\r\n");
            req.append("Content-Length: ").append(bb.length).append("\r\nConnection: close\r\n\r\n");
            OutputStream out = s.getOutputStream();
            out.write(req.toString().getBytes(StandardCharsets.ISO_8859_1));
            if (bb.length > 0) out.write(bb);
            out.flush();
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            InputStream in = s.getInputStream();
            while ((n = in.read(buf)) != -1) baos.write(buf, 0, n);
            String raw = baos.toString(StandardCharsets.UTF_8);
            int sp1 = raw.indexOf(' ');
            int sp2 = sp1 > 0 ? raw.indexOf(' ', sp1 + 1) : -1;
            String code = (sp1 > 0 && sp2 > sp1) ? raw.substring(sp1 + 1, sp2) : "0";
            return code + ":" + raw;
        }
    }

    private static byte[] hexToBytes(String hex) {
        byte[] out = new byte[hex.length() / 2];
        for (int i = 0; i < out.length; i++) {
            int hi = Character.digit(hex.charAt(i * 2), 16);
            int lo = Character.digit(hex.charAt(i * 2 + 1), 16);
            out[i] = (byte) ((hi << 4) | lo);
        }
        return out;
    }
}
