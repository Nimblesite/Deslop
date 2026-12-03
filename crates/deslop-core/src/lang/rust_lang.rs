//! Rust language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for Rust using the
//! `tree-sitter-rust` grammar. Normalisation rules follow the same
//! Type-2-invariance principle as the C# plug-in ([CLONE-TYPE-TAXONOMY]):
//! every identifier flavour collapses to `__ident__`, every literal
//! flavour collapses to `__literal__`, line and block comments are
//! dropped. The plugin also carries the Rust refactor tables, the
//! verbatim extract emitter ([AUTOFIX-EXTRACT-EMITTER-RUST]) and the
//! mechanical merge ([AUTOFIX-MERGE-SAFETY]). Shared walking / interning
//! plumbing lives in [`super::shared`].

use tree_sitter::Node;

use crate::{
    lang::{
        merge_emit::{
            declared_type_in, declared_type_when, emit_merge_above_line, plain_call, BraceStyle,
            HelperDialect, ParameterStyle,
        },
        LanguageSpec, MergeSupport, RefactorTables, SpecParser,
    },
    refactor::{
        emit::{
            cluster_id_prefix, line_indent_at, line_start_at, run_text, EmitOutcome, EmitRequest,
        },
        merge::{MergeEmitOutcome, MergeEmitRequest},
        preconditions::node_text,
        tables::{
            BindingKind, BoundaryKind, FrameKind, MergeTables, ReferenceTable, ScopeKinds,
            WriteKind,
        },
    },
};

/// What the Rust plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar,
/// the identifier / literal / trivia families of `tree-sitter-rust`
/// 0.24.x, and the refactor tables below. Every other named kind passes
/// through interned so the hash stays stable across runs.
static SPEC: LanguageSpec = LanguageSpec {
    id: "rust",
    file_extensions: &["rs"],
    grammar: || tree_sitter_rust::LANGUAGE.into(),
    comment_kinds: &["line_comment", "block_comment"],
    identifier_kinds: &[
        "identifier",
        "type_identifier",
        "field_identifier",
        "shorthand_field_identifier",
        "primitive_type",
        "scoped_identifier",
        "scoped_type_identifier",
        "metavariable",
    ],
    literal_kinds: &[
        "string_literal",
        "raw_string_literal",
        "char_literal",
        "integer_literal",
        "float_literal",
        "boolean_literal",
    ],
    prologue_kinds: &[],
    refactor: Some(RefactorTables {
        bindings: BINDING_KINDS,
        references: REFERENCE_TABLE,
        scope_kinds: SCOPE_KINDS,
        emit_extract: Some(emit_extract),
        merge: Some(MergeSupport {
            tables: MERGE_TABLES,
            declared_type_of,
            emit_merge,
        }),
    }),
};

/// The Rust implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

/// Rust merge tables ([AUTOFIX-MERGE-SAFETY] B and D). Rust has no
/// default parameter values ([AUTOFIX-MERGE-DEFAULTS]).
const MERGE_TABLES: MergeTables = MergeTables {
    boundary_kinds: &[
        BoundaryKind::new("return_expression", &[]),
        BoundaryKind::new("try_expression", &[]),
        BoundaryKind::new("await_expression", &[]),
        BoundaryKind::new("yield_expression", &[]),
        BoundaryKind::new(
            "break_expression",
            &["for_expression", "while_expression", "loop_expression"],
        ),
        BoundaryKind::new(
            "continue_expression",
            &["for_expression", "while_expression", "loop_expression"],
        ),
    ],
    literal_types: &[
        ("integer_literal", "i64"),
        ("float_literal", "f64"),
        ("string_literal", "&'static str"),
        ("boolean_literal", "bool"),
        ("char_literal", "char"),
    ],
    supports_default_parameters: false,
};

