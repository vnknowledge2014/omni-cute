package local.mike.pixel3controller.core;

import java.util.Arrays;

/**
 * Exact Cauchy GF(2^8) Reed-Solomon FEC codec (primitive polynomial 0x11D, generator 2).
 *
 * Supports 1 <= dataCount <= 250 and 1 <= fecCount <= 4.
 * Matrix entry M[p][d] = gfInv(p ^ (4 + d)) for p in [0, fecCount), d in [0, dataCount).
 * Parity shard p payload layout (2 + maxDataLen bytes):
 *   parity[0]     = XOR_d gfMul(M[p][d], (len_d >> 8) & 0xFF)
 *   parity[1]     = XOR_d gfMul(M[p][d], len_d & 0xFF)
 *   parity[2 + b] = XOR_d gfMul(M[p][d], data[d][b])  (zero-padded for b >= len_d)
 */
public final class ReedSolomonGf256 {
    public static final int GF_POLY = 0x11D;
    public static final int GF_GEN = 2;
    public static final int MIN_DATA_SHARDS = 1;
    public static final int MAX_DATA_SHARDS = 250;
    public static final int MIN_FEC_SHARDS = 1;
    public static final int MAX_FEC_SHARDS = 4;

    private static final int[] EXP = new int[512];
    private static final int[] LOG = new int[256];
    private static final byte[][] MUL_TABLE = new byte[256][256];

    static {
        int x = 1;
        for (int i = 0; i < 255; i++) {
            EXP[i] = x;
            LOG[x] = i;
            x <<= 1;
            if ((x & 0x100) != 0) {
                x ^= GF_POLY;
            }
        }
        for (int i = 255; i < 512; i++) {
            EXP[i] = EXP[i - 255];
        }
        LOG[0] = -1;

        for (int a = 0; a < 256; a++) {
            for (int b = 0; b < 256; b++) {
                if (a == 0 || b == 0) {
                    MUL_TABLE[a][b] = 0;
                } else {
                    MUL_TABLE[a][b] = (byte) EXP[LOG[a] + LOG[b]];
                }
            }
        }
    }

    private ReedSolomonGf256() {}

    public static boolean isSupported(int dataCount, int fecCount) {
        return dataCount >= MIN_DATA_SHARDS && dataCount <= MAX_DATA_SHARDS
                && fecCount >= MIN_FEC_SHARDS && fecCount <= MAX_FEC_SHARDS;
    }

    public static int gfMul(int a, int b) {
        return MUL_TABLE[a & 0xFF][b & 0xFF] & 0xFF;
    }

    public static int gfInv(int a) {
        int v = a & 0xFF;
        if (v == 0) {
            throw new IllegalArgumentException("GF(2^8) inverse of 0 is undefined");
        }
        return EXP[255 - LOG[v]];
    }

    public static int gfDiv(int a, int b) {
        int va = a & 0xFF;
        int vb = b & 0xFF;
        if (vb == 0) {
            throw new IllegalArgumentException("GF(2^8) division by 0");
        }
        if (va == 0) {
            return 0;
        }
        int diff = LOG[va] - LOG[vb];
        if (diff < 0) {
            diff += 255;
        }
        return EXP[diff];
    }

    public static int cauchyCoeff(int parityIdx, int dataIdx) {
        return gfInv((parityIdx & 0xFF) ^ (4 + dataIdx));
    }

    public static void accumulateDataShard(
            int dataIdx,
            byte[] src,
            int srcOffset,
            int srcLen,
            int fecCount,
            byte[][] parityOut
    ) {
        int lenHi = (srcLen >>> 8) & 0xFF;
        int lenLo = srcLen & 0xFF;
        for (int p = 0; p < fecCount; p++) {
            int m = cauchyCoeff(p, dataIdx);
            byte[] row = MUL_TABLE[m];
            byte[] dst = parityOut[p];
            dst[0] ^= row[lenHi];
            dst[1] ^= row[lenLo];
            for (int b = 0; b < srcLen; b++) {
                dst[2 + b] ^= row[src[srcOffset + b] & 0xFF];
            }
        }
    }

    public static byte[][] encode(byte[][] dataShards, int[] dataLens, int dataCount, int fecCount) {
        validateCounts(dataCount, fecCount);
        int maxDataLen = 0;
        for (int d = 0; d < dataCount; d++) {
            int len = dataLens != null ? dataLens[d] : (dataShards[d] != null ? dataShards[d].length : 0);
            if (len < 0) {
                throw new IllegalArgumentException("Negative shard length at " + d);
            }
            if (len > maxDataLen) {
                maxDataLen = len;
            }
        }
        byte[][] parities = new byte[fecCount][2 + maxDataLen];
        for (int d = 0; d < dataCount; d++) {
            int len = dataLens != null ? dataLens[d] : dataShards[d].length;
            accumulateDataShard(d, dataShards[d], 0, len, fecCount, parities);
        }
        return parities;
    }

