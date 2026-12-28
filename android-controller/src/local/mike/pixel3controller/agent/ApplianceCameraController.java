package local.mike.pixel3controller.agent;

import android.Manifest;
import android.annotation.SuppressLint;
import android.content.Context;
import android.content.pm.PackageManager;
import android.graphics.ImageFormat;
import android.graphics.Rect;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.util.Log;
import android.util.Range;
import android.util.Size;
import android.view.Surface;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.ByteBuffer;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

import local.mike.pixel3controller.core.ApplianceProtocol;

/**
 * Zero-ADB, zero-MediaProjection Camera2 + MediaRecorder Vlog engine inside AgentDaemonService.
 * Works with locked bootloader, debugging OFF, and Google Wallet intact.
 */
public final class ApplianceCameraController {
    private static final String TAG = "OmniApplianceCam";

    private final Context appCtx;
    private final Object camLock = new Object();
    private final AtomicBoolean recording = new AtomicBoolean(false);
    private HandlerThread camThread;
    private Handler camHandler;
    private CameraDevice activeDevice;
    private CameraCaptureSession activeSession;
    private CaptureRequest.Builder activePreviewBuilder;
    private MediaRecorder activeRecorder;
    private ImageReader activeImageReader;
    private volatile String activeLens = "back";
    private volatile String activeFileName = "";
    private volatile long recordStartMs = 0L;
    private volatile boolean activeTorch = false;
    private volatile double activeZoom = 1.0;
    private volatile int activeEv = 0;

    public ApplianceCameraController(Context ctx) {
        this.appCtx = ctx.getApplicationContext();
    }

    public boolean isRecording() {
        return recording.get();
    }

    public String getActiveFileName() {
        return activeFileName;
    }

    public String getActiveLens() {
        return activeLens;
    }

    public long getRecordDurationMs() {
        return recording.get() && recordStartMs > 0L ? Math.max(0L, System.currentTimeMillis() - recordStartMs) : 0L;
    }

