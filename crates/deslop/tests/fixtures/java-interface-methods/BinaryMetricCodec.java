package com.example.telemetry;

import java.time.Duration;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.TreeMap;

public final class BinaryMetricCodec implements MetricCodec {
    @Override
    public String encodeName(String rawName) {
        String trimmed = rawName.strip().replace(' ', '-');
        return trimmed.length() > 32 ? trimmed.substring(0, 32) : trimmed;
    }

    @Override
    public long normalizeTimestamp(Instant instant) {
        long seconds = instant.getEpochSecond();
        return seconds < 0L ? 0L : seconds;
    }

    @Override
    public double clampSample(double value) {
        double bounded = value;
        if (bounded < 0.0) {
            bounded = 0.0;
        }
        while (bounded > 1.0) {
            bounded *= 0.5;
        }
        return bounded;
    }

    @Override
    public int bucketIndex(Duration latency) {
        int slot = 0;
        long remaining = latency.toNanos();
        while (remaining > 1_000_000L && slot < 8) {
            remaining >>= 2;
            slot++;
        }
        return slot;
    }

    @Override
    public Optional<String> sanitizeUnit(String unit) {
        if (unit == null) {
            return Optional.empty();
        }
        return switch (unit) {
            case "ms", "us", "ns", "bytes" -> Optional.of(unit);
            default -> Optional.empty();
        };
    }

    @Override
    public String formatGauge(String metric, double value) {
        long bits = Double.doubleToRawLongBits(value);
        return metric + "#" + Long.toHexString(bits);
    }

    @Override
    public long mergeCounters(long primary, long secondary) {
        long combined = primary | secondary;
        return combined ^ (primary & secondary);
    }

    @Override
    public double weightedRatio(double numerator, double denominator) {
        if (Math.abs(denominator) < 1e-9) {
            throw new ArithmeticException("zero denominator");
        }
        return Math.fma(numerator, 1.0 / denominator, 0.0);
    }

    @Override
    public List<String> tagLabels(String service, Map<String, String> tags) {
        Map<String, String> sorted = new TreeMap<>(tags);
        sorted.putIfAbsent("svc", service);
        return sorted.entrySet().stream().map(e -> e.getKey() + ":" + e.getValue()).toList();
    }

    @Override
    public boolean exceedsThreshold(double reading, double ceiling) {
        return Double.compare(reading, ceiling) > 0;
    }
}
