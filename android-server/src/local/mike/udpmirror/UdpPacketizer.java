package local.mike.udpmirror;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.util.Arrays;

public final class UdpPacketizer {
    public static final int MAGIC = 0x5544504D; // "UDPM"
    public static final int HEADER_SIZE = 20;
    public static final int MAX_CHUNK_SIZE = 1340;

    public static final int FLAG_CONFIG = 0x01;
    public static final int FLAG_KEYFRAME = 0x02;
    public static final int FLAG_FEC = 0x04;

    private static final int MAX_FEC_GROUPS = 4;

    private final DatagramSocket socket;
    private final InetAddress destAddr;
    private final int destPort;

    private final byte[] packetBuf = new byte[HEADER_SIZE + MAX_CHUNK_SIZE];
    private final DatagramPacket reusablePkt;
    private final byte[][] fecPayloads = new byte[MAX_FEC_GROUPS][MAX_CHUNK_SIZE];
    private final int[] fecLenXors = new int[MAX_FEC_GROUPS];
    private final int[] fecMaxLens = new int[MAX_FEC_GROUPS];
    private byte[] keyScratch = new byte[256 * 1024];
    private byte[] cachedConfig = null;
    private int frameSeq = 0;

    public UdpPacketizer(DatagramSocket socket, InetAddress destAddr, int destPort) {
        this.socket = socket;
        this.destAddr = destAddr;
        this.destPort = destPort;
        this.reusablePkt = new DatagramPacket(packetBuf, HEADER_SIZE, destAddr, destPort);
    }

    public synchronized void updateConfig(byte[] configBytes) {
        updateConfig(configBytes, configBytes.length);
    }

    public synchronized void updateConfig(byte[] configBytes, int len) {
        this.cachedConfig = Arrays.copyOf(configBytes, len);
    }

    public synchronized void sendFrame(
            byte[] frameBytes,
            boolean isConfig,
            boolean isKeyFrame,
            int rotation,
            int videoWidth,
            int videoHeight
    ) throws IOException {
        sendFrame(frameBytes, frameBytes.length, isConfig, isKeyFrame, rotation, videoWidth, videoHeight);
    }

    public synchronized void sendFrame(
            byte[] frameBytes,
            int frameLen,
            boolean isConfig,
            boolean isKeyFrame,
            int rotation,
            int videoWidth,
            int videoHeight
    ) throws IOException {
        byte[] payloadToSend = frameBytes;
        int totalLen = frameLen;
        int flags = 0;
        if (isConfig) flags |= FLAG_CONFIG;
        if (isKeyFrame) {
            flags |= FLAG_KEYFRAME;
            if (cachedConfig != null && cachedConfig.length > 0 && !startsWithBytes(frameBytes, frameLen, cachedConfig)) {
                int needed = cachedConfig.length + frameLen;
                if (keyScratch.length < needed) {
                    keyScratch = new byte[Math.max(needed, keyScratch.length * 2)];
                }
                System.arraycopy(cachedConfig, 0, keyScratch, 0, cachedConfig.length);
                System.arraycopy(frameBytes, 0, keyScratch, cachedConfig.length, frameLen);
                payloadToSend = keyScratch;
                totalLen = needed;
            }
        }

        if (totalLen <= 0) return;

        int dataCount = (totalLen + MAX_CHUNK_SIZE - 1) / MAX_CHUNK_SIZE;
        int fecCount = (dataCount <= 1) ? 1 : (dataCount <= 6 ? 2 : 4);
        int rotAndFec = ((fecCount & 0x0F) << 4) | (rotation & 0x0F);
        int seq = ++frameSeq;

        for (int g = 0; g < fecCount; g++) {
            Arrays.fill(fecPayloads[g], 0, MAX_CHUNK_SIZE, (byte) 0);
            fecLenXors[g] = 0;
            fecMaxLens[g] = 0;
        }

        for (int idx = 0; idx < dataCount; idx++) {
            int offset = idx * MAX_CHUNK_SIZE;
            int chunkLen = Math.min(MAX_CHUNK_SIZE, totalLen - offset);

            writeHeader(packetBuf, seq, idx, dataCount, flags, rotAndFec, chunkLen, videoWidth, videoHeight);
            System.arraycopy(payloadToSend, offset, packetBuf, HEADER_SIZE, chunkLen);

            reusablePkt.setData(packetBuf, 0, HEADER_SIZE + chunkLen);
            socket.send(reusablePkt);

            int g = idx % fecCount;
            for (int b = 0; b < chunkLen; b++) {
                fecPayloads[g][b] ^= payloadToSend[offset + b];
            }
            fecLenXors[g] ^= chunkLen;
            if (chunkLen > fecMaxLens[g]) {
                fecMaxLens[g] = chunkLen;
            }

            if (dataCount >= 6 && idx + 1 < dataCount) {
                spinWaitNanos(180_000L);
            }
        }

        if (dataCount >= 6) {
            spinWaitNanos(250_000L);
        }

        int fecFlags = flags | FLAG_FEC;
        for (int g = 0; g < fecCount; g++) {
            int sendLen = fecMaxLens[g];
            if (sendLen <= 0) continue;
            writeHeader(packetBuf, seq, dataCount + g, dataCount, fecFlags, rotAndFec, fecLenXors[g], videoWidth, videoHeight);
            System.arraycopy(fecPayloads[g], 0, packetBuf, HEADER_SIZE, sendLen);
            reusablePkt.setData(packetBuf, 0, HEADER_SIZE + sendLen);
            socket.send(reusablePkt);
            if (dataCount >= 6 && g + 1 < fecCount) {
                spinWaitNanos(180_000L);
            }
        }
    }

