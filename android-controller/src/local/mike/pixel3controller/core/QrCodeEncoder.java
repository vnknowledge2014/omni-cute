package local.mike.pixel3controller.core;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;

/**
 * Dependency-free ISO/IEC 18004 QR Code encoder (Byte mode, Versions 1..12, ECC-M / ECC-L).
 * Pure Java with no android.* imports so it is directly testable on host JVM against ZXing.
 */
public final class QrCodeEncoder {
    private static final int ECC_M = 0; // format bits 00
    private static final int ECC_L = 1; // format bits 01

    // {ecPerBlock, g1Blocks, g1DataCw, g2Blocks, g2DataCw}
    private static final int[][] RS_BLOCKS_M = {
            null,
            {10, 1, 16, 0, 0},   // V1  (16 data, 10 ec = 26)
            {16, 1, 28, 0, 0},   // V2  (28 data, 16 ec = 44)
            {26, 1, 44, 0, 0},   // V3  (44 data, 26 ec = 70)
            {18, 2, 32, 0, 0},   // V4  (64 data, 36 ec = 100)
            {24, 2, 43, 0, 0},   // V5  (86 data, 48 ec = 134)
            {16, 4, 27, 0, 0},   // V6  (108 data, 64 ec = 172)
            {18, 4, 31, 0, 0},   // V7  (124 data, 72 ec = 196)
            {22, 2, 38, 2, 39},  // V8  (154 data, 88 ec = 242)
            {22, 3, 36, 2, 37},  // V9  (182 data, 110 ec = 292)
            {26, 4, 43, 1, 44},  // V10 (216 data, 130 ec = 346)
            {30, 1, 50, 4, 51},  // V11 (254 data, 150 ec = 404)
            {22, 6, 36, 2, 37},  // V12 (290 data, 176 ec = 466)
    };

    private static final int[][] RS_BLOCKS_L = {
            null,
            {7, 1, 19, 0, 0},    // V1  (19 data, 7 ec = 26)
            {10, 1, 34, 0, 0},   // V2  (34 data, 10 ec = 44)
            {15, 1, 55, 0, 0},   // V3  (55 data, 15 ec = 70)
            {20, 1, 80, 0, 0},   // V4  (80 data, 20 ec = 100)
            {26, 1, 108, 0, 0},  // V5  (108 data, 26 ec = 134)
            {18, 2, 68, 0, 0},   // V6  (136 data, 36 ec = 172)
            {20, 2, 78, 0, 0},   // V7  (156 data, 40 ec = 196)
            {24, 2, 97, 0, 0},   // V8  (194 data, 48 ec = 242)
            {30, 2, 116, 0, 0},  // V9  (232 data, 60 ec = 292)
            {18, 2, 68, 2, 69},  // V10 (274 data, 72 ec = 346)
            {20, 4, 81, 0, 0},   // V11 (324 data, 80 ec = 404)
            {24, 2, 92, 2, 93},  // V12 (370 data, 96 ec = 466)
    };

    private static final int[][] ALIGN_POS = {
            null,
            {},
            {6, 18},
            {6, 22},
            {6, 26},
            {6, 30},
            {6, 34},
            {6, 22, 38},
            {6, 24, 42},
            {6, 26, 46},
            {6, 28, 50},
            {6, 30, 54},
            {6, 32, 58},
    };

    private static final int[] GF_EXP = new int[512];
    private static final int[] GF_LOG = new int[256];

    static {
        int x = 1;
        for (int i = 0; i < 255; i++) {
            GF_EXP[i] = x;
            GF_LOG[x] = i;
            x <<= 1;
            if ((x & 0x100) != 0) {
                x ^= 0x11D;
            }
        }
        for (int i = 255; i < 512; i++) {
            GF_EXP[i] = GF_EXP[i - 255];
        }
    }

    private QrCodeEncoder() {}

    public static boolean[][] encode(String text) {
        if (text == null) {
            throw new IllegalArgumentException("QR text must not be null");
        }
        byte[] payload = text.getBytes(StandardCharsets.UTF_8);
        int eccLevel = ECC_M;
        int version = findMinVersion(payload.length, RS_BLOCKS_M, 10);
        if (version < 0) {
            eccLevel = ECC_L;
            version = findMinVersion(payload.length, RS_BLOCKS_L, 12);
        }
        if (version < 0) {
            eccLevel = ECC_M;
            version = findMinVersion(payload.length, RS_BLOCKS_M, 12);
        }
        if (version < 0) {
            throw new IllegalArgumentException("QR payload too long: " + payload.length + " bytes (max 367)");
        }
        int[] spec = (eccLevel == ECC_M ? RS_BLOCKS_M : RS_BLOCKS_L)[version];
        return encodeWithVersion(payload, version, eccLevel, spec);
    }

