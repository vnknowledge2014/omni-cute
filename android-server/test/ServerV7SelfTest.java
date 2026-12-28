import local.mike.udpmirror.AeronRateController;
import local.mike.udpmirror.HeadlessAuth;
import local.mike.udpmirror.ReedSolomonGf256;
import local.mike.udpmirror.UdpPacketizer;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.util.Arrays;
import java.util.Random;

/**
 * JVM self-tests for Omni-Cute v7.0 Android Server core modules:
 * - Cauchy GF(2^8) Reed-Solomon FEC (1, 2, 3, 4 consecutive burst losses + short tail chunks)
 * - UdpPacketizer RS-FEC wire framing, >250 shard XOR fallback, HEVC/AV1/Camera flags, Relay target switch
 * - AeronRateController Thermal-Aware ABR throttling/recovery + AIMD
 */
public final class ServerV7SelfTest {
    public static void main(String[] args) throws Exception {
        testGf256FieldAndCauchyMatrix();
        testRsBurstLossesAndShortTails();
        testRsMixedParityAndDataLosses();
        testRsInsufficientParityFailsCleanly();
        testUdpPacketizerRsFecAndFallback();
        testAeronRateControllerAimdAndThermal();
        testAeronRateControllerTcpBackpressure();
        testHeadlessHandshakeHmac();
        System.out.println("OK: ServerV7SelfTest ALL PASSED");
    }

    private static void testGf256FieldAndCauchyMatrix() {
        for (int a = 1; a < 256; a++) {
            int inv = ReedSolomonGf256.gfInv(a);
            assertTrue(ReedSolomonGf256.gfMul(a, inv) == 1, "gfInv mismatch for " + a);
            assertTrue(ReedSolomonGf256.gfDiv(a, a) == 1, "gfDiv self mismatch for " + a);
            assertTrue(ReedSolomonGf256.gfMul(a, 0) == 0, "gfMul zero mismatch");
        }
        for (int p = 0; p < 4; p++) {
            for (int d = 0; d < 250; d++) {
                int coeff = ReedSolomonGf256.cauchyCoeff(p, d);
                assertTrue(coeff != 0, "Cauchy coeff zero at p=" + p + ", d=" + d);
            }
        }
    }

    private static void testRsBurstLossesAndShortTails() {
        Random rng = new Random(0x7007L);
        int[] shardCounts = {1, 2, 4, 8, 17, 64, 250};
        for (int dataCount : shardCounts) {
            for (int fecCount = 1; fecCount <= 4; fecCount++) {
                byte[][] orig = new byte[dataCount][];
                int[] origLens = new int[dataCount];
                for (int d = 0; d < dataCount; d++) {
                    int len;
                    if (d == dataCount - 1) {
                        // Deliberately short variable tail shard (1..73 bytes)
                        len = 1 + (d * 13 + fecCount * 7) % 73;
                    } else if (dataCount <= 8 && (d % 3 == 1)) {
                        // Mixed variable-length middle shard
                        len = 250 + d * 41;
                    } else {
                        len = 1340;
                    }
                    origLens[d] = len;
                    orig[d] = new byte[len];
                    rng.nextBytes(orig[d]);
                }

                byte[][] parity = ReedSolomonGf256.encode(orig, origLens, dataCount, fecCount);
                assertTrue(parity.length == fecCount, "parity count mismatch");

                // Test consecutive burst losses of size 1..min(fecCount, dataCount)
                int maxBurst = Math.min(fecCount, dataCount);
                for (int burst = 1; burst <= maxBurst; burst++) {
                    int[] startCandidates = {
                            0,
                            Math.max(0, dataCount / 2 - burst / 2),
                            dataCount - burst // burst covering the short tail shard!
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
                        assertTrue(ok, "RS decode failed for dataCount=" + dataCount + " fecCount=" + fecCount
                                + " burst=" + burst + " start=" + start);
                        for (int d = 0; d < dataCount; d++) {
                            assertTrue(rxLens[d] == origLens[d], "Recovered length mismatch at shard " + d
                                    + ": got " + rxLens[d] + " expected " + origLens[d]);
                            assertTrue(Arrays.equals(rxData[d], orig[d]), "Recovered bytes mismatch at shard " + d);
                        }
                    }
                }
            }
        }
    }

