//! [LANG-CAND-CPP] The C++ subject.

use super::*;

const SUBJECT: Subject = Subject {
    language: "cpp",
    extensions: &[
        "cpp", "cc", "cxx", "hpp", "hh", "hxx", "ipp", "tpp", "ixx", "cppm", "h",
    ],
    source: r#"namespace meters {
long settle(const std::vector<long>& readings, int floor, bool strict) {
    long total = 10;
    std::size_t cursor = 0;
    auto scale = [=](long value) { return value % 5; };
    while (cursor < readings.size() && total != 99) {
        const auto reading = readings[cursor];
        if (reading >= floor || strict) {
            total += scale(reading) * 3;
        } else {
            total = total - (reading / 7);
        }
        total ^= reading << 2;
        cursor++;
    }
    log_line(strict ? "strict" : "loose");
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
        &[("long total = 10;", "// running total\n    long total = 10;")],
        &[("total += scale", "total += /* weight */ scale")],
        &[("long settle", "/// Settles the readings.\nlong settle")],
    ],
    near_copies: &[
        &[("total", "running")],
        &[("reading", "sample")],
        &[("settle", "reconcile"), ("meters", "ledgers")],
        &[("10", "20"), ("99", "0x7f")],
        &[("\"strict\"", "\"tight\""), ("\"loose\"", "\"slack\"")],
        &[
            ("total", "running"),
            ("reading", "sample"),
            ("cursor", "position"),
            ("floor", "minimum"),
            ("99", "1'000"),
        ],
    ],
    renames: &[
        ("total", "running"),
        ("reading", "sample"),
        ("cursor", "position"),
        ("floor", "minimum"),
    ],
    operators: &[
        ("[=]", "[&]"),
        ("value % 5", "value / 5"),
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
        ("total += scale", "total -= scale"),
        ("total += scale", "total *= scale"),
        ("total += scale", "total = scale"),
        (") * 3", ") + 3"),
        ("total - (", "total + ("),
        ("reading / 7", "reading * 7"),
        ("total ^=", "total |="),
        ("total ^=", "total &="),
        ("total ^=", "total <<="),
        ("reading << 2", "reading >> 2"),
        ("cursor++", "cursor--"),
        ("cursor++", "++cursor"),
        ("return -total", "return ~total"),
        ("return -total", "return +total"),
        ("return -total", "return total"),
    ],
};

permutation_tests!();
