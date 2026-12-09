import LiveInvariants

namespace DeslopProofs

/-- [LSP-TRANSPORT-DISPATCH] A worker already holds the first edit. Even if
the producer refills the queue, taking at most capacity minus one follow-ups
makes progress, bounds this dispatch, and leaves every later edit in order.
For arbitrary edit semantics, applying the two portions produces exactly the
same document as applying the unbroken sequence. -/
theorem dispatch_bounded_ordered {Edit State : Type} (capacity : Nat)
    (positive : 0 < capacity) (first : Edit) (queued : List Edit)
    (applyEdit : State → Edit → State) (initial : State) :
    let batch := first :: queued.take (capacity - 1)
    let later := queued.drop (capacity - 1)
    0 < batch.length ∧ batch.length ≤ capacity ∧
    batch ++ later = first :: queued ∧
    later.foldl applyEdit (batch.foldl applyEdit initial) =
      (first :: queued).foldl applyEdit initial := by
  dsimp only
  have bound := List.length_take_le (capacity - 1) queued
  constructor
  · simp
  constructor
  · simp only [List.length_cons]
    omega
  constructor
  · simp
  · rw [← List.foldl_append]
    simp

/-- [LSP-TRANSPORT-DISPATCH] Across any number of dispatches for one document,
coalescing each batch independently preserves the final state of the original
FIFO edit stream, for every partition and every initial document. -/
theorem dispatch_batches_preserve_document {Doc : Type} (initial : Doc)
    (batches : List (List (DocEdit Doc))) :
    batches.foldl (fun doc edits => applyDocEdits doc (activeEditSuffix edits)) initial =
      applyDocEdits initial batches.flatten := by
  induction batches generalizing initial with
  | nil => rfl
  | cons edits rest ih =>
    simp only [List.foldl_cons, List.flatten_cons]
    rw [ih, active_edit_suffix_preserves_state]
    simp [applyDocEdits, List.foldl_append]

end DeslopProofs