    public static boolean decode(
            byte[][] dataShards,
            int[] dataLens,
            int dataCount,
            byte[][] parityShards,
            int[] parityLens,
            int fecCount
    ) {
        if (!isSupported(dataCount, fecCount)) {
            return false;
        }
        if (dataShards == null || dataLens == null || parityShards == null
                || dataShards.length < dataCount || dataLens.length < dataCount || parityShards.length < fecCount) {
            return false;
        }

        int[] missingIdx = new int[fecCount + 1];
        int missingCount = 0;
        for (int d = 0; d < dataCount; d++) {
            if (dataShards[d] == null || dataLens[d] < 0) {
                if (missingCount >= fecCount) {
                    return false;
                }
                missingIdx[missingCount++] = d;
            }
        }
        if (missingCount == 0) {
            return true;
        }

        int[] availParity = new int[missingCount];
        int availCount = 0;
        int maxParityPayloadLen = 0;
        for (int p = 0; p < fecCount && availCount < missingCount; p++) {
            if (parityShards[p] != null) {
                int pLen = (parityLens != null) ? parityLens[p] : parityShards[p].length;
                if (pLen >= 2) {
                    availParity[availCount++] = p;
                    if (pLen > maxParityPayloadLen) {
                        maxParityPayloadLen = pLen;
                    }
                }
            }
        }
        if (availCount < missingCount || maxParityPayloadLen < 2) {
            return false;
        }

        int maxDataLen = maxParityPayloadLen - 2;
        byte[][] rhs = new byte[missingCount][maxParityPayloadLen];
        for (int r = 0; r < missingCount; r++) {
            int p = availParity[r];
            int pLen = (parityLens != null) ? parityLens[p] : parityShards[p].length;
            System.arraycopy(parityShards[p], 0, rhs[r], 0, Math.min(pLen, maxParityPayloadLen));
        }

        for (int d = 0; d < dataCount; d++) {
            if (dataShards[d] == null || dataLens[d] < 0) {
                continue;
            }
            subtractKnownShard(d, dataShards[d], 0, dataLens[d], maxDataLen, availParity, missingCount, rhs);
        }

        int[][] inv = invertCauchySubmatrix(availParity, missingIdx, missingCount);
        if (inv == null) {
            return false;
        }

        int[] recLens = recoverAndValidateLengths(inv, rhs, missingCount, 0, maxDataLen);
        if (recLens == null) {
            return false;
        }

        for (int c = 0; c < missingCount; c++) {
            int targetIdx = missingIdx[c];
            int recLen = recLens[c];
            byte[] out = new byte[recLen];
            reconstructShardBytes(inv[c], rhs, missingCount, out, 0, recLen);
            dataShards[targetIdx] = out;
            dataLens[targetIdx] = recLen;
        }
        return true;
    }

    /**
     * Zero-allocation-friendly in-place Cauchy RS decoder for flat slot buffers.
     * Recovers all missing chunks atomically and updates chunkLens/chunkPresent on success.
     */
    public static boolean decodeFlatSlot(
            byte[] dataBuf,
            int dataStride,
            short[] chunkLens,
            byte[] chunkPresent,
            int dataCount,
            byte[] fecBuf,
            int fecStride,
            short[] fecLens,
            int fecPresentMask,
            int fecCount,
            int maxDataShardLen
    ) {
        if (!isSupported(dataCount, fecCount)) {
            return false;
        }
        if (dataBuf == null || chunkLens == null || chunkPresent == null
                || fecBuf == null || fecLens == null
                || dataStride < maxDataShardLen || fecStride < 2 + maxDataShardLen) {
            return false;
        }

        int[] missingIdx = new int[fecCount + 1];
        int missingCount = 0;
        for (int d = 0; d < dataCount; d++) {
            if (chunkPresent[d] == 0) {
                if (missingCount >= fecCount) {
                    return false;
                }
                missingIdx[missingCount++] = d;
            }
        }
        if (missingCount == 0) {
            return true;
        }

        int[] availParity = new int[missingCount];
        int availCount = 0;
        int maxParityPayloadLen = 0;
        for (int p = 0; p < fecCount && availCount < missingCount; p++) {
            if ((fecPresentMask & (1 << p)) != 0) {
                int pLen = fecLens[p] & 0xFFFF;
                if (pLen >= 2 && pLen <= fecStride) {
                    availParity[availCount++] = p;
                    if (pLen > maxParityPayloadLen) {
                        maxParityPayloadLen = pLen;
                    }
                }
            }
        }
        if (availCount < missingCount || maxParityPayloadLen < 2) {
            return false;
        }

        int maxDataLen = maxParityPayloadLen - 2;
        byte[][] rhs = new byte[missingCount][maxParityPayloadLen];
        for (int r = 0; r < missingCount; r++) {
            int p = availParity[r];
            int pLen = fecLens[p] & 0xFFFF;
            System.arraycopy(fecBuf, p * fecStride, rhs[r], 0, Math.min(pLen, maxParityPayloadLen));
        }

        for (int d = 0; d < dataCount; d++) {
            if (chunkPresent[d] == 0) {
                continue;
            }
            subtractKnownShard(d, dataBuf, d * dataStride, chunkLens[d] & 0xFFFF, maxDataLen, availParity, missingCount, rhs);
        }

        int[][] inv = invertCauchySubmatrix(availParity, missingIdx, missingCount);
        if (inv == null) {
            return false;
        }

        int lengthCap = Math.min(maxDataLen, maxDataShardLen);
        int[] recLens = recoverAndValidateLengths(inv, rhs, missingCount, 1, lengthCap);
        if (recLens == null) {
            return false;
        }

        for (int c = 0; c < missingCount; c++) {
            int targetIdx = missingIdx[c];
            int recLen = recLens[c];
            int dstOff = targetIdx * dataStride;
            reconstructShardBytes(inv[c], rhs, missingCount, dataBuf, dstOff, recLen);
            chunkLens[targetIdx] = (short) recLen;
            chunkPresent[targetIdx] = 1;
        }
        return true;
    }