    public static boolean[][] encodeVersionForTest(String text, int version, boolean useEccL) {
        byte[] payload = text.getBytes(StandardCharsets.UTF_8);
        int eccLevel = useEccL ? ECC_L : ECC_M;
        int[] spec = (useEccL ? RS_BLOCKS_L : RS_BLOCKS_M)[version];
        int dataCap = spec[1] * spec[2] + spec[3] * spec[4];
        int headerBits = 4 + (version <= 9 ? 8 : 16);
        if (headerBits + payload.length * 8 > dataCap * 8) {
            throw new IllegalArgumentException("Payload too large for version " + version);
        }
        return encodeWithVersion(payload, version, eccLevel, spec);
    }

    public static int[] renderPixels(boolean[][] matrix, int quietModules, int scale) {
        int n = matrix.length;
        int q = Math.max(0, quietModules);
        int s = Math.max(1, scale);
        int side = (n + q * 2) * s;
        int[] pixels = new int[side * side];
        Arrays.fill(pixels, 0xFFFFFFFF);
        for (int y = 0; y < n; y++) {
            for (int x = 0; x < n; x++) {
                if (matrix[y][x]) {
                    int py0 = (y + q) * s;
                    int px0 = (x + q) * s;
                    for (int dy = 0; dy < s; dy++) {
                        int rowOff = (py0 + dy) * side + px0;
                        Arrays.fill(pixels, rowOff, rowOff + s, 0xFF000000);
                    }
                }
            }
        }
        return pixels;
    }

    private static int findMinVersion(int byteLen, int[][] table, int maxVer) {
        for (int v = 1; v <= maxVer; v++) {
            int[] spec = table[v];
            int dataCap = spec[1] * spec[2] + spec[3] * spec[4];
            int headerBits = 4 + (v <= 9 ? 8 : 16);
            if (headerBits + byteLen * 8 <= dataCap * 8) {
                return v;
            }
        }
        return -1;
    }

    private static boolean[][] encodeWithVersion(byte[] payload, int version, int eccLevel, int[] spec) {
        int ecPerBlock = spec[0];
        int g1Blocks = spec[1];
        int g1DataCw = spec[2];
        int g2Blocks = spec[3];
        int g2DataCw = spec[4];
        int dataCap = g1Blocks * g1DataCw + g2Blocks * g2DataCw;

        byte[] dataCodewords = buildDataCodewords(payload, version, dataCap);
        byte[] interleaved = interleaveWithEcc(dataCodewords, ecPerBlock, g1Blocks, g1DataCw, g2Blocks, g2DataCw);

        int size = 17 + version * 4;
        boolean[][] isFunc = new boolean[size][size];
        boolean[][] base = new boolean[size][size];

        drawFunctionPatterns(base, isFunc, version, size);
        placeDataBits(base, isFunc, interleaved, size);

        int bestMask = 0;
        long bestPenalty = Long.MAX_VALUE;
        boolean[][] bestGrid = null;
        for (int mask = 0; mask < 8; mask++) {
            boolean[][] cand = applyMaskCopy(base, isFunc, mask, size);
            drawFormatBits(cand, eccLevel, mask, size);
            if (version >= 7) {
                drawVersionBits(cand, version, size);
            }
            long penalty = computePenalty(cand, size);
            if (penalty < bestPenalty) {
                bestPenalty = penalty;
                bestMask = mask;
                bestGrid = cand;
            }
        }
        return bestGrid;
    }

    private static byte[] buildDataCodewords(byte[] payload, int version, int dataCap) {
        BitBuffer bb = new BitBuffer(dataCap * 8);
        bb.append(0b0100, 4); // Byte mode
        bb.append(payload.length, version <= 9 ? 8 : 16);
        for (byte b : payload) {
            bb.append(b & 0xFF, 8);
        }
        int totalBits = dataCap * 8;
        int termLen = Math.min(4, totalBits - bb.bitLen);
        bb.append(0, termLen);
        while ((bb.bitLen & 7) != 0) {
            bb.append(0, 1);
        }
        int padIdx = 0;
        while (bb.bitLen < totalBits) {
            bb.append((padIdx & 1) == 0 ? 0xEC : 0x11, 8);
            padIdx++;
        }
        return bb.bytes;
    }

