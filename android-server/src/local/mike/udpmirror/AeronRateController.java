package local.mike.udpmirror;

/**
 * Aeron-style AIMD adaptive bitrate and dynamic FEC controller driven by
 * periodic Receiver Status Messages (SM).
 */
public final class AeronRateController {
    public static final int FEC_LEAN = 0;
    public static final int FEC_NORMAL = 1;
    public static final int FEC_HIGH = 2;

    private final int initialBitrateBps;
    private final int minBitrateBps;
    private final int maxBitrateBps;

    private volatile boolean abrEnabled = true;
    private int currentBitrateBps;
    private int appliedBitrateBps;
    private int fecLevel = FEC_NORMAL;
    private int cleanTicks = 0;
    private long lastApplyMs = 0L;

    public AeronRateController(int initialBitrateBps) {
        this.initialBitrateBps = Math.max(1_500_000, initialBitrateBps);
        this.minBitrateBps = Math.min(this.initialBitrateBps, Math.max(4_500_000, this.initialBitrateBps / 2));
        this.maxBitrateBps = Math.max(20_000_000, this.initialBitrateBps);
        this.currentBitrateBps = this.initialBitrateBps;
        this.appliedBitrateBps = this.initialBitrateBps;
    }

    public synchronized void setAbrEnabled(boolean enabled) {
        this.abrEnabled = enabled;
        if (!enabled) {
            this.currentBitrateBps = this.initialBitrateBps;
            this.fecLevel = FEC_NORMAL;
            this.cleanTicks = 0;
        }
    }

    public boolean isAbrEnabled() {
        return abrEnabled;
    }

    public synchronized int getAppliedBitrateBps() {
        return appliedBitrateBps;
    }

    public synchronized int getFecLevel() {
        return fecLevel;
    }

    public synchronized void onReceiverStatus(
            int lossPermille,
            int fecPermille,
            int jitterMs,
            int rttMs,
            int nackDelta,
            boolean receiverAbrEnabled
    ) {
        if (!receiverAbrEnabled || !abrEnabled) {
            currentBitrateBps = initialBitrateBps;
            fecLevel = FEC_NORMAL;
            cleanTicks = 0;
            return;
        }

        if (lossPermille >= 20 || jitterMs >= 65 || nackDelta >= 3) {
            currentBitrateBps = Math.max(minBitrateBps, (int) ((long) currentBitrateBps * 75L / 100L));
            fecLevel = FEC_HIGH;
            cleanTicks = 0;
        } else if (fecPermille >= 80 || lossPermille > 0 || jitterMs >= 40 || rttMs >= 120) {
            if (fecPermille >= 200 || lossPermille >= 5) {
                currentBitrateBps = Math.max(minBitrateBps, (int) ((long) currentBitrateBps * 92L / 100L));
            }
            fecLevel = FEC_NORMAL;
            cleanTicks = 0;
        } else if (lossPermille == 0 && fecPermille < 20 && jitterMs < 25 && nackDelta == 0) {
            cleanTicks++;
            if (cleanTicks >= 3) {
                currentBitrateBps = Math.min(maxBitrateBps, currentBitrateBps + 1_250_000);
            }
            if (cleanTicks >= 6) {
                fecLevel = FEC_LEAN;
            }
        } else {
            cleanTicks = Math.max(0, cleanTicks - 1);
        }
    }

    /**
     * Returns positive new bitrate only if delta >= 400 kbps and cooldown >= 600ms,
     * preventing MediaCodec thrashing.
     */
    public synchronized int pollPendingBitrateUpdate(long nowMs) {
        int delta = Math.abs(currentBitrateBps - appliedBitrateBps);
        if (delta >= 400_000 && (nowMs - lastApplyMs) >= 600L) {
            appliedBitrateBps = currentBitrateBps;
            lastApplyMs = nowMs;
            return appliedBitrateBps;
        }
        return 0;
    }

    public synchronized void markInitialApplied(long nowMs) {
        this.appliedBitrateBps = this.initialBitrateBps;
        this.lastApplyMs = nowMs;
    }
}
