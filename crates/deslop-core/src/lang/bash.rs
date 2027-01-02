//! Bash language plugin.
//!
//! Implements [PIPELINE-LANG-TRAIT] for Bash and POSIX shell using the
//! `tree-sitter-bash` grammar ([LANG-CAND-BASH]). Normalisation follows the
//! Type-2-invariance principle ([CLONE-TYPE-TAXONOMY]):
//!
//! - Variable names — `variable_name`, `special_variable_name` — and
//!   heredoc delimiters (`heredoc_start`, `heredoc_end`, a label the author
//!   chose) collapse to `"__ident__"`, so a renamed variable or delimiter
//!   never hides a copy.
//! - Everything a command is made of is a `word`: its name, its flags and
//!   its arguments. `word`, `number`, `raw_string`, `ansi_c_string`,
//!   `string_content`, `heredoc_content`, `heredoc_body` (a quoted
//!   heredoc's payload has no inner node), `regex`, `extglob_pattern` and
//!   `file_descriptor` collapse to `"__literal__"`. The command name stays
//!   under its `command_name` wrapper as literal *content*: a shell
//!   command's name is what it does, so `rm -rf "$dir"` and `cp -r "$dir"`
//!   share a shape and are never called a renamed copy.
//! - `comment` is dropped as trivia; the shebang is a comment here.
//! - Expansions, substitutions, redirects, tests, pipelines and every
//!   statement form pass through unchanged. The behaviour-bearing tokens
//!   the grammar leaves unfielded (`&&` / `||`, `|` / `|&`, `>` / `>>`,
//!   `while` / `until`, `[` / `[[`, `<(` / `>(`, `;&` / `;;&`) are kept by
//!   [`super::operators`]; the named `test_operator` leaf (`-f`, `-gt`)
//!   keeps its spelling through the operator-field rule in
//!   [`super::shared`] ([PIPELINE-NORMALIZE-AST-OPERATOR]).
//!
//! Shared walking / interning plumbing lives in [`super::shared`].

use tree_sitter::Node;

use crate::lang::{LanguageSpec, SpecParser};

/// What the Bash plugin is made of ([PIPELINE-LANG-TRAIT]): the grammar and
/// the identifier / literal / trivia families emitted by `tree-sitter-bash`
/// 0.25.x ([LANG-CAND-BASH]). `.zsh` is not claimed: the grammar cannot
/// read zsh's glob qualifiers and parameter flags.
static SPEC: LanguageSpec = LanguageSpec {
    id: "bash",
    file_extensions: &["sh", "bash"],
    grammar: || tree_sitter_bash::LANGUAGE.into(),
    comment_kinds: &["comment"],
    identifier_kinds: &[
        "variable_name",
        "special_variable_name",
        "heredoc_start",
        "heredoc_end",
    ],
    literal_kinds: &[
        "word",
        "number",
        "raw_string",
        "ansi_c_string",
        "string_content",
        "heredoc_content",
        "heredoc_body",
        "regex",
        "extglob_pattern",
        "file_descriptor",
    ],
    prologue_kinds: &[],
    refactor: None,
};

/// The Bash implementation of [`LanguageParser`](crate::lang::LanguageParser).
pub static PARSER: SpecParser = SpecParser(&SPEC);

/// The kinds holding a heredoc's text.
const HEREDOC_TEXT_KINDS: [&str; 2] = ["heredoc_content", "heredoc_body"];

/// [PIPELINE-NORMALIZE-AST] Whether `node` is heredoc text spanning no
/// bytes. The grammar closes every heredoc that ends on an expansion with
/// one, so it says nothing the expansion before it has not said.
pub(super) fn is_empty_heredoc_text(node: Node<'_>) -> bool {
    HEREDOC_TEXT_KINDS.contains(&node.kind()) && node.byte_range().is_empty()
}
