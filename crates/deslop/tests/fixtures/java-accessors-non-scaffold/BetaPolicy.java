package com.example.quota;

public final class BetaPolicy {
    private static final int SEED_QUOTA = 16;
    private final int peakCeiling = SEED_QUOTA * 2 + 4;
    private final int minReserve = SEED_QUOTA > 8 ? SEED_QUOTA - 4 : 1;

    public int mirrorQuota(int demanded) {
        return demanded;
    }

    public int mirrorPeak(int supplied) {
        return supplied;
    }

    public int getPeakCeiling() {
        return this.peakCeiling;
    }

    public int getMinReserve() {
        return this.minReserve;
    }
}
