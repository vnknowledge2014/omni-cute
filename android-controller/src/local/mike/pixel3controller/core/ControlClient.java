package local.mike.pixel3controller.core;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Bidirectional LMAX-queued control client over an ADB localabstract stream.
 */
public final class ControlClient {
    public static final int REPLY_CLIPBOARD = 0x55445052;    // "UDPR"
    public static final int REPLY_PONG = 0x55445050;         // "UDPP"
    public static final int REPLY_AUDIO_STATUS = 0x55445045; // "UDPE"
    public static final int REPLY_TRANSPORT_STATS = 0x55445054; // "UDPT"
    public static final int REPLY_HAPTIC = 0x55445048;       // "UDPH" (12B: magic + kind + w2)
    public static final int REPLY_DEVICE_HEALTH = 0x55445042; // "UDPB" (16B: magic + w0 + w1 + w2)

    public static final int HAPTIC_OFF = 0;
    public static final int HAPTIC_VIBRATE_ON = 1;
    public static final int HAPTIC_CLICK = 2;
    public static final int HAPTIC_TICK = 3;
    public static final int HAPTIC_HEAVY_CLICK = 4;
    public static final int HAPTIC_NOTIF = 5;
    public static final int HAPTIC_RING = 6;

    public static final int FEC_LEAN = 0;
    public static final int FEC_NORMAL = 1;
    public static final int FEC_HIGH = 2;

    public static final int VIDEO_CODEC_H264 = UdpVideoReceiver.CODEC_H264;
    public static final int VIDEO_CODEC_HEVC = UdpVideoReceiver.CODEC_HEVC;
    public static final int VIDEO_CODEC_AV1 = UdpVideoReceiver.CODEC_AV1;
    public static final int VIDEO_CODEC_AUTO = UdpVideoReceiver.CODEC_AUTO;

    public static final int CODEC_FEATURE_INTRA_REFRESH = 0x01;
    public static final int CODEC_FEATURE_LOW_LATENCY = 0x02;
    public static final int CODEC_FEATURE_IDLE_ZERO_VRR = 0x04;
    public static final int CODEC_FEATURE_THERMAL_ABR = 0x08;
    public static final int CODEC_FEATURE_RS_FEC = 0x10;

    public static final int CAMERA_STREAM_SCREEN = 0;
    public static final int CAMERA_STREAM_REAR = 1;
    public static final int CAMERA_STREAM_FRONT = 2;

    public static final int GAMEPAD_KIND_BTN_DOWN = 0;
    public static final int GAMEPAD_KIND_BTN_UP = 1;
    public static final int GAMEPAD_KIND_AXES = 2;
    public static final int GAMEPAD_KIND_TRIGGERS = 3;

    public static final int DEFAULT_MCAST_GROUP_BE = 0xEFFF2A01; // 239.255.42.1
    public static final String DEFAULT_MCAST_GROUP = "239.255.42.1";
    public static final int DEFAULT_MCAST_VIDEO_PORT = 5600;
    public static final int DEFAULT_MCAST_AUDIO_PORT = 5601;

    public static final int AUDIO_MODE_SOURCE_ONLY = 0;
    public static final int AUDIO_MODE_SYNC_BOTH = 1;
    public static final int AUDIO_MODE_REMOTE_ONLY = 2;

    public static final int ORIENT_FOLLOW_SOURCE = 0;
    public static final int ORIENT_INDEPENDENT_REMOTE = 1;
    public static final int ORIENT_FORCE_PORTRAIT = 2;
    public static final int ORIENT_FORCE_LANDSCAPE = 3;
    public static final int ORIENT_FORCE_REV_PORTRAIT = 4;
    public static final int ORIENT_FORCE_REV_LANDSCAPE = 5;

    public static final int MIC_OFF = 0;
    public static final int MIC_SOFTWARE_INJECTOR = 1;
    public static final int MIC_BT_HFP_ACTIVE = 2;
    public static final int MIC_NONROOT_USE_BT_HFP = 3;

