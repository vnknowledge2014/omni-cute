package local.mike.udpmirror;

import android.graphics.Rect;
import android.os.IBinder;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Surface;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

public final class SurfaceControlCompat {
    public static final int POWER_MODE_OFF = 0;
    public static final int POWER_MODE_NORMAL = 2;

    public static final class DisplayInfoData {
        public final int width;
        public final int height;
        public final int rotation;
        public final int layerStack;

        public DisplayInfoData(int width, int height, int rotation, int layerStack) {
            this.width = width;
            this.height = height;
            this.rotation = rotation;
            this.layerStack = layerStack;
        }
    }

    private static Class<?> scClass;
    private static Method openTransactionMethod;
    private static Method closeTransactionMethod;
    private static Method createDisplayMethod;
    private static Method destroyDisplayMethod;
    private static Method setDisplaySurfaceMethod;
    private static Method setDisplayProjectionMethod;
    private static Method setDisplayLayerStackMethod;
    private static Method setDisplayPowerModeMethod;
    private static Method getInternalDisplayTokenMethod;
    private static Method getPhysicalDisplayIdsMethod;
    private static Method getPhysicalDisplayTokenMethod;
    private static Method getBuiltInDisplayMethod;

    private static Object displayManagerGlobal;
    private static Method getDisplayInfoMethod;

    static {
        try {
            scClass = Class.forName("android.view.SurfaceControl");
            openTransactionMethod = scClass.getMethod("openTransaction");
            closeTransactionMethod = scClass.getMethod("closeTransaction");
            createDisplayMethod = scClass.getMethod("createDisplay", String.class, boolean.class);
            destroyDisplayMethod = scClass.getMethod("destroyDisplay", IBinder.class);
            setDisplaySurfaceMethod = scClass.getMethod("setDisplaySurface", IBinder.class, Surface.class);
            setDisplayProjectionMethod = scClass.getMethod("setDisplayProjection", IBinder.class, int.class, Rect.class, Rect.class);
            setDisplayLayerStackMethod = scClass.getMethod("setDisplayLayerStack", IBinder.class, int.class);
            setDisplayPowerModeMethod = scClass.getMethod("setDisplayPowerMode", IBinder.class, int.class);

            try {
                getInternalDisplayTokenMethod = scClass.getMethod("getInternalDisplayToken");
            } catch (NoSuchMethodException ignored) {}
            try {
                getPhysicalDisplayIdsMethod = scClass.getMethod("getPhysicalDisplayIds");
                getPhysicalDisplayTokenMethod = scClass.getMethod("getPhysicalDisplayToken", long.class);
            } catch (NoSuchMethodException ignored) {}
            try {
                getBuiltInDisplayMethod = scClass.getMethod("getBuiltInDisplay", int.class);
            } catch (NoSuchMethodException ignored) {}

            Class<?> dmgClass = Class.forName("android.hardware.display.DisplayManagerGlobal");
            displayManagerGlobal = dmgClass.getMethod("getInstance").invoke(null);
            getDisplayInfoMethod = dmgClass.getMethod("getDisplayInfo", int.class);
        } catch (Throwable t) {
            throw new RuntimeException("Failed to initialize SurfaceControlCompat", t);
        }
    }

    private SurfaceControlCompat() {}

    @SuppressWarnings("deprecation")
    public static void ensureMainLooper() {
        if (Looper.getMainLooper() == null) {
            Looper.prepareMainLooper();
        }
    }

    public static DisplayInfoData getDisplayInfo() {
        try {
            Object info = getDisplayInfoMethod.invoke(displayManagerGlobal, 0);
            if (info == null) {
                return new DisplayInfoData(1440, 2960, 0, 0);
            }
            Class<?> cls = info.getClass();
            int w = getIntField(cls, info, "logicalWidth", 1440);
            int h = getIntField(cls, info, "logicalHeight", 2960);
            int rot = getIntField(cls, info, "rotation", 0);
            int stack = getIntField(cls, info, "layerStack", 0);
            return new DisplayInfoData(w, h, rot, stack);
        } catch (Throwable t) {
            throw new RuntimeException("Failed to read DisplayInfo", t);
        }
    }

