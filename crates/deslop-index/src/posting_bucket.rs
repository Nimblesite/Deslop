//! Sound inverted-index posting bucket with a `uniform_root` shortcut
//! ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT],
//! [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).
//!
//! Whenever every member already stored in the bucket belongs to the same
//! [`DisjointSets`] component `r`, any later query that has already joined
//! `dsu.find(r)` can skip the entire bucket in `O(1)` without missing any
//! unconnected component. If members of a split bucket later merge into one
//! component, [`PostingBucket::recheck_uniform_root`] restores the shortcut.

use crate::{inline_vec::InlineVec, DisjointSets};

/// Maximum bucket members kept inline on the stack before spilling to a `Vec`.
const INLINE_MEMBERS: usize = 4;

/// One posting bucket tracking an optional uniform [`DisjointSets`] root.
#[derive(Debug, Clone)]
pub struct PostingBucket {
    /// Earlier member indices stored under this key.
    members: InlineVec<usize, INLINE_MEMBERS>,
    /// When `Some(rep)`, every `member` in `members` currently satisfies
    /// `dsu.find(member) == dsu.find(rep)`.
    uniform_root: Option<usize>,
}

impl Default for PostingBucket {
    fn default() -> Self {
        Self::new()
    }
}

impl PostingBucket {
    /// Creates an empty posting bucket.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            members: InlineVec::from_array([0_usize; INLINE_MEMBERS], 0),
            uniform_root: None,
        }
    }

    /// Members currently stored in this bucket.
    #[must_use]
    pub fn members(&self) -> &[usize] {
        self.members.as_slice()
    }

    /// Returns the single representative root when every member in this bucket
    /// is guaranteed to share that component in `dsu`.
    pub fn uniform_root(&self, dsu: &mut DisjointSets) -> Option<usize> {
        self.uniform_root.map(|rep| dsu.find(rep))
    }

    /// Appends `member` to the bucket while preserving the `uniform_root`
    /// invariant against `dsu`.
    pub fn push(&mut self, member: usize, dsu: &mut DisjointSets) {
        if self.members.is_empty() {
            self.uniform_root = Some(dsu.find(member));
        } else if let Some(rep) = self.uniform_root {
            let member_root = dsu.find(member);
            self.uniform_root = (dsu.find(rep) == member_root).then_some(member_root);
        }
        self.members.push(member);
    }

    /// Restores `uniform_root` when a previously split bucket's members have
    /// since merged into one component in `dsu`.
    pub fn recheck_uniform_root(&mut self, dsu: &mut DisjointSets) -> Option<usize> {
        if let Some(root) = self.uniform_root(dsu) {
            return Some(root);
        }
        let (&first, rest) = self.members.as_slice().split_first()?;
        let root = dsu.find(first);
        if rest.iter().all(|&member| dsu.find(member) == root) {
            self.uniform_root = Some(root);
            return Some(root);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::PostingBucket;
    use crate::DisjointSets;

    #[test]
    fn uniform_root_survives_connected_pushes_clears_on_split_and_recovers_on_merge() {
        let mut dsu = DisjointSets::new(4);
        let mut bucket = PostingBucket::new();
        bucket.push(0, &mut dsu);
        assert_eq!(bucket.uniform_root(&mut dsu), Some(0));

        let _merged = dsu.union(0, 1);
        bucket.push(1, &mut dsu);
        assert_eq!(bucket.uniform_root(&mut dsu), Some(dsu.find(0)));

        bucket.push(2, &mut dsu);
        assert_eq!(bucket.uniform_root(&mut dsu), None);
        assert_eq!(bucket.recheck_uniform_root(&mut dsu), None);

        let _late_merge = dsu.union(1, 2);
        assert_eq!(bucket.recheck_uniform_root(&mut dsu), Some(dsu.find(0)));
        assert_eq!(bucket.uniform_root(&mut dsu), Some(dsu.find(0)));
        assert_eq!(bucket.members(), &[0, 1, 2]);
    }

    #[test]
    fn heap_spill_preserves_members_and_uniform_root() {
        let mut dsu = DisjointSets::new(20);
        let mut bucket = PostingBucket::new();
        for member in 0..20 {
            if member > 0 {
                let _merged = dsu.union(0, member);
            }
            bucket.push(member, &mut dsu);
        }
        assert_eq!(bucket.members().len(), 20);
        assert_eq!(bucket.uniform_root(&mut dsu), Some(dsu.find(0)));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::PostingBucket;
    use crate::DisjointSets;

    /// Executes one symbolic `push | union | recheck` step on `(dsu, bucket)`.
    fn posting_step(dsu: &mut DisjointSets, bucket: &mut PostingBucket) {
        let op: u8 = kani::any();
        kani::assume(op < 3);
        match op {
            0 => {
                let member: usize = kani::any();
                kani::assume(member < 4);
                bucket.push(member, dsu);
            }
            1 => {
                let left: usize = kani::any();
                let right: usize = kani::any();
                kani::assume(left < 4 && right < 4);
                let _merged = dsu.union(left, right);
            }
            _ => {
                let _rechecked = bucket.recheck_uniform_root(dsu);
            }
        }
    }

    /// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
    /// Over 4 arbitrary interleaved `push | union | recheck` steps, whenever
    /// `PostingBucket::uniform_root` returns `Some(root)`, every member in the
    /// bucket shares `root` in `dsu` — covering `restore -> push -> union`.
    #[kani::proof]
    #[kani::unwind(4)]
    fn posting_tail_shortcut_is_sound() {
        let mut dsu = DisjointSets::new(4);
        let mut bucket = PostingBucket::new();
        posting_step(&mut dsu, &mut bucket);
        posting_step(&mut dsu, &mut bucket);
        posting_step(&mut dsu, &mut bucket);
        posting_step(&mut dsu, &mut bucket);

        if let Some(root) = bucket.uniform_root(&mut dsu) {
            if !bucket.members().is_empty() {
                let idx: usize = kani::any();
                kani::assume(idx < bucket.members().len());
                assert_eq!(dsu.find(bucket.members()[idx]), root);
            }
        }
    }
}