    public static final int BACKEND_NONE = 0;
    public static final int BACKEND_REMOTE_SUBMIX = 1;
    public static final int BACKEND_AUDIO_POLICY_DUP = 2;
    public static final int BACKEND_VOICE_DOWNLINK = 3;
    public static final int BACKEND_VOICE_CALL = 4;

    public static final class AudioStatus {
        public final int mediaMode;
        public final int callMode;
        public final boolean inCall;
        public final int micState;
        public final boolean feedbackTripped;
        public final int backend;
        public final int syncDelayMs;
        public final int sourceRotation;

        public AudioStatus(
                int mediaMode,
                int callMode,
                boolean inCall,
                int micState,
                boolean feedbackTripped,
                int backend,
                int syncDelayMs,
                int sourceRotation
        ) {
            this.mediaMode = mediaMode;
            this.callMode = callMode;
            this.inCall = inCall;
            this.micState = micState;
            this.feedbackTripped = feedbackTripped;
            this.backend = backend;
            this.syncDelayMs = syncDelayMs;
            this.sourceRotation = sourceRotation;
        }

        public static AudioStatus fromWords(int w0, int w1, int w2, int w3) {
            int mediaMode = w0 & 0xFF;
            int callMode = (w0 >>> 8) & 0xFF;
            boolean inCall = ((w0 >>> 16) & 0xFF) != 0;
            int micState = (w0 >>> 24) & 0xFF;
            boolean feedbackTripped = (w1 & 0xFF) != 0;
            int backend = (w1 >>> 8) & 0xFF;
            int syncDelayMs = (w1 >>> 16) & 0xFFFF;
            int sourceRotation = w2 & 0x03;
            return new AudioStatus(mediaMode, callMode, inCall, micState, feedbackTripped, backend, syncDelayMs, sourceRotation);
        }
    }

    public static final class TransportStats {
        public final int appliedBitrateKbps;
        public final int fecLevel;
        public final int activeCodec;
        public final boolean rsFecActive;
        public final boolean thermalThrottled;
        public final boolean vrrIdle;
        public final boolean virtualDisplayActive;
        public final int nackRetransmits;
        public final boolean multicastActive;
        public final int multicastVideoPort;
        public final int pacingUsPerPkt;
        public final int multicastGroupIpv4BE;

        public TransportStats(
                int appliedBitrateKbps,
                int fecLevel,
                int nackRetransmits,
                boolean multicastActive,
                int multicastVideoPort,
                int pacingUsPerPkt,
                int multicastGroupIpv4BE
        ) {
            this(appliedBitrateKbps, fecLevel, VIDEO_CODEC_H264, false, false, false, false,
                    nackRetransmits, multicastActive, multicastVideoPort, pacingUsPerPkt, multicastGroupIpv4BE);
        }

        public TransportStats(
                int appliedBitrateKbps,
                int fecLevel,
                int activeCodec,
                boolean rsFecActive,
                boolean thermalThrottled,
                boolean vrrIdle,
                boolean virtualDisplayActive,
                int nackRetransmits,
                boolean multicastActive,
                int multicastVideoPort,
                int pacingUsPerPkt,
                int multicastGroupIpv4BE
        ) {
            this.appliedBitrateKbps = appliedBitrateKbps;
            this.fecLevel = fecLevel;
            this.activeCodec = activeCodec;
            this.rsFecActive = rsFecActive;
            this.thermalThrottled = thermalThrottled;
            this.vrrIdle = vrrIdle;
            this.virtualDisplayActive = virtualDisplayActive;
            this.nackRetransmits = nackRetransmits;
            this.multicastActive = multicastActive;
            this.multicastVideoPort = multicastVideoPort;
            this.pacingUsPerPkt = pacingUsPerPkt;
            this.multicastGroupIpv4BE = multicastGroupIpv4BE;
        }

