//! Where a snippet's code already lives in the workspace
//! ([MCP-TOOL-FINDSIMILAR-EXISTING]): the fingerprints that carry a
//! snippet's normalised subtrees, as ranges and as published occurrences.
//! Split from the parent module, which owns the session's lifecycle.

use std::path::PathBuf;

use super::{pair_compare::raw_text_identity, PipelineSession};
use crate::{
    ast::ByteRange,
    fingerprint::Fingerprint,
    report::{ExistingCopy, PairTextIdentity, ReportCluster, ReportOccurrence},
    report_hide::{MemberFile, ReportHide},
    report_render::{located_occurrence, LineIndex, Located},
};

/// One fingerprinted part of a snippet: what it normalises to, its own
/// text, and whether it is all the code the snippet holds.
#[derive(Debug)]
pub struct SnippetPart<'snippet> {
    /// Digest of the part's normalised subtree.
    pub hash: [u8; 32],
    /// The part as the caller wrote it, borrowed: parts nest, so a copy of
    /// each would grow with the square of the snippet
    /// ([LIVE-SCHEDULER-HEAP-LOOKUP-PEAK]).
    pub text: &'snippet str,
    /// True when no code of the snippet lies outside this part.
    pub whole: bool,
}

impl PipelineSession {
    /// Resolves subtree digests to the live occurrences that carry
    /// them — the workspace path and byte range of every fingerprint
    /// whose normalised-subtree hash is in `hashes`
    /// ([PIPELINE-FINGERPRINT-MERKLE]).
    ///
    /// The join `find_similar` runs for snippet input: a snippet has no
    /// workspace identity, so it can only be located by content. The
    /// public cluster id is *not* content alone ([PIPELINE-DETERMINISM],
    /// gh #430 — it mixes the members' paths so same-shape findings in
    /// different files never share one), so a caller that matched
    /// `encode_short_id(hash) == cluster.id` returned empty for every
    /// snippet the moment ids stopped being bare member digests. The
    /// occurrence ranges this returns are joined against the report
    /// through [`Report`] range lookups, which is the same join the
    /// open-range variant of `find_similar` uses.
    #[must_use]
    pub fn subtree_occurrences(&self, hashes: &[[u8; 32]]) -> Vec<(PathBuf, ByteRange)> {
        self.carrying(hashes)
            .filter_map(|found| {
                self.path_for(found.file_id)
                    .map(|path| (path.to_path_buf(), found.byte_range))
            })
            .collect()
    }

    /// [MCP-TOOL-FINDSIMILAR-EXISTING] Every outermost place that holds the
    /// whole snippet, and every one that holds a part of it and that no
    /// cluster of `clusters` lists, closest text first. A match strictly
    /// inside another match of the same file is the same place read at a
    /// smaller scale, so only the outermost is listed.
    #[must_use]
    pub fn existing_copies(
        &self,
        parts: &[SnippetPart<'_>],
        clusters: &[ReportCluster],
    ) -> Vec<ExistingCopy> {
        let hide = ReportHide::new(&self.exclusion, &self.analysed);
        let hashes: Vec<[u8; 32]> = parts.iter().map(|part| part.hash).collect();
        let carrying: Vec<&Fingerprint> = self.carrying(&hashes).collect();
        let mut found: Vec<ExistingCopy> = outermost(&carrying)
            .into_iter()
            .filter_map(|member| {
                let occurrence = self.published(member, &hide)?;
                let held = || parts.iter().filter(|part| part.hash == member.hash);
                let answers = held().any(|part| part.whole) || !is_listed(&occurrence, clusters);
                answers.then(|| ExistingCopy {
                    text_identity: self.closest_text(member, held()),
                    occurrence,
                })
            })
            .collect();
        found.sort_by(|left, right| closeness(left).cmp(&closeness(right)));
        found
    }

    /// How far `member`'s text is the text of the closest of `parts`.
    fn closest_text<'p>(
        &self,
        member: &Fingerprint,
        parts: impl Iterator<Item = &'p SnippetPart<'p>>,
    ) -> PairTextIdentity {
        let text = self
            .sources
            .get(&member.file_id)
            .and_then(|source| source.get(member.byte_range.start..member.byte_range.end))
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        text.and_then(|text| {
            parts
                .map(|part| raw_text_identity(part.text, text))
                .min_by_key(|identity| identity_rank(*identity))
        })
        .unwrap_or(PairTextIdentity::Different)
    }

    /// The live fingerprints whose normalised-subtree hash is in `hashes`.
    fn carrying<'s>(&'s self, hashes: &'s [[u8; 32]]) -> impl Iterator<Item = &'s Fingerprint> {
        self.store
            .fingerprints()
            .iter()
            .filter(move |found| hashes.contains(&found.hash))
    }

    /// `member` as a published occurrence, hidden exactly when the report
    /// would hide its file.
    fn published(&self, member: &Fingerprint, hide: &ReportHide<'_>) -> Option<ReportOccurrence> {
        let absolute = self.path_for(member.file_id)?;
        let source = self.sources.get(&member.file_id)?;
        let language = self
            .file_languages
            .get(&member.file_id)
            .copied()
            .unwrap_or("");
        let hidden = hide.hides(&MemberFile {
            id: member.file_id,
            path: Some(absolute),
            language,
        });
        let line_index = LineIndex::new(source);
        let located = Located {
            language,
            absolute: Some(absolute),
            range: member.byte_range,
            line_index: Some(&line_index),
            hidden,
        };
        Some(located_occurrence(&located, &self.root))
    }
}

/// Whether an occurrence of one of `clusters` contains `found`: that
/// cluster already answers for the place.
fn is_listed(found: &ReportOccurrence, clusters: &[ReportCluster]) -> bool {
    clusters
        .iter()
        .flat_map(|cluster| &cluster.occurrences)
        .any(|listed| {
            listed.path == found.path
                && listed.start_byte <= found.start_byte
                && found.end_byte <= listed.end_byte
        })
}

/// Sort key: the closest text first, then workspace order.
fn closeness(copy: &ExistingCopy) -> (u8, &PathBuf, usize) {
    (
        identity_rank(copy.text_identity),
        &copy.occurrence.path,
        copy.occurrence.start_byte,
    )
}

/// The same text ranks before re-indented text, and that before the rest.
const fn identity_rank(identity: PairTextIdentity) -> u8 {
    match identity {
        PairTextIdentity::ByteIdentical => 0,
        PairTextIdentity::IndentationOnly => 1,
        PairTextIdentity::Different => 2,
    }
}

/// The matches no other match of the same file strictly encloses, each
/// range once.
fn outermost<'f>(matches: &[&'f Fingerprint]) -> Vec<&'f Fingerprint> {
    let mut kept: Vec<&Fingerprint> = Vec::new();
    for member in matches {
        let enclosed = matches.iter().any(|other| {
            other.file_id == member.file_id && other.byte_range.strictly_encloses(member.byte_range)
        });
        let repeated = kept
            .iter()
            .any(|seen| seen.file_id == member.file_id && seen.byte_range == member.byte_range);
        if !enclosed && !repeated {
            kept.push(member);
        }
    }
    kept
}
