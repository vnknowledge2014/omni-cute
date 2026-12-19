package local.mike.pixel3controller;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.Settings;
import android.util.Size;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.Result;
import com.google.zxing.common.GlobalHistogramBinarizer;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.EnumMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

import local.mike.pixel3controller.core.OmniPairCode;

/**
 * Full-screen Camera2 + ZXing QR code scanner for 1-tap Omni-Cute pairing.
 * Supports Omni-Cute URIs (omnicute://pair?...), IP:PORT, ADB TLS QR, and Wi-Fi Direct QR.
 */
public class QrScanActivity extends Activity {
    public static final String EXTRA_QR_RESULT = "qr_result_raw";
    private static final int REQ_CAMERA = 7101;
    private static final long MIN_DECODE_INTERVAL_MS = 120L;

    private TextureView textureView;
    private TextView hintLabel;
    private Button torchBtn;

    private HandlerThread camThread;
    private Handler camHandler;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private ImageReader imageReader;
    private CaptureRequest.Builder previewBuilder;
    private boolean hasFlash = false;
    private boolean torchOn = false;
    private Size previewSize = new Size(1280, 720);
    private byte[] yPlaneScratch = new byte[1280 * 720];

    private final AtomicBoolean decoding = new AtomicBoolean(false);
    private final AtomicBoolean resultDelivered = new AtomicBoolean(false);
    private long lastDecodeMs = 0L;