        public static TransportStats fromWords(int w0, int w1, int w2, int w3) {
            int kbps = w0;
            int fec = w1 & 0x03;
            int activeCodec = (w1 >>> 2) & 0x03;
            boolean rsFecActive = (w1 & 0x10) != 0;
            boolean thermalThrottled = (w1 & 0x20) != 0;
            boolean vrrIdle = (w1 & 0x40) != 0;
            boolean virtualDisplayActive = (w1 & 0x80) != 0;
            int nackRetx = (w1 >>> 8) & 0xFFFFFF;
            boolean mcastActive = (w2 & 0x01) != 0;
            int mcastPort = (w2 >>> 8) & 0xFFFF;
            int pacingUs = (w2 >>> 24) & 0xFF;
            return new TransportStats(
                    kbps, fec, activeCodec, rsFecActive, thermalThrottled, vrrIdle, virtualDisplayActive,
                    nackRetx, mcastActive, mcastPort, pacingUs, w3
            );
        }

        public String codecLabel() {
            switch (activeCodec) {
                case VIDEO_CODEC_HEVC:
                    return "HEVC";
                case VIDEO_CODEC_AV1:
                    return "AV1";
                case VIDEO_CODEC_AUTO:
                    return "Auto";
                case VIDEO_CODEC_H264:
                default:
                    return "H.264";
            }
        }

        public String multicastGroupString() {
            return formatIpv4BE(multicastGroupIpv4BE);
        }
    }

    public static final class HapticEvent {
        public final int kind;
        public final int durationMs;
        public final int intensity;

        public HapticEvent(int kind, int durationMs, int intensity) {
            this.kind = kind;
            this.durationMs = durationMs;
            this.intensity = intensity;
        }

        public static HapticEvent fromWords(int kind, int w2) {
            int durationMs = w2 & 0xFFFF;
            int intensity = (w2 >>> 16) & 0xFF;
            return new HapticEvent(kind, durationMs, intensity);
        }
    }

    public static final class DeviceHealth {
        public final int batteryPct;
        public final boolean charging;
        public final int tempTenthsC;
        public final int wifiRssi;
        public final int signalLevel;
        public final boolean screenOn;
        public final int androidSdk;
        public final int freeRamMb;
        public final boolean keyguardLocked;
        public final boolean secureScreen;
        public final boolean interactive;

        public DeviceHealth(
                int batteryPct,
                boolean charging,
                int tempTenthsC,
                int wifiRssi,
                int signalLevel,
                boolean screenOn,
                int androidSdk,
                int freeRamMb
        ) {
            this(batteryPct, charging, tempTenthsC, wifiRssi, signalLevel, screenOn, androidSdk, freeRamMb, false, false, screenOn);
        }

        public DeviceHealth(
                int batteryPct,
                boolean charging,
                int tempTenthsC,
                int wifiRssi,
                int signalLevel,
                boolean screenOn,
                int androidSdk,
                int freeRamMb,
                boolean keyguardLocked,
                boolean secureScreen,
                boolean interactive
        ) {
            this.batteryPct = batteryPct;
            this.charging = charging;
            this.tempTenthsC = tempTenthsC;
            this.wifiRssi = wifiRssi;
            this.signalLevel = signalLevel;
            this.screenOn = screenOn;
            this.androidSdk = androidSdk;
            this.freeRamMb = freeRamMb;
            this.keyguardLocked = keyguardLocked;
            this.secureScreen = secureScreen;
            this.interactive = interactive;
        }

        public float tempCelsius() {
            return tempTenthsC / 10.0f;
        }

        public static DeviceHealth fromWords(int w0, int w1, int w2) {
            int batt = w0 & 0xFF;
            boolean charging = ((w0 >>> 8) & 0xFF) != 0;
            int tempTenths = (short) ((w0 >>> 16) & 0xFFFF);
            int rssi = (byte) (w1 & 0xFF);
            int sig = (w1 >>> 8) & 0x0F;
            boolean scrOn = ((w1 >>> 12) & 0x01) != 0;
            boolean keyguard = ((w1 >>> 13) & 0x01) != 0;
            boolean secure = ((w1 >>> 14) & 0x01) != 0;
            boolean inter = ((w1 >>> 15) & 0x01) != 0;
            int sdk = (w1 >>> 16) & 0xFF;
            return new DeviceHealth(batt, charging, tempTenths, rssi, sig, scrOn, sdk, w2, keyguard, secure, inter);
        }
    }

