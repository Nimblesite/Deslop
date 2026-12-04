//! Dart language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] and [LANG-CAND-DART] using the
//! `tree-sitter-dart` grammar (nielsenko fork, Dart 3.x: records,
//! patterns, class modifiers, extension types, null-aware elements).
//! Normalisation follows the same Type-2-invariance principle as the
//! other plug-ins ([CLONE-TYPE-TAXONOMY]):
//!
//! - `identifier`, `identifier_dollar_escaped`, `type_identifier` →
//!   `"__ident__"` so renamed variables / type names hash identically.
//!   Structural wrappers (`type`, `extension_type_name`, `typed_identifier`,
//!   `type_parameter`) pass through so generic / annotation shape survives.
//! - Every numeric / boolean / `null` / symbol literal and every string
//!   form (single / double / multiline / raw quote variants and their
//!   `template_chars_*` text chunks) → `"__literal__"`. Collapsing the
//!   outer string node makes `'x'` and `"x"` fingerprint identically while
//!   `template_substitution` interpolation expressions stay structural.
//! - `comment`, `block_comment`, `documentation_block_comment` are dropped.
//! - All other named node kinds pass through with their grammar name.
//!
//! The plugin also carries the Dart refactor tables and the mechanical
//! merge ([AUTOFIX-MERGE]); Dart has no Tier-1 verbatim emitter yet
//! ([AUTOFIX-EXTRACT-EMITTER] covers C#/Rust/Python). Shared walking /
//! interning plumbing lives in [`super::shared`].

use crate::{
    lang::{
        merge_emit::{
            binds_name, declared_type_in, declared_type_when, emit_merge_above_line, plain_call,
            BraceStyle, HelperDialect, ParameterStyle,
        },
        LanguageSpec, MergeSupport, RefactorTables, SpecParser,
    },
    refactor::{
        merge::{MergeEmitOutcome, MergeEmitRequest},
        tables::{
            BindingKind, BoundaryKind, FrameKind, MergeTables, ReferenceTable, ScopeKinds,
            WriteKind,
        },
    },
};

/// What the Dart plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-dart`.
/// Collapsing the outer string node makes `'x'` and `"x"` fingerprint
/// identically regardless of quote style, escaping, or value, while
/// `template_substitution` interpolation expressions stay structural.
static SPEC: LanguageSpec = LanguageSpec {
    id: "dart",
    file_extensions: &["dart"],
    grammar: || tree_sitter_dart::LANGUAGE.into(),
    comment_kinds: &["comment", "block_comment", "documentation_block_comment"],
    identifier_kinds: &["identifier", "identifier_dollar_escaped", "type_identifier"],
    literal_kinds: &[
        "decimal_integer_literal",
        "hex_integer_literal",
        "decimal_floating_point_literal",
        "true",
        "false",
        "null_literal",
        "symbol_literal",
        "string_literal",
        "string_literal_single_quotes",
        "string_literal_single_quotes_multiple",
        "string_literal_double_quotes",
        "string_literal_double_quotes_multiple",
        "raw_string_literal_single_quotes",
        "raw_string_literal_single_quotes_multiple",
        "raw_string_literal_double_quotes",
        "raw_string_literal_double_quotes_multiple",
        "template_chars_single",
        "template_chars_single_single",
        "template_chars_double",
        "template_chars_double_single",
        "template_chars_raw_slash",
    ],
    prologue_kinds: &[],
    refactor: Some(RefactorTables {
        bindings: BINDING_KINDS,
        references: REFERENCE_TABLE,
        scope_kinds: SCOPE_KINDS,
        emit_extract: None,
        merge: Some(MergeSupport {
            tables: MERGE_TABLES,
            declared_type_of,
            emit_merge,
        }),
    }),
};

/// The Dart implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

/// Binding-introducing Dart nodes for [AUTOFIX-EXTRACT-FREE-VARS] /
/// [AUTOFIX-MERGE-SAFETY]: variable definitions, formal parameters,
/// and `for`-in bindings.
const BINDING_KINDS: &[BindingKind] = &[
    BindingKind::new("initialized_variable_definition", Some("name"), &[]),
    BindingKind::new("initialized_identifier", None, &[]),
    BindingKind::new("formal_parameter", Some("name"), &[]),
    BindingKind::new("for_statement", Some("name"), &[]),
];

