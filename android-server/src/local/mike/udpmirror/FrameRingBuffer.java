package local.mike.udpmirror;

import java.nio.ByteBuffer;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.locks.LockSupport;

/**
 * LMAX Disruptor-inspired SPSC zero-GC ring buffer decoupling MediaCodec output dequeue
 * from UDP packetization and socket transmission.
 */
public final class FrameRingBuffer {
    public static final int CAPACITY = 8;
    private static final int MASK = CAPACITY - 1;
    private static final int INITIAL_SLOT_BYTES = 256 * 1024;

    public static final class Slot {
        public byte[] data = new byte[INITIAL_SLOT_BYTES];
        public int length;
        public boolean isConfig;
        public boolean isKey;
        public int rotation;
        public int vidW;
        public int vidH;
        public int codecId;
        public boolean isCameraStream;
        public long produceTimeNs;

        void ensureCapacity(int needed) {
            if (needed > data.length) {
                data = new byte[Math.max(needed, data.length * 2)];
            }
        }
    }

    private final Slot[] slots = new Slot[CAPACITY];
    private final AtomicLong writeSeq = new AtomicLong(0);
    private final AtomicLong readSeq = new AtomicLong(0);
    private volatile Thread consumerThread = null;
    private volatile boolean closed = false;

    public FrameRingBuffer() {
        for (int i = 0; i < CAPACITY; i++) {
            slots[i] = new Slot();
        }
    }

    public void setConsumerThread(Thread t) {
        this.consumerThread = t;
    }

    public boolean tryPublishFromByteBuffer(
            ByteBuffer src,
            int size,
            boolean isConfig,
            boolean isKey,
            int rotation,
            int vidW,
            int vidH
    ) {
        return tryPublishFromByteBuffer(src, size, isConfig, isKey, rotation, vidW, vidH, UdpPacketizer.CODEC_H264, false);
    }

    public boolean tryPublishFromByteBuffer(
            ByteBuffer src,
            int size,
            boolean isConfig,
            boolean isKey,
            int rotation,
            int vidW,
            int vidH,
            int codecId,
            boolean isCameraStream
    ) {
        if (closed || size <= 0) return false;
        final long w = writeSeq.get();
        if (!waitForCapacityIfImportant(w, isConfig || isKey)) {
            return false;
        }

        final Slot slot = slots[(int) (w & MASK)];
        slot.ensureCapacity(size);
        src.get(slot.data, 0, size);
        slot.length = size;
        slot.isConfig = isConfig;
        slot.isKey = isKey;
        slot.rotation = rotation;
        slot.vidW = vidW;
        slot.vidH = vidH;
        slot.codecId = codecId;
        slot.isCameraStream = isCameraStream;
        slot.produceTimeNs = System.nanoTime();

        writeSeq.set(w + 1);
        final Thread c = consumerThread;
        if (c != null) {
            LockSupport.unpark(c);
        }
        return true;
    }

    public boolean tryPublishBytes(
            byte[] src,
            int len,
            boolean isConfig,
            boolean isKey,
            int rotation,
            int vidW,
            int vidH
    ) {
        return tryPublishBytes(src, len, isConfig, isKey, rotation, vidW, vidH, UdpPacketizer.CODEC_H264, false);
    }

    public boolean tryPublishBytes(
            byte[] src,
            int len,
            boolean isConfig,
            boolean isKey,
            int rotation,
            int vidW,
            int vidH,
            int codecId,
            boolean isCameraStream
    ) {
        if (closed || len <= 0) return false;
        final long w = writeSeq.get();
        if (!waitForCapacityIfImportant(w, isConfig || isKey)) {
            return false;
        }

        final Slot slot = slots[(int) (w & MASK)];
        slot.ensureCapacity(len);
        System.arraycopy(src, 0, slot.data, 0, len);
        slot.length = len;
        slot.isConfig = isConfig;
        slot.isKey = isKey;
        slot.rotation = rotation;
        slot.vidW = vidW;
        slot.vidH = vidH;
        slot.codecId = codecId;
        slot.isCameraStream = isCameraStream;
        slot.produceTimeNs = System.nanoTime();

        writeSeq.set(w + 1);
        final Thread c = consumerThread;
        if (c != null) {
            LockSupport.unpark(c);
        }
        return true;
    }

    private boolean waitForCapacityIfImportant(long w, boolean important) {
        if (w - readSeq.get() < CAPACITY) {
            return true;
        }
        if (!important) {
            // Never stall MediaCodec output on disposable P-frames; caller requests IDR on drop.
            return false;
        }
        for (int i = 0; i < 40 && !closed && (w - readSeq.get()) >= CAPACITY; i++) {
            LockSupport.parkNanos(500_000L);
        }
        return !closed && (w - readSeq.get()) < CAPACITY;
    }

    public Slot pollOrPark(AtomicBoolean running) {
        final long r = readSeq.get();
        if (writeSeq.get() == r) {
            for (int i = 0; i < 4 && writeSeq.get() == r && running.get() && !closed; i++) {
                Thread.yield();
            }
            if (writeSeq.get() == r && running.get() && !closed) {
                LockSupport.parkNanos(2_000_000L);
            }
            if (writeSeq.get() == r) {
                return null;
            }
        }
        return slots[(int) (r & MASK)];
    }

    public int pendingCount() {
        long diff = writeSeq.get() - readSeq.get();
        return diff <= 0L ? 0 : (int) Math.min(CAPACITY, diff);
    }

    public void commitConsume() {
        readSeq.set(readSeq.get() + 1);
    }

    public void close() {
        closed = true;
        final Thread c = consumerThread;
        if (c != null) {
            LockSupport.unpark(c);
        }
    }
}
