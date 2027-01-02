//! Language parser plugins; Kotlin remains unregistered ([LANG-CAND-KOTLIN]).
//!
//! Implements [PIPELINE-LANG-TRAIT]. A language plugin is one `static
//! LanguageSpec`: a tree-sitter grammar, a file-extension filter, the kind
//! tables that flatten identifier / literal / trivia nodes into their
//! structural kind, and the refactor tables when the language offers the
//! extract / merge actions. [`SpecParser`] turns any spec into a
//! [`LanguageParser`], so a plugin carries no code of its own unless it
//! parses differently (Osprey's error recovery). The trait output —
//! [`NormalizedNode`] — is identical across languages so downstream stages
//! never branch on language.

use tree_sitter::{Language, Tree};

use crate::{
    ast::NormalizedNode,
    error::CoreError,
    refactor::{
        emit::{EmitOutcome, EmitRequest},
        merge::{MergeEmitOutcome, MergeEmitRequest},
        tables::{BindingKind, MergeTables, ReferenceTable, ScopeKinds, EMPTY_REFERENCE_TABLE},
    },
    state::FileId,
};

pub mod bash;
pub mod c;
pub mod csharp;
mod csharp_merge;
pub mod dart;
pub(crate) mod ecmascript;
pub mod fsharp;
pub mod go;
pub mod java;
pub mod javascript;
mod merge_emit;
pub mod operators;
pub mod osprey;
pub(crate) mod osprey_selection;
pub mod php;
pub mod python;
pub mod rust_lang;
pub mod shared;
pub mod typescript;

/// [PIPELINE-LANG-TRAIT] The registered parser that claims `path`'s
/// extension — matched lowercase and without the leading `.` — or `None`
/// when no parser does. The one place a file is mapped to its language,
/// so a report consumer and the engine cannot disagree about which
/// grammar a path belongs to.
#[must_use]
pub fn parser_for_path<'parsers>(
    parsers: &'parsers [Box<dyn LanguageParser>],
    path: &std::path::Path,
) -> Option<&'parsers dyn LanguageParser> {
    let extension = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_lowercase)?;
    parsers
        .iter()
        .map(Box::as_ref)
        .find(|parser| parser.file_extensions().contains(&extension.as_str()))
}

/// What one language plugin is made of ([PIPELINE-LANG-TRAIT]): the
/// data every language differs by, so no plugin repeats the parse,
/// accessor or refactor-dispatch code around it.
#[derive(Debug)]
pub struct LanguageSpec {
    /// Stable identifier for the language (`"csharp"`, `"rust"`, ...).
    pub id: &'static str,
    /// Source file extensions, lowercase and without the leading `.`.
    pub file_extensions: &'static [&'static str],
    /// Loads the tree-sitter grammar.
    pub grammar: fn() -> Language,
    /// Grammar node kinds dropped as trivia.
    pub comment_kinds: &'static [&'static str],
    /// Grammar identifier leaves, collapsed to [`shared::IDENTIFIER_KIND`]
    /// so a rename cannot perturb a fingerprint (Type-2 detection per
    /// [CLONE-TYPE-TAXONOMY]).
    pub identifier_kinds: &'static [&'static str],
    /// Grammar literal leaves, collapsed to [`shared::LITERAL_KIND`] so a
    /// constant edit cannot perturb a fingerprint either.
    pub literal_kinds: &'static [&'static str],
    /// Kinds that may sit above a file's opening comments without being
    /// code ([EXCLUSION-GENERATED-BANNER]). PHP's `<?php` tag is the only
    /// member any grammar has.
    pub prologue_kinds: &'static [&'static str],
    /// Refactor tables and emitters; `None` leaves the language without
    /// extract or merge support.
    pub refactor: Option<RefactorTables>,
}

