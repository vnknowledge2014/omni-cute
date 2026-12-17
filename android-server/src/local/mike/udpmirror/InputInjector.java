package local.mike.udpmirror;

import android.content.ClipData;
import android.os.IBinder;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.lang.reflect.Method;
import java.util.concurrent.atomic.AtomicLong;

public final class InputInjector {
    private final Object inputManager;
    private final Method injectInputEventMethod;
    private final Method setDisplayIdMethod;
    private final KeyCharacterMap keyCharacterMap = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD);

    private volatile int targetDisplayId = 0;
    private long downTimeMs = 0L;
    private boolean pointerDown = false;
    private int lastTouchNormX = 32768;
    private int lastTouchNormY = 32768;
    private long pinchDownTimeMs = 0L;
    private boolean pinchActive = false;

    private long gamepadBtnDownTimeMs = 0L;
    private float gpLx = 0.0f;
    private float gpLy = 0.0f;
    private float gpRx = 0.0f;
    private float gpRy = 0.0f;
    private float gpLt = 0.0f;
    private float gpRt = 0.0f;
    private float gpHatX = 0.0f;
    private float gpHatY = 0.0f;

    private final Object commitLock = new Object();
    private final AtomicLong commitSeq = new AtomicLong(0);
    private volatile boolean commitClipboardBusy = false;
    private String pendingRestoreClip = null;

    private final MotionEvent.PointerProperties[] fingerProps1 = new MotionEvent.PointerProperties[1];
    private final MotionEvent.PointerCoords[] fingerCoords1 = new MotionEvent.PointerCoords[1];
    private final MotionEvent.PointerProperties[] mouseProps1 = new MotionEvent.PointerProperties[1];
    private final MotionEvent.PointerCoords[] mouseCoords1 = new MotionEvent.PointerCoords[1];
    private final MotionEvent.PointerProperties[] gamepadProps1 = new MotionEvent.PointerProperties[1];
    private final MotionEvent.PointerCoords[] gamepadCoords1 = new MotionEvent.PointerCoords[1];
    private final MotionEvent.PointerProperties[] multiProps2 = new MotionEvent.PointerProperties[2];
    private final MotionEvent.PointerCoords[] multiCoords2 = new MotionEvent.PointerCoords[2];

    public InputInjector() {
        fingerProps1[0] = new MotionEvent.PointerProperties();
        fingerProps1[0].id = 0;
        fingerProps1[0].toolType = MotionEvent.TOOL_TYPE_FINGER;
        fingerCoords1[0] = new MotionEvent.PointerCoords();

        mouseProps1[0] = new MotionEvent.PointerProperties();
        mouseProps1[0].id = 0;
        mouseProps1[0].toolType = MotionEvent.TOOL_TYPE_MOUSE;
        mouseCoords1[0] = new MotionEvent.PointerCoords();

        gamepadProps1[0] = new MotionEvent.PointerProperties();
        gamepadProps1[0].id = 0;
        gamepadProps1[0].toolType = MotionEvent.TOOL_TYPE_UNKNOWN;
        gamepadCoords1[0] = new MotionEvent.PointerCoords();

        for (int i = 0; i < 2; i++) {
            multiProps2[i] = new MotionEvent.PointerProperties();
            multiProps2[i].id = i;
            multiProps2[i].toolType = MotionEvent.TOOL_TYPE_FINGER;
            multiCoords2[i] = new MotionEvent.PointerCoords();
        }
        try {
            Object im = null;
            try {
                Class<?> imClass = Class.forName("android.hardware.input.InputManager");
                im = imClass.getMethod("getInstance").invoke(null);
            } catch (Throwable ignored) {}

            if (im == null) {
                Class<?> imgClass = Class.forName("android.hardware.input.InputManagerGlobal");
                im = imgClass.getMethod("getInstance").invoke(null);
            }
            inputManager = im;
            injectInputEventMethod = im.getClass().getMethod("injectInputEvent", InputEvent.class, int.class);

            Method dispMethod = null;
            try {
                dispMethod = InputEvent.class.getMethod("setDisplayId", int.class);
            } catch (NoSuchMethodException ignored) {}
            setDisplayIdMethod = dispMethod;
        } catch (Throwable t) {
            throw new RuntimeException("Failed to initialize InputInjector", t);
        }
    }

    public void setTargetDisplayId(int displayId) {
        this.targetDisplayId = Math.max(0, displayId);
    }

    public int getTargetDisplayId() {
        return targetDisplayId;
    }

    private void inject(InputEvent event) {
        try {
            if (setDisplayIdMethod != null) {
                try {
                    setDisplayIdMethod.invoke(event, targetDisplayId);
                } catch (Throwable ignored) {}
            }
            injectInputEventMethod.invoke(inputManager, event, 0);
        } catch (Throwable t) {
            System.err.println("injectInputEvent error: " + t);
        }
    }

    public synchronized void touchDown(int normX, int normY, int dispW, int dispH) {
        long now = SystemClock.uptimeMillis();
        downTimeMs = now;
        pointerDown = true;
        lastTouchNormX = normX;
        lastTouchNormY = normY;
        sendTouch(MotionEvent.ACTION_DOWN, now, normX, normY, dispW, dispH, 1.0f);
    }

    public synchronized void touchMove(int normX, int normY, int dispW, int dispH) {
        long now = SystemClock.uptimeMillis();
        lastTouchNormX = normX;
        lastTouchNormY = normY;
        if (!pointerDown) {
            downTimeMs = now;
            pointerDown = true;
            sendTouch(MotionEvent.ACTION_DOWN, now, normX, normY, dispW, dispH, 1.0f);
            return;
        }
        sendTouch(MotionEvent.ACTION_MOVE, now, normX, normY, dispW, dispH, 1.0f);
    }

    public synchronized void touchUp(int normX, int normY, int dispW, int dispH) {
        long now = SystemClock.uptimeMillis();
        lastTouchNormX = normX;
        lastTouchNormY = normY;
        if (!pointerDown) {
            downTimeMs = now;
        }
        sendTouch(MotionEvent.ACTION_UP, now, normX, normY, dispW, dispH, 0.0f);
        pointerDown = false;
    }

    private void sendTouch(int action, long eventTime, int normX, int normY, int dispW, int dispH, float pressure) {
        if (action == MotionEvent.ACTION_UP && eventTime <= downTimeMs) {
            eventTime = downTimeMs + 1;
        }
        float x = (clamp(normX, 0, 65535) / 65535.0f) * Math.max(1, dispW - 1);
        float y = (clamp(normY, 0, 65535) / 65535.0f) * Math.max(1, dispH - 1);

        MotionEvent.PointerCoords c0 = fingerCoords1[0];
        c0.clear();
        c0.x = x;
        c0.y = y;
        c0.pressure = pressure;
        // Realistic finger contact footprint prevents BrightLineFalsingManager palm/accidental swipe rejection on Lockscreen
        float footprint = (pressure > 0.0f) ? 0.04f : 0.0f;
        float major = (pressure > 0.0f) ? 12.0f : 0.0f;
        c0.size = footprint;
        c0.touchMajor = major;
        c0.touchMinor = major;
        c0.toolMajor = major;
        c0.toolMinor = major;

        MotionEvent ev = MotionEvent.obtain(
                downTimeMs,
                eventTime,
                action,
                1,
                fingerProps1,
                fingerCoords1,
                0,
                0,
                1.0f,
                1.0f,
                0,
                0,
                InputDevice.SOURCE_TOUCHSCREEN,
                0
        );
        try {
            inject(ev);
        } finally {
            ev.recycle();
        }
    }

    public synchronized void scroll(int normX, int normY, int vDeltaMilli, int hDeltaMilli, int dispW, int dispH) {
        long now = SystemClock.uptimeMillis();
        float x = (clamp(normX, 0, 65535) / 65535.0f) * Math.max(1, dispW - 1);
        float y = (clamp(normY, 0, 65535) / 65535.0f) * Math.max(1, dispH - 1);

        MotionEvent.PointerCoords c0 = mouseCoords1[0];
        c0.clear();
        c0.x = x;
        c0.y = y;
        c0.setAxisValue(MotionEvent.AXIS_VSCROLL, vDeltaMilli / 1000.0f);
        c0.setAxisValue(MotionEvent.AXIS_HSCROLL, hDeltaMilli / 1000.0f);

        MotionEvent ev = MotionEvent.obtain(
                now,
                now,
                MotionEvent.ACTION_SCROLL,
                1,
                mouseProps1,
                mouseCoords1,
                0,
                0,
                1.0f,
                1.0f,
                0,
                0,
                InputDevice.SOURCE_MOUSE,
                0
        );
        try {
            inject(ev);
        } finally {
            ev.recycle();
        }
    }

    public void keyAction(int keyCode, int actionMode, int metaState) {
        long now = SystemClock.uptimeMillis();
        if (actionMode == 0 || actionMode == 2) {
            KeyEvent down = new KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0, metaState,
                    KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD);
            inject(down);
        }
        if (actionMode == 1 || actionMode == 2) {
            KeyEvent up = new KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0, metaState,
                    KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD);
            inject(up);
        }
    }

    public boolean isCommitClipboardBusy() {
        return commitClipboardBusy;
    }

    public void cancelPendingClipboardRestore() {
        synchronized (commitLock) {
            commitSeq.incrementAndGet();
            pendingRestoreClip = null;
            commitClipboardBusy = false;
        }
    }

    public void pasteText(String text) {
        if (text == null || text.isEmpty()) return;
        cancelPendingClipboardRestore();
        if (setClipboardText(text)) {
            try {
                Thread.sleep(30L);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            keyAction(KeyEvent.KEYCODE_PASTE, 2, 0);
            return;
        }
        // Fallback: synthesize key events for ASCII/basic chars
        KeyEvent[] events = keyCharacterMap.getEvents(text.toCharArray());
        if (events != null) {
            for (KeyEvent ev : events) {
                inject(ev);
            }
        }
    }

    public static boolean isPureAsciiPrintable(String text) {
        if (text == null || text.isEmpty()) return false;
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c < 32 || c > 126) {
                return false;
            }
        }
        return true;
    }

    public boolean typeAsciiKeys(String text) {
        if (text == null || text.isEmpty()) return false;
        KeyEvent[] events = keyCharacterMap.getEvents(text.toCharArray());
        if (events == null || events.length == 0) {
            return false;
        }
        for (int i = 0; i < events.length; i++) {
            KeyEvent ev = events[i];
            inject(new KeyEvent(
                    SystemClock.uptimeMillis(),
                    SystemClock.uptimeMillis(),
                    ev.getAction(),
                    ev.getKeyCode(),
                    ev.getRepeatCount(),
                    ev.getMetaState(),
                    KeyCharacterMap.VIRTUAL_KEYBOARD,
                    ev.getScanCode(),
                    0,
                    InputDevice.SOURCE_KEYBOARD
            ));
            if (events.length > 2 && ev.getAction() == KeyEvent.ACTION_UP && i + 1 < events.length) {
                try {
                    Thread.sleep(3L);
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }
        }
        return true;
    }

    public void typeSecretText(String raw) {
        if (raw == null || raw.isEmpty()) return;
        boolean submitEnter = false;
        String clean = raw;
        while (clean.endsWith("\n") || clean.endsWith("\r")) {
            if (clean.endsWith("\n")) submitEnter = true;
            clean = clean.substring(0, clean.length() - 1);
        }
        if (!clean.isEmpty()) {
            if (!isPureAsciiPrintable(clean) || !typeAsciiKeys(clean)) {
                commitUnicodeText(clean);
            }
        }
        if (submitEnter) {
            try {
                Thread.sleep(25L);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            keyAction(KeyEvent.KEYCODE_ENTER, 2, 0);
        }
    }

    public void commitUnicodeText(String text) {
        if (text == null || text.isEmpty()) return;
        if (isPureAsciiPrintable(text) && typeAsciiKeys(text)) {
            return;
        }
        final long mySeq;
        synchronized (commitLock) {
            mySeq = commitSeq.incrementAndGet();
            if (!commitClipboardBusy) {
                pendingRestoreClip = getClipboardText();
                commitClipboardBusy = true;
            }
        }

        if (!setClipboardText(text)) {
            synchronized (commitLock) {
                if (commitSeq.get() == mySeq) {
                    pendingRestoreClip = null;
                    commitClipboardBusy = false;
                }
            }
            KeyEvent[] events = keyCharacterMap.getEvents(text.toCharArray());
            if (events != null) {
                for (KeyEvent ev : events) {
                    inject(ev);
                }
            }
            return;
        }

        try {
            Thread.sleep(30L);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
        keyAction(KeyEvent.KEYCODE_PASTE, 2, 0);

        Thread restoreThread = new Thread(() -> {
            try {
                Thread.sleep(220L);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            String restoreVal = null;
            boolean shouldRestore = false;
            synchronized (commitLock) {
                if (commitSeq.get() == mySeq) {
                    restoreVal = pendingRestoreClip;
                    pendingRestoreClip = null;
                    commitClipboardBusy = false;
                    shouldRestore = true;
                }
            }
            if (shouldRestore) {
                try {
                    setClipboardText(restoreVal != null ? restoreVal : "");
                } catch (Throwable ignored) {}
            }
        }, "clip-restore");
        restoreThread.setDaemon(true);
        restoreThread.start();
    }

    public boolean setClipboardText(String text) {
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "clipboard");
            if (binder == null) return false;

            Class<?> stubClass = Class.forName("android.content.IClipboard$Stub");
            Object clipboard = stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
            if (clipboard == null) return false;

            ClipData clip = ClipData.newPlainText(null, text);
            for (Method m : clipboard.getClass().getMethods()) {
                if (!"setPrimaryClip".equals(m.getName())) continue;
                Class<?>[] params = m.getParameterTypes();
                if (params.length < 2 || params[0] != ClipData.class || params[1] != String.class) {
                    continue;
                }
                Object[] args = new Object[params.length];
                args[0] = clip;
                args[1] = "com.android.shell";
                for (int i = 2; i < params.length; i++) {
                    if (params[i] == int.class) {
                        args[i] = 0;
                    } else if (params[i] == String.class) {
                        args[i] = null;
                    }
                }
                m.invoke(clipboard, args);
                return true;
            }
        } catch (Throwable t) {
            System.err.println("setClipboardText error: " + t);
        }
        return false;
    }

    public String getClipboardText() {
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "clipboard");
            if (binder == null) return "";

            Class<?> stubClass = Class.forName("android.content.IClipboard$Stub");
            Object clipboard = stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
            if (clipboard == null) return "";

            for (Method m : clipboard.getClass().getMethods()) {
                if (!"getPrimaryClip".equals(m.getName())) continue;
                Class<?>[] params = m.getParameterTypes();
                if (params.length < 1 || params[0] != String.class) {
                    continue;
                }
                Object[] args = new Object[params.length];
                args[0] = "com.android.shell";
                for (int i = 1; i < params.length; i++) {
                    if (params[i] == int.class) {
                        args[i] = 0;
                    } else if (params[i] == String.class) {
                        args[i] = null;
                    }
                }
                Object clipObj = m.invoke(clipboard, args);
                if (clipObj instanceof ClipData) {
                    ClipData clip = (ClipData) clipObj;
                    if (clip.getItemCount() > 0) {
                        CharSequence cs = clip.getItemAt(0).getText();
                        return cs != null ? cs.toString() : "";
                    }
                }
                return "";
            }
        } catch (Throwable t) {
            System.err.println("getClipboardText error: " + t);
        }
        return "";
    }

    public synchronized void pinchDown(int nx0, int ny0, int nx1, int ny1, int dispW, int dispH) {
        long now = SystemClock.uptimeMillis();
        if (pointerDown) {
            sendTouch(MotionEvent.ACTION_CANCEL, now, lastTouchNormX, lastTouchNormY, dispW, dispH, 0.0f);
            pointerDown = false;
        }
        pinchDownTimeMs = now;
        pinchActive = true;

        float x0 = normToCoord(nx0, dispW);
        float y0 = normToCoord(ny0, dispH);
        float x1 = normToCoord(nx1, dispW);
        float y1 = normToCoord(ny1, dispH);

        sendMultiTouch(MotionEvent.ACTION_DOWN, now, 1, x0, y0, x1, y1, 1.0f);
        sendMultiTouch(MotionEvent.ACTION_POINTER_DOWN | (1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT), now, 2, x0, y0, x1, y1, 1.0f);
    }

    public synchronized void pinchMove(int nx0, int ny0, int nx1, int ny1, int dispW, int dispH) {
        if (!pinchActive) {
            pinchDown(nx0, ny0, nx1, ny1, dispW, dispH);
            return;
        }
        long now = SystemClock.uptimeMillis();
        float x0 = normToCoord(nx0, dispW);
        float y0 = normToCoord(ny0, dispH);
        float x1 = normToCoord(nx1, dispW);
        float y1 = normToCoord(ny1, dispH);
        sendMultiTouch(MotionEvent.ACTION_MOVE, now, 2, x0, y0, x1, y1, 1.0f);
    }

    public synchronized void pinchUp(int nx0, int ny0, int nx1, int ny1, int dispW, int dispH) {
        if (!pinchActive) return;
        long now = SystemClock.uptimeMillis();
        float x0 = normToCoord(nx0, dispW);
        float y0 = normToCoord(ny0, dispH);
        float x1 = normToCoord(nx1, dispW);
        float y1 = normToCoord(ny1, dispH);

        sendMultiTouch(MotionEvent.ACTION_POINTER_UP | (1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT), now, 2, x0, y0, x1, y1, 1.0f);
        sendMultiTouch(MotionEvent.ACTION_UP, now, 1, x0, y0, x1, y1, 0.0f);
        pinchActive = false;
    }

    private void sendMultiTouch(int action, long eventTime, int count, float x0, float y0, float x1, float y1, float pressure) {
        if (action == MotionEvent.ACTION_UP && eventTime <= pinchDownTimeMs) {
            eventTime = pinchDownTimeMs + 1;
        }
        final MotionEvent.PointerProperties[] props = (count == 1) ? fingerProps1 : multiProps2;
        final MotionEvent.PointerCoords[] coords = (count == 1) ? fingerCoords1 : multiCoords2;

        float footprint = (pressure > 0.0f) ? 0.04f : 0.0f;
        float major = (pressure > 0.0f) ? 12.0f : 0.0f;
        coords[0].clear();
        coords[0].x = x0;
        coords[0].y = y0;
        coords[0].pressure = pressure;
        coords[0].size = footprint;
        coords[0].touchMajor = major;
        coords[0].toolMajor = major;

        if (count > 1) {
            coords[1].clear();
            coords[1].x = x1;
            coords[1].y = y1;
            coords[1].pressure = pressure;
            coords[1].size = footprint;
            coords[1].touchMajor = major;
            coords[1].toolMajor = major;
        }

        MotionEvent ev = MotionEvent.obtain(
                pinchDownTimeMs,
                eventTime,
                action,
                count,
                props,
                coords,
                0,
                0,
                1.0f,
                1.0f,
                0,
                0,
                InputDevice.SOURCE_TOUCHSCREEN,
                0
        );
        try {
            inject(ev);
        } finally {
            ev.recycle();
        }
    }

    public synchronized void injectGamepadEvent(int kind, int keyCodeOrPacked, int p3) {
        long now = SystemClock.uptimeMillis();
        switch (kind) {
            case 0: { // btnDown
                gamepadBtnDownTimeMs = now;
                KeyEvent down = new KeyEvent(
                        now, now, KeyEvent.ACTION_DOWN, keyCodeOrPacked, 0, 0,
                        KeyCharacterMap.VIRTUAL_KEYBOARD, 0, p3, InputDevice.SOURCE_GAMEPAD
                );
                inject(down);
                break;
            }
            case 1: { // btnUp
                long downTime = (gamepadBtnDownTimeMs > 0L && gamepadBtnDownTimeMs <= now) ? gamepadBtnDownTimeMs : now;
                KeyEvent up = new KeyEvent(
                        downTime, now, KeyEvent.ACTION_UP, keyCodeOrPacked, 0, 0,
                        KeyCharacterMap.VIRTUAL_KEYBOARD, 0, p3, InputDevice.SOURCE_GAMEPAD
                );
                inject(up);
                break;
            }
            case 2: { // axes: p2 = (lx_i16 << 16) | (ly_i16 & 0xFFFF), p3 = (rx_i16 << 16) | (ry_i16 & 0xFFFF)
                int lxRaw = (short) ((keyCodeOrPacked >>> 16) & 0xFFFF);
                int lyRaw = (short) (keyCodeOrPacked & 0xFFFF);
                int rxRaw = (short) ((p3 >>> 16) & 0xFFFF);
                int ryRaw = (short) (p3 & 0xFFFF);
                gpLx = clampFloat(lxRaw / 32767.0f, -1.0f, 1.0f);
                gpLy = clampFloat(lyRaw / 32767.0f, -1.0f, 1.0f);
                gpRx = clampFloat(rxRaw / 32767.0f, -1.0f, 1.0f);
                gpRy = clampFloat(ryRaw / 32767.0f, -1.0f, 1.0f);
                emitGamepadJoystickMotion(now);
                break;
            }
            case 3: { // triggers & hat: p2 = (lt_u16 << 16) | rt_u16, p3 = (hat_x_i8 & 0xFF) | ((hat_y_i8 & 0xFF) << 8)
                int ltRaw = (keyCodeOrPacked >>> 16) & 0xFFFF;
                int rtRaw = keyCodeOrPacked & 0xFFFF;
                int hatXRaw = (byte) (p3 & 0xFF);
                int hatYRaw = (byte) ((p3 >>> 8) & 0xFF);
                gpLt = clampFloat(ltRaw / 65535.0f, 0.0f, 1.0f);
                gpRt = clampFloat(rtRaw / 65535.0f, 0.0f, 1.0f);
                gpHatX = decodeHatAxis(hatXRaw);
                gpHatY = decodeHatAxis(hatYRaw);
                emitGamepadJoystickMotion(now);
                break;
            }
            default:
                break;
        }
    }

    private void emitGamepadJoystickMotion(long now) {
        MotionEvent.PointerCoords c = gamepadCoords1[0];
        c.clear();
        c.setAxisValue(MotionEvent.AXIS_X, gpLx);
        c.setAxisValue(MotionEvent.AXIS_Y, gpLy);
        c.setAxisValue(MotionEvent.AXIS_Z, gpRx);
        c.setAxisValue(MotionEvent.AXIS_RZ, gpRy);
        c.setAxisValue(MotionEvent.AXIS_LTRIGGER, gpLt);
        c.setAxisValue(MotionEvent.AXIS_RTRIGGER, gpRt);
        c.setAxisValue(MotionEvent.AXIS_BRAKE, gpLt);
        c.setAxisValue(MotionEvent.AXIS_GAS, gpRt);
        c.setAxisValue(MotionEvent.AXIS_HAT_X, gpHatX);
        c.setAxisValue(MotionEvent.AXIS_HAT_Y, gpHatY);

        MotionEvent ev = MotionEvent.obtain(
                now,
                now,
                MotionEvent.ACTION_MOVE,
                1,
                gamepadProps1,
                gamepadCoords1,
                0,
                0,
                1.0f,
                1.0f,
                0,
                0,
                InputDevice.SOURCE_JOYSTICK,
                0
        );
        try {
            inject(ev);
        } finally {
            ev.recycle();
        }
    }

    private static float decodeHatAxis(int raw) {
        if (raw == 0) return 0.0f;
        if (raw == 1 || raw == -1) return (float) raw;
        return clampFloat(raw / 127.0f, -1.0f, 1.0f);
    }

    private static float clampFloat(float v, float min, float max) {
        return Math.max(min, Math.min(max, v));
    }

    private static float normToCoord(int norm, int dim) {
        return (clamp(norm, 0, 65535) / 65535.0f) * Math.max(1, dim - 1);
    }

    private static int clamp(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }
}