    public interface Listener {
        void onClipboardReceived(String text);
        void onPongReceived(int seq);
        default void onAudioStatusReceived(AudioStatus status) {}
        default void onTransportStatsReceived(TransportStats stats) {}
        default void onHapticReceived(HapticEvent haptic) {}
        default void onDeviceHealthReceived(DeviceHealth health) {}
        void onDisconnected();
    }

    private final AdbTcpClient.AdbStream stream;
    private final Listener listener;
    private final Object ringLock = new Object();
    private final ControlEventRing ring = new ControlEventRing();
    private final Thread writerThread;
    private final Thread readerThread;
    private final AtomicBoolean disconnectNotified = new AtomicBoolean(false);
    private volatile long lastRxMs = System.currentTimeMillis();

    private boolean wakePending = false;
    private boolean writerDone = false;
    private boolean closed = false;
    private int seq = 0;

    public long getLastRxAgeMs() {
        return Math.max(0L, System.currentTimeMillis() - lastRxMs);
    }

    public ControlClient(AdbTcpClient.AdbStream stream, Listener listener) {
        this.stream = stream;
        this.listener = listener;

        this.writerThread = new Thread(this::writerLoop, "ctrl-tx");
        this.writerThread.setPriority(Thread.MAX_PRIORITY);
        this.writerThread.setDaemon(true);
        this.writerThread.start();

        this.readerThread = new Thread(this::readerLoop, "ctrl-rx");
        this.readerThread.setDaemon(true);
        this.readerThread.start();
    }

    public void sendTouch(int cmd, int normX, int normY) {
        enqueue(cmd, clampNorm(normX), clampNorm(normY), 0, null);
    }

    public void sendScroll(int normX, int normY, int vDeltaMilli, int hDeltaMilli) {
        int packedXY = (clampNorm(normX) & 0xFFFF) | ((clampNorm(normY) & 0xFFFF) << 16);
        enqueue(ControlEventRing.CMD_SCROLL, packedXY, vDeltaMilli, hDeltaMilli, null);
    }

    public void sendPinch(int cmd, int nx0, int ny0, int nx1, int ny1) {
        int p1 = (clampNorm(nx0) & 0xFFFF) | ((clampNorm(ny0) & 0xFFFF) << 16);
        int p2 = (clampNorm(nx1) & 0xFFFF) | ((clampNorm(ny1) & 0xFFFF) << 16);
        enqueue(cmd, p1, p2, 0, null);
    }

    public void sendKey(int keyCode, int actionMode, int metaState) {
        enqueue(ControlEventRing.CMD_KEY, keyCode, actionMode, metaState, null);
    }

    public void sendKeyTap(int keyCode) {
        sendKey(keyCode, 2, 0);
    }

    public void sendRotate() {
        enqueue(ControlEventRing.CMD_ROTATE, 0, 0, 0, null);
    }

    public void sendScreenPower(boolean on) {
        enqueue(ControlEventRing.CMD_SCREEN_POWER, on ? 1 : 0, 0, 0, null);
    }

    public void sendRequestIDR() {
        enqueue(ControlEventRing.CMD_REQUEST_IDR, 0, 0, 0, null);
    }

    public void sendKeepalive() {
        enqueue(ControlEventRing.CMD_KEEPALIVE, 0, 0, 0, null);
    }

    public void sendCopySync() {
        enqueue(ControlEventRing.CMD_COPY_SYNC, 0, 0, 0, null);
    }

    public void sendGetClipboard() {
        enqueue(ControlEventRing.CMD_GET_CLIPBOARD, 0, 0, 0, null);
    }

    public int sendPing() {
        return enqueue(ControlEventRing.CMD_PING, 0, 0, 0, null);
    }

    public void sendPasteText(String text) {
        sendTextCommand(ControlEventRing.CMD_TEXT_PASTE, text);
    }

    public void sendSetClipboard(String text) {
        sendTextCommand(ControlEventRing.CMD_SET_CLIPBOARD, text);
    }

