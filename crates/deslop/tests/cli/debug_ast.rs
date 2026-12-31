//! `--debug-ast` ([PIPELINE-NORMALIZE-AST]): the committed per-language
//! goldens, the contract each golden must satisfy on its own terms, and
//! the flag's error and help surfaces.

use deslop_core::lang::operators::OPERATOR_KIND_PREFIX;

use super::support::*;

// Implements [PIPELINE-NORMALIZE-AST] golden guard, in two halves.
//
// **Unchanged**: `--debug-ast` on a hand-picked per-language fixture
// must match the committed expected dump byte-for-byte. Any drift in
// the grammar version, the `normalise_kind` match arms, or the
// child-ordering policy trips this — which is exactly what we want,
// because any of those changes silently alters the fingerprint and
// invalidates every user's cache.
//
// **Correct**: the committed dump must also satisfy the normalisation
// contract on its own terms (`assert_dump_is_correct`). Equality alone
// only proves the tool still agrees with a file the tool wrote, so a
// wrong expectation is self-certifying: every one of these goldens
// recorded `__file__` spanning trivia the normaliser had already
// dropped — 759 bytes of comments in Go, 52 in F#, the trailing
// newline in all eleven — and the byte-for-byte check called it
// expected for as long as the fixtures existed. Regenerating a golden
// is therefore never the remedy on its own; the new dump has to be
// shown correct, and these invariants are what show it.
//
// Each fixture exercises identifier collapse, literal collapse,
// comment drop, and the language-specific structural forms most
// likely to shift between grammar patch releases.
//
// See `crates/deslop/tests/fixtures/AST-GOLDEN-README.md` before
// regenerating any of these files.

/// Every committed golden as `(fixture directory, sample file)`, in the
/// order the languages were added, with what each sample exercises.
/// Any grammar bump or `normalise_kind` edit trips its byte-for-byte check.
const AST_GOLDENS: &[(&str, &str)] = &[
    ("ast-golden-csharp", "Sample.cs"),
    ("ast-golden-rust", "Sample.rs"),
    ("ast-golden-python", "Sample.py"),
    // [LANG-CAND-DART] golden: Sample.dart exercises identifier collapse,
    // every Dart literal form (string interpolation, int, double, bool,
    // `null`), comment + doc-comment drop, and the Dart-3 structural forms
    // most likely to shift between grammar patch releases (records, switch
    // expression with record/variable/wildcard patterns + guard).
    ("ast-golden-dart", "Sample.dart"),
    // [LANG-CAND-JAVASCRIPT] golden: Sample.js exercises the shared
    // ECMAScript-family identifier/literal/comment normalisation path with
    // template strings, object shorthand, ternaries, and regex literals.
    ("ast-golden-javascript", "Sample.js"),
    // [LANG-CAND-TYPESCRIPT] golden: Sample.ts exercises the shared
    // ECMAScript-family normaliser plus TypeScript-only type alias,
    // optional property, type annotation, and generic wrapper nodes.
    ("ast-golden-typescript", "Sample.ts"),
    // [LANG-CAND-TYPESCRIPT] golden: Sample.tsx proves TSX reaches the
    // same normaliser through the separate TSX grammar entry point and
    // preserves JSX structure while collapsing JSX text/literals.
    ("ast-golden-tsx", "Sample.tsx"),
    // [PARSE-PHP-NORMALIZE] golden: Sample.php exercises identifier collapse
    // (`name`), literal collapse (string, integer, float, boolean, null),
    // comment and doc-comment drop, and the PHP structural forms most likely
    // to shift between grammar patch releases (class, method, for-loop,
    // cast).
    ("ast-golden-php", "Sample.php"),
    // [PARSE-FSHARP-NORMALIZE] golden: Sample.fs exercises identifier collapse
    // (`identifier`/`op_identifier` under the `long_identifier` wrappers),
    // literal collapse (string, float, bool, char, hex `int`, and the unit
    // value `()`), line / xml-doc / block comment drop, and the F# structural
    // forms most likely to shift between grammar patch releases (module,
    // nested `let ... in` desugaring, typed binding, if/else).
    ("ast-golden-fsharp", "Sample.fs"),
    // [LANG-CAND-GO] golden: Sample.go exercises identifier collapse
    // (`identifier`, `field_identifier`, `type_identifier`,
    // `package_identifier` in a qualified type, `blank_identifier`, and
    // `label_name`), literal collapse (int, float, imaginary, rune,
    // interpreted + raw strings with escape sequences, `true`, `false`,
    // `nil`, `iota`), line / block comment drop, and the Go structural
    // forms most likely to shift between grammar patch releases (struct,
    // method with receiver, labeled loop, expression switch, composite
    // literal). It also pins the shapes that are Go's alone and appear in no
    // other golden: `interface_type` with method specs, struct field tags,
    // `type_parameter_list` on both a generic type and a generic function,
    // `variadic_parameter_declaration`, directional `channel_type`s,
    // `go_statement`, `defer_statement`, `send_statement`,
    // `select_statement` with communication and default arms,
    // `type_switch_statement` with multi-type / interface / nil cases,
    // `range_clause` over a channel, and `generic_type` instantiation.
    ("ast-golden-go", "Sample.go"),
    // [LANG-CAND-C] golden: identifier / field / type / label / primitive
    // collapse, literal collapse (number, char with escape, string content,
    // concatenated string wrapper kept), comment drop, and the preprocessor
    // nodes kept structural so [LANG-CAND-C-PREPROC] can suppress them.
    ("ast-golden-c", "Sample.c"),
    // [LANG-CAND-JAVA] golden: identifier / type / primitive collapse,
    // numeric / char / string / text-block / boolean / null literal collapse,
    // line and Javadoc block comment drop, and unfielded update_expression
    // operators (`++` / `--`) kept distinct alongside binary/unary/shift ops.
    ("ast-golden-java", "Sample.java"),
    // [LANG-CAND-CPP] golden: the tables C++ shares with C plus its own
    // rows — namespace and `auto` collapse, raw-string and literal-suffix
    // collapse — over modules, concepts, templates, member declarations,
    // lambdas, `if consteval`, explicit object parameters and coroutines,
    // none of which the last crates.io release of the grammar could read.
    ("ast-golden-cpp", "Sample.cpp"),
    // [LANG-CAND-BASH] golden: variable collapse, word / string / heredoc
    // collapse, shebang drop, the named test operators kept by spelling
    // (`-z`, `-f`, `=~`), and the unfielded tokens kept per production
    // (`&&` / `||`, `|` / `|&`, `>` / `>>`, `while` / `until`, `=` / `+=`).
    ("ast-golden-bash", "Sample.sh"),
    // [LANG-CAND-JAVASCRIPT] golden: Sample.jsx proves the plain JavaScript
    // grammar's JSX path normalises identically — and pins that JSX text AND
    // html_character_reference entities (`&amp;`, `&copy;`) both collapse to
    // the literal placeholder rather than leaking entity structure into the
    // fingerprint.
    ("ast-golden-jsx", "Sample.jsx"),
];

