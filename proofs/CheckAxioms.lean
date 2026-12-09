import RecoveryIndex
import LiveHistory
import LiveInvariants
import LiveDispatch

/-!
Axiom and statement audit for `RecoveryIndex.lean`: prints both the exact type
statement (`#check @DeslopProofs.<name>`) and the exact axioms used by every
ratcheted theorem so `scripts/repository/formal-verification-ratchet.mjs` fails
if any theorem statement weakens, depends on `sorryAx`, or uses a non-core axiom
([REVIEW-RATCHET-STATEMENT-PIN]).
-/

#check @DeslopProofs.countP_le_length
#print axioms DeslopProofs.countP_le_length
#check @DeslopProofs.countP_append
#print axioms DeslopProofs.countP_append
#check @DeslopProofs.exists_of_countP_pos
#print axioms DeslopProofs.exists_of_countP_pos
#check @DeslopProofs.pigeonhole_prefix
#print axioms DeslopProofs.pigeonhole_prefix
#check @DeslopProofs.nodup_length_le_of_subset
#print axioms DeslopProofs.nodup_length_le_of_subset
#check @DeslopProofs.prefix_filter_ordered_asym
#print axioms DeslopProofs.prefix_filter_ordered_asym
#check @DeslopProofs.prefix_filter_ordered
#print axioms DeslopProofs.prefix_filter_ordered
#check @DeslopProofs.mostly_shared_min_common
#print axioms DeslopProofs.mostly_shared_min_common
#check @DeslopProofs.copy_share_prefix_hit
#print axioms DeslopProofs.copy_share_prefix_hit
#check @DeslopProofs.jaccard_implies_min_overlap
#print axioms DeslopProofs.jaccard_implies_min_overlap
#check @DeslopProofs.anchor_weight_bound
#print axioms DeslopProofs.anchor_weight_bound
#check @DeslopProofs.consistent_rename_half_identity
#print axioms DeslopProofs.consistent_rename_half_identity
#check @DeslopProofs.consistent_rename_has_varying_match
#print axioms DeslopProofs.consistent_rename_has_varying_match
#check @DeslopProofs.union_find_connectivity_exact
#print axioms DeslopProofs.union_find_connectivity_exact
#check @DeslopProofs.reach_trans
#print axioms DeslopProofs.reach_trans
#check @DeslopProofs.reach_symm
#print axioms DeslopProofs.reach_symm
#check @DeslopProofs.posting_tail_shortcut_sound
#print axioms DeslopProofs.posting_tail_shortcut_sound
#check @DeslopProofs.varying_non_doc_pigeonhole
#print axioms DeslopProofs.varying_non_doc_pigeonhole
#check @DeslopProofs.rename_anchors_varying_pigeonhole
#print axioms DeslopProofs.rename_anchors_varying_pigeonhole
#check @DeslopProofs.transformation_sibling_len_diff
#print axioms DeslopProofs.transformation_sibling_len_diff
#check @DeslopProofs.transformation_sibling_nonempty_affix
#print axioms DeslopProofs.transformation_sibling_nonempty_affix
#check @DeslopProofs.class_split_opposite_bit_iff
#print axioms DeslopProofs.class_split_opposite_bit_iff
#check @DeslopProofs.class_split_width_covers_rank
#print axioms DeslopProofs.class_split_width_covers_rank
#check @DeslopProofs.history_payload_independent
#print axioms DeslopProofs.history_payload_independent
#check @DeslopProofs.history_reserved_bytes_bounded
#print axioms DeslopProofs.history_reserved_bytes_bounded
#check @DeslopProofs.active_edit_suffix_preserves_state
#print axioms DeslopProofs.active_edit_suffix_preserves_state
#check @DeslopProofs.active_edit_suffix_at_most_one_full_replace
#print axioms DeslopProofs.active_edit_suffix_at_most_one_full_replace
#check @DeslopProofs.active_edit_suffix_length_le
#print axioms DeslopProofs.active_edit_suffix_length_le
#check @DeslopProofs.bounded_drain_respects_capacity
#print axioms DeslopProofs.bounded_drain_respects_capacity
#check @DeslopProofs.carry_pairs_endpoints_live
#print axioms DeslopProofs.carry_pairs_endpoints_live
#check @DeslopProofs.carry_pairs_length_le
#print axioms DeslopProofs.carry_pairs_length_le
#check @DeslopProofs.unchanged_centre_star_equals_full_restar
#print axioms DeslopProofs.unchanged_centre_star_equals_full_restar
#check @DeslopProofs.baseline_diff_matches_full_report
#print axioms DeslopProofs.baseline_diff_matches_full_report
#check @DeslopProofs.debounce_cap_prevents_starvation
#print axioms DeslopProofs.debounce_cap_prevents_starvation
#check @DeslopProofs.debounce_quiet_fires_when_idle
#print axioms DeslopProofs.debounce_quiet_fires_when_idle
#check @DeslopProofs.dispatch_bounded_ordered
#print axioms DeslopProofs.dispatch_bounded_ordered
#check @DeslopProofs.dispatch_batches_preserve_document
#print axioms DeslopProofs.dispatch_batches_preserve_document