    public boolean hasCameraPermission() {
        return appCtx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    public boolean hasAudioPermission() {
        return appCtx.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
    }

    public File mediaDir() {
        File base = appCtx.getExternalFilesDir(Environment.DIRECTORY_MOVIES);
        if (base == null) base = appCtx.getFilesDir();
        File dir = new File(base, "OmniCute");
        if (!dir.exists()) {
            //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        }
        return dir;
    }

    public File resolveSafeFile(String safeName) {
        if (!ApplianceProtocol.isSafeMediaFilename(safeName)) return null;
        File dir = mediaDir();
        File f = new File(dir, safeName);
        try {
            String dirCanon = dir.getCanonicalPath() + File.separator;
            String fCanon = f.getCanonicalPath();
            if (!fCanon.startsWith(dirCanon)) return null;
        } catch (Exception e) {
            return null;
        }
        return f;
    }

    public String listFilesJson() {
        File dir = mediaDir();
        File[] files = dir.listFiles();
        List<File> list = new ArrayList<>();
        if (files != null) {
            for (File f : files) {
                if (f.isFile() && ApplianceProtocol.isSafeMediaFilename(f.getName())) {
                    list.add(f);
                }
            }
        }
        list.sort(Comparator.comparingLong(File::lastModified).reversed());
        StringBuilder sb = new StringBuilder();
        sb.append("{\"ok\":true,\"dir\":\"OmniCute\",\"files\":[");
        for (int i = 0; i < list.size(); i++) {
            if (i > 0) sb.append(',');
            File f = list.get(i);
            String name = f.getName();
            sb.append("{\"name\":\"").append(esc(name))
                    .append("\",\"sizeBytes\":").append(f.length())
                    .append(",\"modifiedMs\":").append(f.lastModified())
                    .append(",\"contentType\":\"").append(ApplianceProtocol.contentTypeForMedia(name))
                    .append("\"}");
        }
        sb.append("]}");
        return sb.toString();
    }

    public boolean deleteFile(String safeName) {
        if (safeName != null && safeName.equals(activeFileName) && recording.get()) {
            return false;
        }
        File f = resolveSafeFile(safeName);
        return f != null && f.exists() && f.delete();
    }

    public String statusJsonFragment() {
        return "\"recording\":" + recording.get()
                + ",\"activeLens\":\"" + esc(activeLens) + "\""
                + ",\"activeFile\":\"" + esc(activeFileName) + "\""
                + ",\"recordDurationMs\":" + getRecordDurationMs()
                + ",\"torch\":" + activeTorch
                + ",\"zoom\":" + String.format(Locale.ROOT, "%.2f", activeZoom)
                + ",\"ev\":" + activeEv
                + ",\"cameraPermission\":" + hasCameraPermission()
                + ",\"audioPermission\":" + hasAudioPermission();
    }

    public byte[] capturePreviewJpeg(String lens, int maxWidth) throws Exception {
        if (!hasCameraPermission()) {
            throw new SecurityException("CAMERA permission not granted on appliance device");
        }
        String reqLens = normalizeLens(lens);
        synchronized (camLock) {
            if (recording.get() && activeImageReader != null && activeSession != null && activePreviewBuilder != null) {
                return captureOneFrameFromOpenReader(activeImageReader, 2200L);
            }
            if (recording.get()) {
                throw new IllegalStateException("Camera is recording without preview stream");
            }
            return openCaptureSingleJpegLocked(reqLens, Math.max(320, Math.min(1920, maxWidth > 0 ? maxWidth : 960)), activeTorch);
        }
    }

    public String capturePhotoJson(String lens, boolean torch) throws Exception {
        if (!hasCameraPermission()) {
            throw new SecurityException("CAMERA permission not granted on appliance device");
        }
        String reqLens = normalizeLens(lens);
        byte[] jpeg;
        synchronized (camLock) {
            if (recording.get()) {
                throw new IllegalStateException("Stop recording before taking full-res photo");
            }
            jpeg = openCaptureSingleJpegLocked(reqLens, 1920, torch || activeTorch);
        }
        String name = "IMG_" + timestamp() + ".jpg";
        File out = new File(mediaDir(), name);
        try (FileOutputStream fos = new FileOutputStream(out)) {
            fos.write(jpeg);
        }
        triggerHaptic(appCtx, "confirm");
        return "{\"ok\":true,\"name\":\"" + esc(name)
                + "\",\"sizeBytes\":" + out.length()
                + ",\"lens\":\"" + esc(reqLens) + "\"}";
    }

    public String startRecordingJson(
            String lens,
            int width,
            int height,
            int fps,
            int bitrateMbps,
            boolean withAudio,
            int ev,
            double zoom,
            boolean torch
    ) throws Exception {
        if (!hasCameraPermission()) {
            throw new SecurityException("CAMERA permission not granted on appliance device");
        }
        String reqLens = normalizeLens(lens);
        boolean recordAudio = withAudio && hasAudioPermission();
        int targetW = width >= 640 ? width : 1920;
        int targetH = height >= 360 ? height : 1080;
        int targetFps = (fps == 60) ? 60 : (fps == 24 ? 24 : 30);
        int bps = Math.max(4, Math.min(60, bitrateMbps > 0 ? bitrateMbps : (targetW >= 3840 ? 35 : 16))) * 1_000_000;

        synchronized (camLock) {
            if (recording.get()) {
                return "{\"ok\":true,\"alreadyRecording\":true,\"name\":\"" + esc(activeFileName)
                        + "\",\"lens\":\"" + esc(activeLens) + "\"}";
            }
            stopLocked();
            ensureHandlerLocked();

            CameraManager cm = appCtx.getSystemService(CameraManager.class);
            if (cm == null) throw new IllegalStateException("CameraManager unavailable");
            String cameraId = chooseCameraId(cm, reqLens);
            if (cameraId == null) throw new IllegalStateException("No camera found for lens=" + reqLens);
            CameraCharacteristics cc = cm.getCameraCharacteristics(cameraId);
            Size recSize = pickVideoSize(cc, targetW, targetH);

            String name = "VID_" + timestamp() + ".mp4";
            File outFile = new File(mediaDir(), name);

            MediaRecorder recorder = createMediaRecorder();
            if (recordAudio) {
                recorder.setAudioSource(MediaRecorder.AudioSource.MIC);
            }
            recorder.setVideoSource(MediaRecorder.VideoSource.SURFACE);
            recorder.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4);
            recorder.setOutputFile(outFile.getAbsolutePath());
            recorder.setVideoEncodingBitRate(bps);
            recorder.setVideoFrameRate(targetFps);
            recorder.setVideoSize(recSize.getWidth(), recSize.getHeight());
            try {
                recorder.setVideoEncoder(MediaRecorder.VideoEncoder.HEVC);
            } catch (Throwable ignored) {
                recorder.setVideoEncoder(MediaRecorder.VideoEncoder.H264);
            }
            if (recordAudio) {
                recorder.setAudioEncoder(MediaRecorder.AudioEncoder.AAC);
                recorder.setAudioSamplingRate(48000);
                recorder.setAudioEncodingBitRate(128000);
            }
            recorder.prepare();

            Surface recSurface = recorder.getSurface();
            ImageReader previewReader = ImageReader.newInstance(640, 360, ImageFormat.JPEG, 2);

            CameraDevice dev = openCameraBlocking(cm, cameraId, camHandler);
            if (dev == null) {
                try { recorder.release(); } catch (Throwable ignored) {}
                try { previewReader.close(); } catch (Throwable ignored) {}
                throw new IllegalStateException("Failed to open Camera2 device " + cameraId);
            }

            List<Surface> targets = Arrays.asList(recSurface, previewReader.getSurface());
            CameraCaptureSession session = createSessionBlocking(dev, targets, camHandler);
            if (session == null) {
                dev.close();
                try { recorder.release(); } catch (Throwable ignored) {}
                try { previewReader.close(); } catch (Throwable ignored) {}
                throw new IllegalStateException("Failed to create Camera2 record session");
            }

            CaptureRequest.Builder req = dev.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
            req.addTarget(recSurface);
            req.addTarget(previewReader.getSurface());
            activeLens = reqLens;
            activeTorch = torch;
            activeZoom = Math.max(1.0, Math.min(8.0, zoom > 0 ? zoom : 1.0));
            activeEv = Math.max(-6, Math.min(6, ev));
            applyControls(req, cc, activeZoom, activeEv, activeTorch);
            req.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, new Range<>(targetFps, targetFps));
            session.setRepeatingRequest(req.build(), null, camHandler);
            recorder.start();

            this.activeDevice = dev;
            this.activeSession = session;
            this.activePreviewBuilder = req;
            this.activeRecorder = recorder;
            this.activeImageReader = previewReader;
            this.activeFileName = name;
            this.recordStartMs = System.currentTimeMillis();
            this.recording.set(true);

            triggerHaptic(appCtx, "rec_start");
            return "{\"ok\":true,\"name\":\"" + esc(name)
                    + "\",\"width\":" + recSize.getWidth()
                    + ",\"height\":" + recSize.getHeight()
                    + ",\"fps\":" + targetFps
                    + ",\"audio\":" + recordAudio
                    + ",\"lens\":\"" + esc(reqLens) + "\"}";
        }
    }

