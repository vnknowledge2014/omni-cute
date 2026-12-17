package local.mike.pixel3controller.core;

/**
 * Pure-Java Annex-B bitstream inspector for H.264 (AVC) and H.265 (HEVC) parameter sets
 * and keyframe/IRAP detection, shared by H264SurfaceDecoder and JVM self-tests.
 */
public final class VideoBitstreamParser {
    private VideoBitstreamParser() {}

    public static final class ParsedFrame {
        public byte[] vpsWithStart;
        public byte[] spsWithStart;
        public byte[] ppsWithStart;
        public boolean hasIDR;
        public boolean hasSlice;
    }

    public static ParsedFrame parseFrame(
            byte[] data,
            int length,
            int codecId,
            boolean isConfigHint,
            boolean isKeyHint
    ) {
        ParsedFrame res = new ParsedFrame();
        res.hasIDR = isKeyHint;
        if (data == null || length <= 0 || length > data.length) {
            return res;
        }

        if (codecId == UdpVideoReceiver.CODEC_AV1) {
            res.hasSlice = !isConfigHint || isKeyHint;
            return res;
        }

        int i = 0;
        int naluStart = -1;
        while (i < length) {
            int scLen = 0;
            if (i + 3 < length && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1) {
                scLen = 4;
            } else if (i + 2 < length && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1) {
                scLen = 3;
            }
            if (scLen > 0) {
                if (naluStart >= 0 && i > naluStart) {
                    classifyNalu(data, naluStart, i - naluStart, codecId, res);
                }
                i += scLen;
                naluStart = i;
            } else {
                i++;
            }
        }
        if (naluStart >= 0 && length > naluStart) {
            classifyNalu(data, naluStart, length - naluStart, codecId, res);
        }
        return res;
    }

    private static void classifyNalu(byte[] data, int start, int len, int codecId, ParsedFrame res) {
        if (len <= 0) return;
        if (codecId == UdpVideoReceiver.CODEC_HEVC) {
            int naluType = (data[start] & 0x7E) >>> 1;
            if (naluType == 32) {
                res.vpsWithStart = copyWithStartCode4(data, start, len);
            } else if (naluType == 33) {
                res.spsWithStart = copyWithStartCode4(data, start, len);
            } else if (naluType == 34) {
                res.ppsWithStart = copyWithStartCode4(data, start, len);
            } else if (naluType <= 31) {
                if (naluType >= 16 && naluType <= 21) {
                    res.hasIDR = true;
                }
                res.hasSlice = true;
            }
            return;
        }

        int naluType = data[start] & 0x1F;
        if (naluType == 7) {
            res.spsWithStart = copyWithStartCode4(data, start, len);
        } else if (naluType == 8) {
            res.ppsWithStart = copyWithStartCode4(data, start, len);
        } else if (naluType != 6 && naluType != 9) {
            if (naluType == 5) {
                res.hasIDR = true;
            }
            res.hasSlice = true;
        }
    }

    public static byte[] copyWithStartCode4(byte[] src, int start, int len) {
        byte[] out = new byte[4 + len];
        out[0] = 0;
        out[1] = 0;
        out[2] = 0;
        out[3] = 1;
        System.arraycopy(src, start, out, 4, len);
        return out;
    }

    public static byte[] concat(byte[]... parts) {
        int total = 0;
        for (byte[] p : parts) {
            if (p != null) total += p.length;
        }
        byte[] out = new byte[total];
        int off = 0;
        for (byte[] p : parts) {
            if (p != null && p.length > 0) {
                System.arraycopy(p, 0, out, off, p.length);
                off += p.length;
            }
        }
        return out;
    }
}
