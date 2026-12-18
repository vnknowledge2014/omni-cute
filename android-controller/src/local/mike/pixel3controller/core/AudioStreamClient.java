package local.mike.pixel3controller.core;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.MulticastSocket;
import java.net.NetworkInterface;
import java.net.SocketAddress;
import java.net.SocketTimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Pure-Java low-latency UDP audio receiver (AUDS) & symmetric uplink sender (AUDU)
 * with IMA-ADPCM 4-bit codec, VPN-bypass socket binding, and 60ms-clamped jitter buffer.
 */
public final class AudioStreamClient {
    public static final int MAGIC_AUDS = 0x41554453; // "AUDS"
    public static final int MAGIC_AUDU = 0x41554455; // "AUDU"
    public static final int HEADER_SIZE = 20;

    public static final int CODEC_PCM16 = 0;
    public static final int CODEC_IMA_ADPCM = 1;

    public static final int STREAM_MEDIA = 0;
    public static final int STREAM_CALL = 1;

    public static final int FLAG_SILENCE = 0x01;
    public static final int FLAG_SOURCE_MUTED = 0x02;

    public static final int JITTER_TARGET_MS = 20;
    public static final int JITTER_MAX_MS = 60;
    public static final int DEFAULT_MULTICAST_AUDIO_PORT = 5601;

    public static final class AudioHeader {
        public final int magic;
        public final long seq;
        public final long ptsMs;
        public final int codec;
        public final int channels;
        public final int sampleRateDiv100;
        public final int sampleRateHz;
        public final int payloadLen;
        public final int streamKind;
        public final int flags;

        public AudioHeader(
                int magic,
                long seq,
                long ptsMs,
                int codec,
                int channels,
                int sampleRateDiv100,
                int payloadLen,
                int streamKind,
                int flags
        ) {
            this.magic = magic;
            this.seq = seq;
            this.ptsMs = ptsMs;
            this.codec = codec;
            this.channels = channels;
            this.sampleRateDiv100 = sampleRateDiv100;
            this.sampleRateHz = sampleRateDiv100 * 100;
            this.payloadLen = payloadLen;
            this.streamKind = streamKind;
            this.flags = flags;
        }
    }

    public interface AudioOutputSink {
        void onFormatChanged(int sampleRateHz, int channels, int streamKind);
        void writePcm16(short[] pcm, int sampleCount, int sampleRateHz, int channels, int streamKind);
        void onIdle();
        void close();
    }

    /**
     * Standard DVI/IMA 4-bit ADPCM decoder/encoder matching local.mike.udpmirror.ImaAdpcm.
     */
    public static final class ImaAdpcmDecoder {
        public static final int[] STEP_TABLE = {
                7, 8, 9, 10, 11, 12, 13, 14, 16, 17,
                19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
                50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
                130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
                337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
                876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
                2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358,
                5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899,
                15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767
        };

        public static final int[] INDEX_TABLE = {
                -1, -1, -1, -1, 2, 4, 6, 8,
                -1, -1, -1, -1, 2, 4, 6, 8
        };

        private ImaAdpcmDecoder() {}

        public static int maxEncodedBytes(int sampleFrames, int channels) {
            if (sampleFrames <= 0) return 0;
            int ch = (channels == 2) ? 2 : 1;
            int hdr = 4 * ch;
            int rem = sampleFrames - 1;
            int body = (ch == 2) ? rem : ((rem + 1) >>> 1);
            return hdr + body;
        }

        private static int initialStepIndex(int sample0, int sample1) {
            int d = Math.abs(sample1 - sample0);
            for (int i = 0; i < 88; i++) {
                if (STEP_TABLE[i] >= d) {
                    return i;
                }
            }
            return 40;
        }