    private static void spinWaitNanos(long nanos) {
        final long deadline = System.nanoTime() + nanos;
        while (System.nanoTime() < deadline) {
            // Sub-ms busy-spin avoids ART Thread.sleep multi-ms jiffy rounding
        }
    }

    private static void writeHeader(
            byte[] buf,
            int frameSeq,
            int fragIdx,
            int dataCount,
            int flags,
            int rotation,
            int payloadLen,
            int videoWidth,
            int videoHeight
    ) {
        buf[0] = (byte) ((MAGIC >>> 24) & 0xFF);
        buf[1] = (byte) ((MAGIC >>> 16) & 0xFF);
        buf[2] = (byte) ((MAGIC >>> 8) & 0xFF);
        buf[3] = (byte) (MAGIC & 0xFF);

        buf[4] = (byte) ((frameSeq >>> 24) & 0xFF);
        buf[5] = (byte) ((frameSeq >>> 16) & 0xFF);
        buf[6] = (byte) ((frameSeq >>> 8) & 0xFF);
        buf[7] = (byte) (frameSeq & 0xFF);

        buf[8] = (byte) ((fragIdx >>> 8) & 0xFF);
        buf[9] = (byte) (fragIdx & 0xFF);

        buf[10] = (byte) ((dataCount >>> 8) & 0xFF);
        buf[11] = (byte) (dataCount & 0xFF);

        buf[12] = (byte) (flags & 0xFF);
        buf[13] = (byte) (rotation & 0xFF);

        buf[14] = (byte) ((payloadLen >>> 8) & 0xFF);
        buf[15] = (byte) (payloadLen & 0xFF);

        buf[16] = (byte) ((videoWidth >>> 8) & 0xFF);
        buf[17] = (byte) (videoWidth & 0xFF);

        buf[18] = (byte) ((videoHeight >>> 8) & 0xFF);
        buf[19] = (byte) (videoHeight & 0xFF);
    }

    private static boolean startsWithBytes(byte[] haystack, int haystackLen, byte[] prefix) {
        if (haystackLen < prefix.length) return false;
        for (int i = 0; i < prefix.length; i++) {
            if (haystack[i] != prefix[i]) return false;
        }
        return true;
    }
}
