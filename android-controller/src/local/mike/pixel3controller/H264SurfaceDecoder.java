package local.mike.pixel3controller;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Build;
import android.view.Surface;

import java.nio.ByteBuffer;
import java.util.Arrays;

/**
 * Low-latency hardware AVC MediaCodec decoder rendering straight to a SurfaceView Surface.
 */
public final class H264SurfaceDecoder {
    public interface Listener {
        void onVideoSizeChanged(int width, int height);
        void onNeedKeyFrame();
        void onDecoderError(String message);
    }

    private final Listener listener;
    private final Object lock = new Object();

    private Surface surface;
    private int videoW = 0;
    private int videoH = 0;
    private byte[] spsWithStart;
    private byte[] ppsWithStart;

    private MediaCodec codec;
    private Thread outputThread;
    private volatile boolean outputRunning = false;
    private boolean awaitingIDR = true;

    public H264SurfaceDecoder(Listener listener) {
        this.listener = listener;
    }

    public void setSurface(Surface s) {
        boolean needConfigure = false;
        synchronized (lock) {
            if (this.surface == s) return;
            releaseCodecLocked();
            this.surface = s;
            this.awaitingIDR = true;
            if (s != null && spsWithStart != null && ppsWithStart != null && videoW > 0 && videoH > 0) {
                configureCodecLocked();
                needConfigure = true;
            }
        }
        if (needConfigure && listener != null) {
            listener.onNeedKeyFrame();
        }
    }

    public void feedAnnexBFrame(byte[] data, int length, int vidW, int vidH, boolean isConfigHint, boolean isKeyHint) {
        if (data == null || length < 4) return;

        byte[] newSps = null;
        byte[] newPps = null;
        boolean hasIDR = isKeyHint;
        boolean hasSlice = false;

        int i = 0;
        int naluStart = -1;
        int scOffset = 0;

        while (i < length) {
            int scLen = 0;
            if (i + 3 < length && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1) {
                scLen = 4;
            } else if (i + 2 < length && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1) {
                scLen = 3;
            }
            if (scLen > 0) {
                if (naluStart >= 0 && i > naluStart) {
                    int naluType = data[naluStart] & 0x1F;
                    if (naluType == 7) {
                        newSps = copyWithStartCode4(data, naluStart, i - naluStart);
                    } else if (naluType == 8) {
                        newPps = copyWithStartCode4(data, naluStart, i - naluStart);
                    } else {
                        if (naluType == 5) hasIDR = true;
                        hasSlice = true;
                    }
                }
                scOffset = i;
                i += scLen;
                naluStart = i;
            } else {
                i++;
            }
        }
        if (naluStart >= 0 && length > naluStart) {
            int naluType = data[naluStart] & 0x1F;
            if (naluType == 7) {
                newSps = copyWithStartCode4(data, naluStart, length - naluStart);
            } else if (naluType == 8) {
                newPps = copyWithStartCode4(data, naluStart, length - naluStart);
            } else {
                if (naluType == 5) hasIDR = true;
                hasSlice = true;
            }
        }
        _unused(scOffset);

        boolean sizeReported = false;
        int reportedW = 0;
        int reportedH = 0;
        boolean requestIDR = false;

        synchronized (lock) {
            boolean paramsChanged = false;
            if (vidW > 0 && vidH > 0 && (vidW != videoW || vidH != videoH)) {
                videoW = vidW;
                videoH = vidH;
                paramsChanged = true;
                sizeReported = true;
                reportedW = vidW;
                reportedH = vidH;
            }
            if (newSps != null && !Arrays.equals(newSps, spsWithStart)) {
                spsWithStart = newSps;
                paramsChanged = true;
            }
            if (newPps != null && !Arrays.equals(newPps, ppsWithStart)) {
                ppsWithStart = newPps;
                paramsChanged = true;
            }

            if ((paramsChanged || codec == null) && surface != null && spsWithStart != null && ppsWithStart != null && videoW > 0 && videoH > 0) {
                releaseCodecLocked();
                configureCodecLocked();
                awaitingIDR = true;
            }

            if (codec == null) {
                if (listener != null && sizeReported) {
                    listener.onVideoSizeChanged(reportedW, reportedH);
                }
                return;
            }

            if (!hasSlice) {
                if (listener != null && sizeReported) {
                    listener.onVideoSizeChanged(reportedW, reportedH);
                }
                return;
            }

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

        if (listener != null) {
            if (sizeReported) {
                listener.onVideoSizeChanged(reportedW, reportedH);
            }
            if (requestIDR) {
                listener.onNeedKeyFrame();
            }
        }
    }

    private void configureCodecLocked() {
        try {
            MediaCodec c = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
            MediaFormat fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, videoW, videoH);
            fmt.setByteBuffer("csd-0", ByteBuffer.wrap(spsWithStart));
            fmt.setByteBuffer("csd-1", ByteBuffer.wrap(ppsWithStart));
            if (Build.VERSION.SDK_INT >= 30) {
                fmt.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
            }
            try {
                c.configure(fmt, surface, null, 0);
            } catch (Throwable t) {
                MediaFormat fallback = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, videoW, videoH);
                fallback.setByteBuffer("csd-0", ByteBuffer.wrap(spsWithStart));
                fallback.setByteBuffer("csd-1", ByteBuffer.wrap(ppsWithStart));
                c.configure(fallback, surface, null, 0);
            }
            c.start();
            this.codec = c;
            this.outputRunning = true;
            Thread t = new Thread(() -> drainOutputLoop(c), "codec-out");
            t.setPriority(Thread.MAX_PRIORITY);
            t.setDaemon(true);
            this.outputThread = t;
            t.start();
        } catch (Throwable t) {
            if (listener != null) {
                listener.onDecoderError("MediaCodec error: " + t.getMessage());
            }
        }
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

    private static byte[] copyWithStartCode4(byte[] src, int start, int len) {
        byte[] out = new byte[4 + len];
        out[0] = 0;
        out[1] = 0;
        out[2] = 0;
        out[3] = 1;
        System.arraycopy(src, start, out, 4, len);
        return out;
    }

    private static void _unused(int ignored) {}
}
