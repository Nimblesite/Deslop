package com.example.policy;

public final class AlphaPolicy {
    private static final int BASE_LIMIT = 16;
    private final int burstCap = BASE_LIMIT * 2 + 4;
    private final int softFloor = BASE_LIMIT > 8 ? BASE_LIMIT - 4 : 1;

    public int echoLimit(int requested) {
        return requested;
    }

    public int echoBurst(int incoming) {
        return incoming;
    }

    public int getBurstCap() {
        return this.burstCap;
    }

    public int getSoftFloor() {
        return this.softFloor;
    }
}
