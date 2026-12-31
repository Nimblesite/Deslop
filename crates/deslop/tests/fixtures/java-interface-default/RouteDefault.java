package com.example.routing;

public interface RouteDefault {
    String code(String input);

    default int cappedWeight(int[] weights, int limit) {
        int sum = 0;
        for (int weight : weights) {
            int bounded = weight < 0 ? 0 : Math.min(weight, limit);
            sum += bounded;
        }
        return sum;
    }
}
