use tree_sitter::{Node, Parser};

use super::{
    is_operator_token, is_unfielded_operator, BEHAVIOUR_BEARING_TOKENS, OPERATOR_KIND_PREFIX,
    UNFIELDED_OPERATOR_PRODUCTIONS,
};

/// [PIPELINE-NORMALIZE-AST-OPERATOR] Each row's normalised kind must
/// be exactly its own token behind the namespace prefix, and no two
/// rows may name the same kind.
///
/// The kinds are written out by hand so normalisation allocates
/// nothing, and a hand-written table can pair `<<=` with `__op__<<`.
/// Nothing downstream could ever notice: two different operators
/// would simply share a leaf, `alpha <<= beta` and `alpha << beta`
/// would hash identically, and the fingerprint would certify them as
/// the same code — the exact defect this section removes, reinstated
/// for one row by a typo.
#[test]
fn every_row_is_its_own_token_behind_the_prefix() {
    for (token, kind) in BEHAVIOUR_BEARING_TOKENS {
        assert_eq!(
            *kind,
            format!("{OPERATOR_KIND_PREFIX}{token}"),
            "operator `{token}` is normalised to `{kind}`, which is not \
             its own token behind the prefix — the leaf cannot \
             discriminate the operator it stands for"
        );
    }
    let mut kinds: Vec<&str> = BEHAVIOUR_BEARING_TOKENS
        .iter()
        .map(|(_, kind)| *kind)
        .collect();
    let total = kinds.len();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(
        kinds.len(),
        total,
        "two operators share a normalised kind, so a swap between them \
         leaves the subtree hashing identically"
    );
    let mut tokens: Vec<&str> = BEHAVIOUR_BEARING_TOKENS
        .iter()
        .map(|(token, _)| *token)
        .collect();
    tokens.sort_unstable();
    tokens.dedup();
    assert_eq!(
        tokens.len(),
        total,
        "a token appears twice in the table, so which kind it \
         normalises to depends on lookup order"
    );
}

/// [PIPELINE-NORMALIZE-AST-OPERATOR] The contract normalisation rests
/// on, measured against all eight pinned grammars rather than assumed:
/// the token that decides what a production computes carries one of
/// [`is_operator_token`], and framing punctuation carries none of them.
///
/// This is the completeness check a spelling table could never be. The
/// old table enumerated operators by hand and silently dropped the
/// ones it missed — `++`/`--` under `update_expression` and
/// `delete`/`typeof`/`void` under `unary_expression` were all absent,
/// so `value++` and `value--` normalised to the same subtree. Reading
/// the grammar instead is only safe if the grammars agree, and they
/// very nearly do not: Python alone spells the field `operators`.
/// Every row below is a spelling that spelling-only or denylist
/// classification got wrong, so a grammar bump that moves any of them
/// off the field trips here rather than silently in a golden.
#[test]
fn the_grammars_mark_operators_and_only_operators() {
    for (name, language, source, behaviour, framing) in operator_field_cases() {
        let mut parser = Parser::new();
        assert!(
            parser.set_language(&language).is_ok(),
            "{name}: the pinned grammar must bind — this table is the only \
             proof the classifier matches the grammars actually shipped"
        );
        let parsed = parser.parse(source.as_bytes(), None);
        assert!(
            parsed.is_some(),
            "{name}: the probe source must parse, or the rows below are \
             measured against nothing"
        );
        let Some(tree) = parsed else { continue };
        let fields = anonymous_token_fields(tree.root_node());
        let is_operator = |token: &str| {
            fields.iter().any(|(parent, spelling, field, index)| {
                spelling == token && is_operator_token(name, parent, field.as_deref(), *index)
            })
        };
        for token in behaviour {
            assert!(
                is_operator(token),
                "{name}: `{token}` decides what its production computes, so it \
                 must survive normalisation — dropped, two different \
                 computations hash alike: {fields:?}"
            );
        }
        for token in framing {
            assert!(
                !is_operator(token),
                "{name}: `{token}` is framing — the production already says what \
                 it means. Emitting it inflates every subtree with a position no \
                 two members can disagree on: {fields:?}"
            );
        }
    }
}