/// Dart identifier-reference recognition. Member names (`.add`),
/// type positions, and direct call targets (library-scope functions)
/// are not variable references.
const REFERENCE_TABLE: ReferenceTable = ReferenceTable {
    reference_kinds: &["identifier", "identifier_dollar_escaped"],
    bindable_kinds: &[],
    skip_parent_kinds: &["type", "type_identifier", "type_arguments"],
    skip_parent_fields: &[
        ("member_expression", "property"),
        ("call_expression", "function"),
        ("unconditional_assignable_selector", "identifier"),
    ],
    skip_fields: &["type"],
};

/// Nested Dart scopes that open a frame during walks.
const FRAME_KINDS: &[FrameKind] = &[FrameKind::new("function_expression", None, None, &[])];

/// Dart container kinds: statement runs live in blocks, scopes are
/// function or method declarations, shared parents are classes or the
/// library root. Dart has no Tier-1 verbatim emitter yet
/// ([AUTOFIX-EXTRACT-EMITTER] covers C#/Rust/Python), so these tables
/// serve the mechanical merge ([AUTOFIX-MERGE]).
const SCOPE_KINDS: ScopeKinds = ScopeKinds {
    statement_container_kinds: &["block"],
    function_kinds: &["function_declaration", "method_declaration"],
    shared_parent_kinds: &["class_definition", "source_file"],
    frame_kinds: FRAME_KINDS,
    allow_module_top_level: false,
    hoist_rules: &[],
    deferred_frame_kinds: &[],
    scope_escape_kinds: &[],
    // `pattern_assignment` (Dart 3 destructuring) has no fields, so it
    // conservatively matches any named leaf under it — including the
    // right-hand side, an accepted over-refusal.
    write_kinds: &[
        WriteKind::new("assignment_expression", Some("left"), &[], &[]),
        WriteKind::new("postfix_expression", Some("argument"), &["++", "--"], &[]),
        WriteKind::new(
            "unary_expression",
            None,
            &["++", "--"],
            &["unary_expression"],
        ),
        WriteKind::new("pattern_assignment", None, &[], &["pattern_assignment"]),
    ],
    relocation_unsafe_kinds: &[],
};

/// Dart merge tables ([AUTOFIX-MERGE-SAFETY] B and D). Defaults are
/// not emitted in v1 — check F rewrites every site, making them a
/// readability nicety only ([AUTOFIX-MERGE-DEFAULTS]).
const MERGE_TABLES: MergeTables = MergeTables {
    boundary_kinds: &[
        BoundaryKind::new("return_statement", &[]),
        BoundaryKind::new("yield_statement", &[]),
        BoundaryKind::new("await_expression", &[]),
        BoundaryKind::new(
            "break_statement",
            &[
                "for_statement",
                "while_statement",
                "do_statement",
                "switch_statement",
            ],
        ),
        BoundaryKind::new(
            "continue_statement",
            &["for_statement", "while_statement", "do_statement"],
        ),
        BoundaryKind::new("throw_expression", &["try_statement"]),
    ],
    literal_types: &[
        ("decimal_integer_literal", "int"),
        ("hex_integer_literal", "int"),
        ("decimal_floating_point_literal", "double"),
        ("string_literal", "String"),
        ("true", "bool"),
        ("false", "bool"),
    ],
    supports_default_parameters: false,
};

/// One indentation step matching `dart format` (two spaces).
const INDENT_STEP: &str = "  ";

/// Syntactic declared-type lookup ([AUTOFIX-MERGE-SAFETY] D): the
/// explicit type of `name`'s formal parameter inside `function`.
/// `final`/`var` locals carry no explicit type and yield `None`.
fn declared_type_of(function: tree_sitter::Node<'_>, name: &str, source: &[u8]) -> Option<String> {
    declared_type_in(function, name, source, |node, name, source| {
        let parameter = node.kind() == "formal_parameter" && binds_name(node, "name", name, source);
        declared_type_when(parameter, node, source)
    })
}

/// Builds the Dart merged-helper emission: a lowerCamel top-level
/// function with real declared types above the first occurrence's
/// function ([AUTOFIX-MERGE-NAMES]).
fn emit_merge(request: &MergeEmitRequest<'_, '_>) -> Option<MergeEmitOutcome> {
    let anchor = request.scopes.first()?.function?.start_byte();
    Some(emit_merge_above_line(request, anchor, &MERGE_DIALECT))
}

/// How Dart spells a merged helper: a lowerCamel top-level `void`
/// function whose parameters are `Type name`.
const MERGE_DIALECT: HelperDialect = HelperDialect {
    name_prefix: "mergedFromCluster_",
    indent_step: INDENT_STEP,
    brace: BraceStyle::SameLine,
    parameter: ParameterStyle::TypeThenName,
    declaration_prefix: "void ",
    call: plain_call,
};
