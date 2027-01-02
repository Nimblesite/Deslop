/-!
Formal proofs of the mathematical foundations behind Deslop's sub-quadratic
exact indexing passes:
- `[CLONE-NOISE-DATA-ROWS-COPY-SPLIT]` (edited-copy prefix filter)
- `[FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]` (copy-recovery index)

Zero `sorry`, zero extra axioms beyond Lean 4's core library (`Init`).
-/

namespace DeslopProofs

/-- Helper: count of elements in `xs` satisfying `p` is bounded by `xs.length`. -/
theorem countP_le_length {α : Type} (p : α → Bool) :
    ∀ xs : List α, xs.countP p ≤ xs.length
  | [] => Nat.le_refl 0
  | x :: xs => by
    simp only [List.countP_cons, List.length_cons]
    cases p x
    · exact Nat.le_trans (countP_le_length p xs) (Nat.le_succ _)
    · exact Nat.succ_le_succ (countP_le_length p xs)

/-- Helper: `countP` distributes over `List.append`. -/
theorem countP_append {α : Type} (p : α → Bool) (xs ys : List α) :
    (xs ++ ys).countP p = xs.countP p + ys.countP p := by
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.cons_append, List.countP_cons, ih]
    cases p x <;> omega

/-- Helper: if `xs.countP p ≥ 1`, there exists an element `x ∈ xs` with `p x = true`. -/
theorem exists_of_countP_pos {α : Type} (p : α → Bool) :
    ∀ xs : List α, 1 ≤ xs.countP p → ∃ x ∈ xs, p x = true
  | [], h => by simp at h
  | x :: xs, h => by
    simp only [List.countP_cons] at h
    cases hpx : p x
    · rw [hpx] at h
      have hrest : 1 ≤ xs.countP p := by simpa using h
      obtain ⟨y, hy, hpy⟩ := exists_of_countP_pos p xs hrest
      exact ⟨y, List.mem_cons_of_mem x hy, hpy⟩
    · exact ⟨x, List.mem_cons_self, hpx⟩

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Prefix pigeonhole lemma: if at least `k > 0` elements of `xs` satisfy `p`,
then at least one element of `xs.take (xs.length - k + 1)` satisfies `p`. -/
theorem pigeonhole_prefix {α : Type} (p : α → Bool) (xs : List α) (k : Nat)
    (hk : 0 < k) (hcount : k ≤ xs.countP p) :
    ∃ x ∈ xs.take (xs.length - k + 1), p x = true := by
  have hle : xs.countP p ≤ xs.length := countP_le_length p xs
  have hsplit : xs = xs.take (xs.length - k + 1) ++ xs.drop (xs.length - k + 1) :=
    (List.take_append_drop (xs.length - k + 1) xs).symm
  have hsum : xs.countP p =
      (xs.take (xs.length - k + 1)).countP p + (xs.drop (xs.length - k + 1)).countP p := by
    conv => lhs; rw [hsplit]
    exact countP_append p _ _
  have hdrop_len : (xs.drop (xs.length - k + 1)).length = xs.length - (xs.length - k + 1) :=
    List.length_drop
  have hdrop_le : (xs.drop (xs.length - k + 1)).countP p ≤ xs.length - (xs.length - k + 1) := by
    rw [← hdrop_len]
    exact countP_le_length p _
  have htake_pos : 1 ≤ (xs.take (xs.length - k + 1)).countP p := by omega
  exact exists_of_countP_pos p _ htake_pos

/-- Helper: cardinality bound for a `Nodup` sublist of `l2` using decidable equality. -/
theorem nodup_length_le_of_subset {α : Type} [DecidableEq α] :
    ∀ (l1 l2 : List α), l1.Nodup → (∀ z ∈ l1, z ∈ l2) → l1.length ≤ l2.length
  | [], _, _, _ => Nat.zero_le _
  | z :: zs, l2, hnd, hsub => by
    have ⟨hz_not_in, hzs_nd⟩ := List.nodup_cons.mp hnd
    have hz_in : z ∈ l2 := hsub z List.mem_cons_self
    have hzs_sub : ∀ w ∈ zs, w ∈ l2.erase z := by
      intro w hw
      have hw_in : w ∈ l2 := hsub w (List.mem_cons_of_mem z hw)
      have hne : w ≠ z := fun h => hz_not_in (h ▸ hw)
      exact (List.mem_erase_of_ne hne).mpr hw_in
    have ih := nodup_length_le_of_subset zs (l2.erase z) hzs_nd hzs_sub
    have herase : (l2.erase z).length = l2.length - 1 := List.length_erase_of_mem hz_in
    have hpos : 0 < l2.length := List.length_pos_of_mem hz_in
    simp only [List.length_cons]
    omega

