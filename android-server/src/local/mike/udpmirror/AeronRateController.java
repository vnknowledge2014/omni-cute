package local.mike.udpmirror;

/**
 * Aeron-style AIMD adaptive bitrate and dynamic FEC controller driven by
 * periodic Receiver Status Messages (SM) and Thermal-Aware ABR feedback
 * from DeviceHealthMonitor battery/SoC temperature.
 */
public final class AeronRateController {
    public static final int FEC_LEAN = 0;
    public static final int FEC_NORMAL = 1;
    public static final int FEC_HIGH = 2;
    public static final int DEFAULT_THERMAL_CAP_TENTHS_C = 400; // 40.0 C

    private final int initialBitrateBps;
    private final int minBitrateBps;
    private final int maxBitrateBps;
    private final int thermalFloorBitrateBps;

    private volatile boolean abrEnabled = true;
    private volatile boolean thermalAbrEnabled = true;
    private volatile int thermalCapTenthsC = DEFAULT_THERMAL_CAP_TENTHS_C;
    private volatile boolean thermalThrottled = false;

    private int currentBitrateBps;
    private int appliedBitrateBps;
    private int fecLevel = FEC_NORMAL;
    private int cleanTicks = 0;
    private long lastApplyMs = 0L;

    private int lastTempTenthsC = 0;
    private int thermalPermille = 1000;
    private int thermalCapBitrateBps;
    private int thermalRefBitrateBps;

    public AeronRateController(int initialBitrateBps) {
        this.initialBitrateBps = Math.max(1_500_000, initialBitrateBps);
        this.minBitrateBps = Math.min(this.initialBitrateBps, Math.max(4_500_000, this.initialBitrateBps / 2));
        this.maxBitrateBps = Math.max(20_000_000, this.initialBitrateBps);
        this.thermalFloorBitrateBps = Math.min(this.minBitrateBps, Math.max(1_500_000, this.initialBitrateBps / 4));
        this.currentBitrateBps = this.initialBitrateBps;
        this.appliedBitrateBps = this.initialBitrateBps;
        this.thermalCapBitrateBps = this.maxBitrateBps;
        this.thermalRefBitrateBps = this.initialBitrateBps;
    }

    public synchronized void setAbrEnabled(boolean enabled) {
        this.abrEnabled = enabled;
        if (!enabled) {
            this.currentBitrateBps = Math.min(this.initialBitrateBps, getEffectiveMaxBitrateBps());
            this.fecLevel = FEC_NORMAL;
            this.cleanTicks = 0;
        }
    }

    public boolean isAbrEnabled() {
        return abrEnabled;
    }

    public synchronized void setThermalCapTenthsC(int capTenthsC) {
        this.thermalCapTenthsC = Math.max(0, capTenthsC);
        if (this.thermalCapTenthsC == 0) {
            resetThermalStateLocked();
        } else if (this.lastTempTenthsC > 0) {
            onTemperatureSample(this.lastTempTenthsC);
        }
    }

    public int getThermalCapTenthsC() {
        return thermalCapTenthsC;
    }

    public synchronized void setThermalAbrEnabled(boolean enabled) {
        this.thermalAbrEnabled = enabled;
        if (!enabled) {
            resetThermalStateLocked();
        } else if (this.lastTempTenthsC > 0) {
            onTemperatureSample(this.lastTempTenthsC);
        }
    }

    public boolean isThermalAbrEnabled() {
        return thermalAbrEnabled;
    }

    public boolean isThermalThrottled() {
        return thermalThrottled;
    }

    public synchronized int getThermalCapBitrateBps() {
        return thermalCapBitrateBps;
    }

    public synchronized int getEffectiveMaxBitrateBps() {
        return Math.min(maxBitrateBps, thermalCapBitrateBps);
    }

    public synchronized int getCurrentBitrateBps() {
        return currentBitrateBps;
    }

    public synchronized int getAppliedBitrateBps() {
        return appliedBitrateBps;
    }

    public synchronized int getFecLevel() {
        return fecLevel;
    }

    private void resetThermalStateLocked() {
        this.thermalPermille = 1000;
        this.thermalThrottled = false;
        this.thermalCapBitrateBps = this.maxBitrateBps;
        this.thermalRefBitrateBps = this.initialBitrateBps;
        if (!abrEnabled) {
            this.currentBitrateBps = this.initialBitrateBps;
        }
    }

