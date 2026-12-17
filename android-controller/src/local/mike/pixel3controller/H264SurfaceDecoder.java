package local.mike.pixel3controller;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Build;
import android.view.Surface;

import java.nio.ByteBuffer;
import java.util.Arrays;

import local.mike.pixel3controller.core.UdpVideoReceiver;
import local.mike.pixel3controller.core.VideoBitstreamParser;

/**
 * Low-latency hardware AVC / HEVC / AV1 MediaCodec decoder rendering straight to a TextureView Surface,
 * with dynamic codec reconfiguration on stream flag changes and clean H.264 fallback.
 */
public final class H264SurfaceDecoder {
    private static final String MIME_AVC = MediaFormat.MIMETYPE_VIDEO_AVC;
    private static final String MIME_HEVC = MediaFormat.MIMETYPE_VIDEO_HEVC;
    private static final String MIME_AV1 = "video/av1";

    public interface Listener {
        void onVideoSizeChanged(int width, int height);
        void onNeedKeyFrame();
        void onDecoderError(String message);
        default void onCodecUnsupportedFallback(int failedCodecId) {}
    }

    private final Listener listener;
    private final Object lock = new Object();

    private Surface surface;
    private int activeCodecId = UdpVideoReceiver.CODEC_H264;
    private int videoW = 0;
    private int videoH = 0;
    private byte[] vpsWithStart;
    private byte[] spsWithStart;
    private byte[] ppsWithStart;
    private byte[] av1Config;

    private MediaCodec codec;
    private Thread outputThread;
    private volatile boolean outputRunning = false;
    private boolean awaitingIDR = true;
    private String lastConfigureError = null;

    public H264SurfaceDecoder(Listener listener) {
        this.listener = listener;
    }

    public static boolean isHardwareHevcSupported() {
        return isHardwareDecoderSupported(MIME_HEVC);
    }

    public static boolean isHardwareAv1Supported() {
        return Build.VERSION.SDK_INT >= 29 && isHardwareDecoderSupported(MIME_AV1);
    }

    public int getActiveCodecId() {
        synchronized (lock) {
            return activeCodecId;
        }
    }

    public void setSurface(Surface s) {
        boolean needConfigure = false;
        int failedFallbackCodec = -1;
        String errToReport = null;
        synchronized (lock) {
            if (this.surface == s) return;
            releaseCodecLocked();
            this.surface = s;
            this.awaitingIDR = true;
            if (s != null && hasConfigForActiveCodecLocked() && videoW > 0 && videoH > 0) {
                if (configureCodecLocked()) {
                    needConfigure = true;
                } else {
                    errToReport = lastConfigureError;
                    if (activeCodecId != UdpVideoReceiver.CODEC_H264) {
                        failedFallbackCodec = activeCodecId;
                        resetCodecParamsLocked(UdpVideoReceiver.CODEC_H264);
                    }
                }
            }
        }
        if (listener != null) {
            if (errToReport != null) {
                listener.onDecoderError(errToReport);
            }
            if (failedFallbackCodec >= 0) {
                listener.onCodecUnsupportedFallback(failedFallbackCodec);
            }
            if (needConfigure) {
                listener.onNeedKeyFrame();
            }
        }
    }

