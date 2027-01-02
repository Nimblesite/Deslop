package com.example.status;

public final class Describe {
    public static String describe(int code) {
        if (code == 200) {
            return "ok";
        }
        if (code == 404) {
            return "missing";
        }
        if (code == 500) {
            return "error";
        }
        return "unknown";
    }
}