/// [PIPELINE-NORMALIZE-AST-OPERATOR] A row written for one grammar
/// never answers for another.
///
/// Production names are not namespaced. `unary_expression` is a
/// production in `tree-sitter-rust`, `tree-sitter-javascript`,
/// `tree-sitter-typescript` and `tree-sitter-go`; only Rust's leaves
/// the operator unfielded, and only Rust's row is meant to fire.
/// Before the table was keyed, every one of those grammars matched
/// the Rust row — harmless only because the others field the token
/// and never reach the residual branch at all. The next collision
/// would not be harmless: a framing token in a same-named production
/// elsewhere would be emitted as an operator, inflating every subtree
/// that carries it.
///
/// Driven off [`default_parsers`] rather than a hand-written list, so
/// a newly registered grammar is covered the moment it is registered.
#[test]
fn a_row_never_reaches_a_grammar_it_was_not_written_for() {
    let registered: Vec<&'static str> = crate::pipeline::default_parsers()
        .iter()
        .map(|parser| parser.id())
        .collect();
    for (keyed, production) in UNFIELDED_OPERATOR_PRODUCTIONS {
        assert!(
            registered.contains(keyed),
            "`{keyed}/{production}` is keyed to a language no parser \
             registers, so the row is dead: {registered:?}"
        );
        for other in &registered {
            if other == keyed {
                continue;
            }
            assert!(
                !is_unfielded_operator(other, production),
                "`{production}` is a residual of `{keyed}` only, yet \
                 `{other}` classifies it as an unfielded operator too. \
                 A production name means nothing outside its own \
                 grammar, so `{other}` would emit whatever token that \
                 production carries as behaviour"
            );
        }
    }
}

/// One grammar's row: its id, the pinned grammar, a source exercising
/// its operators, the spellings that must survive normalisation, and
/// the framing tokens that must not.
type OperatorFieldCase = (
    &'static str,
    tree_sitter::Language,
    &'static str,
    Vec<&'static str>,
    Vec<&'static str>,
);

/// `(language, source, behaviour spellings, framing spellings)` for
/// every grammar the engine ships.
///
/// Behaviour entries are tokens that must never collapse into one
/// another; framing entries are the exact tokens whose emission
/// inflated the committed goldens.
fn operator_field_cases() -> Vec<OperatorFieldCase> {
    vec![
        (
            "javascript",
            tree_sitter_javascript::LANGUAGE.into(),
            "let a = b + c; a++; a--; a -= 2; delete o.k; typeof v; void v; \
             const t = x < y && p ?? q; const j = <Tag attr={v}>hi</Tag>;",
            vec![
                "+", "++", "--", "-=", "delete", "typeof", "void", "<", "&&", "??",
            ],
            vec![";", ".", "{", "}", "</", ">", "let", "const"],
        ),
        (
            "typescript",
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            "const a: number = b + c; let d = e < f && g !== h; d ||= i; j++; \
             const k: Array<number> = [];",
            vec!["+", "<", "&&", "!==", "||=", "++"],
            vec![":", ";", ",", "[", "]", "const", "let"],
        ),
        (
            "rust",
            tree_sitter_rust::LANGUAGE.into(),
            "fn f<T>(v: &Vec<T>) -> usize { let g = |x: usize| x + 1; \
             println!(\"{}\", g(v.len())); if v.len() < 2 { v.len() * 2 } else { !0 } }",
            vec!["+", "*", "<", "!"],
            vec![">", "&", "|", "->", ":", ";", ".", "{", "}"],
        ),
        (
            "go",
            tree_sitter_go::LANGUAGE.into(),
            "package m\nfunc f(p *int, xs ...int) int { c := *p + len(xs); c -= 1; \
             if c < 2 && c != 0 { c *= 2 }; return -c }\n",
            vec!["+", "-=", "<", "&&", "!=", "*=", "-"],
            vec!["...", "(", ")", ",", "{", "}", ":="],
        ),
        (
            "c",
            tree_sitter_c::LANGUAGE.into(),
            "int f(int *p, int n) { int c = p[0] + n; int *q = &c; c -= 1; \
             if (c < 2 && c != 0) { c *= 2; } return -c + q[0]; }\n",
            vec!["+", "-=", "<", "&&", "!=", "*=", "-", "&"],
            vec!["(", ")", ",", "{", "}", ";", "*"],
        ),
        (
            "python",
            tree_sitter_python::LANGUAGE.into(),
            "def f(a, b):\n    c = a + b\n    c -= 1\n    \
             if a < b and a != b and a is not b and a in [b]:\n        c *= 2\n    \
             return not c\n",
            vec!["+", "-=", "<", "and", "!=", "is not", "in", "*=", "not"],
            vec![":", ",", "(", ")", "[", "]", "="],
        ),
        (
            "csharp",
            tree_sitter_c_sharp::LANGUAGE.into(),
            "class K { int F(int a, int b) { var c = a + b; c -= 1; \
             if (a < b && a != b) c *= 2; return -c; } }",
            vec!["+", "-=", "<", "&&", "!=", "*=", "-"],
            vec![";", ",", "(", ")", "{", "}"],
        ),
        (
            "php",
            tree_sitter_php::LANGUAGE_PHP.into(),
            "<?php function f($a, $b) { $c = $a + $b; $c -= 1; \
             if ($a < $b && $a !== $b) { $c *= 2; } return !$c; }",
            vec!["+", "-=", "<", "&&", "!==", "*=", "!"],
            vec![";", ",", "(", ")", "{", "}"],
        ),
        (
            "dart",
            tree_sitter_dart::LANGUAGE.into(),
            "int f(int a, int b) { var c = a + b - 1; c *= 2; c ~/= 3; \
             var d = a % b; var e = a << 2 | b >> 1 & 3 ^ 7; \
             var g = a / b; var h = a ?? b; \
             if (a < b && a != b || a >= b) { c = ~c; } \
             var i = !(a > b); c++; c--; return -c; }",
            vec![
                "+", "-", "*=", "~/=", "%", "<<", "|", ">>", "&", "^", "/", "??", "<", "&&", "!=",
                "||", ">=", "~", "!", ">", "++", "--",
            ],
            vec![";", ",", "(", ")", "{", "}", "var"],
        ),
    ]
    .into_iter()
    .chain(c_like_and_shell_cases())
    .collect()
}

