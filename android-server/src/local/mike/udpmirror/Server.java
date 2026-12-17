package local.mike.udpmirror;

import android.graphics.Rect;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Build;
import android.os.Bundle;
import android.view.Surface;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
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

    private static final int DEFAULT_MCAST_GROUP_BE = 0xEFFF2A01; // 239.255.42.1
    private static final int DEFAULT_MCAST_VIDEO_PORT = 5600;
    private static final int DEFAULT_MCAST_AUDIO_PORT = 5601;

    private static final AtomicBoolean running = new AtomicBoolean(true);
    private static final AtomicBoolean vmDisplayModified = new AtomicBoolean(false);
    private static final AtomicBoolean requestIdr = new AtomicBoolean(false);
    private static final AtomicBoolean reconfigNeeded = new AtomicBoolean(false);
    private static final AtomicBoolean localMode = new AtomicBoolean(false);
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

    private static void stopServer() {
        running.set(false);
        frameRing.close();
    }

    private static void requestSyncFrameNow() {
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

    public static void main(String[] args) throws Exception {
        if (args.length < 7) {
            System.err.println("Usage: Server <macIp|local> <macVideoPort|0> <ctrlSpec(port|localabstract:name)> <maxSize> <bitrateBps> <fps> <turnScreenOff(0|1)> [WxH dpi] [audio_port=N] [audio_sock=name] [audio_mode=m,c,d,f] [orient=mode,ignore]");
            System.exit(1);
        }

        SurfaceControlCompat.ensureMainLooper();
        SurfaceControlCompat.captureOriginalOrientation();
        SurfaceControlCompat.setDisplayGeometryChangedCallback(() -> {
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

        final String macIp = args[0];
        final int macVideoPort = Integer.parseInt(args[1]);
        final String ctrlSpec = args[2];
        final int maxSize = Integer.parseInt(args[3]);
        final int bitrateBps = Integer.parseInt(args[4]);
        final int fps = Integer.parseInt(args[5]);
        final boolean initialScreenOff = "1".equals(args[6]);

        final boolean localVideoStreamMode = "local".equalsIgnoreCase(macIp) || macVideoPort == 0;
        localVideoModeFlag.set(localVideoStreamMode);
        currentBitrateBps.set(bitrateBps);
        AeronRateController rateCtrl = new AeronRateController(bitrateBps);
        rateCtrl.markInitialApplied(System.currentTimeMillis());
        rateCtrl.setAbrEnabled(!localVideoStreamMode);
        activeRateController = rateCtrl;

        int audioUdpPort = 0;
        String audioSockName = null;
        int initMediaMode = AudioEngine.MODE_SOURCE_ONLY;
        int initCallMode = AudioEngine.MODE_SOURCE_ONLY;
        int initSyncDelay = 25;
        int initAudioFlags = 0x04 | (localVideoStreamMode ? 0x02 : 0x00);
        int initOrientMode = -1;
        boolean initOrientIgnore = false;
        boolean initMcastEnable = false;
        int initMcastGroup = DEFAULT_MCAST_GROUP_BE;
        int initMcastVidPort = DEFAULT_MCAST_VIDEO_PORT;
        int initMcastAudPort = DEFAULT_MCAST_AUDIO_PORT;

        int initVmW = 0;
        int initVmH = 0;
        int initVmDpi = 420;

        for (int i = 7; i < args.length; i++) {
            String a = args[i];
            if (a.startsWith("audio_port=")) {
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
                if (parts.length >= 4) initAudioFlags = parseIntSafe(parts[3], initAudioFlags);
            } else if (a.startsWith("orient=")) {
                String[] parts = a.substring("orient=".length()).split(",");
                if (parts.length >= 1) initOrientMode = parseIntSafe(parts[0], -1);
                if (parts.length >= 2) initOrientIgnore = "1".equals(parts[1]) || "true".equalsIgnoreCase(parts[1]);
            } else if (a.startsWith("abr=")) {
                rateCtrl.setAbrEnabled(!"0".equals(a.substring("abr=".length()).trim()));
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

        if (initVmW >= 480 && initVmH >= 480) {
            vmDisplayModified.set(true);
        }
        if ((initVmW >= 480 && initVmH >= 480) || initOrientMode >= 0) {
            SurfaceControlCompat.configureInitialDisplayState(initVmW, initVmH, initVmDpi, initOrientMode, initOrientIgnore);
        }

        final InetAddress macAddr = (!localVideoStreamMode || audioUdpPort > 0) && !"local".equalsIgnoreCase(macIp)
                ? InetAddress.getByName(macIp)
                : null;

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
            try {
                videoSocket.setTrafficClass(0x80);
            } catch (Throwable ignored) {}
            packetizer = new UdpPacketizer(videoSocket, macAddr, macVideoPort);
            packetizer.setPacingBitrateBps(bitrateBps);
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
        VibratorBridge vibratorBridge = new VibratorBridge(Server::pushHapticEvent);
        activeVibratorBridge = vibratorBridge;
        vibratorBridge.start();

        final boolean restoreScreenOff = initialScreenOff;
        desiredPanelOff.set(initialScreenOff);
        Runtime.getRuntime().addShutdownHook(new Thread(() -> cleanupResources(restoreScreenOff), "udp-shutdown"));

        final LocalServerSocket localServer;
        final DatagramSocket udpCtrlSocket;
        if (ctrlSpec.startsWith("localabstract:")) {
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
        byte[] keyScratch = new byte[256 * 1024];
        byte[] vidHdr = new byte[18];
        int localFrameSeq = 0;

        while (running.get()) {
            FrameRingBuffer.Slot slot = frameRing.pollOrPark(running);
            if (slot == null) {
                continue;
            }
            try {
                if (localVideoStreamMode) {
                    if (slot.isConfig) {
                        cachedConfig = Arrays.copyOf(slot.data, slot.length);
                    }
                    DataOutputStream vOut = activeLocalVideoOut;
                    if (vOut != null && slot.length > 0) {
                        byte[] payload = slot.data;
                        int totalLen = slot.length;
                        if (slot.isKey && cachedConfig != null && cachedConfig.length > 0 && !startsWith(slot.data, slot.length, cachedConfig)) {
                            int needed = cachedConfig.length + slot.length;
                            if (keyScratch.length < needed) {
                                keyScratch = new byte[Math.max(needed, keyScratch.length * 2)];
                            }
                            System.arraycopy(cachedConfig, 0, keyScratch, 0, cachedConfig.length);
                            System.arraycopy(slot.data, 0, keyScratch, cachedConfig.length, slot.length);
                            payload = keyScratch;
                            totalLen = needed;
                        }
                        int flags = (slot.isConfig ? 0x01 : 0) | (slot.isKey ? 0x02 : 0);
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

                        vOut.write(vidHdr, 0, 18);
                        vOut.write(payload, 0, totalLen);
                        vOut.flush();
                    }
                } else if (packetizer != null) {
                    if (slot.isConfig) {
                        packetizer.updateConfig(slot.data, slot.length);
                    }
                    packetizer.sendFrame(
                            slot.data,
                            slot.length,
                            slot.isConfig,
                            slot.isKey,
                            slot.rotation,
                            slot.vidW,
                            slot.vidH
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
            } else {
                if (now - startMs > 5000L && now - lastHeartbeatMs.get() > 12000L) {
                    System.err.println("UDPMirror watchdog timeout (no keepalive for 12s), exiting.");
                    stopServer();
                    break;
                }
            }
            if (ctrlConnected.get() && now - lastUserActivityPokeMs > 6000L) {
                lastUserActivityPokeMs = now;
                SurfaceControlCompat.pokeUserActivity();
            }

            SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo();
            int oldW = dispW.get();
            int oldH = dispH.get();
            int oldRot = dispRot.get();
            if (info.width != oldW || info.height != oldH || info.rotation != oldRot) {
                dispW.set(info.width);
                dispH.set(info.height);
                dispRot.set(info.rotation);
                dispLayerStack.set(info.layerStack);
                if (info.width != oldW || info.height != oldH || info.rotation != oldRot) {
                    reconfigNeeded.set(true);
                }
                if (info.rotation != oldRot) {
                    pushAudioStatusNow();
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

    private static void runLocalControlLoop(LocalServerSocket serverSock, InputInjector inputInjector) {
        LocalSocket client = null;
        try {
            client = serverSock.accept();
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
                int magic = in.readInt();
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
                if (textLen > 0) {
                    String text = new String(buf, 16, textLen, StandardCharsets.UTF_8);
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
                    inputInjector.touchDown(p1, p2, w, h);
                    break;
                case CMD_MOVE:
                    inputInjector.touchMove(p1, p2, w, h);
                    break;
                case CMD_UP:
                    inputInjector.touchUp(p1, p2, w, h);
                    requestSecureProbeSoon();
                    break;
                case CMD_SCROLL:
                    inputInjector.scroll(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2, p3, w, h);
                    break;
                case CMD_KEY:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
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
                    inputInjector.pinchDown(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_MOVE:
                    inputInjector.pinchMove(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_UP:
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
                    requestSecureProbeSoon();
                    break;
                case CMD_ROTATE:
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
                || cmd == CMD_TYPE_SECRET;
    }

    private static void handleVariableTextCommand(int cmd, String text, InputInjector inputInjector) {
        try {
            switch (cmd) {
                case CMD_TEXT_PASTE:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    lastSyncedClipboard.set(text);
                    inputInjector.pasteText(text);
                    break;
                case CMD_SET_CLIPBOARD:
                    inputInjector.cancelPendingClipboardRestore();
                    lastSyncedClipboard.set(text);
                    inputInjector.setClipboardText(text);
                    break;
                case CMD_LAUNCH_PACKAGE:
                    SurfaceControlCompat.wakeDeviceAndPreservePanel(desiredPanelOff.get(), inputInjector);
                    handleLaunchPackage(text);
                    break;
                case CMD_DISMISS_NOTIF:
                    handleDismissNotif(text);
                    break;
                case CMD_COMMIT_TEXT:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    inputInjector.commitUnicodeText(text);
                    requestSecureProbeSoon();
                    break;
                case CMD_TYPE_SECRET:
                    ensureAwakeBeforeInput(inputInjector);
                    pokeActivityThrottled();
                    inputInjector.typeSecretText(text);
                    requestSecureProbeSoon();
                    break;
                default:
                    break;
            }
        } catch (Throwable t) {
            System.err.println("UDPMirror text error cmd=" + cmd + ": " + t);
        }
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

        int w1 = (fecLvl & 0xFF) | ((nackTotal & 0xFFFFFF) << 8);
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
            SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo();
            dispW.set(info.width);
            dispH.set(info.height);
            dispRot.set(info.rotation);
            dispLayerStack.set(info.layerStack);
            reconfigNeeded.set(false);
            boolean needKeyFrameAfterDrop = false;

            int[] scaled = computeAlignedVideoSize(info.width, info.height, maxSize);
            int vidW = scaled[0];
            int vidH = scaled[1];

            MediaCodec codec = createVideoEncoder();
            Surface inputSurface = null;
            SurfaceControlCompat.VirtualDisplayHandle virtualDisplay = null;

            try {
                int configuredW = vidW;
                int configuredH = vidH;
                Throwable lastCfgErr = null;
                int[] fallbackMaxSizes = (maxSize > 0)
                        ? new int[]{maxSize, Math.min(maxSize, 1600), 1280}
                        : new int[]{0, 1920, 1600, 1280};
                boolean configured = false;
                for (int candMax : fallbackMaxSizes) {
                    int[] candSz = computeAlignedVideoSize(info.width, info.height, candMax);
                    try {
                        codec.reset();
                        configureVideoCodec(codec, candSz[0], candSz[1], currentBitrateBps.get(), fps);
                        configuredW = candSz[0];
                        configuredH = candSz[1];
                        configured = true;
                        break;
                    } catch (Throwable t) {
                        lastCfgErr = t;
                    }
                }
                if (!configured) {
                    throw (lastCfgErr instanceof Exception) ? (Exception) lastCfgErr : new RuntimeException(lastCfgErr);
                }
                vidW = configuredW;
                vidH = configuredH;
                inputSurface = codec.createInputSurface();
                codec.start();
                synchronized (codecLock) {
                    activeCodec = codec;
                }

                Rect srcRect = new Rect(0, 0, info.width, info.height);
                Rect dstRect = new Rect(0, 0, vidW, vidH);
                virtualDisplay = SurfaceControlCompat.createVirtualDisplay(
                        "udpmirror",
                        inputSurface,
                        srcRect,
                        dstRect,
                        info.layerStack
                );

                System.err.println("UDPMirror streaming " + info.width + "x" + info.height + " -> " + vidW + "x" + vidH + " @ " + (bitrateBps / 1_000_000) + "Mbps");

                MediaCodec.BufferInfo bufInfo = new MediaCodec.BufferInfo();
                while (running.get() && !reconfigNeeded.get()) {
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
                                                vidH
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
                            frameRing.tryPublishBytes(combined, combined.length, true, false, dispRot.get(), vidW, vidH);
                        }
                    }
                }
            } finally {
                synchronized (codecLock) {
                    activeCodec = null;
                }
                if (virtualDisplay != null) {
                    SurfaceControlCompat.destroyVirtualDisplay(virtualDisplay);
                }
                if (inputSurface != null) {
                    try { inputSurface.release(); } catch (Throwable ignored) {}
                }
                if (codec != null) {
                    try { codec.stop(); } catch (Throwable ignored) {}
                    try { codec.release(); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private static MediaCodec createVideoEncoder() throws Exception {
        MediaCodecList list = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
        for (MediaCodecInfo info : list.getCodecInfos()) {
            if (!info.isEncoder()) continue;
            String name = info.getName();
            if ("c2.qti.avc.encoder".equals(name)) {
                return MediaCodec.createByCodecName(name);
            }
        }
        return MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
    }

    private static MediaFormat buildBaseVideoFormat(int w, int h, int bitrateBps, int fps) {
        MediaFormat fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h);
        fmt.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        fmt.setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps);
        fmt.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        fmt.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 5);
        fmt.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
        return fmt;
    }

    private static void configureVideoCodec(MediaCodec codec, int w, int h, int bitrateBps, int fps) {
        final int level = (w * h > 2_088_960)
                ? MediaCodecInfo.CodecProfileLevel.AVCLevel51
                : MediaCodecInfo.CodecProfileLevel.AVCLevel42;
        final int[] profiles = {
                MediaCodecInfo.CodecProfileLevel.AVCProfileHigh,
                MediaCodecInfo.CodecProfileLevel.AVCProfileMain
        };
        for (int profile : profiles) {
            MediaFormat fmt = buildBaseVideoFormat(w, h, bitrateBps, fps);
            fmt.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
            fmt.setInteger(MediaFormat.KEY_PROFILE, profile);
            fmt.setInteger(MediaFormat.KEY_LEVEL, level);
            fmt.setInteger(MediaFormat.KEY_PRIORITY, 0);
            if (Build.VERSION.SDK_INT >= 29) {
                fmt.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            }
            try {
                codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                return;
            } catch (Throwable ignored) {
                try { codec.reset(); } catch (Throwable ignored2) {}
            }
        }

        codec.configure(buildBaseVideoFormat(w, h, bitrateBps, fps), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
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
