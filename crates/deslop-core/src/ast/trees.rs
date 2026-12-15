//! [PIPELINE-INCREMENTAL-ANALYSIS-TREES] Normalised trees looked up by file.
//!
//! Every measurement stage reads a member's tree by its file id and nothing
//! else, so the stages take a [`TreeSource`] rather than a materialised
//! population: a live pass hands them trees parsed on first use, so an edit
//! parses only the files whose pairs it re-measures.

use std::{collections::HashMap, hash::BuildHasher};

use super::{ByteRange, NormalizedNode};
use crate::{fingerprint::MerkleIndex, state::FileId};

/// Normalised trees by file id.
pub trait TreeSource: Sync {
    /// The normalised tree of `file`, or `None` when the source holds none.
    fn tree(&self, file: FileId) -> Option<&NormalizedNode>;

    /// Whether `range` of `file` is a run of whole authored functions, as
    /// `measure` reads it off the file's tree. The answer is a pure function
    /// of the file's bytes, so a source that outlives one render may answer
    /// an unchanged file from memory and leave its tree unparsed.
    fn function_run(&self, _file: FileId, _range: ByteRange, measure: &dyn Fn() -> bool) -> bool {
        measure()
    }

    /// The Merkle hashes of `file`'s larger subtrees, when the source keeps
    /// them beside the tree ([PIPELINE-FINGERPRINT-MERKLE-TABLE]). A source
    /// that keeps none answers `None`, and a stage wanting a subtree's hash
    /// re-derives it from the tree: the same value, at the subtree's cost.
    fn merkle(&self, _file: FileId) -> Option<&MerkleIndex> {
        None
    }
}

/// A borrowed source is a source.
impl<T: TreeSource + ?Sized> TreeSource for &T {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        (**self).tree(file)
    }

    fn merkle(&self, file: FileId) -> Option<&MerkleIndex> {
        (**self).merkle(file)
    }

    fn function_run(&self, file: FileId, range: ByteRange, measure: &dyn Fn() -> bool) -> bool {
        (**self).function_run(file, range, measure)
    }
}

impl std::fmt::Debug for dyn TreeSource + '_ {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TreeSource")
    }
}

/// A materialised population, searched by file id.
impl TreeSource for [NormalizedNode] {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        self.iter().find(|tree| tree.file_id == file)
    }
}

/// A materialised population, searched by file id.
impl TreeSource for Vec<NormalizedNode> {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        self.as_slice().tree(file)
    }
}

/// A fixed population, searched by file id.
impl<const N: usize> TreeSource for [NormalizedNode; N] {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        self.as_slice().tree(file)
    }
}

/// An index over a materialised population.
impl<S: BuildHasher + Sync> TreeSource for HashMap<FileId, &NormalizedNode, S> {
    fn tree(&self, file: FileId) -> Option<&NormalizedNode> {
        self.get(&file).copied()
    }
}

/// An index over a population of `trees`.
#[must_use]
pub fn tree_index_of(trees: &[NormalizedNode]) -> HashMap<FileId, &NormalizedNode> {
    trees.iter().map(|tree| (tree.file_id, tree)).collect()
}
