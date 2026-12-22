//! Path-compressing union-find over `0..count`, shared by edited-copy
//! family splitting ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]) and copy recovery
//! ([FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]).

use crate::inline_vec::InlineVec;

/// Maximum nodes stored inline on the stack before spilling to a heap `Vec`.
const INLINE_PARENTS: usize = 4;
/// Pre-initialized identity parent links for `count <= INLINE_PARENTS` (zero loop).
const IDENTITY_PARENTS: [usize; INLINE_PARENTS] = [0, 1, 2, 3];

/// Disjoint sets over `0..count` with single-pass path halving and left-root union.
#[derive(Debug, Clone)]
pub struct DisjointSets {
    /// Parent of each node; a root is its own parent.
    parent: InlineVec<usize, INLINE_PARENTS>,
}

impl DisjointSets {
    /// Creates `count` singleton sets.
    #[must_use]
    pub fn new(count: usize) -> Self {
        if count <= INLINE_PARENTS {
            Self {
                parent: InlineVec::from_array(IDENTITY_PARENTS, count),
            }
        } else {
            Self::new_heap(count)
        }
    }

    /// Allocates heap parent vector for groups exceeding [`INLINE_PARENTS`].
    #[cfg(not(kani))]
    fn new_heap(count: usize) -> Self {
        Self {
            parent: InlineVec::from_vec((0..count).collect()),
        }
    }

    /// Under Kani, exceeding [`INLINE_PARENTS`] fails verification.
    #[cfg(kani)]
    fn new_heap(_count: usize) -> Self {
        Self {
            parent: InlineVec::overflow_in_kani(IDENTITY_PARENTS),
        }
    }

    /// Returns the representative root of `node`, compressing the path via
    /// single-pass path halving (preserving exact root identity).
    pub fn find(&mut self, node: usize) -> usize {
        let parents = self.parent.as_mut_slice();
        let mut current = node;
        while let Some(&parent) = parents.get(current).filter(|&&parent| parent != current) {
            if let Some(&grandparent) = parents.get(parent) {
                if grandparent != parent {
                    if let Some(slot) = parents.get_mut(current) {
                        *slot = grandparent;
                    }
                }
                current = grandparent;
            } else {
                current = parent;
            }
        }
        current
    }

    /// Merges the sets containing `left` and `right`; `left`'s root survives,
    /// which `settle_batch` relies on for component order
    /// ([FUSED-CANDIDATE-BUCKET-RECOVERY]). Returns `true` when they were
    /// previously distinct.
    pub fn union(&mut self, left: usize, right: usize) -> bool {
        let (left_root, right_root) = (self.find(left), self.find(right));
        if left_root == right_root {
            return false;
        }
        if let Some(parent) = self.parent.as_mut_slice().get_mut(right_root) {
            *parent = left_root;
        }
        true
    }

    /// Returns `true` when `left` and `right` currently share a representative.
    #[cfg(any(test, kani))]
    pub fn connected(&mut self, left: usize, right: usize) -> bool {
        self.find(left) == self.find(right)
    }
}

#[cfg(test)]
mod tests {
    use super::DisjointSets;

    #[test]
    fn union_connects_transitively_and_compresses_paths() {
        let mut dsu = DisjointSets::new(5);
        assert!(dsu.union(0, 1));
        assert!(dsu.union(1, 2));
        assert!(!dsu.union(0, 2));
        assert!(dsu.connected(0, 2));
        assert!(!dsu.connected(0, 3));
        assert!(dsu.union(3, 4));
        assert!(dsu.union(2, 4));
        for node in 0..5 {
            assert!(dsu.connected(0, node));
        }
    }

    /// [DECISION-INDEX-EXACT] Pins the 0.52.1 left-root rule: `union(left, right)`
    /// always makes `find(left)` the surviving representative.
    #[test]
    fn union_preserves_left_root_contract() {
        let mut dsu = DisjointSets::new(6);
        assert!(dsu.union(0, 5));
        assert_eq!(dsu.find(5), 0);
        assert!(dsu.union(3, 5));
        assert_eq!(dsu.find(0), 3);
        assert_eq!(dsu.find(5), 3);
    }

