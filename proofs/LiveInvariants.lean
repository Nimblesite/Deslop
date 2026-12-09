import Std

/-!
[LSP-TRANSPORT-DISPATCH] [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] [LIVE-DELTA-HISTORY] [LIVE-WATCHER]

Unbounded symbolic proofs for live-analysis memory, CPU, coalescing, incremental
pair-carry, band re-starring, compact delta baselines, and debounce bounds.
These complement the bit-accurate Rust Kani proofs in `deslop-index`.
-/
namespace DeslopProofs

/-- One editor edit event on a document of type `α`: either a whole-document
replacement or an incremental patch. -/
inductive DocEdit (α : Type) where
  | fullReplace (doc : α)
  | patch (fn : α → α)

/-- Whether an edit replaces the entire document buffer. -/
def DocEdit.isFull {α : Type} : DocEdit α → Bool
  | .fullReplace _ => true
  | .patch _ => false

/-- Applies one edit to `state`. -/
def applyDocEdit {α : Type} (state : α) : DocEdit α → α
  | .fullReplace doc => doc
  | .patch fn => fn state

/-- Applies a sequence of edits in FIFO order. -/
def applyDocEdits {α : Type} (state : α) (edits : List (DocEdit α)) : α :=
  edits.foldl applyDocEdit state

/-- One streaming fold step for minimal edit coalescing: a full replacement
discards all superseded earlier edits, while an incremental patch appends. -/
def coalesceStep {α : Type} (acc : List (DocEdit α)) : DocEdit α → List (DocEdit α)
  | .fullReplace doc => [.fullReplace doc]
  | .patch fn => acc ++ [.patch fn]

/-- Minimal suffix of `edits` starting at the last whole-document replacement
(or the entire sequence when no edit is a full replacement). -/
def activeEditSuffix {α : Type} (edits : List (DocEdit α)) : List (DocEdit α) :=
  edits.foldl coalesceStep []

private theorem applyDocEdits_fold_coalesceStep {α : Type} (init : α)
    (edits acc : List (DocEdit α)) :
    applyDocEdits init (edits.foldl coalesceStep acc) =
      applyDocEdits (applyDocEdits init acc) edits := by
  induction edits generalizing acc with
  | nil => rfl
  | cons edit rest ih =>
    cases edit with
    | fullReplace doc =>
      simpa [applyDocEdits, applyDocEdit, coalesceStep] using ih [.fullReplace doc]
    | patch fn =>
      have hStep := ih (acc ++ [.patch fn])
      simpa [applyDocEdits, applyDocEdit, coalesceStep, List.foldl_append] using hStep

/-- [LSP-TRANSPORT-DISPATCH] Coalescing any arbitrary-length burst of full and
incremental edits to its active suffix produces the exact same final document
state as applying every edit individually. -/
theorem active_edit_suffix_preserves_state {α : Type} (init : α)
    (edits : List (DocEdit α)) :
    applyDocEdits init (activeEditSuffix edits) = applyDocEdits init edits := by
  simpa [activeEditSuffix, applyDocEdits] using applyDocEdits_fold_coalesceStep init edits []

private theorem coalesceStep_full_count_le_one {α : Type} (edits acc : List (DocEdit α))
    (hAcc : (acc.filter DocEdit.isFull).length ≤ 1) :
    ((edits.foldl coalesceStep acc).filter DocEdit.isFull).length ≤ 1 := by
  induction edits generalizing acc with
  | nil => exact hAcc
  | cons edit rest ih =>
    cases edit with
    | fullReplace doc =>
      simp only [List.foldl_cons, coalesceStep]
      apply ih [.fullReplace doc]
      simp [DocEdit.isFull]
    | patch fn =>
      simp only [List.foldl_cons, coalesceStep]
      exact ih (acc ++ [.patch fn]) (by simpa [DocEdit.isFull, List.filter_append] using hAcc)

/-- [LSP-TRANSPORT-DISPATCH] Coalesced edits never retain more than one
whole-document copy in memory, regardless of burst length. -/
theorem active_edit_suffix_at_most_one_full_replace {α : Type} (edits : List (DocEdit α)) :
    ((activeEditSuffix edits).filter DocEdit.isFull).length ≤ 1 := by
  apply coalesceStep_full_count_le_one edits []
  simp

