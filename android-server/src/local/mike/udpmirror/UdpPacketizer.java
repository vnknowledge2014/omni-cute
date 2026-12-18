package local.mike.udpmirror;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.MulticastSocket;
import java.net.NetworkInterface;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.locks.LockSupport;

/**
 * Aeron-style UDP Video Packetizer (v7.0):
 * - Adaptive Cauchy GF(2^8) Reed-Solomon FEC (1..4 parity shards, <= 250 data shards)
 *   with automatic fallback to legacy 4-group interleaved XOR when dataCount > 250 or disabled
 * - Codec & stream flags (HEVC, AV1, RS-FEC, Camera Stream)
 * - DSCP QoS TrafficClass 0xB8 (EF) with 0x80 (CS4) fallback
 * - Token-bucket burst pacer eliminating Wi-Fi router bufferbloat
 * - Zero-GC 2-slot Keyframe/Config retransmit buffer for selective NACK recovery (FLAG_RETRANSMIT)
 * - Runtime Unicast relay target switching & Multicast 1->N publication switching (TTL=1, WLAN-pinned)
 */
public final class UdpPacketizer {
    public static final int MAGIC = 0x5544504D; // "UDPM"
    public static final int HEADER_SIZE = 20;
    public static final int MAX_CHUNK_SIZE = 1340;
    public static final int MAX_RS_FEC_PAYLOAD = 2 + MAX_CHUNK_SIZE; // 1342 bytes

    public static final int FLAG_CONFIG = 0x01;
    public static final int FLAG_KEYFRAME = 0x02;
    public static final int FLAG_FEC = 0x04;
    public static final int FLAG_RETRANSMIT = 0x08;
    public static final int FLAG_CODEC_HEVC = 0x10;
    public static final int FLAG_CODEC_AV1 = 0x20;
    public static final int FLAG_RS_FEC = 0x40;
    public static final int FLAG_CAMERA_STREAM = 0x80;

    public static final int CODEC_H264 = 0;
    public static final int CODEC_HEVC = 1;
    public static final int CODEC_AV1 = 2;
    public static final int CODEC_AUTO = 3;

    public static final int DSCP_BEST_EFFORT = 0x00;
    public static final int DSCP_EF = 0xB8;
    public static final int DSCP_CS4 = 0x80;

    private static final int MAX_FEC_GROUPS = 4;

    private static final class IdrSlot {
        byte[] payload = new byte[256 * 1024];
        int frameSeq = 0;
        int totalLen = 0;
        int dataCount = 0;
        int flags = 0;
        int rotAndFec = 0;
        int vidW = 0;
        int vidH = 0;

        void ensureCapacity(int needed) {
            if (needed > payload.length) {
                payload = new byte[Math.max(needed, payload.length * 2)];
            }
        }
    }

    private final DatagramSocket unicastSocket;
    private volatile InetAddress unicastAddr;
    private volatile int unicastPort;

    private volatile MulticastSocket multicastSocket = null;
    private volatile InetAddress multicastAddr = null;
    private volatile int multicastPort = 0;

    private final byte[] packetBuf = new byte[HEADER_SIZE + MAX_RS_FEC_PAYLOAD];
    private final DatagramPacket reusablePkt;
    private final byte[][] fecPayloads = new byte[MAX_FEC_GROUPS][MAX_CHUNK_SIZE];
    private final byte[][] rsFecPayloads = new byte[MAX_FEC_GROUPS][MAX_RS_FEC_PAYLOAD];
    private final int[] fecLenXors = new int[MAX_FEC_GROUPS];
    private final int[] fecMaxLens = new int[MAX_FEC_GROUPS];
    private byte[] keyScratch = new byte[256 * 1024];
    private byte[] cachedConfig = null;
    private int cachedConfigCodecId = -1;
    private int frameSeq = 0;