    #[test]
    fn heap_spill_union_connects_chains_and_preserves_disjoint_components() {
        let mut dsu = DisjointSets::new(64);
        for even in (0..62).step_by(2) {
            assert!(dsu.union(even, even + 2));
        }
        for odd in (1..63).step_by(2) {
            assert!(dsu.union(odd, odd + 2));
        }
        for even in (0..64).step_by(2) {
            assert!(dsu.connected(0, even));
        }
        for odd in (1..64).step_by(2) {
            assert!(dsu.connected(1, odd));
        }
        assert!(!dsu.connected(0, 1));
        assert!(!dsu.connected(62, 63));
        assert!(!dsu.connected(0, 63));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::DisjointSets;

    /// Exact reflexive-symmetric-transitive closure over 4 nodes for verifying
    /// `DisjointSets` neither under-connects nor over-connects.
    fn closure_4x4(edges: &[(usize, usize); 4], count: usize) -> [[bool; 4]; 4] {
        let mut reach = [
            [true, false, false, false],
            [false, true, false, false],
            [false, false, true, false],
            [false, false, false, true],
        ];
        macro_rules! add_edge {
            ($slot:expr) => {
                if $slot < count {
                    let (u, v) = edges[$slot];
                    reach[u][v] = true;
                    reach[v][u] = true;
                }
            };
        }
        add_edge!(0);
        add_edge!(1);
        add_edge!(2);
        add_edge!(3);
        macro_rules! step_k {
            ($k:expr) => {
                macro_rules! step_i {
                    ($i:expr) => {
                        if reach[$i][$k] {
                            reach[$i][0] |= reach[$k][0];
                            reach[$i][1] |= reach[$k][1];
                            reach[$i][2] |= reach[$k][2];
                            reach[$i][3] |= reach[$k][3];
                        }
                    };
                }
                step_i!(0);
                step_i!(1);
                step_i!(2);
                step_i!(3);
            };
        }
        step_k!(0);
        step_k!(1);
        step_k!(2);
        step_k!(3);
        reach
    }

    /// Applies one symbolic union on `dsu` when `slot < count`.
    fn apply_step(
        dsu: &mut DisjointSets,
        edges: &mut [(usize, usize); 4],
        slot: usize,
        count: usize,
    ) {
        if slot < count {
            let left: usize = kani::any();
            let right: usize = kani::any();
            kani::assume(left < 4 && right < 4);
            edges[slot] = (left, right);
            let _merged = dsu.union(left, right);
        }
    }

    /// After up to 4 arbitrary unions over 4 nodes, `DisjointSets::connected`
    /// matches the exact 4x4 reflexive-symmetric-transitive closure — proving
    /// neither missed merges nor over-merging.
    #[kani::proof]
    #[kani::unwind(3)]
    fn disjoint_sets_exact_equivalence_closure() {
        let mut dsu = DisjointSets::new(4);
        let mut edges = [(0_usize, 0_usize); 4];
        let count: usize = kani::any();
        kani::assume(count <= 4);
        apply_step(&mut dsu, &mut edges, 0, count);
        apply_step(&mut dsu, &mut edges, 1, count);
        apply_step(&mut dsu, &mut edges, 2, count);
        apply_step(&mut dsu, &mut edges, 3, count);
        let reach = closure_4x4(&edges, count);
        let left_q: usize = kani::any();
        let right_q: usize = kani::any();
        kani::assume(left_q < 4 && right_q < 4);
        assert_eq!(dsu.connected(left_q, right_q), reach[left_q][right_q]);
    }

    /// Merging any pair never disconnects a previously connected pair, and
    /// `union(a, b)` leaves `a`'s root as the representative.
    #[kani::proof]
    #[kani::unwind(3)]
    fn disjoint_sets_union_preserves_prior_connectivity() {
        let mut dsu = DisjointSets::new(4);
        let a: usize = kani::any();
        let b: usize = kani::any();
        let c: usize = kani::any();
        let d: usize = kani::any();
        kani::assume(a < 4 && b < 4 && c < 4 && d < 4);

        let _first = dsu.union(a, b);
        assert_eq!(dsu.find(b), a);
        assert!(dsu.connected(a, b));
        let left_root = dsu.find(c);
        let _second = dsu.union(c, d);
        assert_eq!(dsu.find(d), left_root);
        assert!(dsu.connected(a, b));
        assert!(dsu.connected(c, d));
    }
}
