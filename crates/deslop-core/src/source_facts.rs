//! What one parse learns about a source file beyond its tree
//! ([METRICS-CODE-LINES], [EXCLUSION-GENERATED-BANNER]): which lines hold
//! code, and whether a generator wrote it. Worked out beside the only
//! parse a file gets, so no later stage reads its comments again.

use tree_sitter::Tree;

use crate::{
    ast::{ByteRange, NormalizedNode},
    config::opens_with_generated_banner,
    error::CoreError,
    lang::{c::is_misread, shared::parse_source, LanguageParser},
    state::FileId,
};

/// Lines one bitset word covers.
const LINES_PER_WORD: usize = 64;
/// The byte-order mark an editor may write before the first character.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// [`LanguageParser::parse_and_normalize`], keeping the facts of the same
/// parse.
///
/// # Errors
///
/// As [`LanguageParser::parse_and_normalize`].
pub fn parse_with_facts(
    parser: &dyn LanguageParser,
    source: &[u8],
    file_id: FileId,
) -> Result<(NormalizedNode, SourceFacts), CoreError> {
    let tree = parse_source(parser.id(), &parser.grammar(), source)?;
    let normalized = parser.normalize(&tree, source, file_id)?;
    Ok((normalized, SourceFacts::of(&tree, source, parser)))
}

/// The facts of one parsed file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceFacts {
    /// Lines that hold code.
    pub code_lines: CodeLines,
    /// Whether the file opens with a generator's banner.
    pub generated: bool,
    /// Whether the grammar could not fully read the file
    /// ([LANG-CAND-CPP-MISREAD]).
    pub misread: bool,
}

impl SourceFacts {
    /// Reads the facts of `source` off its tree.
    #[must_use]
    pub fn of(tree: &Tree, source: &[u8], parser: &dyn LanguageParser) -> Self {
        Self {
            code_lines: CodeLines::outside(&comment_ranges(tree, parser), source),
            generated: opens_with_generated_banner(tree.root_node(), source, parser),
            misread: is_misread(parser.id(), tree.root_node()),
        }
    }
}

/// The lines of one file that hold code: at least one character that is
/// neither whitespace nor part of a comment ([METRICS-CODE-LINES]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeLines {
    /// One bit per line, first line in the lowest bit of the first word.
    /// A live session holds one set per file, so it keeps no spare capacity
    /// ([LIVE-SCHEDULER-HEAP-STEADY]).
    words: Box<[u64]>,
}

impl CodeLines {
    /// Marks every line of `source` holding a character outside
    /// `comments`, which are in source order and do not overlap.
    #[must_use]
    pub fn outside(comments: &[ByteRange], source: &[u8]) -> Self {
        let mut words = Vec::new();
        let mut pending = comments.iter().peekable();
        let mut line = 0_usize;
        let text_start = if source.starts_with(BYTE_ORDER_MARK) {
            BYTE_ORDER_MARK.len()
        } else {
            0
        };
        for (offset, byte) in source.iter().enumerate().skip(text_start) {
            while pending.next_if(|comment| comment.end <= offset).is_some() {}
            let in_comment = pending.peek().is_some_and(|next| next.start <= offset);
            if *byte == b'\n' {
                line = line.saturating_add(1);
            } else if !in_comment && !byte.is_ascii_whitespace() {
                mark(&mut words, line);
            }
        }
        Self::from_words(words)
    }

    /// Rebuilds the set from its stored words.
    pub(crate) fn from_words(words: Vec<u64>) -> Self {
        Self {
            words: words.into_boxed_slice(),
        }
    }

    /// The stored form of the set.
    pub(crate) fn words(&self) -> &[u64] {
        &self.words
    }

    /// How many lines hold code.
    #[must_use]
    pub fn count(&self) -> u64 {
        self.words
            .iter()
            .map(|word| u64::from(word.count_ones()))
            .sum()
    }

    /// Whether the 1-indexed `line` holds code.
    #[must_use]
    pub fn contains(&self, line: u64) -> bool {
        let Some(index) = line
            .checked_sub(1)
            .and_then(|line| usize::try_from(line).ok())
        else {
            return false;
        };
        self.words
            .get(index / LINES_PER_WORD)
            .is_some_and(|word| word & line_bit(index) != 0)
    }
}

/// Marks the 0-indexed `line` in `words`, growing them to reach it.
fn mark(words: &mut Vec<u64>, line: usize) {
    let index = line / LINES_PER_WORD;
    if index >= words.len() {
        words.resize(index.saturating_add(1), 0);
    }
    if let Some(word) = words.get_mut(index) {
        *word |= line_bit(line);
    }
}

/// The bit the 0-indexed `line` has in its word.
const fn line_bit(line: usize) -> u64 {
    1 << (line % LINES_PER_WORD)
}

/// Every outermost comment of `tree`, in source order.
fn comment_ranges(tree: &Tree, parser: &dyn LanguageParser) -> Vec<ByteRange> {
    let mut ranges = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let is_comment = parser.is_comment_kind(node.kind());
        if is_comment {
            ranges.push(ByteRange {
                start: node.start_byte(),
                end: node.end_byte(),
            });
        }
        if !is_comment && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return ranges;
            }
        }
    }
}

#[cfg(test)]
mod tests;
