import RecoveryIndex

/-!
Axiom audit for `RecoveryIndex.lean`: prints the exact axioms used by every
ratcheted theorem so `scripts/repository/formal-verification-ratchet.mjs` fails
if any theorem depends on `sorryAx` or any non-core axiom.
-/

#print axioms DeslopProofs.countP_le_length
#print axioms DeslopProofs.countP_append
#print axioms DeslopProofs.exists_of_countP_pos
#print axioms DeslopProofs.pigeonhole_prefix
#print axioms DeslopProofs.nodup_length_le_of_subset
#print axioms DeslopProofs.prefix_filter_ordered_asym
#print axioms DeslopProofs.prefix_filter_ordered
#print axioms DeslopProofs.mostly_shared_min_common
#print axioms DeslopProofs.jaccard_implies_min_overlap
#print axioms DeslopProofs.anchor_weight_bound
#print axioms DeslopProofs.consistent_rename_half_identity
#print axioms DeslopProofs.consistent_rename_has_varying_match
#print axioms DeslopProofs.union_find_connectivity_exact
#print axioms DeslopProofs.reach_trans
#print axioms DeslopProofs.reach_symm
#print axioms DeslopProofs.posting_tail_shortcut_sound
#print axioms DeslopProofs.varying_non_doc_pigeonhole
#print axioms DeslopProofs.rename_anchors_varying_pigeonhole
#print axioms DeslopProofs.transformation_sibling_len_diff
#print axioms DeslopProofs.transformation_sibling_nonempty_affix
