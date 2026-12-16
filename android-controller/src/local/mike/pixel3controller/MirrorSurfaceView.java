package local.mike.pixel3controller;

import android.content.Context;
import android.graphics.Matrix;
import android.graphics.Rect;
import android.graphics.SurfaceTexture;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.TextureView;
import android.view.ViewConfiguration;

import java.util.Arrays;
import java.util.List;

import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.ControlEventRing;
import local.mike.pixel3controller.core.CoordinateMapper;

/**
 * Aspect-fitted TextureView supporting independent 0°/90°/180°/270° client-side rotation
 * with inverse touch/scroll coordinate mapping and zero MediaCodec surface churn on resize.
 */
public final class MirrorSurfaceView extends TextureView implements TextureView.SurfaceTextureListener {
    public interface SurfaceListener {
        void onSurfaceAvailable(Surface surface);
        void onSurfaceLost();
    }

    private final SurfaceListener surfaceListener;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final int touchSlop;
    private volatile ControlClient controlClient;
    private float videoAspect = 1440f / 2960f;
    private boolean fullBleedWhenClose = true;
    private int rotQuarter = 0;

    private SurfaceTexture boundTexture;
    private Surface activeSurface;
    private boolean singleActive = false;
    private boolean pinchActive = false;
    private float downX = 0f;
    private float downY = 0f;
    private boolean movedBeyondSlop = false;
    private int lastNormX = 32768;
    private int lastNormY = 32768;

    private final Runnable longPressHapticRunnable = () -> {
        if (singleActive && !pinchActive && !movedBeyondSlop) {
            performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
        }
    };

    public MirrorSurfaceView(Context context, SurfaceListener listener) {
        super(context);
        this.surfaceListener = listener;
        this.touchSlop = ViewConfiguration.get(context).getScaledTouchSlop();
        setSurfaceTextureListener(this);
        setOpaque(true);
        setFocusable(true);
        setFocusableInTouchMode(true);
        setHapticFeedbackEnabled(true);
    }

    public void setControlClient(ControlClient client) {
        this.controlClient = client;
    }

    public float getVideoAspect() {
        return videoAspect;
    }

    public int getRotQuarter() {
        return rotQuarter;
    }

    public void setFullBleedWhenClose(boolean enabled) {
        if (this.fullBleedWhenClose != enabled) {
            this.fullBleedWhenClose = enabled;
            requestLayout();
        }
    }

    public void setVideoAspect(float aspect) {
        if (aspect > 0.1f && Math.abs(aspect - this.videoAspect) > 0.002f) {
            this.videoAspect = aspect;
            requestLayout();
            updateTransformMatrix();
        }
    }

    public void setRotQuarter(int rotQuarter) {
        int norm = CoordinateMapper.normalizeQuarter(rotQuarter);
        if (this.rotQuarter != norm) {
            this.rotQuarter = norm;
            requestLayout();
            updateTransformMatrix();
            invalidate();
        }
    }

    @Override
    protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
        int maxW = MeasureSpec.getSize(widthMeasureSpec);
        int maxH = MeasureSpec.getSize(heightMeasureSpec);
        if (maxW > 0 && maxH > 0) {
            float tol = fullBleedWhenClose ? CoordinateMapper.DEFAULT_VM_SNAP_TOLERANCE : 0f;
            CoordinateMapper.VideoRect r = CoordinateMapper.computeVideoRect(
                    maxW, maxH, videoAspect, tol, rotQuarter);
            setMeasuredDimension(Math.max(1, Math.round(r.width)), Math.max(1, Math.round(r.height)));
        } else {
            super.onMeasure(widthMeasureSpec, heightMeasureSpec);
        }
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {
        super.onSizeChanged(w, h, oldw, oldh);
        updateTransformMatrix();
    }

    @Override
    public void onSurfaceTextureAvailable(SurfaceTexture surfaceTexture, int width, int height) {
        if (boundTexture != surfaceTexture || activeSurface == null) {
            releaseActiveSurface();
            boundTexture = surfaceTexture;
            activeSurface = new Surface(surfaceTexture);
        }
        updateTransformMatrix();
        if (surfaceListener != null) {
            surfaceListener.onSurfaceAvailable(activeSurface);
        }
    }

    @Override
    public void onSurfaceTextureSizeChanged(SurfaceTexture surfaceTexture, int width, int height) {
        updateTransformMatrix();
    }

    @Override
    public boolean onSurfaceTextureDestroyed(SurfaceTexture surfaceTexture) {
        if (surfaceListener != null) {
            surfaceListener.onSurfaceLost();
        }
        releaseActiveSurface();
        return true;
    }

    @Override
    public void onSurfaceTextureUpdated(SurfaceTexture surfaceTexture) {
        // No-op per frame
    }

    private void releaseActiveSurface() {
        Surface s = activeSurface;
        activeSurface = null;
        boundTexture = null;
        if (s != null) {
            try {
                s.release();
            } catch (Throwable ignored) {}
        }
    }

    private static int clampNormCoord(int v) {
        return Math.max(0, Math.min(65535, v));
    }

    private void updateTransformMatrix() {
        int w = getWidth();
        int h = getHeight();
        if (w <= 0 || h <= 0 || !isAvailable()) return;
        Matrix m = new Matrix();
        float cx = w * 0.5f;
        float cy = h * 0.5f;
        int r = CoordinateMapper.normalizeQuarter(rotQuarter);
        if (r == 1) {
            m.setRotate(90f, cx, cy);
            m.postScale((float) w / (float) h, (float) h / (float) w, cx, cy);
        } else if (r == 2) {
            m.setRotate(180f, cx, cy);
        } else if (r == 3) {
            m.setRotate(270f, cx, cy);
            m.postScale((float) w / (float) h, (float) h / (float) w, cx, cy);
        }
        setTransform(m);
    }