        public static int encodeBlock(short[] pcm, int sampleFrames, int channels, byte[] out, int outOff) {
            if (sampleFrames <= 0 || pcm == null || out == null) return 0;
            int pos = outOff;

            if (channels == 2) {
                int predL = pcm[0];
                int predR = pcm[1];
                int idxL = sampleFrames > 1 ? initialStepIndex(predL, pcm[2]) : 0;
                int idxR = sampleFrames > 1 ? initialStepIndex(predR, pcm[3]) : 0;

                out[pos++] = (byte) (predL & 0xFF);
                out[pos++] = (byte) ((predL >>> 8) & 0xFF);
                out[pos++] = (byte) (idxL & 0xFF);
                out[pos++] = 0;

                out[pos++] = (byte) (predR & 0xFF);
                out[pos++] = (byte) ((predR >>> 8) & 0xFF);
                out[pos++] = (byte) (idxR & 0xFF);
                out[pos++] = 0;

                for (int f = 1; f < sampleFrames; f++) {
                    int base = f * 2;
                    int[] stL = encodeStep(pcm[base], predL, idxL);
                    int nibL = stL[0];
                    predL = stL[1];
                    idxL = stL[2];

                    int[] stR = encodeStep(pcm[base + 1], predR, idxR);
                    int nibR = stR[0];
                    predR = stR[1];
                    idxR = stR[2];

                    out[pos++] = (byte) ((nibL & 0x0F) | ((nibR & 0x0F) << 4));
                }
                return pos - outOff;
            }

            int pred = pcm[0];
            int idx = sampleFrames > 1 ? initialStepIndex(pred, pcm[1]) : 0;
            out[pos++] = (byte) (pred & 0xFF);
            out[pos++] = (byte) ((pred >>> 8) & 0xFF);
            out[pos++] = (byte) (idx & 0xFF);
            out[pos++] = 0;

            int pendingNib = -1;
            for (int f = 1; f < sampleFrames; f++) {
                int[] st = encodeStep(pcm[f], pred, idx);
                int nib = st[0];
                pred = st[1];
                idx = st[2];

                if (pendingNib < 0) {
                    pendingNib = nib & 0x0F;
                } else {
                    out[pos++] = (byte) (pendingNib | ((nib & 0x0F) << 4));
                    pendingNib = -1;
                }
            }
            if (pendingNib >= 0) {
                out[pos++] = (byte) pendingNib;
            }
            return pos - outOff;
        }

        private static int[] encodeStep(int sample, int pred, int idx) {
            int step = STEP_TABLE[idx];
            int diff = sample - pred;
            int nib = 0;
            if (diff < 0) {
                nib = 8;
                diff = -diff;
            }
            int delta = step >> 3;
            if (diff >= step) {
                nib |= 4;
                diff -= step;
                delta += step;
            }
            if (diff >= (step >> 1)) {
                nib |= 2;
                diff -= (step >> 1);
                delta += (step >> 1);
            }
            if (diff >= (step >> 2)) {
                nib |= 1;
                delta += (step >> 2);
            }
            if ((nib & 8) != 0) pred -= delta;
            else pred += delta;
            pred = clamp16(pred);
            idx = clampIdx(idx + INDEX_TABLE[nib]);
            return new int[]{nib, pred, idx};
        }

        public static int decodeBlock(byte[] in, int inOff, int inLen, int channels, short[] pcmOut) {
            if (in == null || pcmOut == null || inOff < 0 || inOff + inLen > in.length) return 0;
            int ch = (channels == 2) ? 2 : 1;
            return decodeBlock(in, inOff, inLen, ch, pcmOut, pcmOut.length / ch);
        }

