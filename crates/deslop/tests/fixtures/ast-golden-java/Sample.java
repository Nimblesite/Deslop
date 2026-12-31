// Exercises Java normalisation: identifier/type/primitive collapse,
// numeric/char/string/text-block/boolean/null literal collapse,
// comment drop (line and Javadoc), and structural Java forms.
package com.example.sample;

import java.util.List;

/**
 * Sample Java types and control flow for AST golden coverage.
 */
public final class Sample {
    public record Point(int x, long y) {}

    public enum Phase {
        IDLE,
        RUNNING,
        DONE
    }

    public interface Metric {
        int measure(Point point);
    }

    private static final String BANNER = """
            sample
            multiline
            """;

    @Override
    public String toString() {
        return BANNER + "done\n" + '\t';
    }

    public int evaluate(List<Point> points, boolean enabled) {
        if (!enabled || points == null) {
            return 0;
        }
        int total = 0xFF + 0b1010 + 077;
        double scale = 2.5e1 + 0x1.0p2;
        for (int index = 0; index < points.size(); index++) {
            Point current = points.get(index);
            int delta = current.x() >>> 1;
            if (delta > 0) {
                total += (int) (delta * scale);
            } else {
                total--;
            }
        }
        for (Point item : points) {
            switch (item.x()) {
                case 0 -> total += 1;
                default -> total += item.x();
            }
        }
        return total;
    }
}
