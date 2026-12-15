package local.mike.pixel3controller;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;

import local.mike.pixel3controller.core.AudioStreamClient;

/**
 * Low-latency Android AudioTrack output sink that dynamically switches between
 * USAGE_MEDIA and USAGE_VOICE_COMMUNICATION when the remote streamKind changes.
 */
public final class AndroidAudioSink implements AudioStreamClient.AudioOutputSink {
    private final Object lock = new Object();
    private AudioTrack track;
    private int curRate = 0;
    private int curChannels = 0;
    private int curStreamKind = -1;
    private boolean closed = false;

    @Override
    public void onFormatChanged(int sampleRateHz, int channels, int streamKind) {
        synchronized (lock) {
            if (closed) return;
            if (track != null && curRate == sampleRateHz && curChannels == channels && curStreamKind == streamKind) {
                return;
            }
            releaseTrackLocked();
            curRate = sampleRateHz;
            curChannels = channels;
            curStreamKind = streamKind;
            track = buildTrack(sampleRateHz, channels, streamKind);
            if (track != null) {
                try {
                    track.play();
                } catch (Throwable t) {
                    releaseTrackLocked();
                }
            }
        }
    }

    @Override
    public void writePcm16(short[] pcm, int sampleCount, int sampleRateHz, int channels, int streamKind) {
        AudioTrack active;
        synchronized (lock) {
            if (closed) return;
            if (track == null || curRate != sampleRateHz || curChannels != channels || curStreamKind != streamKind) {
                onFormatChanged(sampleRateHz, channels, streamKind);
            }
            active = track;
        }
        if (active == null || sampleCount <= 0) return;
        try {
            int offset = 0;
            while (offset < sampleCount && !closed) {
                int written = active.write(pcm, offset, sampleCount - offset, AudioTrack.WRITE_BLOCKING);
                if (written <= 0) break;
                offset += written;
            }
        } catch (Throwable ignored) {}
    }

    @Override
    public void onIdle() {
        synchronized (lock) {
            releaseTrackLocked();
            curRate = 0;
            curChannels = 0;
            curStreamKind = -1;
        }
    }

    @Override
    public void close() {
        synchronized (lock) {
            closed = true;
            releaseTrackLocked();
        }
    }

    private void releaseTrackLocked() {
        AudioTrack t = track;
        track = null;
        if (t != null) {
            try { t.pause(); } catch (Throwable ignored) {}
            try { t.flush(); } catch (Throwable ignored) {}
            try { t.release(); } catch (Throwable ignored) {}
        }
    }

    private static AudioTrack buildTrack(int sampleRateHz, int channels, int streamKind) {
        int chMask = (channels == 2) ? AudioFormat.CHANNEL_OUT_STEREO : AudioFormat.CHANNEL_OUT_MONO;
        int minBuf = AudioTrack.getMinBufferSize(sampleRateHz, chMask, AudioFormat.ENCODING_PCM_16BIT);
        if (minBuf <= 0) minBuf = 4096;
        int bytesPer10ms = Math.max(160, (sampleRateHz / 100) * channels * 2);
        int bufBytes = Math.max(minBuf, bytesPer10ms * 4);

        boolean isCall = (streamKind == AudioStreamClient.STREAM_CALL);
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(isCall ? AudioAttributes.USAGE_VOICE_COMMUNICATION : AudioAttributes.USAGE_MEDIA)
                .setContentType(isCall ? AudioAttributes.CONTENT_TYPE_SPEECH : AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
        AudioFormat fmt = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(sampleRateHz)
                .setChannelMask(chMask)
                .build();

        try {
            AudioTrack t = new AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(bufBytes)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                    .build();
            if (t.getState() == AudioTrack.STATE_INITIALIZED) {
                return t;
            }
            t.release();
        } catch (Throwable ignored) {}

        try {
            AudioTrack fallback = new AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(Math.max(minBuf * 2, bufBytes))
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build();
            if (fallback.getState() == AudioTrack.STATE_INITIALIZED) {
                return fallback;
            }
            fallback.release();
        } catch (Throwable ignored) {}
        return null;
    }
}
