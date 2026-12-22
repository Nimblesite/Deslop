//! The merged-helper emission shape shared by every language emitter
//! ([AUTOFIX-MERGE-NAMES], [AUTOFIX-MERGE-DEFAULTS]).
//!
//! Each language decides three things: where the helper is inserted and
//! at what indent, how one typed parameter and the declaration line are
//! spelled, and how a call site is rendered. Everything else — the
//! deterministic helper name, the per-site call list, and the assembly
//! of declaration + body + blank line — is identical across C#, Dart and
//! Rust, so it lives here once. The same goes for the declared-type
//! lookup the merge's safety check runs before emitting
//! ([AUTOFIX-MERGE-SAFETY] D): one walk, three languages' rules.

use tree_sitter::Node;

use crate::{
    ast::named_children,
    refactor::{
        emit::{cluster_id_prefix, line_indent_at, line_start_at},
        merge::{plain_call_text, MergeEmitOutcome, MergeEmitRequest},
        preconditions::{field_text, node_text},
    },
    wire_generated::MergeParameter,
};

/// Finds the explicit type of `name`'s declaration inside `function`
/// ([AUTOFIX-MERGE-SAFETY] D), or `None` when no declaration visible in
/// the function carries one — which refuses the merge. The depth-first
/// walk is every language's; `declaration_type` decides whether a node
/// declares `name` and what type it gives it.
pub(super) fn declared_type_in(
    function: Node<'_>,
    name: &str,
    source: &[u8],
    declaration_type: impl Fn(Node<'_>, &str, &[u8]) -> Option<String>,
) -> Option<String> {
    let mut stack = vec![function];
    while let Some(node) = stack.pop() {
        if let Some(found) = declaration_type(node, name, source) {
            return Some(found);
        }
        stack.extend(named_children(node));
    }
    None
}

/// The type `node` gives its declaration when `declares` says it binds
/// the name being looked up.
pub(super) fn declared_type_when(declares: bool, node: Node<'_>, source: &[u8]) -> Option<String> {
    declares.then(|| type_text(node, source)).flatten()
}

/// True when `node`'s `field` spells `name`: how a parameter or
/// declarator says which name it binds.
pub(super) fn binds_name(node: Node<'_>, field: &str, name: &str, source: &[u8]) -> bool {
    field_text(node, field, source).as_deref() == Some(name)
}

/// Text of a declaration's explicit type: its `type` field when the
/// grammar has one (Rust, C#), else its named `type` child (Dart).
fn type_text(node: Node<'_>, source: &[u8]) -> Option<String> {
    let type_node = node.child_by_field_name("type").or_else(|| {
        named_children(node)
            .into_iter()
            .find(|child| child.kind() == "type")
    })?;
    node_text(type_node, source)
}

/// Where a language wants its merged helper written.
pub(super) struct HelperPlacement {
    /// Byte offset the helper text is inserted at.
    pub(super) insertion_offset: usize,
    /// Leading whitespace every line of the helper carries.
    pub(super) indent: String,
    /// What the insertion offset sits after, which decides the line
    /// breaks that join the helper to the text around it.
    pub(super) point: InsertionPoint,
}

/// What a helper's insertion offset sits after.
#[derive(Clone, Copy, Debug)]
pub(super) enum InsertionPoint {
    /// Directly after a container's opening brace, mid-line (C#: the
    /// class body's `{`). A line break opens the helper, and the brace's
    /// own line break — now after the helper — leaves the blank line
    /// before whatever follows.
    AfterOpeningBrace,
    /// At the start of a line (Dart, Rust: the first occurrence's
    /// function). Nothing precedes the helper on its line, so the
    /// helper supplies the blank line that separates it from the
    /// declaration it was written above.
    LineStart,
}

impl InsertionPoint {
    /// The line breaks written before and after the helper text.
    const fn line_breaks(self) -> (&'static str, &'static str) {
        match self {
            Self::AfterOpeningBrace => ("\n", "\n"),
            Self::LineStart => ("", "\n\n"),
        }
    }
}

/// Where a language puts the brace that opens the helper's body.
#[derive(Clone, Copy, Debug)]
pub(super) enum BraceStyle {
    /// At the end of the declaration line (Dart, Rust).
    SameLine,
    /// On its own line at the helper's indent (C#, Allman style).
    OwnLine,
}

impl BraceStyle {
    /// The text between the declaration line and the body's first line.
    fn opening(self, indent: &str) -> String {
        match self {
            Self::SameLine => " {".to_owned(),
            Self::OwnLine => format!("\n{indent}{{"),
        }
    }
}

/// How one language spells a merged helper: all data, so a dialect is a
/// `const` and no language writes an emitter of its own.
pub(super) struct HelperDialect {
    /// Prefix of the deterministic helper name, before the cluster id.
    pub(super) name_prefix: &'static str,
    /// One indent level in this language.
    pub(super) indent_step: &'static str,
    /// Where the brace opening the helper's body goes.
    pub(super) brace: BraceStyle,
    /// How one typed parameter is spelled in the declaration list.
    pub(super) parameter: ParameterStyle,
    /// Everything in the declaration line before the helper's name — the
    /// keywords and return type, trailing space included.
    pub(super) declaration_prefix: &'static str,
    /// Renders one site's call statement.
    pub(super) call: fn(&MergeEmitRequest<'_, '_>, &str, usize) -> String,
}

impl HelperDialect {
    /// A helper whose brace shares the declaration line and whose call
    /// passes every argument.
    pub(super) const fn same_line(
        name_prefix: &'static str,
        indent_step: &'static str,
        parameter: ParameterStyle,
        declaration_prefix: &'static str,
    ) -> Self {
        Self {
            name_prefix,
            indent_step,
            brace: BraceStyle::SameLine,
            parameter,
            declaration_prefix,
            call: plain_call,
        }
    }
}

/// How one typed parameter is spelled in a declaration list.
#[derive(Clone, Copy, Debug)]
pub(super) enum ParameterStyle {
    /// `Type name`, plus ` = default` when the parameter carries one
    /// ([AUTOFIX-MERGE-DEFAULTS]; C#).
    TypeThenNameWithDefault,
    /// `Type name` (Dart).
    TypeThenName,
    /// `name: Type` (Rust).
    NameColonType,
}

impl ParameterStyle {
    /// The parameter as it appears in the helper's declaration list.
    fn render(self, parameter: &MergeParameter) -> String {
        match self {
            Self::TypeThenNameWithDefault => typed_name(parameter, true),
            Self::TypeThenName => typed_name(parameter, false),
            Self::NameColonType => format!("{}: {}", parameter.name, parameter.type_name),
        }
    }
}

/// `Type name`, with ` = default` appended when `with_default` is set
/// and the parameter carries a default.
fn typed_name(parameter: &MergeParameter, with_default: bool) -> String {
    let default = if with_default {
        parameter.default_value.as_deref()
    } else {
        None
    };
    match default {
        Some(default) => format!("{} {} = {default}", parameter.type_name, parameter.name),
        None => format!("{} {}", parameter.type_name, parameter.name),
    }
}

impl HelperDialect {
    /// The declaration list, rendered parameter by parameter.
    fn parameter_list(&self, request: &MergeEmitRequest<'_, '_>) -> String {
        request
            .parameters
            .iter()
            .map(|parameter| self.parameter.render(parameter))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The declaration line: the dialect's prefix, the helper's name,
    /// and the joined parameter list — everything before the `{`.
    fn signature(&self, name: &str, parameters: &str) -> String {
        format!("{}{name}({parameters})", self.declaration_prefix)
    }

    /// The full helper text: declaration line, the brace where the
    /// dialect puts it, indented body, closing brace, and the line
    /// breaks the placement needs to sit between its neighbours.
    fn helper_text(
        &self,
        request: &MergeEmitRequest<'_, '_>,
        placement: &HelperPlacement,
        name: &str,
    ) -> String {
        let indent = placement.indent.as_str();
        let statement_indent = format!("{indent}{}", self.indent_step);
        let signature = self.signature(name, &self.parameter_list(request));
        let brace = self.brace.opening(indent);
        let (leading, trailing) = placement.point.line_breaks();
        format!(
            "{leading}{indent}{signature}{brace}\n{statement_indent}{}\n{indent}}}{trailing}",
            request.helper_body
        )
    }
}

/// Emits the merged helper and one call per occurrence.
///
/// The helper name is derived from the cluster id, so the same cluster
/// always produces the same name no matter which language emitted it.
pub(super) fn emit_merge_helper(
    request: &MergeEmitRequest<'_, '_>,
    placement: &HelperPlacement,
    dialect: &HelperDialect,
) -> MergeEmitOutcome {
    let helper_name = format!(
        "{}{}",
        dialect.name_prefix,
        cluster_id_prefix(request.cluster_id)
    );
    let call_texts = (0..request.scopes.len())
        .map(|site| (dialect.call)(request, &helper_name, site))
        .collect();
    MergeEmitOutcome {
        insertion_text: dialect.helper_text(request, placement, &helper_name),
        insertion_offset: placement.insertion_offset,
        helper_name,
        call_texts,
    }
}

/// The call renderer for languages with no argument elision: every
/// parameter is passed at every site.
pub(super) fn plain_call(
    request: &MergeEmitRequest<'_, '_>,
    helper_name: &str,
    site: usize,
) -> String {
    plain_call_text(request.parameters, helper_name, site)
}

/// Emits the merged helper directly above `anchor` — inserted at the
/// start of its line, at its indent — for the dialects (Dart, Rust) that
/// write the helper above the first occurrence's function.
pub(super) fn emit_merge_above_line(
    request: &MergeEmitRequest<'_, '_>,
    anchor: usize,
    dialect: &HelperDialect,
) -> MergeEmitOutcome {
    let placement = HelperPlacement {
        insertion_offset: line_start_at(request.source, anchor),
        indent: line_indent_at(request.source, anchor),
        point: InsertionPoint::LineStart,
    };
    emit_merge_helper(request, &placement, dialect)
}
