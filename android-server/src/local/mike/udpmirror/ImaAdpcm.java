package local.mike.udpmirror;

/**
 * Standard DVI/IMA 4-bit ADPCM codec with self-contained per-packet header state
 * so single UDP packet loss never desynchronizes subsequent 10ms audio frames.
 */
public final class ImaAdpcm {
    private static final int[] STEP_TABLE = {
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

    private static final int[] INDEX_TABLE = {
            -1, -1, -1, -1, 2, 4, 6, 8,
            -1, -1, -1, -1, 2, 4, 6, 8
    };

    private ImaAdpcm() {}

    public static int maxEncodedBytes(int sampleFrames, int channels) {
        if (sampleFrames <= 0) return 0;
        int ch = channels == 2 ? 2 : 1;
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
        if (sampleFrames <= 0) return 0;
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
                // Left channel nibble
                int sL = pcm[base];
                int stepL = STEP_TABLE[idxL];
                int diffL = sL - predL;
                int nibL = 0;
                if (diffL < 0) {
                    nibL = 8;
                    diffL = -diffL;
                }
                int deltaL = stepL >> 3;
                if (diffL >= stepL) { nibL |= 4; diffL -= stepL; deltaL += stepL; }
                if (diffL >= (stepL >> 1)) { nibL |= 2; diffL -= (stepL >> 1); deltaL += (stepL >> 1); }
                if (diffL >= (stepL >> 2)) { nibL |= 1; deltaL += (stepL >> 2); }
                if ((nibL & 8) != 0) predL -= deltaL; else predL += deltaL;
                predL = clamp16(predL);
                idxL = clampIdx(idxL + INDEX_TABLE[nibL]);

                // Right channel nibble
                int sR = pcm[base + 1];
                int stepR = STEP_TABLE[idxR];
                int diffR = sR - predR;
                int nibR = 0;
                if (diffR < 0) {
                    nibR = 8;
                    diffR = -diffR;
                }
                int deltaR = stepR >> 3;
                if (diffR >= stepR) { nibR |= 4; diffR -= stepR; deltaR += stepR; }
                if (diffR >= (stepR >> 1)) { nibR |= 2; diffR -= (stepR >> 1); deltaR += (stepR >> 1); }
                if (diffR >= (stepR >> 2)) { nibR |= 1; deltaR += (stepR >> 2); }
                if ((nibR & 8) != 0) predR -= deltaR; else predR += deltaR;
                predR = clamp16(predR);
                idxR = clampIdx(idxR + INDEX_TABLE[nibR]);

                out[pos++] = (byte) ((nibL & 0x0F) | ((nibR & 0x0F) << 4));
            }
            return pos - outOff;
        }

        // Mono: 4B header + 2 samples per byte
        int pred = pcm[0];
        int idx = sampleFrames > 1 ? initialStepIndex(pred, pcm[1]) : 0;
        out[pos++] = (byte) (pred & 0xFF);
        out[pos++] = (byte) ((pred >>> 8) & 0xFF);
        out[pos++] = (byte) (idx & 0xFF);
        out[pos++] = 0;

        int pendingNib = -1;
        for (int f = 1; f < sampleFrames; f++) {
            int s = pcm[f];
            int step = STEP_TABLE[idx];
            int diff = s - pred;
            int nib = 0;
            if (diff < 0) {
                nib = 8;
                diff = -diff;
            }
            int delta = step >> 3;
            if (diff >= step) { nib |= 4; diff -= step; delta += step; }
            if (diff >= (step >> 1)) { nib |= 2; diff -= (step >> 1); delta += (step >> 1); }
            if (diff >= (step >> 2)) { nib |= 1; delta += (step >> 2); }
            if ((nib & 8) != 0) pred -= delta; else pred += delta;
            pred = clamp16(pred);
            idx = clampIdx(idx + INDEX_TABLE[nib]);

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

    public static int decodeBlock(byte[] in, int inOff, int inLen, int channels, short[] pcmOut) {
        int ch = channels == 2 ? 2 : 1;
        int hdr = 4 * ch;
        if (inLen < hdr) return 0;

        if (ch == 2) {
            int predL = (short) ((in[inOff] & 0xFF) | ((in[inOff + 1] & 0xFF) << 8));
            int idxL = clampIdx(in[inOff + 2] & 0xFF);
            int predR = (short) ((in[inOff + 4] & 0xFF) | ((in[inOff + 5] & 0xFF) << 8));
            int idxR = clampIdx(in[inOff + 6] & 0xFF);

            int frames = 0;
            if (pcmOut.length >= 2) {
                pcmOut[0] = (short) predL;
                pcmOut[1] = (short) predR;
                frames = 1;
            }
            int bodyBytes = inLen - hdr;
            for (int i = 0; i < bodyBytes && (frames * 2 + 1) < pcmOut.length; i++) {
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
        int frames = 0;
        if (pcmOut.length >= 1) {
            pcmOut[0] = (short) pred;
            frames = 1;
        }
        int bodyBytes = inLen - hdr;
        for (int i = 0; i < bodyBytes && frames < pcmOut.length; i++) {
            int packed = in[inOff + hdr + i] & 0xFF;
            int nib0 = packed & 0x0F;
            pred = decodeStep(pred, idx, nib0);
            idx = clampIdx(idx + INDEX_TABLE[nib0]);
            pcmOut[frames++] = (short) pred;

            if (frames < pcmOut.length) {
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
        if ((nib & 8) != 0) pred -= delta; else pred += delta;
        return clamp16(pred);
    }

    private static int clamp16(int v) {
        return v < -32768 ? -32768 : (v > 32767 ? 32767 : v);
    }

    private static int clampIdx(int i) {
        return i < 0 ? 0 : (i > 88 ? 88 : i);
    }
}