    private static int getIntField(Class<?> cls, Object obj, String name, int fallback) {
        try {
            Field f = cls.getDeclaredField(name);
            f.setAccessible(true);
            return f.getInt(obj);
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    public static IBinder getMainDisplayToken() {
        try {
            if (getInternalDisplayTokenMethod != null) {
                IBinder token = (IBinder) getInternalDisplayTokenMethod.invoke(null);
                if (token != null) return token;
            }
            if (getPhysicalDisplayIdsMethod != null && getPhysicalDisplayTokenMethod != null) {
                long[] ids = (long[]) getPhysicalDisplayIdsMethod.invoke(null);
                if (ids != null && ids.length > 0) {
                    IBinder token = (IBinder) getPhysicalDisplayTokenMethod.invoke(null, ids[0]);
                    if (token != null) return token;
                }
            }
            if (getBuiltInDisplayMethod != null) {
                return (IBinder) getBuiltInDisplayMethod.invoke(null, 0);
            }
        } catch (Throwable t) {
            System.err.println("getMainDisplayToken error: " + t);
        }
        return null;
    }

    public static boolean setDisplayPowerMode(int mode) {
        try {
            IBinder token = getMainDisplayToken();
            if (token == null) return false;
            setDisplayPowerModeMethod.invoke(null, token, mode);
            return true;
        } catch (Throwable t) {
            System.err.println("setDisplayPowerMode error: " + t);
            return false;
        }
    }

    public static IBinder createVirtualDisplay(String name, Surface surface, Rect srcRect, Rect dstRect, int layerStack) {
        try {
            IBinder display = null;
            try {
                display = (IBinder) createDisplayMethod.invoke(null, name, true);
            } catch (Throwable ignored) {}
            if (display == null) {
                display = (IBinder) createDisplayMethod.invoke(null, name, false);
            }
            openTransactionMethod.invoke(null);
            try {
                setDisplaySurfaceMethod.invoke(null, display, surface);
                setDisplayProjectionMethod.invoke(null, display, 0, srcRect, dstRect);
                setDisplayLayerStackMethod.invoke(null, display, layerStack);
            } finally {
                closeTransactionMethod.invoke(null);
            }
            return display;
        } catch (Throwable t) {
            throw new RuntimeException("createVirtualDisplay failed", t);
        }
    }

    public static void updateVirtualDisplay(IBinder display, Surface surface, Rect srcRect, Rect dstRect, int layerStack) {
        if (display == null) return;
        try {
            openTransactionMethod.invoke(null);
            try {
                if (surface != null) {
                    setDisplaySurfaceMethod.invoke(null, display, surface);
                }
                setDisplayProjectionMethod.invoke(null, display, 0, srcRect, dstRect);
                setDisplayLayerStackMethod.invoke(null, display, layerStack);
            } finally {
                closeTransactionMethod.invoke(null);
            }
        } catch (Throwable t) {
            System.err.println("updateVirtualDisplay error: " + t);
        }
    }

    public static void destroyVirtualDisplay(IBinder display) {
        if (display == null) return;
        try {
            destroyDisplayMethod.invoke(null, display);
        } catch (Throwable ignored) {}
    }

    private static Object getWindowManagerInterface() {
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "window");
            if (binder == null) return null;
            Class<?> stubClass = Class.forName("android.view.IWindowManager$Stub");
            return stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static void execQuiet(String... cmd) {
        try {
            Process p = new ProcessBuilder(cmd).redirectErrorStream(true).start();
            p.waitFor();
        } catch (Throwable ignored) {}
    }

    public static void setVmDisplay(int rawW, int rawH, int rawDpi) {
        int w = Math.max(480, Math.min(2560, rawW & ~1));
        int h = Math.max(480, Math.min(2560, rawH & ~1));
        int dpi = Math.max(240, Math.min(640, rawDpi));

        Object wm = getWindowManagerInterface();
        boolean sizedViaBinder = false;
        boolean densityViaBinder = false;

        if (wm != null) {
            try {
                wm.getClass().getMethod("freezeDisplayRotation", int.class, int.class).invoke(wm, 0, 0);
            } catch (NoSuchMethodException ignored) {
                try {
                    wm.getClass().getMethod("freezeRotation", int.class).invoke(wm, 0);
                } catch (Throwable ignored2) {}
            } catch (Throwable ignored) {}

            try {
                wm.getClass().getMethod("setForcedDisplaySize", int.class, int.class, int.class).invoke(wm, 0, w, h);
                sizedViaBinder = true;
            } catch (Throwable ignored) {}

            try {
                wm.getClass().getMethod("setForcedDisplayDensityForUser", int.class, int.class, int.class).invoke(wm, 0, dpi, -2);
                densityViaBinder = true;
            } catch (Throwable ignored) {}
        }

        if (!sizedViaBinder) {
            execQuiet("wm", "size", w + "x" + h);
        }
        if (!densityViaBinder) {
            execQuiet("wm", "density", String.valueOf(dpi));
        }
        execQuiet("cmd", "overlay", "enable", "com.android.internal.display.cutout.emulation.noCutout");
        for (int i = 0; i < 10; i++) {
            try {
                Thread.sleep(40L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            try {
                DisplayInfoData info = getDisplayInfo();
                if (info.width == w && info.height == h) {
                    break;
                }
            } catch (Throwable ignored) {}
        }
    }

    public static void resetVmDisplay() {
        Object wm = getWindowManagerInterface();
        boolean clearedSize = false;
        boolean clearedDensity = false;
        boolean thawedRot = false;

        if (wm != null) {
            try {
                wm.getClass().getMethod("clearForcedDisplaySize", int.class).invoke(wm, 0);
                clearedSize = true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("clearForcedDisplayDensityForUser", int.class, int.class).invoke(wm, 0, -2);
                clearedDensity = true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("thawDisplayRotation", int.class).invoke(wm, 0);
                thawedRot = true;
            } catch (NoSuchMethodException ignored) {
                try {
                    wm.getClass().getMethod("thawRotation").invoke(wm);
                    thawedRot = true;
                } catch (Throwable ignored2) {}
            } catch (Throwable ignored) {}
        }

        if (!clearedSize) execQuiet("wm", "size", "reset");
        if (!clearedDensity) execQuiet("wm", "density", "reset");
        if (!thawedRot) execQuiet("wm", "user-rotation", "free");
        execQuiet("cmd", "overlay", "disable", "com.android.internal.display.cutout.emulation.noCutout");
    }

    public static boolean toggleRotation(int currentRot) {
        try {
            Object wm = getWindowManagerInterface();
            if (wm == null) return false;

            int nextRot = (currentRot == 0) ? 1 : 0;
            try {
                Method m = wm.getClass().getMethod("freezeDisplayRotation", int.class, int.class);
                m.invoke(wm, 0, nextRot);
                return true;
            } catch (NoSuchMethodException ignored) {
                Method m = wm.getClass().getMethod("freezeRotation", int.class);
                m.invoke(wm, nextRot);
                return true;
            }
        } catch (Throwable t) {
            System.err.println("toggleRotation error: " + t);
            return false;
        }
    }

    public static void pokeUserActivity() {
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "power");
            if (binder == null) return;

            Class<?> stubClass = Class.forName("android.os.IPowerManager$Stub");
            Object pm = stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
            if (pm == null) return;

            long now = SystemClock.uptimeMillis();
            try {
                Method m = pm.getClass().getMethod("userActivity", int.class, long.class, int.class, int.class);
                m.invoke(pm, 0, now, 0, 0);
            } catch (NoSuchMethodException ignored) {
                Method m = pm.getClass().getMethod("userActivity", long.class, int.class, int.class);
                m.invoke(pm, now, 0, 0);
            }
        } catch (Throwable ignored) {}
    }
}