        public static int decodeBlock(byte[] in, int inOff, int inLen, int channels, short[] pcmOut, int maxFrames) {
            if (in == null || pcmOut == null || maxFrames <= 0 || inOff < 0 || inOff + inLen > in.length) {
                return 0;
            }
            int ch = (channels == 2) ? 2 : 1;
            int frameCap = Math.min(maxFrames, pcmOut.length / ch);
            int hdr = 4 * ch;
            if (inLen < hdr || frameCap <= 0) return 0;

            if (ch == 2) {
                int predL = (short) ((in[inOff] & 0xFF) | ((in[inOff + 1] & 0xFF) << 8));
                int idxL = clampIdx(in[inOff + 2] & 0xFF);
                int predR = (short) ((in[inOff + 4] & 0xFF) | ((in[inOff + 5] & 0xFF) << 8));
                int idxR = clampIdx(in[inOff + 6] & 0xFF);

                pcmOut[0] = (short) predL;
                pcmOut[1] = (short) predR;
                int frames = 1;
                int bodyBytes = inLen - hdr;
                for (int i = 0; i < bodyBytes && frames < frameCap; i++) {
                    int packed = in[inOff + hdr + i] & 0xFF;
                    int nibL = packed & 0x0F;
                    int nibR = (packed >>> 4) & 0x0F;

                    predL = decodeStep(predL, idxL, nibL);
                    idxL = clampIdx(idxL + INDEX_TABLE[nibL]);
                    predR = decodeStep(predR, idxR, nibR);
                    idxR = clampIdx(idxR + INDEX_TABLE[nibR]);

                    int outIdx = frames * 2;
                    pcmOut[outIdx] = (short) predL;
                    pcmOut[outIdx + 1] = (short) predR;
                    frames++;
                }
                return frames;
            }

            int pred = (short) ((in[inOff] & 0xFF) | ((in[inOff + 1] & 0xFF) << 8));
            int idx = clampIdx(in[inOff + 2] & 0xFF);
            pcmOut[0] = (short) pred;
            int frames = 1;
            int bodyBytes = inLen - hdr;
            for (int i = 0; i < bodyBytes && frames < frameCap; i++) {
                int packed = in[inOff + hdr + i] & 0xFF;
                int nib0 = packed & 0x0F;
                pred = decodeStep(pred, idx, nib0);
                idx = clampIdx(idx + INDEX_TABLE[nib0]);
                pcmOut[frames++] = (short) pred;

                if (frames < frameCap) {
                    int nib1 = (packed >>> 4) & 0x0F;
                    pred = decodeStep(pred, idx, nib1);
                    idx = clampIdx(idx + INDEX_TABLE[nib1]);
                    pcmOut[frames++] = (short) pred;
                }
            }
            return frames;
        }

        private static int decodeStep(int pred, int idx, int nib) {
            int step = STEP_TABLE[idx];
            int delta = step >> 3;
            if ((nib & 4) != 0) delta += step;
            if ((nib & 2) != 0) delta += (step >> 1);
            if ((nib & 1) != 0) delta += (step >> 2);
            if ((nib & 8) != 0) pred -= delta;
            else pred += delta;
            return clamp16(pred);
        }

        private static int clamp16(int v) {
            return v < -32768 ? -32768 : (v > 32767 ? 32767 : v);
        }

        private static int clampIdx(int i) {
            return i < 0 ? 0 : (i > 88 ? 88 : i);
        }
    }

    public static final class AudioFrameSlot {
        public short[] pcm = new short[4096];
        public int sampleCount = 0;
        public int sampleRateHz = 48000;
        public int channels = 2;
        public int streamKind = STREAM_MEDIA;
        public int flags = 0;
        public int durationMs = 0;

        void copyFrom(short[] src, int count, int rateHz, int ch, int kind, int flg) {
            if (pcm.length < count) {
                pcm = new short[Math.max(count, pcm.length * 2)];
            }
            System.arraycopy(src, 0, pcm, 0, count);
            sampleCount = count;
            sampleRateHz = rateHz;
            channels = ch;
            streamKind = kind;
            flags = flg;
            int frames = count / Math.max(1, ch);
            durationMs = Math.max(1, (frames * 1000 + rateHz / 2) / Math.max(1, rateHz));
        }
    }

    /**
     * Thread-safe pre-allocated jitter ring targeting 20ms and clamping >60ms drift cleanly.
     */
    public static final class AudioJitterBuffer {
        private static final int CAP = 32;
        private static final int MASK = CAP - 1;

        private final AudioFrameSlot[] slots = new AudioFrameSlot[CAP];
        private int head = 0;
        private int tail = 0;
        private int queuedMs = 0;
        private boolean primed = false;
        private long droppedDriftFrames = 0L;
        private boolean closed = false;

        public AudioJitterBuffer() {
            for (int i = 0; i < CAP; i++) {
                slots[i] = new AudioFrameSlot();
            }
        }

