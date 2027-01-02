//! [LANG-CAND-JAVA] The Java subject.

use super::*;

const SUBJECT: Subject = Subject {
    language: "java",
    extensions: &["java"],
    source: r#"final class Meter {
    static long settle(long[] readings, int floor, boolean strict) {
        long total = 10;
        int cursor = 0;
        while (cursor < readings.length && total != 99) {
            long reading = readings[cursor];
            if (reading >= floor || strict) {
                total += reading * 3;
            } else {
                total = total - (reading / 7);
            }
            total ^= reading << 2;
            cursor++;
        }
        String label = strict ? "strict" : "loose";
        System.out.println(label);
        return -total;
    }
}
"#,
    span: (2, 18),
    trivia: &[
        &[],
        &[("    ", "\t")],
        &[("    ", "  ")],
        &[("\n", "\n\n")],
        &[(") {", ")\n{")],
        &[(
            "long total = 10;",
            "// running total\n        long total = 10;",
        )],
        &[(
            "total += reading * 3;",
            "total += /* weight */ reading * 3; // tripled",
        )],
        &[(
            "    static long",
            "    /** Settles the readings. */\n    static long",
        )],
    ],
    near_copies: &[
        &[("total", "running")],
        &[("reading", "sample")],
        &[("settle", "reconcile"), ("Meter", "Ledger")],
        &[("10", "20"), ("99", "0x7f")],
        &[("\"strict\"", "\"tight\""), ("\"loose\"", "\"slack\"")],
        &[
            ("total", "running"),
            ("reading", "sample"),
            ("cursor", "position"),
            ("floor", "minimum"),
            ("99", "1_000"),
        ],
    ],
    renames: &[
        ("total", "running"),
        ("reading", "sample"),
        ("cursor", "position"),
        ("floor", "minimum"),
    ],
    operators: &[
        ("cursor < readings", "cursor > readings"),
        ("cursor < readings", "cursor <= readings"),
        ("&& total", "|| total"),
        ("&& total", "& total"),
        ("total != 99", "total == 99"),
        ("reading >= floor", "reading > floor"),
        ("reading >= floor", "reading <= floor"),
        ("|| strict", "&& strict"),
        ("|| strict", "| strict"),
        ("|| strict", "|| !strict"),
        ("total += reading", "total -= reading"),
        ("total += reading", "total *= reading"),
        ("total += reading", "total = reading"),
        ("reading * 3", "reading + 3"),
        ("reading * 3", "reading % 3"),
        ("total - (", "total + ("),
        ("reading / 7", "reading * 7"),
        ("total ^=", "total |="),
        ("total ^=", "total &="),
        ("total ^=", "total >>>="),
        ("reading << 2", "reading >> 2"),
        ("reading << 2", "reading >>> 2"),
        ("cursor++", "cursor--"),
        ("cursor++", "++cursor"),
        ("return -total", "return ~total"),
        ("return -total", "return +total"),
        ("return -total", "return total"),
    ],
};

permutation_tests!();
