//! Operator leaves of the normalised AST ([PIPELINE-NORMALIZE-AST-OPERATOR]).
//!
//! The walk in [`crate::lang::shared`] reads named children; the anonymous
//! token that decides what a production computes is kept here as a leaf
//! carrying its own spelling, so `alpha + beta` and `alpha - beta` never
//! hash identically. Which anonymous tokens are operators is decided by
//! the grammar — the field it assigned the child, or the production it
//! sits in — never by the token text.

use tree_sitter::Node;

use crate::{
    ast::{ByteRange, NormalizedNode},
    lang::shared::{intern_kind, Walk, LITERAL_KIND},
    state::FileId,
};

/// Namespace prefix for a normalised operator leaf
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// Every grammar here spells the operator of a binary, unary or
/// compound-assignment expression as an *anonymous* token, and the walk
/// below reads named children only. `alpha + beta` and `alpha - beta`
/// therefore produced the same normalised subtree with the same
/// identifier frontier: the pipeline held no evidence at all that they
/// differ, and rendered `structural = 1.00`, `token_jaccard = 1.00`,
/// `agreement = 1.00`, `fused = 1.00` over code that computes a
/// different answer.
///
/// The operator is kept as a leaf **carrying its own token**, and that
/// is the whole point: the kind is `__op__+`, never a shared `__op__`.
/// Collapsing operators to one placeholder — the way [`IDENTIFIER_KIND`]
/// and [`LITERAL_KIND`] collapse theirs — breaks the premise the digest
/// rests on. Identifiers and literals collapse because a rename and a
/// constant edit preserve behaviour, so equal hashes mean "the same code
/// up to renames" and unequal hashes mean the code itself differs
/// ([`crate::cluster_filters`] states that premise and selects on it). An
/// operator swap is neither a rename nor a literal edit, so a shared
/// placeholder makes `alpha + beta` and `alpha - beta` hash identically
/// and the fingerprint asserts sameness that does not exist. Everything
/// reading the digest then inherits it: `structural` saturates at 1.00,
/// `token_jaccard` echoes it, the LSH bands collide, subsumption selects
/// between views of code that computes different answers, and
/// [FUSED-CONTENT-GATE] is left pricing four disagreeing frontier
/// positions out of twenty as a ten-percent discount — `fused = 0.90`,
/// over the [FUSED-THRESHOLD] act-now line.
///
/// Type-2 recall is untouched. A consistently-renamed clone changes
/// identifiers and literals, which still collapse; it does not change
/// its operators, so the operator leaves stay equal and the subtree
/// still hashes identically.
///
/// The prefix keeps the namespace disjoint from every grammar kind, so
/// an operator can never be confused with a named production that
/// happens to spell itself `in`, `is` or `not`.
pub const OPERATOR_KIND_PREFIX: &str = "__op__";

/// The tree-sitter field names the supported grammars give the token that
/// decides what a production computes
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// `binary_expression`, `unary_expression`, `update_expression`,
/// `augmented_assignment` and their per-grammar spellings all name their
/// operator `operator`. Python's `comparison_operator` is the one
/// exception and names it **`operators`**, plural, because the production
/// is variadic — `low < mid < high` is one node carrying two operators.
/// Both are read: accepting only the singular silently dropped every
/// Python comparison, so `alpha < beta` and `alpha > beta` normalised to
/// the same subtree, which is precisely the defect this section exists to
/// remove.
///
/// Framing punctuation — brackets, commas, semicolons, tag delimiters,
/// generic angle brackets, closure pipes — carries no field name at all,
/// and a declaration keyword carries an unrelated one (`let` and `const`
/// are the `kind` field of `lexical_declaration`, not operators).
/// `tests::the_grammars_mark_operators_and_only_operators` measures every
/// half of that against the pinned grammars.
pub const OPERATOR_FIELDS: [&str; 3] = ["operator", "operators", "fallthrough"];

