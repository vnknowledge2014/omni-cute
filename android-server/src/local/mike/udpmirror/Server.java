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
import android.os.IBinder;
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
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public final class Server {
    private static final int CTRL_MAGIC = 0x55445043; // "UDPC"
    private static final int REPLY_HELLO = 0x55445041; // "UDPA"
    private static final int REPLY_CLIPBOARD = 0x55445052; // "UDPR"
    private static final int REPLY_PONG = 0x55445050; // "UDPP"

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

    private static final AtomicBoolean running = new AtomicBoolean(true);
    private static final AtomicBoolean vmDisplayModified = new AtomicBoolean(false);
    private static final AtomicBoolean requestIdr = new AtomicBoolean(false);
    private static final AtomicBoolean reconfigNeeded = new AtomicBoolean(false);
    private static final AtomicBoolean localMode = new AtomicBoolean(false);
    private static final AtomicBoolean ctrlConnected = new AtomicBoolean(false);
    private static final AtomicLong lastHeartbeatMs = new AtomicLong(System.currentTimeMillis());

    private static final AtomicInteger dispW = new AtomicInteger(1440);
    private static final AtomicInteger dispH = new AtomicInteger(2960);
    private static final AtomicInteger dispRot = new AtomicInteger(0);
    private static final AtomicInteger dispLayerStack = new AtomicInteger(0);
    private static final Object codecLock = new Object();
    private static volatile MediaCodec activeCodec = null;
    private static final FrameRingBuffer frameRing = new FrameRingBuffer();
    private static final AtomicReference<String> lastSyncedClipboard = new AtomicReference<>("");
    private static volatile DataOutputStream activeCtrlOut = null;
    private static volatile InputInjector activeInputInjector = null;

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
            System.err.println("Usage: Server <macIp> <macVideoPort> <ctrlSpec(port|localabstract:name)> <maxSize> <bitrateBps> <fps> <turnScreenOff(0|1)>");
            System.exit(1);
        }

        SurfaceControlCompat.ensureMainLooper();

        final String macIp = args[0];
        final int macVideoPort = Integer.parseInt(args[1]);
        final String ctrlSpec = args[2];
        final int maxSize = Integer.parseInt(args[3]);
        final int bitrateBps = Integer.parseInt(args[4]);
        final int fps = Integer.parseInt(args[5]);
        final boolean initialScreenOff = "1".equals(args[6]);

        if (args.length >= 9) {
            String[] wh = args[7].split("x");
            if (wh.length == 2) {
                try {
                    int vmW = Integer.parseInt(wh[0]);
                    int vmH = Integer.parseInt(wh[1]);
                    int vmDpi = Integer.parseInt(args[8]);
                    if (vmW >= 480 && vmH >= 480) {
                        SurfaceControlCompat.setVmDisplay(vmW, vmH, vmDpi);
                        vmDisplayModified.set(true);
                    }
                } catch (Throwable ignored) {}
            }
        }

        final InetAddress macAddr = InetAddress.getByName(macIp);
        final DatagramSocket videoSocket = new DatagramSocket();
        videoSocket.setSendBufferSize(2 * 1024 * 1024);
        try {
            videoSocket.setTrafficClass(0x80);
        } catch (Throwable ignored) {}
        final UdpPacketizer packetizer = new UdpPacketizer(videoSocket, macAddr, macVideoPort);

        final InputInjector inputInjector = new InputInjector();
        activeInputInjector = inputInjector;

        final LocalServerSocket localServer;
        final DatagramSocket udpCtrlSocket;
        if (ctrlSpec.startsWith("localabstract:")) {
            localMode.set(true);
            String socketName = ctrlSpec.substring("localabstract:".length());
            localServer = new LocalServerSocket(socketName);
            udpCtrlSocket = null;
            System.err.println("UDPMirror control ready: " + ctrlSpec);
        } else {
            localMode.set(false);
            localServer = null;
            int deviceCtrlPort = Integer.parseInt(ctrlSpec);
            udpCtrlSocket = new DatagramSocket(deviceCtrlPort);
            udpCtrlSocket.setReceiveBufferSize(512 * 1024);
            udpCtrlSocket.setSoTimeout(500);
        }

        if (initialScreenOff) {
            SurfaceControlCompat.setDisplayPowerMode(SurfaceControlCompat.POWER_MODE_OFF);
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

        Thread watchThread = new Thread(() -> runDisplayAndWatchdogLoop(), "udp-watch");
        watchThread.setDaemon(true);
        watchThread.start();

        Thread netThread = new Thread(() -> runNetSenderLoop(packetizer), "udp-net");
        netThread.setDaemon(true);
        netThread.setPriority(Thread.MAX_PRIORITY);
        frameRing.setConsumerThread(netThread);
        netThread.start();

        try {
            runEncodeLoop(maxSize, bitrateBps, fps);
        } finally {
            stopServer();
            try { netThread.join(250L); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
            if (vmDisplayModified.getAndSet(false)) {
                SurfaceControlCompat.resetVmDisplay();
            }
            if (initialScreenOff) {
                SurfaceControlCompat.setDisplayPowerMode(SurfaceControlCompat.POWER_MODE_OFF);
            }
            if (udpCtrlSocket != null) {
                try { udpCtrlSocket.close(); } catch (Throwable ignored) {}
            }
            if (localServer != null) {
                try { localServer.close(); } catch (Throwable ignored) {}
            }
            try { videoSocket.close(); } catch (Throwable ignored) {}
        }
        System.exit(0);
    }

    private static void runNetSenderLoop(UdpPacketizer packetizer) {
        frameRing.setConsumerThread(Thread.currentThread());
        while (running.get()) {
            FrameRingBuffer.Slot slot = frameRing.pollOrPark(running);
            if (slot == null) {
                continue;
            }
            try {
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
            } catch (IOException io) {
                if (running.get()) {
                    System.err.println("UDPMirror net send error: " + io.getMessage());
                }
            } finally {
                frameRing.commitConsume();
            }
        }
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
                if (ctrlConnected.get() && now - lastUserActivityPokeMs > 30000L) {
                    lastUserActivityPokeMs = now;
                    SurfaceControlCompat.pokeUserActivity();
                }
                if ((tickCount & 1) == 0 && ctrlConnected.get()) {
                    DataOutputStream cout = activeCtrlOut;
                    InputInjector inj = activeInputInjector;
                    if (cout != null && inj != null) {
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

            SurfaceControlCompat.DisplayInfoData info = SurfaceControlCompat.getDisplayInfo();
            int oldW = dispW.get();
            int oldH = dispH.get();
            if (info.width != oldW || info.height != oldH || info.rotation != dispRot.get()) {
                dispW.set(info.width);
                dispH.set(info.height);
                dispRot.set(info.rotation);
                dispLayerStack.set(info.layerStack);
                if (info.width != oldW || info.height != oldH) {
                    reconfigNeeded.set(true);
                }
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

            while (running.get()) {
                int magic = in.readInt();
                if (magic != CTRL_MAGIC) {
                    break;
                }
                int seq = in.readInt();
                int cmd = in.readInt();
                int p1 = in.readInt();
                lastHeartbeatMs.set(System.currentTimeMillis());

                if (cmd == CMD_TEXT_PASTE || cmd == CMD_SET_CLIPBOARD) {
                    int textLen = Math.max(0, Math.min(p1, 65536));
                    byte[] tb = new byte[textLen];
                    if (textLen > 0) {
                        in.readFully(tb);
                    }
                    String text = new String(tb, StandardCharsets.UTF_8);
                    try {
                        lastSyncedClipboard.set(text);
                        if (cmd == CMD_TEXT_PASTE) {
                            inputInjector.pasteText(text);
                        } else {
                            inputInjector.setClipboardText(text);
                        }
                    } catch (Throwable t) {
                        System.err.println("UDPMirror text error cmd=" + cmd + ": " + t);
                    }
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

            if (cmd == CMD_TEXT_PASTE || cmd == CMD_SET_CLIPBOARD) {
                int textLen = Math.min(Math.max(0, p1), len - 16);
                if (textLen > 0) {
                    String text = new String(buf, 16, textLen, StandardCharsets.UTF_8);
                    try {
                        lastSyncedClipboard.set(text);
                        if (cmd == CMD_TEXT_PASTE) {
                            inputInjector.pasteText(text);
                        } else {
                            inputInjector.setClipboardText(text);
                        }
                    } catch (Throwable t) {
                        System.err.println("UDPMirror text error cmd=" + cmd + ": " + t);
                    }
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
                    inputInjector.touchDown(p1, p2, w, h);
                    break;
                case CMD_MOVE:
                    inputInjector.touchMove(p1, p2, w, h);
                    break;
                case CMD_UP:
                    inputInjector.touchUp(p1, p2, w, h);
                    break;
                case CMD_SCROLL:
                    inputInjector.scroll(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2, p3, w, h);
                    break;
                case CMD_KEY:
                    inputInjector.keyAction(p1, p2, p3);
                    break;
                case CMD_REQUEST_IDR:
                    requestSyncFrameNow();
                    break;
                case CMD_SCREEN_POWER:
                    SurfaceControlCompat.setDisplayPowerMode(
                            p1 == 0 ? SurfaceControlCompat.POWER_MODE_OFF : SurfaceControlCompat.POWER_MODE_NORMAL
                    );
                    break;
                case CMD_KEEPALIVE:
                    break;
                case CMD_PINCH_DOWN:
                    inputInjector.pinchDown(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_MOVE:
                    inputInjector.pinchMove(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
                    break;
                case CMD_PINCH_UP:
                    inputInjector.pinchUp(p1 & 0xFFFF, (p1 >>> 16) & 0xFFFF, p2 & 0xFFFF, (p2 >>> 16) & 0xFFFF, w, h);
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
                default:
                    break;
            }
        } catch (Throwable t) {
            System.err.println("UDPMirror ctrl error cmd=" + cmd + ": " + t);
        }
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
            IBinder virtualDisplay = null;

            try {
                configureVideoCodec(codec, vidW, vidH, bitrateBps, fps);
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

    private static void configureVideoCodec(MediaCodec codec, int w, int h, int bitrateBps, int fps) {
        MediaFormat fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h);
        fmt.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        fmt.setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps);
        fmt.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        fmt.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 5);
        fmt.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
        if (Build.VERSION.SDK_INT >= 29) {
            fmt.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
        }
        fmt.setInteger(MediaFormat.KEY_PRIORITY, 0);
        fmt.setInteger("low-latency", 1);

        try {
            codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
        } catch (Throwable t) {
            // Fallback for devices that reject vendor low-latency/priority keys
            MediaFormat fallback = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h);
            fallback.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
            fallback.setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps);
            fallback.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
            fallback.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 5);
            fallback.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
            codec.configure(fallback, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
        }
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
