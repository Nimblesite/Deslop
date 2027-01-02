package com.example.telemetry;

import java.time.Duration;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;

public final class JsonMetricCodec implements MetricCodec {
    @Override
    public String encodeName(String rawName) {
        StringBuilder out = new StringBuilder("\"");
        for (int index = 0; index < rawName.length(); index++) {
            char ch = rawName.charAt(index);
            out.append(Character.isLetterOrDigit(ch) ? Character.toLowerCase(ch) : '_');
        }
        return out.append('"').toString();
    }

    @Override
    public long normalizeTimestamp(Instant instant) {
        return instant.getEpochSecond() * 1000L + instant.getNano() / 1_000_000L;
    }

    @Override
    public double clampSample(double value) {
        if (Double.isNaN(value)) {
            return 0.0;
        }
        return Math.min(10_000.0, Math.max(-10_000.0, value));
    }

    @Override
    public int bucketIndex(Duration latency) {
        long ms = latency.toMillis();
        if (ms < 10) {
            return 0;
        } else if (ms < 100) {
            return 1;
        } else if (ms < 500) {
            return 2;
        }
        return 3;
    }

    @Override
    public Optional<String> sanitizeUnit(String unit) {
        return Optional.ofNullable(unit).map(String::trim).filter(u -> !u.isEmpty());
    }

    @Override
    public String formatGauge(String metric, double value) {
        return String.format(Locale.ROOT, "{\"name\":%s,\"v\":%.2f}", encodeName(metric), value);
    }

    @Override
    public long mergeCounters(long primary, long secondary) {
        return Math.addExact(Math.max(0L, primary), Math.max(0L, secondary));
    }

    @Override
    public double weightedRatio(double numerator, double denominator) {
        return denominator == 0.0 ? 0.0 : (numerator / denominator) * 100.0;
    }

    @Override
    public List<String> tagLabels(String service, Map<String, String> tags) {
        List<String> pairs = new ArrayList<>();
        pairs.add("service=" + service);
        tags.forEach((key, val) -> pairs.add(key + "=" + val));
        return pairs;
    }

    @Override
    public boolean exceedsThreshold(double reading, double ceiling) {
        return Double.isFinite(reading) && reading > ceiling;
    }
}