/// Syntactic declared-type lookup ([AUTOFIX-MERGE-SAFETY] D): the
/// explicit type text of `name`'s parameter or `let` declaration
/// inside `function`. Inferred `let`s yield `None` (which refuses).
fn declared_type_of(function: tree_sitter::Node<'_>, name: &str, source: &[u8]) -> Option<String> {
    declared_type_in(function, name, source, |node, name, source| {
        let typed_binding = matches!(node.kind(), "parameter" | "let_declaration")
            && pattern_text(node, source).as_deref() == Some(name);
        declared_type_when(typed_binding, node, source)
    })
}

/// Text of a binding's `pattern` field when it is a plain identifier.
fn pattern_text(node: tree_sitter::Node<'_>, source: &[u8]) -> Option<String> {
    let pattern = node.child_by_field_name("pattern")?;
    (pattern.kind() == "identifier").then(|| node_text(pattern, source))?
}

/// Builds the Rust merged-helper emission: a `snake_case` free function
/// with real declared types at module scope above the first
/// occurrence's function ([AUTOFIX-MERGE-NAMES]). Runs that end in a
/// tail expression are refused — the call would change the produced
/// value.
fn emit_merge(request: &MergeEmitRequest<'_, '_>) -> Option<MergeEmitOutcome> {
    let first = request.scopes.first()?;
    if !run_ends_with_semicolon(request.source, first.span().end) {
        return None;
    }
    let anchor = attribute_chain_start(first.function?).start_byte();
    Some(emit_merge_above_line(request, anchor, &MERGE_DIALECT))
}

/// How Rust spells a merged helper: a `snake_case` free function whose
/// parameters are `name: Type`.
const MERGE_DIALECT: HelperDialect = HelperDialect {
    name_prefix: "merged_from_cluster_",
    indent_step: INDENT_STEP,
    brace: BraceStyle::SameLine,
    parameter: ParameterStyle::NameColonType,
    declaration_prefix: "fn ",
    call: plain_call,
};

/// Binding-introducing Rust nodes for [AUTOFIX-EXTRACT-FREE-VARS]:
/// `let` patterns, parameters, loop/`if let`/match patterns, and
/// block-local `const` items. A match arm's `value` runs with its
/// pattern already in scope, so it walks late.
const BINDING_KINDS: &[BindingKind] = &[
    BindingKind::new("let_declaration", Some("pattern"), &[]),
    BindingKind::new("parameter", Some("pattern"), &[]),
    BindingKind::new("for_expression", Some("pattern"), &[]),
    BindingKind::new("let_condition", Some("pattern"), &[]),
    BindingKind::new("match_arm", Some("pattern"), &["value"]),
    BindingKind::new("const_item", Some("name"), &[]),
];

/// Rust identifier-reference recognition for
/// [AUTOFIX-EXTRACT-FREE-VARS]. Paths (`limits::MAX`, `String::new`),
/// `use` items, macro names, and direct call targets are not variable
/// references — module-scope items resolve identically from the
/// helper's module-scope destination ([AUTOFIX-EXTRACT-DESTINATION]).
/// `field_identifier` / `type_identifier` are distinct kinds and never
/// enter the walk.
const REFERENCE_TABLE: ReferenceTable = ReferenceTable {
    reference_kinds: &["identifier"],
    bindable_kinds: &[],
    skip_parent_kinds: &[
        "scoped_identifier",
        "use_declaration",
        "scoped_use_list",
        "use_list",
        "use_as_clause",
    ],
    skip_parent_fields: &[
        ("call_expression", "function"),
        ("generic_function", "function"),
        ("macro_invocation", "macro"),
    ],
    skip_fields: &["type", "return_type"],
};

/// Nested Rust scopes that open a frame during the free-variable walk.
const FRAME_KINDS: &[FrameKind] = &[
    FrameKind::new("closure_expression", Some("parameters"), None, &[]),
    FrameKind::new("function_item", None, Some("name"), &[]),
];

