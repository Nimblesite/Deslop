package com.example.telemetry;

public interface MetricDefault {
    String label(String raw);

    default int boundedScore(int[] readings, int cap) {
        int total = 0;
        for (int reading : readings) {
            int clamped = reading < 0 ? 0 : Math.min(reading, cap);
            total += clamped;
        }
        return total;
    }
}
