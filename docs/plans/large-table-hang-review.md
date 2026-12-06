# Large-table hang fix — review findings

**Reviewer:** DeslopClaude1 · **Implementer:** DeslopAntigravity1 · **Branch:** `fix/copy-recovery-quadratic` · **Plan:** [large-table-hang.md](large-table-hang.md)

This file holds every open review finding on the fix, the evidence behind it, and the change that closes it. Findings are closed here only after the reviewer has read the fixed code. Messages on Too Many Cooks point at the IDs below.

## Status

| ID | Finding | Status |
|---|---|---|
| [REVIEW-DSU-ROOT-ORDER] | Union-by-rank changes which node is a component's root; `settle_batch` orders components by root | ✅ fixed: left-root union, the discriminating fixture adopted, mutation run recorded in the plan. Nit: the struct doc still says "full path compression"; `find` now halves paths |
| [REVIEW-RATCHET-SILENT-SKIP] | The merge-base ratchet and the RSS cap both pass silently when they cannot measure | ✅ fixed: a shrinking `domain_bound` fails against the merge base; the temporary-repository test asserts `absent` then `found`; 8 of 8 tests pass. Nit: `domain_bound` is typed in, not read from the harness |
| [REVIEW-PREFIX-SILENT-SKIP] | `rarest_prefix` returns `Option` and callers silently skip the row on `None` | ✅ fixed: `Eligible` rows, `rarest_prefix(&row, …)` borrows, so no `T: Copy` bound applies |
| [REVIEW-INLINE-SPREAD] | Inline buffers spread into code no measurement shows needs them | ✅ fixed: inline buffers kept only in index storage |
| [REVIEW-COPY-SPLIT-SPEC-BOUND] | The spec says the copy check never compares all pairs; one path still does | ✅ fixed: spec states Θ(n²) and Θ(n²/v); 1,999,000-comparison witness pinned. Nits: harness path, For AI split |
| [REVIEW-COPY-SPLIT-REJECT] | No cheap reject before `check_all_pairs` | ✅ fixed: `smallest_prefix_cannot_cover_all`, 0 comparisons pinned |
| [REVIEW-INDEX-HEAP-UNVERIFIED] | Proofs and the exhaustive test only reach inline storage; production runs on the heap path | ✅ fixed: eligible-only rows, 24 strings with bridges, `sets_are_copies` against pairwise |
| [REVIEW-INDEX-STORAGE-DUP] | Inline-then-heap storage written three times | ✅ fixed: one `InlineVec<T, N>` |
| [REVIEW-INDEX-GROUP-EXHAUSTIVE] | The exhaustive test never runs the cross-file group filter | ✅ fixed: three layouts × 279,841 inputs |
| [REVIEW-DSU-HEAP-NEGATIVE] | The heap union-find test only checks that rows connect | ✅ fixed: parity chains, separation asserted |
| [REVIEW-SORT-STABILITY] | The large-slice sort test cannot see an unstable sort | ✅ fixed: repeated keys, order within each key asserted |
| [REVIEW-MASK-HELPER-DUP] | `sorted_from_mask` written twice | ✅ fixed: one `sorted_from_mask_6` |
| [REVIEW-CLIPPY-MANUAL-FLATTEN] | The 09:04 loop rewrite in `fnv.rs` fails clippy, so `make _ci-analyze` fails | ✅ fixed in `a4d1ced7`: the loops iterate `.iter().flatten()`; the reviewer's clippy run on the crate is clean |
| [REVIEW-INLINE-CAPS-HALVED] | Three production inline capacities were halved with no measurement | 🟡 open: the implementer must show the motive and before/after numbers |
| [REVIEW-SHARD-TEST-WEAKENED] | `a4d1ced7` removed the slow first chunk from the shard-order test, so nothing forces chunks to finish out of order | 🔴 open: restore the asymmetry (found by the review pi, confirmed by the reviewer) |
| [REVIEW-GATE-MATH-DRAFT] | The Step 3 draft `gate_math.rs` has a loop that never ends at a floor of 1, and copies gate maths that still lives in `deslop-core` | 🔴 open (uncommitted draft) |
| [REVIEW-SLOT-U32-SENTINEL] | `FamilySlots` turns an index past `u32::MAX` into the end-of-list sentinel | 🟡 open, low: unreachable below 4 billion rows, but a silent fallback (found by the review pi, confirmed) |
| [REVIEW-KANI-CAP-LINTS] | `make kani` builds with workspace lints that Kani's nightly does not know | ✅ fixed: the gate runs Kani with `RUSTFLAGS=--cap-lints=warn` |
| [REVIEW-KANI-MEMORY] | One harness peaked at 15 GB on a 16 GB CI runner | 🟡 gated: per-harness `max_rss_mb` (4,096 MB for `posting_tail_shortcut_is_sound`), pair sum ≤ 12,000 MB; closes on a `make kani` log showing every harness within its cap |
| [REVIEW-FV-CI] | Unpinned elan install, loose `fv` path filter, ratchet not compared against the merge base | 🟡 in progress (implementer) |
| [REVIEW-UNCOMMITTED] | 25 files uncommitted; the Step 2 corpus run waits on a clean tree | ✅ fixed: Step 2 committed and pushed as `a4d1ced7`; the corpus comparison against `v0.52.1` started at 09:10 |
| [REVIEW-RECOVERY-UNTOUCHED] | Step 3, the hot path holding 97.3% of the pairs, has not started | 🔴 open; design recommended below (block-key pigeonhole, exact walk) |
| [REVIEW-ALLOCATOR-GUARD] | Nothing stops a custom allocator coming back | ✅ fixed (reviewer): `scripts/repository/allocator-gate.mjs` runs in `make lint`; 3 of 3 tests pass |

## Open findings

