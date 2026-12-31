package com.example.status;

import java.util.HashMap;
import java.util.Map;

public final class Tally {
    public static Map<String, Integer> tally(String[] words, int limit) {
        Map<String, Integer> counts = new HashMap<>();
        int seen = 0;
        for (String word : words) {
            if (seen >= limit) {
                break;
            }
            if (word != null && !word.isBlank()) {
                counts.merge(word.trim().toLowerCase(), 1, Integer::sum);
                seen++;
            }
        }
        return counts;
    }
}