/// Rust container kinds for [AUTOFIX-EXTRACT-PRECONDITIONS] rules 4–5:
/// statement runs live in blocks, the enclosing scope is a free or
/// `impl` `fn` (same `function_item` kind), and the shared parent is
/// the `impl` block, module, or crate root.
const SCOPE_KINDS: ScopeKinds = ScopeKinds {
    statement_container_kinds: &["block"],
    function_kinds: &["function_item"],
    shared_parent_kinds: &["impl_item", "mod_item", "source_file"],
    frame_kinds: FRAME_KINDS,
    allow_module_top_level: false,
    hoist_rules: &[],
    deferred_frame_kinds: &[],
    scope_escape_kinds: &[],
    // Non-identifier targets (`*p`, `s.f`, `v[i]`) mutate shared
    // state a parameter still reaches; the borrow checker backstops
    // the rest, so no marker or destructuring entries are needed.
    write_kinds: &[
        WriteKind::new("assignment_expression", Some("left"), &[], &[]),
        WriteKind::new("compound_assignment_expr", Some("left"), &[], &[]),
    ],
    relocation_unsafe_kinds: &[],
};

/// One indentation step for the emitted helper body, matching rustfmt.
const INDENT_STEP: &str = "    ";

/// Builds the Rust extract emission ([AUTOFIX-EXTRACT-EMITTER-RUST]):
/// the `DeslopTodo` alias plus a free function at module scope,
/// immediately above the function containing the first occurrence
/// (and above its attributes, so `#[...]` chains stay attached).
fn emit_extract(request: &EmitRequest<'_, '_>) -> Option<EmitOutcome> {
    let first = request.scopes.first()?;
    let anchor = attribute_chain_start(first.function?);
    let insertion_offset = line_start_at(request.source, anchor.start_byte());
    let indent = line_indent_at(request.source, anchor.start_byte());
    let method_name = format!(
        "extracted_from_cluster_{}",
        cluster_id_prefix(request.cluster_id)
    );
    let call_suffix = if run_ends_with_semicolon(request.source, first.span().end) {
        ";"
    } else {
        ""
    };
    Some(EmitOutcome {
        insertion_text: function_text(request, &indent, &method_name),
        call_text: format!(
            "{method_name}({}){call_suffix}",
            request.free_variables.join(", ")
        ),
        method_name,
        insertion_offset,
    })
}

/// Walks back over the contiguous `attribute_item` siblings above
/// `function` so the helper is inserted above the whole attributed
/// declaration.
fn attribute_chain_start(function: Node<'_>) -> Node<'_> {
    let mut anchor = function;
    while let Some(previous) = anchor.prev_named_sibling() {
        if previous.kind() != "attribute_item" {
            break;
        }
        anchor = previous;
    }
    anchor
}

/// True when the occurrence's final statement carries a trailing
/// semicolon — the call site keeps it ([AUTOFIX-EXTRACT-EMITTER-RUST]).
fn run_ends_with_semicolon(source: &[u8], span_end: usize) -> bool {
    span_end
        .checked_sub(1)
        .and_then(|index| source.get(index))
        .copied()
        == Some(b';')
}

/// Renders the `DeslopTodo` alias plus the helper function text per
/// [AUTOFIX-EXTRACT-EMITTER-RUST].
fn function_text(request: &EmitRequest<'_, '_>, indent: &str, method_name: &str) -> String {
    let statement_indent = format!("{indent}{INDENT_STEP}");
    let parameters = request
        .free_variables
        .iter()
        .map(|name| format!("{name}: DeslopTodo"))
        .collect::<Vec<_>>()
        .join(", ");
    let body = request
        .scopes
        .first()
        .map_or_default(|scope| run_text(request.source, scope));
    format!(
        "{indent}// TODO: deslop — replace `DeslopTodo` with real types.\n\
         {indent}type DeslopTodo = ();\n\
         \n\
         {indent}fn {method_name}({parameters}) -> DeslopTodo {{\n\
         {statement_indent}{body}\n\
         {indent}}}\n\
         \n"
    )
}