    private static void testRsMixedParityAndDataLosses() {
        Random rng = new Random(0xBEEFL);
        int dataCount = 12;
        int fecCount = 4;
        byte[][] orig = new byte[dataCount][];
        int[] lens = new int[dataCount];
        for (int d = 0; d < dataCount; d++) {
            lens[d] = (d == dataCount - 1) ? 19 : 1340;
            orig[d] = new byte[lens[d]];
            rng.nextBytes(orig[d]);
        }
        byte[][] parity = ReedSolomonGf256.encode(orig, lens, dataCount, fecCount);

        // Lose parity 0 & 2, and lose data shards 5 & 11 (tail)
        byte[][] rxData = new byte[dataCount][];
        int[] rxLens = new int[dataCount];
        for (int d = 0; d < dataCount; d++) {
            if (d == 5 || d == 11) {
                rxData[d] = null;
                rxLens[d] = -1;
            } else {
                rxData[d] = Arrays.copyOf(orig[d], lens[d]);
                rxLens[d] = lens[d];
            }
        }
        byte[][] rxParity = new byte[fecCount][];
        rxParity[0] = null;
        rxParity[1] = Arrays.copyOf(parity[1], parity[1].length);
        rxParity[2] = null;
        rxParity[3] = Arrays.copyOf(parity[3], parity[3].length);

        boolean ok = ReedSolomonGf256.decode(rxData, rxLens, dataCount, rxParity, null, fecCount);
        assertTrue(ok, "RS decode with partial parity loss failed");
        assertTrue(rxLens[5] == 1340 && Arrays.equals(rxData[5], orig[5]), "Shard 5 mismatch");
        assertTrue(rxLens[11] == 19 && Arrays.equals(rxData[11], orig[11]), "Tail shard 11 mismatch");
    }

    private static void testRsInsufficientParityFailsCleanly() {
        int dataCount = 6;
        int fecCount = 4;
        byte[][] orig = new byte[dataCount][100];
        int[] lens = {100, 100, 100, 100, 100, 23};
        orig[5] = new byte[23];
        byte[][] parity = ReedSolomonGf256.encode(orig, lens, dataCount, fecCount);

        byte[][] rxData = new byte[dataCount][];
        int[] rxLens = new int[dataCount];
        for (int d = 0; d < dataCount; d++) {
            if (d < 5) { // 5 missing > 4 parity shards
                rxData[d] = null;
                rxLens[d] = -1;
            } else {
                rxData[d] = Arrays.copyOf(orig[d], lens[d]);
                rxLens[d] = lens[d];
            }
        }
        boolean ok = ReedSolomonGf256.decode(rxData, rxLens, dataCount, parity, null, fecCount);
        assertTrue(!ok, "RS decode should fail when missing > fecCount");
    }

