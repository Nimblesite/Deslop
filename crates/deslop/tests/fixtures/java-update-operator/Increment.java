package com.example.ops;

public final class Increment {
    public static int stepCounter(int[] values, int cursor) {
        int total = 0;
        for (int item : values) {
            cursor++;
            total += item * cursor;
        }
        return total;
    }
}
