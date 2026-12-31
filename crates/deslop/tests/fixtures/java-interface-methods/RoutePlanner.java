package com.example.routing;

import java.time.Duration;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public interface RoutePlanner {

    String canonicalStop(String stopCode);

    long epochMinute(Instant departure);

    double gradePenalty(double incline);

    int transferTier(Duration layover);

    Optional<String> resolveCorridor(String alias);

    String legSummary(String origin, double distanceKm);

    long combineFares(long baseFare, long zoneSurcharge);

    double averageSpeed(double distanceKm, double hours);

    List<String> activeAlerts(String lineId, Map<String, String> advisories);

    boolean fitsClearance(double vehicleHeight, double bridgeHeight);
}