/// Anonymous tokens that carry behaviour, as `(token, normalised
/// kind)` ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// A zero-allocation fast path for the common spellings, not the set of
/// operators — the grammar decides that ([`operator_field_leaf`]). The
/// kind is written out rather than built from [`OPERATOR_KIND_PREFIX`] at
/// runtime so the operators seen on nearly every line cost no allocation.
/// A spelling missing from this table is interned, never dropped.
/// `tests::every_row_is_its_own_token`
/// proves each row's kind is exactly the prefix plus its own token and
/// that no two rows collide — a typo pairing `<<=` with `__op__<<`
/// would silently make two different operators one subtree, which is
/// the defect this whole section exists to remove.
///
/// Tree-sitter names an anonymous node by its own token text, so this
/// is one list for every grammar rather than a per-language table. It
/// is an allowlist and not a punctuation denylist on purpose: brackets,
/// commas, semicolons, colons, dots, arrows and the plain `=` of an
/// assignment are *framing* — the parent production already says what
/// they mean, and keeping them would inflate every subtree with nodes
/// no two members can ever disagree on. Everything here changes what
/// the code computes.
const BEHAVIOUR_BEARING_TOKENS: &[(&str, &str)] = &[
    ("+", "__op__+"),
    ("-", "__op__-"),
    ("*", "__op__*"),
    ("/", "__op__/"),
    ("%", "__op__%"),
    ("**", "__op__**"),
    ("//", "__op__//"),
    ("==", "__op__=="),
    ("!=", "__op__!="),
    ("===", "__op__==="),
    ("!==", "__op__!=="),
    ("<", "__op__<"),
    (">", "__op__>"),
    ("<=", "__op__<="),
    (">=", "__op__>="),
    ("<>", "__op__<>"),
    ("&&", "__op__&&"),
    ("||", "__op__||"),
    ("!", "__op__!"),
    ("and", "__op__and"),
    ("or", "__op__or"),
    ("not", "__op__not"),
    ("in", "__op__in"),
    ("is", "__op__is"),
    ("&", "__op__&"),
    ("|", "__op__|"),
    ("^", "__op__^"),
    ("~", "__op__~"),
    ("<<", "__op__<<"),
    (">>", "__op__>>"),
    (">>>", "__op__>>>"),
    ("+=", "__op__+="),
    ("-=", "__op__-="),
    ("*=", "__op__*="),
    ("/=", "__op__/="),
    ("%=", "__op__%="),
    ("**=", "__op__**="),
    ("//=", "__op__//="),
    ("&=", "__op__&="),
    ("|=", "__op__|="),
    ("^=", "__op__^="),
    ("<<=", "__op__<<="),
    (">>=", "__op__>>="),
    (">>>=", "__op__>>>="),
    ("&&=", "__op__&&="),
    ("||=", "__op__||="),
    ("??=", "__op__??="),
    ("??", "__op__??"),
    ("?.", "__op__?."),
    ("..", "__op__.."),
    ("..=", "__op__..="),
    ("...", "__op__..."),
];

/// True when an anonymous token changes what the code computes and must
/// therefore survive normalisation as an operator leaf.
#[must_use]
pub fn is_behaviour_bearing_token(token: &str) -> bool {
    operator_kind(token).is_some()
}

/// The normalised kind for one behaviour-bearing `token` —
/// [`OPERATOR_KIND_PREFIX`] followed by the token itself — or `None`
/// when the token is framing rather than behaviour.
///
/// Kept for callers that classify a bare token with no tree to consult.
/// Normalisation does not use it: a token's spelling cannot say whether
/// it is an operator, only the production it sits in can, which is what
/// [`operator_field_leaf`] reads.
#[must_use]
pub fn operator_kind(token: &str) -> Option<&'static str> {
    BEHAVIOUR_BEARING_TOKENS
        .iter()
        .find(|(candidate, _)| *candidate == token)
        .map(|(_, kind)| *kind)
}

/// The normalised kind for a token the grammar has already identified as
/// an operator, for *any* spelling.
///
/// [`BEHAVIOUR_BEARING_TOKENS`] is consulted first so the common
/// operators cost a table scan and no allocation. A spelling the table
/// does not carry is interned instead of dropped, which is what makes the
/// rule fail *closed*: before this, `operator_kind` returned `None` for
/// every operator missing from the table and normalisation silently
/// erased it, so `value++` and `value--` — and `delete v`, `typeof v`,
/// `void v` — hashed identically. An operator the table has never seen
/// now still reaches the digest as its own leaf.
fn operator_kind_for_field(token: &str) -> &'static str {
    operator_kind(token).unwrap_or_else(|| intern_kind(&format!("{OPERATOR_KIND_PREFIX}{token}")))
}

