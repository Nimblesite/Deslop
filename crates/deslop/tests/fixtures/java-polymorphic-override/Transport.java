package com.example.net;

public interface Transport {
    String dispatch(String endpoint, int timeoutMs, boolean retryable);
}