    private static void testUdpPacketizerRsFecAndFallback() throws Exception {
        InetAddress lo = InetAddress.getByName("127.0.0.1");
        try (DatagramSocket rx1 = new DatagramSocket(0, lo);
             DatagramSocket rx2 = new DatagramSocket(0, lo);
             DatagramSocket tx = new DatagramSocket()) {
            rx1.setSoTimeout(2000);
            rx2.setSoTimeout(2000);

            UdpPacketizer pkt = new UdpPacketizer(tx, lo, rx1.getLocalPort());
            pkt.setPacingBitrateBps(50_000_000);
            pkt.setFecProfile(AeronRateController.FEC_NORMAL);
            pkt.setRsFecEnabled(true);

            // 0. Verify bulk UDP socket uses AC_BE (0x00), never WMM AC_VO (0xB8)
            assertTrue(tx.getTrafficClass() == 0, "Expected bulk UDP trafficClass 0 (AC_BE), got " + tx.getTrafficClass());

            // 1. Send 10 * 1340 + 37 = 13437 bytes (dataCount=11, short tail=37) with HEVC + CAMERA flags
            int totalLen = 10 * UdpPacketizer.MAX_CHUNK_SIZE + 37;
            byte[] frame = new byte[totalLen];
            new Random(12345L).nextBytes(frame);
            pkt.sendFrame(frame, totalLen, false, false, 1, 1280, 720, UdpPacketizer.CODEC_HEVC, true);

            int dataCount = 11;
            int fecCount = 4;
            byte[][] rxData = new byte[dataCount][];
            int[] rxLens = new int[dataCount];
            Arrays.fill(rxLens, -1);
            byte[][] rxParity = new byte[fecCount][];
            int[] rxParityLens = new int[fecCount];

            byte[] buf = new byte[2048];
            for (int i = 0; i < dataCount + fecCount; i++) {
                DatagramPacket dp = new DatagramPacket(buf, buf.length);
                rx1.receive(dp);
                int len = dp.getLength();
                assertTrue(len >= UdpPacketizer.HEADER_SIZE, "Packet too short");
                int magic = readIntBE(buf, 0);
                assertTrue(magic == UdpPacketizer.MAGIC, "Bad UDPM magic");
                int fragIdx = ((buf[8] & 0xFF) << 8) | (buf[9] & 0xFF);
                int dc = ((buf[10] & 0xFF) << 8) | (buf[11] & 0xFF);
                int flags = buf[12] & 0xFF;
                int payloadLen = ((buf[14] & 0xFF) << 8) | (buf[15] & 0xFF);
                assertTrue(dc == dataCount, "Unexpected dataCount " + dc);
                assertTrue((flags & UdpPacketizer.FLAG_CODEC_HEVC) != 0, "Missing FLAG_CODEC_HEVC");
                assertTrue((flags & UdpPacketizer.FLAG_CAMERA_STREAM) != 0, "Missing FLAG_CAMERA_STREAM");

                if ((flags & UdpPacketizer.FLAG_FEC) != 0) {
                    assertTrue((flags & UdpPacketizer.FLAG_RS_FEC) != 0, "Expected FLAG_RS_FEC");
                    assertTrue(fragIdx >= dataCount && fragIdx < dataCount + fecCount, "Bad RS parity fragIdx=" + fragIdx);
                    assertTrue(payloadLen == UdpPacketizer.MAX_RS_FEC_PAYLOAD, "Expected 1342B RS payloadLen, got " + payloadLen);
                    assertTrue(len == UdpPacketizer.HEADER_SIZE + payloadLen, "UDP packet length mismatch");
                    int pIdx = fragIdx - dataCount;
                    rxParity[pIdx] = Arrays.copyOfRange(buf, UdpPacketizer.HEADER_SIZE, UdpPacketizer.HEADER_SIZE + payloadLen);
                    rxParityLens[pIdx] = payloadLen;
                } else {
                    // Simulate 4-packet consecutive burst loss covering the short tail (shards 7,8,9,10)
                    if (fragIdx < 7) {
                        rxData[fragIdx] = Arrays.copyOfRange(buf, UdpPacketizer.HEADER_SIZE, UdpPacketizer.HEADER_SIZE + payloadLen);
                        rxLens[fragIdx] = payloadLen;
                    }
                }
            }

            boolean recovered = ReedSolomonGf256.decode(rxData, rxLens, dataCount, rxParity, rxParityLens, fecCount);
            assertTrue(recovered, "UdpPacketizer RS burst recovery failed");
            byte[] reassembled = new byte[totalLen];
            int off = 0;
            for (int d = 0; d < dataCount; d++) {
                System.arraycopy(rxData[d], 0, reassembled, off, rxLens[d]);
                off += rxLens[d];
            }
            assertTrue(off == totalLen && Arrays.equals(reassembled, frame), "Reassembled frame mismatch");

            // 2. Test dataCount > 250 falls back to legacy XOR without FLAG_RS_FEC
            int largeLen = 251 * UdpPacketizer.MAX_CHUNK_SIZE;
            byte[] largeFrame = new byte[largeLen];
            largeFrame[0] = 0x5A;
            largeFrame[largeLen - 1] = 0x3C;
            pkt.sendFrame(largeFrame, largeLen, false, false, 0, 1920, 1080, UdpPacketizer.CODEC_AV1, false);
            int xorFecSeen = 0;
            for (int i = 0; i < 251 + 4; i++) {
                DatagramPacket dp = new DatagramPacket(buf, buf.length);
                rx1.receive(dp);
                int flags = buf[12] & 0xFF;
                assertTrue((flags & UdpPacketizer.FLAG_CODEC_AV1) != 0, "Missing FLAG_CODEC_AV1");
                assertTrue((flags & UdpPacketizer.FLAG_RS_FEC) == 0, "dataCount>250 must not set FLAG_RS_FEC");
                if ((flags & UdpPacketizer.FLAG_FEC) != 0) {
                    xorFecSeen++;
                    assertTrue(dp.getLength() <= UdpPacketizer.HEADER_SIZE + UdpPacketizer.MAX_CHUNK_SIZE,
                            "Legacy XOR packet length exceeded 1360B");
                }
            }
            assertTrue(xorFecSeen == 4, "Expected 4 XOR FEC packets on fallback, saw " + xorFecSeen);

            // 3. Test selective IDR NACK retransmit preserves v7 codec & camera flags + FLAG_RETRANSMIT
            byte[] idrFrame = new byte[3 * UdpPacketizer.MAX_CHUNK_SIZE + 50];
            new Random(777L).nextBytes(idrFrame);
            pkt.setFecProfile(AeronRateController.FEC_HIGH);
            pkt.sendFrame(idrFrame, idrFrame.length, false, true, 0, 1280, 720, UdpPacketizer.CODEC_HEVC, true);
            int idrSeq = -1;
            int idrPkts = 0;
            // 4 data chunks + 4 RS parity chunks * 2 (FEC_HIGH double-send on keyframe) = 12 packets
            for (int i = 0; i < 4 + 8; i++) {
                DatagramPacket dp = new DatagramPacket(buf, buf.length);
                rx1.receive(dp);
                idrSeq = readIntBE(buf, 4);
                idrPkts++;
            }
            assertTrue(idrPkts == 12, "Expected 12 packets for FEC_HIGH keyframe, got " + idrPkts);
            int resent = pkt.retransmitChunks(idrSeq, 0, 0b0101); // chunks 0 and 2
            assertTrue(resent == 2 && pkt.getNackRetransmitsTotal() == 2, "Expected 2 NACK retransmits");
            for (int i = 0; i < 2; i++) {
                DatagramPacket dp = new DatagramPacket(buf, buf.length);
                rx1.receive(dp);
                int flags = buf[12] & 0xFF;
                assertTrue((flags & UdpPacketizer.FLAG_RETRANSMIT) != 0, "Missing FLAG_RETRANSMIT");
                assertTrue((flags & UdpPacketizer.FLAG_CODEC_HEVC) != 0, "Missing FLAG_CODEC_HEVC on retransmit");
                assertTrue((flags & UdpPacketizer.FLAG_CAMERA_STREAM) != 0, "Missing FLAG_CAMERA_STREAM on retransmit");
            }

            // 4. Test dynamic relay target switching
            pkt.setUnicastTarget(lo, rx2.getLocalPort());
            byte[] tiny = {1, 2, 3, 4};
            pkt.sendFrame(tiny, tiny.length, false, true, 0, 640, 480, UdpPacketizer.CODEC_H264, false);
            DatagramPacket dp2 = new DatagramPacket(buf, buf.length);
            rx2.receive(dp2);
            assertTrue(dp2.getLength() == UdpPacketizer.HEADER_SIZE + 4, "Relay target packet size mismatch");
            assertTrue((buf[12] & UdpPacketizer.FLAG_KEYFRAME) != 0, "Missing FLAG_KEYFRAME on relay packet");
        }
    }

