package com.example.ops;

public final class Decrement {
    public static int stepCounter(int[] values, int cursor) {
        int total = 0;
        for (int item : values) {
            cursor--;
            total += item * cursor;
        }
        return total;
    }
}