    private static byte[] interleaveWithEcc(
            byte[] dataCw,
            int ecPerBlock,
            int g1Blocks,
            int g1DataCw,
            int g2Blocks,
            int g2DataCw
    ) {
        int totalBlocks = g1Blocks + g2Blocks;
        byte[][] dataBlocks = new byte[totalBlocks][];
        byte[][] eccBlocks = new byte[totalBlocks][];
        byte[] genPoly = buildRsGenerator(ecPerBlock);

        int offset = 0;
        int maxDataLen = 0;
        for (int i = 0; i < totalBlocks; i++) {
            int len = (i < g1Blocks) ? g1DataCw : g2DataCw;
            byte[] blk = Arrays.copyOfRange(dataCw, offset, offset + len);
            offset += len;
            dataBlocks[i] = blk;
            eccBlocks[i] = computeRsRemainder(blk, genPoly, ecPerBlock);
            if (len > maxDataLen) maxDataLen = len;
        }

        byte[] out = new byte[dataCw.length + totalBlocks * ecPerBlock];
        int p = 0;
        for (int col = 0; col < maxDataLen; col++) {
            for (int b = 0; b < totalBlocks; b++) {
                if (col < dataBlocks[b].length) {
                    out[p++] = dataBlocks[b][col];
                }
            }
        }
        for (int col = 0; col < ecPerBlock; col++) {
            for (int b = 0; b < totalBlocks; b++) {
                out[p++] = eccBlocks[b][col];
            }
        }
        return out;
    }

    private static int gfMul(int a, int b) {
        if (a == 0 || b == 0) return 0;
        return GF_EXP[GF_LOG[a] + GF_LOG[b]];
    }

    private static byte[] buildRsGenerator(int degree) {
        byte[] poly = new byte[degree];
        poly[degree - 1] = 1;
        int root = 1;
        for (int i = 0; i < degree; i++) {
            for (int j = 0; j < degree; j++) {
                int v = gfMul(poly[j] & 0xFF, root);
                if (j + 1 < degree) {
                    v ^= (poly[j + 1] & 0xFF);
                }
                poly[j] = (byte) v;
            }
            root = gfMul(root, 0x02);
        }
        return poly;
    }

    private static byte[] computeRsRemainder(byte[] data, byte[] genPoly, int degree) {
        byte[] rem = new byte[degree];
        for (byte b : data) {
            int factor = (b ^ rem[0]) & 0xFF;
            System.arraycopy(rem, 1, rem, 0, degree - 1);
            rem[degree - 1] = 0;
            if (factor != 0) {
                for (int i = 0; i < degree; i++) {
                    rem[i] ^= (byte) gfMul(genPoly[i] & 0xFF, factor);
                }
            }
        }
        return rem;
    }

    private static void drawFunctionPatterns(boolean[][] m, boolean[][] f, int version, int size) {
        drawFinder(m, f, 0, 0, size);
        drawFinder(m, f, size - 7, 0, size);
        drawFinder(m, f, 0, size - 7, size);

        // Timing patterns
        for (int i = 8; i < size - 8; i++) {
            boolean dark = (i & 1) == 0;
            setFunc(m, f, i, 6, dark);
            setFunc(m, f, 6, i, dark);
        }

        // Alignment patterns
        int[] centers = ALIGN_POS[version];
        for (int cy : centers) {
            for (int cx : centers) {
                if ((cx <= 8 && cy <= 8)
                        || (cx >= size - 9 && cy <= 8)
                        || (cx <= 8 && cy >= size - 9)) {
                    continue;
                }
                for (int dy = -2; dy <= 2; dy++) {
                    for (int dx = -2; dx <= 2; dx++) {
                        int d = Math.max(Math.abs(dx), Math.abs(dy));
                        setFunc(m, f, cx + dx, cy + dy, d != 1);
                    }
                }
            }
        }

        // Dark module
        setFunc(m, f, 8, size - 8, true);

        // Reserve format info modules
        for (int i = 0; i <= 8; i++) {
            if (i != 6) {
                f[8][i] = true;
                f[i][8] = true;
            }
        }
        for (int i = 0; i < 8; i++) {
            f[8][size - 1 - i] = true;
        }
        for (int i = 0; i < 7; i++) {
            f[size - 1 - i][8] = true;
        }

        // Reserve version info modules (V7+)
        if (version >= 7) {
            for (int a = 0; a < 6; a++) {
                for (int b = 0; b < 3; b++) {
                    f[size - 11 + b][a] = true;
                    f[a][size - 11 + b] = true;
                }
            }
        }
    }

