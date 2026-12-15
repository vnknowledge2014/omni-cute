package local.mike.pixel3controller.core;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.SocketTimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Zero-alloc 16-slot UDP video receiver & zero-corruption H.264 sequence gate
 * ported directly from Mac UDPMirrorWindow v3.7.
 */
public final class UdpVideoReceiver {
    public static final int MAGIC_VIDEO = 0x5544504D; // "UDPM"
    public static final int HEADER_SIZE = 20;
    public static final int FLAG_CONFIG = 0x01;
    public static final int FLAG_KEYFRAME = 0x02;
    public static final int FLAG_FEC = 0x04;

    private static final int RING_SIZE = 16;
    private static final int RING_MASK = 15;
    private static final long STALE_CUTOFF_NS = 100_000_000L; // 100ms
    private static final long IDR_COOLDOWN_NS = 250_000_000L; // 250ms

    public static final class Telemetry {
        public final int fps;
        public final double mbps;
        public final long fecRecovered;
        public final long droppedFrames;
        public final long corruptGaps;
        public final long deliveredFrames;
        public final int videoWidth;
        public final int videoHeight;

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
            this.fps = fps;
            this.mbps = mbps;
            this.fecRecovered = fecRecovered;
            this.droppedFrames = droppedFrames;
            this.corruptGaps = corruptGaps;
            this.deliveredFrames = deliveredFrames;
            this.videoWidth = videoWidth;
            this.videoHeight = videoHeight;
        }
    }

    public interface Listener {
        void onAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfig, boolean isKey);
        void onRequestIDR();
        void onTelemetry(Telemetry telemetry);
    }

    private final DatagramSocket socket;
    public final int localPort;
    private final Listener listener;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private volatile boolean syncedFirstIDR = false;

    private final VideoReassemblySlot[] slots = new VideoReassemblySlot[RING_SIZE];
    private final byte[][] frameScratchRef = new byte[][]{new byte[256 * 1024]};

    private long lastDeliveredSeq = 0L;
    private long lastPLIRequestNs = 0L;

    // Telemetry
    private int framesInWindow = 0;
    private long bytesInWindow = 0L;
    private long deliveredTotal = 0L;
    private long fecTotal = 0L;
    private long droppedTotal = 0L;
    private long corruptGapsPrevented = 0L;
    private long lastStatsNs = System.nanoTime();
    private int lastVidW = 0;
    private int lastVidH = 0;
    private Thread rxThread;

    public UdpVideoReceiver(boolean bindSocket, Listener listener) throws IOException {
        this(bindSocket, listener, null);
    }

    public UdpVideoReceiver(boolean bindSocket, Listener listener, NetworkSocketBinder binder) throws IOException {
        this.listener = listener;
        for (int i = 0; i < RING_SIZE; i++) {
            slots[i] = new VideoReassemblySlot();
        }
        if (bindSocket) {
            DatagramSocket sock = new DatagramSocket(0);
            if (binder != null) {
                binder.bindDatagramSocket(sock);
            }
            sock.setReceiveBufferSize(4 * 1024 * 1024);
            sock.setSoTimeout(15);
            this.socket = sock;
            this.localPort = sock.getLocalPort();
        } else {
            this.socket = null;
            this.localPort = 0;
        }
    }

    public void start() {
        if (socket == null || !running.compareAndSet(false, true)) return;
        lastStatsNs = System.nanoTime();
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

    public void feedRawPacketForTest(byte[] packet, long nowNs) {
        if (packet != null && packet.length > HEADER_SIZE) {
            int magic = readIntBE(packet, 0);
            if (magic == MAGIC_VIDEO) {
                long frameSeq = readIntBE(packet, 4) & 0xFFFFFFFFL;
                int fragIdx = readUShortBE(packet, 8);
                int dataCount = readUShortBE(packet, 10);
                int flags = packet[12] & 0xFF;
                int fecCount = Math.max(1, Math.min(4, (packet[13] >>> 4) & 0x0F));
                int payloadLen = readUShortBE(packet, 14);
                int vidW = readUShortBE(packet, 16);
                int vidH = readUShortBE(packet, 18);

                handlePacket(
                        frameSeq, fragIdx, dataCount, fecCount, flags, payloadLen,
                        vidW, vidH, packet, packet.length, nowNs
                );
            }
        }
        pruneStaleBuckets(nowNs);
    }

    private void receiveLoop() {
        byte[] buf = new byte[2048];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);

        while (running.get()) {
            try {
                pkt.setLength(buf.length);
                socket.receive(pkt);
                int n = pkt.getLength();
                long nowNs = System.nanoTime();

                if (n > HEADER_SIZE && readIntBE(buf, 0) == MAGIC_VIDEO) {
                    long frameSeq = readIntBE(buf, 4) & 0xFFFFFFFFL;
                    int fragIdx = readUShortBE(buf, 8);
                    int dataCount = readUShortBE(buf, 10);
                    int flags = buf[12] & 0xFF;
                    int fecCount = Math.max(1, Math.min(4, (buf[13] >>> 4) & 0x0F));
                    int payloadLen = readUShortBE(buf, 14);
                    int vidW = readUShortBE(buf, 16);
                    int vidH = readUShortBE(buf, 18);

                    bytesInWindow += n;
                    handlePacket(
                            frameSeq, fragIdx, dataCount, fecCount, flags, payloadLen,
                            vidW, vidH, buf, n, nowNs
                    );
                }

                pruneStaleBuckets(nowNs);
                emitTelemetryIfDue(nowNs);
            } catch (SocketTimeoutException timeout) {
                long nowNs = System.nanoTime();
                pruneStaleBuckets(nowNs);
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
            slot.begin(frameSeq, dataCount, fecCount, flags & (FLAG_CONFIG | FLAG_KEYFRAME), vidW, vidH, nowNs);
        } else if (slot.frameSeq != frameSeq) {
            if (frameSeq < slot.frameSeq) {
                return;
            }
            if ((flags & FLAG_KEYFRAME) != 0) {
                droppedTotal++;
                slot.begin(frameSeq, dataCount, fecCount, flags & (FLAG_CONFIG | FLAG_KEYFRAME), vidW, vidH, nowNs);
            } else {
                triggerGapRecovery(nowNs, true);
                return;
            }
        } else {
            slot.flags |= (flags & (FLAG_CONFIG | FLAG_KEYFRAME));
            if (vidW > 0 && vidH > 0) {
                slot.videoWidth = vidW;
                slot.videoHeight = vidH;
            }
        }

        int bodyAvailable = packetLen - HEADER_SIZE;
        if ((flags & FLAG_FEC) != 0) {
            int groupIdx = fragIdx - dataCount;
            if (groupIdx >= 0 && groupIdx < slot.fecCount && bodyAvailable > 0) {
                slot.storeFecChunk(groupIdx, payloadLen, packetBuf, HEADER_SIZE, Math.min(bodyAvailable, VideoReassemblySlot.MAX_CHUNK_SIZE));
            }
        } else if (fragIdx >= 0 && fragIdx < dataCount) {
            int takeLen = Math.min(payloadLen, bodyAvailable);
            if (takeLen > 0) {
                slot.storeDataChunk(fragIdx, packetBuf, HEADER_SIZE, takeLen);
            }
        }

        if (slot.tryCompleteInPlace()) {
            if (slot.wasLastFecRecovered()) {
                fecTotal++;
            }

            boolean isConfig = (slot.flags & FLAG_CONFIG) != 0;
            boolean isKey = (slot.flags & FLAG_KEYFRAME) != 0;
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
                    }
                }

                deliverAssembledFrame(totalLen, frameW, frameH, isConfig, isKey, nowNs);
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
        }
    }

    private void deliverAssembledFrame(
            int totalLen,
            int vidW,
            int vidH,
            boolean isConfig,
            boolean isKey,
            long nowNs
    ) {
        if (totalLen <= 0) return;
        if (vidW > 0 && vidH > 0) {
            lastVidW = vidW;
            lastVidH = vidH;
        }
        if (isKey) {
            syncedFirstIDR = true;
        } else if (!isConfig && !syncedFirstIDR) {
            requestIDRLimited(nowNs);
            return;
        }

        if (!isConfig) {
            framesInWindow++;
            deliveredTotal++;
        }
        if (listener != null) {
            listener.onAnnexBFrame(frameScratchRef[0], totalLen, vidW, vidH, isConfig, isKey);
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
            int frameW = nextSlot.videoWidth;
            int frameH = nextSlot.videoHeight;
            nextSlot.reset();
            deliverAssembledFrame(totalLen, frameW, frameH, isConfig, isKey, nowNs);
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
        droppedTotal += Math.max(1, clearedCount);
        corruptGapsPrevented++;
        syncedFirstIDR = false;
        requestIDRLimited(nowNs);
    }

    private void pruneStaleBuckets(long nowNs) {
        boolean hasStale = false;
        int readyCount = 0;
        for (VideoReassemblySlot s : slots) {
            if (s.state == VideoReassemblySlot.STATE_EMPTY) continue;
            if ((nowNs - s.createdAtNs) > STALE_CUTOFF_NS) {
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
        if ((nowNs - lastPLIRequestNs) > IDR_COOLDOWN_NS) {
            lastPLIRequestNs = nowNs;
            if (listener != null) {
                listener.onRequestIDR();
            }
        }
    }

    private void emitTelemetryIfDue(long nowNs) {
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
                    fps, mbps, fecTotal, droppedTotal, corruptGapsPrevented, deliveredTotal, lastVidW, lastVidH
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
