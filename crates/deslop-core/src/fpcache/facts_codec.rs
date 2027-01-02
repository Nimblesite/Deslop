//! The [`SourceFacts`] section of a cache blob.

use std::io::{self, Cursor};

use super::blob::{read_record_count, read_u64};
use crate::source_facts::{CodeLines, SourceFacts};

/// Encoded bytes of one `u64`.
const WORD_LEN: usize = 8;

/// Flag bit of [`SourceFacts::generated`].
const GENERATED_BIT: u64 = 1;
/// Flag bit of [`SourceFacts::misread`].
const MISREAD_BIT: u64 = 2;

/// `bit` when `set`, otherwise nothing.
const fn flag(set: bool, bit: u64) -> u64 {
    if set {
        bit
    } else {
        0
    }
}

/// Exact encoded bytes of `facts`: the flags, the word count and
/// the words.
pub(super) fn encoded_facts_len(facts: &SourceFacts) -> usize {
    facts
        .code_lines
        .words()
        .len()
        .saturating_add(2)
        .saturating_mul(WORD_LEN)
}

/// Appends `facts` to `out`.
pub(super) fn encode_facts(facts: &SourceFacts, out: &mut Vec<u8>) {
    let words = facts.code_lines.words();
    let count = u64::try_from(words.len()).unwrap_or(u64::MAX);
    let flags = flag(facts.generated, GENERATED_BIT) | flag(facts.misread, MISREAD_BIT);
    for value in [flags, count].iter().chain(words) {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// Reads the section [`encode_facts`] wrote.
pub(super) fn decode_facts(cursor: &mut Cursor<&[u8]>) -> io::Result<SourceFacts> {
    let flags = read_u64(&mut *cursor)?;
    let count = read_record_count(&mut *cursor, WORD_LEN)?;
    let words = (0..count)
        .map(|_| read_u64(&mut *cursor))
        .collect::<io::Result<Vec<u64>>>()?;
    Ok(SourceFacts {
        code_lines: CodeLines::from_words(words),
        generated: flags & GENERATED_BIT != 0,
        misread: flags & MISREAD_BIT != 0,
    })
}
