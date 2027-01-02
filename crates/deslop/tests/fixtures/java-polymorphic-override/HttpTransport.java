package com.example.net;

public final class HttpTransport implements Transport {
    @Override
    public String dispatch(String endpoint, int timeoutMs, boolean retryable) {
        String prefix = retryable ? "retry-http://" : "http://";
        int bounded = Math.max(100, timeoutMs);
        return prefix + endpoint + "?t=" + bounded;
    }

    @Override
    public String toString() {
        StringBuilder out = new StringBuilder();
        out.append("transport=");
        out.append(getClass().getSimpleName());
        out.append(";active=true");
        out.append(";version=2");
        return out.toString();
    }
}
