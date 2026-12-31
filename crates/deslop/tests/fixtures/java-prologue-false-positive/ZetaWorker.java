package com.example.service;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;
import java.util.Optional;

public final class ZetaWorker {
    public int countVowels(String text) {
        int matches = 0;
        for (int cursor = 0; cursor < text.length(); cursor++) {
            switch (Character.toLowerCase(text.charAt(cursor))) {
                case 'a', 'e', 'i', 'o', 'u' -> matches++;
                default -> {}
            }
        }
        return matches;
    }
}