    private static void drawFinder(boolean[][] m, boolean[][] f, int x0, int y0, int size) {
        for (int dy = -1; dy <= 7; dy++) {
            for (int dx = -1; dx <= 7; dx++) {
                int x = x0 + dx;
                int y = y0 + dy;
                if (x < 0 || y < 0 || x >= size || y >= size) continue;
                int dist = Math.max(Math.abs(dx - 3), Math.abs(dy - 3));
                boolean dark = dist != 2 && dist != 4;
                setFunc(m, f, x, y, dark);
            }
        }
    }

    private static void setFunc(boolean[][] m, boolean[][] f, int x, int y, boolean dark) {
        m[y][x] = dark;
        f[y][x] = true;
    }

    private static void placeDataBits(boolean[][] m, boolean[][] f, byte[] data, int size) {
        int totalBits = data.length * 8;
        int bitIdx = 0;
        boolean upward = true;
        for (int right = size - 1; right >= 1; right -= 2) {
            if (right == 6) right = 5;
            for (int step = 0; step < size; step++) {
                int y = upward ? (size - 1 - step) : step;
                for (int j = 0; j < 2; j++) {
                    int x = right - j;
                    if (!f[y][x]) {
                        boolean dark = false;
                        if (bitIdx < totalBits) {
                            int byteVal = data[bitIdx >>> 3] & 0xFF;
                            dark = ((byteVal >>> (7 - (bitIdx & 7))) & 1) != 0;
                            bitIdx++;
                        }
                        m[y][x] = dark;
                    }
                }
            }
            upward = !upward;
        }
    }

    private static boolean[][] applyMaskCopy(boolean[][] base, boolean[][] isFunc, int mask, int size) {
        boolean[][] out = new boolean[size][size];
        for (int y = 0; y < size; y++) {
            for (int x = 0; x < size; x++) {
                boolean bit = base[y][x];
                if (!isFunc[y][x] && maskMatches(mask, x, y)) {
                    bit = !bit;
                }
                out[y][x] = bit;
            }
        }
        return out;
    }

    private static boolean maskMatches(int mask, int x, int y) {
        switch (mask) {
            case 0: return ((x + y) & 1) == 0;
            case 1: return (y & 1) == 0;
            case 2: return (x % 3) == 0;
            case 3: return ((x + y) % 3) == 0;
            case 4: return (((y / 2) + (x / 3)) & 1) == 0;
            case 5: return ((x * y) % 2 + (x * y) % 3) == 0;
            case 6: return ((((x * y) % 2) + ((x * y) % 3)) & 1) == 0;
            case 7: return ((((x + y) % 2) + ((x * y) % 3)) & 1) == 0;
            default: return false;
        }
    }

    private static void drawFormatBits(boolean[][] m, int eccLevel, int mask, int size) {
        int data = (eccLevel << 3) | mask;
        int rem = data;
        for (int i = 0; i < 10; i++) {
            rem = (rem << 1) ^ (((rem >>> 9) & 1) * 0x537);
        }
        int bits = ((data << 10) | rem) ^ 0x5412;

        // Top-left vertical (bits 0..5 at (8,0..5), bit 6 at (8,7), bit 7 at (8,8), bit 8 at (7,8))
        for (int i = 0; i <= 5; i++) m[i][8] = getBit(bits, i);
        m[7][8] = getBit(bits, 6);
        m[8][8] = getBit(bits, 7);
        m[8][7] = getBit(bits, 8);
        for (int i = 9; i < 15; i++) m[8][14 - i] = getBit(bits, i);

        // Top-right horizontal (bits 0..7 right-to-left) and bottom-left vertical (bits 8..14 bottom-to-top)
        for (int i = 0; i < 8; i++) m[8][size - 1 - i] = getBit(bits, i);
        for (int i = 8; i < 15; i++) m[size - 15 + i][8] = getBit(bits, i);
        m[size - 8][8] = true; // dark module
    }

