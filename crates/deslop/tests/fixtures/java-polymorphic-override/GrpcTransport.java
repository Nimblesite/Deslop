package com.example.net;

public final class GrpcTransport implements Transport {
    @Override
    public String dispatch(String endpoint, int timeoutMs, boolean retryable) {
        if (endpoint == null || endpoint.isEmpty()) {
            throw new IllegalArgumentException("missing endpoint");
        }
        StringBuilder frame = new StringBuilder("grpc:");
        for (int attempt = 0; attempt < (retryable ? 3 : 1); attempt++) {
            frame.append(endpoint).append('#').append(timeoutMs + attempt);
        }
        return frame.toString();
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