private theorem coalesceStep_length_le {α : Type} (edits acc : List (DocEdit α)) :
    (edits.foldl coalesceStep acc).length ≤ acc.length + edits.length := by
  induction edits generalizing acc with
  | nil => simp
  | cons edit rest ih =>
    cases edit with
    | fullReplace doc =>
      simp only [List.foldl_cons, coalesceStep]
      have h := ih [.fullReplace doc]
      simp only [List.length_cons, List.length_nil] at h ⊢
      omega
    | patch fn =>
      simp only [List.foldl_cons, coalesceStep]
      have h := ih (acc ++ [.patch fn])
      simp only [List.length_append, List.length_cons, List.length_nil] at h ⊢
      omega

/-- [LSP-TRANSPORT-DISPATCH] Coalescing never increases the edit list length. -/
theorem active_edit_suffix_length_le {α : Type} (edits : List (DocEdit α)) :
    (activeEditSuffix edits).length ≤ edits.length := by
  simpa [activeEditSuffix] using coalesceStep_length_le edits []

/-- [LSP-TRANSPORT-DISPATCH] Draining at most `cap` queued items respects the
queue bound while preserving exact FIFO order with zero dropped items. -/
theorem bounded_drain_respects_capacity {α : Type} (cap : Nat) (queued : List α) :
    (queued.take cap).length ≤ cap ∧ queued.take cap ++ queued.drop cap = queued := by
  constructor
  · simp [List.length_take, Nat.min_le_left]
  · exact List.take_append_drop cap queued

/-- Incremental pair carry: keeps only pairs whose endpoints both remap into the
next generation's live layout (`PairLedger::carry`). -/
def carryPairs (remap : Nat → Option Nat) (pairs : List (Nat × Nat)) : List (Nat × Nat) :=
  pairs.filterMap fun pair =>
    match remap pair.1, remap pair.2 with
    | some left', some right' => some (left', right')
    | _, _ => none

/-- [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] If `remap` only produces live record
indices (dropping every touched or departed file), every carried pair has both
endpoints strictly live — zero departed-file records can leak across edits. -/
theorem carry_pairs_endpoints_live (remap : Nat → Option Nat) (live : Nat → Prop)
    (hRemap : ∀ old newId, remap old = some newId → live newId)
    (pairs : List (Nat × Nat)) (a' b' : Nat)
    (hMem : (a', b') ∈ carryPairs remap pairs) :
    live a' ∧ live b' := by
  rw [carryPairs, List.mem_filterMap] at hMem
  rcases hMem with ⟨⟨a, b⟩, _, hMap⟩
  cases hA : remap a with
  | none => simp [hA] at hMap
  | some ra =>
    cases hB : remap b with
    | none => simp [hA, hB] at hMap
    | some rb =>
      simp [hA, hB] at hMap
      rcases hMap with ⟨rfl, rfl⟩
      exact ⟨hRemap a ra hA, hRemap b rb hB⟩

/-- [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] Carrying pairs across edits never
grows pair count cumulatively. -/
theorem carry_pairs_length_le (remap : Nat → Option Nat) (pairs : List (Nat × Nat)) :
    (carryPairs remap pairs).length ≤ pairs.length := by
  exact List.length_filterMap_le _ _

/-- Full clear-unchanged-then-set-star band update for an arbitrary bucket
`centre :: tail`. -/
def fullRestarEdge (prior : Nat → Nat → Bool) (centre : Nat) (tail : List Nat)
    (isChanged : Nat → Bool) (admit : Nat → Nat → Bool) (a b : Nat) : Bool :=
  let cleared :=
    if a == centre && (b ∈ tail) && !isChanged b then false else prior a b
  if a == centre && (b ∈ tail) then cleared || admit centre b else cleared

/-- Fast unchanged-centre band update: keeps existing unchanged star edges and
sets only `(centre, c)` for changed members `c ∈ tail`. -/
def fastRestarEdge (prior : Nat → Nat → Bool) (centre : Nat) (tail : List Nat)
    (isChanged : Nat → Bool) (admit : Nat → Nat → Bool) (a b : Nat) : Bool :=
  if a == centre && (b ∈ tail) && isChanged b then
    prior a b || admit centre b
  else
    prior a b

