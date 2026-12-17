package local.mike.pixel3controller.core;

import java.util.Arrays;

/**
 * Pre-allocated video frame slot supporting Cauchy GF(2^8) Reed-Solomon FEC (v7.0)
 * and 4-group interleaved XOR FEC fallback in place.
 */
public final class VideoReassemblySlot {
    public static final int STATE_EMPTY = 0;
    public static final int STATE_ASSEMBLING = 1;
    public static final int STATE_READY_WAITING_ORDER = 2;

    public static final int MAX_CHUNK_SIZE = 1340;
    public static final int MAX_RS_FEC_PAYLOAD = 2 + MAX_CHUNK_SIZE; // 1342 bytes
    public static final int INITIAL_MAX_CHUNKS = 64;

    private int maxChunks = INITIAL_MAX_CHUNKS;
    public byte[] dataBuf = new byte[INITIAL_MAX_CHUNKS * MAX_CHUNK_SIZE];
    public short[] chunkLens = new short[INITIAL_MAX_CHUNKS];
    public byte[] chunkPresent = new byte[INITIAL_MAX_CHUNKS];

    public final byte[] fecBuf = new byte[4 * MAX_RS_FEC_PAYLOAD];
    public final short[] fecRawLens = new short[4];
    public final short[] fecLenXors = new short[4];
    public int fecPresentMask = 0;

    public int state = STATE_EMPTY;
    public long frameSeq = 0L;
    public int dataCount = 0;
    public int fecCount = 1;
    public int flags = 0;
    public int videoWidth = 0;
    public int videoHeight = 0;
    public long createdAtNs = 0L;
    public int dataReceivedCount = 0;
    public long lastNackNs = 0L;
    public int nackRetries = 0;
    public boolean retransmitRecovered = false;

    private boolean lastComplete = false;
    private boolean lastFecRecovered = false;
    private boolean lastRsFecRecovered = false;

    private void ensureCapacity(int chunks) {
        if (chunks <= maxChunks) return;
        int newCap = Math.max(chunks, maxChunks * 2);
        chunkLens = new short[newCap];
        chunkPresent = new byte[newCap];
        dataBuf = new byte[newCap * MAX_CHUNK_SIZE];
        maxChunks = newCap;
    }

    public void reset() {
        int limit = Math.min(dataCount, maxChunks);
        if (limit > 0) {
            Arrays.fill(chunkPresent, 0, limit, (byte) 0);
            Arrays.fill(chunkLens, 0, limit, (short) 0);
        }
        state = STATE_EMPTY;
        frameSeq = 0L;
        dataCount = 0;
        fecCount = 1;
        flags = 0;
        videoWidth = 0;
        videoHeight = 0;
        createdAtNs = 0L;
        dataReceivedCount = 0;
        fecPresentMask = 0;
        lastNackNs = 0L;
        nackRetries = 0;
        retransmitRecovered = false;
        lastRsFecRecovered = false;
    }

    public void begin(
            long frameSeq,
            int dataCount,
            int fecCount,
            int flags,
            int videoWidth,
            int videoHeight,
            long createdAtNs
    ) {
        ensureCapacity(dataCount);
        if (dataCount > 0) {
            Arrays.fill(chunkPresent, 0, dataCount, (byte) 0);
            Arrays.fill(chunkLens, 0, dataCount, (short) 0);
        }
        this.frameSeq = frameSeq;
        this.dataCount = dataCount;
        this.fecCount = Math.max(1, Math.min(4, fecCount));
        this.flags = flags;
        this.videoWidth = videoWidth;
        this.videoHeight = videoHeight;
        this.createdAtNs = createdAtNs;
        this.dataReceivedCount = 0;
        this.fecPresentMask = 0;
        this.lastNackNs = 0L;
        this.nackRetries = 0;
        this.retransmitRecovered = false;
        this.lastRsFecRecovered = false;
        this.state = STATE_ASSEMBLING;
    }

    public boolean storeDataChunk(int fragIdx, byte[] packetBuf, int offset, int length) {
        if (fragIdx < 0 || fragIdx >= dataCount || length <= 0 || length > MAX_CHUNK_SIZE) return false;
        if (offset < 0 || offset + length > packetBuf.length) return false;
        int dstOff = fragIdx * MAX_CHUNK_SIZE;
        System.arraycopy(packetBuf, offset, dataBuf, dstOff, length);
        chunkLens[fragIdx] = (short) length;
        if (chunkPresent[fragIdx] == 0) {
            chunkPresent[fragIdx] = 1;
            dataReceivedCount++;
            return true;
        }
        return false;
    }

    public void storeFecChunk(int groupIdx, int lenXor, byte[] packetBuf, int offset, int length) {
        if (groupIdx < 0 || groupIdx >= fecCount || length <= 0 || length > MAX_RS_FEC_PAYLOAD) return;
        if (offset < 0 || offset + length > packetBuf.length) return;
        if ((fecPresentMask & (1 << groupIdx)) != 0) return;
        int dstOff = groupIdx * MAX_RS_FEC_PAYLOAD;
        System.arraycopy(packetBuf, offset, fecBuf, dstOff, length);
        fecRawLens[groupIdx] = (short) length;
        fecLenXors[groupIdx] = (short) Math.max(0, Math.min(65535, lenXor));
        fecPresentMask |= (1 << groupIdx);
    }