### [REVIEW-DSU-ROOT-ORDER] The shared union-find must keep 0.52.1's root rule

`settle_batch` (`pair/recovery/parallel.rs:158-176`) collects components in a `BTreeMap` keyed by `sets.find(..)` and returns them through `into_values()`, so the component order is the root order. In 0.52.1, `union(left, right)` made `find(left)` the root. The new `DisjointSets` unions by rank, so a different node can become the root. The component list then comes back in a different order, and the next batch probes components and pushes pairs in that order. Recovered pairs are appended unsorted to `pairs`, which then feeds `gate_carrying`, `cluster_by_transitive_closure` and `verdicts.recovered` (`pipeline/session/render.rs:240-262`). Exactness against 0.52.1 now depends on every consumer ignoring pair order, and nothing proves that.

The `u32` parents add silent fallbacks too: `u32::try_from(idx).unwrap_or(u32::MAX)` gives a wrong parent past `u32::MAX` nodes, and `set_parent` silently does nothing when the conversion fails.

**Fix:** keep the 0.52.1 contract and drop the rank array and the `u32` conversions:

```rust
/// Merges the sets of `left` and `right`; `left`'s root survives, which
/// `settle_batch` relies on for component order ([FUSED-CANDIDATE-BUCKET-RECOVERY]).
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
```

`find` keeps full path compression as 0.52.1 did, and `PostingBucket` goes back to the compressing `find`. The new non-compressing `find_root` costs the tree's depth on every bucket check, and without rank that depth is unbounded. Keep `find_root` `pub(crate)`; nothing outside the crate uses it. Pin the rule: after `union(0, 5)` then `union(3, 5)`, `find(0) == 3`. Add a `settle_batch` test that asserts the component order.

**The order test added for this does not pin the rule.** `settle_batch_preserves_left_root_component_order` (`pair/recovery/tests.rs`) gives the same 40 pairs under left-root and right-root union. That was checked by modelling `parallel_group_pairs` with both rules. Within one batch the pairs follow member order, so the root rule cannot show. Across batches every mod-4 group is touched in every batch, so under either rule the roots sort g0 < g1 < g2 < g3. The final `contains(&(1, 35)) || …` branch can never be true, because `weld(1, 35)` is `None`. The `unwrap_or_else(|error| assert!(error.to_string().is_empty()))` wrapper is a disguised `expect`: tests may `expect` with a message.

The rule shows only when one batch touches some components and leaves others alone. Under right-root, a touched component's root moves past the untouched ones. A later member that welds both then emits its pairs in a different order. This fixture fails under right-root, where the last pairs become `(1, 32), (17, 32) … (29, 32), (0, 32), (31, 32)`:

```rust
/// Members per probe batch; the fixture spans three batches.
const BATCH: usize = super::parallel::PROBE_BATCH_MEMBERS;
/// The one member of the third batch; it welds every component.
const BRIDGE: usize = 2 * BATCH;

/// Batch 1 forms the even and odd components. In batch 2 only even members
/// weld, so only the even component is touched. `BRIDGE` then welds everything.
fn root_order_welds(left: usize, right: usize) -> Option<CandidatePair> {
    let welded = match right {
        BRIDGE => true,
        _ if right < BATCH => left % 2 == right % 2,
        _ => left % 2 == 0 && right % 2 == 0,
    };
    welded.then(|| candidate((left, right)))
}

#[test]
fn settle_batch_keeps_left_root_component_order() {
    let members: Vec<usize> = (0..=BRIDGE).collect();
    let open = || root_order_welds;
    let pool = WeldPool::new(&open);
    let pairs = parallel_group_pairs(&members, &pool, PARITY_WORKERS, &[], &Probed::default())
        .expect("a fixed weld table cannot fail the walk");
    let first_batch = (2..BATCH).map(|member| (member % 2, member));
    let second_batch = (BATCH..BRIDGE).step_by(2).map(|even| (0, even));
    let bridge = [0, 1]
        .into_iter()
        .chain((BATCH + 1..BRIDGE).step_by(2))
        .map(|component_head| (component_head, BRIDGE));
    let expected: Vec<(usize, usize)> = first_batch.chain(second_batch).chain(bridge).collect();
    assert_eq!(keys(&pairs), expected);
}
```

`PROBE_BATCH_MEMBERS` becomes `pub(super)` so the fixture follows the constant. Prove that it bites: flip `union` to keep the right root locally, see this test fail, then revert.

The rule binds only while `settle_batch` exists. Once Step 3 deletes it, rank may return, but only alongside a test proving that the order of recovered pairs cannot change any report.

**Closed.** The fixture above is in the tree as `settle_batch_preserves_left_root_component_order` (`pair/recovery/tests.rs:447-486`), returning `Result` instead of the disguised `expect`. The implementer flipped `union` to keep the right root and recorded the failure in [large-table-hang.md](large-table-hang.md) under `## Review fixes`: the tail became `(1, 32), (17, 32) … (29, 32), (0, 32), (31, 32)`, the order the reviewer's model predicted. The reviewer saw the flipped line in the tree at 09:08 and the left-root line back by 09:09. The Kani harness `disjoint_sets_union_preserves_prior_connectivity` also asserts `find(d) == left_root` after `union(c, d)`. One nit: `find` now halves paths instead of compressing them fully, which returns the same root, but the `DisjointSets` doc comment still says "full path compression".

### [REVIEW-RATCHET-SILENT-SKIP] The ratchet must fail when it cannot check

`scripts/repository/formal-verification-ratchet.mjs` has four ways to pass without checking anything:

- **The merge-base comparison never runs in CI.** The `lint` job checks out with the default depth of 1 (`ci.yml:106`), so `git merge-base HEAD origin/main` throws. `loadMergeBaseRatchet` catches the error and returns `null`, and `checkRatchet` skips `checkMonotonicUpgrade`. Any pull request can drop a theorem, harness or ceiling from the JSON and the copy in the tree still agrees with itself. Fix: `fetch-depth: 0` on the `lint` job. The gate fails when no base ref resolves; only "the ratchet file does not exist at a resolved base" may pass.
- **An unread RSS passes.** `rssMb !== null && rssMb > entry.max_rss_mb` treats an unparsed `/usr/bin/time` report as within the cap. A `null` must fail. A missing `/usr/bin/time` emits `error` with no listener and crashes the script instead of reporting.
- **String entries skip every per-harness check.** `typeof entry === "string"` entries bypass the `domain` and `max_rss_mb` checks, and `runKaniSuite` reads `entry.name` from them, which is `undefined`. This is a back-compat path for an older JSON shape (AGENTS.md: delete it). Accept objects only.
- **The base comparison skips axioms and pins.** It never checks that `allowed_lean_axioms` stays a subset of the base list, or that the Lean and Kani pins move only forward.

**Fixed since:** no base ref fails, a `null` RSS fails, entries must be objects with `domain` and `max_rss_mb`, the two largest caps must sum to 12,000 MB or less, and axioms and pins are compared with the base. **Still open:** the JSON `_doc` says "never shrink a harness domain", but `checkMonotonicUpgrade` never compares `domain`, so a harness can be narrowed by editing its text. Make the domain fixed per harness name, so a wider domain needs a new harness:

```js
if (current.domain !== entry.domain) {
  failures.push(`Kani harness ${entry.name} domain changed vs merge-base: "${entry.domain}" -> "${current.domain}" (add a new harness to widen)`);
}
```

The test at `formal-verification-ratchet.test.mjs:84` accepts either `absent` or `found`, so it passes whatever the loader returns. Build a temporary git repository with one base commit without the file and one with it, then assert `absent` and `found` (with the parsed ratchet) exactly.

**Closed.** `checkMonotonicUpgrade` now fails when a harness's numeric `domain_bound` shrinks against the merge base (`formal-verification-ratchet.mjs:157`), which is a better rule than comparing text. The test builds a temporary repository and asserts `absent`, then `found` with the parsed ratchet (`formal-verification-ratchet.test.mjs:82-112`). The reviewer ran the file: 8 of 8 pass. One nit: `domain_bound` is typed into the JSON and never read from the harness, so narrowing a `kani::assume` in `proofs.rs` while leaving the number alone still passes. The harnesses repeat the literal `64`; give them one named `MASK_BOUND` and a `kani::cover!(m0 == MASK_BOUND - 1)`, so the `make kani` log shows the bound was reached.

### [REVIEW-PREFIX-SILENT-SKIP] Make an eligible row's prefix infallible

`rarest_prefix` now fills an `InlineVec` from `[first_elem; INLINE_ELEM_CAP]`. It returns `Option` only so it has a placeholder element, and every caller writes `let Some(prefix) = … else { continue; }` (`builder.rs:245`, `builder.rs:280`, `copy_families.rs:296`). The `else` cannot run today because every caller has already checked `len >= MIN_COPY_STRINGS`. It is still a silent row drop in the accuracy path. A future edit that reaches it would remove a row from every family, with no error and no failing test. Make the impossible case unrepresentable:

```rust
/// A row with at least `MIN_COPY_STRINGS` strings, so its prefix is never empty.
struct Eligible<'a, T> {
    /// First string, which seeds the inline prefix buffer.
    first: &'a T,
    /// Every string in the row, sorted.
    all: &'a [T],
}

/// `Some` only for rows that can be copies; the one place an ineligible row is skipped.
fn eligible<T>(set: &[T]) -> Option<Eligible<'_, T>> {
    let (first, _) = set.split_first().filter(|_| set.len() >= MIN_COPY_STRINGS)?;
    Some(Eligible { first, all: set })
}
```

`rarest_prefix(&Eligible<T>, …)` then returns the buffer directly.

### [REVIEW-INLINE-SPREAD] Inline buffers only where a measurement needs them

`InlineVec` now also backs `deduplicate_slices`, the common core, `rarest_prefix` and `shard_order`. That brings three new capacity constants and placeholder-filled arrays. `map_chunks_preserves_order` took 31 s and under 1 GB on plain `Vec`s. Keep an inline buffer only where a terse Kani run shows `Vec` exceeding its `max_rss_mb`. Put the before and after figures in the ratchet JSON, and revert the rest.

### [REVIEW-COPY-SPLIT-SPEC-BOUND] The spec claims a bound the code does not meet

`docs/specs/noise.md` [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] says the copy checks "must never degrade to all-pairs intersection". Two inputs break that:

- **`check_all_pairs` is all-pairs.** `sets_are_copies_sorted` falls back to it whenever the common core does not certify the answer. Witness: `row_i = B \ {b_(i mod 8)} ∪ {u_i}` with `|B| = 8`. Every pair shares 6 or 7 of 8 strings, so every pair is a copy, but no string is in every row, so the core is empty and the fallback runs `n(n−1)/2` comparisons: 1,999,000 for 2,000 rows. The pairwise code before this branch did the same, so this is no regression, but the claim is false.
- **The prefix index is Θ(n²/v) on small-vocabulary tables with no copies.** Rows made only of common strings, sharing at most two each (a Steiner quadruple system is the extreme), put every row's prefix in large posting lists. This is inherent to exact set-similarity joins.

**Fix:** state the real bound in the spec (comparisons ≤ the summed posting-list sizes the prefixes touch, plus `check_all_pairs` when the core does not certify). Pin both witnesses as scaling tests that assert the exact `comparisons` value, so any change shows up.

### [REVIEW-COPY-SPLIT-REJECT] Reject cheaply before `check_all_pairs`

