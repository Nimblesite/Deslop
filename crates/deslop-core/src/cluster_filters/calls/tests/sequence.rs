//! Short-circuit work-counter and eager-reference differential tests for
//! literal-variation call sequences ([CLONE-NOISE-LITERAL-VARIATION-CALLS]).

use super::*;
use crate::cluster_filters::snippets::{collect_snippets, Snippet};

/// The snippets of `members` read as Python.
fn python_snippets<'a>(
    members: &[Fingerprint],
    sources: &'a HashMap<FileId, Vec<u8>>,
    cache: &'a ParseCache,
) -> Result<Vec<Snippet<'a>>, &'static str> {
    collect_snippets(members, sources, PYTHON, cache).ok_or("collect snippets")
}

/// `bodies` as the owned strings a member set is built from.
fn owned<'a>(bodies: &'a [&str]) -> impl Iterator<Item = String> + 'a {
    bodies.iter().map(|body| (*body).to_owned())
}

/// Work-counter gate (#700): `is_literal_variation_call_cluster` must stop at
/// the first disagreeing member instead of walking every member of a large
/// family when member 0 and member 1 already rule out both single-call and
/// call-sequence matches.
#[test]
fn literal_variation_call_short_circuits_large_disagreeing_cluster() -> Result<(), &'static str> {
    const FAMILY_MEMBERS: usize = 32;
    const MAX_PROBED: usize = 2;
    let bodies = (0..FAMILY_MEMBERS).map(|idx| match idx {
        0 => "def f0():\n    x = 1 + 2\n    return x\n".to_owned(),
        _ => format!("def f{idx}():\n    other_{idx}(\"v{idx}\")\n"),
    });
    let (sources, members) = whole_file_members("member", bodies);
    let cache = ParseCache::new();
    let snippets = python_snippets(&members, &sources, &cache)?;
    assert!(
        !super::super::is_literal_variation_call_cluster(&snippets, &cache),
        "non-call member 0 cannot be a literal-variation call cluster"
    );
    assert!(
        cache.call_shape_entries() <= MAX_PROBED,
        "expected <= {MAX_PROBED} call_shape walks, got {}",
        cache.call_shape_entries()
    );
    assert!(
        cache.call_sequence_entries() <= MAX_PROBED,
        "expected <= {MAX_PROBED} call_sequence walks, got {}",
        cache.call_sequence_entries()
    );
    Ok(())
}

/// Differential parity test for the short-circuiting call-sequence predicate:
/// exercises mixed-length sequences where position 1 disagrees across two
/// longer members while a third shorter member shrinks `shared_len` to 1, plus
/// position-0 mismatches, inadmissible statements, empty call ranges, and
/// identical-literal pairs, proving exact agreement with the eager reference.
#[test]
fn short_circuit_call_sequence_matches_eager_reference_on_mixed_clusters(
) -> Result<(), &'static str> {
    let cases: &[(&str, &[&str], bool)] = &[
        (
            "mixed lengths: pos 1 disagrees (check_a vs check_b) but member 2 has len 1 so shared prefix len=1 agrees and varies",
            &[
                "greet(\"alpha\")\ncheck_a(1)\n",
                "greet(\"beta\")\ncheck_b(2)\n",
                "greet(\"gamma\")\n",
            ],
            true,
        ),
        (
            "mixed lengths: pos 0 disagrees so no shared prefix can exist",
            &[
                "greet(\"alpha\")\ncheck_a(1)\n",
                "other(\"beta\")\ncheck_a(2)\n",
                "greet(\"gamma\")\n",
            ],
            false,
        ),
        (
            "mixed lengths: identical string literals at shared pos 0 must NOT convict",
            &[
                "greet(\"same\")\ncheck_a(1)\n",
                "greet(\"same\")\ncheck_b(2)\n",
                "greet(\"same\")\n",
            ],
            false,
        ),
        (
            "inadmissible trailing member rejects whole cluster",
            &[
                "greet(\"alpha\")\n",
                "greet(\"beta\")\n",
                "x = 1 + 2\n",
            ],
            false,
        ),
        (
            "empty call list on one member rejects whole cluster",
            &["greet(\"alpha\")\n", "pass\n", "greet(\"gamma\")\n"],
            false,
        ),
        (
            "all members same two-call varying sequence convicts",
            &[
                "open_file(\"a.txt\")\nparse_doc(\"alpha\")\n",
                "open_file(\"b.txt\")\nparse_doc(\"beta\")\n",
            ],
            true,
        ),
    ];

    for &(label, bodies, expected) in cases {
        let (sources, members) = whole_file_members("case", owned(bodies));
        let cache = ParseCache::new();
        let snippets = python_snippets(&members, &sources, &cache)?;
        let actual = super::super::sequence::is_literal_variation_call_sequence(&snippets, &cache);
        let eager = eager_call_sequence_reference(&snippets);
        assert_eq!(
            actual, eager,
            "short-circuit diverged from eager reference on: {label}"
        );
        assert_eq!(actual, expected, "unexpected verdict on: {label}");
    }
    Ok(())
}