/// Every golden is unchanged and correct; a failure names the fixture
/// that drifted.
#[test]
fn debug_ast_dump_matches_committed_goldens() -> Result<()> {
    for (fixture_dir, sample) in AST_GOLDENS {
        assert_ast_golden(fixture_dir, sample)?;
    }
    Ok(())
}

fn assert_ast_golden(fixture_dir: &str, sample_name: &str) -> Result<()> {
    let source = fixture(fixture_dir).join(sample_name);
    let expected_path = fixture(fixture_dir).join("Sample.expected.ast");
    let expected = fs::read_to_string(&expected_path)?;
    let mut cmd = Command::cargo_bin("deslop")?;
    let output = cmd
        .arg("--debug-ast")
        .arg(&source)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let actual = String::from_utf8(output)?;
    assert_eq!(
        actual,
        expected,
        "AST dump drifted from {}. Regenerating is NOT the default remedy — \
         prove the new dump satisfies the contract first; the committed file \
         is only a golden while it is correct.\n\
         If the new dump IS correct, the normalised tree has changed meaning \
         while the parse store's blob layout has not, so **bump \
         `fpcache::blob::SEMANTIC_EPOCH`** in the same change \
         ([PIPELINE-INCREMENTAL-INTEGRITY]). Blobs are addressed by \
         `(language, tool_version, min_nodes, source_hash)` and the workspace \
         version is the permanently-reused `0.0.0-dev`, so without that bump \
         every already-stored tree stays addressable and a warm run serves \
         the pre-change normalisation — the one way a warm report can differ \
         from the cold report of the same tree.",
        expected_path.display(),
    );
    assert_dump_is_correct(&expected, &fs::read(&source)?, fixture_dir);
    Ok(())
}

/// One line of a `--debug-ast` dump: `<indent><kind> [start..end]`.
struct DumpNode {
    depth: usize,
    kind: String,
    start: u64,
    end: u64,
}

/// [PIPELINE-NORMALIZE-AST] Asserts the committed dump is *correct*, not
/// merely unchanged.
///
/// Byte-for-byte equality alone cannot say a golden is right: regenerating
/// the file promotes whatever the current build emits to "expected". That
/// is precisely how `__file__` came to claim 759 bytes of dropped Go
/// comments and 52 of F# — wrong in the tree for as long as the fixtures
/// existed, and invisible because the only check compared the tool against
/// a file the tool wrote. These invariants come from the contract instead,
/// so a regenerated dump that re-admits trivia fails here even though it
/// matches the committed bytes exactly.
fn assert_dump_is_correct(dump: &str, source: &[u8], label: &str) {
    let source_len = u64::try_from(source.len()).unwrap_or(u64::MAX);
    let nodes: Vec<DumpNode> = dump.lines().filter_map(parse_dump_line).collect();
    assert!(!nodes.is_empty(), "{label}: dump has no nodes");
    for node in &nodes {
        assert!(
            node.start < node.end && node.end <= source_len,
            "{label}: {} [{}..{}] is not a valid range over {source_len} bytes",
            node.kind,
            node.start,
            node.end,
        );
        assert!(
            !node.kind.contains("comment"),
            "{label}: comment node {} survived normalisation",
            node.kind,
        );
    }
    assert_root_spans_retained_children(&nodes, label);
    assert_ranges_nest(&nodes, label);
    assert_operators_carry_their_token(&nodes, source, label);
}