/-- [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Asymmetric ordered prefix-filter theorem: if `a` and `b` are strictly ordered by
a common strict order `lt`, and `common` is a strictly-ordered list of elements
appearing in both `a` and `b` with `ka ≤ common.length` and `kb ≤ common.length`
(`0 < ka`, `0 < kb`), then the first element of `common` lies in BOTH
`a.take (a.length - ka + 1)` AND `b.take (b.length - kb + 1)`. -/
theorem prefix_filter_ordered_asym {α : Type} [DecidableEq α]
    (lt : α → α → Prop)
    (irrefl : ∀ x, ¬ lt x x)
    (trans : ∀ x y z, lt x y → lt y z → lt x z)
    (a b common : List α)
    (ha : a.Pairwise lt) (hb : b.Pairwise lt)
    (hcommon : common.Pairwise lt)
    (hsub_a : ∀ x ∈ common, x ∈ a)
    (hsub_b : ∀ x ∈ common, x ∈ b)
    (ka kb : Nat) (hka : 0 < ka) (hkb : 0 < kb)
    (hlena : ka ≤ common.length) (hlenb : kb ≤ common.length) :
    ∃ x, x ∈ a.take (a.length - ka + 1) ∧ x ∈ b.take (b.length - kb + 1) := by
  cases common with
  | nil => simp at hlena; omega
  | cons x rest =>
    have ⟨hx_lt, hrest_pw⟩ := List.pairwise_cons.mp hcommon
    have hrest_nodup : rest.Nodup :=
      hrest_pw.imp (fun {u v} (hlt : lt u v) (heq : u = v) => irrefl u (heq ▸ hlt))
    have hx_a : x ∈ a := hsub_a x List.mem_cons_self
    have hx_b : x ∈ b := hsub_b x List.mem_cons_self
    have hrest_a : ∀ y ∈ rest, y ∈ a ∧ lt x y := fun y hy =>
      ⟨hsub_a y (List.mem_cons_of_mem x hy), hx_lt y hy⟩
    have hrest_b : ∀ y ∈ rest, y ∈ b ∧ lt x y := fun y hy =>
      ⟨hsub_b y (List.mem_cons_of_mem x hy), hx_lt y hy⟩
    have hmem_take : ∀ (xs : List α) (k : Nat), 0 < k → k ≤ (x :: rest).length →
        xs.Pairwise lt → x ∈ xs →
        (∀ y ∈ rest, y ∈ xs ∧ lt x y) → x ∈ xs.take (xs.length - k + 1) := by
      intro xs k hk hlen hxs hx_xs hrest_xs
      have h1 : x ∈ xs.take (xs.length - rest.length) := by
        induction xs with
        | nil => cases hx_xs
        | cons u us ih =>
          have ⟨hu_lt, hus_pw⟩ := List.pairwise_cons.mp hxs
          cases hx_xs with
          | head =>
            have hsub_us : ∀ y ∈ rest, y ∈ us := by
              intro y hy
              have ⟨hmem, hlt⟩ := hrest_xs y hy
              cases hmem with
              | head => exact False.elim (irrefl x hlt)
              | tail _ hmu => exact hmu
            have hle_us : rest.length ≤ us.length :=
              nodup_length_le_of_subset rest us hrest_nodup hsub_us
            have heq : (x :: us).length - rest.length = (us.length - rest.length) + 1 := by
              simp only [List.length_cons]; omega
            rw [heq]
            exact List.mem_cons_self
          | tail _ hx_us =>
            have hrest_us : ∀ y ∈ rest, y ∈ us ∧ lt x y := by
              intro y hy
              have ⟨hmem, hlt⟩ := hrest_xs y hy
              cases hmem with
              | head => exact False.elim (irrefl u (trans u x u (hu_lt x hx_us) hlt))
              | tail _ hmu => exact ⟨hmu, hlt⟩
            have hrec := ih hus_pw hx_us hrest_us
            have hpos : 0 < us.length - rest.length := by
              cases h : us.length - rest.length with
              | zero => rw [h] at hrec; simp at hrec
              | succ _ => exact Nat.succ_pos _
            have heq : (u :: us).length - rest.length = (us.length - rest.length) + 1 := by
              simp only [List.length_cons]; omega
            rw [heq]
            exact List.mem_cons_of_mem u hrec
      have hle_take : xs.length - rest.length ≤ xs.length - k + 1 := by
        simp only [List.length_cons] at hlen
        omega
      have hmono : ∀ (l : List α) (m n : Nat), m ≤ n → x ∈ l.take m → x ∈ l.take n := by
        intro l
        induction l with
        | nil => intro _ _ _ h; simp at h
        | cons u us ih =>
          intro m n hmn hm
          cases m with
          | zero => simp at hm
          | succ m' =>
            cases n with
            | zero => omega
            | succ n' =>
              simp only [List.take] at hm ⊢
              cases hm with
              | head => exact List.mem_cons_self
              | tail _ htail => exact List.mem_cons_of_mem u (ih m' n' (by omega) htail)
      exact hmono xs _ _ hle_take h1
    exact ⟨x, hmem_take a ka hka hlena ha hx_a hrest_a, hmem_take b kb hkb hlenb hb hx_b hrest_b⟩

/-- Symmetric specialisation of `prefix_filter_ordered_asym` (`ka = kb = k`). -/
theorem prefix_filter_ordered {α : Type} [DecidableEq α]
    (lt : α → α → Prop)
    (irrefl : ∀ x, ¬ lt x x)
    (trans : ∀ x y z, lt x y → lt y z → lt x z)
    (a b common : List α)
    (ha : a.Pairwise lt) (hb : b.Pairwise lt)
    (hcommon : common.Pairwise lt)
    (hsub_a : ∀ x ∈ common, x ∈ a)
    (hsub_b : ∀ x ∈ common, x ∈ b)
    (k : Nat) (hk : 0 < k) (hlen : k ≤ common.length) :
    ∃ x, x ∈ a.take (a.length - k + 1) ∧ x ∈ b.take (b.length - k + 1) :=
  prefix_filter_ordered_asym lt irrefl trans a b common ha hb hcommon hsub_a hsub_b k k hk hk hlen hlen

/-- [CLONE-NOISE-DATA-ROWS-COPY-SPLIT]
Minimum shared strings for `mostly_shared`: when `smaller ≥ 4` and
`shared * 4 ≥ smaller * 3`, necessarily `shared ≥ 3`. -/
theorem mostly_shared_min_common (smaller shared : Nat)
    (hmin : 4 ≤ smaller) (hshare : smaller * 3 ≤ shared * 4) :
    3 ≤ shared := by
  omega

/-- [REVIEW-LEAN-COPY-SHARE] [CLONE-NOISE-DATA-ROWS-COPY-SPLIT]
The prefix the edited-copy index reads is long enough for every row length:
a row of at least 4 strings that shares three quarters of them with a partner
(`3 * n ≤ 4 * shared`) holds a shared string in its first `n - ⌈3n/4⌉ + 1`. -/
theorem copy_share_prefix_hit {α : Type} (shared : α → Bool) (row : List α)
    (hmin : 4 ≤ row.length) (hshare : row.length * 3 ≤ row.countP shared * 4) :
    ∃ x ∈ row.take (row.length - (row.length * 3 + 3) / 4 + 1), shared x = true := by
  have hfloor : (row.length * 3 + 3) / 4 ≤ row.countP shared := by omega
  have hpos : 0 < (row.length * 3 + 3) / 4 := by omega
  exact pigeonhole_prefix shared row _ hpos hfloor

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Jaccard overlap lower bound: if `q * shared ≥ p * union` with `union = na + nb - shared`,
`shared ≤ na`, `shared ≤ nb`, `0 < p ≤ q`, then `(q * shared) ≥ p * na` and `(q * shared) ≥ p * nb`
— in particular, `shared` meets the single-set prefix floor `(p * na + q - 1) / q` for both sets. -/
theorem jaccard_implies_min_overlap (na nb shared p q : Nat)
    (hsa : shared ≤ na) (hsb : shared ≤ nb)
    (hj : p * (na + nb - shared) ≤ q * shared) :
    p * na ≤ q * shared ∧ p * nb ≤ q * shared := by
  constructor
  · have h1 : na ≤ na + nb - shared := by omega
    exact Nat.le_trans (Nat.mul_le_mul_left p h1) hj
  · have h2 : nb ≤ na + nb - shared := by omega
    exact Nat.le_trans (Nat.mul_le_mul_left p h2) hj

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Anchor-weight floor bound: in scaled integer arithmetic (`scale > 0`),
if `consistency * ew ≥ floor * scale * scale` where
`ew = if aw ≥ floor then scale else 0`, then `aw ≥ floor`. -/
theorem anchor_weight_bound (consistency aw floor scale : Nat)
    (hscale : 0 < scale) (hfloor : 0 < floor)
    (hprod : floor * scale * scale ≤ consistency * (if floor ≤ aw then scale else 0)) :
    floor ≤ aw := by
  by_cases h : floor ≤ aw
  · exact h
  · simp [h] at hprod
    have hpos : 0 < floor * scale * scale := Nat.mul_pos (Nat.mul_pos hfloor hscale) hscale
    omega

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Half-identity bound for consistent rename: across `const_ids + v_id` total
identifier slots where `identity = const_ids + matched_varying` and
`renamed = v_id - matched_varying`, the consistent-rename requirement
`identity ≥ renamed` implies `matched_varying ≥ (v_id - const_ids + 1) / 2`. -/
theorem consistent_rename_half_identity (v_id const_ids matched_varying : Nat)
    (hle : matched_varying ≤ v_id)
    (hmaj : v_id - matched_varying ≤ const_ids + matched_varying) :
    (v_id - const_ids + 1) / 2 ≤ matched_varying := by
  omega

/-- Corollary: whenever `v_id > const_ids`, a consistently renamed pair matches
at least one varying identifier position. -/
theorem consistent_rename_has_varying_match (v_id const_ids matched_varying : Nat)
    (hle : matched_varying ≤ v_id)
    (hmaj : v_id - matched_varying ≤ const_ids + matched_varying)
    (hgt : const_ids < v_id) :
    1 ≤ matched_varying := by
  omega

/-- Reflexive-transitive closure of a binary relation. -/
inductive Reach {α : Type} (R : α → α → Prop) : α → α → Prop where
  | refl (x : α) : Reach R x x
  | step {x y z : α} : R x y → Reach R y z → Reach R x z

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Union-find / indexed-walk connectivity equivalence: if `index_rel a b` holds
whenever `admits a b` AND `a, b` share a key, and `keys` is sound for `admits`
(`admits a b → ∃ k, k ∈ keys a ∧ k ∈ keys b`), then `Reach index_rel` is
logically identical to `Reach admits`. -/
theorem union_find_connectivity_exact {α κ : Type}
    (admits : α → α → Prop) (keys : α → List κ)
    (hsound : ∀ a b, admits a b → ∃ k, k ∈ keys a ∧ k ∈ keys b) :
    ∀ a b,
      Reach (fun x y => admits x y ∧ ∃ k, k ∈ keys x ∧ k ∈ keys y) a b ↔
      Reach admits a b := by
  intro a b
  constructor
  · intro h
    induction h with
    | refl x => exact Reach.refl x
    | step hxy _ ih => exact Reach.step hxy.1 ih
  · intro h
    induction h with
    | refl x => exact Reach.refl x
    | step hxy _ ih => exact Reach.step ⟨hxy, hsound _ _ hxy⟩ ih

/-- Transitivity of `Reach`. -/
theorem reach_trans {α : Type} {R : α → α → Prop} {a b c : α}
    (hab : Reach R a b) (hbc : Reach R b c) : Reach R a c := by
  induction hab with
  | refl _ => exact hbc
  | step hxy _ ih => exact Reach.step hxy (ih hbc)

/-- Symmetry of `Reach` for a symmetric relation. -/
theorem reach_symm {α : Type} {R : α → α → Prop}
    (hsym : ∀ a b, R a b → R b a) {a b : α} (hab : Reach R a b) : Reach R b a := by
  induction hab with
  | refl z => exact Reach.refl z
  | step hxy _ ih => exact reach_trans ih (Reach.step (hsym _ _ hxy) (Reach.refl _))

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Posting-bucket tail shortcut soundness: if every earlier member `u` of a bucket
that admits `x` also connects to the previous tail `t`, and `x` is already
connected to `t` in the union-find (`Reach R x t`), then `x` is already
connected to `u` (`Reach R x u`) without probing `u`. -/
theorem posting_tail_shortcut_sound {α : Type} (R : α → α → Prop)
    (hsym : ∀ a b, R a b → R b a)
    (x t u : α)
    (hxt : Reach R x t)
    (hut : Reach R u t) :
    Reach R x u :=
  reach_trans hxt (reach_symm hsym hut)

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Varying non-multiline pigeonhole: if `xs` has length `≥ d + 1` and at most `d`
elements fail predicate `agrees`, then at least one element of `xs.take (d + 1)`
satisfies `agrees`. -/
theorem varying_non_doc_pigeonhole {α : Type} (agrees : α → Bool) (xs : List α) (d : Nat)
    (hlen : d + 1 ≤ xs.length)
    (hdis : xs.countP (fun x => !agrees x) ≤ d) :
    ∃ x ∈ xs.take (d + 1), agrees x = true := by
  have hpart : ∀ ys : List α, ys.countP agrees + ys.countP (fun x => !agrees x) = ys.length := by
    intro ys
    induction ys with
    | nil => simp
    | cons y ys ih =>
      simp only [List.countP_cons, List.length_cons]
      cases agrees y <;> simp <;> omega
  have htake_len : (xs.take (d + 1)).length = d + 1 := by
    rw [List.length_take]
    omega
  have hsplit : xs = xs.take (d + 1) ++ xs.drop (d + 1) := (List.take_append_drop (d + 1) xs).symm
  have hdis_take : (xs.take (d + 1)).countP (fun x => !agrees x) ≤ d := by
    have hsum : xs.countP (fun x => !agrees x) =
        (xs.take (d + 1)).countP (fun x => !agrees x) +
        (xs.drop (d + 1)).countP (fun x => !agrees x) := by
      conv => lhs; rw [hsplit]
      exact countP_append _ _ _
    omega
  have htake_part := hpart (xs.take (d + 1))
  have hpos : 1 ≤ (xs.take (d + 1)).countP agrees := by omega
  exact exists_of_countP_pos agrees _ hpos

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Rename-anchor pigeonhole over varying positions: across `c + v` authored
positions where at most `c` constants contribute anchors and `A` total anchors
are required (`c < A ≤ c + v`), at least `A - c` varying positions must be
anchors, so `xs.take (c + v - A + 1)` contains a varying anchor. -/
theorem rename_anchors_varying_pigeonhole {α : Type} (is_anchor : α → Bool)
    (xs : List α) (c need : Nat)
    (hconst_lt : c < need)
    (hneed_le : need ≤ c + xs.length)
    (hanchors : need ≤ c + xs.countP is_anchor) :
    ∃ x ∈ xs.take (c + xs.length - need + 1), is_anchor x = true := by
  have hk_pos : 0 < need - c := by omega
  have hcount : need - c ≤ xs.countP is_anchor := by omega
  have hlen_eq : xs.length - (need - c) + 1 = c + xs.length - need + 1 := by omega
  rw [← hlen_eq]
  exact pigeonhole_prefix is_anchor xs (need - c) hk_pos hcount

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Transformation-sibling length invariant: when two substituted identifier pairs
`(a1, b1)` and `(a2, b2)` reduce to the same core `(cf, ct)` after stripping
their common prefixes and suffixes, `a1.length + b2.length = a2.length + b1.length`
(equivalently `|a1| - |a2| = |b1| - |b2|`). -/
theorem transformation_sibling_len_diff {α : Type}
    (p1 s1 p2 s2 cf ct a1 b1 a2 b2 : List α)
    (ha1 : a1 = p1 ++ cf ++ s1) (hb1 : b1 = p1 ++ ct ++ s1)
    (ha2 : a2 = p2 ++ cf ++ s2) (hb2 : b2 = p2 ++ ct ++ s2) :
    a1.length + b2.length = a2.length + b1.length := by
  subst ha1; subst hb1; subst ha2; subst hb2
  simp only [List.length_append]
  omega

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]
Transformation-sibling non-empty affix lemma: two distinct substituted pairs
`(a1, b1) ≠ (a2, b2)` sharing the same stripped core `(cf, ct)` cannot have all
four affixes empty, so at least one boundary byte (`first` or `last`) agrees
between `a1`/`b1` or `a2`/`b2`. -/
theorem transformation_sibling_nonempty_affix {α : Type}
    (p1 s1 p2 s2 cf ct a1 b1 a2 b2 : List α)
    (ha1 : a1 = p1 ++ cf ++ s1) (hb1 : b1 = p1 ++ ct ++ s1)
    (ha2 : a2 = p2 ++ cf ++ s2) (hb2 : b2 = p2 ++ ct ++ s2)
    (hdistinct : a1 ≠ a2 ∨ b1 ≠ b2) :
    p1 ≠ [] ∨ s1 ≠ [] ∨ p2 ≠ [] ∨ s2 ≠ [] := by
  cases p1 with
  | cons _ _ => exact Or.inl List.noConfusion
  | nil =>
    cases s1 with
    | cons _ _ => exact Or.inr (Or.inl List.noConfusion)
    | nil =>
      cases p2 with
      | cons _ _ => exact Or.inr (Or.inr (Or.inl List.noConfusion))
      | nil =>
        cases s2 with
        | cons _ _ => exact Or.inr (Or.inr (Or.inr List.noConfusion))
        | nil =>
          simp only [List.nil_append, List.append_nil] at ha1 hb1 ha2 hb2
          cases hdistinct with
          | inl hne => exact False.elim (hne (ha1.trans ha2.symm))
          | inr hne => exact False.elim (hne (hb1.trans hb2.symm))

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT] At any posting width
that can represent both class ranks, the split probes a shared anchor exactly
when the ranks differ. This includes zero bits and widths above a machine word. -/
theorem class_split_opposite_bit_iff (left right width : Nat)
    (leftFits : left < 2 ^ width) (rightFits : right < 2 ^ width) :
    (∃ bit < width, left.testBit bit ≠ right.testBit bit) ↔ left ≠ right := by
  constructor
  · rintro ⟨bit, _, differs⟩ rfl
    exact differs rfl
  · intro different
    apply Classical.byContradiction
    intro absent
    apply different
    apply Nat.eq_of_testBit_eq
    intro bit
    by_cases inside : bit < width
    · exact Classical.byContradiction (fun unequal => absent ⟨bit, inside, unequal⟩)
    · have limit : 2 ^ width ≤ 2 ^ bit := Nat.pow_le_pow_right (by decide) (by omega)
      rw [Nat.testBit_lt_two_pow (Nat.lt_of_lt_of_le leftFits limit),
          Nat.testBit_lt_two_pow (Nat.lt_of_lt_of_le rightFits limit)]

/-- [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-CLASS-SPLIT] The bit length of
the largest rank suffices for every rank, including a singleton class (zero
posting bits). This is the width computed by subtracting leading zeros. -/
theorem class_split_width_covers_rank (largest rank : Nat) (inRange : rank ≤ largest) :
    rank < 2 ^ (if largest = 0 then 0 else largest.log2 + 1) := by
  suffices bound : largest < 2 ^ (if largest = 0 then 0 else largest.log2 + 1) from
    Nat.lt_of_le_of_lt inRange bound
  clear inRange rank
  induction largest using Nat.strongRecOn with
  | ind n ih =>
    by_cases small : n < 2
    · have cases : n = 0 ∨ n = 1 := by omega
      rcases cases with rfl | rfl <;> decide
    · have halfPos : n / 2 ≠ 0 := by omega
      have smaller : n / 2 < n := by omega
      have bounded := ih (n / 2) smaller
      simp only [if_neg halfPos] at bounded
      have nonzero : n ≠ 0 := by omega
      rw [if_neg nonzero, Nat.log2_def n, if_pos (by omega), Nat.pow_succ]
      omega

end DeslopProofs