    private static void testAeronRateControllerAimdAndThermal() {
        AeronRateController rc = new AeronRateController(10_000_000);
        long t = 10_000L;
        rc.markInitialApplied(t);
        rc.setThermalCapTenthsC(400); // 40.0 C
        assertTrue(!rc.isThermalThrottled(), "Should not start thermally throttled");

        // 1. Clean AIMD ramp-up
        for (int i = 0; i < 6; i++) {
            rc.onReceiverStatus(0, 0, 10, 20, 0, true);
        }
        assertTrue(rc.getFecLevel() == AeronRateController.FEC_LEAN, "Expected FEC_LEAN after 6 clean ticks");
        int ramped = rc.pollPendingBitrateUpdate(t + 700L);
        assertTrue(ramped > 10_000_000, "Expected AIMD bitrate ramp-up, got " + ramped);

        // 2. Network loss triggers AIMD multiplicative decrease + FEC_HIGH
        rc.onReceiverStatus(35, 100, 30, 50, 4, true);
        assertTrue(rc.getFecLevel() == AeronRateController.FEC_HIGH, "Expected FEC_HIGH on loss");
        int dropped = rc.pollPendingBitrateUpdate(t + 1400L);
        assertTrue(dropped > 0 && dropped < ramped, "Expected AIMD bitrate drop on loss, got " + dropped);

        // 3. Thermal throttling above 40.0 C (e.g. 43.0 C = 430)
        int capBefore = rc.getThermalCapBitrateBps();
        rc.onTemperatureSample(430);
        assertTrue(rc.isThermalThrottled(), "Expected thermal throttling at 43.0 C");
        int capAfter1 = rc.getThermalCapBitrateBps();
        assertTrue(capAfter1 < capBefore, "Expected thermal cap reduction: " + capAfter1 + " < " + capBefore);
        rc.onTemperatureSample(430);
        int capAfter2 = rc.getThermalCapBitrateBps();
        assertTrue(capAfter2 <= capAfter1, "Expected smooth thermal cap decrease");

        // Clean network ticks must NOT raise bitrate above thermal cap while hot
        for (int i = 0; i < 6; i++) {
            rc.onReceiverStatus(0, 0, 8, 15, 0, true);
        }
        assertTrue(rc.getCurrentBitrateBps() <= rc.getEffectiveMaxBitrateBps(),
                "Bitrate exceeded thermal cap while throttled");
        int thermApplied = rc.pollPendingBitrateUpdate(t + 2200L);
        assertTrue(thermApplied == 0 || thermApplied <= rc.getEffectiveMaxBitrateBps(),
                "Applied bitrate exceeded thermal cap");

        // 4. Cool down below hysteresis (<= 39.0 C, e.g. 37.5 C = 375) restores smoothly
        for (int i = 0; i < 12; i++) {
            rc.onTemperatureSample(375);
        }
        assertTrue(!rc.isThermalThrottled(), "Expected thermal throttling cleared after cooling");
        assertTrue(rc.getEffectiveMaxBitrateBps() >= 20_000_000, "Expected max bitrate cap restored after cooling");

        // 5. Thermal cap = 0 or setThermalAbrEnabled(false) disables thermal throttling immediately
        rc.onTemperatureSample(450);
        assertTrue(rc.isThermalThrottled(), "Expected throttled at 45.0 C");
        rc.setThermalCapTenthsC(0);
        assertTrue(!rc.isThermalThrottled(), "Expected thermal_cap=0 to disable throttling");

        rc.setThermalCapTenthsC(400);
        rc.onTemperatureSample(450);
        assertTrue(rc.isThermalThrottled(), "Expected re-throttled when cap=400 and temp=450");
        rc.setThermalAbrEnabled(false);
        assertTrue(!rc.isThermalThrottled(), "Expected setThermalAbrEnabled(false) to clear throttling");
    }