    @Override
    protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        super.onLayout(changed, left, top, right, bottom);
        applySystemGestureExclusion(right - left, bottom - top);
    }

    private void applySystemGestureExclusion(int w, int h) {
        if (Build.VERSION.SDK_INT < 29 || w <= 0 || h <= 0) return;
        float density = getResources().getDisplayMetrics().density;
        int maxVert = Math.round(180f * density);
        int stripH = Math.min(Math.max(1, h / 3), maxVert);
        int edgeW = Math.min(w / 4, Math.round(48f * density));
        int topBand = Math.max(0, h - stripH);
        List<Rect> rects = Arrays.asList(
                new Rect(0, topBand, w, h),
                new Rect(0, Math.max(0, h / 2 - stripH / 2), edgeW, Math.min(h, h / 2 + stripH / 2)),
                new Rect(Math.max(0, w - edgeW), Math.max(0, h / 2 - stripH / 2), w, Math.min(h, h / 2 + stripH / 2))
        );
        try {
            setSystemGestureExclusionRects(rects);
        } catch (Throwable ignored) {}
    }

    @Override
    public boolean onTouchEvent(MotionEvent ev) {
        ControlClient cc = controlClient;
        if (cc == null || getWidth() <= 0 || getHeight() <= 0) {
            return true;
        }

        int action = ev.getActionMasked();
        int count = ev.getPointerCount();

        switch (action) {
            case MotionEvent.ACTION_DOWN: {
                CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                singleActive = true;
                pinchActive = false;
                downX = ev.getX(0);
                downY = ev.getY(0);
                movedBeyondSlop = false;
                mainHandler.removeCallbacks(longPressHapticRunnable);
                if (p0.inside) {
                    if (p0.ny >= 60500) {
                        performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
                    }
                    mainHandler.postDelayed(longPressHapticRunnable, 430L);
                }
                lastNormX = clampNormCoord(p0.nx);
                lastNormY = clampNormCoord(p0.ny);
                cc.sendTouch(ControlEventRing.CMD_DOWN, lastNormX, lastNormY);
                break;
            }
            case MotionEvent.ACTION_POINTER_DOWN: {
                mainHandler.removeCallbacks(longPressHapticRunnable);
                if (count >= 2) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = mapPointer(ev, 1);
                    singleActive = false;
                    pinchActive = true;
                    cc.sendPinch(ControlEventRing.CMD_PINCH_DOWN, p0.nx, p0.ny, p1.nx, p1.ny);
                }
                break;
            }
            case MotionEvent.ACTION_MOVE: {
                if (!movedBeyondSlop && Math.hypot(ev.getX(0) - downX, ev.getY(0) - downY) > touchSlop) {
                    movedBeyondSlop = true;
                    mainHandler.removeCallbacks(longPressHapticRunnable);
                }
                if (pinchActive && count >= 2) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = mapPointer(ev, 1);
                    cc.sendPinch(ControlEventRing.CMD_PINCH_MOVE, p0.nx, p0.ny, p1.nx, p1.ny);
                } else if (singleActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    lastNormX = clampNormCoord(p0.nx);
                    lastNormY = clampNormCoord(p0.ny);
                    cc.sendTouch(ControlEventRing.CMD_MOVE, lastNormX, lastNormY);
                }
                break;
            }
            case MotionEvent.ACTION_POINTER_UP: {
                mainHandler.removeCallbacks(longPressHapticRunnable);
                if (pinchActive && count >= 2) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = mapPointer(ev, 1);
                    cc.sendPinch(ControlEventRing.CMD_PINCH_UP, p0.nx, p0.ny, p1.nx, p1.ny);
                    pinchActive = false;
                }
                break;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL: {
                mainHandler.removeCallbacks(longPressHapticRunnable);
                if (pinchActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = (count >= 2) ? mapPointer(ev, 1) : p0;
                    cc.sendPinch(ControlEventRing.CMD_PINCH_UP, p0.nx, p0.ny, p1.nx, p1.ny);
                } else if (singleActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    int ux = p0.inside ? clampNormCoord(p0.nx) : lastNormX;
                    int uy = p0.inside ? clampNormCoord(p0.ny) : lastNormY;
                    cc.sendTouch(ControlEventRing.CMD_UP, ux, uy);
                }
                pinchActive = false;
                singleActive = false;
                break;
            }
            default:
                break;
        }
        return true;
    }

    @Override
    public boolean onGenericMotionEvent(MotionEvent ev) {
        ControlClient cc = controlClient;
        if (cc != null && ev.getActionMasked() == MotionEvent.ACTION_SCROLL && getWidth() > 0 && getHeight() > 0) {
            CoordinateMapper.NormPoint p = mapPointer(ev, 0);
            int vMilli = Math.round(ev.getAxisValue(MotionEvent.AXIS_VSCROLL) * 1000f);
            int hMilli = Math.round(ev.getAxisValue(MotionEvent.AXIS_HSCROLL) * 1000f);
            CoordinateMapper.ScrollDelta sd = CoordinateMapper.rotateScrollDelta(hMilli, vMilli, rotQuarter);
            cc.sendScroll(p.nx, p.ny, sd.vDelta, sd.hDelta);
            return true;
        }
        return super.onGenericMotionEvent(ev);
    }

    private CoordinateMapper.NormPoint mapPointer(MotionEvent ev, int index) {
        float tol = fullBleedWhenClose ? CoordinateMapper.DEFAULT_VM_SNAP_TOLERANCE : 0f;
        return CoordinateMapper.mapTouchToNormalized(
                ev.getX(index), ev.getY(index), getWidth(), getHeight(), videoAspect, tol, rotQuarter
        );
    }
}