    public void sendSetVmDisplay(int width, int height, int dpi) {
        int packedSize = (width & 0xFFFF) | ((height & 0xFFFF) << 16);
        enqueue(ControlEventRing.CMD_SET_VM_DISPLAY, packedSize, dpi, 1, null);
    }

    public void sendResetVmDisplay() {
        enqueue(ControlEventRing.CMD_SET_VM_DISPLAY, 0, 0, 0, null);
    }

    public static int buildAudioFlags(boolean micUplink, boolean autoCallDetect, boolean preferBtHfp) {
        return buildAudioFlags(micUplink, autoCallDetect, preferBtHfp, false);
    }

    public static int buildAudioFlags(
            boolean micUplink,
            boolean autoCallDetect,
            boolean preferBtHfp,
            boolean keepSystemAudioOnSource
    ) {
        return (micUplink ? 0x01 : 0)
                | (autoCallDetect ? 0x04 : 0)
                | (preferBtHfp ? 0x08 : 0)
                | (keepSystemAudioOnSource ? 0x10 : 0);
    }

    public void sendInjectLocation(double lat, double lon, float accMeters, float bearingDeg, boolean enabled) {
        int latE6 = (int) Math.round(lat * 1_000_000.0);
        int lonE6 = (int) Math.round(lon * 1_000_000.0);
        int acc = clampRange(Math.round(accMeters), 0, 65535);
        int bearing = ((Math.round(bearingDeg) % 360) + 360) % 360;
        int p3 = (acc & 0xFFFF) | ((bearing & 0x1FF) << 16) | ((enabled ? 1 : 0) << 31);
        enqueue(ControlEventRing.CMD_INJECT_LOCATION, latE6, lonE6, p3, null);
    }

    public void sendLaunchPackage(String packageName) {
        sendLaunchPackage(packageName, null);
    }

    public void sendLaunchPackage(String packageName, String notifKey) {
        String pkg = (packageName != null) ? packageName.trim() : "";
        String key = (notifKey != null) ? notifKey.trim() : "";
        if (pkg.isEmpty() && key.isEmpty()) return;
        String payload = key.isEmpty() ? pkg : (pkg + "\n" + key);
        sendTextCommand(ControlEventRing.CMD_LAUNCH_PACKAGE, payload);
    }

    public void sendDismissNotif(String notifKey) {
        sendTextCommand(ControlEventRing.CMD_DISMISS_NOTIF, notifKey);
    }

    public void sendCommitText(String text) {
        sendTextCommand(ControlEventRing.CMD_COMMIT_TEXT, text);
    }

    public void sendWakeUnlock(boolean dismissKeyguard) {
        enqueue(ControlEventRing.CMD_WAKE_UNLOCK, dismissKeyguard ? 0 : 1, 0, 0, null);
    }

    public void sendTypeSecret(String secret) {
        sendTextCommand(ControlEventRing.CMD_TYPE_SECRET, secret);
    }

    public void sendAudioConfig(int mediaMode, int callMode, int syncDelayMs, int flags) {
        int m = clampRange(mediaMode, 0, 2);
        int c = clampRange(callMode, 0, 2);
        int d = clampRange(syncDelayMs, 0, 150);
        int p3 = (d & 0xFFFF) | ((flags & 0xFFFF) << 16);
        enqueue(ControlEventRing.CMD_SET_AUDIO_CONFIG, m, c, p3, null);
    }

    public void sendAudioSyncOffset(int syncDelayMs) {
        int d = clampRange(syncDelayMs, 0, 150);
        enqueue(ControlEventRing.CMD_SET_AUDIO_SYNC_OFFSET, d, 0, 0, null);
    }

    public void sendOrientation(int mode, boolean forceIgnoreApp) {
        int m = clampRange(mode, 0, 5);
        enqueue(ControlEventRing.CMD_SET_ORIENTATION, m, forceIgnoreApp ? 1 : 0, 0, null);
    }

