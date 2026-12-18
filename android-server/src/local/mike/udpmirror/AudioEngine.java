package local.mike.udpmirror;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Build;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.MulticastSocket;
import java.net.NetworkInterface;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Bidirectional low-latency audio engine supporting 3-mode routing
 * (SOURCE_ONLY, SYNC_BOTH, REMOTE_ONLY) independently for Media & Voice Calls,
 * with Android 12 Speaker-Pinned SyncDelay + Feedback Safety Guard and Android 13+ AudioPolicy loopback.
 */
public final class AudioEngine {
    public static final int MAGIC_AUDS = 0x41554453; // "AUDS"
    public static final int MAGIC_AUDU = 0x41554455; // "AUDU"
    public static final int HEADER_SIZE = 20;

    public static final int CODEC_PCM16 = 0;
    public static final int CODEC_IMA_ADPCM = 1;

    public static final int MODE_SOURCE_ONLY = 0;
    public static final int MODE_SYNC_BOTH = 1;
    public static final int MODE_REMOTE_ONLY = 2;

    public static final int BACKEND_NONE = 0;
    public static final int BACKEND_REMOTE_SUBMIX = 1;
    public static final int BACKEND_AUDIO_POLICY_DUP = 2;
    public static final int BACKEND_VOICE_DOWNLINK = 3;
    public static final int BACKEND_VOICE_CALL = 4;

    public static final int MIC_OFF = 0;
    public static final int MIC_SOFTWARE_INJECTOR = 1;
    public static final int MIC_BT_HFP_ACTIVE = 2;
    public static final int MIC_NONROOT_USE_BT_HFP = 3;

    public interface StatusListener {
        void onAudioStatusChanged();
    }

    private final AtomicBoolean running = new AtomicBoolean(true);
    private final Object stateLock = new Object();

    private final InetAddress udpDestAddr;
    private volatile int udpDestPort;
    private final DatagramSocket udpSocket;
    private volatile MulticastSocket multicastSocket;
    private volatile InetAddress multicastGroupAddr;
    private volatile int multicastPort;
    private final LocalServerSocket localAudioServer;
    private volatile LocalSocket localAudioClient;
    private volatile DataOutputStream localAudioOut;

    private final AudioManager audioManager;
    private final StatusListener statusListener;

    // Configured state
    private volatile int mediaMode = MODE_SOURCE_ONLY;
    private volatile int callMode = MODE_SOURCE_ONLY;
    private volatile int syncDelayMs = 25;
    private volatile boolean micUplinkEnabled = false;
    private volatile boolean preferPcm = false;
    private volatile boolean autoCallDetect = true;
    private volatile boolean preferBtHfp = false;
    private volatile boolean keepSystemAudioOnSource = false;

    // Runtime state
    private volatile boolean inCallDetected = false;
    private volatile int captureBackend = BACKEND_NONE;
    private volatile int micUplinkState = MIC_OFF;
    private volatile boolean syncFeedbackTripped = false;
    private volatile int configGeneration = 0;

    // Saved Android AudioManager state for clean restore
    private int savedVoiceCallVolume = -1;
    private boolean voiceCallMutedByUs = false;
    private boolean btScoStartedByUs = false;

    private static final int[] AUX_STREAMS = {
            AudioManager.STREAM_SYSTEM,
            AudioManager.STREAM_NOTIFICATION,
            AudioManager.STREAM_RING
    };
    private final Object auxMuteLock = new Object();
    private final Object teardownLock = new Object();
    private final int[] savedAuxVolumes = {-1, -1, -1};
    private final boolean[] auxMutedByUs = {false, false, false};

    private Thread workerThread;
    private Thread monitorThread;
    private Thread localAcceptThread;
    private Thread udpRxThread;

    // Active capture/playback objects (guarded by teardown in worker/stop)
    private volatile AudioRecord activeRecord;
    private volatile AudioTrack activeSyncTrack;
    private volatile Object activeAudioPolicy;
    private volatile AudioTrack activeInjectorTrack;
    private volatile Object activeInjectorPolicy;
    private volatile int activeInjectorRate = 16000;
    private volatile int activeInjectorChannels = 1;
    private boolean probedInjector = false;

    private int audioSeq = 0;
    private final long startMs = System.currentTimeMillis();

