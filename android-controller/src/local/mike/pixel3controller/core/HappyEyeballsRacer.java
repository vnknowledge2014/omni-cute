package local.mike.pixel3controller.core;

import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/**
 * Pure-Java Happy Eyeballs (RFC 8305 style) staggered parallel route racer.
 * Launches attempt #0 immediately, then staggers subsequent attempts; returns the
 * first winning value and cleanly closes any late-finishing losing connections.
 */
public final class HappyEyeballsRacer {
    public interface Attempt<T> {
        String label();
        T run() throws Exception;
    }

    public static final class RaceResult<T> {
        public final int index;
        public final String label;
        public final T value;

        public RaceResult(int index, String label, T value) {
            this.index = index;
            this.label = label;
            this.value = value;
        }
    }

    private HappyEyeballsRacer() {}

    public static <T> RaceResult<T> race(
            List<Attempt<T>> attempts,
            long firstStaggerMs,
            long nextStaggerMs,
            BooleanSupplier cancelled,
            Consumer<T> closeLoser
    ) throws Exception {
        if (attempts == null || attempts.isEmpty()) {
            throw new IllegalArgumentException("No route attempts supplied");
        }
        if (attempts.size() == 1) {
            if (cancelled != null && cancelled.getAsBoolean()) {
                return null;
            }
            Attempt<T> only = attempts.get(0);
            T val = only.run();
            if (cancelled != null && cancelled.getAsBoolean()) {
                safeClose(closeLoser, val);
                return null;
            }
            return new RaceResult<>(0, only.label(), val);
        }

        final int total = attempts.size();
        final AtomicBoolean won = new AtomicBoolean(false);
        final AtomicReference<RaceResult<T>> winner = new AtomicReference<>(null);
        final AtomicReference<Exception> lastErr = new AtomicReference<>(null);
        final AtomicInteger completed = new AtomicInteger(0);
        final AtomicInteger launched = new AtomicInteger(0);
        final CountDownLatch doneLatch = new CountDownLatch(1);
        final Object nextStartLock = new Object();

        for (int i = 0; i < total; i++) {
            if (won.get() || (cancelled != null && cancelled.getAsBoolean())) {
                break;
            }
            if (i > 0) {
                long stagger = (i == 1) ? Math.max(20L, firstStaggerMs) : Math.max(20L, nextStaggerMs);
                synchronized (nextStartLock) {
                    long deadline = System.currentTimeMillis() + stagger;
                    while (!won.get() && (cancelled == null || !cancelled.getAsBoolean())) {
                        // Also wake immediately if all previously launched attempts already failed
                        if (completed.get() >= launched.get()) {
                            break;
                        }
                        long rem = deadline - System.currentTimeMillis();
                        if (rem <= 0L) break;
                        try {
                            nextStartLock.wait(rem);
                        } catch (InterruptedException ie) {
                            Thread.currentThread().interrupt();
                            break;
                        }
                    }
                }
                if (won.get() || (cancelled != null && cancelled.getAsBoolean())) {
                    break;
                }
            }

            final int idx = i;
            final Attempt<T> att = attempts.get(i);
            launched.incrementAndGet();
            Thread t = new Thread(() -> {
                try {
                    T val = att.run();
                    if (val == null) {
                        throw new IllegalStateException("Attempt returned null: " + att.label());
                    }
                    if ((cancelled != null && cancelled.getAsBoolean()) || !won.compareAndSet(false, true)) {
                        safeClose(closeLoser, val);
                        return;
                    }
                    winner.set(new RaceResult<>(idx, att.label(), val));
                    doneLatch.countDown();
                    synchronized (nextStartLock) {
                        nextStartLock.notifyAll();
                    }
                } catch (Exception err) {
                    lastErr.set(err);
                } finally {
                    int done = completed.incrementAndGet();
                    synchronized (nextStartLock) {
                        nextStartLock.notifyAll();
                    }
                    if (done >= total && !won.get()) {
                        doneLatch.countDown();
                    }
                }
            }, "he-race-" + i);
            t.setDaemon(true);
            t.start();
        }

        while (!won.get() && (cancelled == null || !cancelled.getAsBoolean())) {
            if (completed.get() >= launched.get()) {
                break;
            }
            try {
                doneLatch.await(150L, java.util.concurrent.TimeUnit.MILLISECONDS);
            } catch (InterruptedException ie) {
                Thread.currentThread().interrupt();
                break;
            }
        }

        RaceResult<T> res = winner.get();
        if (res != null) {
            if (cancelled != null && cancelled.getAsBoolean()) {
                safeClose(closeLoser, res.value);
                return null;
            }
            return res;
        }
        if (cancelled != null && cancelled.getAsBoolean()) {
            return null;
        }
        Exception err = lastErr.get();
        if (err != null) {
            throw err;
        }
        throw new IllegalStateException("All route attempts failed");
    }

    private static <T> void safeClose(Consumer<T> closeLoser, T val) {
        if (closeLoser != null && val != null) {
            try {
                closeLoser.accept(val);
            } catch (Throwable ignored) {}
        }
    }
}