/// The C++, Bash and Java rows of [`operator_field_cases`].
fn c_like_and_shell_cases() -> Vec<OperatorFieldCase> {
    vec![
        (
            "cpp",
            tree_sitter_cpp::LANGUAGE.into(),
            "int f(int *p, int n) { int c = p[0] + n; c -= 1; \
             if (c < 2 && c != 0) { c *= 2; } \
             auto g = [n](int a) { return a << 1; }; return -c + g(n); }\n",
            vec!["+", "-=", "<", "&&", "!=", "*=", "<<", "-"],
            vec!["(", ")", ",", "{", "}", ";", "*", "[", "]"],
        ),
        (
            "bash",
            tree_sitter_bash::LANGUAGE.into(),
            "while [[ $n -gt 0 && -f $p ]]; do a | b >> log || c > out; \
             n=$((n - 1)); done\nuntil false; do x+=1; a |& b; done\n\
             if [ -d $p ]; then diff <(a) x; tee >(b); fi\n\
             case $n in a) x ;& b) y ;;& c) z ;; esac\n",
            vec![
                "&&", "|", "|&", ">>", ">", "||", "-", "=", "+=", "while", "until", "[[", "[",
                "<(", ">(", ";&", ";;&",
            ],
            vec![
                ";", "do", "done", "]]", "]", "$((", "))", ")", ";;", "then", "fi", "esac",
            ],
        ),
        (
            "java",
            tree_sitter_java::LANGUAGE.into(),
            "class K { int f(int a, int b) { int c = a + b; c -= 1; c++; c--; \
             if (a < b && a != b) { c >>>= 1; } return -c; } }\n",
            vec!["+", "-=", "++", "--", "<", "&&", "!=", ">>>=", "-"],
            vec![";", ",", "(", ")", "{", "}"],
        ),
    ]
}

/// Every anonymous token in the tree as
/// `(parent kind, spelling, field name, child index)`.
fn anonymous_token_fields(root: Node<'_>) -> Vec<(String, String, Option<String>, usize)> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        for (index, child) in node.children(&mut cursor).enumerate() {
            if !child.is_named() {
                let field = u32::try_from(index)
                    .ok()
                    .and_then(|position| node.field_name_for_child(position))
                    .map(str::to_owned);
                found.push((
                    node.kind().to_owned(),
                    child.kind().to_owned(),
                    field,
                    index,
                ));
            }
            stack.push(child);
        }
    }
    found
}