/// [PIPELINE-NORMALIZE-AST-OPERATOR] Every operator leaf must be named
/// by the token it stands for, and its name must be the bytes it spans.
///
/// This is what stops the golden from being self-certifying on the one
/// axis that matters most here. A dump full of a shared `__op__`
/// placeholder is byte-for-byte stable and completely wrong: it records
/// a tree in which `alpha + beta` and `alpha - beta` are the same
/// subtree, and regenerating the file would promote that to "expected"
/// exactly as it once promoted the dropped Go comments. Reading the
/// name back out of the source proves the leaf discriminates, and it
/// proves it against the fixture rather than against the tool.
fn assert_operators_carry_their_token(nodes: &[DumpNode], source: &[u8], label: &str) {
    let operators = nodes
        .iter()
        .filter(|node| node.kind.starts_with(OPERATOR_KIND_PREFIX));
    for node in operators {
        let range = usize::try_from(node.start)
            .ok()
            .zip(usize::try_from(node.end).ok());
        let spanned = range
            .and_then(|(start, end)| source.get(start..end))
            .map_or_default(String::from_utf8_lossy);
        assert_eq!(
            node.kind,
            format!("{OPERATOR_KIND_PREFIX}{spanned}"),
            "{label}: operator leaf `{}` at [{}..{}] spans `{spanned}`. An \
             operator leaf named anything but its own token cannot tell `+` \
             from `-`, and every signal taken from the digest inherits that",
            node.kind,
            node.start,
            node.end,
        );
    }
}

/// Splits `<indent><kind> [start..end]`; indent is two spaces per level.
/// Returns `None` for a blank or malformed line so the caller's other
/// invariants still run over the lines that did parse.
fn parse_dump_line(line: &str) -> Option<DumpNode> {
    let body = line.trim_start_matches(' ');
    let open = body.rfind(" [")?;
    let span = body.get(open.saturating_add(2)..)?;
    let (start, end) = span.trim_end_matches(']').split_once("..")?;
    Some(DumpNode {
        depth: line.len().saturating_sub(body.len()) / 2,
        kind: body.get(..open)?.to_owned(),
        start: start.parse().ok()?,
        end: end.parse().ok()?,
    })
}

/// The synthetic root must span exactly what normalisation kept. Tree-sitter's
/// parse root also covers leading and trailing trivia the normaliser dropped,
/// so inheriting it reports bytes contributing zero nodes to any match.
fn assert_root_spans_retained_children(nodes: &[DumpNode], label: &str) {
    let Some(root) = nodes.first() else { return };
    assert_eq!(root.kind, "__file__", "{label}: root must be __file__");
    let child_depth = root.depth.saturating_add(1);
    let children = nodes.iter().filter(|node| node.depth == child_depth);
    let spans: Vec<(u64, u64)> = children.map(|node| (node.start, node.end)).collect();
    let (Some(start), Some(end)) = (
        spans.iter().map(|span| span.0).min(),
        spans.iter().map(|span| span.1).max(),
    ) else {
        return;
    };
    assert_eq!(
        (root.start, root.end),
        (start, end),
        "{label}: __file__ [{}..{}] must span exactly the retained children \
         [{start}..{end}] — the difference is dropped trivia being reported \
         as duplicated code",
        root.start,
        root.end,
    );
}

/// Every node sits inside its nearest shallower ancestor.
fn assert_ranges_nest(nodes: &[DumpNode], label: &str) {
    let mut ancestors: Vec<&DumpNode> = Vec::new();
    for node in nodes {
        while ancestors.last().is_some_and(|top| top.depth >= node.depth) {
            let _popped = ancestors.pop();
        }
        if let Some(parent) = ancestors.last() {
            assert!(
                node.start >= parent.start && node.end <= parent.end,
                "{label}: {} [{}..{}] escapes parent {} [{}..{}]",
                node.kind,
                node.start,
                node.end,
                parent.kind,
                parent.start,
                parent.end,
            );
        }
        ancestors.push(node);
    }
}

// Implements [PIPELINE-NORMALIZE-AST] unsupported-extension: running
// `--debug-ast` on a file whose extension no parser claims must exit
// non-zero with a clear error, not panic or emit an empty dump.
#[test]
fn debug_ast_rejects_unknown_extension() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.unknown");
    fs::write(&path, "// not a supported language\n")?;
    let mut cmd = Command::cargo_bin("deslop")?;
    let _assertion = cmd
        .arg("--debug-ast")
        .arg(&path)
        .assert()
        .failure()
        .stderr(contains("no language parser matches extension"));
    Ok(())
}

// Implements [PIPELINE-NORMALIZE-AST] help-text exposure: the
// `--debug-ast` developer flag must be documented.
#[test]
fn help_text_documents_debug_ast_flag() -> Result<()> {
    assert_help_documents("--debug-ast")
}