    private static void drawVersionBits(boolean[][] m, int version, int size) {
        int rem = version;
        for (int i = 0; i < 12; i++) {
            rem = (rem << 1) ^ (((rem >>> 11) & 1) * 0x1F25);
        }
        int bits = (version << 12) | rem;
        for (int i = 0; i < 18; i++) {
            boolean dark = getBit(bits, i);
            int a = size - 11 + (i % 3);
            int b = i / 3;
            m[a][b] = dark;
            m[b][a] = dark;
        }
    }

    private static boolean getBit(int value, int bit) {
        return ((value >>> bit) & 1) != 0;
    }

    private static long computePenalty(boolean[][] m, int size) {
        long penalty = 0;
        // Rule 1: horizontal & vertical runs >= 5
        for (int y = 0; y < size; y++) {
            int run = 1;
            for (int x = 1; x < size; x++) {
                if (m[y][x] == m[y][x - 1]) {
                    run++;
                } else {
                    if (run >= 5) penalty += 3 + (run - 5);
                    run = 1;
                }
            }
            if (run >= 5) penalty += 3 + (run - 5);
        }
        for (int x = 0; x < size; x++) {
            int run = 1;
            for (int y = 1; y < size; y++) {
                if (m[y][x] == m[y - 1][x]) {
                    run++;
                } else {
                    if (run >= 5) penalty += 3 + (run - 5);
                    run = 1;
                }
            }
            if (run >= 5) penalty += 3 + (run - 5);
        }

        // Rule 2: 2x2 blocks
        for (int y = 0; y < size - 1; y++) {
            for (int x = 0; x < size - 1; x++) {
                boolean c = m[y][x];
                if (c == m[y][x + 1] && c == m[y + 1][x] && c == m[y + 1][x + 1]) {
                    penalty += 3;
                }
            }
        }

        // Rule 3: finder-like patterns in rows/cols
        for (int y = 0; y < size; y++) {
            for (int x = 0; x <= size - 11; x++) {
                if (isFinderLikeRow(m, y, x)) penalty += 40;
            }
        }
        for (int x = 0; x < size; x++) {
            for (int y = 0; y <= size - 11; y++) {
                if (isFinderLikeCol(m, x, y)) penalty += 40;
            }
        }

        // Rule 4: dark ratio balance
        int dark = 0;
        for (int y = 0; y < size; y++) {
            for (int x = 0; x < size; x++) {
                if (m[y][x]) dark++;
            }
        }
        int total = size * size;
        int k = Math.abs(dark * 20 - total * 10) / total;
        penalty += k * 10L;
        return penalty;
    }

    private static boolean isFinderLikeRow(boolean[][] m, int y, int x) {
        return (m[y][x] && !m[y][x + 1] && m[y][x + 2] && m[y][x + 3] && m[y][x + 4]
                && !m[y][x + 5] && m[y][x + 6] && !m[y][x + 7] && !m[y][x + 8] && !m[y][x + 9] && !m[y][x + 10])
                || (!m[y][x] && !m[y][x + 1] && !m[y][x + 2] && !m[y][x + 3] && m[y][x + 4]
                && !m[y][x + 5] && m[y][x + 6] && m[y][x + 7] && m[y][x + 8] && !m[y][x + 9] && m[y][x + 10]);
    }

    private static boolean isFinderLikeCol(boolean[][] m, int x, int y) {
        return (m[y][x] && !m[y + 1][x] && m[y + 2][x] && m[y + 3][x] && m[y + 4][x]
                && !m[y + 5][x] && m[y + 6][x] && !m[y + 7][x] && !m[y + 8][x] && !m[y + 9][x] && !m[y + 10][x])
                || (!m[y][x] && !m[y + 1][x] && !m[y + 2][x] && !m[y + 3][x] && m[y + 4][x]
                && !m[y + 5][x] && m[y + 6][x] && m[y + 7][x] && m[y + 8][x] && !m[y + 9][x] && m[y + 10][x]);
    }

    private static final class BitBuffer {
        final byte[] bytes;
        int bitLen = 0;

        BitBuffer(int capacityBits) {
            this.bytes = new byte[(capacityBits + 7) >>> 3];
        }

        void append(int value, int numBits) {
            for (int i = numBits - 1; i >= 0; i--) {
                if (((value >>> i) & 1) != 0) {
                    bytes[bitLen >>> 3] |= (byte) (1 << (7 - (bitLen & 7)));
                }
                bitLen++;
            }
        }
    }
}