    public void sendReceiverStatus(
            int lossPermille,
            int fecPermille,
            int jitterMs,
            int rttMs,
            int nackDelta,
            boolean adaptiveEnabled
    ) {
        int loss = clampRange(lossPermille, 0, 65535);
        int fec = clampRange(fecPermille, 0, 65535);
        int jitter = clampRange(jitterMs, 0, 65535);
        int rtt = clampRange(rttMs, 0, 65535);
        int nack = clampRange(nackDelta, 0, 65535);
        int p1 = (loss & 0xFFFF) | ((fec & 0xFFFF) << 16);
        int p2 = (jitter & 0xFFFF) | ((rtt & 0xFFFF) << 16);
        int p3 = (nack & 0xFFFF) | ((adaptiveEnabled ? 1 : 0) << 16);
        enqueue(ControlEventRing.CMD_RECEIVER_STATUS, p1, p2, p3, null);
    }

    public void sendNackIDR(long frameSeq, int baseFragIdx, int missingMask32) {
        if (baseFragIdx < 0 || missingMask32 == 0) return;
        enqueue(ControlEventRing.CMD_NACK_IDR, (int) frameSeq, baseFragIdx, missingMask32, null);
    }

    public void sendSetMulticast(boolean enable, int groupIpv4BE, int videoPort, int audioPort) {
        int vp = clampRange(videoPort, 0, 65535);
        int ap = clampRange(audioPort, 0, 65535);
        int p3 = (vp & 0xFFFF) | ((ap & 0xFFFF) << 16);
        enqueue(ControlEventRing.CMD_SET_MULTICAST, enable ? 1 : 0, groupIpv4BE, p3, null);
    }

    public void sendSetMulticast(boolean enable, String groupIp, int videoPort, int audioPort) {
        int g = parseIpv4BE(groupIp);
        if (g == 0 && enable) {
            g = DEFAULT_MCAST_GROUP_BE;
        }
        int vp = (videoPort > 0 && videoPort <= 65535) ? videoPort : (enable ? DEFAULT_MCAST_VIDEO_PORT : 0);
        int ap = (audioPort > 0 && audioPort <= 65535) ? audioPort : (enable ? DEFAULT_MCAST_AUDIO_PORT : 0);
        sendSetMulticast(enable, g, vp, ap);
    }

    public static int buildCodecFeatureMask(
            boolean intraRefresh,
            boolean lowLatency,
            boolean idleZeroVrr,
            boolean thermalAbr,
            boolean rsFec
    ) {
        return (intraRefresh ? CODEC_FEATURE_INTRA_REFRESH : 0)
                | (lowLatency ? CODEC_FEATURE_LOW_LATENCY : 0)
                | (idleZeroVrr ? CODEC_FEATURE_IDLE_ZERO_VRR : 0)
                | (thermalAbr ? CODEC_FEATURE_THERMAL_ABR : 0)
                | (rsFec ? CODEC_FEATURE_RS_FEC : 0);
    }

    public void sendSetBitrate(int bitrateBps) {
        int clamped = clampRange(bitrateBps, 500_000, 50_000_000);
        enqueue(ControlEventRing.CMD_SET_BITRATE, clamped, 0, 0, null);
    }

    public void sendSetVideoCodec(int codecId, int featureMask) {
        enqueue(ControlEventRing.CMD_SET_VIDEO_CODEC, clampRange(codecId, 0, 3), featureMask, 0, null);
    }

    public void sendSetVirtualDisplay(boolean active, int width, int height, int dpi, String packageName) {
        String payload;
        if (active) {
            String pkg = (packageName != null) ? packageName.trim() : "";
            int w = clampRange(width, 0, 65535);
            int h = clampRange(height, 0, 65535);
            int d = clampRange(dpi, 0, 65535);
            payload = "1|" + w + "|" + h + "|" + d + "|" + pkg;
        } else {
            payload = "0|0|0|0|";
        }
        sendTextCommand(ControlEventRing.CMD_SET_VIRTUAL_DISPLAY, payload);
    }