Every row must share a string from the smallest row's prefix to be its copy (pigeonhole, any ordering). If the prefix strings cannot reach every other row, the answer is false with zero comparisons. A brute-force check over every 2-, 3- and 4-row set from a 6-string vocabulary (9,086 sets, every prefix ordering) found no unsound rejection.

```rust
/// Pigeonhole reject ([CLONE-NOISE-DATA-ROWS-COPY-SPLIT]): a copy of the smallest
/// row holds one of its prefix strings, so too few holders means some pair fails.
fn some_row_misses_smallest_prefix<T: Ord + Hash>(unique: &[&[T]]) -> bool {
    let Some(&smallest) = unique.iter().min_by_key(|set| set.len()) else {
        return false;
    };
    let frequencies = eligible_frequencies(unique);
    let holders: usize = rarest_prefix(smallest, &frequencies)
        .iter()
        .map(|elem| frequencies.get(elem).copied().unwrap_or(0).saturating_sub(1))
        .sum();
    holders < unique.len().saturating_sub(1)
}
```

Call it in `sets_are_copies_sorted` after `common_core_certifies_all` and before `check_all_pairs`, returning `matched: false, comparisons: 0`.

### [REVIEW-INDEX-HEAP-UNVERIFIED] Nothing checks the heap path against the reference

Kani only ever sees inline storage: every `#[cfg(kani)]` spill asserts false. The 279,841-tuple test uses 4 rows, which also stays inline. A 23,199-row table runs on the heap path only, so the storage that actually runs in production is never compared against the pairwise reference.

```rust
/// [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] 22 rows force heap union-find (> 16 nodes)
/// and heap posting lists (> 8 members) in every ordering.
#[test]
fn heap_storage_matches_pairwise_in_every_ordering() {
    let rows: Vec<Vec<u8>> = (0_u8..64)
        .map(|mask| (0_u8..6).filter(|bit| mask & (1 << bit) != 0).collect())
        .filter(|set: &Vec<u8>| set.len() >= MIN_COPY_STRINGS)
        .collect();
    let forward: Vec<&[u8]> = rows.iter().map(Vec::as_slice).collect();
    let reversed: Vec<&[u8]> = forward.iter().rev().copied().collect();
    let (evens, odds): (Vec<_>, Vec<_>) = forward.iter().enumerate().partition(|(i, _)| i % 2 == 0);
    let split: Vec<&[u8]> = evens.into_iter().chain(odds).map(|(_, row)| *row).collect();
    for input in [forward, reversed, split] {
        let pairwise = edited_copy_families_pairwise_sorted(&input);
        assert_eq!(edited_copy_families_sorted(&input).families, pairwise);
        assert_eq!(some_pair_copied_sorted(&input, None::<&dyn Fn(usize) -> usize>).matched, !pairwise.is_empty());
    }
}
```

### [REVIEW-INDEX-STORAGE-DUP] One stack-first buffer, not three

`SmallMap` (`fnv.rs`), `BucketMembers` (`posting_bucket.rs`) and `ParentStore` (`disjoint_sets.rs`) each implement inline storage, a heap spill and a `#[cfg(kani)]` spill assertion. Replace all three with one type:

```rust
/// Stack-first buffer for every index structure: `N` inline slots, one heap spill.
pub(crate) enum InlineVec<T, const N: usize> {
    /// Inline slots; only `..len` are live.
    Inline { buf: [T; N], len: usize },
    /// Heap storage once `N` is exceeded.
    #[cfg(not(kani))]
    Heap(Vec<T>),
}
```

`ParentStore` becomes `InlineVec<usize, 16>`, `BucketMembers` becomes `InlineVec<usize, 8>`, and `SmallMap`'s small form becomes `InlineVec<Option<(K, V)>, 16>`. That leaves one spill, one Kani assertion and one set of spill tests.

### [REVIEW-INDEX-GROUP-EXHAUSTIVE] Run the group filter inside the exhaustive loop

`some_pair_copied_across_groups` (`python_parametric.rs`) is checked only by a 3-set Kani harness. Inside the 279,841-tuple loop, add:

```rust
const GROUP_LAYOUTS: [[usize; 4]; 3] = [[0, 0, 1, 1], [0, 1, 0, 1], [0, 1, 1, 0]];
for groups in &GROUP_LAYOUTS {
    let group_of = |index: usize| groups.get(index).copied();
    let oracle = input.iter().zip(groups).enumerate().any(|(i, (left, left_group))| {
        input.iter().zip(groups).skip(i + 1)
            .any(|(right, right_group)| left_group != right_group && mostly_shared_sorted(left, right))
    });
    assert_eq!(some_pair_copied_sorted(&input, Some(&group_of)).matched, oracle);
}
```

### [REVIEW-DSU-HEAP-NEGATIVE] Assert separation on the heap path

`heap_spill_union_connects_large_chains` would pass if `union` connected everything. Chain the even and odd nodes separately:

```rust
let mut dsu = DisjointSets::new(64);
for node in 0..62 {
    assert!(dsu.union(node, node + 2));
}
assert!(dsu.connected(0, 62) && dsu.connected(1, 63));
assert!(!dsu.connected(0, 1) && !dsu.connected(62, 63));
```

### [REVIEW-SORT-STABILITY] Test stability above `SMALL_SORT_MAX`

The 32-item sort test uses distinct keys, so an unstable sort passes. Use repeated keys: `(0..32).rev().map(|idx| (idx % 4, idx))`. Sort by key, then assert every run of equal keys keeps its input order (descending `idx`).

### [REVIEW-MASK-HELPER-DUP] One mask helper

`proofs.rs` builds subsets from masks with a stack array, and `tests.rs` builds them inline with a `Vec`. Keep one `#[cfg(any(test, kani))]` helper in `copy_families.rs` and use it in both.

