package local.mike.udpmirror;

import android.content.Context;
import android.media.AudioManager;
import android.os.Binder;
import android.os.Build;
import android.os.IBinder;
import android.os.IInterface;
import android.os.Parcel;
import android.os.RemoteException;
import android.os.SystemClock;

import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Listens to Android system vibrator state transitions via IVibratorManagerService (API 31+)
 * or IVibratorService (API 30) and emits debounced haptic events to the remote client.
 * Degrades gracefully if OEM restricts ACCESS_VIBRATOR_STATE on shell UID.
 */
public final class VibratorBridge {
    public static final int KIND_OFF = 0;
    public static final int KIND_VIBRATE_ON = 1;
    public static final int KIND_CLICK = 2;
    public static final int KIND_TICK = 3;
    public static final int KIND_HEAVY_CLICK = 4;
    public static final int KIND_NOTIF = 5;
    public static final int KIND_RING = 6;

    private static final long DEBOUNCE_MS = 12L;

    public interface Listener {
        void onHaptic(int kind, int durationMs, int intensity);
    }

    private final Listener listener;
    private final AudioManager audioManager;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final Object stateLock = new Object();

    private long lastOnEmitMs = 0L;
    private long lastOffEmitMs = 0L;
    private long vibrateStartMs = 0L;
    private boolean currentlyVibrating = false;

    private Object registeredService = null;
    private Method unregisterMethod = null;
    private boolean usingManagerService = false;
    private int registeredVibratorId = 0;
    private Object activeListenerProxy = null;
    private boolean loggedFailure = false;

    public VibratorBridge(Listener listener) {
        this.listener = listener;
        AudioManager am = null;
        try {
            FakeContext fc = FakeContext.get();
            if (fc != null) {
                am = (AudioManager) fc.getSystemService(Context.AUDIO_SERVICE);
            }
        } catch (Throwable ignored) {}
        this.audioManager = am;
    }

    public boolean start() {
        if (listener == null) return false;
        if (!running.compareAndSet(false, true)) return true;

        try {
            Class<?> smClass = Class.forName("android.os.ServiceManager");
            Method getService = smClass.getMethod("getService", String.class);

            Class<?> listenerIface = Class.forName("android.os.IVibratorStateListener");
            Class<?> listenerStub = Class.forName("android.os.IVibratorStateListener$Stub");
            final String descriptor = readStringField(listenerStub, "DESCRIPTOR", "android.os.IVibratorStateListener");
            final int txOnVibrating = readIntField(listenerStub, "TRANSACTION_onVibrating", IBinder.FIRST_CALL_TRANSACTION);

            final Binder binderCallback = new Binder() {
                @Override
                protected boolean onTransact(int code, Parcel data, Parcel reply, int flags) throws RemoteException {
                    if (code == txOnVibrating) {
                        data.enforceInterface(descriptor);
                        boolean vibrating = data.readInt() != 0;
                        handleVibratingState(vibrating);
                        if ((flags & IBinder.FLAG_ONEWAY) == 0 && reply != null) {
                            reply.writeNoException();
                        }
                        return true;
                    }
                    return super.onTransact(code, data, reply, flags);
                }
            };

            Object proxy = Proxy.newProxyInstance(
                    listenerIface.getClassLoader(),
                    new Class<?>[]{listenerIface},
                    (p, method, args) -> {
                        String name = method.getName();
                        if ("asBinder".equals(name)) {
                            return binderCallback;
                        }
                        if ("onVibrating".equals(name) && args != null && args.length > 0 && args[0] instanceof Boolean) {
                            handleVibratingState((Boolean) args[0]);
                            return null;
                        }
                        if ("toString".equals(name)) return "VibratorStateListenerProxy";
                        if ("hashCode".equals(name)) return System.identityHashCode(p);
                        if ("equals".equals(name)) return p == (args != null && args.length > 0 ? args[0] : null);
                        return null;
                    }
            );
            if (proxy instanceof IInterface) {
                binderCallback.attachInterface((IInterface) proxy, descriptor);
            }

            if (Build.VERSION.SDK_INT >= 31) {
                IBinder vmBinder = (IBinder) getService.invoke(null, "vibrator_manager");
                if (vmBinder != null) {
                    Class<?> stubCls = Class.forName("android.os.IVibratorManagerService$Stub");
                    Object vmSvc = stubCls.getMethod("asInterface", IBinder.class).invoke(null, vmBinder);
                    if (vmSvc != null) {
                        int vibId = 0;
                        try {
                            int[] ids = (int[]) vmSvc.getClass().getMethod("getVibratorIds").invoke(vmSvc);
                            if (ids != null && ids.length > 0) {
                                vibId = ids[0];
                            }
                        } catch (Throwable ignored) {}

                        Method reg = vmSvc.getClass().getMethod("registerVibratorStateListener", int.class, listenerIface);
                        Object ok = reg.invoke(vmSvc, vibId, proxy);
                        if (Boolean.FALSE.equals(ok)) {
                            logOnce("registerVibratorStateListener(vibrator_manager) returned false");
                            running.set(false);
                            return false;
                        }
                        this.registeredService = vmSvc;
                        this.usingManagerService = true;
                        this.registeredVibratorId = vibId;
                        this.activeListenerProxy = proxy;
                        try {
                            this.unregisterMethod = vmSvc.getClass().getMethod("unregisterVibratorStateListener", int.class, listenerIface);
                        } catch (Throwable ignored) {}
                        return true;
                    }
                }
            }

            // API 30 fallback (and fallback if vibrator_manager service unavailable)
            IBinder vBinder = (IBinder) getService.invoke(null, "vibrator");
            if (vBinder != null) {
                Class<?> stubCls = Class.forName("android.os.IVibratorService$Stub");
                Object vSvc = stubCls.getMethod("asInterface", IBinder.class).invoke(null, vBinder);
                if (vSvc != null) {
                    Method reg = findRegisterMethod(vSvc.getClass(), listenerIface);
                    if (reg != null) {
                        Object ok = reg.invoke(vSvc, proxy);
                        if (Boolean.FALSE.equals(ok)) {
                            logOnce("registerVibratorStateListener(vibrator) returned false");
                            running.set(false);
                            return false;
                        }
                        this.registeredService = vSvc;
                        this.usingManagerService = false;
                        this.activeListenerProxy = proxy;
                        try {
                            this.unregisterMethod = vSvc.getClass().getMethod("unregisterVibratorStateListener", listenerIface);
                        } catch (Throwable ignored) {}
                        return true;
                    }
                }
            }

            logOnce("No vibrator state service available on SDK " + Build.VERSION.SDK_INT);
            running.set(false);
            return false;
        } catch (Throwable t) {
            Throwable cause = (t instanceof InvocationTargetException && t.getCause() != null)
                    ? t.getCause()
                    : t;
            logOnce("VibratorBridge disabled (graceful fallback): " + cause);
            running.set(false);
            return false;
        }
    }