    private static void subtractKnownShard(
            int dataIdx,
            byte[] shardBuf,
            int shardOff,
            int len,
            int maxDataLen,
            int[] availParity,
            int eqCount,
            byte[][] rhs
    ) {
        int lenHi = (len >>> 8) & 0xFF;
        int lenLo = len & 0xFF;
        int copyLen = Math.min(len, maxDataLen);
        for (int r = 0; r < eqCount; r++) {
            int p = availParity[r];
            int m = cauchyCoeff(p, dataIdx);
            byte[] row = MUL_TABLE[m];
            byte[] eq = rhs[r];
            eq[0] ^= row[lenHi];
            eq[1] ^= row[lenLo];
            for (int b = 0; b < copyLen; b++) {
                eq[2 + b] ^= row[shardBuf[shardOff + b] & 0xFF];
            }
        }
    }

    private static int[][] invertCauchySubmatrix(int[] availParity, int[] missingIdx, int k) {
        int[][] mat = new int[k][k];
        int[][] inv = new int[k][k];
        for (int r = 0; r < k; r++) {
            for (int c = 0; c < k; c++) {
                mat[r][c] = cauchyCoeff(availParity[r], missingIdx[c]);
            }
            inv[r][r] = 1;
        }

        for (int col = 0; col < k; col++) {
            int pivot = -1;
            for (int r = col; r < k; r++) {
                if (mat[r][col] != 0) {
                    pivot = r;
                    break;
                }
            }
            if (pivot < 0) {
                return null;
            }
            if (pivot != col) {
                int[] tmpM = mat[col];
                mat[col] = mat[pivot];
                mat[pivot] = tmpM;
                int[] tmpI = inv[col];
                inv[col] = inv[pivot];
                inv[pivot] = tmpI;
            }
            int diag = mat[col][col];
            if (diag != 1) {
                int invDiag = gfInv(diag);
                for (int j = 0; j < k; j++) {
                    mat[col][j] = gfMul(mat[col][j], invDiag);
                    inv[col][j] = gfMul(inv[col][j], invDiag);
                }
            }
            for (int r = 0; r < k; r++) {
                if (r == col || mat[r][col] == 0) {
                    continue;
                }
                int factor = mat[r][col];
                for (int j = 0; j < k; j++) {
                    mat[r][j] ^= gfMul(factor, mat[col][j]);
                    inv[r][j] ^= gfMul(factor, inv[col][j]);
                }
            }
        }
        return inv;
    }

    private static int[] recoverAndValidateLengths(int[][] inv, byte[][] rhs, int k, int minLen, int maxLen) {
        int[] recLens = new int[k];
        for (int c = 0; c < k; c++) {
            int recHi = 0;
            int recLo = 0;
            for (int r = 0; r < k; r++) {
                int w = inv[c][r];
                recHi ^= gfMul(w, rhs[r][0]);
                recLo ^= gfMul(w, rhs[r][1]);
            }
            int recLen = ((recHi & 0xFF) << 8) | (recLo & 0xFF);
            if (recLen < minLen || recLen > maxLen) {
                return null;
            }
            recLens[c] = recLen;
        }
        return recLens;
    }

    private static void reconstructShardBytes(
            int[] invRow,
            byte[][] rhs,
            int k,
            byte[] out,
            int outOff,
            int recLen
    ) {
        Arrays.fill(out, outOff, outOff + recLen, (byte) 0);
        for (int r = 0; r < k; r++) {
            int w = invRow[r];
            if (w == 0) continue;
            byte[] row = MUL_TABLE[w];
            byte[] eq = rhs[r];
            for (int b = 0; b < recLen; b++) {
                out[outOff + b] ^= row[eq[2 + b] & 0xFF];
            }
        }
    }

    private static void validateCounts(int dataCount, int fecCount) {
        if (!isSupported(dataCount, fecCount)) {
            throw new IllegalArgumentException(
                    "Unsupported RS(data=" + dataCount + ", fec=" + fecCount + "); require 1<=data<=250, 1<=fec<=4"
            );
        }
    }
}