/// True when a normalised kind is an operator leaf.
///
/// Matched by [`OPERATOR_KIND_PREFIX`] rather than against
/// [`BEHAVIOUR_BEARING_TOKENS`]. The table is a zero-allocation fast path,
/// not the set of operators: the grammar decides what an operator is
/// ([`operator_field_leaf`]), so an operator the table has never seen
/// still normalises to a prefixed kind and must still answer `true` here.
/// The prefix is disjoint from every grammar kind, so nothing can satisfy
/// this by accident.
#[must_use]
pub fn is_operator_kind(kind: &str) -> bool {
    kind.starts_with(OPERATOR_KIND_PREFIX)
}

/// The operator leaf for one anonymous token, or `None` when the token is
/// framing rather than behaviour ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// **The grammar decides the role; the token is only a label.**
/// Tree-sitter names an anonymous node by its own token text, so the same
/// bytes appear in both roles: the `<` of `alpha < beta` compares, the `<`
/// of `Vec<T>` opens a type argument list; the `|` of `left | right` is
/// bitwise-or, the `|` of `|x| x + 1` delimits a closure's bindings; the
/// `*` of `total * rate` multiplies, the `*` of `p *int` is a pointer.
/// Text cannot separate them and is never asked to. Every decision here
/// reads AST metadata — the field name the grammar assigned the child, and
/// the parent's production kind. `token.kind()` is carried through to the
/// leaf so two operators stay distinguishable; it never selects the role.
///
/// That answers the case a spelling table cannot: an operator whose
/// spelling the table has never seen is still kept, so `value++` and
/// `value--`, and `delete v` / `typeof v` / `void v`, stop normalising
/// into one another.
///
/// **Nothing inside a literal is behaviour.** A literal's delimiters
/// cannot distinguish anything once its text collapses:
/// `/[a-z]+@[a-z]+/i` and `/[0-9]{3}-[0-9]{4}/g` match completely
/// different text, and the slashes are all that would be left to compare.
/// Emitting them made a regex subtree clear the `--min-nodes` floor and
/// two unrelated regex constants published at `duplication_percent:
/// 40.0`. The check is on the parent's *normalised* kind, so it holds for
/// every grammar's literal productions at once rather than enumerating
/// `regex`, `string` and `template_string` in each.
///
/// **Where the grammar left no field**, the production decides
/// ([`UNFIELDED_OPERATOR_PRODUCTIONS`]).
pub(super) fn operator_field_leaf(
    parent: Node<'_>,
    parent_normalised_kind: &str,
    token: Node<'_>,
    index: usize,
    file_id: FileId,
    language: &'static str,
) -> Option<NormalizedNode> {
    if parent_normalised_kind == LITERAL_KIND {
        return None;
    }
    let field = u32::try_from(index)
        .ok()
        .and_then(|position| parent.field_name_for_child(position));
    // A field the grammar gave another meaning — `let` and `const` are the
    // `kind` of a `lexical_declaration` — is never an operator, so an
    // unrecognised field name suppresses the leaf exactly as framing does.
    if !is_operator_token(language, parent.kind(), field, index) {
        return None;
    }
    Some(NormalizedNode::new(
        operator_kind_for_field(token.kind()),
        Vec::new(),
        ByteRange {
            start: token.start_byte(),
            end: token.end_byte(),
        },
        file_id,
    ))
}