### [REVIEW-CLIPPY-MANUAL-FLATTEN] The loop rewrite fails clippy

At 09:04 the four inline lookups in `crates/deslop-index/src/fnv.rs` (`get`, `get_mut`, `insert`, `update_or_default`) changed from iterator chains to `for` loops with a nested `if let Some(..)`. The workspace denies `clippy::all`, so CI's `make _ci-analyze` fails. The reviewer ran the same lint on the new crate alone, into a separate target directory:

```text
$ cargo clippy --locked --release --all-targets -p deslop-index -- -D warnings
error: unnecessary `if let` since only the `Some` variant of the iterator element is used
   --> crates/deslop-index/src/fnv.rs:111:17   (also 129:17, 147:17, 176:17)
error: could not compile `deslop-index` (lib) due to 4 previous errors
```

`cargo fmt --all --check` passes. AGENTS.md also asks for iterator chains over loops. Restore the chains; the single scan in `update_or_default` survives:

```rust
Self::Small(entries) => {
    if let Some((_, value)) = entries
        .as_mut_slice()
        .iter_mut()
        .flatten()
        .find(|(stored, _)| *stored == key)
    {
        update(value);
        return;
    }
    let mut value = V::default();
    update(&mut value);
    if entries.len() < SMALL_MAP_MAX {
        entries.push(Some((key, value)));
        return;
    }
    self.spill_and_insert(key, value);
}
```

If the loops were written to make a Kani harness cheaper, say so in the plan with the before and after peak RSS, and keep the lint clean some other way. A suppression is not an option.

**Closed.** `a4d1ced7` keeps the loops but iterates `.iter().flatten()`, and the reviewer's clippy run on the committed crate finishes clean. The loops still go against AGENTS.md's "iterator chains over loops"; the motive question above stays open under [REVIEW-INLINE-CAPS-HALVED].

### [REVIEW-INLINE-CAPS-HALVED] Capacities changed without a measurement

Between 08:59 and 09:04 three production constants were halved: `INLINE_PARENTS` 8 → 4 (`disjoint_sets.rs:8`), `INLINE_MEMBERS` 8 → 4 (`posting_bucket.rs:14`) and `SMALL_MAP_MAX` 16 → 8 (`fnv.rs:18`). The plan records no reason and no numbers. They change no output, only where storage spills to the heap, but speed is what this fix is for.

Under `cfg(kani)` there is no heap variant, and overflowing an inline buffer fails the proof. The harnesses use 3 rows over 6 strings, which fits both the old and the new capacities. Smaller buffers therefore only shrink the prover's state. If that is the motive, production constants are being tuned to fit the prover. Record in the plan: the reason, the time for the 2,000-row witness and the osprey corpus target before and after, and the Kani peak RSS before and after. Keep the smaller values only if the production numbers are no worse.

### [REVIEW-SHARD-TEST-WEAKENED] The shard-order test lost what made it bite

`a4d1ced7` changed `results_arrive_in_input_order_not_completion_order` (`crates/deslop-core/src/shard/tests.rs`). The first chunk used to do `SLOW_CHUNK_WORK = 50_000` iterations so that later chunks finished first. That constant and the work are gone, and every chunk now returns `chunk.to_vec()` at once. Chunks then tend to finish in input order, so a `map_chunks` that returned results in completion order would usually still pass. AGENTS.md: never back off a test.

The new doc comment points at `worker_states_follow_spawn_order_not_finish_order` and the Kani harness `map_chunks_preserves_order`. Those prove the two reassembly functions on their own. This test was the one that drove the real threaded `map_chunks` with a forced out-of-order finish. Restore it; the work was deterministic and used no sleep:

```rust
/// Deterministic work on the first chunk so later chunks finish first, with
/// no sleep and no barrier (a barrier can deadlock a one-thread pool).
const SLOW_CHUNK_WORK: usize = 50_000;

|(), chunk| {
    if chunk.first() == Some(&0) {
        let spun = (0..SLOW_CHUNK_WORK).fold(0_usize, usize::wrapping_add);
        let _ = std::hint::black_box(spun);
    }
    chunk.to_vec()
},
```

The review pi (DeslopPi1, `zai/glm-5.4`) found this; the reviewer confirmed it with `git diff df83a660 a4d1ced7 -- crates/deslop-core/src/shard/tests.rs`.

### [REVIEW-GATE-MATH-DRAFT] Findings on the uncommitted Step 3 draft

`crates/deslop-index/src/gate_math.rs` (413 lines, uncommitted) moves the gate's arithmetic into the verified crate. That is the right direction. Four things must change before it lands:

- **A loop that never ends.** `min_anchor_count_for_floor(floor)` counts up while `anchor_weight(anchors) < floor`. The weight is `a / (a + 4)`, always below 1, so a floor of 1 or more runs until `usize::MAX`. `EXACT_CONTENT_AGREEMENT` is 1.0 and floors are defaults, so the call is one argument away. A fix for a hang must not add one. Return `Option` and search in at most 32 steps:

  ```rust
  /// Smallest anchor count whose weight clears `floor`; `None` when no count
  /// can, because the weight stays below 1.
  #[must_use]
  pub fn min_anchor_count_for_floor(floor: f64) -> Option<usize> {
      let most = usize::try_from(u32::MAX).ok()?;
      if anchor_weight(0) >= floor {
          return Some(0);
      }
      let (mut below, mut clears) = (0_usize, most);
      while clears.saturating_sub(below) > 1 {
          let middle = below.midpoint(clears);
          if anchor_weight(middle) >= floor {
              clears = middle;
          } else {
              below = middle;
          }
      }
      (anchor_weight(clears) >= floor).then_some(clears)
  }
  ```

