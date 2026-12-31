package com.example.telemetry;

import java.time.Duration;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public interface MetricCodec {

    String encodeName(String rawName);

    long normalizeTimestamp(Instant instant);

    double clampSample(double value);

    int bucketIndex(Duration latency);

    Optional<String> sanitizeUnit(String unit);

    String formatGauge(String metric, double value);

    long mergeCounters(long primary, long secondary);

    double weightedRatio(double numerator, double denominator);

    List<String> tagLabels(String service, Map<String, String> tags);

    boolean exceedsThreshold(double reading, double ceiling);
}