        public synchronized void push(short[] pcm, int sampleCount, int sampleRateHz, int channels, int streamKind, int flags) {
            if (closed || sampleCount <= 0 || sampleRateHz <= 0) return;

            if (tail - head >= CAP) {
                dropHeadLocked();
                droppedDriftFrames++;
            }

            AudioFrameSlot slot = slots[tail & MASK];
            slot.copyFrom(pcm, sampleCount, sampleRateHz, channels, streamKind, flags);
            tail++;
            queuedMs += slot.durationMs;

            // Clamp drift > 60ms cleanly down to ~20ms target
            if (queuedMs > JITTER_MAX_MS) {
                while (tail - head > 1 && queuedMs > JITTER_TARGET_MS) {
                    dropHeadLocked();
                    droppedDriftFrames++;
                }
            }

            if (!primed && queuedMs >= JITTER_TARGET_MS) {
                primed = true;
            }
            notifyAll();
        }

        public synchronized boolean poll(AudioFrameSlot outSlot, long waitMs) {
            long deadline = System.currentTimeMillis() + waitMs;
            while (!closed) {
                if (tail > head && (primed || queuedMs >= JITTER_TARGET_MS)) {
                    AudioFrameSlot src = slots[head & MASK];
                    outSlot.copyFrom(src.pcm, src.sampleCount, src.sampleRateHz, src.channels, src.streamKind, src.flags);
                    queuedMs = Math.max(0, queuedMs - src.durationMs);
                    head++;
                    if (head == tail) {
                        primed = false;
                    }
                    return true;
                }
                long rem = deadline - System.currentTimeMillis();
                if (rem <= 0) {
                    if (head == tail) {
                        primed = false;
                    }
                    return false;
                }
                try {
                    wait(rem);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    return false;
                }
            }
            return false;
        }

        public synchronized int drainAvailable(AudioFrameSlot[] outBuf) {
            int n = 0;
            while (head < tail && n < outBuf.length) {
                AudioFrameSlot src = slots[head & MASK];
                if (outBuf[n] == null) outBuf[n] = new AudioFrameSlot();
                outBuf[n].copyFrom(src.pcm, src.sampleCount, src.sampleRateHz, src.channels, src.streamKind, src.flags);
                queuedMs = Math.max(0, queuedMs - src.durationMs);
                head++;
                n++;
            }
            if (head == tail) primed = false;
            return n;
        }

        public synchronized int getQueuedMs() {
            return queuedMs;
        }

        public synchronized int getSlotCount() {
            return tail - head;
        }

        public synchronized long getDroppedDriftFrames() {
            return droppedDriftFrames;
        }

        public synchronized void close() {
            closed = true;
            head = 0;
            tail = 0;
            queuedMs = 0;
            notifyAll();
        }

        private void dropHeadLocked() {
            if (head < tail) {
                queuedMs = Math.max(0, queuedMs - slots[head & MASK].durationMs);
                head++;
            }
        }
    }

    private final DatagramSocket socket;
    private final AdbTcpClient.AdbStream adbStream;
    public final int localPort;
    public final boolean isMulticast;
    private final boolean allowUplink;
    private final AudioOutputSink sink;
    private final AudioJitterBuffer jitterBuffer = new AudioJitterBuffer();
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final AtomicLong packetsReceived = new AtomicLong(0L);

    private volatile SocketAddress peerAudioAddress;
    private long lastAcceptedSeq = -1L;
    private final short[] decodeScratch = new short[8192];
    private int uplinkSeq = 0;
    private final long startMs = System.currentTimeMillis();
    private final byte[] uplinkScratch = new byte[HEADER_SIZE + 2048];
    private final Object uplinkLock = new Object();

    private Thread rxThread;
    private Thread playThread;

    public AudioStreamClient(boolean bindSocket, AudioOutputSink sink, NetworkSocketBinder binder) throws IOException {
        this(bindSocket ? 0 : -1, sink, binder);
    }