    public AudioEngine(
            InetAddress udpDestAddr,
            int udpDestPort,
            String localAudioSockName,
            boolean defaultPreferPcm,
            StatusListener listener
    ) throws IOException {
        this.udpDestAddr = udpDestAddr;
        this.udpDestPort = udpDestPort;
        this.preferPcm = defaultPreferPcm;
        this.statusListener = listener;

        AudioManager am = null;
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null) {
                am = (AudioManager) fc.getSystemService(Context.AUDIO_SERVICE);
            }
        } catch (Throwable ignored) {}
        this.audioManager = am;

        if (localAudioSockName != null && !localAudioSockName.isEmpty()) {
            this.localAudioServer = new LocalServerSocket(localAudioSockName);
            this.udpSocket = null;
        } else if (udpDestPort > 0 && udpDestAddr != null) {
            this.localAudioServer = null;
            this.udpSocket = new DatagramSocket();
            this.udpSocket.setSendBufferSize(256 * 1024);
            this.udpSocket.setReceiveBufferSize(256 * 1024);
            try {
                this.udpSocket.setTrafficClass(0x00); // AC_BE best-effort to avoid WMM AC_VO starving TCP ADB
            } catch (Throwable ignored) {}
        } else {
            this.localAudioServer = null;
            this.udpSocket = null;
        }
    }

    public void start() {
        if (localAudioServer != null) {
            localAcceptThread = new Thread(this::runLocalAcceptAndRxLoop, "aud-local-rx");
            localAcceptThread.setDaemon(true);
            localAcceptThread.start();
        } else if (udpSocket != null) {
            // Send an initial keepalive/hello packet so remote knows our UDP audio port for symmetric AUDU
            sendSilenceKeepaliveUdp();
            udpRxThread = new Thread(this::runUdpUplinkRxLoop, "aud-udp-rx");
            udpRxThread.setDaemon(true);
            udpRxThread.start();
        }

        monitorThread = new Thread(this::runCallAndBtMonitorLoop, "aud-mon");
        monitorThread.setDaemon(true);
        monitorThread.start();

        workerThread = new Thread(this::runAudioMainLoop, "aud-tx");
        workerThread.setDaemon(true);
        workerThread.setPriority(Thread.MAX_PRIORITY);
        workerThread.start();
    }

    public void setConfig(int newMediaMode, int newCallMode, int newSyncDelayMs, int flags) {
        int mMode = clampMode(newMediaMode);
        int cMode = clampMode(newCallMode);
        int dMs = Math.max(0, Math.min(150, newSyncDelayMs));
        boolean mic = (flags & 0x01) != 0;
        boolean pcm = (flags & 0x02) != 0;
        boolean autoCall = (flags & 0x04) != 0;
        boolean btHfp = (flags & 0x08) != 0;
        boolean keepSys = (flags & 0x10) != 0;

        boolean reconfig = false;
        boolean needMicKeepalive = false;
        boolean shouldRestoreIfIdle;
        synchronized (stateLock) {
            if (this.mediaMode != mMode
                    || this.callMode != cMode
                    || this.autoCallDetect != autoCall
                    || this.keepSystemAudioOnSource != keepSys
                    || this.syncFeedbackTripped) {
                reconfig = true;
            }
            if (!this.micUplinkEnabled && mic) {
                needMicKeepalive = true;
            }
            this.mediaMode = mMode;
            this.callMode = cMode;
            this.syncDelayMs = dMs;
            this.micUplinkEnabled = mic;
            this.preferPcm = pcm;
            this.autoCallDetect = autoCall;
            this.preferBtHfp = btHfp;
            this.keepSystemAudioOnSource = keepSys;
            this.syncFeedbackTripped = false;
            if (reconfig) {
                this.configGeneration++;
            }
            refreshMicAndBtStateLocked();
            boolean callActiveNow = autoCall && inCallDetected;
            int effModeNow = callActiveNow ? cMode : mMode;
            shouldRestoreIfIdle = captureBackend == BACKEND_NONE
                    && (!running.get() || callActiveNow || effModeNow != MODE_REMOTE_ONLY || keepSys);
            stateLock.notifyAll();
        }
        if (reconfig) {
            stopActiveRecordQuietly();
        }
        if (needMicKeepalive && udpSocket != null) {
            Thread ka = new Thread(this::sendSilenceKeepaliveUdp, "aud-mic-ka");
            ka.setDaemon(true);
            ka.start();
        }
        if (shouldRestoreIfIdle) {
            restoreAuxiliarySourceStreams();
        }
        notifyStatusChanged();
    }

    public void setUnicastPort(int port) {
        if (port > 0) {
            this.udpDestPort = port;
            if (udpSocket != null) {
                Thread ka = new Thread(this::sendSilenceKeepaliveUdp, "aud-uni-ka");
                ka.setDaemon(true);
                ka.start();
            }
        }
    }

    private void stopActiveRecordQuietly() {
        AudioRecord rec = activeRecord;
        if (rec != null) {
            try { rec.stop(); } catch (Throwable ignored) {}
        }
    }

    public void setSyncDelayMs(int delayMs) {
        synchronized (stateLock) {
            this.syncDelayMs = Math.max(0, Math.min(150, delayMs));
        }
        notifyStatusChanged();
    }

    public int getMediaMode() { return mediaMode; }
    public int getCallMode() { return callMode; }
    public boolean isInCallDetected() { return inCallDetected; }
    public int getMicUplinkState() { return micUplinkState; }
    public boolean isSyncFeedbackTripped() { return syncFeedbackTripped; }
    public int getCaptureBackend() { return captureBackend; }
    public int getSyncDelayMs() { return syncDelayMs; }
    public boolean isKeepSystemAudioOnSource() { return keepSystemAudioOnSource; }

    public int getEffectiveMode() {
        return (autoCallDetect && inCallDetected) ? callMode : mediaMode;
    }

    public void stopAndRestore() {
        if (!running.getAndSet(false)) {
            return;
        }
        synchronized (stateLock) {
            configGeneration++;
            stateLock.notifyAll();
        }
        teardownCaptureObjects();
        if (workerThread != null && workerThread != Thread.currentThread()) {
            try { workerThread.join(150L); } catch (InterruptedException ignored) {}
        }
        restoreVoiceCallVolume();
        restoreAuxiliarySourceStreams();
        stopBtScoIfStarted();
        releaseInjectorObjects();
        if (localAudioClient != null) {
            try { localAudioClient.close(); } catch (Throwable ignored) {}
        }
        if (localAudioServer != null) {
            try { localAudioServer.close(); } catch (Throwable ignored) {}
        }
        if (udpSocket != null) {
            try { udpSocket.close(); } catch (Throwable ignored) {}
        }
        clearMulticastTarget();
    }

    public synchronized boolean setMulticastTarget(InetAddress group, int port) {
        clearMulticastTarget();
        if (group == null || port <= 0) return false;
        try {
            MulticastSocket ms = new MulticastSocket();
            ms.setTimeToLive(1);
            ms.setSendBufferSize(256 * 1024);
            try { ms.setTrafficClass(0x00); } catch (Throwable ignored) {}
            NetworkInterface wlan = UdpPacketizer.findWlanInterface();
            if (wlan != null) {
                try { ms.setNetworkInterface(wlan); } catch (Throwable ignored) {}
            }
            this.multicastSocket = ms;
            this.multicastGroupAddr = group;
            this.multicastPort = port;
            return true;
        } catch (IOException io) {
            System.err.println("AudioEngine multicast init error: " + io.getMessage());
            clearMulticastTarget();
            return false;
        }
    }

    public synchronized void clearMulticastTarget() {
        MulticastSocket old = this.multicastSocket;
        this.multicastSocket = null;
        this.multicastGroupAddr = null;
        this.multicastPort = 0;
        if (old != null) {
            try { old.close(); } catch (Throwable ignored) {}
        }
    }

    private static int clampMode(int m) {
        return (m < 0 || m > 2) ? MODE_SOURCE_ONLY : m;
    }

    private void notifyStatusChanged() {
        if (statusListener != null && running.get()) {
            statusListener.onAudioStatusChanged();
        }
    }

    private boolean querySystemInCall() {
        if (audioManager == null) return false;
        try {
            int mode = audioManager.getMode();
            return mode == AudioManager.MODE_IN_CALL || mode == AudioManager.MODE_IN_COMMUNICATION;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private boolean isBluetoothHfpConnected() {
        if (audioManager == null) return false;
        try {
            if (audioManager.isBluetoothScoOn()) return true;
            AudioDeviceInfo[] devs = audioManager.getDevices(AudioManager.GET_DEVICES_OUTPUTS);
            if (devs != null) {
                for (AudioDeviceInfo d : devs) {
                    if (d.getType() == AudioDeviceInfo.TYPE_BLUETOOTH_SCO) {
                        return true;
                    }
                }
            }
        } catch (Throwable ignored) {}
        return false;
    }

    private void refreshMicAndBtStateLocked() {
        if (!micUplinkEnabled) {
            micUplinkState = MIC_OFF;
            if (btScoStartedByUs) {
                stopBtScoIfStarted();
            }
            return;
        }
        if (!probedInjector) {
            probedInjector = true;
            activeInjectorTrack = tryCreateSoftwareInjectorTrack();
        }
        if (activeInjectorTrack != null) {
            micUplinkState = MIC_SOFTWARE_INJECTOR;
            return;
        }
        if (preferBtHfp && audioManager != null && !btScoStartedByUs) {
            try {
                audioManager.startBluetoothSco();
                audioManager.setBluetoothScoOn(true);
                btScoStartedByUs = true;
            } catch (Throwable ignored) {}
        }
        if (isBluetoothHfpConnected()) {
            micUplinkState = MIC_BT_HFP_ACTIVE;
        } else {
            micUplinkState = MIC_NONROOT_USE_BT_HFP;
        }
    }

    private void runCallAndBtMonitorLoop() {
        while (running.get()) {
            try {
                Thread.sleep(250L);
            } catch (InterruptedException e) {
                break;
            }
            boolean callNow = querySystemInCall();
            boolean changed = false;
            synchronized (stateLock) {
                if (callNow != inCallDetected) {
                    inCallDetected = callNow;
                    if (autoCallDetect) {
                        configGeneration++;
                        stateLock.notifyAll();
                    }
                    changed = true;
                }
                int oldMicState = micUplinkState;
                refreshMicAndBtStateLocked();
                if (micUplinkState != oldMicState) {
                    changed = true;
                }
            }
            if (changed) {
                notifyStatusChanged();
            }
        }
    }

    private void runAudioMainLoop() {
        while (running.get()) {
            final int genSnapshot;
            final int effMode;
            final boolean callActive;
            synchronized (stateLock) {
                while (running.get() && getEffectiveMode() == MODE_SOURCE_ONLY) {
                    captureBackend = BACKEND_NONE;
                    restoreVoiceCallVolume();
                    restoreAuxiliarySourceStreams();
                    try {
                        stateLock.wait(500L);
                    } catch (InterruptedException ignored) {
                        break;
                    }
                }
                if (!running.get()) break;
                genSnapshot = configGeneration;
                effMode = getEffectiveMode();
                callActive = autoCallDetect && inCallDetected;
            }

            try {
                runCaptureSession(genSnapshot, effMode, callActive);
            } catch (Throwable t) {
                System.err.println("AudioEngine session error: " + t.getMessage());
                captureBackend = BACKEND_NONE;
                notifyStatusChanged();
                try {
                    Thread.sleep(400L);
                } catch (InterruptedException ignored) {
                    break;
                }
            } finally {
                teardownCaptureObjects();
                captureBackend = BACKEND_NONE;
                boolean callNow = autoCallDetect && inCallDetected;
                if (!running.get()
                        || getEffectiveMode() != MODE_REMOTE_ONLY
                        || callNow
                        || keepSystemAudioOnSource) {
                    restoreVoiceCallVolume();
                    restoreAuxiliarySourceStreams();
                }
            }
        }
    }

    private static final class CaptureSetup {
        AudioRecord record;
        Object audioPolicy;
        int sampleRate;
        int channels;
        int backend;
        boolean usingPolicyDup;
    }

    private void runCaptureSession(int genSnapshot, int effMode, boolean callActive) {
        CaptureSetup setup = openBestCapture(effMode, callActive);
        if (setup == null || setup.record == null) {
            captureBackend = BACKEND_NONE;
            restoreVoiceCallVolume();
            restoreAuxiliarySourceStreams();
            notifyStatusChanged();
            synchronized (stateLock) {
                if (running.get() && configGeneration == genSnapshot) {
                    try { stateLock.wait(600L); } catch (InterruptedException ignored) {}
                }
            }
            return;
        }

        activeRecord = setup.record;
        activeAudioPolicy = setup.audioPolicy;
        captureBackend = setup.backend;
        notifyStatusChanged();

        // Manage source speaker volume when offloading/syncing
        boolean needLocalSpeakerLoopback = false;
        if (callActive) {
            restoreAuxiliarySourceStreams();
            if (effMode == MODE_REMOTE_ONLY) {
                muteVoiceCallVolume();
            } else {
                restoreVoiceCallVolume();
            }
            if (effMode == MODE_SYNC_BOTH && setup.backend == BACKEND_REMOTE_SUBMIX) {
                needLocalSpeakerLoopback = true;
            }
        } else {
            restoreVoiceCallVolume();
            if (effMode == MODE_REMOTE_ONLY && !keepSystemAudioOnSource) {
                muteAuxiliarySourceStreams();
            } else {
                restoreAuxiliarySourceStreams();
            }
            if (effMode == MODE_SYNC_BOTH && !setup.usingPolicyDup) {
                needLocalSpeakerLoopback = true;
            }
        }

        AudioTrack syncTrack = null;
        if (needLocalSpeakerLoopback && !syncFeedbackTripped) {
            syncTrack = openSpeakerPinnedTrack(setup.sampleRate, setup.channels);
            activeSyncTrack = syncTrack;
        }

        final int sampleRate = setup.sampleRate;
        final int channels = setup.channels;
        final int framesPerBlock = Math.max(80, sampleRate / 100); // 10ms
        final int samplesPerBlock = framesPerBlock * channels;
        final int pcmBytesPerBlock = samplesPerBlock * 2;

        final short[] pcm = new short[samplesPerBlock];
        final byte[] txPkt = new byte[HEADER_SIZE + Math.max(pcmBytesPerBlock, ImaAdpcm.maxEncodedBytes(framesPerBlock, channels) + 16)];

        // Pre-allocated delay ring (up to 200ms) for Android 12 SYNC_BOTH speaker alignment
        final int maxDelayBlocks = 22;
        final byte[][] delayRing = new byte[maxDelayBlocks][pcmBytesPerBlock];
        int delayWriteIdx = 0;
        int bufferedDelayBlocks = 0;

        // Feedback safety guard state
        int feedbackHotFrames = 0;
        double lastPlayedRms = 0.0;

        try {
            setup.record.startRecording();
            if (syncTrack != null) {
                syncTrack.play();
            }
        } catch (Throwable t) {
            System.err.println("AudioRecord/Track start error: " + t.getMessage());
            return;
        }

        while (running.get() && configGeneration == genSnapshot) {
            int readSamples = readExactShorts(setup.record, pcm, samplesPerBlock, genSnapshot);
            if (readSamples <= 0) {
                break;
            }
            int readFrames = readSamples / channels;
            if (readFrames <= 0) continue;

            // Compute RMS and detect silence
            long sumSq = 0;
            for (int i = 0; i < readSamples; i++) {
                int s = pcm[i];
                sumSq += (long) s * s;
            }
            double rms = Math.sqrt((double) sumSq / readSamples);
            boolean isSilence = rms < 6.0;

            // Send to remote host
            boolean usePcmNow = preferPcm || (localAudioOut != null);
            int payloadLen;
            int codecId;
            if (usePcmNow) {
                codecId = CODEC_PCM16;
                payloadLen = readSamples * 2;
                for (int i = 0; i < readSamples; i++) {
                    short s = pcm[i];
                    txPkt[HEADER_SIZE + i * 2] = (byte) (s & 0xFF);
                    txPkt[HEADER_SIZE + i * 2 + 1] = (byte) ((s >>> 8) & 0xFF);
                }
            } else {
                codecId = CODEC_IMA_ADPCM;
                payloadLen = ImaAdpcm.encodeBlock(pcm, readFrames, channels, txPkt, HEADER_SIZE);
            }

            int streamKind = callActive ? 1 : 0;
            int pktFlags = (isSilence ? 0x01 : 0) | ((effMode == MODE_REMOTE_ONLY) ? 0x02 : 0);
            writeAudioHeader(
                    txPkt,
                    MAGIC_AUDS,
                    ++audioSeq,
                    (int) (System.currentTimeMillis() - startMs),
                    codecId,
                    channels,
                    sampleRate / 100,
                    payloadLen,
                    streamKind,
                    pktFlags
            );
            sendAudioPacket(txPkt, HEADER_SIZE + payloadLen);

            // Handle local speaker sync playback on Android 11-12 if active
            if (syncTrack != null && !syncFeedbackTripped) {
                if (rms > 24000.0 && lastPlayedRms > 1200.0) {
                    feedbackHotFrames++;
                    if (feedbackHotFrames >= 18) {
                        syncFeedbackTripped = true;
                        System.err.println("AudioEngine Feedback Safety Guard tripped — muting local speaker loopback");
                        try { syncTrack.stop(); syncTrack.release(); } catch (Throwable ignored) {}
                        activeSyncTrack = null;
                        syncTrack = null;
                        notifyStatusChanged();
                        continue;
                    }
                } else {
                    feedbackHotFrames = Math.max(0, feedbackHotFrames - 1);
                }

                byte[] slot = delayRing[delayWriteIdx];
                for (int i = 0; i < readSamples; i++) {
                    short s = pcm[i];
                    slot[i * 2] = (byte) (s & 0xFF);
                    slot[i * 2 + 1] = (byte) ((s >>> 8) & 0xFF);
                }
                delayWriteIdx = (delayWriteIdx + 1) % maxDelayBlocks;
                if (bufferedDelayBlocks < maxDelayBlocks) {
                    bufferedDelayBlocks++;
                }

                int targetDelayBlocks = Math.max(0, Math.min(maxDelayBlocks - 1, (syncDelayMs + 5) / 10));
                if (bufferedDelayBlocks > targetDelayBlocks) {
                    int playIdx = (delayWriteIdx - 1 - targetDelayBlocks + maxDelayBlocks) % maxDelayBlocks;
                    int written = syncTrack.write(delayRing[playIdx], 0, readSamples * 2, AudioTrack.WRITE_NON_BLOCKING);
                    if (written >= 0) {
                        lastPlayedRms = rms;
                    }
                }
            }
        }
    }

    private int readExactShorts(AudioRecord rec, short[] dst, int targetShorts, int genSnapshot) {
        int off = 0;
        while (off < targetShorts && running.get() && configGeneration == genSnapshot) {
            int n = rec.read(dst, off, targetShorts - off);
            if (n > 0) {
                off += n;
            } else if (n == 0) {
                try { Thread.sleep(2L); } catch (InterruptedException ignored) { break; }
            } else {
                return off > 0 ? off : -1;
            }
        }
        return (running.get() && configGeneration == genSnapshot) ? off : -1;
    }

    private CaptureSetup openBestCapture(int effMode, boolean callActive) {
        // 1. Android 13+ SYNC_BOTH for media uses AudioPolicy ROUTE_FLAG_LOOP_BACK_RENDER
        if (effMode == MODE_SYNC_BOTH && !callActive && Build.VERSION.SDK_INT >= 33) {
            CaptureSetup policySetup = tryOpenAndroid13PlaybackDup();
            if (policySetup != null) {
                return policySetup;
            }
        }

        // 2. Determine preferred AudioSource order
        int[] sources;
        if (callActive) {
            sources = new int[]{
                    MediaRecorder.AudioSource.VOICE_DOWNLINK,
                    MediaRecorder.AudioSource.VOICE_CALL,
                    MediaRecorder.AudioSource.REMOTE_SUBMIX
            };
        } else {
            sources = new int[]{MediaRecorder.AudioSource.REMOTE_SUBMIX};
        }

        int[][] formats = {
                {48000, 2, AudioFormat.CHANNEL_IN_STEREO},
                {48000, 1, AudioFormat.CHANNEL_IN_MONO},
                {16000, 1, AudioFormat.CHANNEL_IN_MONO},
                {8000, 1, AudioFormat.CHANNEL_IN_MONO}
        };

        for (int src : sources) {
            for (int[] f : formats) {
                AudioRecord rec = tryCreateAudioRecord(src, f[0], f[2]);
                if (rec != null) {
                    CaptureSetup cs = new CaptureSetup();
                    cs.record = rec;
                    cs.sampleRate = f[0];
                    cs.channels = f[1];
                    cs.usingPolicyDup = false;
                    if (src == MediaRecorder.AudioSource.VOICE_DOWNLINK) {
                        cs.backend = BACKEND_VOICE_DOWNLINK;
                    } else if (src == MediaRecorder.AudioSource.VOICE_CALL) {
                        cs.backend = BACKEND_VOICE_CALL;
                    } else {
                        cs.backend = BACKEND_REMOTE_SUBMIX;
                    }
                    return cs;
                }
            }
        }
        return null;
    }

    private AudioRecord tryCreateAudioRecord(int source, int rate, int chMask) {
        int minBuf = AudioRecord.getMinBufferSize(rate, chMask, AudioFormat.ENCODING_PCM_16BIT);
        if (minBuf <= 0) return null;
        int bufBytes = Math.max(minBuf * 2, (rate / 25) * 4);

        try {
            AudioFormat fmt = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(rate)
                    .setChannelMask(chMask)
                    .build();
            AudioRecord.Builder builder = new AudioRecord.Builder()
                    .setAudioSource(source)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(bufBytes);
            if (Build.VERSION.SDK_INT >= 31) {
                builder.setContext(FakeContext.get());
            }
            AudioRecord rec = builder.build();
            if (rec.getState() == AudioRecord.STATE_INITIALIZED) {
                return rec;
            }
            rec.release();
        } catch (Throwable t) {
            // Try Workarounds fallback if Builder failed due to Attribution/Context check
        }

        try {
            AudioRecord rec = new AudioRecord(source, rate, chMask, AudioFormat.ENCODING_PCM_16BIT, bufBytes);
            if (rec.getState() == AudioRecord.STATE_INITIALIZED) {
                return rec;
            }
            rec.release();
        } catch (Throwable ignored) {}
        return null;
    }

    private CaptureSetup tryOpenAndroid13PlaybackDup() {
        try {
            Class<?> ruleCls = Class.forName("android.media.audiopolicy.AudioMixingRule");
            Class<?> ruleBuilderCls = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
            Object ruleBuilder = ruleBuilderCls.getConstructor().newInstance();

            int mixRolePlayers = ruleCls.getField("MIX_ROLE_PLAYERS").getInt(null);
            ruleBuilderCls.getMethod("setTargetMixRole", int.class).invoke(ruleBuilder, mixRolePlayers);

            int ruleMatchUsage = ruleCls.getField("RULE_MATCH_ATTRIBUTE_USAGE").getInt(null);
            Method addMixRule = ruleBuilderCls.getMethod("addMixRule", int.class, Object.class);
            int[] usages = {
                    AudioAttributes.USAGE_MEDIA,
                    AudioAttributes.USAGE_GAME,
                    AudioAttributes.USAGE_UNKNOWN,
                    AudioAttributes.USAGE_VOICE_COMMUNICATION
            };
            for (int u : usages) {
                AudioAttributes attrs = new AudioAttributes.Builder().setUsage(u).build();
                addMixRule.invoke(ruleBuilder, ruleMatchUsage, attrs);
            }
            try {
                ruleBuilderCls.getMethod("voiceCommunicationCaptureAllowed", boolean.class).invoke(ruleBuilder, true);
            } catch (Throwable ignored) {}
            Object rule = ruleBuilderCls.getMethod("build").invoke(ruleBuilder);

            Class<?> mixCls = Class.forName("android.media.audiopolicy.AudioMix");
            Class<?> mixBuilderCls = Class.forName("android.media.audiopolicy.AudioMix$Builder");
            Object mixBuilder = mixBuilderCls.getConstructor(ruleCls).newInstance(rule);

            AudioFormat fmt = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(48000)
                    .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                    .build();
            mixBuilderCls.getMethod("setFormat", AudioFormat.class).invoke(mixBuilder, fmt);

            int loopBack = mixCls.getField("ROUTE_FLAG_LOOP_BACK").getInt(null);
            int loopBackRender = mixCls.getField("ROUTE_FLAG_LOOP_BACK_RENDER").getInt(null);
            mixBuilderCls.getMethod("setRouteFlags", int.class).invoke(mixBuilder, loopBack | loopBackRender);
            Object mix = mixBuilderCls.getMethod("build").invoke(mixBuilder);

            Class<?> policyCls = Class.forName("android.media.audiopolicy.AudioPolicy");
            Class<?> policyBuilderCls = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
            Object policyBuilder = policyBuilderCls.getConstructor(Context.class).newInstance(FakeContext.get());
            policyBuilderCls.getMethod("addMix", mixCls).invoke(policyBuilder, mix);
            Object policy = policyBuilderCls.getMethod("build").invoke(policyBuilder);

            int res = registerAudioPolicyCompat(policyCls, policy);
            if (res != 0) {
                return null;
            }

            Method createSink = policyCls.getMethod("createAudioRecordSink", mixCls);
            AudioRecord rec = (AudioRecord) createSink.invoke(policy, mix);
            if (rec != null && rec.getState() == AudioRecord.STATE_INITIALIZED) {
                CaptureSetup cs = new CaptureSetup();
                cs.record = rec;
                cs.audioPolicy = policy;
                cs.sampleRate = 48000;
                cs.channels = 2;
                cs.backend = BACKEND_AUDIO_POLICY_DUP;
                cs.usingPolicyDup = true;
                return cs;
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private AudioTrack openSpeakerPinnedTrack(int sampleRate, int channels) {
        if (audioManager == null) return null;
        try {
            AudioDeviceInfo speakerDev = null;
            AudioDeviceInfo[] outputs = audioManager.getDevices(AudioManager.GET_DEVICES_OUTPUTS);
            if (outputs != null) {
                for (AudioDeviceInfo d : outputs) {
                    if (d.getType() == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER) {
                        speakerDev = d;
                        break;
                    }
                }
            }
            if (speakerDev == null) {
                return null;
            }
            int chMask = channels == 2 ? AudioFormat.CHANNEL_OUT_STEREO : AudioFormat.CHANNEL_OUT_MONO;
            int minBuf = AudioTrack.getMinBufferSize(sampleRate, chMask, AudioFormat.ENCODING_PCM_16BIT);
            AudioAttributes attrs = new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build();
            AudioFormat fmt = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(chMask)
                    .build();
            AudioTrack track = new AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(Math.max(minBuf * 2, 4096))
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                    .build();
            if (track.getState() == AudioTrack.STATE_INITIALIZED) {
                track.setPreferredDevice(speakerDev);
                return track;
            }
            track.release();
        } catch (Throwable t) {
            System.err.println("openSpeakerPinnedTrack error: " + t.getMessage());
        }
        return null;
    }

    private AudioTrack tryCreateSoftwareInjectorTrack() {
        try {
            Class<?> ruleCls = Class.forName("android.media.audiopolicy.AudioMixingRule");
            Class<?> ruleBuilderCls = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
            Object ruleBuilder = ruleBuilderCls.getConstructor().newInstance();
            int mixRoleInjector = ruleCls.getField("MIX_ROLE_INJECTOR").getInt(null);
            ruleBuilderCls.getMethod("setTargetMixRole", int.class).invoke(ruleBuilder, mixRoleInjector);
            int matchCaptureSource = ruleCls.getField("RULE_MATCH_ATTRIBUTE_CAPTURE_PRESET").getInt(null);
            AudioAttributes.Builder attrBuilder = new AudioAttributes.Builder();
            AudioAttributes.Builder.class.getMethod("setInternalCapturePreset", int.class)
                    .invoke(attrBuilder, MediaRecorder.AudioSource.MIC);
            AudioAttributes micAttr = attrBuilder.build();
            ruleBuilderCls.getMethod("addMixRule", int.class, Object.class).invoke(ruleBuilder, matchCaptureSource, micAttr);
            Object rule = ruleBuilderCls.getMethod("build").invoke(ruleBuilder);

            Class<?> mixCls = Class.forName("android.media.audiopolicy.AudioMix");
            Class<?> mixBuilderCls = Class.forName("android.media.audiopolicy.AudioMix$Builder");
            Object mixBuilder = mixBuilderCls.getConstructor(ruleCls).newInstance(rule);
            AudioFormat fmt = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(16000)
                    .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                    .build();
            mixBuilderCls.getMethod("setFormat", AudioFormat.class).invoke(mixBuilder, fmt);
            int loopBack = mixCls.getField("ROUTE_FLAG_LOOP_BACK").getInt(null);
            mixBuilderCls.getMethod("setRouteFlags", int.class).invoke(mixBuilder, loopBack);
            Object mix = mixBuilderCls.getMethod("build").invoke(mixBuilder);

            Class<?> policyCls = Class.forName("android.media.audiopolicy.AudioPolicy");
            Class<?> policyBuilderCls = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
            Object policyBuilder = policyBuilderCls.getConstructor(Context.class).newInstance(FakeContext.get());
            policyBuilderCls.getMethod("addMix", mixCls).invoke(policyBuilder, mix);
            Object policy = policyBuilderCls.getMethod("build").invoke(policyBuilder);

            int res = registerAudioPolicyCompat(policyCls, policy);
            if (res == 0) {
                AudioTrack inj = (AudioTrack) policyCls.getMethod("createAudioTrackSource", mixCls).invoke(policy, mix);
                if (inj != null && inj.getState() == AudioTrack.STATE_INITIALIZED) {
                    activeInjectorPolicy = policy;
                    activeInjectorRate = 16000;
                    activeInjectorChannels = 1;
                    inj.play();
                    return inj;
                }
                unregisterAudioPolicyCompat(policy);
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private int registerAudioPolicyCompat(Class<?> policyCls, Object policy) throws Exception {
        try {
            Method regStatic = AudioManager.class.getDeclaredMethod("registerAudioPolicyStatic", policyCls);
            regStatic.setAccessible(true);
            return (Integer) regStatic.invoke(null, policy);
        } catch (Throwable ignored) {}
        if (audioManager != null) {
            try {
                Method regInst = AudioManager.class.getMethod("registerAudioPolicy", policyCls);
                return (Integer) regInst.invoke(audioManager, policy);
            } catch (Throwable ignored) {}
        }
        return -1;
    }

    private void unregisterAudioPolicyCompat(Object pol) {
        if (pol == null) return;
        try {
            Class<?> policyCls = Class.forName("android.media.audiopolicy.AudioPolicy");
            if (audioManager != null) {
                try {
                    Method unregAsync = AudioManager.class.getDeclaredMethod("unregisterAudioPolicyAsync", policyCls);
                    unregAsync.setAccessible(true);
                    unregAsync.invoke(audioManager, pol);
                    return;
                } catch (Throwable ignored) {}
                try {
                    Method unregSync = AudioManager.class.getMethod("unregisterAudioPolicy", policyCls);
                    unregSync.invoke(audioManager, pol);
                    return;
                } catch (Throwable ignored) {}
            }
            Method unregSelf = policyCls.getDeclaredMethod("unregisterAudioPolicyAsync");
            unregSelf.setAccessible(true);
            unregSelf.invoke(pol);
        } catch (Throwable ignored) {}
    }

    private void releaseInjectorObjects() {
        AudioTrack inj = activeInjectorTrack;
        activeInjectorTrack = null;
        if (inj != null) {
            try { inj.stop(); } catch (Throwable ignored) {}
            try { inj.release(); } catch (Throwable ignored) {}
        }
        Object injPol = activeInjectorPolicy;
        activeInjectorPolicy = null;
        unregisterAudioPolicyCompat(injPol);
    }

    private void teardownCaptureObjects() {
        synchronized (teardownLock) {
            AudioRecord rec = activeRecord;
            activeRecord = null;
            if (rec != null) {
                try { rec.stop(); } catch (Throwable ignored) {}
                try { rec.release(); } catch (Throwable ignored) {}
            }

            AudioTrack sync = activeSyncTrack;
            activeSyncTrack = null;
            if (sync != null) {
                try { sync.stop(); } catch (Throwable ignored) {}
                try { sync.release(); } catch (Throwable ignored) {}
            }

            Object pol = activeAudioPolicy;
            activeAudioPolicy = null;
            unregisterAudioPolicyCompat(pol);
        }
    }

    private synchronized void muteVoiceCallVolume() {
        if (audioManager == null || voiceCallMutedByUs) return;
        try {
            savedVoiceCallVolume = audioManager.getStreamVolume(AudioManager.STREAM_VOICE_CALL);
            audioManager.setStreamVolume(AudioManager.STREAM_VOICE_CALL, 0, 0);
            audioManager.setSpeakerphoneOn(false);
            voiceCallMutedByUs = true;
        } catch (Throwable ignored) {}
    }

    private synchronized void restoreVoiceCallVolume() {
        if (audioManager == null || !voiceCallMutedByUs) return;
        try {
            if (savedVoiceCallVolume >= 0) {
                audioManager.setStreamVolume(AudioManager.STREAM_VOICE_CALL, savedVoiceCallVolume, 0);
            }
        } catch (Throwable ignored) {}
        voiceCallMutedByUs = false;
        savedVoiceCallVolume = -1;
    }

    public void muteAuxiliarySourceStreams() {
        if (audioManager == null) return;
        synchronized (auxMuteLock) {
            // Snapshot ALL stream volumes BEFORE muting any stream (Android 12 aliases STREAM_RING/NOTIFICATION/SYSTEM)
            int[] snapshot = new int[AUX_STREAMS.length];
            Arrays.fill(snapshot, -1);
            for (int i = 0; i < AUX_STREAMS.length; i++) {
                if (auxMutedByUs[i]) continue;
                try {
                    snapshot[i] = audioManager.getStreamVolume(AUX_STREAMS[i]);
                } catch (Throwable ignored) {
                    // Guard per-stream
                }
            }

            for (int i = 0; i < AUX_STREAMS.length; i++) {
                if (auxMutedByUs[i] || snapshot[i] <= 0) continue;
                int stream = AUX_STREAMS[i];
                try {
                    audioManager.setStreamVolume(stream, 0, 0);
                    savedAuxVolumes[i] = snapshot[i];
                    auxMutedByUs[i] = true;
                } catch (Throwable ignored) {
                    // Guard per-stream (e.g., SecurityException under DND on STREAM_RING)
                }
            }
        }
    }

    public void restoreAuxiliarySourceStreams() {
        if (audioManager == null) return;
        synchronized (auxMuteLock) {
            // Restore in reverse order (STREAM_RING -> STREAM_NOTIFICATION -> STREAM_SYSTEM)
            // so Android 12 stream aliasing restores full speaker volume cleanly.
            for (int i = AUX_STREAMS.length - 1; i >= 0; i--) {
                if (!auxMutedByUs[i]) continue;
                int stream = AUX_STREAMS[i];
                int saved = savedAuxVolumes[i];
                try {
                    if (saved >= 0 && audioManager.getStreamVolume(stream) != saved) {
                        audioManager.setStreamVolume(stream, saved, 0);
                    }
                } catch (Throwable ignored) {
                    // Guard per-stream so one failure doesn't block restoring other streams
                } finally {
                    auxMutedByUs[i] = false;
                    savedAuxVolumes[i] = -1;
                }
            }
        }
    }

    private synchronized void stopBtScoIfStarted() {
        if (!btScoStartedByUs || audioManager == null) return;
        try {
            audioManager.setBluetoothScoOn(false);
            audioManager.stopBluetoothSco();
        } catch (Throwable ignored) {}
        btScoStartedByUs = false;
    }

    private void sendAudioPacket(byte[] buf, int totalLen) {
        DataOutputStream lOut = localAudioOut;
        if (lOut != null) {
            try {
                synchronized (lOut) {
                    lOut.write(buf, 0, totalLen);
                    lOut.flush();
                }
            } catch (IOException ignored) {
                localAudioOut = null;
            }
            return;
        }
        MulticastSocket ms = multicastSocket;
        InetAddress mAddr = multicastGroupAddr;
        int mPort = multicastPort;
        if (ms != null && mAddr != null && mPort > 0) {
            try {
                ms.send(new DatagramPacket(buf, totalLen, mAddr, mPort));
            } catch (IOException ignored) {}
            return;
        }
        if (udpSocket != null && udpDestAddr != null && udpDestPort > 0) {
            try {
                DatagramPacket pkt = new DatagramPacket(buf, totalLen, udpDestAddr, udpDestPort);
                udpSocket.send(pkt);
            } catch (IOException ignored) {}
        }
    }

    private void sendSilenceKeepaliveUdp() {
        if (udpSocket == null || udpDestAddr == null || udpDestPort <= 0) return;
        byte[] pkt = new byte[HEADER_SIZE];
        writeAudioHeader(pkt, MAGIC_AUDS, 0, 0, CODEC_PCM16, 2, 480, 0, 0, 0x01);
        try {
            udpSocket.send(new DatagramPacket(pkt, pkt.length, udpDestAddr, udpDestPort));
        } catch (IOException ignored) {}
    }

    private void runLocalAcceptAndRxLoop() {
        while (running.get() && localAudioServer != null) {
            try {
                localAudioClient = localAudioServer.accept();
                localAudioOut = new DataOutputStream(new BufferedOutputStream(localAudioClient.getOutputStream(), 16 * 1024));
                DataInputStream in = new DataInputStream(new BufferedInputStream(localAudioClient.getInputStream(), 16 * 1024));
                byte[] hdr = new byte[HEADER_SIZE];
                byte[] payload = new byte[4096];
                short[] pcmScratch = new short[2048];
                while (running.get()) {
                    in.readFully(hdr);
                    int magic = readIntBE(hdr, 0);
                    if (magic != MAGIC_AUDU) break;
                    int codec = hdr[12] & 0xFF;
                    int ch = Math.max(1, Math.min(2, hdr[13] & 0xFF));
                    int plen = ((hdr[16] & 0xFF) << 8) | (hdr[17] & 0xFF);
                    if (plen > payload.length) {
                        payload = new byte[plen];
                    }
                    if (plen > 0) {
                        in.readFully(payload, 0, plen);
                    }
                    handleIncomingUplink(codec, ch, payload, plen, pcmScratch);
                }
            } catch (EOFException ignored) {
            } catch (Throwable ignored) {
            } finally {
                localAudioOut = null;
                LocalSocket c = localAudioClient;
                localAudioClient = null;
                if (c != null) {
                    try { c.close(); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private void runUdpUplinkRxLoop() {
        byte[] pkt = new byte[2048];
        byte[] payload = new byte[2048];
        short[] pcmScratch = new short[2048];
        DatagramPacket dp = new DatagramPacket(pkt, pkt.length);
        while (running.get() && udpSocket != null && !udpSocket.isClosed()) {
            try {
                udpSocket.receive(dp);
                int len = dp.getLength();
                if (len < HEADER_SIZE) continue;
                int magic = readIntBE(pkt, 0);
                if (magic != MAGIC_AUDU) continue;
                int codec = pkt[12] & 0xFF;
                int ch = Math.max(1, Math.min(2, pkt[13] & 0xFF));
                int plen = ((pkt[16] & 0xFF) << 8) | (pkt[17] & 0xFF);
                if (plen > 0 && HEADER_SIZE + plen <= len) {
                    System.arraycopy(pkt, HEADER_SIZE, payload, 0, plen);
                    handleIncomingUplink(codec, ch, payload, plen, pcmScratch);
                }
            } catch (IOException ignored) {}
        }
    }

    private void handleIncomingUplink(int codec, int channels, byte[] payload, int plen, short[] pcmScratch) {
        AudioTrack inj = activeInjectorTrack;
        if (inj == null || !micUplinkEnabled || plen <= 0) return;
        try {
            if (codec == CODEC_IMA_ADPCM) {
                int frames = ImaAdpcm.decodeBlock(payload, 0, plen, channels, pcmScratch);
                if (frames > 0) {
                    inj.write(pcmScratch, 0, frames * channels, AudioTrack.WRITE_NON_BLOCKING);
                }
            } else if (codec == CODEC_PCM16) {
                int samples = Math.min(pcmScratch.length, plen / 2);
                for (int i = 0; i < samples; i++) {
                    pcmScratch[i] = (short) ((payload[i * 2] & 0xFF) | ((payload[i * 2 + 1] & 0xFF) << 8));
                }
                inj.write(pcmScratch, 0, samples, AudioTrack.WRITE_NON_BLOCKING);
            }
        } catch (Throwable ignored) {}
    }

    private static void writeAudioHeader(
            byte[] b,
            int magic,
            int seq,
            int ptsMs,
            int codec,
            int channels,
            int rateDiv100,
            int payloadLen,
            int streamKind,
            int flags
    ) {
        b[0] = (byte) ((magic >>> 24) & 0xFF);
        b[1] = (byte) ((magic >>> 16) & 0xFF);
        b[2] = (byte) ((magic >>> 8) & 0xFF);
        b[3] = (byte) (magic & 0xFF);

        b[4] = (byte) ((seq >>> 24) & 0xFF);
        b[5] = (byte) ((seq >>> 16) & 0xFF);
        b[6] = (byte) ((seq >>> 8) & 0xFF);
        b[7] = (byte) (seq & 0xFF);

        b[8] = (byte) ((ptsMs >>> 24) & 0xFF);
        b[9] = (byte) ((ptsMs >>> 16) & 0xFF);
        b[10] = (byte) ((ptsMs >>> 8) & 0xFF);
        b[11] = (byte) (ptsMs & 0xFF);

        b[12] = (byte) (codec & 0xFF);
        b[13] = (byte) (channels & 0xFF);
        b[14] = (byte) ((rateDiv100 >>> 8) & 0xFF);
        b[15] = (byte) (rateDiv100 & 0xFF);

        b[16] = (byte) ((payloadLen >>> 8) & 0xFF);
        b[17] = (byte) (payloadLen & 0xFF);
        b[18] = (byte) (streamKind & 0xFF);
        b[19] = (byte) (flags & 0xFF);
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }
}