/// Whether `bodies`, taken in this order, vary an interpolation.
fn bodies_vary_interpolation(bodies: &[&str]) -> Result<bool, &'static str> {
    let (sources, members) = whole_file_members("order", owned(bodies));
    let cache = ParseCache::new();
    let shapes = python_snippets(&members, &sources, &cache)?
        .iter()
        .map(super::super::call_shapes_in_range)
        .collect::<Option<Vec<_>>>()
        .ok_or("call shapes")?;
    let sequences: Vec<&[super::super::CallShape]> = shapes.iter().map(AsRef::as_ref).collect();
    Ok(super::super::sequence::sequence_varies_interpolation(
        &sequences,
    ))
}

/// A copied unit is one every member carries, so a call only the longer
/// members make cannot decide, and no member order changes the verdict
/// ([CLONE-NOISE-LITERAL-VARIATION-CALLS-COPIED-UNIT]).
#[test]
fn interpolation_outside_the_shared_calls_never_decides() -> Result<(), &'static str> {
    let cases = [
        (
            [
                "open(\"a\")\nget(f\"/a/{x}\")\n",
                "open(\"b\")\nget(f\"/b/{x}\")\n",
                "open(\"c\")\n",
            ],
            false,
        ),
        (
            [
                "get(f\"/a/{x}\")\nclose(\"a\")\n",
                "get(f\"/b/{x}\")\nclose(\"b\")\n",
                "get(f\"/c/{x}\")\n",
            ],
            true,
        ),
    ];
    for (mut bodies, expected) in cases {
        for _ in 0..bodies.len() {
            assert_eq!(bodies_vary_interpolation(&bodies)?, expected, "{bodies:?}");
            bodies.rotate_left(1);
        }
    }
    Ok(())
}

/// Non-short-circuiting eager reference matching the pre-optimisation logic.
fn eager_call_sequence_reference(snippets: &[super::super::super::Snippet<'_>]) -> bool {
    let cells: Vec<_> = snippets
        .iter()
        .map(|snippet| {
            let shapes = super::super::call_shapes_in_range(snippet);
            let admissible = super::super::statements::admissible_statements(snippet).is_some();
            (admissible, shapes)
        })
        .collect();
    if !cells.iter().all(|(admissible, _)| *admissible) {
        return false;
    }
    let Some(sequences): Option<Vec<&[super::super::CallShape]>> =
        cells.iter().map(|(_, shapes)| shapes.as_deref()).collect()
    else {
        return false;
    };
    let language = snippets.first().map_or(PYTHON, |snippet| snippet.language);
    super::super::sequence::sequence_is_scenario_scaffolding(&sequences, language)
}

/// Regression pins caught on the 53-repo corpus audit against v0.54.0:
/// - JS `if (...) { console.error('a' + 'b'); }` copies with different
///   continuation indentation must never be convicted as literal variation;
/// - Rust helpers whose literal-free setup call differs in arity
///   (`parse_with_flavor(a, b)` vs `parse(a)`) must not lose arity matching;
/// - Java multi-line `+`-concatenated copies differing only in continuation
///   indentation carry identical payload bytes and must stay published.
#[test]
fn concat_whitespace_and_non_java_adapter_arity_never_hide_real_clones() {
    let cases: &[(&str, &str, [&str; 2])] = &[
        (
            "javascript",
            "JS if-guarded console.error concat copy differing only in indentation",
            [
                "if (!seen) {\n  console.error(\n    'first part ' +\n      'second part.',\n  );\n  seen = true;\n}\n",
                "if (!seen) {\n    console.error(\n      'first part ' +\n          'second part.',\n    );\n    seen = true;\n}\n",
            ],
        ),
        (
            "rust",
            "Rust helper whose setup call differs in arity across files",
            [
                "fn compile(src: &str) -> String {\n    let parsed = parse_with_flavor(src, Flavor::Default);\n    assert!(parsed.errors.is_empty(), \"{:?}\", parsed.errors);\n    compile_program(&parsed.program).expect(\"codegen should succeed\")\n}\n",
                "fn compile(source: &str) -> String {\n    let parsed = parse(source);\n    assert!(parsed.errors.is_empty(), \"{:?}\", parsed.errors);\n    compile_program(&parsed.program).expect(\"codegen\")\n}\n",
            ],
        ),
        (
            "java",
            "Java multi-line concat assertion copy differing only in continuation indentation",
            [
                "class A {\n  void check(Document doc) {\n    String out = doc.body().html();\n    assertEquals(\"<table>\\n\" +\n        \"</table>\", out);\n  }\n}\n",
                "class B {\n  void check(Document doc) {\n    String out = doc.body().html();\n    assertEquals(\"<table>\\n\" +\n            \"</table>\", out);\n  }\n}\n",
            ],
        ),
    ];
    for &(language, label, bodies) in cases {
        let mut corpus = corpus::Corpus::new(language);
        for body in bodies {
            corpus = corpus.member(
                body,
                ByteRange {
                    start: 0,
                    end: body.len(),
                },
            );
        }
        assert_eq!(
            corpus.verdict(),
            None,
            "{label} must never be convicted by the noise bank"
        );
    }
}