    public void sendSetCameraStream(int mode, int width, int height, int fps) {
        int m = clampRange(mode, 0, 2);
        int p2 = (clampRange(width, 0, 65535) & 0xFFFF) | ((clampRange(height, 0, 65535) & 0xFFFF) << 16);
        enqueue(ControlEventRing.CMD_SET_CAMERA_STREAM, m, p2, clampRange(fps, 1, 120), null);
    }

    public void sendGamepadButton(boolean down, int androidKeyCode, int flags) {
        int kind = down ? GAMEPAD_KIND_BTN_DOWN : GAMEPAD_KIND_BTN_UP;
        enqueue(ControlEventRing.CMD_GAMEPAD_EVENT, kind, androidKeyCode, flags, null);
    }

    public void sendGamepadAxes(short lx, short ly, short rx, short ry) {
        int p2 = ((lx & 0xFFFF) << 16) | (ly & 0xFFFF);
        int p3 = ((rx & 0xFFFF) << 16) | (ry & 0xFFFF);
        enqueue(ControlEventRing.CMD_GAMEPAD_EVENT, GAMEPAD_KIND_AXES, p2, p3, null);
    }

    public void sendGamepadTriggers(int ltU16, int rtU16, byte hatX, byte hatY) {
        int lt = clampRange(ltU16, 0, 65535);
        int rt = clampRange(rtU16, 0, 65535);
        int p2 = ((lt & 0xFFFF) << 16) | (rt & 0xFFFF);
        int p3 = (hatX & 0xFF) | ((hatY & 0xFF) << 8);
        enqueue(ControlEventRing.CMD_GAMEPAD_EVENT, GAMEPAD_KIND_TRIGGERS, p2, p3, null);
    }

    public void sendSetThermalPolicy(int maxTempTenthsC, int vrrMode) {
        enqueue(ControlEventRing.CMD_SET_THERMAL_POLICY, Math.max(0, maxTempTenthsC), vrrMode != 0 ? 1 : 0, 0, null);
    }

    public void sendSetRelayTarget(int ipv4BE, int port) {
        enqueue(ControlEventRing.CMD_SET_RELAY_TARGET, ipv4BE, clampRange(port, 0, 65535), 0, null);
    }

    public static int parseIpv4BE(String ipv4) {
        if (ipv4 == null) return 0;
        String trimmed = ipv4.trim();
        if (trimmed.isEmpty()) return 0;
        String[] parts = trimmed.split("\\.");
        if (parts.length != 4) return 0;
        int out = 0;
        for (int i = 0; i < 4; i++) {
            try {
                int v = Integer.parseInt(parts[i]);
                if (v < 0 || v > 255) return 0;
                out = (out << 8) | v;
            } catch (NumberFormatException e) {
                return 0;
            }
        }
        return out;
    }

    public static String formatIpv4BE(int ipBE) {
        return ((ipBE >>> 24) & 0xFF)
                + "." + ((ipBE >>> 16) & 0xFF)
                + "." + ((ipBE >>> 8) & 0xFF)
                + "." + (ipBE & 0xFF);
    }

    private void sendTextCommand(int cmd, String text) {
        if (text == null || text.isEmpty()) return;
        byte[] utf8 = text.getBytes(StandardCharsets.UTF_8);
        if (utf8.length > 16384) {
            byte[] clipped = new byte[16384];
            System.arraycopy(utf8, 0, clipped, 0, 16384);
            utf8 = clipped;
        }
        enqueue(cmd, utf8.length, 0, 0, utf8);
    }

    private int enqueue(int cmd, int p1, int p2, int p3, byte[] textBytes) {
        synchronized (ringLock) {
            if (closed) return 0;
            int curSeq = ++seq;
            ring.push(curSeq, cmd, p1, p2, p3, textBytes);
            if (!wakePending) {
                wakePending = true;
                ringLock.notifyAll();
            }
            return curSeq;
        }
    }