    public boolean tryCompleteInPlace() {
        lastComplete = false;
        lastFecRecovered = false;
        lastRsFecRecovered = false;
        if (dataCount <= 0) return false;
        if (dataReceivedCount == dataCount) {
            lastComplete = true;
            return true;
        }

        int groups = Math.max(1, Math.min(4, fecCount));
        if (dataCount - dataReceivedCount > groups) {
            return false;
        }

        if ((flags & UdpVideoReceiver.FLAG_RS_FEC) != 0 && ReedSolomonGf256.isSupported(dataCount, groups)) {
            if (ReedSolomonGf256.decodeFlatSlot(
                    dataBuf,
                    MAX_CHUNK_SIZE,
                    chunkLens,
                    chunkPresent,
                    dataCount,
                    fecBuf,
                    MAX_RS_FEC_PAYLOAD,
                    fecRawLens,
                    fecPresentMask,
                    groups,
                    MAX_CHUNK_SIZE
            )) {
                dataReceivedCount = dataCount;
                lastComplete = true;
                lastFecRecovered = true;
                lastRsFecRecovered = true;
                return true;
            }
            return false;
        }

        int m0 = -1, m1 = -1, m2 = -1, m3 = -1;
        int rLen0 = 0, rLen1 = 0, rLen2 = 0, rLen3 = 0;
        int c0 = 0, c1 = 0, c2 = 0, c3 = 0;

        for (int g = 0; g < groups; g++) {
            int members = 0;
            int missingIdx = -1;
            int lenXorAcc = 0;
            for (int idx = g; idx < dataCount; idx += groups) {
                members++;
                if (chunkPresent[idx] == 0) {
                    if (missingIdx != -1) {
                        return false;
                    }
                    missingIdx = idx;
                } else {
                    lenXorAcc ^= (chunkLens[idx] & 0xFFFF);
                }
            }

            if (missingIdx == -1) continue;
            if ((fecPresentMask & (1 << g)) == 0) return false;

            int fLenXor = fecLenXors[g] & 0xFFFF;
            int recoveredLen = (members == 1) ? fLenXor : (fLenXor ^ lenXorAcc);
            if (recoveredLen <= 0 || recoveredLen > MAX_CHUNK_SIZE) return false;
            if (members == 1 && recoveredLen > (fecRawLens[g] & 0xFFFF)) {
                return false;
            }

            switch (g) {
                case 0: m0 = missingIdx; rLen0 = recoveredLen; c0 = members; break;
                case 1: m1 = missingIdx; rLen1 = recoveredLen; c1 = members; break;
                case 2: m2 = missingIdx; rLen2 = recoveredLen; c2 = members; break;
                default: m3 = missingIdx; rLen3 = recoveredLen; c3 = members; break;
            }
        }

        for (int g = 0; g < groups; g++) {
            int missingIdx;
            int recoveredLen;
            int members;
            switch (g) {
                case 0: missingIdx = m0; recoveredLen = rLen0; members = c0; break;
                case 1: missingIdx = m1; recoveredLen = rLen1; members = c1; break;
                case 2: missingIdx = m2; recoveredLen = rLen2; members = c2; break;
                default: missingIdx = m3; recoveredLen = rLen3; members = c3; break;
            }
            if (missingIdx < 0) continue;

            int dstOff = missingIdx * MAX_CHUNK_SIZE;
            int fecOff = g * MAX_RS_FEC_PAYLOAD;
            int fecCopyCap = Math.min(recoveredLen, fecRawLens[g] & 0xFFFF);
            if (fecCopyCap < recoveredLen) {
                Arrays.fill(dataBuf, dstOff + fecCopyCap, dstOff + recoveredLen, (byte) 0);
            }
            if (fecCopyCap > 0) {
                System.arraycopy(fecBuf, fecOff, dataBuf, dstOff, fecCopyCap);
            }
            if (members > 1) {
                for (int idx = g; idx < dataCount; idx += groups) {
                    if (idx != missingIdx) {
                        int mOff = idx * MAX_CHUNK_SIZE;
                        int limit = Math.min(recoveredLen, chunkLens[idx] & 0xFFFF);
                        for (int b = 0; b < limit; b++) {
                            dataBuf[dstOff + b] ^= dataBuf[mOff + b];
                        }
                    }
                }
            }

            chunkLens[missingIdx] = (short) recoveredLen;
            chunkPresent[missingIdx] = 1;
            dataReceivedCount++;
        }

        lastComplete = true;
        lastFecRecovered = true;
        return true;
    }

    public boolean wasLastComplete() {
        return lastComplete;
    }

    public boolean wasLastFecRecovered() {
        return lastFecRecovered;
    }

    public boolean wasLastRsFecRecovered() {
        return lastRsFecRecovered;
    }

    public int copyAssembledBytes(byte[][] destRef) {
        int totalLen = 0;
        for (int idx = 0; idx < dataCount; idx++) {
            totalLen += (chunkLens[idx] & 0xFFFF);
        }
        if (totalLen <= 0) return 0;

        byte[] dest = destRef[0];
        if (dest == null || dest.length < totalLen) {
            int newCap = (dest == null) ? totalLen : Math.max(totalLen, dest.length * 2);
            dest = new byte[newCap];
            destRef[0] = dest;
        }
        int writePos = 0;
        for (int idx = 0; idx < dataCount; idx++) {
            int len = chunkLens[idx] & 0xFFFF;
            if (len > 0) {
                System.arraycopy(dataBuf, idx * MAX_CHUNK_SIZE, dest, writePos, len);
                writePos += len;
            }
        }
        return totalLen;
    }
}