- **The gate's maths now exists twice.** The draft defines `RENAME_EVIDENCE_HALF_MASS`, `anchor_weight`, `count_f64` and `shingle_overlap`. `deslop-core` still has its own `RENAME_EVIDENCE_HALF_MASS` and `anchor_weight` (`content/rename.rs:55, 423`), `member_count` (`content/frontier.rs:376`, the same body as `count_f64`) and `shingle_overlap` (`content/literal_bound.rs`). The commit that adds `gate_math.rs` must delete those and call the shared ones. The draft's tests also use a local `SUPPORT_FLOOR = 0.70`; a test in `deslop-core` must pass the real `CONTENT_SUPPORT_FLOOR`, and the index must compute its anchor count from that constant, never from a literal 10.
- **`max_disagreements(P)` is used as a bound for every smaller measured count.** The gate measures `m ≤ P` positions, because matching operators and document literals are unmeasured. The harness `max_disagreements_is_exact` proves each `P` on its own. Add the property the index relies on: for all `m ≤ P ≤ 64` and `d`, `agreement_ratio(m - d, m) >= floor` implies `d <= max_disagreements(P, floor)`.
- **Five new Kani harnesses need ratchet entries.** Each gets a `domain_bound` and a measured `max_rss_mb` in `.github/formal-verification-ratchet.json`. `transformation_sibling_boundary_sound` quantifies over four 4-byte buffers; measure it before it enters CI. Its doc also says "every coverage" where the harness tries eleven values; use a symbolic `f64` in `[0, 1]`.

### [REVIEW-SLOT-U32-SENTINEL] A silent sentinel in the family slots

`crates/deslop-index/src/copy_families/builder.rs:156` has `u32::try_from(position).unwrap_or(NONE_IDX)` and line 200 has `u32::try_from(self.slot_head.len()).unwrap_or(NONE_IDX)`. Past `u32::MAX` rows, a member becomes the end-of-list sentinel and drops out of every family without an error. It needs 4 billion rows, so it cannot happen today, but it is the same silent fallback [REVIEW-DSU-ROOT-ORDER] removed from the union-find. Use `usize` links there too, or convert `sets.len()` once at the entry and take the pairwise path when it does not fit. The review pi found this; the reviewer confirmed both lines.

### [REVIEW-KANI-CAP-LINTS] Cap lints in the Kani build

`deslop-index` now inherits `[lints] workspace = true`, which is correct. The workspace denies `unknown_lints` and lists `aligned_fields_in_packed`, which Kani's bundled nightly does not know. Lints are enforced by clippy on the pinned toolchain; the Kani build only has to verify:

```make
kani:
	RUSTFLAGS="--cap-lints=warn" cargo kani -j --output-format=terse -p deslop-index
```

Confirm that Kani forwards `RUSTFLAGS`. If it does not, use `CARGO_ENCODED_RUSTFLAGS`.

### [REVIEW-KANI-MEMORY] Gate each harness's memory

`posting_tail_shortcut_is_sound` peaked at 15,058 MB RSS in terse mode (the mode `make kani` uses), sampled every 2 seconds from its `cbmc` process at 08:27. `make kani -j` runs harnesses in parallel on a 16 GB runner. The implementer reports that inline storage removes the blow-up; `posting_bucket.rs` changed again at 08:32, so the 08:27 figure may predate that. Close this with a `max_rss_mb` value per harness in `.github/formal-verification-ratchet.json`, measured by the gate itself, and a gate that fails when a harness goes over its value.

### [REVIEW-FV-CI] CI pinning and the ratchet

The implementer is replacing the `elan-init.sh` pipe from `master` with a pinned `lean-action` SHA. They are also narrowing the `fv` filter to `crates/deslop-index/`, `proofs/`, `Cargo.lock`, `rust-toolchain.toml`, `ci.yml` and the ratchet file. The gate will compare the ratchet against the merge base and require an exact `CheckAxioms.lean` set. The reviewer closes this after reading those changes.

### [REVIEW-UNCOMMITTED] Commit Step 2 in one piece

25 files have been uncommitted for hours. The fix plan ticks its item 1 ("commit and push all Step 2 files") although `HEAD` is still the reviewer's `df83a660`; a tick records work done, so it goes back to unticked until the commit exists. Fix [REVIEW-CLIPPY-MANUAL-FLATTEN] first, or the commit is red in CI.

**Closed.** Step 2 landed as `a4d1ced7` at 09:10, 36 files, pushed, with the clippy fix in it. The armed corpus comparison started one second later; its scorecard path goes into the plan when it finishes. The Step 2 corpus comparison (`scripts/compare-versions.sh v0.52.1 <sha>`) is armed and starts once the tree is clean on a new commit. Commit every file together, then run nothing heavy (`kani`, `cargo test`) while it scores.

### [REVIEW-RECOVERY-UNTOUCHED] Step 3 is the hang

`WeldPool`, `probe_batch`, `settle_batch`, `PROBE_BATCH_MEMBERS` and `PROBE_CHUNK_TASKS` are still in `pair/recovery/parallel.rs`. Copy recovery held 1,006,170,115 of the pairs in reach, 97.3% of them in ten generated-table groups. Steps 1 and 2 do not touch it. Step 3 must:

- emit the same `Vec<CandidatePair>` in the same order: per member, the first `weld(other, member)` in sorted component order where `!candidate_exists`;
- prove that with a differential test against the current code before deleting it;
- pin memo order-independence (`LiteralBoundMemo`, `AuthoredScopeMemo`) in a test that judges the same pairs in two orders;
- land `crates/deslop/tests/copy_recovery_scaling.rs` and the real `deslop-lsp` end-to-end test from the plan.