    public void stop() {
        running.set(false);
        Object svc = registeredService;
        Method unreg = unregisterMethod;
        Object proxy = activeListenerProxy;
        registeredService = null;
        unregisterMethod = null;
        activeListenerProxy = null;
        if (svc != null && unreg != null && proxy != null) {
            try {
                if (usingManagerService) {
                    unreg.invoke(svc, registeredVibratorId, proxy);
                } else {
                    unreg.invoke(svc, proxy);
                }
            } catch (Throwable ignored) {}
        }
    }

    private void handleVibratingState(boolean vibrating) {
        if (!running.get()) return;
        int emitKind = -1;
        int emitDur = 0;
        int emitIntensity = 0;

        long now = SystemClock.uptimeMillis();
        synchronized (stateLock) {
            if (vibrating) {
                if (now - lastOnEmitMs < DEBOUNCE_MS) {
                    return;
                }
                lastOnEmitMs = now;
                vibrateStartMs = now;
                currentlyVibrating = true;
                emitKind = isPhoneRinging() ? KIND_RING : KIND_VIBRATE_ON;
                emitDur = 24;
                emitIntensity = 180;
            } else {
                if (!currentlyVibrating) {
                    return;
                }
                currentlyVibrating = false;
                if (now - lastOffEmitMs < DEBOUNCE_MS) {
                    return;
                }
                lastOffEmitMs = now;
                emitKind = KIND_OFF;
                emitDur = (int) Math.max(1L, Math.min(65535L, now - vibrateStartMs));
                emitIntensity = 0;
            }
        }

        if (emitKind >= 0) {
            try {
                listener.onHaptic(emitKind, emitDur, emitIntensity);
            } catch (Throwable ignored) {}
        }
    }

    private boolean isPhoneRinging() {
        if (audioManager == null) return false;
        try {
            return audioManager.getMode() == AudioManager.MODE_RINGTONE;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private void logOnce(String msg) {
        if (!loggedFailure) {
            loggedFailure = true;
            System.err.println(msg);
        }
    }

    private static Method findRegisterMethod(Class<?> svcCls, Class<?> listenerIface) {
        try {
            return svcCls.getMethod("registerVibratorStateListener", listenerIface);
        } catch (Throwable ignored) {}
        for (Method m : svcCls.getMethods()) {
            if ("registerVibratorStateListener".equals(m.getName())) {
                Class<?>[] p = m.getParameterTypes();
                if (p.length == 1 && p[0].isAssignableFrom(listenerIface)) {
                    return m;
                }
            }
        }
        return null;
    }

    private static String readStringField(Class<?> cls, String name, String fallback) {
        try {
            Field f = cls.getDeclaredField(name);
            f.setAccessible(true);
            Object v = f.get(null);
            return (v instanceof String) ? (String) v : fallback;
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    private static int readIntField(Class<?> cls, String name, int fallback) {
        try {
            Field f = cls.getDeclaredField(name);
            f.setAccessible(true);
            return f.getInt(null);
        } catch (Throwable ignored) {
            return fallback;
        }
    }
}