    public void feedAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfigHint, boolean isKeyHint) {
        feedVideoFrame(data, length, vidW, vidH, isConfigHint, isKeyHint, UdpVideoReceiver.CODEC_H264);
    }

    public void feedVideoFrame(
            byte[] data,
            int length,
            int vidW,
            int vidH,
            boolean isConfigHint,
            boolean isKeyHint,
            int codecId
    ) {
        if (data == null || length <= 0 || length > data.length) return;
        if (codecId != UdpVideoReceiver.CODEC_AV1 && length < 4) return;

        VideoBitstreamParser.ParsedFrame parsed =
                VideoBitstreamParser.parseFrame(data, length, codecId, isConfigHint, isKeyHint);
        boolean hasIDR = parsed.hasIDR;
        boolean hasSlice = parsed.hasSlice;

        boolean sizeReported = false;
        int reportedW = 0;
        int reportedH = 0;
        boolean requestIDR = false;
        int failedFallbackCodec = -1;
        String errToReport = null;

        synchronized (lock) {
            boolean paramsChanged = false;
            if (codecId != activeCodecId) {
                releaseCodecLocked();
                resetCodecParamsLocked(codecId);
                paramsChanged = true;
            }
            if (vidW > 0 && vidH > 0 && (vidW != videoW || vidH != videoH)) {
                videoW = vidW;
                videoH = vidH;
                paramsChanged = true;
                sizeReported = true;
                reportedW = vidW;
                reportedH = vidH;
            }

            if (activeCodecId == UdpVideoReceiver.CODEC_AV1) {
                if (isConfigHint) {
                    byte[] cfg = Arrays.copyOf(data, length);
                    if (!Arrays.equals(cfg, av1Config)) {
                        av1Config = cfg;
                        paramsChanged = true;
                    }
                }
            } else {
                if (activeCodecId == UdpVideoReceiver.CODEC_HEVC
                        && parsed.vpsWithStart != null
                        && !Arrays.equals(parsed.vpsWithStart, vpsWithStart)) {
                    vpsWithStart = parsed.vpsWithStart;
                    paramsChanged = true;
                }
                if (parsed.spsWithStart != null && !Arrays.equals(parsed.spsWithStart, spsWithStart)) {
                    spsWithStart = parsed.spsWithStart;
                    paramsChanged = true;
                }
                if (parsed.ppsWithStart != null && !Arrays.equals(parsed.ppsWithStart, ppsWithStart)) {
                    ppsWithStart = parsed.ppsWithStart;
                    paramsChanged = true;
                }
            }

            if ((paramsChanged || codec == null)
                    && surface != null
                    && hasConfigForActiveCodecLocked()
                    && videoW > 0
                    && videoH > 0) {
                releaseCodecLocked();
                if (configureCodecLocked()) {
                    awaitingIDR = true;
                } else {
                    errToReport = lastConfigureError;
                    if (activeCodecId != UdpVideoReceiver.CODEC_H264) {
                        failedFallbackCodec = activeCodecId;
                        resetCodecParamsLocked(UdpVideoReceiver.CODEC_H264);
                    }
                }
            }

            if (codec == null) {
                if (hasSlice && !isConfigHint) {
                    requestIDR = true;
                }
            } else if (hasSlice) {
                if (awaitingIDR) {
                    if (!hasIDR) {
                        requestIDR = true;
                    } else {
                        awaitingIDR = false;
                    }
                }

                if (!awaitingIDR) {
                    try {
                        int inIdx = codec.dequeueInputBuffer(25_000L);
                        if (inIdx >= 0) {
                            ByteBuffer inBuf = codec.getInputBuffer(inIdx);
                            if (inBuf != null) {
                                inBuf.clear();
                                if (inBuf.capacity() >= length) {
                                    inBuf.put(data, 0, length);
                                    int flags = hasIDR ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0;
                                    codec.queueInputBuffer(inIdx, 0, length, System.nanoTime() / 1000L, flags);
                                } else {
                                    codec.queueInputBuffer(inIdx, 0, 0, 0L, 0);
                                }
                            }
                        }
                    } catch (Throwable t) {
                        awaitingIDR = true;
                        requestIDR = true;
                    }
                }
            }
        }

        if (listener != null) {
            if (sizeReported) {
                listener.onVideoSizeChanged(reportedW, reportedH);
            }
            if (errToReport != null) {
                listener.onDecoderError(errToReport);
            }
            if (failedFallbackCodec >= 0) {
                listener.onCodecUnsupportedFallback(failedFallbackCodec);
            }
            if (requestIDR) {
                listener.onNeedKeyFrame();
            }
        }
    }

    private void resetCodecParamsLocked(int newCodecId) {
        this.activeCodecId = newCodecId;
        this.vpsWithStart = null;
        this.spsWithStart = null;
        this.ppsWithStart = null;
        this.av1Config = null;
        this.awaitingIDR = true;
    }

    private boolean hasConfigForActiveCodecLocked() {
        if (activeCodecId == UdpVideoReceiver.CODEC_HEVC) {
            return vpsWithStart != null && spsWithStart != null && ppsWithStart != null;
        }
        if (activeCodecId == UdpVideoReceiver.CODEC_AV1) {
            return av1Config != null;
        }
        return spsWithStart != null && ppsWithStart != null;
    }

    private String mimeForActiveCodecLocked() {
        if (activeCodecId == UdpVideoReceiver.CODEC_HEVC) return MIME_HEVC;
        if (activeCodecId == UdpVideoReceiver.CODEC_AV1) return MIME_AV1;
        return MIME_AVC;
    }

    private MediaFormat buildFormatLocked(String mime, boolean withLowLatency) {
        MediaFormat fmt = MediaFormat.createVideoFormat(mime, videoW, videoH);
        if (activeCodecId == UdpVideoReceiver.CODEC_HEVC) {
            byte[] csd0 = VideoBitstreamParser.concat(vpsWithStart, spsWithStart, ppsWithStart);
            fmt.setByteBuffer("csd-0", ByteBuffer.wrap(csd0));
        } else if (activeCodecId == UdpVideoReceiver.CODEC_AV1) {
            if (av1Config != null && av1Config.length > 0) {
                fmt.setByteBuffer("csd-0", ByteBuffer.wrap(av1Config));
            }
        } else {
            fmt.setByteBuffer("csd-0", ByteBuffer.wrap(spsWithStart));
            fmt.setByteBuffer("csd-1", ByteBuffer.wrap(ppsWithStart));
        }
        if (withLowLatency && Build.VERSION.SDK_INT >= 30) {
            fmt.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
        }
        return fmt;
    }

    private boolean configureCodecLocked() {
        lastConfigureError = null;
        String mime = mimeForActiveCodecLocked();
        MediaCodec c = null;
        try {
            c = createDecoderPreferringHardware(mime);
            MediaFormat fmt = buildFormatLocked(mime, true);
            try {
                c.configure(fmt, surface, null, 0);
            } catch (Throwable t) {
                c.configure(buildFormatLocked(mime, false), surface, null, 0);
            }
            c.start();
            this.codec = c;
            this.outputRunning = true;
            final MediaCodec activeC = c;
            Thread t = new Thread(() -> drainOutputLoop(activeC), "codec-out");
            t.setPriority(Thread.MAX_PRIORITY);
            t.setDaemon(true);
            this.outputThread = t;
            t.start();
            return true;
        } catch (Throwable t) {
            if (c != null) {
                try { c.release(); } catch (Throwable ignored) {}
            }
            lastConfigureError = "MediaCodec (" + mime + ") error: " + t.getMessage();
            return false;
        }
    }

    private static MediaCodec createDecoderPreferringHardware(String mime) throws Exception {
        try {
            MediaCodecList list = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
            for (MediaCodecInfo info : list.getCodecInfos()) {
                if (info.isEncoder()) continue;
                if (!supportsMimeType(info, mime)) continue;
                if (isHardwareDecoderInfo(info)) {
                    return MediaCodec.createByCodecName(info.getName());
                }
            }
        } catch (Throwable ignored) {}
        return MediaCodec.createDecoderByType(mime);
    }

    private static boolean isHardwareDecoderSupported(String mime) {
        try {
            MediaCodecList list = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
            for (MediaCodecInfo info : list.getCodecInfos()) {
                if (info.isEncoder()) continue;
                if (!supportsMimeType(info, mime)) continue;
                if (isHardwareDecoderInfo(info)) {
                    return true;
                }
            }
        } catch (Throwable ignored) {}
        return false;
    }

    private static boolean isSoftwareCodecName(String name) {
        return name != null && (name.startsWith("c2.android.") || name.startsWith("OMX.google."));
    }

    private static boolean isHardwareDecoderInfo(MediaCodecInfo info) {
        if (Build.VERSION.SDK_INT >= 29) {
            try {
                if (!info.isHardwareAccelerated() || info.isSoftwareOnly()) {
                    return false;
                }
            } catch (Throwable ignored) {}
        }
        return !isSoftwareCodecName(info.getName());
    }

    private static boolean supportsMimeType(MediaCodecInfo info, String mime) {
        for (String t : info.getSupportedTypes()) {
            if (mime.equalsIgnoreCase(t)) {
                return true;
            }
        }
        return false;
    }

    private void drainOutputLoop(MediaCodec c) {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        MediaCodec.BufferInfo peekInfo = new MediaCodec.BufferInfo();
        while (outputRunning) {
            try {
                int outIdx = c.dequeueOutputBuffer(info, 15_000L);
                if (outIdx >= 0) {
                    // Drop older queued decoded frames if a newer one is already decoded to stay near 0ms lag
                    while (outputRunning) {
                        int newer = c.dequeueOutputBuffer(peekInfo, 0L);
                        if (newer >= 0) {
                            c.releaseOutputBuffer(outIdx, false);
                            outIdx = newer;
                        } else {
                            break;
                        }
                    }
                    c.releaseOutputBuffer(outIdx, surface != null);
                }
            } catch (Throwable ignored) {
                if (!outputRunning) break;
                try {
                    Thread.sleep(5L);
                } catch (InterruptedException ie) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
        }
    }

    public void release() {
        synchronized (lock) {
            surface = null;
            releaseCodecLocked();
        }
    }

    private void releaseCodecLocked() {
        outputRunning = false;
        MediaCodec c = codec;
        codec = null;
        if (outputThread != null) {
            try {
                outputThread.join(120L);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            outputThread = null;
        }
        if (c != null) {
            try { c.stop(); } catch (Throwable ignored) {}
            try { c.release(); } catch (Throwable ignored) {}
        }
    }
}
