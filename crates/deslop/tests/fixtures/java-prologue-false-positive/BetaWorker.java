package com.example.service;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public final class BetaWorker {
    public Optional<String> lookupTag(Map<String, String> tags, String key) {
        String raw = tags.get(key);
        return raw == null || raw.isEmpty() ? Optional.empty() : Optional.of(raw.trim());
    }
}
