package local.mike.pixel3controller;

import android.content.Context;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;

import local.mike.pixel3controller.core.ControlClient;
import local.mike.pixel3controller.core.ControlEventRing;
import local.mike.pixel3controller.core.CoordinateMapper;

/**
 * Aspect-fitted SurfaceView forwarding single-touch and true 2-finger pinch gestures
 * to Pixel 3 XL without stretching.
 */
public final class MirrorSurfaceView extends SurfaceView implements SurfaceHolder.Callback {
    public interface SurfaceListener {
        void onSurfaceAvailable(android.view.Surface surface);
        void onSurfaceLost();
    }

    private final SurfaceListener surfaceListener;
    private volatile ControlClient controlClient;
    private float videoAspect = 1440f / 2960f;
    private boolean fullBleedWhenClose = true;
    private boolean singleActive = false;
    private boolean pinchActive = false;

    public MirrorSurfaceView(Context context, SurfaceListener listener) {
        super(context);
        this.surfaceListener = listener;
        getHolder().addCallback(this);
        setFocusable(true);
        setFocusableInTouchMode(true);
    }

    public void setControlClient(ControlClient client) {
        this.controlClient = client;
    }

    public float getVideoAspect() {
        return videoAspect;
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
        }
    }

    @Override
    protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
        int maxW = MeasureSpec.getSize(widthMeasureSpec);
        int maxH = MeasureSpec.getSize(heightMeasureSpec);
        if (maxW > 0 && maxH > 0) {
            float tol = fullBleedWhenClose ? CoordinateMapper.DEFAULT_VM_SNAP_TOLERANCE : 0f;
            CoordinateMapper.VideoRect r = CoordinateMapper.computeVideoRect(maxW, maxH, videoAspect, tol);
            setMeasuredDimension(Math.max(1, Math.round(r.width)), Math.max(1, Math.round(r.height)));
        } else {
            super.onMeasure(widthMeasureSpec, heightMeasureSpec);
        }
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        if (surfaceListener != null) {
            surfaceListener.onSurfaceAvailable(holder.getSurface());
        }
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        if (surfaceListener != null) {
            surfaceListener.onSurfaceAvailable(holder.getSurface());
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        if (surfaceListener != null) {
            surfaceListener.onSurfaceLost();
        }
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
                cc.sendTouch(ControlEventRing.CMD_DOWN, p0.nx, p0.ny);
                break;
            }
            case MotionEvent.ACTION_POINTER_DOWN: {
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
                if (pinchActive && count >= 2) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = mapPointer(ev, 1);
                    cc.sendPinch(ControlEventRing.CMD_PINCH_MOVE, p0.nx, p0.ny, p1.nx, p1.ny);
                } else if (singleActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    cc.sendTouch(ControlEventRing.CMD_MOVE, p0.nx, p0.ny);
                }
                break;
            }
            case MotionEvent.ACTION_POINTER_UP: {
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
                if (pinchActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    CoordinateMapper.NormPoint p1 = (count >= 2) ? mapPointer(ev, 1) : p0;
                    cc.sendPinch(ControlEventRing.CMD_PINCH_UP, p0.nx, p0.ny, p1.nx, p1.ny);
                } else if (singleActive) {
                    CoordinateMapper.NormPoint p0 = mapPointer(ev, 0);
                    cc.sendTouch(ControlEventRing.CMD_UP, p0.nx, p0.ny);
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

    private CoordinateMapper.NormPoint mapPointer(MotionEvent ev, int index) {
        float tol = fullBleedWhenClose ? CoordinateMapper.DEFAULT_VM_SNAP_TOLERANCE : 0f;
        return CoordinateMapper.mapTouchToNormalized(
                ev.getX(index), ev.getY(index), getWidth(), getHeight(), videoAspect, tol
        );
    }
}
