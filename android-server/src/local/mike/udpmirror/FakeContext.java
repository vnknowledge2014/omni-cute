package local.mike.udpmirror;

import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.os.Build;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;

/**
 * Provides an initialized shell Context (com.android.shell, UID 2000) for app_process
 * so AudioRecord, AudioManager, and AudioPolicy APIs work on Android 11-14 without an APK.
 */
public class FakeContext extends ContextWrapper {
    public static final String PACKAGE_NAME = "com.android.shell";
    public static final int SHELL_UID = 2000;

    private static volatile FakeContext instance;

    private static final class Api31Context extends FakeContext {
        private final AttributionSource attributionSource;

        Api31Context(Context base) {
            super(base);
            this.attributionSource = new AttributionSource.Builder(SHELL_UID)
                    .setPackageName(PACKAGE_NAME)
                    .build();
        }

        @Override
        public AttributionSource getAttributionSource() {
            return attributionSource;
        }
    }

    protected FakeContext(Context base) {
        super(base);
    }

    public static FakeContext get() {
        if (instance == null) {
            synchronized (FakeContext.class) {
                if (instance == null) {
                    Context sysCtx = initSystemContext();
                    if (Build.VERSION.SDK_INT >= 31) {
                        instance = new Api31Context(sysCtx);
                    } else {
                        instance = new FakeContext(sysCtx);
                    }
                }
            }
        }
        return instance;
    }

    private static Context initSystemContext() {
        try {
            Class<?> atClass = Class.forName("android.app.ActivityThread");
            Field sCurrentField = atClass.getDeclaredField("sCurrentActivityThread");
            sCurrentField.setAccessible(true);
            Object at = sCurrentField.get(null);
            if (at == null) {
                Constructor<?> ctor = atClass.getDeclaredConstructor();
                ctor.setAccessible(true);
                at = ctor.newInstance();
                sCurrentField.set(null, at);
                try {
                    Field sysField = atClass.getDeclaredField("mSystemThread");
                    sysField.setAccessible(true);
                    sysField.setBoolean(at, true);
                } catch (Throwable ignored) {}
            }
            Method getSysCtx = atClass.getMethod("getSystemContext");
            Object ctx = getSysCtx.invoke(at);
            if (ctx instanceof Context) {
                return (Context) ctx;
            }
        } catch (Throwable t) {
            System.err.println("FakeContext initSystemContext warning: " + t);
        }
        return null;
    }

    @Override
    public String getPackageName() {
        return PACKAGE_NAME;
    }

    @Override
    public String getOpPackageName() {
        return PACKAGE_NAME;
    }

    @Override
    public Context getApplicationContext() {
        return this;
    }

    @Override
    public Context createPackageContext(String packageName, int flags) {
        return this;
    }

    @Override
    public Object getSystemService(String name) {
        Object svc = super.getSystemService(name);
        if (svc != null && Context.AUDIO_SERVICE.equals(name)) {
            try {
                Field ctxField = svc.getClass().getDeclaredField("mApplicationContext");
                ctxField.setAccessible(true);
                if (ctxField.get(svc) == null) {
                    ctxField.set(svc, this);
                }
            } catch (Throwable ignored) {}
        }
        return svc;
    }
}
