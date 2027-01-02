//! [LANG-CAND-BASH] [LANG-CAND-BASH-OPERATORS] The Bash subject.

use super::*;

const SUBJECT: Subject = Subject {
    language: "bash",
    extensions: &["sh", "bash"],
    source: r#"rotate_logs() {
    local folder=$1
    local kept=10
    while [[ $kept -gt 0 && -f "$folder/current" ]]; do
        if [ -d "$folder" ]; then
            gzip "$folder/current" > "$folder/archive" || return 1
        fi
        kept=$((kept - 1))
        tail "$folder/archive" | sort >> "$folder/summary"
        diff <(sort "$folder/summary") "$folder/archive" && break
    done
    case $folder in
        /var/*) echo "system" ;;
        *) echo "user" ;;
    esac
    cat <<EOF
done
EOF
}
"#,
    span: (1, 19),
    trivia: &[
        &[],
        &[("    ", "\t")],
        &[("    ", "  ")],
        &[("local kept=10", "# how many to keep\n    local kept=10")],
        &[("|| return 1", "|| return 1 # give up")],
        &[("rotate_logs() {", "# Rotates one folder.\nrotate_logs() {")],
    ],
    near_copies: &[
        &[("]]; do", "]]\n    do")],
        &[("]; then", "]\n        then")],
        &[("folder", "target")],
        &[("kept", "remaining")],
        &[("rotate_logs", "archive_logs")],
        &[("10", "20")],
        &[("\"system\"", "\"shared\""), ("\"user\"", "\"private\"")],
        &[("folder", "target"), ("kept", "remaining"), ("10", "35")],
    ],
    renames: &[("folder", "target"), ("kept", "remaining")],
    operators: &[
        ("while [[", "until [["),
        ("-gt 0", "-lt 0"),
        ("-gt 0", "-ge 0"),
        ("-gt 0", "-eq 0"),
        ("-gt 0", "-ne 0"),
        ("0 && -f", "0 || -f"),
        ("-f \"$folder", "-d \"$folder"),
        ("-f \"$folder", "-s \"$folder"),
        ("-f \"$folder", "-x \"$folder"),
        ("-f \"$folder", "! -f \"$folder"),
        ("[ -d \"$folder\" ]", "[ -e \"$folder\" ]"),
        ("[ -d \"$folder\" ]", "[[ -d \"$folder\" ]]"),
        ("> \"$folder/archive\"", ">> \"$folder/archive\""),
        ("> \"$folder/archive\"", "< \"$folder/archive\""),
        ("|| return", "&& return"),
        ("kept - 1", "kept + 1"),
        ("kept - 1", "kept * 1"),
        ("| sort", "|& sort"),
        (">> \"$folder/summary\"", "> \"$folder/summary\""),
        ("<(sort", ">(sort"),
        ("&& break", "|| break"),
        ("\"system\" ;;", "\"system\" ;&"),
        ("\"system\" ;;", "\"system\" ;;&"),
        ("<<EOF", "<<-EOF"),
        ("kept=$((", "kept+=$(("),
        ("local folder", "export folder"),
        ("local folder", "readonly folder"),
        ("local folder", "declare folder"),
    ],
};

permutation_tests!();