impl LanguageSpec {
    /// Builds a [`LanguageSpec`] with no opening prologue kind and no
    /// language-specific refactor tables ([PIPELINE-LANG-TRAIT]).
    #[must_use]
    pub const fn plain(
        id: &'static str,
        file_extensions: &'static [&'static str],
        grammar: fn() -> Language,
        comment_kinds: &'static [&'static str],
        identifier_kinds: &'static [&'static str],
        literal_kinds: &'static [&'static str],
    ) -> Self {
        Self {
            id,
            file_extensions,
            grammar,
            comment_kinds,
            identifier_kinds,
            literal_kinds,
            prologue_kinds: &[],
            refactor: None,
        }
    }

    /// Whether `kind` names one of this grammar's comment nodes — the
    /// trivia [`LanguageParser::parse_and_normalize`] drops. The report
    /// reads a file's opening comments through it
    /// ([EXCLUSION-GENERATED-BANNER]).
    #[must_use]
    pub fn is_comment_kind(&self, kind: &str) -> bool {
        self.comment_kinds.contains(&kind)
    }

    /// Whether `kind` may sit above a file's opening comments without
    /// being code ([EXCLUSION-GENERATED-BANNER]).
    #[must_use]
    pub fn is_prologue_kind(&self, kind: &str) -> bool {
        self.prologue_kinds.contains(&kind)
    }

    /// Classifies one raw tree-sitter kind for [PIPELINE-NORMALIZE-AST]:
    /// trivia leaves the tree, identifier leaves collapse to
    /// [`shared::IDENTIFIER_KIND`], literal leaves to
    /// [`shared::LITERAL_KIND`], and every other kind passes through
    /// interned so structure is preserved exactly.
    #[must_use]
    pub fn normalise_kind(&self, raw: &str) -> Option<&'static str> {
        if self.comment_kinds.contains(&raw) {
            return None;
        }
        if self.identifier_kinds.contains(&raw) {
            return Some(shared::IDENTIFIER_KIND);
        }
        if self.literal_kinds.contains(&raw) {
            return Some(shared::LITERAL_KIND);
        }
        Some(shared::intern_kind(raw))
    }
}

/// Everything a language adds to its grammar for the refactor ([PIPELINE-LANG-TRAIT]).
#[derive(Debug)]
pub struct RefactorTables {
    /// Binding-introducing node kinds for the free-variable walk
    /// ([AUTOFIX-EXTRACT-FREE-VARS]).
    pub bindings: &'static [BindingKind],
    /// Identifier-reference recognition for the same walk.
    pub references: ReferenceTable,
    /// Container / scope kinds for the extract preconditions
    /// ([AUTOFIX-EXTRACT-PRECONDITIONS] rules 4–5).
    pub scope_kinds: ScopeKinds,
    /// Emits the extract-method declaration and call text
    /// ([AUTOFIX-EXTRACT-EMITTER]). `None` means the language has the
    /// tables but no verbatim emitter yet, so the action is not offered.
    pub emit_extract: Option<fn(&EmitRequest<'_, '_>) -> Option<EmitOutcome>>,
    /// The mechanical merge ([AUTOFIX-MERGE-GATE], [AUTOFIX-MERGE-SAFETY]).
    /// `None` routes every merge to `ai_or_human`.
    pub merge: Option<MergeSupport>,
}

/// The mechanical merge for one language ([AUTOFIX-MERGE-SAFETY]).
#[derive(Debug)]
pub struct MergeSupport {
    /// Boundary and literal-type tables.
    pub tables: MergeTables,
    /// Syntactic declared-type lookup for an identifier hole (D): the
    /// explicit type text of `name`'s declaration inside `function`, or
    /// `None` when no explicit declaration is visible — which refuses the
    /// merge.
    pub declared_type_of: fn(tree_sitter::Node<'_>, &str, &[u8]) -> Option<String>,
    /// Emits the merged helper and per-site call texts
    /// ([AUTOFIX-MERGE-NAMES] typed parameters, no placeholders). `None`
    /// routes the merge to `ai_or_human`.
    pub emit_merge: fn(&MergeEmitRequest<'_, '_>) -> Option<MergeEmitOutcome>,
}

/// A [`LanguageParser`] that is nothing but its [`LanguageSpec`]: every
/// registered language whose parsing follows the spec exactly. A plugin is
/// then one `static LanguageSpec` plus one `static` of this type.
#[derive(Debug, Clone, Copy)]
pub struct SpecParser(pub &'static LanguageSpec);

impl LanguageParser for SpecParser {
    fn spec(&self) -> &'static LanguageSpec {
        self.0
    }
}

/// A language plugin. One instance per language per pipeline run.
pub trait LanguageParser: std::fmt::Debug + Send + Sync {
    /// The grammar this parser reads: identifier, extensions, tree-sitter
    /// language, kind tables and refactor tables. Everything below
    /// defaults from it.
    fn spec(&self) -> &'static LanguageSpec;

    /// Stable identifier for this language (`"csharp"`, `"rust"`, ...).
    fn id(&self) -> &'static str {
        self.spec().id
    }