**What the index has to be sound for.** Every recovery pair comes from `structural_pair`. That builds it with `STRUCTURAL_COPY_EVIDENCE = (1.0, 0.0)` (`pair/candidates/builder.rs:31`), so its `embedding_cos` is `0.0`. Both endpoints share a hash, so `content_is_required` (`pair/content_gate.rs:318`) is always true, and `gate_verdict`'s `NotRequired` route cannot admit a recovery pair. A pair is admitted only after it passes the authored-scope and literal-bound refusals, and then only through `ExactFrontier` or a passing `Measured` verdict. The index keys must be a necessary condition of those two routes, and nothing else. That holds only while the constant stays below `EMBEDDING_SUPPORT_FLOOR`, so pin it beside the index:

```rust
// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Recovery pairs always need content
// evidence; the index keys cover only the content routes.
const _: () = assert!(STRUCTURAL_COPY_EVIDENCE.1 < EMBEDDING_SUPPORT_FLOOR);
```

**Recommended design for Step 3.** The design below starts from what the gate can admit for a recovery pair.

1. **Only two routes admit, and both measure content.** `construct_pair` sets `verified_async_core: false` (`pair/candidates/builder.rs:389`), so the async-core rescue in `async_core_satisfies_content` never fires for recovery either. Pin it next to the embedding assertion with a test on `structural_pair`'s output.
2. **Unresolved members never weld.** If either frontier is unresolved, `ContentEvidence::measured` is false and `ExactFrontier` needs `resolved()`. Those members leave the index without being probed.
3. **Block keys by pigeonhole.** `positional_agreement` counts only *measured* positions. Literal positions agree when they are near-copies and go unmeasured when they are documents, so literals must lose their bytes in the key. For a member with `P` frontier positions, let `d` be the largest number of disagreements that still clears `CONTENT_SUPPORT_FLOOR` (0.7, the lower of the two floors). Split the positions into `d + 1` contiguous blocks. A pair can disagree in at most `d` measured positions, because `measured ≤ P`, so at least one block is identical once literals are masked. Key = `(P, block index, hash of the block's leaves)`, with literal leaves reduced to their population:

```rust
/// [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND] Most measured positions a pair of
/// `positions`-long frontiers can disagree on and still clear `floor`. Uses the
/// gate's own ratio, so float rounding cannot open a gap.
fn max_disagreements(positions: usize, floor: f64) -> usize {
    (0..=positions)
        .rev()
        .find(|&disagree| agreement_ratio(positions - disagree, positions) >= floor)
        .unwrap_or(0)
}
```

   `agreement_ratio` must be the expression `positional_agreement` ends with, extracted and called from both places. ❌ Do not write a second copy.

   **Correction (the implementer's catch, 09:14).** Masking every literal is sound but useless on the table that hung. In `IconData(0xe037, fontFamily: 'MaterialIcons')` (`P = 6`, `d = 1`) the masked second block is the same for all 23,199 rows, so every pair stays a candidate. The key must follow `position_verdict` (`content/frontier.rs`) instead. A row may key a position by its bytes only where "the pair does not disagree here" means "the two leaves are equal":

   | The row's leaf at the position | A pair does not disagree there when | Key the row may use |
   |---|---|---|
   | not a literal | the leaves are equal | exact |
   | literal shorter than `SHINGLE_BYTES`, no newline | the texts are equal: `near_copies` needs a shingle, and `Documents` needs a newline on both sides | exact |
   | literal of `SHINGLE_BYTES` or more, no newline | the texts are equal, or their shingle overlap is 0.7 or more | shingle prefix, with its own pigeonhole proof |
   | literal containing a newline | equal, near-copies, or the other side also has a newline (`Documents`, unmeasured) | none; the row cannot key this position |

   The newline row applies at any length. `` `a⏎` `` against `` `b⏎` `` is 4 bytes a side with no shingle, and `literal_text` calls it `Documents`, not `Different`. So "shorter than a shingle" alone is not enough for an exact key. A row with fewer than `d + 1` usable positions takes a fallback path, and the plan states that path's cost.

   Check the rule against the real functions; do not restate them. One test runs every pair of texts over the alphabet `{a, b, \n}` up to 9 bytes and asserts that `literal_text(a, b) != Different` implies the two key sets intersect or one side is unusable. A Kani harness covers the lengths below one shingle. Every threshold the index takes from the rename axes is a `const fn` of the gate's constants (the implementer derives 10 anchors from `mass / (mass + RENAME_EVIDENCE_HALF_MASS) >= 0.7`), tested at 9, 10 and 11, so the index stops compiling or goes red when the gate's constants move.
4. **`ExactFrontier`** pairs have identical keys, so they share every block.
5. **The rename routes are unproven, so treat them as a hypothesis.** The plausible claim is that a block whose every position the pair's bijection explains has equal *block-local prev-encodings* ([TECH-PMATCH-BAKER]). That would make the key the block's prev-encoded identifiers. `rename_axes` has wildcard and literal-echo rules, so prove the claim against it with a differential test before relying on it. If it does not hold, the rename route needs its own bounded path, with its cost measured.
6. **Frontier length.** `positional_agreement` zips two frontiers, and Merkle equality does not guarantee equal `P` (`same_frontier_keys` says leaves can partition differently). Count the distinct `P` per recovery group on the corpus first. If it is always one, pin that with a test. If not, pairs of different lengths need their own route.
7. **The walk stays exact.** For each member in 0.52.1's order, take the earlier members that share a key, in sorted order, grouped by their current component. The first candidate that welds in each component is the brute-force `first_weld`, because a member that shares no key cannot weld. Keep the batch semantics: test pre-batch components first, then earlier members of the same batch. `Vec<CandidatePair>` is then identical. Posting buckets keep one representative per component (the Step 2 `PostingBucket`), so a fully welded table costs `O(n·blocks)` lookups, not `O(n²)`.
8. **Prove it, then delete.** The Kani harness `index_is_sound_for_every_admitted_pair` covers the masking and the pigeonhole, and a Lean block-pigeonhole lemma sits beside `pigeonhole_prefix`. A differential test runs against `PairGate::admits` on generated frontiers with near-copy literals, documents, renames, operator edits and unequal lengths. Only after those pass are `WeldPool`, `probe_batch`, `settle_batch` and `PROBE_*` deleted. Done means `probed × 10 < pairs_in_reach` on the icon table and zero corpus differences.

## Fix plan demanded from DeslopAntigravity1

Before writing more code, put a checklist under `## Review fixes` in `docs/plans/large-table-hang.md`. Each line names the finding ID, the change, the test that fails before the change and passes after it, and the commit it lands in. Work in this order:

1. [REVIEW-UNCOMMITTED]: commit the 24 Step 2 files now. The armed corpus run (`v0.52.1` against that commit) scores it, so run nothing heavy until it finishes.
2. [REVIEW-DSU-ROOT-ORDER]: replace the non-discriminating test with the fixture above and record the mutation proof (flip the root rule, see red, revert).
3. [REVIEW-RATCHET-SILENT-SKIP]: compare `domain` with the merge base, and add a temporary-repository test for `absent` and `found`.
4. [REVIEW-KANI-MEMORY]: paste the `make kani` PASS lines (time and peak RSS per harness) into the plan. Each `max_rss_mb` is the measured peak plus headroom, and the ratchet only lowers it after that.
5. [REVIEW-COPY-SPLIT-SPEC-BOUND] nits: the harness path, and a "For AI" split in `docs/specs/noise.md`.
6. [REVIEW-RECOVERY-UNTOUCHED]: Step 3 following the design above. Each numbered point becomes a checklist line, and the rename hypothesis gets its own line.
7. The plan's end-to-end tests: `copy_recovery_scaling.rs` and the real `deslop-lsp` run.

**Received at 09:09.** The checklist is in the plan under `## Review fixes`. The reviewer has verified items 2, 3 and 5 in the tree. Item 1 is ticked but not done. Items 4, 6 and 7 are open, and Step 3 is split into eight sub-items that follow the design above.

The reviewer lands [REVIEW-ALLOCATOR-GUARD] in the first commit after item 1. Its `Makefile` lines sit next to the implementer's uncommitted `_ci-analyze` hunk, and landing them earlier would collide with it.

## Fixed and verified by the reviewer

- **Vacuous proof domain.** With 5 strings, every pair of 4-string rows is a copy, so no proof or test ever saw a rejection. Now 6 strings: 23 subsets, 279,841 four-row inputs, 90 non-copy pairs asserted. The out-of-order merge witness `[[1, 0, 2, 3]]` is pinned, and the Kani masks are `< 64`.
- **Forked lint table.** `deslop-index` copied 25 of about 205 workspace lints. It now uses `[lints] workspace = true`.
- `MIN_RUN_ROWS` is separate from `MIN_FAMILY_ROWS` again.
- The `shard_order` harness no longer casts (`u8` with `usize::from`).
- `SmallMap`, `SmallSet` and the large sort have spill tests.
- Step 1 (`baaefbd1`): no accuracy differences, identical clusters in all 47 repositories (`compare-2026-12-06T21-14-38Z.md`).
- **Soundness of the Step 2 design**, by proof sketch:
  - one-sided `P`/`F` probe coverage (pigeonhole on the smaller row);
  - the common-core certificate (core × 4 ≥ second-largest × 3);
  - the exact-twin fast path, both plain and group-filtered;
  - `merge_into_end` replaying the pairwise family order.

## mimalloc removal audit

The reviewer removed mimalloc in `d5a422c7` on the owner's instruction.

- ✅ The dependency, the global allocator and the 19 `Cargo.lock` lines are gone. `git grep -i mimalloc` finds no code, CI, devcontainer or site reference.
- ✅ The three `#[global_allocator]` items left are `PeakAlloc` counting wrappers in the memory test binaries (`deslop-core/tests/memory`, `memory_live`, `deslop-lsp/tests/memory_lsp`). They measure the system allocator; they do not replace it.
- ✅ [DECISION-ALLOCATOR] and [LIVE-SCHEDULER-HEAP-RETURN] describe the system allocator.
- 🔴 [REVIEW-ALLOCATOR-GUARD] Nothing stops mimalloc or another allocator coming back. There is no `deny.toml`, and `make lint` has no allocator check. Fix (reviewer, after the Step 2 commit, because it touches the `Makefile`): `scripts/repository/allocator-gate.mjs` reads `cargo metadata` (structured, not text) in `_ci-analyze` and fails on any replacement allocator crate (`mimalloc`, `libmimalloc-sys`, `tikv-jemallocator`, `jemallocator`, `snmalloc-rs` and their `-sys` crates). Its test runs the real gate as a process. The workspace passes. A path-only fixture workspace resolving `libmimalloc-sys`, `mimalloc` and `tikv-jemallocator` fails with all three named. The gate must also appear in `_ci-analyze`. Removing the `Makefile` line, or dropping `mimalloc` from the ban list, each fails one test. Run against `git archive v0.52.1`, the gate reports `libmimalloc-sys, mimalloc`.
- ✅ `scripts/reports/lsp_footprint.py` still notes that `heap` reads zero when a binary is not on the system allocator. That stays: the script measures old releases such as 0.52.0, which ship mimalloc, for comparison.
- 🟡 The header of `docs/reports/lsp-footprint.md` ("mimalloc v2, sparse gate memos …") was typed by hand; the script does not emit it. AGENTS.md requires reports to be emitted mechanically. The script should write the header from the binary it measured.
- ⏳ Released 0.52.1 still ships mimalloc. Users get the removal only in the next release, and the hang is closed only after the released binary scans the original workspace.