    private void writerLoop() {
        final List<ControlEventRing.Event> drainList = ControlEventRing.makeDrainList();
        final List<ControlEventRing.Event> coalesced = ControlEventRing.makeDrainList();
        final byte[][] txBufRef = new byte[][]{new byte[32 * 1024]};

        try {
            while (true) {
                drainList.clear();
                synchronized (ringLock) {
                    while (ring.isEmpty() && !closed) {
                        wakePending = false;
                        try {
                            ringLock.wait();
                        } catch (InterruptedException e) {
                            Thread.currentThread().interrupt();
                            return;
                        }
                    }
                    if (!ring.isEmpty()) {
                        ring.drain(drainList);
                    } else if (closed) {
                        break;
                    }
                }

                if (!drainList.isEmpty()) {
                    ControlEventRing.coalesce(drainList, coalesced);
                    int txLen = ControlEventRing.serialize(coalesced, txBufRef);
                    if (txLen > 0) {
                        stream.write(txBufRef[0], 0, txLen);
                    }
                }
            }
        } catch (IOException ignored) {
            notifyDisconnectedOnce();
        } finally {
            synchronized (ringLock) {
                writerDone = true;
                ringLock.notifyAll();
            }
        }
    }

    private void readerLoop() {
        try {
            while (!closed) {
                int magic = stream.readIntBE();
                lastRxMs = System.currentTimeMillis();
                if (magic == REPLY_CLIPBOARD) {
                    int len = stream.readIntBE();
                    if (len < 0 || len > 65536) break;
                    if (len == 0) {
                        if (listener != null) listener.onClipboardReceived("");
                    } else {
                        byte[] payload = new byte[len];
                        stream.readFully(payload, 0, len);
                        if (listener != null) {
                            listener.onClipboardReceived(new String(payload, StandardCharsets.UTF_8));
                        }
                    }
                } else if (magic == REPLY_PONG) {
                    int pongSeq = stream.readIntBE();
                    if (listener != null) listener.onPongReceived(pongSeq);
                } else if (magic == REPLY_AUDIO_STATUS) {
                    int w0 = stream.readIntBE();
                    int w1 = stream.readIntBE();
                    int w2 = stream.readIntBE();
                    int w3 = stream.readIntBE();
                    if (listener != null) {
                        listener.onAudioStatusReceived(AudioStatus.fromWords(w0, w1, w2, w3));
                    }
                } else if (magic == REPLY_TRANSPORT_STATS) {
                    int w0 = stream.readIntBE();
                    int w1 = stream.readIntBE();
                    int w2 = stream.readIntBE();
                    int w3 = stream.readIntBE();
                    if (listener != null) {
                        listener.onTransportStatsReceived(TransportStats.fromWords(w0, w1, w2, w3));
                    }
                } else if (magic == REPLY_HAPTIC) {
                    int kind = stream.readIntBE();
                    int w2 = stream.readIntBE();
                    if (listener != null) {
                        listener.onHapticReceived(HapticEvent.fromWords(kind, w2));
                    }
                } else if (magic == REPLY_DEVICE_HEALTH) {
                    int w0 = stream.readIntBE();
                    int w1 = stream.readIntBE();
                    int w2 = stream.readIntBE();
                    if (listener != null) {
                        listener.onDeviceHealthReceived(DeviceHealth.fromWords(w0, w1, w2));
                    }
                } else {
                    break;
                }
            }
        } catch (IOException ignored) {
        } finally {
            notifyDisconnectedOnce();
        }
    }

    private void notifyDisconnectedOnce() {
        boolean wasOpen;
        synchronized (ringLock) {
            wasOpen = !closed;
        }
        if (wasOpen && disconnectNotified.compareAndSet(false, true) && listener != null) {
            listener.onDisconnected();
        }
    }

    public void sendStopAndClose() {
        enqueue(ControlEventRing.CMD_STOP, 0, 0, 0, null);
        long deadline = System.currentTimeMillis() + 120L;
        synchronized (ringLock) {
            if (!closed) {
                closed = true;
                wakePending = true;
                ringLock.notifyAll();
            }
            while (!writerDone) {
                long rem = deadline - System.currentTimeMillis();
                if (rem <= 0) break;
                try {
                    ringLock.wait(rem);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
        }
        stream.close();
    }

    private static int clampNorm(int v) {
        return Math.max(0, Math.min(65535, v));
    }

    private static int clampRange(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }
}
