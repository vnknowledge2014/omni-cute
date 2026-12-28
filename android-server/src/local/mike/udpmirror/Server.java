package local.mike.udpmirror;

import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Rect;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.PowerManager;
import android.view.Surface;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.BufferedReader;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public final class Server {
    private static final int CTRL_MAGIC = 0x55445043; // "UDPC"
    private static final int VIDEO_STREAM_MAGIC = 0x55445056; // "UDPV"
    private static final int REPLY_HELLO = 0x55445041; // "UDPA"
    private static final int REPLY_CLIPBOARD = 0x55445052; // "UDPR"
    private static final int REPLY_PONG = 0x55445050; // "UDPP"
    private static final int REPLY_AUDIO_STATUS = 0x55445045; // "UDPE"
    private static final int REPLY_TRANSPORT_STATS = 0x55445054; // "UDPT"
    private static final int REPLY_HAPTIC = 0x55445048; // "UDPH"
    private static final int REPLY_DEVICE_HEALTH = 0x55445042; // "UDPB"

    private static final int AGENT_UDP_PORT = 5568;
    private static final int AGENT_MAGIC_OGPS = 0x4F475053; // "OGPS"
    private static final int AGENT_MAGIC_OOPN = 0x4F4F504E; // "OOPN"
    private static final int AGENT_MAGIC_ODIS = 0x4F444953; // "ODIS"
    private static final int AGENT_MAGIC_OSEC = 0x4F534543; // "OSEC"

    private static final int CMD_DOWN = 1;
    private static final int CMD_MOVE = 2;
    private static final int CMD_UP = 3;
    private static final int CMD_SCROLL = 4;
    private static final int CMD_KEY = 5;
    private static final int CMD_REQUEST_IDR = 6;
    private static final int CMD_SCREEN_POWER = 7;
    private static final int CMD_KEEPALIVE = 8;
    private static final int CMD_TEXT_PASTE = 9;
    private static final int CMD_STOP = 10;
    private static final int CMD_PINCH_DOWN = 11;
    private static final int CMD_PINCH_MOVE = 12;
    private static final int CMD_PINCH_UP = 13;
    private static final int CMD_ROTATE = 14;
    private static final int CMD_COPY_SYNC = 15;
    private static final int CMD_GET_CLIPBOARD = 16;
    private static final int CMD_PING = 17;
    private static final int CMD_SET_CLIPBOARD = 18;
    private static final int CMD_SET_VM_DISPLAY = 19;
    private static final int CMD_SET_AUDIO_CONFIG = 20;
    private static final int CMD_SET_AUDIO_SYNC_OFFSET = 21;
    private static final int CMD_SET_ORIENTATION = 22;
    private static final int CMD_RECEIVER_STATUS = 23;
    private static final int CMD_NACK_IDR = 24;
    private static final int CMD_SET_MULTICAST = 25;
    private static final int CMD_INJECT_LOCATION = 26;
    private static final int CMD_LAUNCH_PACKAGE = 27;
    private static final int CMD_DISMISS_NOTIF = 29;
    private static final int CMD_COMMIT_TEXT = 30;
    private static final int CMD_WAKE_UNLOCK = 31;
    private static final int CMD_TYPE_SECRET = 32;
    private static final int CMD_SET_BITRATE = 33;
    private static final int CMD_SET_VIDEO_CODEC = 34;
    private static final int CMD_SET_VIRTUAL_DISPLAY = 35;
    private static final int CMD_SET_CAMERA_STREAM = 36;
    private static final int CMD_GAMEPAD_EVENT = 37;
    private static final int CMD_SET_THERMAL_POLICY = 38;
    private static final int CMD_SET_RELAY_TARGET = 39;

    private static final int DEFAULT_MCAST_GROUP_BE = 0xEFFF2A01; // 239.255.42.1
    private static final int DEFAULT_MCAST_VIDEO_PORT = 5600;
    private static final int DEFAULT_MCAST_AUDIO_PORT = 5601;

    private static final AtomicBoolean running = new AtomicBoolean(true);
    private static final AtomicBoolean vmDisplayModified = new AtomicBoolean(false);
    private static final AtomicBoolean requestIdr = new AtomicBoolean(false);
    private static final AtomicBoolean reconfigNeeded = new AtomicBoolean(false);
    private static final AtomicBoolean localMode = new AtomicBoolean(false);
    private static final AtomicBoolean headlessMode = new AtomicBoolean(false);
    private static final AtomicBoolean localVideoModeFlag = new AtomicBoolean(false);
    private static final AtomicBoolean ctrlConnected = new AtomicBoolean(false);
    private static final AtomicBoolean multicastActive = new AtomicBoolean(false);
    private static final AtomicInteger multicastGroupBE = new AtomicInteger(0);
    private static final AtomicInteger multicastVidPort = new AtomicInteger(0);
    private static final AtomicLong lastHeartbeatMs = new AtomicLong(System.currentTimeMillis());

    private static final AtomicInteger dispW = new AtomicInteger(1440);
    private static final AtomicInteger dispH = new AtomicInteger(2960);
    private static final AtomicInteger dispRot = new AtomicInteger(0);
    private static final AtomicInteger dispLayerStack = new AtomicInteger(0);
    private static final AtomicInteger currentBitrateBps = new AtomicInteger(5_000_000);
    private static final Object codecLock = new Object();
    private static volatile MediaCodec activeCodec = null;
    private static final FrameRingBuffer frameRing = new FrameRingBuffer();
    private static final AtomicReference<String> lastSyncedClipboard = new AtomicReference<>("");
    private static volatile DataOutputStream activeCtrlOut = null;
    private static volatile DataOutputStream activeLocalVideoOut = null;
    private static volatile InputInjector activeInputInjector = null;
    private static volatile AudioEngine activeAudioEngine = null;
    private static volatile UdpPacketizer activePacketizer = null;
    private static volatile AeronRateController activeRateController = null;
    private static volatile VibratorBridge activeVibratorBridge = null;
    private static volatile DeviceHealthMonitor activeHealthMonitor = null;
    private static volatile DatagramSocket activeAgentRelaySocket = null;
    private static volatile LocalSocket activeLocalCtrlClient = null;
    private static volatile LocalServerSocket activeLocalServerSock = null;
    private static volatile PowerManager.WakeLock activeWakeLock = null;
    private static volatile WifiManager.WifiLock activeWifiLock = null;
    private static volatile InetAddress loopbackAddr = null;
    private static final AtomicBoolean cleanupRan = new AtomicBoolean(false);
    private static final AtomicBoolean desiredPanelOff = new AtomicBoolean(false);
    private static final AtomicBoolean cachedKeyguardLocked = new AtomicBoolean(false);
    private static final AtomicBoolean cachedSecureScreen = new AtomicBoolean(false);
    private static final AtomicBoolean cachedInteractive = new AtomicBoolean(true);
    private static final AtomicLong lastUserPokeMs = new AtomicLong(0L);
    private static final AtomicLong lastInteractiveCheckMs = new AtomicLong(0L);
    private static final Object secureProbeSignal = new Object();
    private static final AtomicLong nextEarlySecureProbeMs = new AtomicLong(0L);

    // v7.0 Codec, RS-FEC, VRR, Thermal ABR, VirtualDisplay, Camera2, and Relay state
    private static final AtomicBoolean v7Negotiated = new AtomicBoolean(false);
    private static final AtomicInteger requestedCodecMode = new AtomicInteger(UdpPacketizer.CODEC_H264);
    private static final AtomicInteger activeVideoCodecId = new AtomicInteger(UdpPacketizer.CODEC_H264);
    private static final AtomicBoolean intraRefreshEnabled = new AtomicBoolean(true);
    private static final AtomicBoolean lowLatencyEnabled = new AtomicBoolean(true);
    private static final AtomicBoolean vrrEnabled = new AtomicBoolean(false);
    private static final AtomicBoolean vrrIdleState = new AtomicBoolean(false);
    private static final AtomicBoolean encoderSuspendedForVrr = new AtomicBoolean(false);
    private static final AtomicBoolean suppressedWhileVrrIdle = new AtomicBoolean(false);
    private static final AtomicLong lastMotionOrFrameChangeMs = new AtomicLong(System.currentTimeMillis());

    private static final AtomicBoolean virtualDisplayActive = new AtomicBoolean(false);
    private static final AtomicInteger activeVirtualDisplayId = new AtomicInteger(0);
    private static final AtomicInteger virtualDispReqW = new AtomicInteger(1080);
    private static final AtomicInteger virtualDispReqH = new AtomicInteger(1920);
    private static final AtomicInteger virtualDispReqDpi = new AtomicInteger(420);
    private static final AtomicReference<String> virtualDisplayPendingPkg = new AtomicReference<>("");

    private static final AtomicInteger cameraStreamMode = new AtomicInteger(CameraStreamer.MODE_SCREEN);
    private static final AtomicInteger cameraReqW = new AtomicInteger(1280);
    private static final AtomicInteger cameraReqH = new AtomicInteger(720);
    private static final AtomicInteger cameraReqFps = new AtomicInteger(30);
    private static volatile CameraStreamer activeCameraStreamer = null;

    private static volatile InetAddress initialMacAddr = null;
    private static volatile int initialMacVideoPort = 0;

    private static void stopServer() {
        running.set(false);
        frameRing.close();
        LocalSocket lc = activeLocalCtrlClient;
        activeLocalCtrlClient = null;
        if (lc != null) {
            try { lc.shutdownInput(); } catch (Throwable ignored) {}
            try { lc.close(); } catch (Throwable ignored) {}
        }
        LocalServerSocket lss = activeLocalServerSock;
        activeLocalServerSock = null;
        if (lss != null) {
            try { lss.close(); } catch (Throwable ignored) {}
        }
    }

    private static void acquirePowerAndWifiLocks() {
        try {
            Context fc = FakeContext.get();
            if (fc == null) return;
            try {
                PowerManager pm = (PowerManager) fc.getSystemService(Context.POWER_SERVICE);
                if (pm != null) {
                    PowerManager.WakeLock wl = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "udpmirror:stream");
                    wl.setReferenceCounted(false);
                    wl.acquire();
                    activeWakeLock = wl;
                }
            } catch (Throwable ignored) {}
            try {
                WifiManager wm = (WifiManager) fc.getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    int mode = (Build.VERSION.SDK_INT >= 29)
                            ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                            : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
                    WifiManager.WifiLock wifiLock;
                    try {
                        wifiLock = wm.createWifiLock(mode, "udpmirror:wifi");
                    } catch (Throwable t) {
                        wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "udpmirror:wifi");
                    }
                    wifiLock.setReferenceCounted(false);
                    wifiLock.acquire();
                    activeWifiLock = wifiLock;
                }
            } catch (Throwable ignored) {}
        } catch (Throwable ignored) {}
    }

    private static void releasePowerAndWifiLocks() {
        PowerManager.WakeLock wl = activeWakeLock;
        activeWakeLock = null;
        if (wl != null) {
            try {
                if (wl.isHeld()) wl.release();
            } catch (Throwable ignored) {}
        }
        WifiManager.WifiLock wifiLock = activeWifiLock;
        activeWifiLock = null;
        if (wifiLock != null) {
            try {
                if (wifiLock.isHeld()) wifiLock.release();
            } catch (Throwable ignored) {}
        }
    }

    private static void requestSyncFrameNow() {
        noteUserActivityForVrr(true);
        requestIdr.set(true);
        synchronized (codecLock) {
            MediaCodec c = activeCodec;
            if (c != null) {
                Bundle params = new Bundle();
                params.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                try {
                    c.setParameters(params);
                    requestIdr.set(false);
                } catch (Throwable ignored) {}
            }
        }
    }

    private static void noteUserActivityForVrr(boolean forceIdrOnWake) {
        lastMotionOrFrameChangeMs.set(System.currentTimeMillis());
        if (vrrIdleState.compareAndSet(true, false) || encoderSuspendedForVrr.get()) {
            synchronized (codecLock) {
                MediaCodec c = activeCodec;
                if (c != null) {
                    Bundle params = new Bundle();
                    params.putInt(MediaCodec.PARAMETER_KEY_SUSPEND, 0);
                    if (forceIdrOnWake || suppressedWhileVrrIdle.getAndSet(false)) {
                        params.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                    }
                    try {
                        c.setParameters(params);
                        encoderSuspendedForVrr.set(false);
                    } catch (Throwable ignored) {}
                }
            }
            pushTransportStatsNow();
        }
    }

    public static void main(String[] args) throws Exception {
        if (args.length < 1 || (args.length < 7 && !args[0].contains("="))) {
            System.err.println("Usage: Server <macIp|local> <macVideoPort|0> <ctrlSpec(port|localabstract:name)> <maxSize> <bitrateBps> <fps> <turnScreenOff(0|1)> [WxH dpi] [audio_port=N] [audio_sock=name] [audio_mode=m,c,d,f] [orient=mode,ignore] [codec=h264|hevc|av1|auto] [fec_mode=rs|xor] [vrr=1|0] [intra_refresh=1|0] [thermal_cap=400]");
            System.exit(1);
        }

        SurfaceControlCompat.ensureMainLooper();
        SurfaceControlCompat.captureOriginalOrientation();
        SurfaceControlCompat.setDisplayGeometryChangedCallback(() -> {
            if (virtualDisplayActive.get()) {
                return;
            }
            SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo();
            int oldW = dispW.getAndSet(info.width);
            int oldH = dispH.getAndSet(info.height);
            int oldRot = dispRot.getAndSet(info.rotation);
            int oldStack = dispLayerStack.getAndSet(info.layerStack);
            if (info.width != oldW || info.height != oldH || info.rotation != oldRot || info.layerStack != oldStack) {
                reconfigNeeded.set(true);
            }
            if (info.rotation != oldRot) {
                pushAudioStatusNow();
            }
        });

        String parsedMacIp = "local";
        int parsedVideoPort = 0;
        String parsedCtrlSpec = "localabstract:udpmirror_ctrl";
        int parsedMaxSize = 1440;
        int parsedBitrateBps = 8_000_000;
        int parsedFps = 60;
        boolean parsedScreenOff = false;

        int kvStartIdx = 0;
        if (args.length >= 7 && !args[0].contains("=")) {
            parsedMacIp = args[0];
            parsedVideoPort = Integer.parseInt(args[1]);
            parsedCtrlSpec = args[2];
            parsedMaxSize = Integer.parseInt(args[3]);
            parsedBitrateBps = Integer.parseInt(args[4]);
            parsedFps = Integer.parseInt(args[5]);
            parsedScreenOff = "1".equals(args[6]) || "true".equalsIgnoreCase(args[6]);
            kvStartIdx = 7;
        }

        int audioUdpPort = 0;
        String audioSockName = null;
        int initMediaMode = AudioEngine.MODE_SOURCE_ONLY;
        int initCallMode = AudioEngine.MODE_SOURCE_ONLY;
        int initSyncDelay = 25;
        int initAudioFlags = 0x04;
        boolean audioFlagsSpecified = false;
        int initOrientMode = -1;
        boolean initOrientIgnore = false;
        boolean initMcastEnable = false;
        int initMcastGroup = DEFAULT_MCAST_GROUP_BE;
        int initMcastVidPort = DEFAULT_MCAST_VIDEO_PORT;
        int initMcastAudPort = DEFAULT_MCAST_AUDIO_PORT;

        int initVmW = 0;
        int initVmH = 0;
        int initVmDpi = 420;
        Boolean abrOverride = null;

        int initCodecMode = UdpPacketizer.CODEC_H264;
        boolean initRsFec = false;
        boolean initVrr = false;
        boolean initIntraRefresh = true;
        int initThermalCapTenthsC = AeronRateController.DEFAULT_THERMAL_CAP_TENTHS_C;
        boolean initV7Negotiated = false;
        int initHeadlessPort = 0;
        String initOwnerTokenFile = "/data/adb/omni-cute/owner.token";

        for (int i = kvStartIdx; i < args.length; i++) {
            String a = args[i];
            if (a.startsWith("ip=") || a.startsWith("host=") || a.startsWith("mac_ip=")) {
                parsedMacIp = a.substring(a.indexOf('=') + 1).trim();
            } else if (a.startsWith("udp_port=") || a.startsWith("video_port=")) {
                parsedVideoPort = parseIntSafe(a.substring(a.indexOf('=') + 1), parsedVideoPort);
            } else if (a.startsWith("ctrl_port=") || a.startsWith("ctrl=")) {
                parsedCtrlSpec = a.substring(a.indexOf('=') + 1).trim();
            } else if (a.startsWith("max_size=")) {
                parsedMaxSize = parseIntSafe(a.substring("max_size=".length()), parsedMaxSize);
            } else if (a.startsWith("bitrate=")) {
                parsedBitrateBps = parseIntSafe(a.substring("bitrate=".length()), parsedBitrateBps);
            } else if (a.startsWith("fps=")) {
                parsedFps = parseIntSafe(a.substring("fps=".length()), parsedFps);
            } else if (a.startsWith("screen_off=")) {
                String v = a.substring("screen_off=".length()).trim();
                parsedScreenOff = "1".equals(v) || "true".equalsIgnoreCase(v);
            } else if (a.startsWith("audio_port=")) {
                try { audioUdpPort = Integer.parseInt(a.substring("audio_port=".length())); } catch (Throwable ignored) {}
            } else if (a.startsWith("audio_sock=")) {
                String v = a.substring("audio_sock=".length());
                if (v.startsWith("localabstract:")) v = v.substring("localabstract:".length());
                if (!v.isEmpty()) audioSockName = v;
            } else if (a.startsWith("audio_mode=")) {
                String[] parts = a.substring("audio_mode=".length()).split(",");
                if (parts.length >= 1) initMediaMode = parseIntSafe(parts[0], 0);
                if (parts.length >= 2) initCallMode = parseIntSafe(parts[1], 0);
                if (parts.length >= 3) initSyncDelay = parseIntSafe(parts[2], 25);
                if (parts.length >= 4) {
                    initAudioFlags = parseIntSafe(parts[3], initAudioFlags);
                    audioFlagsSpecified = true;
                }
            } else if (a.startsWith("orient=")) {
                String[] parts = a.substring("orient=".length()).split(",");
                if (parts.length >= 1) initOrientMode = parseIntSafe(parts[0], -1);
                if (parts.length >= 2) initOrientIgnore = "1".equals(parts[1]) || "true".equalsIgnoreCase(parts[1]);
            } else if (a.startsWith("abr=")) {
                abrOverride = !"0".equals(a.substring("abr=".length()).trim());
            } else if (a.startsWith("codec=")) {
                String v = a.substring("codec=".length()).trim().toLowerCase();
                if ("hevc".equals(v) || "h265".equals(v) || "1".equals(v)) {
                    initCodecMode = UdpPacketizer.CODEC_HEVC;
                    initV7Negotiated = true;
                } else if ("av1".equals(v) || "2".equals(v)) {
                    initCodecMode = UdpPacketizer.CODEC_AV1;
                    initV7Negotiated = true;
                } else if ("auto".equals(v) || "3".equals(v)) {
                    initCodecMode = UdpPacketizer.CODEC_AUTO;
                    initV7Negotiated = true;
                } else {
                    initCodecMode = UdpPacketizer.CODEC_H264;
                }
            } else if (a.startsWith("fec_mode=")) {
                String v = a.substring("fec_mode=".length()).trim().toLowerCase();
                if ("rs".equals(v) || "reedsolomon".equals(v) || "cauchy".equals(v)) {
                    initRsFec = true;
                    initV7Negotiated = true;
                } else {
                    initRsFec = false;
                }
            } else if (a.startsWith("vrr=")) {
                String v = a.substring("vrr=".length()).trim();
                initVrr = "1".equals(v) || "true".equalsIgnoreCase(v);
                if (initVrr) initV7Negotiated = true;
            } else if (a.startsWith("intra_refresh=")) {
                String v = a.substring("intra_refresh=".length()).trim();
                initIntraRefresh = !"0".equals(v) && !"false".equalsIgnoreCase(v);
            } else if (a.startsWith("thermal_cap=")) {
                initThermalCapTenthsC = Math.max(0, parseIntSafe(a.substring("thermal_cap=".length()), initThermalCapTenthsC));
                if (initThermalCapTenthsC != AeronRateController.DEFAULT_THERMAL_CAP_TENTHS_C) {
                    initV7Negotiated = true;
                }
            } else if (a.startsWith("headless_port=")) {
                initHeadlessPort = Math.max(0, Math.min(65535, parseIntSafe(a.substring("headless_port=".length()), 0)));
            } else if (a.startsWith("owner_token_file=")) {
                String v = a.substring("owner_token_file=".length()).trim();
                if (!v.isEmpty()) initOwnerTokenFile = v;
            } else if (a.startsWith("mcast=")) {
                String[] parts = a.substring("mcast=".length()).split(":");
                if (parts.length >= 1 && !parts[0].isEmpty()) {
                    try {
                        byte[] ab = InetAddress.getByName(parts[0]).getAddress();
                        if (ab.length == 4) {
                            initMcastGroup = ((ab[0] & 0xFF) << 24)
                                    | ((ab[1] & 0xFF) << 16)
                                    | ((ab[2] & 0xFF) << 8)
                                    | (ab[3] & 0xFF);
                            initMcastEnable = true;
                        }
                    } catch (Throwable ignored) {}
                }
                if (parts.length >= 2) initMcastVidPort = parseIntSafe(parts[1], DEFAULT_MCAST_VIDEO_PORT);
                if (parts.length >= 3) initMcastAudPort = parseIntSafe(parts[2], DEFAULT_MCAST_AUDIO_PORT);
            } else if (a.contains("x") && i + 1 < args.length) {
                String[] wh = a.split("x");
                if (wh.length == 2) {
                    try {
                        int vmW = Integer.parseInt(wh[0]);
                        int vmH = Integer.parseInt(wh[1]);
                        int vmDpi = Integer.parseInt(args[i + 1]);
                        if (vmW >= 480 && vmH >= 480) {
                            initVmW = vmW;
                            initVmH = vmH;
                            initVmDpi = vmDpi;
                        }
                        i++;
                    } catch (Throwable ignored) {}
                }
            }
        }

        final String macIp = parsedMacIp;
        final int macVideoPort = parsedVideoPort;
        final String ctrlSpec = parsedCtrlSpec;
        final int maxSize = parsedMaxSize;
        final int bitrateBps = parsedBitrateBps;
        final int fps = parsedFps;
        final boolean initialScreenOff = parsedScreenOff;

        final boolean localVideoStreamMode = "local".equalsIgnoreCase(macIp) || macVideoPort == 0;
        if (!audioFlagsSpecified) {
            initAudioFlags = 0x04 | (localVideoStreamMode ? 0x02 : 0x00);
        }
        localVideoModeFlag.set(localVideoStreamMode);
        currentBitrateBps.set(bitrateBps);

        v7Negotiated.set(initV7Negotiated);
        requestedCodecMode.set(initCodecMode);
        vrrEnabled.set(initVrr);
        intraRefreshEnabled.set(initIntraRefresh);

        AeronRateController rateCtrl = new AeronRateController(bitrateBps);
        rateCtrl.markInitialApplied(System.currentTimeMillis());
        rateCtrl.setAbrEnabled(abrOverride != null ? abrOverride : true);
        rateCtrl.setThermalCapTenthsC(initThermalCapTenthsC);
        activeRateController = rateCtrl;

        if (initVmW >= 480 && initVmH >= 480) {
            vmDisplayModified.set(true);
        }
        if ((initVmW >= 480 && initVmH >= 480) || initOrientMode >= 0) {
            SurfaceControlCompat.configureInitialDisplayState(initVmW, initVmH, initVmDpi, initOrientMode, initOrientIgnore);
        }

        final InetAddress macAddr = (!localVideoStreamMode || audioUdpPort > 0) && !"local".equalsIgnoreCase(macIp)
                ? InetAddress.getByName(macIp)
                : null;
        initialMacAddr = macAddr;
        initialMacVideoPort = macVideoPort;

        final DatagramSocket videoSocket;
        final UdpPacketizer packetizer;
        final LocalServerSocket localVideoServer;
        final String ctrlSocketName;

        if (ctrlSpec.startsWith("localabstract:")) {
            ctrlSocketName = ctrlSpec.substring("localabstract:".length());
        } else {
            ctrlSocketName = "udpmirror_ctrl";
        }

        if (localVideoStreamMode) {
            videoSocket = null;
            packetizer = null;
            localVideoServer = new LocalServerSocket(ctrlSocketName + "_vid");
            if (audioSockName == null && audioUdpPort == 0) {
                audioSockName = ctrlSocketName + "_aud";
            }
        } else {
            localVideoServer = null;
            videoSocket = new DatagramSocket();
            videoSocket.setSendBufferSize(2 * 1024 * 1024);
            UdpPacketizer.applyDscpTrafficClass(videoSocket);
            packetizer = new UdpPacketizer(videoSocket, macAddr, macVideoPort);
            packetizer.setPacingBitrateBps(bitrateBps);
            packetizer.setRsFecEnabled(initRsFec);
        }
        activePacketizer = packetizer;

        final InputInjector inputInjector = new InputInjector();
        activeInputInjector = inputInjector;

        try {
            loopbackAddr = InetAddress.getByAddress(new byte[]{127, 0, 0, 1});
        } catch (Throwable ignored) {
            loopbackAddr = InetAddress.getLoopbackAddress();
        }
        try {
            activeAgentRelaySocket = new DatagramSocket();
        } catch (Throwable ignored) {}

        activeHealthMonitor = new DeviceHealthMonitor();
        acquirePowerAndWifiLocks();
        VibratorBridge vibratorBridge = new VibratorBridge(Server::pushHapticEvent);
        activeVibratorBridge = vibratorBridge;
        vibratorBridge.start();

        final boolean restoreScreenOff = initialScreenOff;
        desiredPanelOff.set(initialScreenOff);
        Runtime.getRuntime().addShutdownHook(new Thread(() -> cleanupResources(restoreScreenOff), "udp-shutdown"));

        final LocalServerSocket localServer;
        final DatagramSocket udpCtrlSocket;
        final int headlessPort = initHeadlessPort;
        final String ownerTokenFile = initOwnerTokenFile;
        if (headlessPort > 0) {
            headlessMode.set(true);
        }
        if (headlessPort > 0 && "localabstract:udpmirror_ctrl".equals(ctrlSpec)) {
            localMode.set(false);
            localServer = null;
            udpCtrlSocket = null;
            Thread hThread = new Thread(
                    () -> runHeadlessControlLoop(headlessPort, ownerTokenFile, inputInjector),
                    "omni-headless-ctrl"
            );
            hThread.setDaemon(true);
            hThread.start();
        } else if (ctrlSpec.startsWith("localabstract:")) {
            localMode.set(true);
            localServer = new LocalServerSocket(ctrlSocketName);
            udpCtrlSocket = null;
        } else {
            localMode.set(false);
            localServer = null;
            int deviceCtrlPort = Integer.parseInt(ctrlSpec);
            udpCtrlSocket = new DatagramSocket(deviceCtrlPort);
            udpCtrlSocket.setReceiveBufferSize(512 * 1024);
            udpCtrlSocket.setSoTimeout(500);
            UdpPacketizer.applyDscpTrafficClass(udpCtrlSocket);
        }
        if (headlessPort > 0 && !("localabstract:udpmirror_ctrl".equals(ctrlSpec))) {
            Thread hThread = new Thread(
                    () -> runHeadlessControlLoop(headlessPort, ownerTokenFile, inputInjector),
                    "omni-headless-ctrl"
            );
            hThread.setDaemon(true);
            hThread.start();
        }

        // Bind AudioEngine sockets BEFORE printing "UDPMirror control ready:" so clients can connect immediately
        AudioEngine audioEngine = null;
        if (audioSockName != null || audioUdpPort > 0) {
            try {
                audioEngine = new AudioEngine(
                        macAddr,
                        audioUdpPort,
                        audioSockName,
                        localVideoStreamMode,
                        Server::pushAudioStatusNow
                );
                activeAudioEngine = audioEngine;
                audioEngine.setConfig(initMediaMode, initCallMode, initSyncDelay, initAudioFlags);
            } catch (Throwable t) {
                System.err.println("AudioEngine init warning (video continues): " + t.getMessage());
            }
        }

        // Print ready banner AFTER all LocalServerSockets (ctrl, _vid, _aud) are bound
        if (localMode.get()) {
            System.err.println("UDPMirror control ready: " + ctrlSpec
                    + (localVideoServer != null ? " vid=" + ctrlSocketName + "_vid" : "")
                    + (audioSockName != null ? " aud=" + audioSockName : ""));
        }

        if (initialScreenOff) {
            SurfaceControlCompat.setDisplayPowerMode(SurfaceControlCompat.POWER_MODE_OFF);
        }

        if (localVideoServer != null) {
            Thread vidAcceptThread = new Thread(() -> runLocalVideoAcceptLoop(localVideoServer), "vid-local-acc");
            vidAcceptThread.setDaemon(true);
            vidAcceptThread.start();
        }

        if (audioEngine != null) {
            audioEngine.start();
        }
        if (initMcastEnable && !localVideoStreamMode) {
            applyMulticastConfig(true, initMcastGroup, initMcastVidPort, initMcastAudPort);
        }

        Thread ctrlThread = new Thread(() -> {
            if (localServer != null) {
                runLocalControlLoop(localServer, inputInjector);
            } else if (udpCtrlSocket != null) {
                runUdpControlLoop(udpCtrlSocket, inputInjector);
            }
        }, "udp-ctrl");
        ctrlThread.setDaemon(true);
        ctrlThread.start();

        Thread watchThread = new Thread(Server::runDisplayAndWatchdogLoop, "udp-watch");
        watchThread.setDaemon(true);
        watchThread.start();

        Thread secWatchThread = new Thread(Server::runSecureAndKeyguardWatchLoop, "secure-watch");
        secWatchThread.setDaemon(true);
        secWatchThread.start();

        Thread netThread = new Thread(() -> runNetSenderLoop(packetizer, localVideoStreamMode), "udp-net");
        netThread.setDaemon(true);
        netThread.setPriority(Thread.MAX_PRIORITY);
        frameRing.setConsumerThread(netThread);
        netThread.start();

        try {
            runEncodeLoop(maxSize, bitrateBps, fps);
        } finally {
            stopServer();
            try { netThread.join(250L); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
            cleanupResources(initialScreenOff);
            if (udpCtrlSocket != null) {
                try { udpCtrlSocket.close(); } catch (Throwable ignored) {}
            }
            if (localServer != null) {
                try { localServer.close(); } catch (Throwable ignored) {}
            }
            if (localVideoServer != null) {
                try { localVideoServer.close(); } catch (Throwable ignored) {}
            }
            if (videoSocket != null) {
                try { videoSocket.close(); } catch (Throwable ignored) {}
            }
        }
        System.exit(0);
    }

    private static void cleanupResources(boolean restoreInitialScreenOff) {
        stopServer();
        CameraStreamer cs = activeCameraStreamer;
        activeCameraStreamer = null;
        if (cs != null) {
            try { cs.stop(); } catch (Throwable ignored) {}
        }
        InputInjector inj = activeInputInjector;
        if (inj != null) {
            try { inj.setTargetDisplayId(0); } catch (Throwable ignored) {}
        }
        VibratorBridge vb = activeVibratorBridge;
        activeVibratorBridge = null;
        if (vb != null) {
            try { vb.stop(); } catch (Throwable ignored) {}
        }
        AudioEngine ae = activeAudioEngine;
        activeAudioEngine = null;
        if (ae != null) {
            try { ae.stopAndRestore(); } catch (Throwable ignored) {}
        }
        UdpPacketizer pkt = activePacketizer;
        activePacketizer = null;
        if (pkt != null) {
            try { pkt.clearMulticastTarget(); } catch (Throwable ignored) {}
        }
        if (cleanupRan.compareAndSet(false, true)) {
            vmDisplayModified.set(false);
            try { SurfaceControlCompat.restoreOriginalOrientation(); } catch (Throwable ignored) {}
            if (restoreInitialScreenOff) {
                try { SurfaceControlCompat.setDisplayPowerMode(SurfaceControlCompat.POWER_MODE_OFF); } catch (Throwable ignored) {}
            }
        }
        DatagramSocket agentSock = activeAgentRelaySocket;
        activeAgentRelaySocket = null;
        if (agentSock != null) {
            try { agentSock.close(); } catch (Throwable ignored) {}
        }
        releasePowerAndWifiLocks();
    }

    private static int parseIntSafe(String s, int fallback) {
        try { return Integer.parseInt(s.trim()); } catch (Throwable ignored) { return fallback; }
    }

    private static void runLocalVideoAcceptLoop(LocalServerSocket vidServer) {
        while (running.get() && vidServer != null) {
            LocalSocket sock = null;
            try {
                sock = vidServer.accept();
                try { sock.setSendBufferSize(2 * 1024 * 1024); } catch (Throwable ignored) {}
                activeLocalVideoOut = new DataOutputStream(new BufferedOutputStream(sock.getOutputStream(), 128 * 1024));
                requestSyncFrameNow();
            } catch (IOException io) {
                if (running.get()) {
                    System.err.println("Local video accept ended: " + io.getMessage());
                }
                if (sock != null) {
                    try { sock.close(); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private static void runNetSenderLoop(UdpPacketizer packetizer, boolean localVideoStreamMode) {
        frameRing.setConsumerThread(Thread.currentThread());
        byte[] cachedConfig = null;
        int cachedConfigCodecId = -1;
        byte[] keyScratch = new byte[256 * 1024];
        byte[] vidHdr = new byte[18];
        int localFrameSeq = 0;
        double tcpSendEwmaMs = 0.0;
        int localDroppedSinceReport = 0;
        long lastTcpAbrReportMs = System.currentTimeMillis();
        boolean needIdrAfterDrop = false;
        long lastIdrReqMs = 0L;

        while (running.get()) {
            FrameRingBuffer.Slot slot = frameRing.pollOrPark(running);
            if (slot == null) {
                continue;
            }
            try {
                if (localVideoStreamMode) {
                    if (slot.isConfig) {
                        cachedConfig = Arrays.copyOf(slot.data, slot.length);
                        cachedConfigCodecId = slot.codecId;
                    } else if (cachedConfig != null && cachedConfigCodecId != slot.codecId) {
                        cachedConfig = null;
                        cachedConfigCodecId = -1;
                    }
                    DataOutputStream vOut = activeLocalVideoOut;
                    if (vOut != null && slot.length > 0) {
                        long nowMs = System.currentTimeMillis();
                        long ageMs = slot.produceTimeNs > 0L
                                ? (System.nanoTime() - slot.produceTimeNs) / 1_000_000L
                                : 0L;
                        int pending = frameRing.pendingCount();
                        boolean shouldDropP = !slot.isConfig && !slot.isKey
                                && (needIdrAfterDrop || ageMs > 70L || (pending >= 2 && tcpSendEwmaMs >= 20.0));
                        if (shouldDropP) {
                            localDroppedSinceReport++;
                            needIdrAfterDrop = true;
                            if (nowMs - lastIdrReqMs >= 400L) {
                                lastIdrReqMs = nowMs;
                                requestSyncFrameNow();
                            }
                        } else {
                            if (slot.isKey) {
                                needIdrAfterDrop = false;
                            }
                            byte[] payload = slot.data;
                            int totalLen = slot.length;
                            if (slot.isKey && cachedConfig != null && cachedConfig.length > 0
                                    && cachedConfigCodecId == slot.codecId
                                    && !startsWith(slot.data, slot.length, cachedConfig)) {
                                int needed = cachedConfig.length + slot.length;
                                if (keyScratch.length < needed) {
                                    keyScratch = new byte[Math.max(needed, keyScratch.length * 2)];
                                }
                                System.arraycopy(cachedConfig, 0, keyScratch, 0, cachedConfig.length);
                                System.arraycopy(slot.data, 0, keyScratch, cachedConfig.length, slot.length);
                                payload = keyScratch;
                                totalLen = needed;
                            }
                            int flags = (slot.isConfig ? UdpPacketizer.FLAG_CONFIG : 0)
                                    | (slot.isKey ? UdpPacketizer.FLAG_KEYFRAME : 0)
                                    | UdpPacketizer.codecAndSourceFlags(slot.codecId, slot.isCameraStream);
                            int seq = ++localFrameSeq;
                            writeIntBE(vidHdr, 0, VIDEO_STREAM_MAGIC);
                            writeIntBE(vidHdr, 4, seq);
                            vidHdr[8] = (byte) (flags & 0xFF);
                            vidHdr[9] = (byte) (slot.rotation & 0x0F);
                            vidHdr[10] = (byte) ((slot.vidW >>> 8) & 0xFF);
                            vidHdr[11] = (byte) (slot.vidW & 0xFF);
                            vidHdr[12] = (byte) ((slot.vidH >>> 8) & 0xFF);
                            vidHdr[13] = (byte) (slot.vidH & 0xFF);
                            writeIntBE(vidHdr, 14, totalLen);

                            long t0Ns = System.nanoTime();
                            vOut.write(vidHdr, 0, 18);
                            vOut.write(payload, 0, totalLen);
                            vOut.flush();
                            double sendMs = (System.nanoTime() - t0Ns) / 1_000_000.0;
                            tcpSendEwmaMs = (tcpSendEwmaMs == 0.0) ? sendMs : (tcpSendEwmaMs * 0.75 + sendMs * 0.25);
                        }
                        if (nowMs - lastTcpAbrReportMs >= 250L) {
                            lastTcpAbrReportMs = nowMs;
                            AeronRateController rc = activeRateController;
                            if (rc != null) {
                                rc.onTcpBackpressure(Math.round(tcpSendEwmaMs), localDroppedSinceReport, nowMs);
                                localDroppedSinceReport = 0;
                                int newBps = rc.pollPendingBitrateUpdate(nowMs);
                                if (newBps > 0) {
                                    applyVideoBitrateNow(newBps);
                                }
                            }
                        }
                    }
                } else if (packetizer != null) {
                    packetizer.sendFrame(
                            slot.data,
                            slot.length,
                            slot.isConfig,
                            slot.isKey,
                            slot.rotation,
                            slot.vidW,
                            slot.vidH,
                            slot.codecId,
                            slot.isCameraStream
                    );
                }
            } catch (IOException io) {
                if (running.get()) {
                    System.err.println("UDPMirror net send error: " + io.getMessage());
                }
                if (localVideoStreamMode) {
                    activeLocalVideoOut = null;
                }
            } finally {
                frameRing.commitConsume();
            }
        }
    }

    private static boolean startsWith(byte[] hay, int len, byte[] prefix) {
        if (len < prefix.length) return false;
        for (int i = 0; i < prefix.length; i++) {
            if (hay[i] != prefix[i]) return false;
        }
        return true;
    }

    private static void writeIntBE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 24) & 0xFF);
        b[off + 1] = (byte) ((v >>> 16) & 0xFF);
        b[off + 2] = (byte) ((v >>> 8) & 0xFF);
        b[off + 3] = (byte) (v & 0xFF);
    }

    private static void runDisplayAndWatchdogLoop() {
        final long startMs = System.currentTimeMillis();
        long lastUserActivityPokeMs = startMs;
        int tickCount = 0;
        boolean lastThermalThrottled = false;
        while (running.get()) {
            try {
                Thread.sleep(200L);
            } catch (InterruptedException ignored) {
                break;
            }
            tickCount++;
            long now = System.currentTimeMillis();
            if (localMode.get()) {
                if (!ctrlConnected.get() && now - startMs > 15000L) {
                    System.err.println("UDPMirror control connect timeout (15s), exiting.");
                    stopServer();
                    break;
                }
                if (ctrlConnected.get() && now - lastHeartbeatMs.get() > 15000L) {
                    System.err.println("UDPMirror local watchdog timeout (no heartbeat for 15s), exiting.");
                    stopServer();
                    break;
                }
                if ((tickCount & 1) == 0 && ctrlConnected.get()) {
                    DataOutputStream cout = activeCtrlOut;
                    InputInjector inj = activeInputInjector;
                    if (cout != null && inj != null && !inj.isCommitClipboardBusy()) {
                        try {
                            String clip = inj.getClipboardText();
                            if (clip != null && !clip.isEmpty() && !clip.equals(lastSyncedClipboard.get())) {
                                lastSyncedClipboard.set(clip);
                                sendClipboardReply(cout, clip);
                            }
                        } catch (Throwable ignored) {}
                    }
                }
            } else if (headlessMode.get()) {
                // Keep Magisk/KernelSU headless daemon alive across idle periods and reconnects.
            } else {
                if (now - startMs > 5000L && now - lastHeartbeatMs.get() > 20000L) {
                    System.err.println("UDPMirror watchdog timeout (no keepalive for 20s), exiting.");
                    stopServer();
                    break;
                }
            }
            if (ctrlConnected.get() && now - lastUserActivityPokeMs > 6000L) {
                lastUserActivityPokeMs = now;
                SurfaceControlCompat.pokeUserActivity();
            }

            if (!virtualDisplayActive.get() && cameraStreamMode.get() == CameraStreamer.MODE_SCREEN) {
                SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo(0);
                int oldW = dispW.get();
                int oldH = dispH.get();
                int oldRot = dispRot.get();
                if (info.width != oldW || info.height != oldH || info.rotation != oldRot) {
                    dispW.set(info.width);
                    dispH.set(info.height);
                    dispRot.set(info.rotation);
                    dispLayerStack.set(info.layerStack);
                    reconfigNeeded.set(true);
                    if (info.rotation != oldRot) {
                        pushAudioStatusNow();
                    }
                }
            }

            if ((tickCount % 10) == 0) {
                DeviceHealthMonitor mon = activeHealthMonitor;
                AeronRateController rc = activeRateController;
                if (mon != null && rc != null) {
                    try {
                        DeviceHealthMonitor.HealthSnapshot snap = mon.sample(
                                cachedKeyguardLocked.get(),
                                cachedSecureScreen.get(),
                                cachedInteractive.get()
                        );
                        rc.onTemperatureSample(snap.tempTenthsC);
                        int newBps = rc.pollPendingBitrateUpdate(now);
                        if (newBps > 0) {
                            applyVideoBitrateNow(newBps);
                            UdpPacketizer pkt = activePacketizer;
                            if (pkt != null) {
                                pkt.setPacingBitrateBps(newBps);
                            }
                            pushTransportStatsNow();
                        } else if (rc.isThermalThrottled() != lastThermalThrottled) {
                            pushTransportStatsNow();
                        }
                        lastThermalThrottled = rc.isThermalThrottled();
                    } catch (Throwable ignored) {}
                }
            }

            if ((tickCount % 5) == 0 && ctrlConnected.get()) {
                pushTransportStatsNow();
            }
            if ((tickCount % 25) == 0 && ctrlConnected.get()) {
                pushDeviceHealthNow();
            }
            if ((tickCount % 10) == 0 && multicastActive.get()) {
                requestSyncFrameNow();
            }
        }
    }

    public static String computeHeadlessHmac(String token, String nonceHex) {
        return HeadlessAuth.computeHmac(token, nonceHex);
    }

    public static boolean verifyHeadlessHandshake(String expectedToken, String nonceHex, String clientHmacHex) {
        return HeadlessAuth.verifyHandshake(expectedToken, nonceHex, clientHmacHex);
    }

    private static String readOwnerTokenFile(String path) {
        if (path == null || path.trim().isEmpty()) return "";
        try {
            File f = new File(path.trim());
            if (!f.isFile()) return "";
            return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8).trim();
        } catch (Throwable ignored) {
            return "";
        }
    }

    private static String readAsciiLine(java.io.InputStream in, int maxLen) throws IOException {
        java.io.ByteArrayOutputStream buf = new java.io.ByteArrayOutputStream(64);
        int prev = -1;
        while (buf.size() < maxLen) {
            int b = in.read();
            if (b < 0) {
                if (buf.size() == 0) return null;
                break;
            }
            if (b == '\n') {
                byte[] arr = buf.toByteArray();
                int end = (prev == '\r' && arr.length > 0) ? arr.length - 1 : arr.length;
                return new String(arr, 0, end, StandardCharsets.US_ASCII);
            }
            buf.write(b);
            prev = b;
        }
        return new String(buf.toByteArray(), StandardCharsets.US_ASCII);
    }

    private static void runHeadlessControlLoop(int port, String tokenFile, InputInjector inputInjector) {
        ServerSocket ss = null;
        SecureRandom rng = new SecureRandom();
        try {
            ss = new ServerSocket(port);
            ss.setReuseAddress(true);
            System.out.println("UDPMirror headless ready: port=" + port);
            while (running.get()) {
                Socket sock = null;
                try {
                    sock = ss.accept();
                    sock.setTcpNoDelay(true);
                    sock.setSoTimeout(8_000);
                    String expectedToken = readOwnerTokenFile(tokenFile);
                    if (expectedToken.isEmpty()) {
                        System.err.println("Headless auth rejected: missing owner token file " + tokenFile);
                        continue;
                    }
                    byte[] nonceBytes = new byte[16];
                    rng.nextBytes(nonceBytes);
                    StringBuilder nsb = new StringBuilder(32);
                    for (byte b : nonceBytes) nsb.append(String.format(java.util.Locale.ROOT, "%02x", b & 0xFF));
                    String nonceHex = nsb.toString();

                    DataOutputStream out = new DataOutputStream(new BufferedOutputStream(sock.getOutputStream()));
                    out.write(("OMNI-HEADLESS-V1 " + nonceHex + "\n").getBytes(StandardCharsets.US_ASCII));
                    out.flush();

                    DataInputStream in = new DataInputStream(new BufferedInputStream(sock.getInputStream()));
                    String authLine = readAsciiLine(in, 256);
                    if (authLine == null || !authLine.startsWith("AUTH ")) {
                        out.write("ERR AUTH_REQUIRED\n".getBytes(StandardCharsets.US_ASCII));
                        out.flush();
                        continue;
                    }
                    String providedHmac = authLine.substring(5).trim();
                    if (!verifyHeadlessHandshake(expectedToken, nonceHex, providedHmac)) {
                        out.write("ERR BAD_AUTH\n".getBytes(StandardCharsets.US_ASCII));
                        out.flush();
                        continue;
                    }
                    out.write("OK READY\n".getBytes(StandardCharsets.US_ASCII));
                    out.flush();

                    sock.setSoTimeout(16_000);
                    ctrlConnected.set(true);
                    lastHeartbeatMs.set(System.currentTimeMillis());
                    synchronized (out) {
                        out.writeInt(REPLY_HELLO);
                        out.flush();
                    }
                    activeCtrlOut = out;
                    pushAudioStatusNow();
                    pushTransportStatsNow();
                    pushDeviceHealthNow();

                    while (running.get()) {
                        int magic;
                        try {
                            magic = in.readInt();
                        } catch (SocketTimeoutException ste) {
                            if (!running.get() || System.currentTimeMillis() - lastHeartbeatMs.get() > 15_000L) {
                                break;
                            }
                            continue;
                        }
                        if (magic != CTRL_MAGIC) break;
                        int seq = in.readInt();
                        int cmd = in.readInt();
                        int p1 = in.readInt();
                        lastHeartbeatMs.set(System.currentTimeMillis());
                        if (isVariableTextCmd(cmd)) {
                            int textLen = Math.max(0, Math.min(p1, 65536));
                            byte[] tb = new byte[textLen];
                            if (textLen > 0) in.readFully(tb);
                            handleVariableTextCommand(cmd, new String(tb, StandardCharsets.UTF_8), inputInjector);
                            continue;
                        }
                        int p2 = in.readInt();
                        int p3 = in.readInt();
                        if (cmd == CMD_STOP) break;
                        handleControlCommand(cmd, seq, p1, p2, p3, inputInjector, out);
                    }
                } catch (Throwable ignored) {
                    // Stay alive for next reconnect/Wi-Fi switch!
                } finally {
                    activeCtrlOut = null;
                    ctrlConnected.set(false);
                    if (sock != null) {
                        try { sock.close(); } catch (Throwable ignored) {}
                    }
                }
            }
        } catch (IOException e) {
            System.err.println("Headless control server failed on :" + port + ": " + e.getMessage());
        } finally {
            if (ss != null) {
                try { ss.close(); } catch (Throwable ignored) {}
            }
        }
    }

    private static void runLocalControlLoop(LocalServerSocket serverSock, InputInjector inputInjector) {
        activeLocalServerSock = serverSock;
        LocalSocket client = null;
        try {
            client = serverSock.accept();
            activeLocalCtrlClient = client;
            try {
                client.setSoTimeout(16_000);
            } catch (Throwable ignored) {}
            ctrlConnected.set(true);
            lastHeartbeatMs.set(System.currentTimeMillis());

            DataInputStream in = new DataInputStream(new BufferedInputStream(client.getInputStream()));
            DataOutputStream out = new DataOutputStream(new BufferedOutputStream(client.getOutputStream()));

            synchronized (out) {
                out.writeInt(REPLY_HELLO);
                out.flush();
            }
            activeCtrlOut = out;
            pushAudioStatusNow();
            pushTransportStatsNow();
            pushDeviceHealthNow();

            while (running.get()) {
                int magic;
                try {
                    magic = in.readInt();
                } catch (SocketTimeoutException ste) {
                    if (!running.get() || System.currentTimeMillis() - lastHeartbeatMs.get() > 15_000L) {
                        break;
                    }
                    continue;
                }
                if (magic != CTRL_MAGIC) {
                    break;
                }
                int seq = in.readInt();
                int cmd = in.readInt();
                int p1 = in.readInt();
                lastHeartbeatMs.set(System.currentTimeMillis());

                if (isVariableTextCmd(cmd)) {
                    int textLen = Math.max(0, Math.min(p1, 65536));
                    byte[] tb = new byte[textLen];
                    if (textLen > 0) {
                        in.readFully(tb);
                    }
                    String text = new String(tb, StandardCharsets.UTF_8);
                    handleVariableTextCommand(cmd, text, inputInjector);
                    continue;
                }

                int p2 = in.readInt();
                int p3 = in.readInt();
                if (cmd == CMD_STOP) {
                    stopServer();
                    return;
                }
                handleControlCommand(cmd, seq, p1, p2, p3, inputInjector, out);
            }
        } catch (EOFException eof) {
            // Client closed cleanly
        } catch (IOException io) {
            if (running.get()) {
                System.err.println("UDPMirror local control IO ended: " + io.getMessage());
            }
        } finally {
            activeCtrlOut = null;
            activeLocalCtrlClient = null;
            activeLocalServerSock = null;
            stopServer();
            if (client != null) {
                try { client.close(); } catch (Throwable ignored) {}
            }
            try { serverSock.close(); } catch (Throwable ignored) {}
        }
    }

    private static void runUdpControlLoop(DatagramSocket ctrlSocket, InputInjector inputInjector) {
        byte[] buf = new byte[8192];
        int[] recentDiscreteSeqs = new int[64];
        int ringIdx = 0;

        while (running.get()) {
            DatagramPacket pkt = new DatagramPacket(buf, buf.length);
            try {
                ctrlSocket.receive(pkt);
            } catch (Exception e) {
                continue;
            }
            int len = pkt.getLength();
            if (len < 16) continue;

            int magic = readIntBE(buf, 0);
            if (magic != CTRL_MAGIC) continue;

            int seq = readIntBE(buf, 4);
            int cmd = readIntBE(buf, 8);
            int p1 = readIntBE(buf, 12);
            int p2 = (len >= 20) ? readIntBE(buf, 16) : 0;
            int p3 = (len >= 24) ? readIntBE(buf, 20) : 0;

            lastHeartbeatMs.set(System.currentTimeMillis());

            if (cmd != CMD_MOVE && cmd != CMD_SCROLL && cmd != CMD_KEEPALIVE && cmd != CMD_PINCH_MOVE) {
                boolean dup = false;
                for (int s : recentDiscreteSeqs) {
                    if (s == seq && seq != 0) {
                        dup = true;
                        break;
                    }
                }
                if (dup) continue;
                recentDiscreteSeqs[ringIdx] = seq;
                ringIdx = (ringIdx + 1) % recentDiscreteSeqs.length;
            }

            if (isVariableTextCmd(cmd)) {
                int textLen = Math.min(Math.max(0, p1), len - 16);
                if (textLen > 0 || cmd == CMD_SET_VIRTUAL_DISPLAY) {
                    String text = textLen > 0 ? new String(buf, 16, textLen, StandardCharsets.UTF_8) : "";
                    handleVariableTextCommand(cmd, text, inputInjector);
                }
                continue;
            }

            if (cmd == CMD_STOP) {
                stopServer();
                return;
            }
            handleControlCommand(cmd, seq, p1, p2, p3, inputInjector, null);
        }
    }

    private static void handleControlCommand(
            int cmd,
            int seq,
            int p1,
            int p2,
            int p3,
            InputInjector inputInjector,
            DataOutputStream out
    ) {
        int w = dispW.get();
        int h = dispH.get();

        try {
            switch (cmd) {
                case CMD_DOWN:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.touchDown(p1, p2, w, h);
                    break;
                case CMD_MOVE:
                    noteUserActivityForVrr(false);
                    inputInjector.touchMove(p1, p2, w, h);
                    break;
                case CMD_UP:
                    noteUserActivityForVrr(false);
                    inputInjector.touchUp(p1, p2, w, h);
                    requestSecureProbeSoon();
                    break;
                case CMD_SCROLL:
                    noteUserActivityForVrr(false);
                    inputInjector.scroll(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2, p3, w, h);
                    break;
                case CMD_KEY:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.keyAction(p1, p2, p3);
                    requestSecureProbeSoon();
                    break;
                case CMD_REQUEST_IDR:
                    requestSyncFrameNow();
                    break;
                case CMD_SCREEN_POWER:
                    desiredPanelOff.set(p1 == 0);
                    SurfaceControlCompat.setDisplayPowerMode(
                            p1 == 0 ? SurfaceControlCompat.POWER_MODE_OFF : SurfaceControlCompat.POWER_MODE_NORMAL
                    );
                    pushDeviceHealthNow();
                    break;
                case CMD_KEEPALIVE:
                    break;
                case CMD_PINCH_DOWN:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.pinchDown(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_MOVE:
                    noteUserActivityForVrr(false);
                    inputInjector.pinchMove(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_UP:
                    noteUserActivityForVrr(false);
                    inputInjector.pinchUp(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    requestSecureProbeSoon();
                    break;
                case CMD_WAKE_UNLOCK:
                    SurfaceControlCompat.wakeDeviceAndPreservePanel(desiredPanelOff.get(), inputInjector);
                    SurfaceControlCompat.pokeUserActivity();
                    if (p1 == 0) {
                        SurfaceControlCompat.dismissKeyguardAsync();
                    }
                    cachedInteractive.set(true);
                    noteUserActivityForVrr(true);
                    requestSecureProbeSoon();
                    break;
                case CMD_ROTATE:
                    noteUserActivityForVrr(false);
                    SurfaceControlCompat.toggleRotation(dispRot.get());
                    break;
                case CMD_COPY_SYNC:
                    inputInjector.keyAction(278, 2, 0);
                    Thread.sleep(45L);
                    sendClipboardReply(out, inputInjector.getClipboardText());
                    break;
                case CMD_GET_CLIPBOARD:
                    sendClipboardReply(out, inputInjector.getClipboardText());
                    break;
                case CMD_PING:
                    sendPongReply(out, seq);
                    break;
                case CMD_SET_VM_DISPLAY:
                    if (p3 == 0) {
                        SurfaceControlCompat.resetVmDisplay();
                        vmDisplayModified.set(false);
                    } else {
                        int vmW = p1 & 0xFFFF;
                        int vmH = (p1 >>> 16) & 0xFFFF;
                        SurfaceControlCompat.setVmDisplay(vmW, vmH, p2);
                        vmDisplayModified.set(true);
                    }
                    reconfigNeeded.set(true);
                    break;
                case CMD_SET_AUDIO_CONFIG:
                    if (activeAudioEngine != null) {
                        int delayMs = p3 & 0xFFFF;
                        int flags = (p3 >>> 16) & 0xFFFF;
                        activeAudioEngine.setConfig(p1, p2, delayMs, flags);
                    }
                    break;
                case CMD_SET_AUDIO_SYNC_OFFSET:
                    if (activeAudioEngine != null) {
                        activeAudioEngine.setSyncDelayMs(p1);
                    }
                    break;
                case CMD_SET_ORIENTATION:
                    SurfaceControlCompat.applyOrientationMode(p1, (p2 & 0x01) != 0);
                    pushAudioStatusNow();
                    break;
                case CMD_RECEIVER_STATUS:
                    handleReceiverStatus(p1, p2, p3);
                    break;
                case CMD_NACK_IDR:
                    if (activePacketizer != null) {
                        activePacketizer.retransmitChunks(p1, p2, p3);
                    }
                    break;
                case CMD_SET_MULTICAST:
                    if (!localVideoModeFlag.get()) {
                        int g = (p2 != 0) ? p2 : DEFAULT_MCAST_GROUP_BE;
                        int vp = (p3 & 0xFFFF);
                        int ap = ((p3 >>> 16) & 0xFFFF);
                        if (p1 == 0) {
                            if (activePacketizer != null && vp > 0) {
                                activePacketizer.setUnicastPort(vp);
                            }
                            if (activeAudioEngine != null && ap > 0) {
                                activeAudioEngine.setUnicastPort(ap);
                            }
                        }
                        applyMulticastConfig(
                                p1 != 0,
                                g,
                                vp != 0 ? vp : DEFAULT_MCAST_VIDEO_PORT,
                                ap != 0 ? ap : DEFAULT_MCAST_AUDIO_PORT
                        );
                    }
                    break;
                case CMD_SET_BITRATE: {
                    int clamped = Math.max(500_000, Math.min(50_000_000, p1));
                    applyVideoBitrateNow(clamped);
                    if (activePacketizer != null) {
                        activePacketizer.setPacingBitrateBps(clamped);
                    }
                    pushTransportStatsNow();
                    break;
                }
                case CMD_INJECT_LOCATION:
                    relayAgentGps(p1, p2, p3);
                    break;
                case CMD_SET_VIDEO_CODEC: {
                    v7Negotiated.set(true);
                    int codecId = (p1 >= 0 && p1 <= 3) ? p1 : UdpPacketizer.CODEC_AUTO;
                    boolean newIntra = (p2 & 0x01) != 0;
                    boolean newLowLat = (p2 & 0x02) != 0;
                    boolean newVrr = (p2 & 0x04) != 0;
                    boolean newTherm = (p2 & 0x08) != 0;
                    boolean newRsFec = (p2 & 0x10) != 0;

                    boolean codecChanged = requestedCodecMode.getAndSet(codecId) != codecId
                            || intraRefreshEnabled.getAndSet(newIntra) != newIntra
                            || lowLatencyEnabled.getAndSet(newLowLat) != newLowLat;
                    vrrEnabled.set(newVrr);
                    if (!newVrr) {
                        noteUserActivityForVrr(true);
                    }
                    AeronRateController rc = activeRateController;
                    if (rc != null) {
                        rc.setThermalAbrEnabled(newTherm);
                    }
                    UdpPacketizer pkt = activePacketizer;
                    if (pkt != null) {
                        boolean prevRs = pkt.isRsFecEnabled();
                        pkt.setRsFecEnabled(newRsFec);
                        if (newRsFec && !prevRs) {
                            requestSyncFrameNow();
                        }
                    }
                    if (codecChanged) {
                        reconfigNeeded.set(true);
                    }
                    pushTransportStatsNow();
                    break;
                }
                case CMD_SET_CAMERA_STREAM: {
                    v7Negotiated.set(true);
                    int mode = (p1 == CameraStreamer.MODE_REAR_CAM || p1 == CameraStreamer.MODE_FRONT_CAM)
                            ? p1 : CameraStreamer.MODE_SCREEN;
                    int reqW = p2 & 0xFFFF;
                    int reqH = (p2 >>> 16) & 0xFFFF;
                    int reqFps = p3 > 0 ? Math.max(15, Math.min(60, p3)) : 30;
                    cameraReqW.set(reqW > 0 ? reqW : 1280);
                    cameraReqH.set(reqH > 0 ? reqH : 720);
                    cameraReqFps.set(reqFps);
                    cameraStreamMode.set(mode);
                    if (mode != CameraStreamer.MODE_SCREEN) {
                        virtualDisplayActive.set(false);
                        activeVirtualDisplayId.set(0);
                        inputInjector.setTargetDisplayId(0);
                    }
                    noteUserActivityForVrr(true);
                    reconfigNeeded.set(true);
                    pushTransportStatsNow();
                    break;
                }
                case CMD_GAMEPAD_EVENT:
                    v7Negotiated.set(true);
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.injectGamepadEvent(p1, p2, p3);
                    break;
                case CMD_SET_THERMAL_POLICY: {
                    v7Negotiated.set(true);
                    AeronRateController rc = activeRateController;
                    if (rc != null) {
                        rc.setThermalCapTenthsC(Math.max(0, p1));
                        int newBps = rc.pollPendingBitrateUpdate(System.currentTimeMillis());
                        if (newBps > 0) {
                            applyVideoBitrateNow(newBps);
                            UdpPacketizer pkt = activePacketizer;
                            if (pkt != null) pkt.setPacingBitrateBps(newBps);
                        }
                    }
                    boolean enableVrr = (p2 != 0);
                    vrrEnabled.set(enableVrr);
                    if (!enableVrr) {
                        noteUserActivityForVrr(true);
                    }
                    pushTransportStatsNow();
                    break;
                }
                case CMD_SET_RELAY_TARGET: {
                    v7Negotiated.set(true);
                    UdpPacketizer pkt = activePacketizer;
                    if (pkt != null && !localVideoModeFlag.get()) {
                        if (p1 == 0 && p2 == 0) {
                            pkt.setUnicastTarget(initialMacAddr, initialMacVideoPort);
                            requestSyncFrameNow();
                        } else {
                            InetAddress targetAddr = null;
                            if (p1 != 0) {
                                byte[] ab = {
                                        (byte) ((p1 >>> 24) & 0xFF),
                                        (byte) ((p1 >>> 16) & 0xFF),
                                        (byte) ((p1 >>> 8) & 0xFF),
                                        (byte) (p1 & 0xFF)
                                };
                                targetAddr = InetAddress.getByAddress(ab);
                            }
                            int targetPort = (p2 > 0 && p2 <= 65535) ? p2 : 0;
                            pkt.setUnicastTarget(targetAddr, targetPort);
                            requestSyncFrameNow();
                        }
                    }
                    break;
                }
                default:
                    break;
            }
        } catch (Throwable t) {
            System.err.println("UDPMirror ctrl error cmd=" + cmd + ": " + t);
        }
    }

    private static boolean isVariableTextCmd(int cmd) {
        return cmd == CMD_TEXT_PASTE
                || cmd == CMD_SET_CLIPBOARD
                || cmd == CMD_LAUNCH_PACKAGE
                || cmd == CMD_DISMISS_NOTIF
                || cmd == CMD_COMMIT_TEXT
                || cmd == CMD_TYPE_SECRET
                || cmd == CMD_SET_VIRTUAL_DISPLAY;
    }

    private static void handleVariableTextCommand(int cmd, String text, InputInjector inputInjector) {
        try {
            switch (cmd) {
                case CMD_TEXT_PASTE:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    lastSyncedClipboard.set(text);
                    inputInjector.pasteText(text);
                    break;
                case CMD_SET_CLIPBOARD:
                    inputInjector.cancelPendingClipboardRestore();
                    lastSyncedClipboard.set(text);
                    inputInjector.setClipboardText(text);
                    break;
                case CMD_LAUNCH_PACKAGE:
                    noteUserActivityForVrr(false);
                    SurfaceControlCompat.wakeDeviceAndPreservePanel(desiredPanelOff.get(), inputInjector);
                    handleLaunchPackage(text);
                    break;
                case CMD_DISMISS_NOTIF:
                    handleDismissNotif(text);
                    break;
                case CMD_COMMIT_TEXT:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.commitUnicodeText(text);
                    requestSecureProbeSoon();
                    break;
                case CMD_TYPE_SECRET:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    noteUserActivityForVrr(false);
                    inputInjector.typeSecretText(text);
                    requestSecureProbeSoon();
                    break;
                case CMD_SET_VIRTUAL_DISPLAY:
                    v7Negotiated.set(true);
                    handleSetVirtualDisplay(text, inputInjector);
                    break;
                default:
                    break;
            }
        } catch (Throwable t) {
            System.err.println("UDPMirror text error cmd=" + cmd + ": " + t);
        }
    }

    private static void handleSetVirtualDisplay(String payload, InputInjector inputInjector) {
        String[] parts = (payload != null ? payload : "").split("\\|", 5);
        int action = parts.length >= 1 ? parseIntSafe(parts[0], 0) : 0;
        int reqW = parts.length >= 2 ? parseIntSafe(parts[1], 0) : 0;
        int reqH = parts.length >= 3 ? parseIntSafe(parts[2], 0) : 0;
        int reqDpi = parts.length >= 4 ? parseIntSafe(parts[3], 420) : 420;
        String pkg = parts.length >= 5 ? parts[4].trim() : "";

        if (action == 0) {
            virtualDisplayActive.set(false);
            virtualDisplayPendingPkg.set("");
            activeVirtualDisplayId.set(0);
            inputInjector.setTargetDisplayId(0);
            reconfigNeeded.set(true);
            noteUserActivityForVrr(true);
            pushTransportStatsNow();
            return;
        }

        if (reqW <= 0 || reqH <= 0) {
            SurfaceControlCompat.DisplayInfoData cur = SurfaceControlCompat.getDisplayInfo(0);
            reqW = cur.width;
            reqH = cur.height;
        }
        reqW = Math.max(320, Math.min(2560, reqW & ~1));
        reqH = Math.max(320, Math.min(2560, reqH & ~1));
        reqDpi = Math.max(120, Math.min(640, reqDpi > 0 ? reqDpi : 420));

        int curVdId = activeVirtualDisplayId.get();
        if (virtualDisplayActive.get()
                && curVdId > 0
                && cameraStreamMode.get() == CameraStreamer.MODE_SCREEN
                && virtualDispReqW.get() == reqW
                && virtualDispReqH.get() == reqH
                && virtualDispReqDpi.get() == reqDpi) {
            if (!pkg.isEmpty() && isSafePackageName(pkg)) {
                launchPackageOnDisplayAsync(pkg, curVdId);
            }
            noteUserActivityForVrr(false);
            return;
        }

        virtualDispReqW.set(reqW);
        virtualDispReqH.set(reqH);
        virtualDispReqDpi.set(reqDpi);
        virtualDisplayPendingPkg.set(pkg);
        cameraStreamMode.set(CameraStreamer.MODE_SCREEN);
        virtualDisplayActive.set(true);
        reconfigNeeded.set(true);
        noteUserActivityForVrr(true);
        pushTransportStatsNow();
    }

    private static void relayAgentGps(int latE6, int lonE6, int p3) {
        byte[] pkt = new byte[16];
        writeIntBE(pkt, 0, AGENT_MAGIC_OGPS);
        writeIntBE(pkt, 4, latE6);
        writeIntBE(pkt, 8, lonE6);
        writeIntBE(pkt, 12, p3);
        sendAgentDatagram(pkt, pkt.length);
    }

    private static void handleLaunchPackage(String payload) {
        if (payload == null || payload.isEmpty()) return;
        SurfaceControlCompat.pokeUserActivity();
        byte[] utf8 = payload.getBytes(StandardCharsets.UTF_8);
        boolean relayed = sendAgentTypedPayload(AGENT_MAGIC_OOPN, utf8);

        int nl = payload.indexOf('\n');
        String pkg = (nl >= 0 ? payload.substring(0, nl) : payload).trim();
        String notifKey = (nl >= 0 && nl + 1 < payload.length()) ? payload.substring(nl + 1).trim() : "";
        if (!pkg.isEmpty() && isSafePackageName(pkg) && (notifKey.isEmpty() || !relayed)) {
            launchPackageViaMonkeyAsync(pkg);
        }
    }

    private static void handleDismissNotif(String notifKey) {
        if (notifKey == null || notifKey.isEmpty()) return;
        byte[] utf8 = notifKey.getBytes(StandardCharsets.UTF_8);
        sendAgentTypedPayload(AGENT_MAGIC_ODIS, utf8);
    }

    private static boolean sendAgentTypedPayload(int magic, byte[] utf8) {
        byte[] pkt = new byte[8 + utf8.length];
        writeIntBE(pkt, 0, magic);
        writeIntBE(pkt, 4, utf8.length);
        System.arraycopy(utf8, 0, pkt, 8, utf8.length);
        return sendAgentDatagram(pkt, pkt.length);
    }

    private static boolean sendAgentDatagram(byte[] data, int len) {
        DatagramSocket sock = activeAgentRelaySocket;
        InetAddress addr = loopbackAddr;
        if (sock == null || sock.isClosed() || addr == null) return false;
        try {
            synchronized (sock) {
                sock.send(new DatagramPacket(data, len, addr, AGENT_UDP_PORT));
            }
            return true;
        } catch (IOException ignored) {
            return false;
        }
    }

    private static boolean isSafePackageName(String pkg) {
        for (int i = 0; i < pkg.length(); i++) {
            char c = pkg.charAt(i);
            boolean ok = (c >= 'a' && c <= 'z')
                    || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9')
                    || c == '.' || c == '_';
            if (!ok) return false;
        }
        return true;
    }

    private static void launchPackageViaMonkeyAsync(String pkg) {
        Thread t = new Thread(() -> {
            try {
                Process p = new ProcessBuilder(
                        "monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1"
                ).redirectErrorStream(true).start();
                p.waitFor();
            } catch (Throwable ignored) {}
        }, "launch-pkg");
        t.setDaemon(true);
        t.start();
    }

    private static void launchPackageOnDisplayAsync(String pkg, int displayId) {
        if (pkg == null || pkg.isEmpty() || !isSafePackageName(pkg)) return;
        Thread t = new Thread(() -> {
            try {
                String component = resolveLaunchComponent(pkg);
                ProcessBuilder pb;
                if (component != null && !component.isEmpty()) {
                    pb = new ProcessBuilder(
                            "am", "start",
                            "--display", String.valueOf(displayId),
                            "-a", "android.intent.action.MAIN",
                            "-c", "android.intent.category.LAUNCHER",
                            "-f", "0x10000000",
                            "-n", component
                    );
                } else {
                    pb = new ProcessBuilder(
                            "am", "start",
                            "--display", String.valueOf(displayId),
                            "-a", "android.intent.action.MAIN",
                            "-c", "android.intent.category.LAUNCHER",
                            "-f", "0x10000000",
                            "-p", pkg
                    );
                }
                Process p = pb.redirectErrorStream(true).start();
                p.waitFor();
            } catch (Throwable ignored) {}
        }, "launch-vd-pkg");
        t.setDaemon(true);
        t.start();
    }

    private static String resolveLaunchComponent(String pkg) {
        try {
            FakeContext ctx = FakeContext.get();
            if (ctx != null) {
                PackageManager pm = ctx.getPackageManager();
                if (pm != null) {
                    Intent launch = pm.getLaunchIntentForPackage(pkg);
                    if (launch != null && launch.getComponent() != null) {
                        return launch.getComponent().flattenToShortString();
                    }
                }
            }
        } catch (Throwable ignored) {}
        try {
            Process p = new ProcessBuilder(
                    "cmd", "package", "resolve-activity", "--brief",
                    "-a", "android.intent.action.MAIN",
                    "-c", "android.intent.category.LAUNCHER",
                    pkg
            ).redirectErrorStream(true).start();
            try (BufferedReader br = new BufferedReader(
                    new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8))) {
                String lastValid = null;
                String line;
                while ((line = br.readLine()) != null) {
                    String trimmed = line.trim();
                    if (trimmed.contains("/") && !trimmed.contains(" ")) {
                        lastValid = trimmed;
                    }
                }
                p.waitFor();
                return lastValid;
            }
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static void handleReceiverStatus(int p1, int p2, int p3) {
        AeronRateController rc = activeRateController;
        if (rc == null || localVideoModeFlag.get()) return;
        int lossPermille = p1 & 0xFFFF;
        int fecPermille = (p1 >>> 16) & 0xFFFF;
        int jitterMs = p2 & 0xFFFF;
        int rttMs = (p2 >>> 16) & 0xFFFF;
        int nackDelta = p3 & 0xFFFF;
        boolean abrEnabled = ((p3 >>> 16) & 0x01) != 0;

        rc.onReceiverStatus(lossPermille, fecPermille, jitterMs, rttMs, nackDelta, abrEnabled);
        UdpPacketizer p = activePacketizer;
        if (p != null) {
            p.setFecProfile(rc.getFecLevel());
        }
        int newBps = rc.pollPendingBitrateUpdate(System.currentTimeMillis());
        if (newBps > 0) {
            applyVideoBitrateNow(newBps);
            if (p != null) {
                p.setPacingBitrateBps(newBps);
            }
            pushTransportStatsNow();
        }
    }

    private static void applyVideoBitrateNow(int newBitrateBps) {
        currentBitrateBps.set(newBitrateBps);
        synchronized (codecLock) {
            MediaCodec c = activeCodec;
            if (c != null) {
                Bundle params = new Bundle();
                params.putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, newBitrateBps);
                try {
                    c.setParameters(params);
                } catch (Throwable ignored) {}
            }
        }
    }

    private static void applyMulticastConfig(boolean enable, int groupBE, int vidPort, int audPort) {
        UdpPacketizer p = activePacketizer;
        AudioEngine ae = activeAudioEngine;
        if (enable) {
            byte[] ab = {
                    (byte) ((groupBE >>> 24) & 0xFF),
                    (byte) ((groupBE >>> 16) & 0xFF),
                    (byte) ((groupBE >>> 8) & 0xFF),
                    (byte) (groupBE & 0xFF)
            };
            try {
                InetAddress groupAddr = InetAddress.getByAddress(ab);
                boolean okV = (p == null) || p.setMulticastTarget(groupAddr, vidPort);
                if (ae != null) {
                    ae.setMulticastTarget(groupAddr, audPort);
                }
                multicastActive.set(okV);
                multicastGroupBE.set(okV ? groupBE : 0);
                multicastVidPort.set(okV ? vidPort : 0);
                requestSyncFrameNow();
            } catch (Throwable t) {
                multicastActive.set(false);
                multicastGroupBE.set(0);
                multicastVidPort.set(0);
            }
        } else {
            if (p != null) p.clearMulticastTarget();
            if (ae != null) ae.clearMulticastTarget();
            multicastActive.set(false);
            multicastGroupBE.set(0);
            multicastVidPort.set(0);
            requestSyncFrameNow();
        }
        pushTransportStatsNow();
    }

    private static void pushTransportStatsNow() {
        DataOutputStream out = activeCtrlOut;
        if (out == null) return;
        AeronRateController rc = activeRateController;
        UdpPacketizer p = activePacketizer;
        int kbps = (rc != null ? rc.getAppliedBitrateBps() : currentBitrateBps.get()) / 1000;
        int fecLvl = rc != null ? rc.getFecLevel() : 1;
        int nackTotal = p != null ? p.getNackRetransmitsTotal() : 0;
        int pacingUs = p != null ? p.getPacingUsPerPacket() : 0;
        boolean mActive = multicastActive.get();
        int mPort = mActive ? multicastVidPort.get() : 0;
        int mGroup = mActive ? multicastGroupBE.get() : 0;

        final int w1;
        if (v7Negotiated.get()) {
            int codecBits = activeVideoCodecId.get() & 0x03;
            boolean rsActive = p != null && p.isRsFecEnabled();
            boolean thermThrot = rc != null && rc.isThermalThrottled();
            boolean vrrIdleNow = vrrIdleState.get();
            boolean vdActiveNow = virtualDisplayActive.get() && activeVirtualDisplayId.get() > 0;
            w1 = (fecLvl & 0x03)
                    | (codecBits << 2)
                    | (rsActive ? 0x10 : 0)
                    | (thermThrot ? 0x20 : 0)
                    | (vrrIdleNow ? 0x40 : 0)
                    | (vdActiveNow ? 0x80 : 0)
                    | ((nackTotal & 0xFFFFFF) << 8);
        } else {
            w1 = (fecLvl & 0xFF) | ((nackTotal & 0xFFFFFF) << 8);
        }
        int w2 = (mActive ? 1 : 0) | ((mPort & 0xFFFF) << 8) | ((pacingUs & 0xFF) << 24);
        try {
            synchronized (out) {
                out.writeInt(REPLY_TRANSPORT_STATS);
                out.writeInt(kbps);
                out.writeInt(w1);
                out.writeInt(w2);
                out.writeInt(mGroup);
                out.flush();
            }
        } catch (IOException ignored) {}
    }

    private static void pushAudioStatusNow() {
        DataOutputStream out = activeCtrlOut;
        if (out == null) return;
        AudioEngine ae = activeAudioEngine;
        int w0 = 0;
        int w1 = 0;
        if (ae != null) {
            w0 = (ae.getMediaMode() & 0xFF)
                    | ((ae.getCallMode() & 0xFF) << 8)
                    | ((ae.isInCallDetected() ? 1 : 0) << 16)
                    | ((ae.getMicUplinkState() & 0xFF) << 24);
            w1 = (ae.isSyncFeedbackTripped() ? 1 : 0)
                    | ((ae.getCaptureBackend() & 0xFF) << 8)
                    | ((ae.getSyncDelayMs() & 0xFFFF) << 16);
        }
        int w2 = dispRot.get() & 0x03;
        int w3 = 0;
        try {
            synchronized (out) {
                out.writeInt(REPLY_AUDIO_STATUS);
                out.writeInt(w0);
                out.writeInt(w1);
                out.writeInt(w2);
                out.writeInt(w3);
                out.flush();
            }
        } catch (IOException ignored) {}
    }

    private static void sendClipboardReply(DataOutputStream out, String text) throws IOException {
        if (out == null) return;
        byte[] utf8 = (text != null ? text : "").getBytes(StandardCharsets.UTF_8);
        synchronized (out) {
            out.writeInt(REPLY_CLIPBOARD);
            out.writeInt(utf8.length);
            if (utf8.length > 0) {
                out.write(utf8);
            }
            out.flush();
        }
    }

    private static void sendPongReply(DataOutputStream out, int seq) throws IOException {
        if (out == null) return;
        synchronized (out) {
            out.writeInt(REPLY_PONG);
            out.writeInt(seq);
            out.flush();
        }
    }

    private static void pushHapticEvent(int kind, int durationMs, int intensity0to255) {
        if (!running.get()) return;
        DataOutputStream out = activeCtrlOut;
        if (out == null) return;
        int w2 = (durationMs & 0xFFFF) | ((intensity0to255 & 0xFF) << 16);
        try {
            synchronized (out) {
                out.writeInt(REPLY_HAPTIC);
                out.writeInt(kind);
                out.writeInt(w2);
                out.flush();
            }
        } catch (IOException ignored) {}
    }

    private static void ensureAwakeBeforeInput(InputInjector inj) {
        long now = System.currentTimeMillis();
        if (!cachedInteractive.get() || (now - lastInteractiveCheckMs.get() > 750L)) {
            lastInteractiveCheckMs.set(now);
            boolean interactive = SurfaceControlCompat.isInteractive();
            if (!interactive) {
                SurfaceControlCompat.wakeDeviceAndPreservePanel(desiredPanelOff.get(), inj);
                cachedInteractive.set(true);
            } else {
                cachedInteractive.set(true);
            }
        }
    }

    private static void pokeActivityThrottled() {
        long now = System.currentTimeMillis();
        long prev = lastUserPokeMs.get();
        if (now - prev >= 800L && lastUserPokeMs.compareAndSet(prev, now)) {
            SurfaceControlCompat.pokeUserActivity();
        }
    }

    private static void requestSecureProbeSoon() {
        nextEarlySecureProbeMs.set(System.currentTimeMillis() + 180L);
        synchronized (secureProbeSignal) {
            secureProbeSignal.notifyAll();
        }
    }

    private static void runSecureAndKeyguardWatchLoop() {
        long lastAgentPulseMs = 0L;
        while (running.get()) {
            try {
                boolean interactive = SurfaceControlCompat.isInteractive();
                boolean locked = SurfaceControlCompat.isKeyguardLocked();
                boolean secure = !SurfaceControlCompat.isVirtualDisplaySecure()
                        && SurfaceControlCompat.detectVisibleSecureWindow();
                boolean changed = (cachedInteractive.getAndSet(interactive) != interactive)
                        | (cachedKeyguardLocked.getAndSet(locked) != locked)
                        | (cachedSecureScreen.getAndSet(secure) != secure);
                long now = System.currentTimeMillis();
                if (changed && ctrlConnected.get()) {
                    pushDeviceHealthNow();
                }
                if (changed || ((secure || locked) && (now - lastAgentPulseMs >= 2000L))) {
                    lastAgentPulseMs = now;
                    sendAgentOsecState(secure, locked, dispW.get(), dispH.get());
                }
            } catch (Throwable ignored) {}

            long waitMs = 750L;
            long early = nextEarlySecureProbeMs.getAndSet(0L);
            if (early > 0L) {
                long rem = early - System.currentTimeMillis();
                if (rem > 10L && rem < waitMs) {
                    waitMs = rem;
                }
            }
            synchronized (secureProbeSignal) {
                if (!running.get()) break;
                try {
                    secureProbeSignal.wait(waitMs);
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
        }
    }

    private static void sendAgentOsecState(boolean secure, boolean locked, int w, int h) {
        byte[] pkt = new byte[16];
        int flags = (secure ? 1 : 0) | (locked ? 2 : 0);
        writeIntBE(pkt, 0, AGENT_MAGIC_OSEC);
        writeIntBE(pkt, 4, flags);
        writeIntBE(pkt, 8, Math.max(1, w));
        writeIntBE(pkt, 12, Math.max(1, h));
        sendAgentDatagram(pkt, pkt.length);
    }

    private static void pushDeviceHealthNow() {
        DataOutputStream out = activeCtrlOut;
        DeviceHealthMonitor mon = activeHealthMonitor;
        if (out == null || mon == null) return;
        DeviceHealthMonitor.HealthSnapshot s = mon.sample(
                cachedKeyguardLocked.get(),
                cachedSecureScreen.get(),
                cachedInteractive.get()
        );
        int w0 = (s.batteryPct & 0xFF)
                | ((s.isCharging ? 1 : 0) << 8)
                | ((s.tempTenthsC & 0xFFFF) << 16);
        int w1 = (s.wifiRssiSigned & 0xFF)
                | ((s.signalLevel0to4 & 0x0F) << 8)
                | ((s.screenOn ? 1 : 0) << 12)
                | ((s.keyguardLocked ? 1 : 0) << 13)
                | ((s.secureScreen ? 1 : 0) << 14)
                | ((s.interactive ? 1 : 0) << 15)
                | ((s.androidSdk & 0xFF) << 16);
        int w2 = s.freeRamMb;
        try {
            synchronized (out) {
                out.writeInt(REPLY_DEVICE_HEALTH);
                out.writeInt(w0);
                out.writeInt(w1);
                out.writeInt(w2);
                out.flush();
            }
        } catch (IOException ignored) {}
    }

    private static void runEncodeLoop(int maxSize, int bitrateBps, int fps) throws Exception {
        while (running.get()) {
            reconfigNeeded.set(false);
            boolean needKeyFrameAfterDrop = false;

            int desiredCodecMode = requestedCodecMode.get();
            int camMode = cameraStreamMode.get();
            CameraStreamer.CameraSelection camSel = null;
            if (camMode != CameraStreamer.MODE_SCREEN) {
                camSel = CameraStreamer.probeCamera(camMode, cameraReqW.get(), cameraReqH.get());
                if (camSel == null) {
                    System.err.println("CameraStreamer unavailable for mode=" + camMode + ", falling back to screen");
                    cameraStreamMode.set(CameraStreamer.MODE_SCREEN);
                    camMode = CameraStreamer.MODE_SCREEN;
                    pushTransportStatsNow();
                }
            }

            final boolean cameraActive = (camMode != CameraStreamer.MODE_SCREEN && camSel != null);
            final boolean useIsolatedVd = !cameraActive && virtualDisplayActive.get();

            int srcW;
            int srcH;
            int layerStack = 0;
            int sessionFps = fps;
            if (cameraActive) {
                srcW = camSel.width;
                srcH = camSel.height;
                dispW.set(srcW);
                dispH.set(srcH);
                dispRot.set(0);
                sessionFps = cameraReqFps.get();
            } else if (useIsolatedVd) {
                srcW = virtualDispReqW.get();
                srcH = virtualDispReqH.get();
                dispW.set(srcW);
                dispH.set(srcH);
                dispRot.set(0);
            } else {
                SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo(0);
                srcW = info.width;
                srcH = info.height;
                layerStack = info.layerStack;
                dispW.set(info.width);
                dispH.set(info.height);
                dispRot.set(info.rotation);
                dispLayerStack.set(info.layerStack);
            }

            int[] fallbackMaxSizes = cameraActive
                    ? new int[]{0}
                    : ((maxSize > 0)
                        ? new int[]{maxSize, Math.min(maxSize, 1600), 1280}
                        : new int[]{0, 1920, 1600, 1280});

            int[] codecCandidates = selectCodecCandidateOrder(desiredCodecMode);
            MediaCodec codec = null;
            int actualCodecId = UdpPacketizer.CODEC_H264;
            int vidW = srcW;
            int vidH = srcH;
            Throwable lastCfgErr = null;

            for (int candCodec : codecCandidates) {
                MediaCodec candEncoder = createEncoderForCodec(candCodec);
                if (candEncoder == null) continue;
                boolean configured = false;
                for (int candMax : fallbackMaxSizes) {
                    int[] candSz = cameraActive
                            ? new int[]{srcW, srcH}
                            : computeAlignedVideoSize(srcW, srcH, candMax);
                    try {
                        candEncoder.reset();
                        configureVideoCodec(candEncoder, candCodec, candSz[0], candSz[1], currentBitrateBps.get(), sessionFps);
                        vidW = candSz[0];
                        vidH = candSz[1];
                        configured = true;
                        break;
                    } catch (Throwable t) {
                        lastCfgErr = t;
                    }
                }
                if (configured) {
                    codec = candEncoder;
                    actualCodecId = candCodec;
                    break;
                }
                try { candEncoder.release(); } catch (Throwable ignored) {}
            }

            if (codec == null) {
                throw (lastCfgErr instanceof Exception) ? (Exception) lastCfgErr : new RuntimeException("No video encoder available", lastCfgErr);
            }

            activeVideoCodecId.set(actualCodecId);
            Surface inputSurface = null;
            SurfaceControlCompat.VirtualDisplayHandle virtualDisplay = null;
            CameraStreamer camStreamer = null;

            try {
                inputSurface = codec.createInputSurface();
                codec.start();
                synchronized (codecLock) {
                    activeCodec = codec;
                }
                if (activePacketizer != null) {
                    activePacketizer.clearCachedConfig();
                }

                if (cameraActive) {
                    camStreamer = new CameraStreamer();
                    activeCameraStreamer = camStreamer;
                    boolean camOk = camStreamer.start(camSel.cameraId, inputSurface, sessionFps, reason -> {
                        System.err.println("CameraStream runtime fallback: " + reason);
                        cameraStreamMode.set(CameraStreamer.MODE_SCREEN);
                        reconfigNeeded.set(true);
                    });
                    if (!camOk) {
                        System.err.println("CameraStreamer start failed for mode=" + camMode + ", falling back to screen");
                        cameraStreamMode.set(CameraStreamer.MODE_SCREEN);
                        reconfigNeeded.set(true);
                        pushTransportStatsNow();
                        continue;
                    }
                } else if (useIsolatedVd) {
                    virtualDisplay = SurfaceControlCompat.createIsolatedVirtualDisplay(
                            "udpmirror-app",
                            inputSurface,
                            srcW,
                            srcH,
                            virtualDispReqDpi.get()
                    );
                    if (virtualDisplay == null || virtualDisplay.getDisplayId() <= 0) {
                        System.err.println("Isolated VirtualDisplay unavailable, falling back to display 0");
                        if (virtualDisplay != null) {
                            SurfaceControlCompat.destroyVirtualDisplay(virtualDisplay);
                            virtualDisplay = null;
                        }
                        virtualDisplayActive.set(false);
                        activeVirtualDisplayId.set(0);
                        if (activeInputInjector != null) {
                            activeInputInjector.setTargetDisplayId(0);
                        }
                        reconfigNeeded.set(true);
                        pushTransportStatsNow();
                        continue;
                    }
                    int vdId = virtualDisplay.getDisplayId();
                    activeVirtualDisplayId.set(vdId);
                    if (activeInputInjector != null) {
                        activeInputInjector.setTargetDisplayId(vdId);
                    }
                    String pendingPkg = virtualDisplayPendingPkg.getAndSet("");
                    if (pendingPkg != null && !pendingPkg.isEmpty() && isSafePackageName(pendingPkg)) {
                        launchPackageOnDisplayAsync(pendingPkg, vdId);
                    }
                } else {
                    activeVirtualDisplayId.set(0);
                    if (activeInputInjector != null) {
                        activeInputInjector.setTargetDisplayId(0);
                    }
                    Rect srcRect = new Rect(0, 0, srcW, srcH);
                    Rect dstRect = new Rect(0, 0, vidW, vidH);
                    virtualDisplay = SurfaceControlCompat.createVirtualDisplay(
                            "udpmirror",
                            inputSurface,
                            srcRect,
                            dstRect,
                            layerStack
                    );
                }

                pushTransportStatsNow();
                System.err.println("UDPMirror streaming [" + codecLabel(actualCodecId)
                        + (cameraActive ? ",cam=" + camMode : (useIsolatedVd ? ",vd=" + activeVirtualDisplayId.get() : ""))
                        + "] " + srcW + "x" + srcH + " -> " + vidW + "x" + vidH
                        + " @ " + (currentBitrateBps.get() / 1_000_000) + "Mbps");

                lastMotionOrFrameChangeMs.set(System.currentTimeMillis());
                vrrIdleState.set(false);
                encoderSuspendedForVrr.set(false);
                suppressedWhileVrrIdle.set(false);
                long lastVrrEmitMs = System.currentTimeMillis();
                int prevOutputSize = -1;
                final int staticByteThreshold = Math.max(512, (vidW * vidH) / 2048);

                MediaCodec.BufferInfo bufInfo = new MediaCodec.BufferInfo();
                while (running.get() && !reconfigNeeded.get()) {
                    long nowMs = System.currentTimeMillis();
                    boolean vrrActive = vrrEnabled.get() && !cameraActive;

                    if (!vrrActive) {
                        if (encoderSuspendedForVrr.compareAndSet(true, false)) {
                            setCodecSuspend(codec, false);
                            if (suppressedWhileVrrIdle.getAndSet(false)) {
                                requestIdr.set(true);
                            }
                        }
                        if (vrrIdleState.compareAndSet(true, false)) {
                            pushTransportStatsNow();
                        }
                    } else if (vrrIdleState.get()) {
                        if ((nowMs - lastMotionOrFrameChangeMs.get()) <= 1500L) {
                            vrrIdleState.set(false);
                            if (encoderSuspendedForVrr.compareAndSet(true, false)) {
                                setCodecSuspend(codec, false);
                            }
                            if (suppressedWhileVrrIdle.getAndSet(false)) {
                                requestIdr.set(true);
                            }
                            pushTransportStatsNow();
                        } else if ((nowMs - lastVrrEmitMs) >= 1000L && encoderSuspendedForVrr.compareAndSet(true, false)) {
                            setCodecSuspend(codec, false);
                        }
                    } else if ((nowMs - lastMotionOrFrameChangeMs.get()) > 1500L) {
                        vrrIdleState.set(true);
                        lastVrrEmitMs = nowMs;
                        if (encoderSuspendedForVrr.compareAndSet(false, true)) {
                            setCodecSuspend(codec, true);
                        }
                        pushTransportStatsNow();
                    }

                    if (requestIdr.getAndSet(false)) {
                        Bundle params = new Bundle();
                        params.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                        try {
                            codec.setParameters(params);
                        } catch (Throwable ignored) {}
                    }

                    int outIdx = codec.dequeueOutputBuffer(bufInfo, 10_000L);
                    if (outIdx >= 0) {
                        try {
                            if (bufInfo.size > 0) {
                                boolean isConfig = (bufInfo.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                                boolean isKey = (bufInfo.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0;
                                boolean isStaticRepeat = !isConfig && !isKey && vrrActive
                                        && prevOutputSize > 0
                                        && bufInfo.size <= staticByteThreshold
                                        && Math.abs(bufInfo.size - prevOutputSize) <= 24;
                                prevOutputSize = bufInfo.size;

                                long frameNowMs = System.currentTimeMillis();
                                if (!isConfig && !isStaticRepeat) {
                                    lastMotionOrFrameChangeMs.set(frameNowMs);
                                    if (vrrIdleState.compareAndSet(true, false)) {
                                        if (encoderSuspendedForVrr.compareAndSet(true, false)) {
                                            setCodecSuspend(codec, false);
                                        }
                                        pushTransportStatsNow();
                                    }
                                }

                                boolean skipForVrr = false;
                                if (vrrActive && vrrIdleState.get() && isStaticRepeat) {
                                    if ((frameNowMs - lastVrrEmitMs) < 950L) {
                                        suppressedWhileVrrIdle.set(true);
                                        skipForVrr = true;
                                    } else {
                                        lastVrrEmitMs = frameNowMs;
                                        if (suppressedWhileVrrIdle.getAndSet(false)) {
                                            requestIdr.set(true);
                                        }
                                        if (encoderSuspendedForVrr.compareAndSet(false, true)) {
                                            setCodecSuspend(codec, true);
                                        }
                                    }
                                } else if (suppressedWhileVrrIdle.getAndSet(false) && !isConfig && !isKey) {
                                    requestIdr.set(true);
                                }

                                if (!skipForVrr) {
                                    if (needKeyFrameAfterDrop && !isConfig && !isKey) {
                                        // Skip trailing P-frames until encoder emits a fresh IDR after ring drop
                                    } else {
                                        ByteBuffer outBuf = codec.getOutputBuffer(outIdx);
                                        if (outBuf != null) {
                                            outBuf.position(bufInfo.offset);
                                            outBuf.limit(bufInfo.offset + bufInfo.size);
                                            boolean ok = frameRing.tryPublishFromByteBuffer(
                                                    outBuf,
                                                    bufInfo.size,
                                                    isConfig,
                                                    isKey,
                                                    dispRot.get(),
                                                    vidW,
                                                    vidH,
                                                    actualCodecId,
                                                    cameraActive
                                            );
                                            if (!ok && !isConfig) {
                                                needKeyFrameAfterDrop = true;
                                                requestSyncFrameNow();
                                            } else if (ok && isKey) {
                                                needKeyFrameAfterDrop = false;
                                            }
                                        }
                                    }
                                }
                            }
                        } finally {
                            codec.releaseOutputBuffer(outIdx, false);
                        }
                    } else if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        MediaFormat fmt = codec.getOutputFormat();
                        ByteBuffer csd0 = fmt.getByteBuffer("csd-0");
                        ByteBuffer csd1 = fmt.getByteBuffer("csd-1");
                        if (csd0 != null) {
                            byte[] b0 = toBytes(csd0);
                            byte[] b1 = (csd1 != null) ? toBytes(csd1) : new byte[0];
                            byte[] combined = new byte[b0.length + b1.length];
                            System.arraycopy(b0, 0, combined, 0, b0.length);
                            System.arraycopy(b1, 0, combined, b0.length, b1.length);
                            frameRing.tryPublishBytes(
                                    combined, combined.length, true, false,
                                    dispRot.get(), vidW, vidH, actualCodecId, cameraActive
                            );
                        }
                    }
                }
            } finally {
                synchronized (codecLock) {
                    activeCodec = null;
                }
                if (camStreamer != null) {
                    activeCameraStreamer = null;
                    camStreamer.stop();
                }
                activeVirtualDisplayId.set(0);
                if (activeInputInjector != null && !virtualDisplayActive.get()) {
                    activeInputInjector.setTargetDisplayId(0);
                }
                if (virtualDisplay != null) {
                    SurfaceControlCompat.destroyVirtualDisplay(virtualDisplay);
                }
                if (inputSurface != null) {
                    try { inputSurface.release(); } catch (Throwable ignored) {}
                }
                try { codec.stop(); } catch (Throwable ignored) {}
                try { codec.release(); } catch (Throwable ignored) {}
            }
        }
    }

    private static void setCodecSuspend(MediaCodec codec, boolean suspend) {
        if (codec == null) return;
        Bundle params = new Bundle();
        params.putInt(MediaCodec.PARAMETER_KEY_SUSPEND, suspend ? 1 : 0);
        try {
            codec.setParameters(params);
        } catch (Throwable ignored) {}
    }

    private static String codecLabel(int codecId) {
        switch (codecId) {
            case UdpPacketizer.CODEC_HEVC:
                return "HEVC";
            case UdpPacketizer.CODEC_AV1:
                return "AV1";
            default:
                return "H264";
        }
    }

    private static int[] selectCodecCandidateOrder(int requestedMode) {
        switch (requestedMode) {
            case UdpPacketizer.CODEC_AV1:
                return new int[]{UdpPacketizer.CODEC_AV1, UdpPacketizer.CODEC_HEVC, UdpPacketizer.CODEC_H264};
            case UdpPacketizer.CODEC_HEVC:
            case UdpPacketizer.CODEC_AUTO:
                return new int[]{UdpPacketizer.CODEC_HEVC, UdpPacketizer.CODEC_H264};
            default:
                return new int[]{UdpPacketizer.CODEC_H264};
        }
    }

    private static boolean isSoftwareCodecName(String name) {
        return name != null && (name.startsWith("c2.android.") || name.startsWith("OMX.google."));
    }

    private static boolean isHardwareEncoderInfo(MediaCodecInfo info) {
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

    private static MediaCodec createEncoderForCodec(int codecId) {
        try {
            MediaCodecList list = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
            MediaCodecInfo[] infos = list.getCodecInfos();
            if (codecId == UdpPacketizer.CODEC_AV1) {
                if (Build.VERSION.SDK_INT < 34) {
                    return null;
                }
                for (MediaCodecInfo info : infos) {
                    if (!info.isEncoder()) continue;
                    if (!supportsMimeType(info, MediaFormat.MIMETYPE_VIDEO_AV1)) continue;
                    if (!isHardwareEncoderInfo(info)) continue;
                    return MediaCodec.createByCodecName(info.getName());
                }
                return null;
            }
            if (codecId == UdpPacketizer.CODEC_HEVC) {
                String hwFallbackName = null;
                for (MediaCodecInfo info : infos) {
                    if (!info.isEncoder()) continue;
                    if (!supportsMimeType(info, MediaFormat.MIMETYPE_VIDEO_HEVC)) continue;
                    String name = info.getName();
                    if ("c2.qti.hevc.encoder".equals(name)) {
                        return MediaCodec.createByCodecName(name);
                    }
                    if (hwFallbackName == null && isHardwareEncoderInfo(info)) {
                        hwFallbackName = name;
                    }
                }
                if (hwFallbackName != null) {
                    return MediaCodec.createByCodecName(hwFallbackName);
                }
                return null;
            }
            String hwAvcName = null;
            for (MediaCodecInfo info : infos) {
                if (!info.isEncoder()) continue;
                if (!supportsMimeType(info, MediaFormat.MIMETYPE_VIDEO_AVC)) continue;
                String name = info.getName();
                if ("c2.qti.avc.encoder".equals(name)) {
                    return MediaCodec.createByCodecName(name);
                }
                if (hwAvcName == null && isHardwareEncoderInfo(info)) {
                    hwAvcName = name;
                }
            }
            if (hwAvcName != null) {
                return MediaCodec.createByCodecName(hwAvcName);
            }
            return MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
        } catch (Throwable t) {
            System.err.println("createEncoderForCodec(" + codecId + ") warning: " + t.getMessage());
            return null;
        }
    }

    private static String mimeForCodec(int codecId) {
        if (codecId == UdpPacketizer.CODEC_HEVC) return MediaFormat.MIMETYPE_VIDEO_HEVC;
        if (codecId == UdpPacketizer.CODEC_AV1) return MediaFormat.MIMETYPE_VIDEO_AV1;
        return MediaFormat.MIMETYPE_VIDEO_AVC;
    }

    private static MediaFormat buildBaseVideoFormat(String mime, int w, int h, int bitrateBps, int fps) {
        MediaFormat fmt = MediaFormat.createVideoFormat(mime, w, h);
        fmt.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        fmt.setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps);
        fmt.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        fmt.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 5);
        fmt.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
        return fmt;
    }

    private static void applyDefensiveEncoderKeys(MediaFormat fmt, int fps, boolean includeLowLatency, boolean includeIntraRefresh) {
        try {
            fmt.setInteger(MediaFormat.KEY_PRIORITY, 0);
        } catch (Throwable ignored) {}
        if (Build.VERSION.SDK_INT >= 29) {
            try {
                fmt.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            } catch (Throwable ignored) {}
        }
        if (includeLowLatency && lowLatencyEnabled.get()) {
            if (Build.VERSION.SDK_INT >= 30) {
                try {
                    fmt.setInteger(MediaFormat.KEY_LATENCY, 1);
                } catch (Throwable ignored) {}
            }
            try {
                fmt.setInteger(MediaFormat.KEY_OPERATING_RATE, Math.max(fps, 60));
            } catch (Throwable ignored) {}
        }
        if (includeIntraRefresh && intraRefreshEnabled.get()) {
            try {
                fmt.setInteger(MediaFormat.KEY_INTRA_REFRESH_PERIOD, Math.max(15, fps * 2));
            } catch (Throwable ignored) {}
        }
    }

    private static void configureVideoCodec(MediaCodec codec, int codecId, int w, int h, int bitrateBps, int fps) {
        String mime = mimeForCodec(codecId);
        int[] profiles;
        int level;
        if (codecId == UdpPacketizer.CODEC_HEVC) {
            profiles = new int[]{MediaCodecInfo.CodecProfileLevel.HEVCProfileMain};
            level = (w * h > 2_088_960)
                    ? MediaCodecInfo.CodecProfileLevel.HEVCMainTierLevel5
                    : MediaCodecInfo.CodecProfileLevel.HEVCMainTierLevel41;
        } else if (codecId == UdpPacketizer.CODEC_AV1) {
            profiles = new int[]{MediaCodecInfo.CodecProfileLevel.AV1ProfileMain8};
            level = 0;
        } else {
            profiles = new int[]{
                    MediaCodecInfo.CodecProfileLevel.AVCProfileHigh,
                    MediaCodecInfo.CodecProfileLevel.AVCProfileMain
            };
            level = (w * h > 2_088_960)
                    ? MediaCodecInfo.CodecProfileLevel.AVCLevel51
                    : MediaCodecInfo.CodecProfileLevel.AVCLevel42;
        }

        for (int profile : profiles) {
            for (int pass = 0; pass < 3; pass++) {
                MediaFormat fmt = buildBaseVideoFormat(mime, w, h, bitrateBps, fps);
                try {
                    fmt.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
                } catch (Throwable ignored) {}
                try {
                    fmt.setInteger(MediaFormat.KEY_PROFILE, profile);
                    if (level > 0 && pass < 2) {
                        fmt.setInteger(MediaFormat.KEY_LEVEL, level);
                    }
                } catch (Throwable ignored) {}
                applyDefensiveEncoderKeys(fmt, fps, true, pass == 0);
                try {
                    codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                    return;
                } catch (Throwable ignored) {
                    try { codec.reset(); } catch (Throwable ignored2) {}
                }
            }
        }

        for (int pass = 0; pass < 2; pass++) {
            MediaFormat fmt = buildBaseVideoFormat(mime, w, h, bitrateBps, fps);
            try {
                fmt.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
            } catch (Throwable ignored) {}
            applyDefensiveEncoderKeys(fmt, fps, pass == 0, false);
            try {
                codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                return;
            } catch (Throwable ignored) {
                try { codec.reset(); } catch (Throwable ignored2) {}
            }
        }

        codec.configure(buildBaseVideoFormat(mime, w, h, bitrateBps, fps), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
    }

    private static int[] computeAlignedVideoSize(int srcW, int srcH, int maxSize) {
        int w = srcW;
        int h = srcH;
        if (maxSize > 0 && Math.max(w, h) > maxSize) {
            boolean portrait = h >= w;
            if (portrait) {
                w = Math.round((float) w * maxSize / h);
                h = maxSize;
            } else {
                h = Math.round((float) h * maxSize / w);
                w = maxSize;
            }
        }
        w = Math.max(16, (w + 8) & ~15);
        h = Math.max(16, (h + 8) & ~15);
        return new int[]{w, h};
    }

    private static byte[] toBytes(ByteBuffer buf) {
        ByteBuffer dup = buf.duplicate();
        dup.rewind();
        byte[] out = new byte[dup.remaining()];
        dup.get(out);
        return out;
    }

    private static int readIntBE(byte[] b, int off) {
        return ((b[off] & 0xFF) << 24)
                | ((b[off + 1] & 0xFF) << 16)
                | ((b[off + 2] & 0xFF) << 8)
                | (b[off + 3] & 0xFF);
    }
}
