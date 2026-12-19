package local.mike.pixel3controller.core;

import java.io.IOException;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure-Java reader for Server.java `local 0` single-TCP video streams (`localabstract:<sock>_vid`).
 *
 * Frame framing (18-byte BE header per frame, matching Server.java runNetSenderLoop):
 *   [0..4]   MAGIC_UDPV = 0x55445056
 *   [4..8]   seq (int32 BE)
 *   [8]      flags (bit 0 CONFIG, bit 1 KEYFRAME, bit 4 HEVC, bit 5 AV1, bit 7 CAMERA)
 *   [9]      rotation & 0x0F
 *   [10..12] vidW (uint16 BE)
 *   [12..14] vidH (uint16 BE)
 *   [14..18] totalLen (int32 BE)
 *   followed by payload[totalLen].
 *
 * No android.* imports allowed in core/.
 */
public final class StreamVideoReader {
    public static final int VIDEO_STREAM_MAGIC = 0x55445056; // "UDPV"
    public static final int HEADER_SIZE = 18;
    public static final int MAX_FRAME_BYTES = 16 * 1024 * 1024;

    private final AdbTcpClient.AdbStream stream;
    private final UdpVideoReceiver.Listener listener;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private Thread rxThread;

    public StreamVideoReader(AdbTcpClient.AdbStream stream, UdpVideoReceiver.Listener listener) {
        if (stream == null) {
            throw new IllegalArgumentException("stream must not be null");
        }
        this.stream = stream;
        this.listener = listener;
    }

    public void start() {
        if (!running.compareAndSet(false, true)) {
            return;
        }
        Thread t = new Thread(this::readLoop, "stream-vid-rx");
        t.setPriority(Thread.MAX_PRIORITY);
        t.setDaemon(true);
        rxThread = t;
        t.start();
    }

    public void stop() {
        running.set(false);
        stream.close();
    }

    private void readLoop() {
        byte[] hdr = new byte[HEADER_SIZE];
        byte[] payload = new byte[256 * 1024];

        long windowStartNs = System.nanoTime();
        int framesInWindow = 0;
        long bytesInWindow = 0L;
        long deliveredTotal = 0L;
        long droppedTotal = 0L;
        boolean awaitingKeyAfterDrop = false;
        int lastW = 0;
        int lastH = 0;
        int lastCodec = UdpVideoReceiver.CODEC_H264;

        try {
            while (running.get()) {
                stream.readFully(hdr, 0, HEADER_SIZE);
                int magic = readIntBE(hdr, 0);
                if (magic != VIDEO_STREAM_MAGIC) {
                    throw new IOException("Invalid UDPV stream magic: 0x" + Integer.toHexString(magic));
                }
                int flags = hdr[8] & 0xFF;
                int vidW = ((hdr[10] & 0xFF) << 8) | (hdr[11] & 0xFF);
                int vidH = ((hdr[12] & 0xFF) << 8) | (hdr[13] & 0xFF);
                int totalLen = readIntBE(hdr, 14);
                if (totalLen <= 0 || totalLen > MAX_FRAME_BYTES) {
                    throw new IOException("Invalid UDPV frame length: " + totalLen);
                }
                if (totalLen > payload.length) {
                    payload = new byte[Math.min(MAX_FRAME_BYTES, Math.max(totalLen, payload.length * 2))];
                }
                stream.readFully(payload, 0, totalLen);

                boolean isConfig = (flags & UdpVideoReceiver.FLAG_CONFIG) != 0;
                boolean isKey = (flags & UdpVideoReceiver.FLAG_KEYFRAME) != 0;
                boolean isCamera = (flags & UdpVideoReceiver.FLAG_CAMERA_STREAM) != 0;
                int codecId;
                if ((flags & UdpVideoReceiver.FLAG_CODEC_AV1) != 0) {
                    codecId = UdpVideoReceiver.CODEC_AV1;
                } else if ((flags & UdpVideoReceiver.FLAG_CODEC_HEVC) != 0) {
                    codecId = UdpVideoReceiver.CODEC_HEVC;
                } else {
                    codecId = UdpVideoReceiver.CODEC_H264;
                }

                if (vidW > 0) lastW = vidW;
                if (vidH > 0) lastH = vidH;
                lastCodec = codecId;

                bytesInWindow += HEADER_SIZE + totalLen;

                boolean skipStaleP = !isConfig && !isKey
                        && (awaitingKeyAfterDrop || stream.queuedPackets() >= 12);
                if (skipStaleP) {
                    awaitingKeyAfterDrop = true;
                    droppedTotal++;
                } else {
                    if (isKey) {
                        awaitingKeyAfterDrop = false;
                    }
                    if (listener != null) {
                        listener.onVideoFrame(payload, totalLen, vidW, vidH, isConfig, isKey, codecId, isCamera);
                    }
                    if (!isConfig) {
                        framesInWindow++;
                        deliveredTotal++;
                    }
                }

                long nowNs = System.nanoTime();
                long elapsedNs = nowNs - windowStartNs;
                if (elapsedNs >= 1_000_000_000L) {
                    double sec = elapsedNs / 1_000_000_000.0;
                    int fps = (int) Math.round(framesInWindow / sec);
                    double mbps = (bytesInWindow * 8.0) / (sec * 1_000_000.0);
                    if (listener != null) {
                        listener.onTelemetry(new UdpVideoReceiver.Telemetry(
                                fps,
                                mbps,
                                droppedTotal,
                                0L,
                                0L,
                                deliveredTotal,
                                lastW,
                                lastH,
                                0L,
                                0L,
                                0.0,
                                0,
                                0,
                                0L,
                                lastCodec
                        ));
                    }
                    windowStartNs = nowNs;
                    framesInWindow = 0;
                    bytesInWindow = 0L;
                }
            }
        } catch (IOException ignored) {
            // Stream ended or closed; ControlClient / shell watcher handles reconnect.
        } finally {
            running.set(false);
        }
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }
}
