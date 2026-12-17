package local.mike.udpmirror;

import android.content.Context;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.SessionConfiguration;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.MediaCodec;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Range;
import android.util.Size;
import android.view.Surface;

import java.util.Collections;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Streams rear or front Camera2 output directly into MediaCodec's input Surface
 * for Virtual Webcam mode (CMD_SET_CAMERA_STREAM), failing gracefully if camera
 * permissions or hardware are unavailable from com.android.shell UID 2000.
 */
public final class CameraStreamer {
    public static final int MODE_SCREEN = 0;
    public static final int MODE_REAR_CAM = 1;
    public static final int MODE_FRONT_CAM = 2;

    public static final class CameraSelection {
        public final String cameraId;
        public final int width;
        public final int height;

        CameraSelection(String cameraId, int width, int height) {
            this.cameraId = cameraId;
            this.width = width;
            this.height = height;
        }
    }

    public interface FailureCallback {
        void onCameraStreamFailed(String reason);
    }

    private final Object lock = new Object();
    private HandlerThread camThread;
    private Handler camHandler;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private final AtomicBoolean active = new AtomicBoolean(false);
    private volatile FailureCallback failureCallback;

    public static CameraSelection probeCamera(int mode, int reqW, int reqH) {
        if (mode != MODE_REAR_CAM && mode != MODE_FRONT_CAM) {
            return null;
        }
        try {
            FakeContext ctx = FakeContext.get();
            if (ctx == null) return null;
            CameraManager cm = (CameraManager) ctx.getSystemService(Context.CAMERA_SERVICE);
            if (cm == null) return null;

            String[] ids = cm.getCameraIdList();
            if (ids == null || ids.length == 0) return null;

            int desiredFacing = (mode == MODE_FRONT_CAM)
                    ? CameraCharacteristics.LENS_FACING_FRONT
                    : CameraCharacteristics.LENS_FACING_BACK;

            String chosenId = null;
            CameraCharacteristics chosenChars = null;
            for (String id : ids) {
                try {
                    CameraCharacteristics cc = cm.getCameraCharacteristics(id);
                    Integer facing = cc.get(CameraCharacteristics.LENS_FACING);
                    if (facing != null && facing == desiredFacing) {
                        chosenId = id;
                        chosenChars = cc;
                        break;
                    }
                } catch (Throwable ignored) {}
            }
            if (chosenId == null) {
                chosenId = ids[0];
                chosenChars = cm.getCameraCharacteristics(chosenId);
            }

            int targetW = (reqW > 0) ? reqW : 1280;
            int targetH = (reqH > 0) ? reqH : 720;
            Size best = pickBestSize(chosenChars, targetW, targetH);
            int outW = best != null ? ((best.getWidth() + 8) & ~15) : ((targetW + 8) & ~15);
            int outH = best != null ? ((best.getHeight() + 8) & ~15) : ((targetH + 8) & ~15);
            outW = Math.max(320, outW);
            outH = Math.max(240, outH);
            return new CameraSelection(chosenId, outW, outH);
        } catch (SecurityException se) {
            System.err.println("CameraStreamer permission denied probing camera: " + se.getMessage());
            return null;
        } catch (Throwable t) {
            System.err.println("CameraStreamer probe error: " + t.getMessage());
            return null;
        }
    }

    private static Size pickBestSize(CameraCharacteristics cc, int targetW, int targetH) {
        if (cc == null) return null;
        StreamConfigurationMap map = cc.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        if (map == null) return null;
        Size[] sizes = map.getOutputSizes(MediaCodec.class);
        if (sizes == null || sizes.length == 0) {
            return null;
        }
        Size best = null;
        long bestScore = Long.MAX_VALUE;
        for (Size s : sizes) {
            int sw = s.getWidth();
            int sh = s.getHeight();
            if (sw < 320 || sh < 240) continue;
            if ((sw & 15) != 0 || (sh & 15) != 0) continue;
            long score = Math.abs((long) sw - targetW) * 2L + Math.abs((long) sh - targetH) * 2L;
            if (sw > 1920 || sh > 1920) {
                score += 10_000L;
            }
            if (score < bestScore) {
                bestScore = score;
                best = s;
            }
        }
        return best != null ? best : sizes[0];
    }