    /**
     * Integrates a device temperature sample (in tenths of degrees C, e.g. 412 = 41.2C).
     * Smoothly lowers the bitrate cap when temp exceeds thermalCapTenthsC and smoothly
     * recovers once temperature cools below thermalCapTenthsC - 1.0C hysteresis.
     */
    public synchronized void onTemperatureSample(int tempTenthsC) {
        this.lastTempTenthsC = tempTenthsC;
        if (!thermalAbrEnabled || thermalCapTenthsC <= 0 || tempTenthsC <= 0) {
            resetThermalStateLocked();
            return;
        }

        if (tempTenthsC > thermalCapTenthsC) {
            if (thermalPermille >= 1000) {
                thermalRefBitrateBps = Math.max(initialBitrateBps, currentBitrateBps);
            }
            int over = tempTenthsC - thermalCapTenthsC;
            int targetPermille = Math.max(350, 1000 - over * 15);
            if (thermalPermille > targetPermille) {
                int step = Math.max(40, (thermalPermille - targetPermille + 1) / 2);
                thermalPermille = Math.max(targetPermille, thermalPermille - step);
            }
            thermalThrottled = true;
            thermalCapBitrateBps = computeThermalCapFromPermilleLocked();
            if (currentBitrateBps > thermalCapBitrateBps) {
                currentBitrateBps = thermalCapBitrateBps;
            }
            cleanTicks = 0;
        } else if (thermalThrottled) {
            int releaseThreshold = Math.max(1, thermalCapTenthsC - 10);
            if (tempTenthsC <= releaseThreshold) {
                thermalPermille = Math.min(1000, thermalPermille + 100);
                if (thermalPermille >= 1000) {
                    resetThermalStateLocked();
                } else {
                    thermalCapBitrateBps = computeThermalCapFromPermilleLocked();
                    if (!abrEnabled) {
                        currentBitrateBps = Math.min(initialBitrateBps, thermalCapBitrateBps);
                    }
                }
            }
        } else {
            thermalCapBitrateBps = maxBitrateBps;
        }
    }

    private int computeThermalCapFromPermilleLocked() {
        long scaled = ((long) Math.max(initialBitrateBps, thermalRefBitrateBps) * thermalPermille) / 1000L;
        return (int) Math.max(thermalFloorBitrateBps, Math.min(maxBitrateBps, scaled));
    }

    public synchronized void onReceiverStatus(
            int lossPermille,
            int fecPermille,
            int jitterMs,
            int rttMs,
            int nackDelta,
            boolean receiverAbrEnabled
    ) {
        int ceiling = getEffectiveMaxBitrateBps();
        int floor = thermalThrottled ? Math.min(minBitrateBps, thermalFloorBitrateBps) : minBitrateBps;

        if (!receiverAbrEnabled || !abrEnabled) {
            currentBitrateBps = Math.min(initialBitrateBps, ceiling);
            fecLevel = FEC_NORMAL;
            cleanTicks = 0;
            return;
        }

        if (lossPermille >= 20 || jitterMs >= 65 || nackDelta >= 3) {
            currentBitrateBps = Math.max(floor, (int) ((long) currentBitrateBps * 75L / 100L));
            fecLevel = FEC_HIGH;
            cleanTicks = 0;
        } else if (fecPermille >= 80 || lossPermille > 0 || jitterMs >= 40 || rttMs >= 120) {
            if (fecPermille >= 200 || lossPermille >= 5) {
                currentBitrateBps = Math.max(floor, (int) ((long) currentBitrateBps * 92L / 100L));
            }
            fecLevel = FEC_NORMAL;
            cleanTicks = 0;
        } else if (lossPermille == 0 && fecPermille < 20 && jitterMs < 25 && nackDelta == 0) {
            if (!thermalThrottled) {
                cleanTicks++;
                if (cleanTicks >= 3) {
                    currentBitrateBps = Math.min(ceiling, currentBitrateBps + 1_250_000);
                }
                if (cleanTicks >= 6) {
                    fecLevel = FEC_LEAN;
                }
            } else {
                // While thermally throttled, do not ramp above thermalCapBitrateBps
                currentBitrateBps = Math.min(currentBitrateBps, ceiling);
            }
        } else {
            cleanTicks = Math.max(0, cleanTicks - 1);
        }

        if (currentBitrateBps > ceiling) {
            currentBitrateBps = ceiling;
        }
    }

    public synchronized void onTcpBackpressure(long ewmaSendMs, int droppedFrames, long nowMs) {
        int ceiling = getEffectiveMaxBitrateBps();
        int floor = thermalThrottled ? Math.min(minBitrateBps, thermalFloorBitrateBps) : minBitrateBps;
        if (!abrEnabled) {
            currentBitrateBps = Math.min(initialBitrateBps, ceiling);
            cleanTicks = 0;
            return;
        }
        if (droppedFrames > 0 || ewmaSendMs >= 45L) {
            currentBitrateBps = Math.max(floor, (int) ((long) currentBitrateBps * 78L / 100L));
            cleanTicks = 0;
        } else if (ewmaSendMs >= 22L) {
            currentBitrateBps = Math.max(floor, (int) ((long) currentBitrateBps * 92L / 100L));
            cleanTicks = 0;
        } else if (ewmaSendMs <= 12L && droppedFrames == 0) {
            if (!thermalThrottled) {
                cleanTicks++;
                if (cleanTicks >= 6) {
                    currentBitrateBps = Math.min(ceiling, currentBitrateBps + 1_000_000);
                }
            } else {
                currentBitrateBps = Math.min(currentBitrateBps, ceiling);
            }
        } else {
            cleanTicks = Math.max(0, cleanTicks - 1);
        }
        if (currentBitrateBps > ceiling) {
            currentBitrateBps = ceiling;
        }
        if (lastApplyMs == 0L) {
            lastApplyMs = nowMs;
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
