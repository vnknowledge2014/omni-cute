package local.mike.udpmirror;

import android.content.Context;
import android.graphics.Rect;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.hardware.display.VirtualDisplayConfig;
import android.os.Build;
import android.os.IBinder;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Display;
import android.view.Surface;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

public final class SurfaceControlCompat {
    public static final int POWER_MODE_OFF = 0;
    public static final int POWER_MODE_NORMAL = 2;

    public static final int ORIENT_FOLLOW_SOURCE = 0;
    public static final int ORIENT_INDEPENDENT_REMOTE = 1;
    public static final int ORIENT_FORCE_PORTRAIT = 2;
    public static final int ORIENT_FORCE_LANDSCAPE = 3;
    public static final int ORIENT_FORCE_REVERSE_PORTRAIT = 4;
    public static final int ORIENT_FORCE_REVERSE_LANDSCAPE = 5;

    private static volatile boolean orientCaptured = false;
    private static volatile int origAccelRotation = 1;
    private static volatile int origUserRotation = 0;
    private static volatile int origPhysW = 0;
    private static volatile int origPhysH = 0;
    private static volatile int origPhysDpi = 0;
    private static volatile boolean orientModified = false;
    private static volatile boolean forceIgnoreAppApplied = false;
    private static volatile int activeOrientMode = ORIENT_FOLLOW_SOURCE;
    private static volatile boolean activeForceIgnoreApp = false;
    private static volatile boolean userVmActive = false;
    private static volatile int userVmW = 0;
    private static volatile int userVmH = 0;
    private static volatile int userVmDpi = 420;
    private static volatile boolean orientVmOverrideActive = false;
    private static volatile boolean displaySizeModified = false;
    private static volatile Runnable displayGeometryChangedCallback = null;
    private static volatile boolean lastPowerModeOff = false;
    private static volatile boolean virtualDisplaySecure = false;
    private static final ExecutorService orientExec = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "orient-exec");
        t.setDaemon(true);
        return t;
    });

    public static void setDisplayGeometryChangedCallback(Runnable cb) {
        displayGeometryChangedCallback = cb;
    }

    public static boolean hasModifiedDisplayState() {
        return orientModified
                || orientVmOverrideActive
                || userVmActive
                || forceIgnoreAppApplied
                || displaySizeModified;
    }

    public static final class DisplayInfoData {
        public final int width;
        public final int height;
        public final int rotation;
        public final int layerStack;
        public final int densityDpi;
        public final int state;

        public DisplayInfoData(int width, int height, int rotation, int layerStack) {
            this(width, height, rotation, layerStack, 320, Display.STATE_ON);
        }

        public DisplayInfoData(int width, int height, int rotation, int layerStack, int densityDpi, int state) {
            this.width = width;
            this.height = height;
            this.rotation = rotation;
            this.layerStack = layerStack;
            this.densityDpi = densityDpi;
            this.state = state;
        }
    }

    public static final class VirtualDisplayHandle {
        final IBinder scToken;
        final VirtualDisplay virtualDisplay;

        VirtualDisplayHandle(IBinder scToken, VirtualDisplay virtualDisplay) {
            this.scToken = scToken;
            this.virtualDisplay = virtualDisplay;
        }

        public int getDisplayId() {
            if (virtualDisplay != null) {
                Display d = virtualDisplay.getDisplay();
                if (d != null) {
                    return d.getDisplayId();
                }
            }
            return 0;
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

    private static Method dcGetPhysicalDisplayIdsMethod;
    private static Method dcGetPhysicalDisplayTokenMethod;
    private static Method dcSetDisplayPowerModeMethod;
    private static volatile boolean displayControlProbed = false;

    private static Class<?> dmgClass;
    private static Object displayManagerGlobal;
    private static Method getDisplayInfoMethod;

    static {
        try {
            scClass = Class.forName("android.view.SurfaceControl");
        } catch (Throwable ignored) {}

        if (scClass != null) {
            openTransactionMethod = findMethod(scClass, "openTransaction");
            closeTransactionMethod = findMethod(scClass, "closeTransaction");
            createDisplayMethod = findMethod(scClass, "createDisplay", String.class, boolean.class);
            destroyDisplayMethod = findMethod(scClass, "destroyDisplay", IBinder.class);
            setDisplaySurfaceMethod = findMethod(scClass, "setDisplaySurface", IBinder.class, Surface.class);
            setDisplayProjectionMethod = findMethod(scClass, "setDisplayProjection", IBinder.class, int.class, Rect.class, Rect.class);
            setDisplayLayerStackMethod = findMethod(scClass, "setDisplayLayerStack", IBinder.class, int.class);
            setDisplayPowerModeMethod = findMethod(scClass, "setDisplayPowerMode", IBinder.class, int.class);
            getInternalDisplayTokenMethod = findMethod(scClass, "getInternalDisplayToken");
            getPhysicalDisplayIdsMethod = findMethod(scClass, "getPhysicalDisplayIds");
            getPhysicalDisplayTokenMethod = findMethod(scClass, "getPhysicalDisplayToken", long.class);
            getBuiltInDisplayMethod = findMethod(scClass, "getBuiltInDisplay", int.class);
        }

        try {
            dmgClass = Class.forName("android.hardware.display.DisplayManagerGlobal");
            displayManagerGlobal = dmgClass.getMethod("getInstance").invoke(null);
            getDisplayInfoMethod = dmgClass.getMethod("getDisplayInfo", int.class);
        } catch (Throwable ignored) {}
    }

    private SurfaceControlCompat() {}

    private static Method findMethod(Class<?> cls, String name, Class<?>... params) {
        try {
            return cls.getMethod(name, params);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static synchronized void ensureDisplayControlLoaded() {
        if (displayControlProbed) return;
        displayControlProbed = true;
        Class<?> dcClass = null;
        try {
            dcClass = Class.forName("com.android.server.display.DisplayControl");
        } catch (Throwable ignored) {}

        if (dcClass == null) {
            try {
                String sysClasspath = System.getenv("SYSTEMSERVERCLASSPATH");
                String jarPath = "/system/framework/services.jar";
                if (sysClasspath != null && !sysClasspath.isEmpty()) {
                    for (String entry : sysClasspath.split(":")) {
                        if (entry.endsWith("services.jar")) {
                            jarPath = entry;
                            break;
                        }
                    }
                }
                ClassLoader cl = null;
                try {
                    Class<?> clfClass = Class.forName("com.android.internal.os.ClassLoaderFactory");
                    Method createCl = clfClass.getDeclaredMethod(
                            "createClassLoader",
                            String.class, String.class, String.class,
                            ClassLoader.class, int.class, boolean.class, String.class
                    );
                    cl = (ClassLoader) createCl.invoke(
                            null, jarPath, null, null,
                            ClassLoader.getSystemClassLoader(), 0, true, null
                    );
                } catch (Throwable ignored) {}

                if (cl == null) {
                    cl = new dalvik.system.PathClassLoader(jarPath, ClassLoader.getSystemClassLoader());
                }
                dcClass = cl.loadClass("com.android.server.display.DisplayControl");
                try {
                    Method loadLib0 = Runtime.class.getDeclaredMethod("loadLibrary0", Class.class, String.class);
                    loadLib0.setAccessible(true);
                    loadLib0.invoke(Runtime.getRuntime(), dcClass, "android_servers");
                } catch (Throwable t) {
                    try {
                        System.loadLibrary("android_servers");
                    } catch (Throwable ignored2) {}
                }
            } catch (Throwable ignored) {}
        }

        if (dcClass != null) {
            dcGetPhysicalDisplayIdsMethod = findMethod(dcClass, "getPhysicalDisplayIds");
            dcGetPhysicalDisplayTokenMethod = findMethod(dcClass, "getPhysicalDisplayToken", long.class);
            dcSetDisplayPowerModeMethod = findMethod(dcClass, "setDisplayPowerMode", IBinder.class, int.class);
        }
    }

    @SuppressWarnings("deprecation")
    public static void ensureMainLooper() {
        if (Looper.getMainLooper() == null) {
            Looper.prepareMainLooper();
        }
    }

    public static DisplayInfoData getDisplayInfo() {
        return getDisplayInfo(0);
    }

    public static DisplayInfoData getDisplayInfo(int displayId) {
        try {
            if (displayManagerGlobal != null && getDisplayInfoMethod != null) {
                Object info = getDisplayInfoMethod.invoke(displayManagerGlobal, displayId);
                if (info != null) {
                    Class<?> cls = info.getClass();
                    int w = getIntField(cls, info, "logicalWidth", 1440);
                    int h = getIntField(cls, info, "logicalHeight", 2960);
                    int rot = getIntField(cls, info, "rotation", 0);
                    int stack = getIntField(cls, info, "layerStack", 0);
                    int dpi = getIntField(cls, info, "logicalDensityDpi", 320);
                    int state = getIntField(cls, info, "state", Display.STATE_ON);
                    return new DisplayInfoData(w, h, rot, stack, dpi, state);
                }
            }
        } catch (Throwable t) {
            System.err.println("getDisplayInfo(" + displayId + ") warning: " + t);
        }
        return new DisplayInfoData(1440, 2960, 0, 0, 320, Display.STATE_ON);
    }

    private static int getDisplayDensityDpi() {
        DisplayInfoData info = getDisplayInfo();
        return info.densityDpi > 0 ? info.densityDpi : 320;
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

    public static boolean isLastPowerModeOff() {
        return lastPowerModeOff;
    }

    public static boolean isVirtualDisplaySecure() {
        return virtualDisplaySecure;
    }

    public static boolean isInteractive() {
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null) {
                android.os.PowerManager pm = (android.os.PowerManager) fc.getSystemService(Context.POWER_SERVICE);
                if (pm != null) {
                    return pm.isInteractive();
                }
            }
        } catch (Throwable ignored) {}
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "power");
            if (binder != null) {
                Class<?> stubClass = Class.forName("android.os.IPowerManager$Stub");
                Object ipm = stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
                if (ipm != null) {
                    Object res = ipm.getClass().getMethod("isInteractive").invoke(ipm);
                    if (res instanceof Boolean) {
                        return (Boolean) res;
                    }
                }
            }
        } catch (Throwable ignored) {}
        return true;
    }

    public static boolean isKeyguardLocked() {
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null) {
                android.app.KeyguardManager km = (android.app.KeyguardManager) fc.getSystemService(Context.KEYGUARD_SERVICE);
                if (km != null) {
                    return km.isKeyguardLocked();
                }
            }
        } catch (Throwable ignored) {}
        try {
            Object wm = getWindowManagerInterface();
            if (wm != null) {
                Object res = wm.getClass().getMethod("isKeyguardLocked").invoke(wm);
                if (res instanceof Boolean) {
                    return (Boolean) res;
                }
            }
        } catch (Throwable ignored) {}
        return false;
    }

    public static boolean wakeDeviceAndPreservePanel(boolean keepPanelOff, InputInjector fallbackKeyInjector) {
        if (isInteractive()) {
            return false;
        }
        boolean woke = false;
        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            IBinder binder = (IBinder) smClass.getMethod("getService", String.class).invoke(null, "power");
            if (binder != null) {
                Class<?> stubClass = Class.forName("android.os.IPowerManager$Stub");
                Object ipm = stubClass.getMethod("asInterface", IBinder.class).invoke(null, binder);
                if (ipm != null) {
                    long now = SystemClock.uptimeMillis();
                    for (Method m : ipm.getClass().getMethods()) {
                        if (!"wakeUp".equals(m.getName())) continue;
                        Class<?>[] p = m.getParameterTypes();
                        try {
                            if (p.length == 4 && p[0] == long.class && p[1] == int.class && p[2] == String.class && p[3] == String.class) {
                                m.invoke(ipm, now, 2, "omni-cute", FakeContext.PACKAGE_NAME);
                                woke = true;
                                break;
                            } else if (p.length == 3 && p[0] == long.class && p[1] == String.class && p[2] == String.class) {
                                m.invoke(ipm, now, "omni-cute", FakeContext.PACKAGE_NAME);
                                woke = true;
                                break;
                            } else if (p.length == 5 && p[0] == long.class && p[1] == int.class && p[2] == String.class && p[3] == String.class) {
                                m.invoke(ipm, now, 2, "omni-cute", FakeContext.PACKAGE_NAME, 0);
                                woke = true;
                                break;
                            }
                        } catch (Throwable ignored) {}
                    }
                }
            }
        } catch (Throwable ignored) {}
        if (!woke && fallbackKeyInjector != null) {
            try {
                fallbackKeyInjector.keyAction(224 /* KEYCODE_WAKEUP */, 2, 0);
                woke = true;
            } catch (Throwable ignored) {}
        }
        if (woke) {
            try {
                Thread.sleep(45L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            if (keepPanelOff) {
                setDisplayPowerMode(POWER_MODE_OFF);
            }
        }
        return woke;
    }

    public static void dismissKeyguardAsync() {
        Thread t = new Thread(() -> {
            try {
                Object wm = getWindowManagerInterface();
                if (wm != null) {
                    for (Method m : wm.getClass().getMethods()) {
                        if (!"dismissKeyguard".equals(m.getName())) continue;
                        Class<?>[] p = m.getParameterTypes();
                        Object[] args = new Object[p.length];
                        m.invoke(wm, args);
                        return;
                    }
                }
            } catch (Throwable ignored) {}
            execQuiet("wm", "dismiss-keyguard");
        }, "dismiss-kg");
        t.setDaemon(true);
        t.start();
    }

    public static boolean detectVisibleSecureWindow() {
        Process p = null;
        try {
            p = new ProcessBuilder("dumpsys", "window", "windows").redirectErrorStream(true).start();
            try (BufferedReader br = new BufferedReader(
                    new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8), 4096)) {
                String line;
                String winName = "";
                boolean hasSecureFlag = false;
                boolean onScreen = false;
                boolean visible = false;
                boolean surfaceReady = false;
                while ((line = br.readLine()) != null) {
                    if (line.startsWith("  Window #")) {
                        if (isRelevantSecureWindow(winName, hasSecureFlag, onScreen, visible, surfaceReady)) {
                            return true;
                        }
                        winName = line;
                        hasSecureFlag = false;
                        onScreen = false;
                        visible = false;
                        surfaceReady = false;
                        continue;
                    }
                    String trimmed = line.trim();
                    if (trimmed.contains("fl=") && hasSecureFlagToken(trimmed)) {
                        hasSecureFlag = true;
                    } else if (trimmed.contains("isOnScreen=true")) {
                        onScreen = true;
                    } else if (trimmed.contains("isVisible=true")) {
                        visible = true;
                    } else if (trimmed.contains("mHasSurface=true")) {
                        surfaceReady = true;
                    }
                }
                if (isRelevantSecureWindow(winName, hasSecureFlag, onScreen, visible, surfaceReady)) {
                    return true;
                }
            }
        } catch (Throwable ignored) {
        } finally {
            if (p != null) {
                try { p.destroy(); } catch (Throwable ignored) {}
            }
        }
        return false;
    }

    private static boolean isRelevantSecureWindow(
            String winName, boolean hasSecureFlag, boolean onScreen, boolean visible, boolean surfaceReady) {
        if (!hasSecureFlag || !(onScreen && (visible || surfaceReady))) {
            return false;
        }
        if (winName == null || winName.isEmpty()) {
            return false;
        }
        return !winName.contains("ScreenDecorOverlay")
                && !winName.contains("NavigationBar")
                && !winName.contains("StatusBar");
    }

    private static boolean hasSecureFlagToken(String line) {
        int start = line.indexOf("fl=");
        if (start < 0) return false;
        int len = line.length();
        int i = start + 3;
        while (i < len) {
            while (i < len && Character.isWhitespace(line.charAt(i))) i++;
            int s = i;
            while (i < len && !Character.isWhitespace(line.charAt(i))) i++;
            if (i > s) {
                String tok = line.substring(s, i);
                if ("SECURE".equals(tok) || "FLAG_SECURE".equals(tok) || tok.contains("FLAG_SECURE")) {
                    return true;
                }
                if (tok.startsWith("0x") || tok.startsWith("0X")) {
                    try {
                        long v = Long.parseLong(tok.substring(2), 16);
                        if ((v & 0x2000L) != 0L) {
                            return true;
                        }
                    } catch (Throwable ignored) {}
                }
                if (tok.endsWith("}")) {
                    break;
                }
            }
        }
        return false;
    }

    public static boolean isScreenOn() {
        if (lastPowerModeOff) {
            return false;
        }
        try {
            if (displayManagerGlobal != null && getDisplayInfoMethod != null) {
                Object info = getDisplayInfoMethod.invoke(displayManagerGlobal, 0);
                if (info != null) {
                    int state = getIntField(info.getClass(), info, "state", -1);
                    if (state == Display.STATE_OFF
                            || state == Display.STATE_DOZE
                            || state == Display.STATE_DOZE_SUSPEND) {
                        return false;
                    }
                    if (state == Display.STATE_ON
                            || state == Display.STATE_ON_SUSPEND
                            || state == Display.STATE_VR) {
                        return true;
                    }
                }
            }
        } catch (Throwable ignored) {}
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null) {
                android.os.PowerManager pm = (android.os.PowerManager) fc.getSystemService(Context.POWER_SERVICE);
                if (pm != null) {
                    return pm.isInteractive();
                }
            }
        } catch (Throwable ignored) {}
        return true;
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
            ensureDisplayControlLoaded();
            if (dcGetPhysicalDisplayIdsMethod != null && dcGetPhysicalDisplayTokenMethod != null) {
                long[] ids = (long[]) dcGetPhysicalDisplayIdsMethod.invoke(null);
                if (ids != null && ids.length > 0) {
                    IBinder token = (IBinder) dcGetPhysicalDisplayTokenMethod.invoke(null, ids[0]);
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
            if (setDisplayPowerModeMethod != null) {
                setDisplayPowerModeMethod.invoke(null, token, mode);
                lastPowerModeOff = (mode == POWER_MODE_OFF);
                return true;
            }
            ensureDisplayControlLoaded();
            if (dcSetDisplayPowerModeMethod != null) {
                dcSetDisplayPowerModeMethod.invoke(null, token, mode);
                lastPowerModeOff = (mode == POWER_MODE_OFF);
                return true;
            }
            return false;
        } catch (Throwable t) {
            System.err.println("setDisplayPowerMode error: " + t);
            return false;
        }
    }

    private static boolean hasSurfaceControlDisplayApi() {
        return createDisplayMethod != null
                && openTransactionMethod != null
                && closeTransactionMethod != null
                && setDisplaySurfaceMethod != null
                && setDisplayProjectionMethod != null
                && setDisplayLayerStackMethod != null;
    }

    private static VirtualDisplayHandle tryCreateViaSurfaceControl(
            String name, Surface surface, Rect srcRect, Rect dstRect, int layerStack) {
        if (!hasSurfaceControlDisplayApi()) return null;
        try {
            IBinder display = null;
            boolean secCreated = false;
            try {
                display = (IBinder) createDisplayMethod.invoke(null, name, true);
                if (display != null) {
                    secCreated = true;
                }
            } catch (Throwable ignored) {}
            if (display == null) {
                display = (IBinder) createDisplayMethod.invoke(null, name, false);
                secCreated = false;
            }
            if (display == null) return null;

            openTransactionMethod.invoke(null);
            try {
                setDisplaySurfaceMethod.invoke(null, display, surface);
                setDisplayProjectionMethod.invoke(null, display, 0, srcRect, dstRect);
                setDisplayLayerStackMethod.invoke(null, display, layerStack);
            } finally {
                closeTransactionMethod.invoke(null);
            }
            virtualDisplaySecure = secCreated && (android.os.Process.myUid() == 0 || Build.VERSION.SDK_INT <= 30);
            return new VirtualDisplayHandle(display, null);
        } catch (Throwable t) {
            System.err.println("SurfaceControl.createDisplay fallback needed: " + t);
            return null;
        }
    }

    private static VirtualDisplayHandle tryCreateViaDisplayManager(
            String name, Surface surface, Rect dstRect) {
        int width = Math.max(16, dstRect != null ? dstRect.width() : 720);
        int height = Math.max(16, dstRect != null ? dstRect.height() : 1280);
        int dpi = Math.max(120, getDisplayDensityDpi());
        int[] flagCandidates = new int[]{
                DisplayManager.VIRTUAL_DISPLAY_FLAG_SECURE | DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC | DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC | DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
        };

        FakeContext ctx = FakeContext.get();

        // 1. DisplayManagerGlobal.createVirtualDisplay reflection (Android 14/15/16)
        if (dmgClass != null && displayManagerGlobal != null) {
            for (int flags : flagCandidates) {
                try {
                    VirtualDisplayConfig.Builder b = new VirtualDisplayConfig.Builder(name, width, height, dpi)
                            .setFlags(flags)
                            .setSurface(surface);
                    try {
                        Method setMirror = b.getClass().getMethod("setDisplayIdToMirror", int.class);
                        setMirror.invoke(b, 0);
                    } catch (Throwable ignored) {}
                    VirtualDisplayConfig cfg = b.build();

                    VirtualDisplay vd = invokeDmgCreateVirtualDisplay(ctx, cfg);
                    if (vd != null) {
                        virtualDisplaySecure = ((flags & DisplayManager.VIRTUAL_DISPLAY_FLAG_SECURE) != 0)
                                && (android.os.Process.myUid() == 0 || Build.VERSION.SDK_INT <= 30);
                        return new VirtualDisplayHandle(null, vd);
                    }
                } catch (Throwable t) {
                    System.err.println("DisplayManagerGlobal.createVirtualDisplay(flags=" + flags + ") error: " + t);
                }
            }
        }

        // 2. Public DisplayManager fallback via FakeContext
        if (ctx != null) {
            try {
                DisplayManager dm = (DisplayManager) ctx.getSystemService(Context.DISPLAY_SERVICE);
                if (dm != null) {
                    for (int flags : flagCandidates) {
                        try {
                            VirtualDisplay vd = dm.createVirtualDisplay(name, width, height, dpi, surface, flags);
                            if (vd != null) {
                                virtualDisplaySecure = ((flags & DisplayManager.VIRTUAL_DISPLAY_FLAG_SECURE) != 0)
                                        && (android.os.Process.myUid() == 0 || Build.VERSION.SDK_INT <= 30);
                                return new VirtualDisplayHandle(null, vd);
                            }
                        } catch (Throwable ignored) {}
                    }
                }
            } catch (Throwable t) {
                System.err.println("DisplayManager.createVirtualDisplay fallback error: " + t);
            }
        }

        return null;
    }

    private static VirtualDisplay invokeDmgCreateVirtualDisplay(Context ctx, VirtualDisplayConfig cfg) throws Exception {
        Executor directExec = Runnable::run;
        for (Method m : dmgClass.getMethods()) {
            if (!"createVirtualDisplay".equals(m.getName())) continue;
            Class<?>[] params = m.getParameterTypes();
            if (params.length < 4 || params[0] != Context.class || params[2] != VirtualDisplayConfig.class) {
                continue;
            }
            Object[] args = new Object[params.length];
            args[0] = ctx;
            args[1] = null; // MediaProjection
            args[2] = cfg;
            for (int i = 3; i < params.length; i++) {
                if (params[i] == Executor.class) {
                    args[i] = directExec;
                } else if (params[i] == boolean.class) {
                    args[i] = false;
                } else if (params[i] == int.class) {
                    args[i] = 0;
                } else {
                    args[i] = null;
                }
            }
            Object res = m.invoke(displayManagerGlobal, args);
            if (res instanceof VirtualDisplay) {
                return (VirtualDisplay) res;
            }
        }
        return null;
    }

    public static VirtualDisplayHandle createVirtualDisplay(
            String name, Surface surface, Rect srcRect, Rect dstRect, int layerStack) {
        if (Build.VERSION.SDK_INT <= 33) {
            VirtualDisplayHandle scHandle = tryCreateViaSurfaceControl(name, surface, srcRect, dstRect, layerStack);
            if (scHandle != null) return scHandle;
            VirtualDisplayHandle dmgHandle = tryCreateViaDisplayManager(name, surface, dstRect);
            if (dmgHandle != null) return dmgHandle;
        } else {
            VirtualDisplayHandle dmgHandle = tryCreateViaDisplayManager(name, surface, dstRect);
            if (dmgHandle != null) return dmgHandle;
            VirtualDisplayHandle scHandle = tryCreateViaSurfaceControl(name, surface, srcRect, dstRect, layerStack);
            if (scHandle != null) return scHandle;
        }
        throw new RuntimeException("createVirtualDisplay failed on SDK " + Build.VERSION.SDK_INT);
    }

    /**
     * Creates a standalone isolated VirtualDisplay (without mirroring display 0) for App Streaming.
     * Returns null if creation is rejected by the system.
     */
    public static VirtualDisplayHandle createIsolatedVirtualDisplay(
            String name, Surface surface, int width, int height, int densityDpi) {
        int w = Math.max(320, Math.min(2560, width & ~1));
        int h = Math.max(320, Math.min(2560, height & ~1));
        int dpi = Math.max(120, Math.min(640, densityDpi));

        final int flagSupportsTouch = 1 << 6;
        final int flagRotatesWithContent = 1 << 7;
        final int flagDestroyOnRemoval = 1 << 8;
        final int flagSysDecor = 1 << 9;
        final int flagTrusted = 1 << 10;

        int[] flagCandidates = new int[]{
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | flagSupportsTouch | flagRotatesWithContent | flagDestroyOnRemoval | flagSysDecor | flagTrusted,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | flagSupportsTouch | flagRotatesWithContent | flagDestroyOnRemoval | flagSysDecor,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | flagSupportsTouch | flagRotatesWithContent | flagDestroyOnRemoval,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | flagSupportsTouch,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_SECURE,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC
        };

        FakeContext ctx = FakeContext.get();
        if (dmgClass != null && displayManagerGlobal != null) {
            for (int flags : flagCandidates) {
                try {
                    VirtualDisplayConfig cfg = new VirtualDisplayConfig.Builder(name, w, h, dpi)
                            .setFlags(flags)
                            .setSurface(surface)
                            .build();
                    VirtualDisplay vd = invokeDmgCreateVirtualDisplay(ctx, cfg);
                    if (vd != null) {
                        Display d = vd.getDisplay();
                        if (d != null && d.getDisplayId() > 0) {
                            return new VirtualDisplayHandle(null, vd);
                        }
                        try { vd.release(); } catch (Throwable ignored) {}
                    }
                } catch (Throwable ignored) {}
            }
        }

        if (ctx != null) {
            try {
                DisplayManager dm = (DisplayManager) ctx.getSystemService(Context.DISPLAY_SERVICE);
                if (dm != null) {
                    for (int flags : flagCandidates) {
                        try {
                            VirtualDisplay vd = dm.createVirtualDisplay(name, w, h, dpi, surface, flags);
                            if (vd != null) {
                                Display d = vd.getDisplay();
                                if (d != null && d.getDisplayId() > 0) {
                                    return new VirtualDisplayHandle(null, vd);
                                }
                                try { vd.release(); } catch (Throwable ignored) {}
                            }
                        } catch (Throwable ignored) {}
                    }
                }
            } catch (Throwable ignored) {}
        }

        return null;
    }

    public static void updateVirtualDisplay(
            VirtualDisplayHandle handle, Surface surface, Rect srcRect, Rect dstRect, int layerStack) {
        if (handle == null) return;
        if (handle.scToken != null) {
            try {
                openTransactionMethod.invoke(null);
                try {
                    if (surface != null) {
                        setDisplaySurfaceMethod.invoke(null, handle.scToken, surface);
                    }
                    setDisplayProjectionMethod.invoke(null, handle.scToken, 0, srcRect, dstRect);
                    setDisplayLayerStackMethod.invoke(null, handle.scToken, layerStack);
                } finally {
                    closeTransactionMethod.invoke(null);
                }
            } catch (Throwable t) {
                System.err.println("updateVirtualDisplay error: " + t);
            }
        } else if (handle.virtualDisplay != null) {
            try {
                if (surface != null) {
                    handle.virtualDisplay.setSurface(surface);
                }
                if (dstRect != null) {
                    handle.virtualDisplay.resize(
                            Math.max(16, dstRect.width()),
                            Math.max(16, dstRect.height()),
                            Math.max(120, getDisplayDensityDpi())
                    );
                }
            } catch (Throwable t) {
                System.err.println("updateVirtualDisplay(VirtualDisplay) error: " + t);
            }
        }
    }

    public static void destroyVirtualDisplay(VirtualDisplayHandle handle) {
        if (handle == null) return;
        if (handle.scToken != null && destroyDisplayMethod != null) {
            try {
                destroyDisplayMethod.invoke(null, handle.scToken);
            } catch (Throwable ignored) {}
        }
        if (handle.virtualDisplay != null) {
            try {
                handle.virtualDisplay.release();
            } catch (Throwable ignored) {}
        }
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

    private static int execQuietExitCode(String... cmd) {
        try {
            Process p = new ProcessBuilder(cmd).redirectErrorStream(true).start();
            return p.waitFor();
        } catch (Throwable ignored) {
            return -1;
        }
    }

    private static void execQuiet(String... cmd) {
        execQuietExitCode(cmd);
    }

    private static boolean freezeDisplayRotationCompat(int rot) {
        Object wm = getWindowManagerInterface();
        if (wm != null) {
            try {
                wm.getClass().getMethod("freezeDisplayRotation", int.class, int.class, String.class)
                        .invoke(wm, 0, rot, "omni-cute");
                return true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("freezeDisplayRotation", int.class, int.class)
                        .invoke(wm, 0, rot);
                return true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("freezeRotation", int.class)
                        .invoke(wm, rot);
                return true;
            } catch (Throwable ignored) {}
        }
        if (execQuietExitCode("wm", "user-rotation", "-d", "0", "lock", String.valueOf(rot)) == 0) {
            return true;
        }
        return execQuietExitCode("wm", "user-rotation", "lock", String.valueOf(rot)) == 0;
    }

    private static boolean thawDisplayRotationCompat() {
        Object wm = getWindowManagerInterface();
        if (wm != null) {
            try {
                wm.getClass().getMethod("thawDisplayRotation", int.class, String.class)
                        .invoke(wm, 0, "omni-cute");
                return true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("thawDisplayRotation", int.class)
                        .invoke(wm, 0);
                return true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("thawRotation")
                        .invoke(wm);
                return true;
            } catch (Throwable ignored) {}
        }
        if (execQuietExitCode("wm", "user-rotation", "-d", "0", "free") == 0) {
            return true;
        }
        return execQuietExitCode("wm", "user-rotation", "free") == 0;
    }

    private static void setForceIgnoreAppSync(boolean enable) {
        forceIgnoreAppApplied = enable;
        String fixedVal = enable ? "enabled" : "disabled";
        if (execQuietExitCode("wm", "fixed-to-user-rotation", "-d", "0", fixedVal) != 0) {
            execQuiet("wm", "fixed-to-user-rotation", fixedVal);
        }
        // Keep ignore-orientation-request disabled so Android 12+ portrait-locked apps
        // expand edge-to-edge instead of collapsing into narrow size-compat letterboxes.
        execQuiet("cmd", "window", "set-ignore-orientation-request", "false");
    }

    private static boolean isLandscapeOrientMode(int mode) {
        return mode == ORIENT_FORCE_LANDSCAPE || mode == ORIENT_FORCE_REVERSE_LANDSCAPE;
    }

    private static boolean isPortraitOrientMode(int mode) {
        return mode == ORIENT_FORCE_PORTRAIT || mode == ORIENT_FORCE_REVERSE_PORTRAIT;
    }

    private static int clampEvenSize(int raw, int minVal, int maxVal) {
        return Math.max(minVal, Math.min(maxVal, raw & ~1));
    }

    private static int clampDpi(int rawDpi) {
        return Math.max(240, Math.min(640, rawDpi));
    }

    private static int[] computeLandscapeGeometry() {
        int pw = origPhysW > 0 ? origPhysW : 1440;
        int ph = origPhysH > 0 ? origPhysH : 2960;
        int shortSide = Math.min(pw, ph);
        int longSide = Math.max(pw, ph);
        int landH = Math.max(720, Math.min(1440, shortSide)) & ~1;
        int target16x9W = (int) Math.round(landH * (16.0 / 9.0));
        int landW = Math.max(landH + 16, Math.min(2560, Math.min(longSide, target16x9W))) & ~1;
        int baseDpi = origPhysDpi > 0 ? origPhysDpi : 420;
        int landDpi = Math.max(280, Math.min(480, (int) Math.round(baseDpi * 0.75)));
        return new int[]{landW, landH, landDpi};
    }

    private static void notifyGeometryChanged() {
        Runnable cb = displayGeometryChangedCallback;
        if (cb != null) {
            try {
                cb.run();
            } catch (Throwable ignored) {}
        }
    }

    private static void applyDisplaySizeAndDensitySync(int rawW, int rawH, int rawDpi, boolean enableNoCutout) {
        int w = clampEvenSize(rawW, 480, 2560);
        int h = clampEvenSize(rawH, 480, 2560);
        int dpi = clampDpi(rawDpi);

        displaySizeModified = true;
        Object wm = getWindowManagerInterface();
        boolean sizedViaBinder = false;
        boolean densityViaBinder = false;

        if (wm != null) {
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
        if (enableNoCutout) {
            execQuiet("cmd", "overlay", "enable", "com.android.internal.display.cutout.emulation.noCutout");
        }
        for (int i = 0; i < 10; i++) {
            try {
                Thread.sleep(40L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            try {
                DisplayInfoData info = getDisplayInfo();
                if ((info.width == w && info.height == h)
                        || (info.width == h && info.height == w)) {
                    break;
                }
            } catch (Throwable ignored) {}
        }
    }

    private static void clearDisplaySizeAndDensitySync() {
        displaySizeModified = false;
        Object wm = getWindowManagerInterface();
        boolean clearedSize = false;
        boolean clearedDensity = false;

        if (wm != null) {
            try {
                wm.getClass().getMethod("clearForcedDisplaySize", int.class).invoke(wm, 0);
                clearedSize = true;
            } catch (Throwable ignored) {}
            try {
                wm.getClass().getMethod("clearForcedDisplayDensityForUser", int.class, int.class).invoke(wm, 0, -2);
                clearedDensity = true;
            } catch (Throwable ignored) {}
        }

        if (!clearedSize) execQuiet("wm", "size", "reset");
        if (!clearedDensity) execQuiet("wm", "density", "reset");
        execQuiet("cmd", "overlay", "disable", "com.android.internal.display.cutout.emulation.noCutout");
        for (int i = 0; i < 8; i++) {
            try {
                Thread.sleep(35L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            try {
                if (origPhysW > 0 && origPhysH > 0) {
                    DisplayInfoData info = getDisplayInfo();
                    if ((info.width == origPhysW && info.height == origPhysH)
                            || (info.width == origPhysH && info.height == origPhysW)
                            || (info.width == origPhysW)) {
                        break;
                    }
                }
            } catch (Throwable ignored) {}
        }
    }

    private static void applyModeAndGeometrySync(int mode, boolean forceIgnoreApp, boolean isInitialStartup) {
        activeOrientMode = mode;
        activeForceIgnoreApp = forceIgnoreApp;

        if (isInitialStartup && mode == ORIENT_FOLLOW_SOURCE && !forceIgnoreApp && !orientModified && !userVmActive) {
            return;
        }
        if (mode == ORIENT_INDEPENDENT_REMOTE) {
            if (orientVmOverrideActive) {
                orientVmOverrideActive = false;
                if (userVmActive) {
                    applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
                } else {
                    clearDisplaySizeAndDensitySync();
                }
            } else if (userVmActive) {
                applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
            }
            if (orientModified) {
                orientModified = false;
                if (forceIgnoreAppApplied) {
                    setForceIgnoreAppSync(false);
                }
                if (origAccelRotation == 0) {
                    freezeDisplayRotationCompat(origUserRotation);
                } else {
                    thawDisplayRotationCompat();
                }
            }
            notifyGeometryChanged();
            return;
        }

        orientModified = true;

        if (mode == ORIENT_FOLLOW_SOURCE) {
            if (orientVmOverrideActive) {
                orientVmOverrideActive = false;
                if (userVmActive) {
                    applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
                } else {
                    clearDisplaySizeAndDensitySync();
                }
            } else if (userVmActive) {
                applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
            }
            if (forceIgnoreAppApplied) {
                setForceIgnoreAppSync(false);
            }
            thawDisplayRotationCompat();
            notifyGeometryChanged();
            return;
        }

        if (isLandscapeOrientMode(mode)) {
            if (userVmActive) {
                orientVmOverrideActive = false;
                int lw = Math.max(userVmW, userVmH);
                int lh = Math.min(userVmW, userVmH);
                applyDisplaySizeAndDensitySync(lw, lh, userVmDpi, true);
            } else if (origPhysW <= 0 || origPhysW < origPhysH) {
                orientVmOverrideActive = true;
                int[] land = computeLandscapeGeometry();
                applyDisplaySizeAndDensitySync(land[0], land[1], land[2], true);
            } else {
                orientVmOverrideActive = false;
            }
            if (forceIgnoreApp || forceIgnoreAppApplied) {
                setForceIgnoreAppSync(forceIgnoreApp);
            }
            freezeDisplayRotationCompat(mode == ORIENT_FORCE_REVERSE_LANDSCAPE ? 2 : 0);
            pokeUserActivity();
            notifyGeometryChanged();
            return;
        }

        // Forced Portrait (2) or Forced Reverse Portrait (4)
        if (orientVmOverrideActive) {
            orientVmOverrideActive = false;
            if (userVmActive) {
                int pw = Math.min(userVmW, userVmH);
                int ph = Math.max(userVmW, userVmH);
                applyDisplaySizeAndDensitySync(pw, ph, userVmDpi, true);
            } else {
                clearDisplaySizeAndDensitySync();
            }
        } else if (userVmActive) {
            int pw = Math.min(userVmW, userVmH);
            int ph = Math.max(userVmW, userVmH);
            applyDisplaySizeAndDensitySync(pw, ph, userVmDpi, true);
        }

        if (forceIgnoreApp || forceIgnoreAppApplied) {
            setForceIgnoreAppSync(forceIgnoreApp);
        }
        int rot = (mode == ORIENT_FORCE_REVERSE_PORTRAIT) ? 2 : 0;
        freezeDisplayRotationCompat(rot);
        pokeUserActivity();
        notifyGeometryChanged();
    }

    public static void configureInitialDisplayState(
            int vmW,
            int vmH,
            int vmDpi,
            int orientMode,
            boolean forceIgnoreApp
    ) {
        captureOriginalOrientation();
        final boolean hasUserVm = (vmW >= 480 && vmH >= 480);
        final int effOrient = orientMode >= 0 ? orientMode : ORIENT_FOLLOW_SOURCE;
        try {
            Future<?> f = orientExec.submit(() -> {
                if (hasUserVm) {
                    userVmActive = true;
                    userVmW = clampEvenSize(vmW, 480, 2560);
                    userVmH = clampEvenSize(vmH, 480, 2560);
                    userVmDpi = clampDpi(vmDpi);
                }
                if (orientMode >= 0) {
                    applyModeAndGeometrySync(effOrient, forceIgnoreApp, true);
                } else if (hasUserVm) {
                    freezeDisplayRotationCompat(0);
                    applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
                }
            });
            f.get(2000L, TimeUnit.MILLISECONDS);
        } catch (Throwable ignored) {
            if (hasUserVm) {
                userVmActive = true;
                userVmW = clampEvenSize(vmW, 480, 2560);
                userVmH = clampEvenSize(vmH, 480, 2560);
                userVmDpi = clampDpi(vmDpi);
            }
            if (orientMode >= 0) {
                applyModeAndGeometrySync(effOrient, forceIgnoreApp, true);
            } else if (hasUserVm) {
                freezeDisplayRotationCompat(0);
                applyDisplaySizeAndDensitySync(userVmW, userVmH, userVmDpi, true);
            }
        }
    }

    public static void setVmDisplay(int rawW, int rawH, int rawDpi) {
        captureOriginalOrientation();
        final int w = clampEvenSize(rawW, 480, 2560);
        final int h = clampEvenSize(rawH, 480, 2560);
        final int dpi = clampDpi(rawDpi);

        Runnable task = () -> {
            userVmActive = true;
            userVmW = w;
            userVmH = h;
            userVmDpi = dpi;
            orientVmOverrideActive = false;

            if (isLandscapeOrientMode(activeOrientMode)) {
                int lw = Math.max(w, h);
                int lh = Math.min(w, h);
                applyDisplaySizeAndDensitySync(lw, lh, dpi, true);
                if (activeForceIgnoreApp || forceIgnoreAppApplied) {
                    setForceIgnoreAppSync(activeForceIgnoreApp);
                }
                freezeDisplayRotationCompat(activeOrientMode == ORIENT_FORCE_REVERSE_LANDSCAPE ? 2 : 0);
            } else if (isPortraitOrientMode(activeOrientMode)) {
                int pw = Math.min(w, h);
                int ph = Math.max(w, h);
                applyDisplaySizeAndDensitySync(pw, ph, dpi, true);
                if (activeForceIgnoreApp || forceIgnoreAppApplied) {
                    setForceIgnoreAppSync(activeForceIgnoreApp);
                }
                freezeDisplayRotationCompat(activeOrientMode == ORIENT_FORCE_REVERSE_PORTRAIT ? 2 : 0);
            } else {
                freezeDisplayRotationCompat(0);
                applyDisplaySizeAndDensitySync(w, h, dpi, true);
            }
            notifyGeometryChanged();
        };

        try {
            Future<?> f = orientExec.submit(task);
            f.get(1500L, TimeUnit.MILLISECONDS);
        } catch (Throwable ignored) {
            task.run();
        }
    }

    public static void resetVmDisplay() {
        Runnable task = () -> {
            userVmActive = false;
            if (isLandscapeOrientMode(activeOrientMode) && (origPhysW <= 0 || origPhysW < origPhysH)) {
                orientVmOverrideActive = true;
                int[] land = computeLandscapeGeometry();
                applyDisplaySizeAndDensitySync(land[0], land[1], land[2], true);
                freezeDisplayRotationCompat(activeOrientMode == ORIENT_FORCE_REVERSE_LANDSCAPE ? 2 : 0);
            } else {
                orientVmOverrideActive = false;
                clearDisplaySizeAndDensitySync();
                if (activeOrientMode == ORIENT_FOLLOW_SOURCE || activeOrientMode == ORIENT_INDEPENDENT_REMOTE) {
                    if (origAccelRotation == 0) {
                        freezeDisplayRotationCompat(origUserRotation);
                    } else {
                        thawDisplayRotationCompat();
                    }
                }
            }
            notifyGeometryChanged();
        };

        try {
            Future<?> f = orientExec.submit(task);
            f.get(1500L, TimeUnit.MILLISECONDS);
        } catch (Throwable ignored) {
            task.run();
        }
    }

    public static void captureOriginalOrientation() {
        if (orientCaptured) return;
        orientCaptured = true;
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null && fc.getContentResolver() != null) {
                origAccelRotation = android.provider.Settings.System.getInt(
                        fc.getContentResolver(),
                        android.provider.Settings.System.ACCELEROMETER_ROTATION,
                        1
                );
                origUserRotation = android.provider.Settings.System.getInt(
                        fc.getContentResolver(),
                        android.provider.Settings.System.USER_ROTATION,
                        0
                );
            }
        } catch (Throwable ignored) {}
        try {
            if (displayManagerGlobal != null && getDisplayInfoMethod != null) {
                Object info = getDisplayInfoMethod.invoke(displayManagerGlobal, 0);
                if (info != null) {
                    Class<?> cls = info.getClass();
                    int w = 0;
                    int h = 0;
                    try {
                        Field modesField = cls.getDeclaredField("supportedModes");
                        modesField.setAccessible(true);
                        Object modesObj = modesField.get(info);
                        if (modesObj instanceof Display.Mode[]) {
                            Display.Mode[] modes = (Display.Mode[]) modesObj;
                            if (modes.length > 0 && modes[0] != null) {
                                w = modes[0].getPhysicalWidth();
                                h = modes[0].getPhysicalHeight();
                            }
                        }
                    } catch (Throwable ignored) {}
                    if (w <= 0 || h <= 0) {
                        w = getIntField(cls, info, "logicalWidth", 1440);
                        h = getIntField(cls, info, "logicalHeight", 2960);
                    }
                    origPhysW = w;
                    origPhysH = h;
                    int stableDpi = android.util.DisplayMetrics.DENSITY_DEVICE_STABLE;
                    origPhysDpi = stableDpi > 0 ? stableDpi : getIntField(cls, info, "logicalDensityDpi", 420);
                }
            }
        } catch (Throwable ignored) {}
    }

    public static boolean applyOrientationMode(int mode, boolean forceIgnoreApp) {
        return applyOrientationMode(mode, forceIgnoreApp, false);
    }

    public static boolean applyOrientationMode(int mode, boolean forceIgnoreApp, boolean isInitialStartup) {
        captureOriginalOrientation();
        orientExec.execute(() -> {
            try {
                applyModeAndGeometrySync(mode, forceIgnoreApp, isInitialStartup);
            } catch (Throwable t) {
                System.err.println("applyOrientationMode error: " + t);
            }
        });
        return true;
    }

    private static void restoreOriginalOrientationSync() {
        boolean needRestore = hasModifiedDisplayState();
        orientModified = false;
        orientVmOverrideActive = false;
        userVmActive = false;
        activeOrientMode = ORIENT_FOLLOW_SOURCE;
        activeForceIgnoreApp = false;
        if (!needRestore) return;
        try {
            if (forceIgnoreAppApplied) {
                setForceIgnoreAppSync(false);
            } else {
                execQuiet("cmd", "window", "set-ignore-orientation-request", "false");
            }
            if (displaySizeModified) {
                clearDisplaySizeAndDensitySync();
            }
            if (origAccelRotation == 0) {
                freezeDisplayRotationCompat(origUserRotation);
            } else {
                thawDisplayRotationCompat();
            }
        } catch (Throwable ignored) {}
    }

    public static void restoreOriginalOrientation() {
        if (!hasModifiedDisplayState()) return;
        try {
            Future<?> f = orientExec.submit(SurfaceControlCompat::restoreOriginalOrientationSync);
            f.get(1500L, TimeUnit.MILLISECONDS);
        } catch (Throwable ignored) {
            restoreOriginalOrientationSync();
        }
    }

    public static boolean toggleRotation(int currentRot) {
        captureOriginalOrientation();
        orientModified = true;
        final int nextRot = (currentRot == 0) ? 1 : 0;
        orientExec.execute(() -> {
            freezeDisplayRotationCompat(nextRot);
            pokeUserActivity();
        });
        return true;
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
