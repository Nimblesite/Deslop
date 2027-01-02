package com.example.service;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public final class GammaWorker {
    public boolean isExpired(Instant issuedAt, Instant now, long ttlSeconds) {
        return issuedAt.plusSeconds(ttlSeconds).isBefore(now);
    }
}