/// The operator leaf for a *named* node the grammar put in an operator
/// field, or `None` when `child` is anything else
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// Most grammars spell an operator as an anonymous token, whose kind is
/// its own text. `tree-sitter-bash` names its test operators instead:
/// `-f`, `-d`, `-gt` and `-lt` are all one `test_operator` kind, so the
/// kind alone made `[ -f "$path" ]` and `[ -d "$path" ]` the same code.
/// The role is still decided by the grammar — the `operator` field — and
/// the spelling is read from the source only to label the leaf, exactly
/// as an anonymous token's kind labels its own.
///
/// Only a childless node qualifies: an operator field holding a subtree
/// is an expression and is walked as one. A grammar that names an operator
/// kind without fielding it is listed in [`NAMED_OPERATOR_KINDS`].
pub(super) fn named_operator_leaf(
    parent: Node<'_>,
    parent_normalised_kind: &str,
    child: Node<'_>,
    index: usize,
    walk: Walk<'_>,
) -> Option<NormalizedNode> {
    if parent_normalised_kind == LITERAL_KIND || child.named_child_count() != 0 {
        return None;
    }
    let fielded = child.child_count() == 0
        && u32::try_from(index)
            .ok()
            .and_then(|position| parent.field_name_for_child(position))
            .is_some_and(|field| OPERATOR_FIELDS.contains(&field));
    if !fielded && !NAMED_OPERATOR_KINDS.contains(&(walk.spec.id, child.kind())) {
        return None;
    }
    let spelling = child.utf8_text(walk.source).ok()?;
    Some(NormalizedNode::new(
        operator_kind_for_field(spelling),
        Vec::new(),
        ByteRange {
            start: child.start_byte(),
            end: child.end_byte(),
        },
        walk.file_id,
    ))
}

/// Productions that carry an operator the grammar forgot to field-name,
/// keyed by the grammar that names them
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// Every grammar the engine ships names the token that decides what a
/// production computes ([`OPERATOR_FIELDS`]) — except `tree-sitter-rust`'s
/// `unary_expression`, which spells `-x`, `!x` and `*x` as a bare
/// alternation with no field. Without this row all three collapse into
/// one subtree and negation, dereference and arithmetic negation certify
/// as the same code.
///
/// **This is a list of productions, never of token text.** A production
/// kind is AST metadata the grammar assigns; a token's spelling is not,
/// and the earlier attempt to decide the residual case by spelling was
/// exactly the axis this section exists to abolish — `is_unfielded_operator`
/// asked `operator_kind(token)`, which is a literal-text match against
/// [`BEHAVIOUR_BEARING_TOKENS`], to classify a role. It cannot: the `|`
/// of `left | right` and the `|` of `|x| x + 1` are the same bytes.
///
/// **And a production name means nothing outside its own grammar.**
/// Every row names a residual peculiarity of one grammar, so it is keyed
/// by the language id that grammar parses under. Unkeyed, a production
/// name that means "unfielded operator" in one grammar silently claimed
/// the same role in every other that happens to spell a production the
/// same way — `unary_expression` exists in `tree-sitter-rust`,
/// `tree-sitter-javascript` and `tree-sitter-go` alike, and only Rust's
/// leaves the token unfielded. The other two field it, so the row was
/// dead rather than wrong there; the next collision would not be, and a
/// row that is right by luck is not a contract.
/// `tests::a_row_never_reaches_a_grammar_it_was_not_written_for` measures
/// that directly.
///
/// Inverting the list from a framing *denylist* to this operator
/// *allowlist* also removes the per-grammar chase. A denylist had to name
/// `type_arguments`, `reference_type`, `pointer_type`,
/// `variadic_parameter_declaration`, `macro_invocation`,
/// `closure_parameters` and the JSX tags, and would have had to keep
/// naming the next one; anything it had not thought of kept inflating
/// silently. Here an unfielded token in any production not named below is
/// dropped, which is the safe direction: framing that survives
/// manufactures false positives, and the operators are proven present by
/// `tests::the_grammars_mark_operators_and_only_operators` across all
/// eight grammars.
const UNFIELDED_OPERATOR_PRODUCTIONS: &[(&str, &str)] = &[
    // `tree-sitter-rust`: `-x`, `!x` and `*x` are a bare alternation with
    // no field, so without this row negation, dereference and arithmetic
    // negation all collapse into one subtree.
    ("rust", "unary_expression"),
    // `tree-sitter-python`: `not x` is its own production and leaves the
    // keyword unfielded. Dropping it makes `not ready` and `ready` the
    // same shape — an inverted condition certified as duplication.
    ("python", "not_operator"),
    // `tree-sitter-c-sharp`: prefix `-x`, `!x`, `~x` and `&x` share one
    // unfielded production, so all four collapse together without this.
    ("csharp", "prefix_unary_expression"),
    // `tree-sitter-java`: `i++` / `i--` / `++i` / `--i` carry no operator
    // field on `update_expression`, so increment and decrement collapse
    // into one subtree without this row.
    ("java", "update_expression"),
    // `tree-sitter-bash` fields the operator of an arithmetic or test
    // expression and nothing else. Each production below holds exactly one
    // behaviour-bearing token and no framing: `&&` against `||`, `|`
    // against `|&`, `>` against `>>` against `<`, `<<` against `<<-`,
    // `while` against `until`, `=` against `+=`, and `local` against
    // `export` against `readonly`. Without a row the two sides of each
    // pair are one subtree. `for_statement` is deliberately absent: it also
    // holds the `;` a one-line loop writes before `do`, so a row would make
    // `for x in y; do` and the same loop over two lines different code.
    // `for` against `select` therefore collapses, the lesser error.
    ("bash", "list"),
    ("bash", "pipeline"),
    ("bash", "file_redirect"),
    ("bash", "heredoc_redirect"),
    ("bash", "while_statement"),
    ("bash", "variable_assignment"),
    ("bash", "declaration_command"),
    // `tree-sitter-dart` fields only `assignment_expression`. Every other
    // operator sits in a per-precedence production that names nothing, so
    // each level needs its own row or the operators at that level collapse
    // into one another — `a + b` and `a - b`, `a < b` and `a >= b`, `a &&
    // b` and `a || b`. Read off the grammar by the contract test below,
    // not guessed: a name that does not exist is a silently dead row.
    ("dart", "additive_expression"),
    ("dart", "multiplicative_expression"),
    ("dart", "shift_expression"),
    ("dart", "relational_operator"),
    ("dart", "equality_expression"),
    ("dart", "logical_and_expression"),
    ("dart", "logical_or_expression"),
    ("dart", "bitwise_and_expression"),
    ("dart", "bitwise_or_expression"),
    ("dart", "bitwise_xor_expression"),
    ("dart", "if_null_expression"),
    ("dart", "prefix_operator"),
    ("dart", "postfix_expression"),
    ("dart", "negate_operator"),
];

