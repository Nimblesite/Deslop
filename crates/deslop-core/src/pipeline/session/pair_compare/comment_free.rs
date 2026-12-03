//! [CLONE-BUCKETS-IDENTICAL] Source identity apart from comments.
//!
//! A comment is not code: two ranges whose every token agrees and whose
//! only differences sit inside comment nodes are the same source text.
//! Comment extents come from the grammar's own comment nodes, parsed once
//! per file and remembered for the measurement's lifetime.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
};

use tree_sitter::Node;

use crate::{
    fingerprint::Fingerprint,
    lang::{LanguageParser, shared::parse_source},
    pipeline::session::PipelineSession,
    report_render::canonicalise_whitespace,
    state::FileId,
};

/// What a comment leaves behind: it separates the tokens either side of it.
const COMMENT_STAND_IN: u8 = b' ';

/// Each file's comment byte ranges, in source order; `None` for a file
/// whose language has no parser here or does not parse.
type SpansByFile = HashMap<FileId, Option<Arc<[Range<usize>]>>>;

/// Comment byte ranges per file, in source order; `None` for a file whose
/// language has no parser here or does not parse.
#[derive(Default)]
pub(super) struct CommentSpans {
    /// One parse per file, however many pairs ask.
    by_file: Mutex<SpansByFile>,
}

impl CommentSpans {
    /// Whether the two endpoints hold the same whitespace-folded text once
    /// every comment is set aside. Unknown comment extents prove nothing.
    pub(super) fn same_code(
        &self,
        session: &PipelineSession,
        left: &Fingerprint,
        right: &Fingerprint,
    ) -> bool {
        self.code_text(session, left)
            .zip(self.code_text(session, right))
            .is_some_and(|(first, second)| first == second)
    }

    /// The endpoint's whitespace-folded source with each comment replaced
    /// by one space.
    fn code_text(&self, session: &PipelineSession, endpoint: &Fingerprint) -> Option<Vec<u8>> {
        let source = session.sources.get(&endpoint.file_id)?;
        let comments = self.spans(session, endpoint.file_id, source)?;
        let range = endpoint.byte_range.start..endpoint.byte_range.end;
        let mut code = Vec::with_capacity(range.len());
        let mut cursor = range.start;
        for comment in comments
            .iter()
            .filter(|comment| comment.start < range.end && comment.end > range.start)
        {
            code.extend_from_slice(source.get(cursor..comment.start.max(cursor))?);
            code.push(COMMENT_STAND_IN);
            cursor = comment.end.min(range.end).max(cursor);
        }
        code.extend_from_slice(source.get(cursor..range.end)?);
        Some(canonicalise_whitespace(&code))
    }

    /// The file's comment ranges, parsed on first request.
    fn spans(
        &self,
        session: &PipelineSession,
        file_id: FileId,
        source: &[u8],
    ) -> Option<Arc<[Range<usize>]>> {
        let known = self.lock().get(&file_id).cloned();
        if let Some(remembered) = known {
            return remembered;
        }
        // Parsed outside the lock: two workers racing one file parse it
        // twice and store the same ranges.
        let parsed = parser_for(session, file_id).and_then(|parser| comment_ranges(parser, source));
        let _previous = self.lock().insert(file_id, parsed.clone());
        parsed
    }

    /// The memo, recovered from a poisoned lock: it only ever holds
    /// complete entries.
    fn lock(&self) -> std::sync::MutexGuard<'_, SpansByFile> {
        self.by_file.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The parser registered for the file's language.
fn parser_for(session: &PipelineSession, file_id: FileId) -> Option<&dyn LanguageParser> {
    let language = session.file_languages.get(&file_id)?;
    session
        .parsers
        .iter()
        .find(|parser| parser.id() == *language)
        .map(AsRef::as_ref)
}

/// Every comment node's byte range in `source`, in source order.
fn comment_ranges(parser: &dyn LanguageParser, source: &[u8]) -> Option<Arc<[Range<usize>]>> {
    let tree = parse_source(parser.id(), &parser.grammar(), source).ok()?;
    let mut ranges = Vec::new();
    let mut pending: Vec<Node<'_>> = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if parser.is_comment_kind(node.kind()) {
            ranges.push(node.byte_range());
            continue;
        }
        let mut cursor = node.walk();
        pending.extend(node.children(&mut cursor));
    }
    ranges.sort_unstable_by_key(|range| range.start);
    Some(ranges.into())
}