    // Aeron Adaptive FEC + RS-FEC + Token-bucket pacer
    private volatile int fecProfile = AeronRateController.FEC_NORMAL;
    private volatile boolean rsFecEnabled = false;
    private volatile long pacingRateBps = 8_000_000L;
    private long nextSendNs = 0L;

    // Selective IDR Retransmit ring (2 rotating slots, lock separated from tx loop)
    private final Object idrLock = new Object();
    private final IdrSlot[] idrSlots = {new IdrSlot(), new IdrSlot()};
    private int idrWriteIdx = 0;
    private final byte[] retxBuf = new byte[HEADER_SIZE + MAX_CHUNK_SIZE];
    private final AtomicInteger nackRetransmitsTotal = new AtomicInteger(0);

    public UdpPacketizer(DatagramSocket socket, InetAddress destAddr, int destPort) {
        this.unicastSocket = socket;
        this.unicastAddr = destAddr;
        this.unicastPort = destPort;
        applyDscpTrafficClass(socket);
        this.reusablePkt = new DatagramPacket(packetBuf, HEADER_SIZE, destAddr, destPort);
    }

    public static void applyDscpTrafficClass(DatagramSocket socket) {
        if (socket == null) return;
        // Keep bulk UDP video in WMM AC_BE (0x00) instead of AC_VO (0xB8 EF) so high-rate
        // bursts never starve AC_BE TCP :5555 ADB control, keepalives, or reconnect SYN/ACK
        // on mobile/mesh Wi-Fi routers (e.g. Netgear M1, Qualcomm WMM firmware).
        try {
            socket.setTrafficClass(DSCP_BEST_EFFORT);
        } catch (Throwable ignored) {}
    }

    public synchronized void setUnicastPort(int port) {
        if (port > 0) {
            this.unicastPort = port;
            this.reusablePkt.setPort(port);
        }
    }

    public synchronized void setUnicastTarget(InetAddress addr, int port) {
        if (addr != null) {
            this.unicastAddr = addr;
            this.reusablePkt.setAddress(addr);
        }
        if (port > 0) {
            this.unicastPort = port;
            this.reusablePkt.setPort(port);
        }
    }

    public synchronized InetAddress getUnicastAddress() {
        return unicastAddr;
    }

    public synchronized int getUnicastPort() {
        return unicastPort;
    }

    public void setFecProfile(int level) {
        this.fecProfile = Math.max(0, Math.min(2, level));
    }

    public void setRsFecEnabled(boolean enabled) {
        this.rsFecEnabled = enabled;
    }

    public boolean isRsFecEnabled() {
        return rsFecEnabled;
    }

    public void setPacingBitrateBps(int bitrateBps) {
        long target = (long) Math.max(2_000_000, bitrateBps);
        this.pacingRateBps = Math.max(24_000_000L, (target * 260L) / 100L);
    }

    public int getPacingUsPerPacket() {
        long rate = Math.max(1_000_000L, pacingRateBps);
        long us = ((long) (HEADER_SIZE + MAX_CHUNK_SIZE) * 8_000_000L) / rate;
        return (int) Math.max(1L, Math.min(255L, us));
    }

    public int getNackRetransmitsTotal() {
        return nackRetransmitsTotal.get();
    }

    public synchronized boolean setMulticastTarget(InetAddress group, int port) {
        clearMulticastTarget();
        if (group == null || port <= 0) return false;
        try {
            MulticastSocket ms = new MulticastSocket();
            ms.setTimeToLive(1);
            ms.setSendBufferSize(2 * 1024 * 1024);
            applyDscpTrafficClass(ms);
            NetworkInterface wlan = findWlanInterface();
            if (wlan != null) {
                try { ms.setNetworkInterface(wlan); } catch (Throwable ignored) {}
            }
            this.multicastSocket = ms;
            this.multicastAddr = group;
            this.multicastPort = port;
            return true;
        } catch (IOException io) {
            System.err.println("UdpPacketizer multicast init error: " + io.getMessage());
            clearMulticastTarget();
            return false;
        }
    }