/-- [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] For any arbitrarily large band bucket
`centre :: tail`, when prior unchanged star edges already agree with `admit` and
prior changed endpoints were cleared by `PairLedger::carry`, the unchanged-centre
fast path produces the exact same edge relation as full clear-and-set. -/
theorem unchanged_centre_star_equals_full_restar
    (prior : Nat → Nat → Bool) (centre : Nat) (tail : List Nat)
    (isChanged : Nat → Bool) (admit : Nat → Nat → Bool)
    (hPriorUnchanged : ∀ x ∈ tail, isChanged x = false → prior centre x = admit centre x)
    (hChangedCleared : ∀ x ∈ tail, isChanged x = true → prior centre x = false)
    (a b : Nat) :
    fastRestarEdge prior centre tail isChanged admit a b =
      fullRestarEdge prior centre tail isChanged admit a b := by
  unfold fastRestarEdge fullRestarEdge
  by_cases hEq : a = centre
  · subst hEq
    by_cases hIn : b ∈ tail
    · cases hCh : isChanged b with
      | true =>
        have hZero := hChangedCleared b hIn hCh
        simp [hIn, hZero]
      | false =>
        have hSame := hPriorUnchanged b hIn hCh
        simp [hIn, hSame]
    · simp [hIn]
  · simp [hEq]

/-- Four-way delta classification for one cluster or literal key. -/
inductive EntryDiff where
  | added
  | removed
  | changed
  | unchanged
  deriving DecidableEq

/-- Compares an optional previous entry with an optional current entry. -/
def classifyEntry {α : Type} [DecidableEq α] (oldVal newVal : Option α) : EntryDiff :=
  match oldVal, newVal with
  | none, none => .unchanged
  | none, some _ => .added
  | some _, none => .removed
  | some a, some b => if a = b then .unchanged else .changed

/-- [LIVE-DELTA-HISTORY] Comparing compact digests classifies every entry as
added, removed, changed, or unchanged identically to retaining and comparing
full report payloads, for any collision-free digest function. -/
theorem baseline_diff_matches_full_report {Payload Digest : Type}
    [DecidableEq Payload] [DecidableEq Digest]
    (digest : Payload → Digest)
    (hInj : ∀ x y, digest x = digest y → x = y)
    (oldVal newVal : Option Payload) :
    classifyEntry (oldVal.map digest) (newVal.map digest) = classifyEntry oldVal newVal := by
  cases oldVal <;> cases newVal <;> simp [classifyEntry]
  case some.some a b =>
    by_cases h : a = b
    · subst h; simp
    · have hne : digest a ≠ digest b := fun heq => h (hInj a b heq)
      simp [h, hne]

/-- Mirrors `Debouncer::ready_to_flush` quiet-window OR cap-window predicate. -/
def debounceReady (first last now quiet cap : Nat) : Bool :=
  decide (now - last ≥ quiet) || decide (now - first ≥ cap)

/-- [LIVE-WATCHER] Once `cap` milliseconds have elapsed since the first pending
event, `Debouncer::ready_to_flush` is guaranteed `true` regardless of continuous
events advancing `last` — starvation is impossible. -/
theorem debounce_cap_prevents_starvation (first last now quiet cap : Nat)
    (hCap : first + cap ≤ now) :
    debounceReady first last now quiet cap = true := by
  simp only [debounceReady, Bool.or_eq_true, decide_eq_true_eq]
  right
  omega

/-- [LIVE-WATCHER] Once `quiet` milliseconds have elapsed since the last event,
`Debouncer::ready_to_flush` fires without waiting for the cap window. -/
theorem debounce_quiet_fires_when_idle (first last now quiet cap : Nat)
    (hQuiet : last + quiet ≤ now) :
    debounceReady first last now quiet cap = true := by
  simp only [debounceReady, Bool.or_eq_true, decide_eq_true_eq]
  left
  omega

end DeslopProofs