    private static void testAeronRateControllerTcpBackpressure() {
        AeronRateController rc = new AeronRateController(12_000_000);
        long t = 50_000L;
        rc.markInitialApplied(t);
        rc.setAbrEnabled(true);
        rc.setThermalCapTenthsC(400);

        // High latency (50ms) and frame drop triggers 22% reduction
        rc.onTcpBackpressure(50L, 1, t + 300L);
        int droppedBps = rc.pollPendingBitrateUpdate(t + 700L);
        assertTrue(droppedBps > 0 && droppedBps < 12_000_000,
                "Expected TCP backpressure drop below 12 Mbps, got " + droppedBps);

        // Moderate latency (25ms) lowers by another ~8%
        rc.onTcpBackpressure(25L, 0, t + 1000L);
        int modBps = rc.pollPendingBitrateUpdate(t + 1400L);
        assertTrue(modBps > 0 && modBps < droppedBps,
                "Expected moderate TCP backpressure drop, got " + modBps + " vs " + droppedBps);

        // Six clean samples ramp bitrate back up
        for (int i = 0; i < 6; i++) {
            rc.onTcpBackpressure(6L, 0, t + 1700L + i * 250L);
        }
        int rampedBps = rc.pollPendingBitrateUpdate(t + 3500L);
        assertTrue(rampedBps > modBps,
                "Expected clean TCP samples to ramp bitrate up, got " + rampedBps + " vs " + modBps);

        // Thermal cap still clamps TCP ABR ramp
        rc.onTemperatureSample(440);
        for (int i = 0; i < 8; i++) {
            rc.onTcpBackpressure(4L, 0, t + 4000L + i * 250L);
        }
        assertTrue(rc.getCurrentBitrateBps() <= rc.getEffectiveMaxBitrateBps(),
                "TCP ABR exceeded thermal cap while hot");
    }

    private static void testHeadlessHandshakeHmac() {
        String token = "owner-token-secret-0123456789abcdef";
        String nonce = "aabbccddeeff00112233445566778899";
        String sig = HeadlessAuth.computeHmac(token, nonce);
        assertTrue(!sig.isEmpty() && sig.length() == 64, "Expected 64-char hex HMAC-SHA256");
        assertTrue(HeadlessAuth.verifyHandshake(token, nonce, sig), "Valid headless HMAC must verify");
        assertTrue(!HeadlessAuth.verifyHandshake(token, nonce, "00" + sig.substring(2)), "Tampered HMAC must reject");
        assertTrue(!HeadlessAuth.verifyHandshake("wrong-token", nonce, sig), "Wrong token must reject");
        assertTrue(!HeadlessAuth.verifyHandshake(token, "deadbeef", sig), "Wrong nonce must reject");
        assertTrue(!HeadlessAuth.verifyHandshake("", nonce, sig), "Empty token must reject");
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }

    private static void assertTrue(boolean cond, String msg) {
        if (!cond) {
            throw new AssertionError(msg);
        }
    }
}
