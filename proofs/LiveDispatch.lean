import Std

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

end DeslopProofs