    public String stopRecordingJson() {
        String finishedName;
        long finishedSize = 0L;
        long durationMs;
        synchronized (camLock) {
            finishedName = activeFileName;
            durationMs = getRecordDurationMs();
            recording.set(false);
            stopLocked();
            activeFileName = "";
            recordStartMs = 0L;
        }
        if (!finishedName.isEmpty()) {
            File f = resolveSafeFile(finishedName);
            if (f != null && f.exists()) finishedSize = f.length();
        }
        triggerHaptic(appCtx, "rec_stop");
        return "{\"ok\":true,\"recording\":false,\"name\":\"" + esc(finishedName)
                + "\",\"sizeBytes\":" + finishedSize
                + ",\"durationMs\":" + durationMs + "}";
    }

    public String updateConfigJson(String lens, double zoom, int ev, Boolean torch) {
        synchronized (camLock) {
            if (lens != null && !lens.trim().isEmpty()) {
                activeLens = normalizeLens(lens);
            }
            if (zoom > 0.0) {
                activeZoom = Math.max(1.0, Math.min(8.0, zoom));
            }
            activeEv = Math.max(-6, Math.min(6, ev));
            if (torch != null) {
                activeTorch = torch;
            }
            if (recording.get() && activeSession != null && activePreviewBuilder != null && activeDevice != null) {
                try {
                    CameraManager cm = appCtx.getSystemService(CameraManager.class);
                    CameraCharacteristics cc = cm != null ? cm.getCameraCharacteristics(activeDevice.getId()) : null;
                    applyControls(activePreviewBuilder, cc, activeZoom, activeEv, activeTorch);
                    activeSession.setRepeatingRequest(activePreviewBuilder.build(), null, camHandler);
                } catch (Throwable t) {
                    Log.w(TAG, "Failed live Camera2 config update: " + t.getMessage());
                }
            }
            return "{\"ok\":true," + statusJsonFragment() + "}";
        }
    }

