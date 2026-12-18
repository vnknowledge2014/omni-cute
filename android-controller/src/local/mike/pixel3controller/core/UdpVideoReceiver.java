package local.mike.pixel3controller.core;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.MulticastSocket;
import java.net.NetworkInterface;
import java.net.SocketAddress;
import java.net.SocketTimeoutException;
import java.util.Enumeration;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Zero-alloc 16-slot UDP video receiver & zero-corruption sequence gate
 * upgraded for Omni-Cute v7.1 (Cauchy GF(2^8) RS-FEC, HEVC/AV1/Camera flags,
 * AC_BE 0x00 Wi-Fi-friendly QoS, Burst UDP Drain, Selective IDR NAK, 200ms Status Reports, Multicast).
 */
public final class UdpVideoReceiver {
    public static final int MAGIC_VIDEO = 0x5544504D; // "UDPM"
    public static final int HEADER_SIZE = 20;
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

    private static final int FRAME_FLAGS_MASK =
            FLAG_CONFIG | FLAG_KEYFRAME | FLAG_CODEC_HEVC | FLAG_CODEC_AV1 | FLAG_RS_FEC | FLAG_CAMERA_STREAM;

    public static final String DEFAULT_MULTICAST_GROUP = "239.255.42.1";
    public static final int DEFAULT_MULTICAST_VIDEO_PORT = 5600;
    public static final int DEFAULT_MULTICAST_AUDIO_PORT = 5601;

    private static final int RING_SIZE = 16;
    private static final int RING_MASK = 15;
    private static final int MAX_BURST_DRAIN = 32;
    private static final int RECV_SO_TIMEOUT_MS = 10;
    private static final long STALE_CUTOFF_NS = 100_000_000L; // 100ms
    private static final long IDR_COOLDOWN_NS = 250_000_000L; // 250ms
    private static final long IDR_NACK_MIN_AGE_NS = 12_000_000L; // 12ms
    private static final long IDR_NACK_COOLDOWN_NS = 18_000_000L; // 18ms
    private static final int IDR_NACK_MAX_RETRIES = 2;
    private static final long STATUS_REPORT_INTERVAL_NS = 200_000_000L; // 200ms

    public static final class Telemetry {
        public final int fps;
        public final double mbps;
        public final long fecRecovered;
        public final long droppedFrames;
        public final long corruptGaps;
        public final long deliveredFrames;
        public final int videoWidth;
        public final int videoHeight;
        public final long nackRecovered;
        public final long nackSent;
        public final double jitterMs;
        public final int lossPermille;
        public final int fecPermille;
        public final long rsFecRecovered;
        public final int activeCodec;

        public Telemetry(
                int fps,
                double mbps,
                long fecRecovered,
                long droppedFrames,
                long corruptGaps,
                long deliveredFrames,
                int videoWidth,
                int videoHeight
        ) {
            this(fps, mbps, fecRecovered, droppedFrames, corruptGaps, deliveredFrames, videoWidth, videoHeight,
                    0L, 0L, 0.0, 0, 0, 0L, CODEC_H264);
        }

        public Telemetry(
                int fps,
                double mbps,
                long fecRecovered,
                long droppedFrames,
                long corruptGaps,
                long deliveredFrames,
                int videoWidth,
                int videoHeight,
                long nackRecovered,
                long nackSent,
                double jitterMs,
                int lossPermille,
                int fecPermille
        ) {
            this(fps, mbps, fecRecovered, droppedFrames, corruptGaps, deliveredFrames, videoWidth, videoHeight,
                    nackRecovered, nackSent, jitterMs, lossPermille, fecPermille, 0L, CODEC_H264);
        }