/// Productions whose **first** token alone decides what they mean, with
/// framing behind it ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// `tree-sitter-bash` opens a process substitution with `<(` or `>(` and a
/// test with `[`, `[[` or `((`: reading from a process against writing to
/// one, literal comparison against pattern matching. The closing token
/// repeats the opening one and says nothing more, so only the position
/// the grammar fixed, the first child, is kept.
const LEADING_OPERATOR_PRODUCTIONS: &[(&str, &str)] =
    &[("bash", "process_substitution"), ("bash", "test_command")];

/// Named childless kinds that are operators wherever they stand
/// ([PIPELINE-NORMALIZE-AST-OPERATOR]).
///
/// `tree-sitter-cpp` names a lambda's default capture: `[=]` copies what
/// the body uses and `[&]` refers to it, one `lambda_default_capture` kind
/// for both and no field on it.
const NAMED_OPERATOR_KINDS: &[(&str, &str)] = &[("cpp", "lambda_default_capture")];

/// True when the anonymous token at `index` of a `parent_kind` node,
/// standing in `field`, is behaviour rather than framing: the grammar
/// fielded it as an operator, or left the production's operator unfielded
/// ([`UNFIELDED_OPERATOR_PRODUCTIONS`], [`LEADING_OPERATOR_PRODUCTIONS`]).
#[must_use]
pub fn is_operator_token(
    language: &str,
    parent_kind: &str,
    field: Option<&str>,
    index: usize,
) -> bool {
    match field {
        Some(name) => OPERATOR_FIELDS.contains(&name),
        None => {
            is_unfielded_operator(language, parent_kind)
                || (index == 0 && LEADING_OPERATOR_PRODUCTIONS.contains(&(language, parent_kind)))
        }
    }
}

/// True when `language`'s grammar left this production's operator
/// unfielded, so the anonymous token in it is behaviour rather than
/// framing.
///
/// Reads the language id and the production kind, both AST metadata. The
/// token is a label carried through to the leaf; it never decides the
/// role, and a row written for one grammar never answers for another.
#[must_use]
pub fn is_unfielded_operator(language: &str, parent_kind: &str) -> bool {
    UNFIELDED_OPERATOR_PRODUCTIONS
        .iter()
        .any(|(keyed_language, production)| {
            *keyed_language == language && *production == parent_kind
        })
}

#[cfg(test)]
mod tests;
