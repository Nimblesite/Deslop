package com.example.ops;

public final class IncrementCopy {
    public static int advanceTotal(int[] items, int offset) {
        int sum = 0;
        for (int entry : items) {
            offset++;
            sum += entry * offset;
        }
        return sum;
    }
}