    /// Source file extensions handled by this parser, lowercase and without
    /// leading `.` (e.g. `&["cs"]` for C#).
    fn file_extensions(&self) -> &'static [&'static str] {
        self.spec().file_extensions
    }

    /// Returns the tree-sitter grammar used by [`Self::parse_and_normalize`].
    fn grammar(&self) -> Language {
        (self.spec().grammar)()
    }

    /// Whether `kind` names one of this grammar's comment nodes — the
    /// trivia [`Self::parse_and_normalize`] drops. The report reads a
    /// file's opening comments through it ([EXCLUSION-GENERATED-BANNER]).
    fn is_comment_kind(&self, kind: &str) -> bool {
        self.spec().is_comment_kind(kind)
    }

    /// Whether `kind` names a node that may sit above a file's opening
    /// comments without being code ([EXCLUSION-GENERATED-BANNER]).
    fn is_prologue_kind(&self, kind: &str) -> bool {
        self.spec().is_prologue_kind(kind)
    }

    /// Parses `source` and returns a normalised AST rooted at the file. All
    /// subtrees carry `file_id`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::GrammarLoad`] if the tree-sitter grammar cannot
    /// be applied to the parser, and [`CoreError::ParseFailed`] if the
    /// parser did not produce a tree.
    fn parse_and_normalize(
        &self,
        source: &[u8],
        file_id: FileId,
    ) -> Result<NormalizedNode, CoreError> {
        let spec = self.spec();
        let tree = shared::parse_source(spec.id, &(spec.grammar)(), source)?;
        self.normalize(&tree, source, file_id)
    }

    /// The normalised AST of an already-parsed `tree` of `source`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::AstTooDeep`] for a tree nested past the depth
    /// limit, and [`CoreError::ParseFailed`] when nothing in it is intact.
    fn normalize(
        &self,
        tree: &Tree,
        source: &[u8],
        file_id: FileId,
    ) -> Result<NormalizedNode, CoreError> {
        shared::build_normalised_root(tree, shared::Walk::new(source, file_id, self.spec()))
    }

    /// The language's refactor tables, when it has any. The single source
    /// every method below reads from, so a language adds refactor support
    /// by listing tables and never by overriding the trait.
    fn refactor_tables(&self) -> Option<&'static RefactorTables> {
        self.spec().refactor.as_ref()
    }

    /// Binding-introducing node table for the refactor free-variable
    /// walk ([AUTOFIX-EXTRACT-FREE-VARS]); empty without refactor tables.
    fn binding_node_kinds(&self) -> &'static [BindingKind] {
        self.refactor_tables().map_or(&[], |tables| tables.bindings)
    }

    /// Identifier-reference recognition table for the refactor
    /// free-variable walk ([AUTOFIX-EXTRACT-FREE-VARS]); recognises no
    /// references without refactor tables.
    fn identifier_reference_kinds(&self) -> &'static ReferenceTable {
        self.refactor_tables()
            .map_or(&EMPTY_REFERENCE_TABLE, |tables| &tables.references)
    }

    /// Container/scope kinds for the extract-method preconditions
    /// ([AUTOFIX-EXTRACT-PRECONDITIONS] rules 4–5). `None` means the
    /// verbatim extract action is not offered for this language.
    fn extract_scope_kinds(&self) -> Option<&'static ScopeKinds> {
        self.refactor_tables().map(|tables| &tables.scope_kinds)
    }

    /// Emits the language-shaped extract-method declaration and call
    /// text ([AUTOFIX-EXTRACT-EMITTER]). `None` means the language has
    /// free-variable tables but no emitter, so no action is offered.
    fn emit_extract_method(&self, request: &EmitRequest<'_, '_>) -> Option<EmitOutcome> {
        (self.refactor_tables()?.emit_extract?)(request)
    }

    /// Per-language tables for the mechanical merge
    /// ([AUTOFIX-MERGE-GATE], [AUTOFIX-MERGE-SAFETY]). `None` routes
    /// every merge to `ai_or_human`.
    fn merge_tables(&self) -> Option<&'static MergeTables> {
        self.refactor_tables()?
            .merge
            .as_ref()
            .map(|merge| &merge.tables)
    }

    /// Syntactic declared-type lookup for an identifier hole
    /// ([AUTOFIX-MERGE-SAFETY] D): the explicit type text of `name`'s
    /// declaration inside `function`, or `None` when no explicit
    /// declaration is visible — which refuses the merge.
    fn declared_type_of(
        &self,
        function: tree_sitter::Node<'_>,
        name: &str,
        source: &[u8],
    ) -> Option<String> {
        let merge = self.refactor_tables()?.merge.as_ref()?;
        (merge.declared_type_of)(function, name, source)
    }

    /// Emits the language-shaped merged helper and per-site call texts
    /// ([AUTOFIX-MERGE-NAMES] typed parameters, no placeholders).
    /// `None` routes the merge to `ai_or_human`.
    fn emit_merge_method(&self, request: &MergeEmitRequest<'_, '_>) -> Option<MergeEmitOutcome> {
        let merge = self.refactor_tables()?.merge.as_ref()?;
        (merge.emit_merge)(request)
    }
}