        public Telemetry(
                int fps,
                double mbps,
                long fecRecovered,
                long droppedFrames,
                long corruptGaps,
                long deliveredFrames,
                int videoWidth,
                int videoHeight,
                long nackRecovered,
                long nackSent,
                double jitterMs,
                int lossPermille,
                int fecPermille,
                long rsFecRecovered,
                int activeCodec
        ) {
            this.fps = fps;
            this.mbps = mbps;
            this.fecRecovered = fecRecovered;
            this.droppedFrames = droppedFrames;
            this.corruptGaps = corruptGaps;
            this.deliveredFrames = deliveredFrames;
            this.videoWidth = videoWidth;
            this.videoHeight = videoHeight;
            this.nackRecovered = nackRecovered;
            this.nackSent = nackSent;
            this.jitterMs = jitterMs;
            this.lossPermille = lossPermille;
            this.fecPermille = fecPermille;
            this.rsFecRecovered = rsFecRecovered;
            this.activeCodec = activeCodec;
        }
    }

    public interface Listener {
        void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey);
        default void onVideoFrame(
                byte[] data,
                int length,
                int vidW,
                int vidH,
                boolean isConfig,
                boolean isKey,
                int codecId,
                boolean isCameraStream
        ) {
            onAnnexBFrame(data, length, vidW, vidH, isConfig, isKey);
        }
        void onRequestIDR();
        void onTelemetry(Telemetry telemetry);
        default void onNackIDR(long frameSeq, int baseFragIdx, int missingMask32) {}
        default void onStatusReport(int lossPermille, int fecPermille, int jitterMs, int nackDelta) {}
    }

    private final DatagramSocket socket;
    public final int localPort;
    public final boolean isMulticast;
    private final Listener listener;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private volatile boolean syncedFirstIDR = false;

    private final VideoReassemblySlot[] slots = new VideoReassemblySlot[RING_SIZE];
    private final byte[][] frameScratchRef = new byte[][]{new byte[256 * 1024]};

    private long lastDeliveredSeq = 0L;
    private long lastPLIRequestNs = 0L;

    // Telemetry & Aeron Receiver Status
    private int framesInWindow = 0;
    private long bytesInWindow = 0L;
    private long deliveredTotal = 0L;
    private long fecTotal = 0L;
    private long rsFecRecoveredTotal = 0L;
    private long droppedTotal = 0L;
    private long corruptGapsPrevented = 0L;
    private long nackRecoveredTotal = 0L;
    private long nackSentTotal = 0L;
    private int lastCodecId = CODEC_H264;
    private int appliedDscpTrafficClass = 0;

    private long deliveredInStatusWindow = 0L;
    private long droppedInStatusWindow = 0L;
    private long fecInStatusWindow = 0L;
    private long nackSentInStatusWindow = 0L;
    private int lastLossPermille = 0;
    private int lastFecPermille = 0;

    private long lastFrameArrivalNs = 0L;
    private double lastFrameDeltaMs = 0.0;
    private double ewmaJitterMs = 0.0;

    private long lastStatsNs = 0L;
    private long lastStatusReportNs = 0L;
    private int lastVidW = 0;
    private int lastVidH = 0;
    private Thread rxThread;

    public UdpVideoReceiver(boolean bindSocket, Listener listener) throws IOException {
        this(bindSocket, listener, null);
    }

    public UdpVideoReceiver(boolean bindSocket, Listener listener, NetworkSocketBinder binder) throws IOException {
        this(bindSocket ? 0 : -1, listener, binder);
    }

    public UdpVideoReceiver(int bindPort, Listener listener, NetworkSocketBinder binder) throws IOException {
        this.listener = listener;
        this.isMulticast = false;
        for (int i = 0; i < RING_SIZE; i++) {
            slots[i] = new VideoReassemblySlot();
        }
        if (bindPort >= 0) {
            DatagramSocket sock = new DatagramSocket((SocketAddress) null);
            try {
                if (bindPort > 0) {
                    sock.setReuseAddress(true);
                }
                sock.bind(new InetSocketAddress(bindPort));
                if (binder != null) {
                    binder.bindDatagramSocket(sock);
                }
                sock.setReceiveBufferSize(4 * 1024 * 1024);
                sock.setSoTimeout(RECV_SO_TIMEOUT_MS);
                this.appliedDscpTrafficClass = applyDscpTrafficClass(sock);
            } catch (IOException | RuntimeException e) {
                sock.close();
                throw e;
            }
            this.socket = sock;
            this.localPort = sock.getLocalPort();
        } else {
            this.socket = null;
            this.localPort = 0;
        }
    }

    private UdpVideoReceiver(MulticastSocket sock, Listener listener, int appliedDscp) {
        this.listener = listener;
        this.isMulticast = true;
        this.appliedDscpTrafficClass = appliedDscp;
        for (int i = 0; i < RING_SIZE; i++) {
            slots[i] = new VideoReassemblySlot();
        }
        this.socket = sock;
        this.localPort = sock.getLocalPort();
    }

    public static int codecIdFromFlags(int flags) {
        if ((flags & FLAG_CODEC_AV1) != 0) return CODEC_AV1;
        if ((flags & FLAG_CODEC_HEVC) != 0) return CODEC_HEVC;
        return CODEC_H264;
    }

    public static int applyDscpTrafficClass(DatagramSocket sock) {
        if (sock == null) return 0;
        // Use WMM AC_BE (0x00) instead of AC_VO (0xB8 EF) so bulk UDP traffic does not
        // starve TCP :5555 ADB control, keepalives, or reconnect handshakes on shared Wi-Fi.
        try {
            sock.setTrafficClass(DSCP_BEST_EFFORT);
            return DSCP_BEST_EFFORT;
        } catch (Throwable ignored) {
            return 0;
        }
    }

    public static UdpVideoReceiver forMulticast(
            String groupIp,
            int port,
            NetworkSocketBinder binder,
            Listener listener
    ) throws IOException {
        String grp = (groupIp != null && !groupIp.trim().isEmpty()) ? groupIp.trim() : DEFAULT_MULTICAST_GROUP;
        int p = (port > 0 && port <= 65535) ? port : DEFAULT_MULTICAST_VIDEO_PORT;
        InetAddress groupAddr = InetAddress.getByName(grp);
        MulticastSocket ms = new MulticastSocket((SocketAddress) null);
        try {
            ms.setReuseAddress(true);
            ms.bind(new InetSocketAddress(p));
            if (binder != null) {
                binder.bindDatagramSocket(ms);
            }
            ms.setReceiveBufferSize(4 * 1024 * 1024);
            ms.setSoTimeout(RECV_SO_TIMEOUT_MS);
            int dscp = applyDscpTrafficClass(ms);
            NetworkInterface ni = findMulticastInterface();
            if (ni != null) {
                try {
                    ms.setNetworkInterface(ni);
                } catch (Throwable ignored) {}
                try {
                    ms.joinGroup(new InetSocketAddress(groupAddr, p), ni);
                } catch (Throwable fallbackErr) {
                    ms.joinGroup(groupAddr);
                }
            } else {
                ms.joinGroup(groupAddr);
            }
            return new UdpVideoReceiver(ms, listener, dscp);
        } catch (IOException | RuntimeException e) {
            try {
                ms.close();
            } catch (Throwable ignored) {}
            throw e;
        }
    }

    @SuppressWarnings("deprecation")
    public static NetworkInterface findMulticastInterface() {
        try {
            NetworkInterface wlan0 = NetworkInterface.getByName("wlan0");
            if (wlan0 != null && wlan0.isUp() && !wlan0.isLoopback() && wlan0.supportsMulticast()) {
                return wlan0;
            }
            NetworkInterface preferred = null;
            NetworkInterface fallback = null;
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface ni = ifaces.nextElement();
                if (!ni.isUp() || ni.isLoopback() || !ni.supportsMulticast()) continue;
                String name = ni.getName();
                if (name != null && (name.startsWith("tun") || name.startsWith("tap")
                        || name.startsWith("ppp") || name.startsWith("rmnet")
                        || name.startsWith("utun") || name.startsWith("v4")
                        || name.startsWith("clat") || name.startsWith("awdl")
                        || name.startsWith("llw"))) {
                    continue;
                }
                boolean hasSiteLocalV4 = false;
                boolean hasAnyV4 = false;
                Enumeration<InetAddress> addrs = ni.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress a = addrs.nextElement();
                    if (a instanceof Inet4Address && !a.isLoopbackAddress()) {
                        hasAnyV4 = true;
                        if (a.isSiteLocalAddress()) {
                            hasSiteLocalV4 = true;
                        }
                    }
                }
                if (!hasAnyV4) continue;
                if (hasSiteLocalV4 && name != null && (name.startsWith("wlan") || name.startsWith("en"))) {
                    return ni;
                }
                if (hasSiteLocalV4 && preferred == null) {
                    preferred = ni;
                }
                if (fallback == null) {
                    fallback = ni;
                }
            }
            if (preferred != null) return preferred;
            if (fallback != null) return fallback;
        } catch (Throwable ignored) {}
        return null;
    }

    public void start() {
        if (socket == null || !running.compareAndSet(false, true)) return;
        long now = System.nanoTime();
        lastStatsNs = now;
        lastStatusReportNs = now;
        rxThread = new Thread(this::receiveLoop, "udp-rx");
        rxThread.setPriority(Thread.MAX_PRIORITY);
        rxThread.setDaemon(true);
        rxThread.start();
    }

    public void stop() {
        running.set(false);
        if (socket != null) {
            socket.close();
        }
    }

    public void invalidateSync() {
        syncedFirstIDR = false;
    }

    public long getCorruptGapsPrevented() {
        return corruptGapsPrevented;
    }

    public long getDeliveredTotal() {
        return deliveredTotal;
    }

    public long getFecTotal() {
        return fecTotal;
    }

    public long getRsFecRecoveredTotal() {
        return rsFecRecoveredTotal;
    }

    public int getLastCodecId() {
        return lastCodecId;
    }

    public int getAppliedDscpTrafficClass() {
        return appliedDscpTrafficClass;
    }

    public long getNackRecoveredTotal() {
        return nackRecoveredTotal;
    }

    public long getNackSentTotal() {
        return nackSentTotal;
    }

    public double getEwmaJitterMs() {
        return ewmaJitterMs;
    }

    public void feedRawPacketForTest(byte[] packet, long nowNs) {
        processDatagram(packet, packet != null ? packet.length : 0, nowNs, false);
        pruneStaleBuckets(nowNs);
        emitStatusReportIfDue(nowNs);
        emitTelemetryIfDue(nowNs);
    }

    private void processDatagram(byte[] buf, int n, long nowNs, boolean countBytes) {
        if (buf != null && n > HEADER_SIZE && readIntBE(buf, 0) == MAGIC_VIDEO) {
            long frameSeq = readIntBE(buf, 4) & 0xFFFFFFFFL;
            int fragIdx = readUShortBE(buf, 8);
            int dataCount = readUShortBE(buf, 10);
            int flags = buf[12] & 0xFF;
            int fecCount = Math.max(1, Math.min(4, (buf[13] >>> 4) & 0x0F));
            int payloadLen = readUShortBE(buf, 14);
            int vidW = readUShortBE(buf, 16);
            int vidH = readUShortBE(buf, 18);

            if (countBytes) {
                bytesInWindow += n;
            }
            handlePacket(
                    frameSeq, fragIdx, dataCount, fecCount, flags, payloadLen,
                    vidW, vidH, buf, n, nowNs
            );
        }
    }

    private void receiveLoop() {
        byte[] buf = new byte[2048];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);

        while (running.get()) {
            try {
                pkt.setLength(buf.length);
                socket.receive(pkt);
                long nowNs = System.nanoTime();
                processDatagram(buf, pkt.getLength(), nowNs, true);

                // Burst drain up to 31 more queued datagrams (32 per wake)
                int drained = 1;
                try {
                    socket.setSoTimeout(1);
                    while (drained < MAX_BURST_DRAIN && running.get()) {
                        pkt.setLength(buf.length);
                        socket.receive(pkt);
                        nowNs = System.nanoTime();
                        processDatagram(buf, pkt.getLength(), nowNs, true);
                        drained++;
                    }
                } catch (SocketTimeoutException burstDone) {
                    nowNs = System.nanoTime();
                } finally {
                    if (running.get()) {
                        try {
                            socket.setSoTimeout(RECV_SO_TIMEOUT_MS);
                        } catch (IOException ignored) {}
                    }
                }

                pruneStaleBuckets(nowNs);
                emitStatusReportIfDue(nowNs);
                emitTelemetryIfDue(nowNs);
            } catch (SocketTimeoutException timeout) {
                long nowNs = System.nanoTime();
                pruneStaleBuckets(nowNs);
                emitStatusReportIfDue(nowNs);
                emitTelemetryIfDue(nowNs);
            } catch (IOException io) {
                if (!running.get()) break;
            }
        }
    }

    private void handlePacket(
            long frameSeq,
            int fragIdx,
            int dataCount,
            int fecCount,
            int flags,
            int payloadLen,
            int vidW,
            int vidH,
            byte[] packetBuf,
            int packetLen,
            long nowNs
    ) {
        if (lastDeliveredSeq != 0L && frameSeq <= lastDeliveredSeq) {
            return;
        }
        VideoReassemblySlot slot = slots[(int) (frameSeq & RING_MASK)];
        if (slot.state == VideoReassemblySlot.STATE_READY_WAITING_ORDER && slot.frameSeq == frameSeq) {
            return;
        }
        if (!syncedFirstIDR && (flags & FLAG_KEYFRAME) == 0 && (flags & FLAG_CONFIG) == 0) {
            requestIDRLimited(nowNs);
            return;
        }
        if (dataCount <= 0 || dataCount > 1024) {
            return;
        }

        if (slot.state == VideoReassemblySlot.STATE_EMPTY) {
            recordFrameArrivalJitter(nowNs);
            slot.begin(frameSeq, dataCount, fecCount, flags & FRAME_FLAGS_MASK, vidW, vidH, nowNs);
        } else if (slot.frameSeq != frameSeq) {
            if (frameSeq < slot.frameSeq) {
                return;
            }
            if ((flags & FLAG_KEYFRAME) != 0) {
                droppedTotal++;
                droppedInStatusWindow++;
                recordFrameArrivalJitter(nowNs);
                slot.begin(frameSeq, dataCount, fecCount, flags & FRAME_FLAGS_MASK, vidW, vidH, nowNs);
            } else {
                triggerGapRecovery(nowNs, true);
                return;
            }
        } else {
            slot.flags |= (flags & FRAME_FLAGS_MASK);
            if (vidW > 0 && vidH > 0) {
                slot.videoWidth = vidW;
                slot.videoHeight = vidH;
            }
        }

        int bodyAvailable = packetLen - HEADER_SIZE;
        if ((flags & FLAG_FEC) != 0) {
            int groupIdx = fragIdx - dataCount;
            int takeLen = ((flags & FLAG_RS_FEC) != 0 && payloadLen >= 2 && payloadLen <= bodyAvailable)
                    ? Math.min(payloadLen, VideoReassemblySlot.MAX_RS_FEC_PAYLOAD)
                    : Math.min(bodyAvailable, VideoReassemblySlot.MAX_RS_FEC_PAYLOAD);
            if (groupIdx >= 0 && groupIdx < slot.fecCount && takeLen > 0) {
                slot.storeFecChunk(groupIdx, payloadLen, packetBuf, HEADER_SIZE, takeLen);
            }
        } else if (fragIdx >= 0 && fragIdx < dataCount) {
            int takeLen = Math.min(payloadLen, bodyAvailable);
            if (takeLen > 0) {
                boolean newlyStored = slot.storeDataChunk(fragIdx, packetBuf, HEADER_SIZE, takeLen);
                if (newlyStored && (flags & FLAG_RETRANSMIT) != 0) {
                    slot.retransmitRecovered = true;
                }
            }
        }

        if (slot.tryCompleteInPlace()) {
            if (slot.wasLastFecRecovered()) {
                fecTotal++;
                fecInStatusWindow++;
                if (slot.wasLastRsFecRecovered()) {
                    rsFecRecoveredTotal++;
                }
            }
            if (slot.retransmitRecovered) {
                nackRecoveredTotal++;
            }

            boolean isConfig = (slot.flags & FLAG_CONFIG) != 0;
            boolean isKey = (slot.flags & FLAG_KEYFRAME) != 0;
            int codecId = codecIdFromFlags(slot.flags);
            boolean isCameraStream = (slot.flags & FLAG_CAMERA_STREAM) != 0;
            boolean isStrictlyNext = (lastDeliveredSeq == 0L) || (frameSeq == lastDeliveredSeq + 1L);

            if (isKey || isStrictlyNext) {
                int totalLen = slot.copyAssembledBytes(frameScratchRef);
                int frameW = slot.videoWidth;
                int frameH = slot.videoHeight;
                slot.reset();

                if (isKey) {
                    int clearedOlder = 0;
                    for (VideoReassemblySlot s : slots) {
                        if (s.state != VideoReassemblySlot.STATE_EMPTY && s.frameSeq < frameSeq) {
                            s.reset();
                            clearedOlder++;
                        }
                    }
                    if (clearedOlder > 0) {
                        droppedTotal += clearedOlder;
                        droppedInStatusWindow += clearedOlder;
                    }
                }

                deliverAssembledFrame(totalLen, frameW, frameH, isConfig, isKey, codecId, isCameraStream, nowNs);
                lastDeliveredSeq = frameSeq;
                drainConsecutiveReadyFrames(nowNs);
            } else {
                if (!syncedFirstIDR) {
                    slot.reset();
                    requestIDRLimited(nowNs);
                } else {
                    slot.state = VideoReassemblySlot.STATE_READY_WAITING_ORDER;
                    slot.createdAtNs = nowNs;
                }
            }
        } else {
            boolean fecOrTailIncomplete = ((flags & FLAG_FEC) != 0) || (fragIdx + 1 == dataCount);
            maybeEmitIdrNack(slot, nowNs, fecOrTailIncomplete);
        }
    }

    private void recordFrameArrivalJitter(long nowNs) {
        if (lastFrameArrivalNs > 0L && nowNs >= lastFrameArrivalNs) {
            double dtMs = (nowNs - lastFrameArrivalNs) / 1_000_000.0;
            if (lastFrameDeltaMs > 0.0 && dtMs < 150.0) {
                double diff = Math.abs(dtMs - lastFrameDeltaMs);
                ewmaJitterMs = ewmaJitterMs + (diff - ewmaJitterMs) / 16.0;
            }
            lastFrameDeltaMs = dtMs;
        } else if (nowNs < lastFrameArrivalNs) {
            lastFrameDeltaMs = 0.0;
        }
        lastFrameArrivalNs = nowNs;
    }

    private void maybeEmitIdrNack(VideoReassemblySlot slot, long nowNs, boolean fecOrTailIncomplete) {
        if (slot.state != VideoReassemblySlot.STATE_ASSEMBLING) return;
        if ((slot.flags & FLAG_KEYFRAME) == 0) return;
        if (slot.nackRetries >= IDR_NACK_MAX_RETRIES) return;

        int missing = slot.dataCount - slot.dataReceivedCount;
        if (missing <= 0 || missing > 32) return;

        long ageNs = nowNs - slot.createdAtNs;
        if (ageNs < IDR_NACK_MIN_AGE_NS && !fecOrTailIncomplete) return;

        if (slot.lastNackNs != 0L && (nowNs - slot.lastNackNs) < IDR_NACK_COOLDOWN_NS) {
            return;
        }

        int baseFragIdx = -1;
        int mask32 = 0;
        for (int idx = 0; idx < slot.dataCount; idx++) {
            if (slot.chunkPresent[idx] == 0) {
                if (baseFragIdx < 0) {
                    baseFragIdx = idx;
                }
                int bit = idx - baseFragIdx;
                if (bit >= 0 && bit < 32) {
                    mask32 |= (1 << bit);
                }
            }
        }
        if (baseFragIdx < 0 || mask32 == 0) return;

        slot.lastNackNs = nowNs;
        slot.nackRetries++;
        nackSentTotal++;
        nackSentInStatusWindow++;
        if (listener != null) {
            listener.onNackIDR(slot.frameSeq, baseFragIdx, mask32);
        }
    }

    private void deliverAssembledFrame(
            int totalLen,
            int vidW,
            int vidH,
            boolean isConfig,
            boolean isKey,
            int codecId,
            boolean isCameraStream,
            long nowNs
    ) {
        if (totalLen <= 0) return;
        if (vidW > 0 && vidH > 0) {
            lastVidW = vidW;
            lastVidH = vidH;
        }
        lastCodecId = codecId;
        if (isKey) {
            syncedFirstIDR = true;
        } else if (!isConfig && !syncedFirstIDR) {
            requestIDRLimited(nowNs);
            return;
        }

        if (!isConfig) {
            framesInWindow++;
            deliveredTotal++;
            deliveredInStatusWindow++;
        }
        if (listener != null) {
            listener.onVideoFrame(frameScratchRef[0], totalLen, vidW, vidH, isConfig, isKey, codecId, isCameraStream);
        }
    }

    private void drainConsecutiveReadyFrames(long nowNs) {
        while (true) {
            long nextSeq = lastDeliveredSeq + 1L;
            VideoReassemblySlot nextSlot = slots[(int) (nextSeq & RING_MASK)];
            if (nextSlot.state != VideoReassemblySlot.STATE_READY_WAITING_ORDER || nextSlot.frameSeq != nextSeq) {
                break;
            }
            int totalLen = nextSlot.copyAssembledBytes(frameScratchRef);
            boolean isConfig = (nextSlot.flags & FLAG_CONFIG) != 0;
            boolean isKey = (nextSlot.flags & FLAG_KEYFRAME) != 0;
            int codecId = codecIdFromFlags(nextSlot.flags);
            boolean isCameraStream = (nextSlot.flags & FLAG_CAMERA_STREAM) != 0;
            int frameW = nextSlot.videoWidth;
            int frameH = nextSlot.videoHeight;
            nextSlot.reset();
            deliverAssembledFrame(totalLen, frameW, frameH, isConfig, isKey, codecId, isCameraStream, nowNs);
            lastDeliveredSeq = nextSeq;
        }
    }

    private void triggerGapRecovery(long nowNs, boolean preserveFreshIDRs) {
        int clearedCount = 0;
        for (VideoReassemblySlot s : slots) {
            if (s.state == VideoReassemblySlot.STATE_EMPTY) continue;
            boolean isStale = (nowNs - s.createdAtNs) > STALE_CUTOFF_NS;
            if (s.state == VideoReassemblySlot.STATE_READY_WAITING_ORDER
                    || isStale
                    || !preserveFreshIDRs
                    || (s.flags & FLAG_KEYFRAME) == 0) {
                s.reset();
                clearedCount++;
            }
        }
        int dropDelta = Math.max(1, clearedCount);
        droppedTotal += dropDelta;
        droppedInStatusWindow += dropDelta;
        corruptGapsPrevented++;
        syncedFirstIDR = false;
        requestIDRLimited(nowNs);
    }

    private void pruneStaleBuckets(long nowNs) {
        boolean hasStale = false;
        int readyCount = 0;
        for (VideoReassemblySlot s : slots) {
            if (s.state == VideoReassemblySlot.STATE_EMPTY) continue;
            long ageNs = nowNs - s.createdAtNs;
            if (s.state == VideoReassemblySlot.STATE_ASSEMBLING
                    && (s.flags & FLAG_KEYFRAME) != 0
                    && ageNs <= STALE_CUTOFF_NS) {
                maybeEmitIdrNack(s, nowNs, false);
            }
            if (ageNs > STALE_CUTOFF_NS) {
                hasStale = true;
            }
            if (s.state == VideoReassemblySlot.STATE_READY_WAITING_ORDER) {
                readyCount++;
            }
        }
        if (!hasStale && readyCount <= 8) return;
        triggerGapRecovery(nowNs, true);
    }

    private void requestIDRLimited(long nowNs) {
        if (lastPLIRequestNs == 0L || nowNs < lastPLIRequestNs || (nowNs - lastPLIRequestNs) > IDR_COOLDOWN_NS) {
            lastPLIRequestNs = nowNs;
            if (listener != null) {
                listener.onRequestIDR();
            }
        }
    }

    private void emitStatusReportIfDue(long nowNs) {
        if (lastStatusReportNs == 0L || nowNs < lastStatusReportNs) {
            lastStatusReportNs = nowNs;
            return;
        }
        long elapsed = nowNs - lastStatusReportNs;
        if (elapsed < STATUS_REPORT_INTERVAL_NS) return;
        lastStatusReportNs = nowNs;

        long denom = deliveredInStatusWindow + droppedInStatusWindow;
        int lossPermille = denom > 0L ? (int) Math.min(1000L, (droppedInStatusWindow * 1000L) / denom) : 0;
        int fecPermille = denom > 0L ? (int) Math.min(1000L, (fecInStatusWindow * 1000L) / denom) : 0;
        int jitterMs = (int) Math.max(0L, Math.min(65535L, Math.round(ewmaJitterMs)));
        int nackDelta = (int) Math.min(65535L, nackSentInStatusWindow);

        lastLossPermille = lossPermille;
        lastFecPermille = fecPermille;

        deliveredInStatusWindow = 0L;
        droppedInStatusWindow = 0L;
        fecInStatusWindow = 0L;
        nackSentInStatusWindow = 0L;

        if (listener != null) {
            listener.onStatusReport(lossPermille, fecPermille, jitterMs, nackDelta);
        }
    }

    private void emitTelemetryIfDue(long nowNs) {
        if (lastStatsNs == 0L || nowNs < lastStatsNs) {
            lastStatsNs = nowNs;
            return;
        }
        long elapsed = nowNs - lastStatsNs;
        if (elapsed < 1_000_000_000L) return;
        double secs = elapsed / 1_000_000_000.0;
        int fps = (int) Math.round(framesInWindow / secs);
        double mbps = (bytesInWindow * 8.0) / (secs * 1_000_000.0);
        framesInWindow = 0;
        bytesInWindow = 0L;
        lastStatsNs = nowNs;

        if (listener != null) {
            listener.onTelemetry(new Telemetry(
                    fps, mbps, fecTotal, droppedTotal, corruptGapsPrevented, deliveredTotal, lastVidW, lastVidH,
                    nackRecoveredTotal, nackSentTotal, ewmaJitterMs, lastLossPermille, lastFecPermille,
                    rsFecRecoveredTotal, lastCodecId
            ));
        }
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }

    private static int readUShortBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 8) | (b[off + 1] & 0xFF);
    }
}