    public synchronized void clearMulticastTarget() {
        MulticastSocket old = this.multicastSocket;
        this.multicastSocket = null;
        this.multicastAddr = null;
        this.multicastPort = 0;
        if (old != null) {
            try { old.close(); } catch (Throwable ignored) {}
        }
    }

    public boolean isMulticastActive() {
        return multicastSocket != null && multicastAddr != null && multicastPort > 0;
    }

    public static NetworkInterface findWlanInterface() {
        try {
            NetworkInterface wlan0 = NetworkInterface.getByName("wlan0");
            if (wlan0 != null && wlan0.isUp() && !wlan0.isLoopback()) {
                return wlan0;
            }
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface ni = ifaces.nextElement();
                if (!ni.isUp() || ni.isLoopback()) continue;
                Enumeration<InetAddress> addrs = ni.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress a = addrs.nextElement();
                    if (a instanceof Inet4Address && a.isSiteLocalAddress()) {
                        return ni;
                    }
                }
            }
        } catch (Throwable ignored) {}
        return null;
    }

    public synchronized void updateConfig(byte[] configBytes) {
        updateConfig(configBytes, configBytes.length, CODEC_H264);
    }

    public synchronized void updateConfig(byte[] configBytes, int len) {
        updateConfig(configBytes, len, CODEC_H264);
    }

    public synchronized void updateConfig(byte[] configBytes, int len, int codecId) {
        this.cachedConfig = Arrays.copyOf(configBytes, len);
        this.cachedConfigCodecId = codecId;
    }

    public synchronized void clearCachedConfig() {
        this.cachedConfig = null;
        this.cachedConfigCodecId = -1;
    }

    public synchronized void sendFrame(
            byte[] frameBytes,
            boolean isConfig,
            boolean isKeyFrame,
            int rotation,
            int videoWidth,
            int videoHeight
    ) throws IOException {
        sendFrame(frameBytes, frameBytes.length, isConfig, isKeyFrame, rotation, videoWidth, videoHeight, CODEC_H264, false);
    }

    public synchronized void sendFrame(
            byte[] frameBytes,
            int frameLen,
            boolean isConfig,
            boolean isKeyFrame,
            int rotation,
            int videoWidth,
            int videoHeight
    ) throws IOException {
        sendFrame(frameBytes, frameLen, isConfig, isKeyFrame, rotation, videoWidth, videoHeight, CODEC_H264, false);
    }

    public synchronized void sendFrame(
            byte[] frameBytes,
            int frameLen,
            boolean isConfig,
            boolean isKeyFrame,
            int rotation,
            int videoWidth,
            int videoHeight,
            int codecId,
            boolean isCameraStream
    ) throws IOException {
        if (isConfig) {
            updateConfig(frameBytes, frameLen, codecId);
        } else if (cachedConfig != null && cachedConfigCodecId != codecId) {
            clearCachedConfig();
        }

        byte[] payloadToSend = frameBytes;
        int totalLen = frameLen;
        int flags = codecAndSourceFlags(codecId, isCameraStream);
        if (isConfig) flags |= FLAG_CONFIG;
        if (isKeyFrame) {
            flags |= FLAG_KEYFRAME;
            if (cachedConfig != null
                    && cachedConfig.length > 0
                    && cachedConfigCodecId == codecId
                    && !startsWithBytes(frameBytes, frameLen, cachedConfig)) {
                int needed = cachedConfig.length + frameLen;
                if (keyScratch.length < needed) {
                    keyScratch = new byte[Math.max(needed, keyScratch.length * 2)];
                }
                System.arraycopy(cachedConfig, 0, keyScratch, 0, cachedConfig.length);
                System.arraycopy(frameBytes, 0, keyScratch, cachedConfig.length, frameLen);
                payloadToSend = keyScratch;
                totalLen = needed;
            }
        }

        if (totalLen <= 0) return;

        int dataCount = (totalLen + MAX_CHUNK_SIZE - 1) / MAX_CHUNK_SIZE;
        int fecCount = selectFecCount(dataCount, fecProfile);
        boolean useRsFec = rsFecEnabled && ReedSolomonGf256.isSupported(dataCount, fecCount);
        int rotAndFec = ((fecCount & 0x0F) << 4) | (rotation & 0x0F);
        int seq = ++frameSeq;

        if (isKeyFrame || isConfig) {
            recordIdrSlot(seq, payloadToSend, totalLen, dataCount, flags, rotAndFec, videoWidth, videoHeight);
        }

        int rsMaxDataLen = 0;
        int rsParityLen = 0;
        if (useRsFec) {
            rsMaxDataLen = (dataCount == 1) ? totalLen : MAX_CHUNK_SIZE;
            rsParityLen = 2 + rsMaxDataLen;
            for (int p = 0; p < fecCount; p++) {
                Arrays.fill(rsFecPayloads[p], 0, rsParityLen, (byte) 0);
            }
        } else {
            for (int g = 0; g < fecCount; g++) {
                Arrays.fill(fecPayloads[g], 0, MAX_CHUNK_SIZE, (byte) 0);
                fecLenXors[g] = 0;
                fecMaxLens[g] = 0;
            }
        }

        DatagramSocket activeSock = unicastSocket;
        InetAddress activeAddr = unicastAddr;
        int activePort = unicastPort;
        MulticastSocket ms = multicastSocket;
        if (ms != null && multicastAddr != null && multicastPort > 0) {
            activeSock = ms;
            activeAddr = multicastAddr;
            activePort = multicastPort;
        }
        reusablePkt.setAddress(activeAddr);
        reusablePkt.setPort(activePort);

        for (int idx = 0; idx < dataCount; idx++) {
            int offset = idx * MAX_CHUNK_SIZE;
            int chunkLen = Math.min(MAX_CHUNK_SIZE, totalLen - offset);

            writeHeader(packetBuf, seq, idx, dataCount, flags, rotAndFec, chunkLen, videoWidth, videoHeight);
            System.arraycopy(payloadToSend, offset, packetBuf, HEADER_SIZE, chunkLen);

            paceBeforeSend(HEADER_SIZE + chunkLen);
            reusablePkt.setData(packetBuf, 0, HEADER_SIZE + chunkLen);
            activeSock.send(reusablePkt);

            if (useRsFec) {
                ReedSolomonGf256.accumulateDataShard(idx, payloadToSend, offset, chunkLen, fecCount, rsFecPayloads);
            } else {
                int g = idx % fecCount;
                for (int b = 0; b < chunkLen; b++) {
                    fecPayloads[g][b] ^= payloadToSend[offset + b];
                }
                fecLenXors[g] ^= chunkLen;
                if (chunkLen > fecMaxLens[g]) {
                    fecMaxLens[g] = chunkLen;
                }
            }
        }

        boolean doubleFec = (fecProfile == AeronRateController.FEC_HIGH) && isKeyFrame;
        if (useRsFec) {
            int rsFlags = flags | FLAG_FEC | FLAG_RS_FEC;
            for (int p = 0; p < fecCount; p++) {
                writeHeader(packetBuf, seq, dataCount + p, dataCount, rsFlags, rotAndFec, rsParityLen, videoWidth, videoHeight);
                System.arraycopy(rsFecPayloads[p], 0, packetBuf, HEADER_SIZE, rsParityLen);
                paceBeforeSend(HEADER_SIZE + rsParityLen);
                reusablePkt.setData(packetBuf, 0, HEADER_SIZE + rsParityLen);
                activeSock.send(reusablePkt);
                if (doubleFec) {
                    paceBeforeSend(HEADER_SIZE + rsParityLen);
                    activeSock.send(reusablePkt);
                }
            }
        } else {
            int fecFlags = flags | FLAG_FEC;
            for (int g = 0; g < fecCount; g++) {
                int sendLen = fecMaxLens[g];
                if (sendLen <= 0) continue;
                writeHeader(packetBuf, seq, dataCount + g, dataCount, fecFlags, rotAndFec, fecLenXors[g], videoWidth, videoHeight);
                System.arraycopy(fecPayloads[g], 0, packetBuf, HEADER_SIZE, sendLen);
                paceBeforeSend(HEADER_SIZE + sendLen);
                reusablePkt.setData(packetBuf, 0, HEADER_SIZE + sendLen);
                activeSock.send(reusablePkt);
                if (doubleFec) {
                    paceBeforeSend(HEADER_SIZE + sendLen);
                    activeSock.send(reusablePkt);
                }
            }
        }
    }

    public static int codecAndSourceFlags(int codecId, boolean isCameraStream) {
        int flags = 0;
        if (codecId == CODEC_HEVC) {
            flags |= FLAG_CODEC_HEVC;
        } else if (codecId == CODEC_AV1) {
            flags |= FLAG_CODEC_AV1;
        }
        if (isCameraStream) {
            flags |= FLAG_CAMERA_STREAM;
        }
        return flags;
    }

    private int selectFecCount(int dataCount, int profile) {
        if (profile == AeronRateController.FEC_LEAN) {
            return (dataCount <= 2) ? 1 : (dataCount <= 6 ? 2 : 4);
        }
        return (dataCount <= 1) ? 1 : (dataCount <= 2 ? 2 : 4);
    }

    private void recordIdrSlot(
            int seq,
            byte[] payload,
            int totalLen,
            int dataCount,
            int flags,
            int rotAndFec,
            int vidW,
            int vidH
    ) {
        synchronized (idrLock) {
            IdrSlot slot = idrSlots[idrWriteIdx];
            idrWriteIdx = (idrWriteIdx + 1) & 1;
            slot.ensureCapacity(totalLen);
            System.arraycopy(payload, 0, slot.payload, 0, totalLen);
            slot.frameSeq = seq;
            slot.totalLen = totalLen;
            slot.dataCount = dataCount;
            slot.flags = flags;
            slot.rotAndFec = rotAndFec;
            slot.vidW = vidW;
            slot.vidH = vidH;
        }
    }

    /**
     * Aeron Selective IDR NAK handler: resends only requested missing chunks
     * marked with FLAG_RETRANSMIT (0x08). Safe to call from control thread.
     */
    public int retransmitChunks(int targetSeq, int baseFragIdx, int missingMask32) {
        if (baseFragIdx < 0 || missingMask32 == 0) return 0;

        byte[] copyPayload = null;
        int totalLen = 0;
        int dataCount = 0;
        int flags = 0;
        int rotAndFec = 0;
        int vidW = 0;
        int vidH = 0;

        synchronized (idrLock) {
            IdrSlot matched = null;
            for (IdrSlot s : idrSlots) {
                if (s.frameSeq == targetSeq && s.totalLen > 0) {
                    matched = s;
                    break;
                }
            }
            if (matched == null) return 0;
            totalLen = matched.totalLen;
            dataCount = matched.dataCount;
            flags = matched.flags | FLAG_RETRANSMIT;
            rotAndFec = matched.rotAndFec;
            vidW = matched.vidW;
            vidH = matched.vidH;
            copyPayload = new byte[totalLen];
            System.arraycopy(matched.payload, 0, copyPayload, 0, totalLen);
        }

        DatagramSocket activeSock = unicastSocket;
        InetAddress activeAddr = unicastAddr;
        int activePort = unicastPort;
        MulticastSocket ms = multicastSocket;
        if (ms != null && multicastAddr != null && multicastPort > 0) {
            activeSock = ms;
            activeAddr = multicastAddr;
            activePort = multicastPort;
        }

        int sent = 0;
        DatagramPacket pkt = new DatagramPacket(retxBuf, HEADER_SIZE, activeAddr, activePort);
        for (int k = 0; k < 32; k++) {
            if (((missingMask32 >>> k) & 1) == 0) continue;
            int idx = baseFragIdx + k;
            if (idx >= dataCount) break;
            int offset = idx * MAX_CHUNK_SIZE;
            int chunkLen = Math.min(MAX_CHUNK_SIZE, totalLen - offset);
            if (chunkLen <= 0) continue;

            synchronized (retxBuf) {
                writeHeader(retxBuf, targetSeq, idx, dataCount, flags, rotAndFec, chunkLen, vidW, vidH);
                System.arraycopy(copyPayload, offset, retxBuf, HEADER_SIZE, chunkLen);
                pkt.setData(retxBuf, 0, HEADER_SIZE + chunkLen);
                try {
                    activeSock.send(pkt);
                    sent++;
                } catch (IOException ignored) {}
            }
        }
        if (sent > 0) {
            nackRetransmitsTotal.addAndGet(sent);
        }
        return sent;
    }

    private void paceBeforeSend(int pktBytes) {
        long rate = Math.max(2_000_000L, pacingRateBps);
        long pktNs = Math.max(15_000L, ((long) pktBytes * 8_000_000_000L) / rate);
        long now = System.nanoTime();
        long minAllowed = now - pktNs * 3L;
        if (nextSendNs < minAllowed) {
            nextSendNs = minAllowed;
        }
        long waitNs = nextSendNs - now;
        if (waitNs > 0L) {
            if (waitNs > 600_000L) {
                LockSupport.parkNanos(waitNs - 300_000L);
            }
            spinUntilNanos(nextSendNs);
        }
        nextSendNs = Math.max(System.nanoTime(), nextSendNs) + pktNs;
    }

    private static void spinUntilNanos(long deadline) {
        while (System.nanoTime() < deadline) {
            // Sub-ms busy spin avoids ART multi-ms sleep rounding
        }
    }

    private static void writeHeader(
            byte[] buf,
            int frameSeq,
            int fragIdx,
            int dataCount,
            int flags,
            int rotation,
            int payloadLen,
            int videoWidth,
            int videoHeight
    ) {
        buf[0] = (byte) ((MAGIC >>> 24) & 0xFF);
        buf[1] = (byte) ((MAGIC >>> 16) & 0xFF);
        buf[2] = (byte) ((MAGIC >>> 8) & 0xFF);
        buf[3] = (byte) (MAGIC & 0xFF);

        buf[4] = (byte) ((frameSeq >>> 24) & 0xFF);
        buf[5] = (byte) ((frameSeq >>> 16) & 0xFF);
        buf[6] = (byte) ((frameSeq >>> 8) & 0xFF);
        buf[7] = (byte) (frameSeq & 0xFF);

        buf[8] = (byte) ((fragIdx >>> 8) & 0xFF);
        buf[9] = (byte) (fragIdx & 0xFF);

        buf[10] = (byte) ((dataCount >>> 8) & 0xFF);
        buf[11] = (byte) (dataCount & 0xFF);

        buf[12] = (byte) (flags & 0xFF);
        buf[13] = (byte) (rotation & 0xFF);

        buf[14] = (byte) ((payloadLen >>> 8) & 0xFF);
        buf[15] = (byte) (payloadLen & 0xFF);

        buf[16] = (byte) ((videoWidth >>> 8) & 0xFF);
        buf[17] = (byte) (videoWidth & 0xFF);

        buf[18] = (byte) ((videoHeight >>> 8) & 0xFF);
        buf[19] = (byte) (videoHeight & 0xFF);
    }

    private static boolean startsWithBytes(byte[] haystack, int haystackLen, byte[] prefix) {
        if (haystackLen < prefix.length) return false;
        for (int i = 0; i < prefix.length; i++) {
            if (haystack[i] != prefix[i]) return false;
        }
        return true;
    }
}