    public AudioStreamClient(int bindPort, AudioOutputSink sink, NetworkSocketBinder binder) throws IOException {
        this.sink = sink;
        this.adbStream = null;
        this.isMulticast = false;
        this.allowUplink = true;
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
                sock.setReceiveBufferSize(512 * 1024);
                sock.setSendBufferSize(128 * 1024);
                sock.setSoTimeout(50);
                UdpVideoReceiver.applyDscpTrafficClass(sock);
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

    private AudioStreamClient(MulticastSocket sock, AudioOutputSink sink) {
        this.sink = sink;
        this.adbStream = null;
        this.isMulticast = true;
        this.allowUplink = false;
        this.socket = sock;
        this.localPort = sock.getLocalPort();
    }

    private AudioStreamClient(AdbTcpClient.AdbStream stream, AudioOutputSink sink) {
        this.sink = sink;
        this.adbStream = stream;
        this.socket = null;
        this.localPort = 0;
        this.isMulticast = false;
        this.allowUplink = true;
    }

    public static AudioStreamClient forAdbStream(AdbTcpClient.AdbStream stream, AudioOutputSink sink) {
        if (stream == null) {
            throw new IllegalArgumentException("ADB audio stream must not be null");
        }
        return new AudioStreamClient(stream, sink);
    }

    public static AudioStreamClient forMulticast(
            String groupIp,
            int port,
            NetworkSocketBinder binder,
            AudioOutputSink sink
    ) throws IOException {
        String grp = (groupIp != null && !groupIp.trim().isEmpty())
                ? groupIp.trim()
                : UdpVideoReceiver.DEFAULT_MULTICAST_GROUP;
        int p = (port > 0 && port <= 65535) ? port : DEFAULT_MULTICAST_AUDIO_PORT;
        InetAddress groupAddr = InetAddress.getByName(grp);
        MulticastSocket ms = new MulticastSocket((SocketAddress) null);
        try {
            ms.setReuseAddress(true);
            ms.bind(new InetSocketAddress(p));
            if (binder != null) {
                binder.bindDatagramSocket(ms);
            }
            ms.setReceiveBufferSize(512 * 1024);
            ms.setSoTimeout(50);
            UdpVideoReceiver.applyDscpTrafficClass(ms);
            NetworkInterface ni = UdpVideoReceiver.findMulticastInterface();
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
            return new AudioStreamClient(ms, sink);
        } catch (IOException | RuntimeException e) {
            try {
                ms.close();
            } catch (Throwable ignored) {}
            throw e;
        }
    }

    public void start() {
        if (!running.compareAndSet(false, true)) return;
        if (socket != null) {
            rxThread = new Thread(this::receiveLoop, "aud-rx");
            rxThread.setPriority(Thread.MAX_PRIORITY);
            rxThread.setDaemon(true);
            rxThread.start();
        } else if (adbStream != null) {
            rxThread = new Thread(this::adbStreamReceiveLoop, "aud-adb-rx");
            rxThread.setPriority(Thread.MAX_PRIORITY);
            rxThread.setDaemon(true);
            rxThread.start();
        }
        playThread = new Thread(this::playLoop, "aud-play");
        playThread.setPriority(Thread.MAX_PRIORITY);
        playThread.setDaemon(true);
        playThread.start();
    }

    public void stop() {
        running.set(false);
        jitterBuffer.close();
        if (socket != null) {
            socket.close();
        }
        if (adbStream != null) {
            adbStream.close();
        }
        if (sink != null) {
            sink.close();
        }
    }

    public AudioJitterBuffer getJitterBuffer() {
        return jitterBuffer;
    }

    public long getPacketsReceived() {
        return packetsReceived.get();
    }

    public SocketAddress getPeerAudioAddress() {
        return peerAudioAddress;
    }

    public void feedRawPacketForTest(byte[] pkt, int len) {
        handleRawPacket(pkt, len, null);
    }

    public int drainBufferedForTest(AudioFrameSlot[] outBuf) {
        return jitterBuffer.drainAvailable(outBuf);
    }

    /**
     * Sends symmetric AUDU mic uplink frames back to the server's UDP audio socket when known.
     */
    public boolean sendUplinkPcm16(short[] pcm, int sampleFrames, int channels, int sampleRateHz, boolean useAdpcm) {
        AdbTcpClient.AdbStream tcp = adbStream;
        DatagramSocket sock = socket;
        SocketAddress peer = peerAudioAddress;
        if (!allowUplink || !running.get() || pcm == null || sampleFrames <= 0) {
            return false;
        }
        if (tcp == null && (sock == null || peer == null)) {
            return false;
        }
        int ch = (channels == 2) ? 2 : 1;
        synchronized (uplinkLock) {
            int codec;
            int payloadLen;
            if (useAdpcm) {
                codec = CODEC_IMA_ADPCM;
                payloadLen = ImaAdpcmDecoder.encodeBlock(pcm, sampleFrames, ch, uplinkScratch, HEADER_SIZE);
            } else {
                codec = CODEC_PCM16;
                int samples = sampleFrames * ch;
                payloadLen = samples * 2;
                if (HEADER_SIZE + payloadLen > uplinkScratch.length) return false;
                for (int i = 0; i < samples; i++) {
                    short s = pcm[i];
                    uplinkScratch[HEADER_SIZE + i * 2] = (byte) (s & 0xFF);
                    uplinkScratch[HEADER_SIZE + i * 2 + 1] = (byte) ((s >>> 8) & 0xFF);
                }
            }
            writeHeader(
                    uplinkScratch,
                    0,
                    MAGIC_AUDU,
                    ++uplinkSeq,
                    (int) (System.currentTimeMillis() - startMs),
                    codec,
                    ch,
                    sampleRateHz / 100,
                    payloadLen,
                    STREAM_CALL,
                    0
            );
            try {
                if (tcp != null) {
                    tcp.write(uplinkScratch, 0, HEADER_SIZE + payloadLen);
                } else {
                    sock.send(new DatagramPacket(uplinkScratch, HEADER_SIZE + payloadLen, peer));
                }
                return true;
            } catch (IOException ignored) {
                return false;
            }
        }
    }

    private void adbStreamReceiveLoop() {
        byte[] pkt = new byte[HEADER_SIZE + 16384];
        try {
            while (running.get() && adbStream != null) {
                adbStream.readFully(pkt, 0, HEADER_SIZE);
                int magic = readIntBE(pkt, 0);
                if (magic != MAGIC_AUDS) break;
                int payloadLen = ((pkt[16] & 0xFF) << 8) | (pkt[17] & 0xFF);
                if (payloadLen < 0 || HEADER_SIZE + payloadLen > pkt.length) break;
                if (payloadLen > 0) {
                    adbStream.readFully(pkt, HEADER_SIZE, payloadLen);
                }
                handleRawPacket(pkt, HEADER_SIZE + payloadLen, null);
            }
        } catch (IOException ignored) {}
    }

    private void receiveLoop() {
        byte[] buf = new byte[4096];
        DatagramPacket pkt = new DatagramPacket(buf, buf.length);
        while (running.get()) {
            try {
                pkt.setLength(buf.length);
                socket.receive(pkt);
                handleRawPacket(buf, pkt.getLength(), pkt.getSocketAddress());
            } catch (SocketTimeoutException ignored) {
            } catch (IOException io) {
                if (!running.get()) break;
            }
        }
    }

    private void handleRawPacket(byte[] buf, int len, SocketAddress sender) {
        AudioHeader hdr = parseHeader(buf, 0, len);
        if (hdr == null || hdr.magic != MAGIC_AUDS) return;
        if (allowUplink && sender != null) {
            peerAudioAddress = sender;
        }
        packetsReceived.incrementAndGet();

        // Keepalive / empty packet
        if (hdr.payloadLen == 0) {
            return;
        }
        if (HEADER_SIZE + hdr.payloadLen > len) {
            return;
        }
        if (hdr.sampleRateHz < 8000 || hdr.sampleRateHz > 96000) {
            return;
        }

        // Sequence monotonicity check (allow restart wrap)
        if (lastAcceptedSeq >= 0 && hdr.seq > 0 && hdr.seq <= lastAcceptedSeq && (lastAcceptedSeq - hdr.seq) <= 50) {
            return;
        }
        if (hdr.seq > 0) {
            lastAcceptedSeq = hdr.seq;
        }

        int ch = (hdr.channels == 2) ? 2 : 1;
        int sampleCount = 0;
        if (hdr.codec == CODEC_PCM16) {
            int samples = Math.min(decodeScratch.length, hdr.payloadLen / 2);
            for (int i = 0; i < samples; i++) {
                int off = HEADER_SIZE + i * 2;
                decodeScratch[i] = (short) ((buf[off] & 0xFF) | ((buf[off + 1] & 0xFF) << 8));
            }
            sampleCount = samples;
        } else if (hdr.codec == CODEC_IMA_ADPCM) {
            int maxFrames = decodeScratch.length / ch;
            int frames = ImaAdpcmDecoder.decodeBlock(buf, HEADER_SIZE, hdr.payloadLen, ch, decodeScratch, maxFrames);
            sampleCount = frames * ch;
        }

        if (sampleCount > 0) {
            jitterBuffer.push(decodeScratch, sampleCount, hdr.sampleRateHz, ch, hdr.streamKind, hdr.flags);
        }
    }

    private void playLoop() {
        AudioFrameSlot slot = new AudioFrameSlot();
        int curRate = -1;
        int curCh = -1;
        int curKind = -1;
        long lastPlayMs = 0L;
        boolean playing = false;

        while (running.get()) {
            if (jitterBuffer.poll(slot, 120L)) {
                lastPlayMs = System.currentTimeMillis();
                playing = true;
                if (sink != null) {
                    if (slot.sampleRateHz != curRate || slot.channels != curCh || slot.streamKind != curKind) {
                        curRate = slot.sampleRateHz;
                        curCh = slot.channels;
                        curKind = slot.streamKind;
                        sink.onFormatChanged(curRate, curCh, curKind);
                    }
                    sink.writePcm16(slot.pcm, slot.sampleCount, slot.sampleRateHz, slot.channels, slot.streamKind);
                }
            } else if (playing && (System.currentTimeMillis() - lastPlayMs) > 500L) {
                playing = false;
                curRate = -1;
                curCh = -1;
                curKind = -1;
                if (sink != null) {
                    sink.onIdle();
                }
            }
        }
    }

    public static AudioHeader parseHeader(byte[] buf, int off, int len) {
        if (buf == null || off < 0 || len < HEADER_SIZE || off + HEADER_SIZE > buf.length) {
            return null;
        }
        int magic = readIntBE(buf, off);
        if (magic != MAGIC_AUDS && magic != MAGIC_AUDU) {
            return null;
        }
        long seq = readIntBE(buf, off + 4) & 0xFFFFFFFFL;
        long ptsMs = readIntBE(buf, off + 8) & 0xFFFFFFFFL;
        int codec = buf[off + 12] & 0xFF;
        int channels = buf[off + 13] & 0xFF;
        int rateDiv100 = ((buf[off + 14] & 0xFF) << 8) | (buf[off + 15] & 0xFF);
        int payloadLen = ((buf[off + 16] & 0xFF) << 8) | (buf[off + 17] & 0xFF);
        int streamKind = buf[off + 18] & 0xFF;
        int flags = buf[off + 19] & 0xFF;
        return new AudioHeader(magic, seq, ptsMs, codec, channels, rateDiv100, payloadLen, streamKind, flags);
    }

    public static void writeHeader(
            byte[] b,
            int off,
            int magic,
            int seq,
            int ptsMs,
            int codec,
            int channels,
            int rateDiv100,
            int payloadLen,
            int streamKind,
            int flags
    ) {
        b[off] = (byte) ((magic >>> 24) & 0xFF);
        b[off + 1] = (byte) ((magic >>> 16) & 0xFF);
        b[off + 2] = (byte) ((magic >>> 8) & 0xFF);
        b[off + 3] = (byte) (magic & 0xFF);

        b[off + 4] = (byte) ((seq >>> 24) & 0xFF);
        b[off + 5] = (byte) ((seq >>> 16) & 0xFF);
        b[off + 6] = (byte) ((seq >>> 8) & 0xFF);
        b[off + 7] = (byte) (seq & 0xFF);

        b[off + 8] = (byte) ((ptsMs >>> 24) & 0xFF);
        b[off + 9] = (byte) ((ptsMs >>> 16) & 0xFF);
        b[off + 10] = (byte) ((ptsMs >>> 8) & 0xFF);
        b[off + 11] = (byte) (ptsMs & 0xFF);

        b[off + 12] = (byte) (codec & 0xFF);
        b[off + 13] = (byte) (channels & 0xFF);
        b[off + 14] = (byte) ((rateDiv100 >>> 8) & 0xFF);
        b[off + 15] = (byte) (rateDiv100 & 0xFF);

        b[off + 16] = (byte) ((payloadLen >>> 8) & 0xFF);
        b[off + 17] = (byte) (payloadLen & 0xFF);
        b[off + 18] = (byte) (streamKind & 0xFF);
        b[off + 19] = (byte) (flags & 0xFF);
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }
}