    public boolean start(
            String cameraId,
            Surface encoderSurface,
            int fps,
            FailureCallback onFailure
    ) {
        stop();
        if (cameraId == null || encoderSurface == null) {
            return false;
        }
        this.failureCallback = onFailure;
        FakeContext ctx = FakeContext.get();
        if (ctx == null) return false;
        CameraManager cm = (CameraManager) ctx.getSystemService(Context.CAMERA_SERVICE);
        if (cm == null) return false;

        HandlerThread ht = new HandlerThread("omni-cam");
        ht.start();
        Handler handler = new Handler(ht.getLooper());

        synchronized (lock) {
            this.camThread = ht;
            this.camHandler = handler;
        }

        final CountDownLatch readyLatch = new CountDownLatch(1);
        final AtomicBoolean succeeded = new AtomicBoolean(false);
        final int targetFps = Math.max(15, Math.min(60, fps));

        final Range<Integer> bestFpsRange = pickBestFpsRange(cm, cameraId, targetFps);

        try {
            cm.openCamera(cameraId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    synchronized (lock) {
                        cameraDevice = camera;
                    }
                    try {
                        OutputConfiguration outCfg = new OutputConfiguration(encoderSurface);
                        Executor handlerExec = handler::post;
                        SessionConfiguration sessCfg = new SessionConfiguration(
                                SessionConfiguration.SESSION_REGULAR,
                                Collections.singletonList(outCfg),
                                handlerExec,
                                new CameraCaptureSession.StateCallback() {
                                    @Override
                                    public void onConfigured(CameraCaptureSession session) {
                                        synchronized (lock) {
                                            captureSession = session;
                                        }
                                        try {
                                            CaptureRequest.Builder req = camera.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
                                            req.addTarget(encoderSurface);
                                            req.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
                                            if (bestFpsRange != null) {
                                                req.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, bestFpsRange);
                                            }
                                            session.setRepeatingRequest(req.build(), null, handler);
                                            active.set(true);
                                            succeeded.set(true);
                                            readyLatch.countDown();
                                        } catch (Throwable t) {
                                            System.err.println("CameraStreamer repeating request error: " + t.getMessage());
                                            readyLatch.countDown();
                                        }
                                    }

                                    @Override
                                    public void onConfigureFailed(CameraCaptureSession session) {
                                        System.err.println("CameraStreamer capture session configure failed");
                                        readyLatch.countDown();
                                    }
                                }
                        );
                        camera.createCaptureSession(sessCfg);
                    } catch (Throwable t) {
                        System.err.println("CameraStreamer createCaptureSession error: " + t.getMessage());
                        readyLatch.countDown();
                    }
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    try { camera.close(); } catch (Throwable ignored) {}
                    boolean wasActive = active.getAndSet(false);
                    readyLatch.countDown();
                    if (wasActive && failureCallback != null) {
                        failureCallback.onCameraStreamFailed("camera disconnected");
                    }
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    try { camera.close(); } catch (Throwable ignored) {}
                    boolean wasActive = active.getAndSet(false);
                    readyLatch.countDown();
                    if (wasActive && failureCallback != null) {
                        failureCallback.onCameraStreamFailed("camera error " + error);
                    }
                }
            }, handler);
        } catch (SecurityException se) {
            System.err.println("CameraStreamer openCamera SecurityException: " + se.getMessage());
            stop();
            return false;
        } catch (CameraAccessException cae) {
            System.err.println("CameraStreamer openCamera CameraAccessException: " + cae.getMessage());
            stop();
            return false;
        } catch (Throwable t) {
            System.err.println("CameraStreamer openCamera failed: " + t.getMessage());
            stop();
            return false;
        }

        try {
            readyLatch.await(2500L, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }

        if (!succeeded.get()) {
            stop();
            return false;
        }
        return true;
    }

    private static Range<Integer> pickBestFpsRange(CameraManager cm, String cameraId, int targetFps) {
        try {
            CameraCharacteristics cc = cm.getCameraCharacteristics(cameraId);
            Range<Integer>[] ranges = cc.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES);
            if (ranges == null || ranges.length == 0) return null;
            Range<Integer> best = null;
            int bestScore = Integer.MAX_VALUE;
            for (Range<Integer> r : ranges) {
                int hi = r.getUpper();
                int lo = r.getLower();
                int score = Math.abs(hi - targetFps) * 10 + Math.abs(hi - lo);
                if (score < bestScore) {
                    bestScore = score;
                    best = r;
                }
            }
            return best;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public boolean isActive() {
        return active.get();
    }

    public void stop() {
        active.set(false);
        this.failureCallback = null;
        CameraCaptureSession sess;
        CameraDevice dev;
        HandlerThread ht;
        synchronized (lock) {
            sess = this.captureSession;
            this.captureSession = null;
            dev = this.cameraDevice;
            this.cameraDevice = null;
            ht = this.camThread;
            this.camThread = null;
            this.camHandler = null;
        }
        if (sess != null) {
            try { sess.stopRepeating(); } catch (Throwable ignored) {}
            try { sess.close(); } catch (Throwable ignored) {}
        }
        if (dev != null) {
            try { dev.close(); } catch (Throwable ignored) {}
        }
        if (ht != null) {
            try { ht.quitSafely(); } catch (Throwable ignored) {}
        }
    }
}