    private final QRCodeReader qrReader = new QRCodeReader();
    private final Map<DecodeHintType, Object> decodeHints = new EnumMap<>(DecodeHintType.class);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        decodeHints.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
        decodeHints.put(DecodeHintType.CHARACTER_SET, "UTF-8");

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);

        textureView = new TextureView(this);
        root.addView(textureView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Center viewfinder box
        View box = new View(this);
        GradientDrawable boxBg = new GradientDrawable();
        boxBg.setColor(Color.TRANSPARENT);
        boxBg.setCornerRadius(dp(18));
        boxBg.setStroke(dp(3), 0xFF38BDF8);
        box.setBackground(boxBg);
        int boxSize = dp(248);
        FrameLayout.LayoutParams lpBox = new FrameLayout.LayoutParams(boxSize, boxSize, Gravity.CENTER);
        root.addView(box, lpBox);

        // Top controls bar
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setPadding(dp(16), dp(36), dp(16), dp(12));

        Button backBtn = makePill("Đóng", 0xAA1E293B);
        backBtn.setOnClickListener(v -> finish());
        topBar.addView(backBtn);

        TextView title = new TextView(this);
        title.setText("Quét QR Omni-Cute");
        title.setTextColor(Color.WHITE);
        title.setTextSize(17);
        title.setTypeface(null, Typeface.BOLD);
        title.setGravity(Gravity.CENTER);
        topBar.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1.0f));

        torchBtn = makePill("Đèn", 0xAA1E293B);
        torchBtn.setOnClickListener(v -> toggleTorch());
        topBar.addView(torchBtn);

        root.addView(topBar, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP));

        // Bottom hint & manual paste button
        LinearLayout bottomBar = new LinearLayout(this);
        bottomBar.setOrientation(LinearLayout.VERTICAL);
        bottomBar.setGravity(Gravity.CENTER_HORIZONTAL);
        bottomBar.setPadding(dp(20), dp(16), dp(20), dp(32));
        bottomBar.setBackgroundColor(0x990B0E14);

        hintLabel = new TextView(this);
        hintLabel.setText("Đưa mã QR trên app Omni Agent (Pixel 3 XL / máy nguồn) hoặc mã chia sẻ vào khung.");
        hintLabel.setTextColor(0xFFE2E8F0);
        hintLabel.setTextSize(13);
        hintLabel.setGravity(Gravity.CENTER);
        bottomBar.addView(hintLabel);

        Button pasteBtn = makePill("Dán link / Nhập IP thủ công", 0xFF2563EB);
        LinearLayout.LayoutParams lpPaste = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(42));
        lpPaste.topMargin = dp(12);
        pasteBtn.setOnClickListener(v -> showManualPasteDialog());
        bottomBar.addView(pasteBtn, lpPaste);

        root.addView(bottomBar, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        setContentView(root);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, REQ_CAMERA);
            return;
        }
        startCameraThreadAndOpen();
    }

    @Override
    protected void onPause() {
        closeCamera();
        stopCameraThread();
        super.onPause();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_CAMERA) {
            if (grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
                startCameraThreadAndOpen();
            } else {
                hintLabel.setText("Chưa có quyền Camera. Hãy cấp quyền hoặc bấm nút bên dưới để dán link.");
                new AlertDialog.Builder(this)
                        .setTitle("Cần quyền Camera để quét QR")
                        .setMessage("Bạn có thể mở Cài đặt để bật Camera, hoặc dán trực tiếp link pairing.")
                        .setPositiveButton("Mở Cài đặt", (d, w) -> {
                            Intent i = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                    Uri.fromParts("package", getPackageName(), null));
                            startActivity(i);
                        })
                        .setNegativeButton("Dán link", (d, w) -> showManualPasteDialog())
                        .show();
            }
        }
    }

    private void startCameraThreadAndOpen() {
        if (camThread == null) {
            camThread = new HandlerThread("omni-qr-cam");
            camThread.start();
            camHandler = new Handler(camThread.getLooper());
        }
        if (textureView.isAvailable()) {
            openCamera();
        } else {
            textureView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                @Override
                public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
                    openCamera();
                }

                @Override public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) {}
                @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) { return true; }
                @Override public void onSurfaceTextureUpdated(SurfaceTexture surface) {}
            });
        }
    }

    private void stopCameraThread() {
        if (camThread != null) {
            camThread.quitSafely();
            try { camThread.join(400L); } catch (InterruptedException ignored) {}
            camThread = null;
            camHandler = null;
        }
    }

    private void openCamera() {
        if (cameraDevice != null || camHandler == null) return;
        CameraManager cm = (CameraManager) getSystemService(CAMERA_SERVICE);
        if (cm == null) {
            hintLabel.setText("Thiết bị không hỗ trợ Camera.");
            return;
        }
        try {
            String chosenId = null;
            for (String id : cm.getCameraIdList()) {
                CameraCharacteristics cc = cm.getCameraCharacteristics(id);
                Integer facing = cc.get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                    chosenId = id;
                    break;
                }
            }
            if (chosenId == null && cm.getCameraIdList().length > 0) {
                chosenId = cm.getCameraIdList()[0];
            }
            if (chosenId == null) {
                hintLabel.setText("Không tìm thấy Camera trên thiết bị.");
                return;
            }
            CameraCharacteristics cc = cm.getCameraCharacteristics(chosenId);
            Boolean flash = cc.get(CameraCharacteristics.FLASH_INFO_AVAILABLE);
            hasFlash = Boolean.TRUE.equals(flash);
            runOnUiThread(() -> torchBtn.setVisibility(hasFlash ? View.VISIBLE : View.INVISIBLE));

            StreamConfigurationMap map = cc.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            if (map != null) {
                Size[] sizes = map.getOutputSizes(ImageFormat.YUV_420_888);
                previewSize = pickScanSize(sizes);
            }
            imageReader = ImageReader.newInstance(
                    previewSize.getWidth(), previewSize.getHeight(), ImageFormat.YUV_420_888, 2);
            imageReader.setOnImageAvailableListener(this::onFrameAvailable, camHandler);

            cm.openCamera(chosenId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    cameraDevice = camera;
                    startPreviewSession();
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    closeCamera();
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    closeCamera();
                    runOnUiThread(() -> hintLabel.setText("Lỗi Camera (mã " + error + "). Hãy thử dán link."));
                }
            }, camHandler);
        } catch (SecurityException | CameraAccessException e) {
            hintLabel.setText("Không mở được Camera: " + e.getMessage());
        }
    }

    private void startPreviewSession() {
        if (cameraDevice == null || imageReader == null || !textureView.isAvailable()) return;
        try {
            SurfaceTexture st = textureView.getSurfaceTexture();
            st.setDefaultBufferSize(previewSize.getWidth(), previewSize.getHeight());
            Surface previewSurface = new Surface(st);
            Surface readerSurface = imageReader.getSurface();

            previewBuilder = cameraDevice.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            previewBuilder.addTarget(previewSurface);
            previewBuilder.addTarget(readerSurface);
            previewBuilder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            previewBuilder.set(CaptureRequest.FLASH_MODE,
                    torchOn ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);

            cameraDevice.createCaptureSession(Arrays.asList(previewSurface, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            if (cameraDevice == null) return;
                            captureSession = session;
                            try {
                                session.setRepeatingRequest(previewBuilder.build(), null, camHandler);
                            } catch (CameraAccessException ignored) {}
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            runOnUiThread(() -> hintLabel.setText("Không khởi tạo được preview Camera."));
                        }
                    }, camHandler);
        } catch (Throwable t) {
            runOnUiThread(() -> hintLabel.setText("Lỗi preview: " + t.getMessage()));
        }
    }

    private void toggleTorch() {
        if (!hasFlash || captureSession == null || previewBuilder == null || camHandler == null) return;
        torchOn = !torchOn;
        torchBtn.setText(torchOn ? "Tắt đèn" : "Đèn");
        try {
            previewBuilder.set(CaptureRequest.FLASH_MODE,
                    torchOn ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            captureSession.setRepeatingRequest(previewBuilder.build(), null, camHandler);
        } catch (Throwable ignored) {}
    }

    private void onFrameAvailable(ImageReader reader) {
        Image img = null;
        try {
            img = reader.acquireLatestImage();
            if (img == null || resultDelivered.get()) return;
            long now = System.currentTimeMillis();
            if (now - lastDecodeMs < MIN_DECODE_INTERVAL_MS || !decoding.compareAndSet(false, true)) {
                return;
            }
            lastDecodeMs = now;
            try {
                Image.Plane yPlane = img.getPlanes()[0];
                int w = img.getWidth();
                int h = img.getHeight();
                int rowStride = yPlane.getRowStride();
                int pixelStride = yPlane.getPixelStride();
                ByteBuffer buf = yPlane.getBuffer();
                int needed = w * h;
                if (yPlaneScratch.length < needed) {
                    yPlaneScratch = new byte[needed];
                }
                if (pixelStride == 1 && rowStride == w) {
                    buf.get(yPlaneScratch, 0, needed);
                } else {
                    for (int y = 0; y < h; y++) {
                        int rowStart = y * rowStride;
                        int dstStart = y * w;
                        for (int x = 0; x < w; x++) {
                            yPlaneScratch[dstStart + x] = buf.get(rowStart + x * pixelStride);
                        }
                    }
                }
                String decoded = tryDecodeYPlane(yPlaneScratch, w, h);
                if (decoded != null && !decoded.isEmpty()) {
                    OmniPairCode parsed = OmniPairCode.parse(decoded);
                    if (parsed != null) {
                        deliverResult(decoded);
                    } else {
                        runOnUiThread(() -> hintLabel.setText("Đã đọc QR nhưng không đúng định dạng Omni-Cute / ADB."));
                    }
                }
            } finally {
                decoding.set(false);
            }
        } catch (Throwable ignored) {
        } finally {
            if (img != null) {
                try { img.close(); } catch (Throwable ignored) {}
            }
        }
    }

    private String tryDecodeYPlane(byte[] yData, int w, int h) {
        PlanarYUVLuminanceSource src = new PlanarYUVLuminanceSource(
                yData, w, h, 0, 0, w, h, false);
        try {
            Result res = qrReader.decode(new BinaryBitmap(new HybridBinarizer(src)), decodeHints);
            return res.getText();
        } catch (Exception ignored) {
            qrReader.reset();
        }
        try {
            Result res = qrReader.decode(new BinaryBitmap(new GlobalHistogramBinarizer(src)), decodeHints);
            return res.getText();
        } catch (Exception ignored) {
            qrReader.reset();
        }
        return null;
    }

    private void deliverResult(String raw) {
        if (!resultDelivered.compareAndSet(false, true)) return;
        runOnUiThread(() -> {
            textureView.performHapticFeedback(HapticFeedbackConstants.CONFIRM);
            Intent data = new Intent();
            data.putExtra(EXTRA_QR_RESULT, raw);
            setResult(RESULT_OK, data);
            finish();
        });
    }

    private void showManualPasteDialog() {
        EditText input = new EditText(this);
        input.setHint("omnicute://pair?... hoặc 192.168.1.196:5555");
        input.setSingleLine(false);
        input.setPadding(dp(16), dp(12), dp(16), dp(12));
        new AlertDialog.Builder(this)
                .setTitle("Dán link pairing / IP")
                .setView(input)
                .setPositiveButton("Xác nhận", (d, w) -> {
                    String txt = input.getText().toString().trim();
                    if (OmniPairCode.parse(txt) == null) {
                        Toast.makeText(this, "Định dạng không hợp lệ", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    deliverResult(txt);
                })
                .setNegativeButton("Hủy", null)
                .show();
    }

    private void closeCamera() {
        if (captureSession != null) {
            try { captureSession.close(); } catch (Throwable ignored) {}
            captureSession = null;
        }
        if (cameraDevice != null) {
            try { cameraDevice.close(); } catch (Throwable ignored) {}
            cameraDevice = null;
        }
        if (imageReader != null) {
            try { imageReader.close(); } catch (Throwable ignored) {}
            imageReader = null;
        }
    }

    private static Size pickScanSize(Size[] sizes) {
        if (sizes == null || sizes.length == 0) return new Size(1280, 720);
        Size best = sizes[0];
        int bestDiff = Integer.MAX_VALUE;
        for (Size s : sizes) {
            int w = s.getWidth();
            int h = s.getHeight();
            if (w < 640 || h < 480) continue;
            int area = w * h;
            int diff = Math.abs(area - 1280 * 720);
            if (diff < bestDiff) {
                bestDiff = diff;
                best = s;
            }
        }
        return best;
    }

    private Button makePill(String label, int color) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setTextColor(Color.WHITE);
        b.setTextSize(13);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(dp(18));
        b.setBackground(bg);
        b.setPadding(dp(14), dp(8), dp(14), dp(8));
        return b;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
