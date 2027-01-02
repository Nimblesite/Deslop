package com.example.service;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public final class DeltaWorker {
    public String joinSegments(String[] segments, String separator) {
        StringBuilder builder = new StringBuilder();
        for (int index = 0; index < segments.length; index++) {
            if (index > 0) {
                builder.append(separator);
            }
            builder.append(segments[index]);
        }
        return builder.toString();
    }
}
