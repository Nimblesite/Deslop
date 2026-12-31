package com.example.billing;

import java.util.List;

public final class Alpha {
    public static long accumulate(int limit) {
        long total = 0;
        for (int index = 1; index <= limit; index++) {
            if (index % 2 == 0) {
                total += index * 3L;
            } else {
                total += 1L;
            }
        }
        return total;
    }
}
