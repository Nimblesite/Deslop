import Std

/-! [LIVE-DELTA-HISTORY] Backing storage for historical reports.
The Rust baseline reserves one offset, length and digest per input row, plus
the concatenated ID bytes. Even a repeated ID can consume that reserved space.
The theorem counts these bytes, excluding map nodes, allocator slack and scratch
space. The allocator test in memory_live/pass_peak.rs measures the real service.
-/
namespace DeslopProofs

/-- The byte length of the ID and the wire payload of one cluster or literal. -/
abbrev HistoryRow := Nat × Nat

/-- Bytes reserved by both digest tables, with cluster and literal rows concatenated. -/
def baselineBytes (stride : Nat) (rows : List HistoryRow) : Nat :=
  (rows.map Prod.fst).sum + rows.length * stride

/-- Changing payload sizes independently, even on every row, cannot increase
the storage cost of a compact historical baseline. -/
theorem history_payload_independent (stride : Nat) (rows : List HistoryRow)
    (resize : HistoryRow → Nat) :
    baselineBytes stride (rows.map fun row => (row.1, resize row)) =
      baselineBytes stride rows := by
  simp [baselineBytes, List.map_map, Function.comp_def]

/-- The aggregate cost of any selected generations, newest first. -/
def historyBytes (stride : Nat) (history : List (List HistoryRow)) : Nat :=
  (history.map (baselineBytes stride)).sum

/-- For any edit count and any window, retained row storage is bounded by the
window times the maximum ID bytes plus entry storage per generation. -/
theorem history_reserved_bytes_bounded (stride window maxIds maxRows : Nat)
    (history : List (List HistoryRow))
    (ids : ∀ rows ∈ history.take window, (rows.map Prod.fst).sum ≤ maxIds)
    (counts : ∀ rows ∈ history.take window, rows.length ≤ maxRows) :
    historyBytes stride (history.take window) ≤ window * (maxIds + maxRows * stride) := by
  have bound (xs : List (List HistoryRow))
      (h : ∀ rows ∈ xs, baselineBytes stride rows ≤ maxIds + maxRows * stride) :
      historyBytes stride xs ≤ xs.length * (maxIds + maxRows * stride) := by
    induction xs with
    | nil => simp [historyBytes]
    | cons row rest ih =>
      have first := h row (by simp)
      have tail := ih (fun r hr => h r (List.mem_cons_of_mem _ hr))
      simpa [historyBytes, Nat.succ_mul, Nat.add_comm] using Nat.add_le_add first tail
  apply Nat.le_trans (bound _ ?_)
  · exact Nat.mul_le_mul_right _ (List.length_take_le _ _)
  · intro rows hr
    exact Nat.add_le_add (ids rows hr) (Nat.mul_le_mul_right _ (counts rows hr))

end DeslopProofs