    public void close() {
        synchronized (camLock) {
            recording.set(false);
            stopLocked();
            if (camThread != null) {
                camThread.quitSafely();
                camThread = null;
                camHandler = null;
            }
        }
    }

    private byte[] openCaptureSingleJpegLocked(String lens, int maxWidth, boolean torch) throws Exception {
        ensureHandlerLocked();
        CameraManager cm = appCtx.getSystemService(CameraManager.class);
        if (cm == null) throw new IllegalStateException("CameraManager unavailable");
        String cameraId = chooseCameraId(cm, lens);
        if (cameraId == null) throw new IllegalStateException("No camera found for lens=" + lens);
        CameraCharacteristics cc = cm.getCameraCharacteristics(cameraId);
        Size sz = pickJpegSize(cc, maxWidth);

        ImageReader reader = ImageReader.newInstance(sz.getWidth(), sz.getHeight(), ImageFormat.JPEG, 2);
        CameraDevice dev = null;
        CameraCaptureSession session = null;
        try {
            dev = openCameraBlocking(cm, cameraId, camHandler);
            if (dev == null) throw new IllegalStateException("Failed to open camera " + cameraId);
            session = createSessionBlocking(dev, Collections.singletonList(reader.getSurface()), camHandler);
            if (session == null) throw new IllegalStateException("Failed to create capture session");

            AtomicReference<byte[]> ref = new AtomicReference<>();
            CountDownLatch latch = new CountDownLatch(1);
            reader.setOnImageAvailableListener(ir -> {
                try (Image img = ir.acquireLatestImage()) {
                    if (img != null && img.getPlanes().length > 0) {
                        ByteBuffer buf = img.getPlanes()[0].getBuffer();
                        byte[] out = new byte[buf.remaining()];
                        buf.get(out);
                        if (ref.compareAndSet(null, out)) {
                            latch.countDown();
                        }
                    }
                } catch (Throwable ignored) {}
            }, camHandler);

            CaptureRequest.Builder req = dev.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE);
            req.addTarget(reader.getSurface());
            req.set(CaptureRequest.JPEG_QUALITY, (byte) 85);
            applyControls(req, cc, activeZoom, activeEv, torch);
            session.capture(req.build(), null, camHandler);

            if (!latch.await(4500L, TimeUnit.MILLISECONDS) || ref.get() == null) {
                throw new IllegalStateException("Timed out waiting for JPEG frame");
            }
            return ref.get();
        } finally {
            if (session != null) {
                try { session.close(); } catch (Throwable ignored) {}
            }
            if (dev != null) {
                try { dev.close(); } catch (Throwable ignored) {}
            }
            try { reader.close(); } catch (Throwable ignored) {}
        }
    }

    private byte[] captureOneFrameFromOpenReader(ImageReader reader, long timeoutMs) throws Exception {
        AtomicReference<byte[]> ref = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        reader.setOnImageAvailableListener(ir -> {
            try (Image img = ir.acquireLatestImage()) {
                if (img != null && img.getPlanes().length > 0) {
                    ByteBuffer buf = img.getPlanes()[0].getBuffer();
                    byte[] out = new byte[buf.remaining()];
                    buf.get(out);
                    if (ref.compareAndSet(null, out)) {
                        latch.countDown();
                    }
                }
            } catch (Throwable ignored) {}
        }, camHandler);
        if (!latch.await(timeoutMs, TimeUnit.MILLISECONDS) || ref.get() == null) {
            throw new IllegalStateException("Timed out capturing live viewfinder frame");
        }
        return ref.get();
    }

    private void ensureHandlerLocked() {
        if (camThread == null) {
            camThread = new HandlerThread("omni-appliance-cam");
            camThread.start();
            camHandler = new Handler(camThread.getLooper());
        }
    }

    private void stopLocked() {
        if (activeSession != null) {
            try { activeSession.stopRepeating(); } catch (Throwable ignored) {}
            try { activeSession.close(); } catch (Throwable ignored) {}
            activeSession = null;
        }
        if (activeRecorder != null) {
            try { activeRecorder.stop(); } catch (Throwable ignored) {}
            try { activeRecorder.reset(); } catch (Throwable ignored) {}
            try { activeRecorder.release(); } catch (Throwable ignored) {}
            activeRecorder = null;
        }
        if (activeDevice != null) {
            try { activeDevice.close(); } catch (Throwable ignored) {}
            activeDevice = null;
        }
        if (activeImageReader != null) {
            try { activeImageReader.close(); } catch (Throwable ignored) {}
            activeImageReader = null;
        }
        activePreviewBuilder = null;
    }

    @SuppressWarnings("deprecation")
    private MediaRecorder createMediaRecorder() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            return new MediaRecorder(appCtx);
        }
        return new MediaRecorder();
    }

    @SuppressLint("MissingPermission")
    private static CameraDevice openCameraBlocking(CameraManager cm, String cameraId, Handler handler) throws Exception {
        AtomicReference<CameraDevice> ref = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        cm.openCamera(cameraId, new CameraDevice.StateCallback() {
            @Override
            public void onOpened(CameraDevice camera) {
                ref.set(camera);
                latch.countDown();
            }

            @Override
            public void onDisconnected(CameraDevice camera) {
                camera.close();
                latch.countDown();
            }

            @Override
            public void onError(CameraDevice camera, int error) {
                camera.close();
                latch.countDown();
            }
        }, handler);
        latch.await(4500L, TimeUnit.MILLISECONDS);
        return ref.get();
    }

    @SuppressWarnings("deprecation")
    private static CameraCaptureSession createSessionBlocking(
            CameraDevice dev,
            List<Surface> targets,
            Handler handler
    ) throws Exception {
        AtomicReference<CameraCaptureSession> ref = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        dev.createCaptureSession(targets, new CameraCaptureSession.StateCallback() {
            @Override
            public void onConfigured(CameraCaptureSession session) {
                ref.set(session);
                latch.countDown();
            }

            @Override
            public void onConfigureFailed(CameraCaptureSession session) {
                latch.countDown();
            }
        }, handler);
        latch.await(4500L, TimeUnit.MILLISECONDS);
        return ref.get();
    }

    private static void applyControls(
            CaptureRequest.Builder req,
            CameraCharacteristics cc,
            double zoom,
            int ev,
            boolean torch
    ) {
        req.set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO);
        req.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
        req.set(CaptureRequest.FLASH_MODE, torch ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
        if (cc != null) {
            Range<Integer> evRange = cc.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE);
            if (evRange != null) {
                int clamped = Math.max(evRange.getLower(), Math.min(evRange.getUpper(), ev));
                req.set(CaptureRequest.CONTROL_AE_EXPOSURE_COMPENSATION, clamped);
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && zoom >= 1.0) {
                Range<Float> zRange = cc.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE);
                if (zRange != null) {
                    float z = Math.max(zRange.getLower(), Math.min(zRange.getUpper(), (float) zoom));
                    req.set(CaptureRequest.CONTROL_ZOOM_RATIO, z);
                }
            } else if (zoom > 1.01) {
                Rect active = cc.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE);
                if (active != null) {
                    int cw = Math.max(64, (int) (active.width() / zoom));
                    int ch = Math.max(64, (int) (active.height() / zoom));
                    int cx = (active.width() - cw) / 2;
                    int cy = (active.height() - ch) / 2;
                    req.set(CaptureRequest.SCALER_CROP_REGION, new Rect(cx, cy, cx + cw, cy + ch));
                }
            }
        }
    }

    private static String chooseCameraId(CameraManager cm, String lens) throws Exception {
        String[] ids = cm.getCameraIdList();
        if (ids == null || ids.length == 0) return null;
        int wantFacing = "front".equals(lens)
                ? CameraCharacteristics.LENS_FACING_FRONT
                : CameraCharacteristics.LENS_FACING_BACK;
        String fallback = null;
        for (String id : ids) {
            CameraCharacteristics cc = cm.getCameraCharacteristics(id);
            Integer facing = cc.get(CameraCharacteristics.LENS_FACING);
            if (facing != null && facing == wantFacing) {
                if ("back".equals(lens) || "front".equals(lens)) {
                    return id;
                }
                if (fallback == null) fallback = id;
                float[] focals = cc.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS);
                if (focals != null && focals.length > 0) {
                    if ("wide".equals(lens) && focals[0] < 3.5f) return id;
                    if ("tele".equals(lens) && focals[0] > 5.8f) return id;
                }
            }
        }
        return fallback != null ? fallback : ids[0];
    }

    private static Size pickJpegSize(CameraCharacteristics cc, int maxWidth) {
        StreamConfigurationMap map = cc.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        if (map == null) return new Size(1280, 720);
        Size[] sizes = map.getOutputSizes(ImageFormat.JPEG);
        if (sizes == null || sizes.length == 0) return new Size(1280, 720);
        Size best = null;
        for (Size s : sizes) {
            if (s.getWidth() <= maxWidth && s.getHeight() <= maxWidth) {
                if (best == null || (long) s.getWidth() * s.getHeight() > (long) best.getWidth() * best.getHeight()) {
                    best = s;
                }
            }
        }
        return best != null ? best : sizes[sizes.length - 1];
    }

    private static Size pickVideoSize(CameraCharacteristics cc, int targetW, int targetH) {
        StreamConfigurationMap map = cc.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        if (map == null) return new Size(1280, 720);
        Size[] sizes = map.getOutputSizes(MediaRecorder.class);
        if (sizes == null || sizes.length == 0) return new Size(1280, 720);
        Size best = sizes[0];
        long bestScore = Long.MAX_VALUE;
        for (Size s : sizes) {
            long score = Math.abs((long) s.getWidth() - targetW) + Math.abs((long) s.getHeight() - targetH);
            if (score < bestScore) {
                bestScore = score;
                best = s;
            }
        }
        return best;
    }

    private static String normalizeLens(String lens) {
        if (lens == null) return "back";
        String norm = lens.trim().toLowerCase(Locale.ROOT);
        if ("front".equals(norm) || "wide".equals(norm) || "tele".equals(norm)) return norm;
        return "back";
    }

    private static String timestamp() {
        return new SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(new Date());
    }

    private static String esc(String s) {
        if (s == null) return "";
        return s.replace("\\", "\\\\").replace("\"", "\\\"");
    }

    @SuppressWarnings("deprecation")
    public static boolean triggerHaptic(Context ctx, String pattern) {
        if (ctx == null) return false;
        try {
            Vibrator vib = null;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                VibratorManager vm = ctx.getSystemService(VibratorManager.class);
                if (vm != null) vib = vm.getDefaultVibrator();
            }
            if (vib == null) {
                vib = (Vibrator) ctx.getSystemService(Context.VIBRATOR_SERVICE);
            }
            if (vib == null || !vib.hasVibrator()) return false;
            String p = pattern == null ? "confirm" : pattern.trim().toLowerCase(Locale.ROOT);
            long[] timings;
            if ("rec_start".equals(p)) {
                timings = new long[] { 0, 140 };
            } else if ("rec_stop".equals(p)) {
                timings = new long[] { 0, 90, 90, 90 };
            } else if ("locate".equals(p)) {
                timings = new long[] { 0, 220, 120, 220, 120, 320 };
            } else {
                timings = new long[] { 0, 70 };
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vib.vibrate(VibrationEffect.createWaveform(timings, -1));
            } else {
                vib.vibrate(timings, -1);
            }
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }
}
