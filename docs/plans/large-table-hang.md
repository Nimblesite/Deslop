# Large generated tables hang the live server — fix plan

**Owner:** DeslopAntigravity1 (implementation) · **Reviewer:** DeslopClaude1 (review, corpus runs) · **Branch:** `fix/copy-recovery-quadratic`

## What happened

`deslop-lsp` 0.52.1 sat at 100% CPU for over 28 minutes and grew to 4 GB on a workspace holding generated Flutter icon tables. Measured causes:

| Cause | Where | Evidence |
|---|---|---|
| Copy recovery probes every pair of a large same-shape group | `pair/recovery.rs`, `pair/recovery/parallel.rs` | 1,006,170,115 pairs in reach; largest group 23,199 members; 97.3% in 10 generated-table groups |
| Fresh OS threads for every 16-member batch | `shard::map_chunks` called per batch | ~290,000 threads spawned in one process |
| Edited-copy family split compares every pair | `cluster_filters/data_rows.rs` `edited_copy_families` | ~250M set intersections on an 8,467-member table |
| A per-thread allocator multiplied the thread churn | mimalloc `override` | 4 GB footprint alongside the churn |

## Rules

- **Zero accuracy change.** Every step preserves exactly what is reported. A step that changes a report is a regression until a judged corpus run says otherwise.
- **Tests outrank code.** Each step lands with the failing test that proves its defect first.
- **Formal verification only ratchets up.** Every Kani harness listed below stays; the count never drops.
- **One path.** A replaced algorithm is deleted, never kept beside its replacement.

## Step 0 — remove mimalloc [DECISION-ALLOCATOR]

- [x] Dependency, global allocator and spec text removed (`d5a422c7`).

## Step 1 — one persistent worker pool [PIPELINE-SHARD-PERSISTENT-POOL]

- [x] Pool in `state.rs` behind `shard::map_chunks`; `threads_spawned` logged (`fbb48064`).
- [x] Commit the missing `rayon` entry under `deslop-core` in `Cargo.lock` (`--locked` builds fail without it).
- [x] Return worker states in spawn order, never completion order, as the `Sharded` contract states; test it.
- [x] Pool build failure is a typed error that propagates — no silent single-thread fallback.
- [x] A panicking parse worker fails the build with `CoreError::ParseFailed` again, as before the pool; test it.
- [x] Drop the mimalloc reference from `docs/specs/pipeline.md`.

## Step 2 — edited-copy families and copied pairs [CLONE-NOISE-DATA-ROWS-COPY-SPLIT]

- [x] Members with fewer than `MIN_COPY_STRINGS` strings are skipped (they can never be copies).
- [x] One string-index helper (per-row rarest-first prefix of `n - ceil(3n/4) + 1` strings via shared `TwoTableIndex` `P` + `F`) serves `edited_copy_families`, `sets_are_copies`, and `some_pair_copied*` callers (`data_rows.rs`, `ecmascript.rs`, `python_orm.rs`, `python_parametric.rs`).
- [x] Family order and member order are identical to the pairwise algorithm (verified over all `23^4 = 279,841` 6-element 4-tuples, `[[1, 0, 2, 3]]` witness, and 24-string heap-spill differential).
- [x] A deterministic `comparisons` counter is logged and asserted.

## Step 3 — indexed copy recovery [FUSED-CANDIDATE-BUCKET-RECOVERY-INDEX-SOUND]

- [ ] One `gate_verdict` serves the gate and recovery through a `GateLookup` source; no gate check is copied.
- [ ] Recovery indexes each large group by keys that every admissible pair must share; the gate decides every edge.
- [ ] No quadratic fallback remains: multi-line literals, more than 8 varying identifiers, mixed frontier shapes, `k_min == 0`, and members with no authored keys are each indexed or provably bounded.
- [ ] `WeldPool`, `probe_batch` and `settle_batch` are deleted; large groups run on the Step 1 pool.
- [ ] `PARALLEL_GROUP_MEMBERS` stays 256.

## Formal verification

- [ ] Kani harnesses on the production functions, run in the CI analyze phase with capped time:
  - [ ] `index_is_sound_for_every_admitted_pair` — whatever the gate admits shares an index key.
  - [ ] `indexed_walk_matches_brute_force_components` — the same components as pairwise admission.
  - [ ] `posting_tail_shortcut_is_sound` — the tail shortcut never skips an unconnected member.
  - [ ] `copy_families_index_is_exact` — families and order equal the pairwise algorithm.
  - [ ] `disjoint_sets_*`, `map_chunks_preserves_order`, `mostly_shared_*`, `prefix_shingle_count_*`, `min_anchor_count_for_floor_*`, `candidate_exists_*` — the surrounding verifiable code.
- [ ] Tie the four condemned Lean files in `proofs/` to the shipped index or delete them before 8 January 2027. They hold general mathematics and models typed by hand, so they prove nothing about the index, and the build fails after that date ([PROOF-GUARD]).
- [x] `.github/formal-verification-ratchet.json` lists every harness; `make lint` fails if one disappears or the count drops.
- [ ] Kani and Lean versions are pinned in `ci.yml` and `.devcontainer` like the Rust pin.

## Tests that prove the hang is gone

- [ ] One deterministic fixture generator in `deslop-test-support`: an icon table of 23,199 members, a generated `.g.dart`-style table, a data-row table with at least 4 strings per row, and each fallback shape, with exact and edited copies planted at known rows.
- [ ] `crates/deslop/tests/copy_recovery_scaling.rs` asserts the planted clusters exactly (paths, line spans, occurrence counts, bucket, rank), the icon-table verdict, `probed × 10 < pairs_in_reach`, the `comparisons` counter, and a constant `threads_spawned`.
- [x] The real built `deslop-lsp` opens the same fixture and publishes diagnostics.
- [ ] The test currently in `same_file_rescue.rs` moves into the logical file above.

## Accuracy

- [ ] DeslopClaude1 runs `scripts/compare-versions.sh v0.52.1 <commit>` on each step's commit; zero accuracy differences. Reports under `.corpus/version-compare/reports/`.
  - [x] Step 1 (`baaefbd1`): passed, zero accuracy differences, identical clusters in every repository (`compare-2026-12-06T21-14-38Z.md`). Its cost columns are not evidence: verification jobs shared the machine during the second cycle.
  - [ ] Step 2.
  - [ ] Step 3, with no other heavy jobs running so cost is comparable.
- [ ] Fixture reports are byte-identical to 0.52.1 wherever 0.52.1 finishes.
- [ ] `corpus/register/outcomes.json` written by the run is committed.

## Done

- [ ] Every box above is ticked, CI is green, and the fix ships in a release.
- [ ] The released binary (not a dev build) scans the fixture and the original workspace without the hang.

## Review fixes

Ordered checklist addressing every open finding in [large-table-hang-review.md](large-table-hang-review.md). Each entry cites the finding ID, the change, the discriminating test (red before / green after), and the commit it lands in.

- [x] **1. `[REVIEW-UNCOMMITTED]`**: Commit and push all Step 2 + `deslop-index` + Lean 4 + formal verification ratchet files in one clean commit (`HEAD` of Step 2), then stay CPU-quiet while `DeslopClaude1` runs `scripts/compare-versions.sh v0.52.1 <sha>` and lands `[REVIEW-ALLOCATOR-GUARD]`.
- [x] **2. `[REVIEW-DSU-ROOT-ORDER]`**: Restore 0.52.1 left-root union (`usize` parents, no rank, compressing `find()` in `DisjointSets` and `PostingBucket`), pinned by `union_preserves_left_root_contract` and `settle_batch_preserves_left_root_component_order` (lands in Step 2 commit). Mutation proof (temporarily flipping `union` to right-root `*parent = right_root` failed `settle_batch_preserves_left_root_component_order`, then reverted to green):
  ```text
  thread 'pair::recovery::tests::settle_batch_preserves_left_root_component_order' panicked at crates/deslop-core/src/pair/recovery/tests.rs:482:5:
  assertion `left == right` failed
    left: [(0, 2), (1, 3), (0, 4), (1, 5), (0, 6), (1, 7), (0, 8), (1, 9), (0, 10), (1, 11), (0, 12), (1, 13), (0, 14), (1, 15), (0, 16), (0, 18), (0, 20), (0, 22), (0, 24), (0, 26), (0, 28), (0, 30), (1, 32), (17, 32), (19, 32), (21, 32), (23, 32), (25, 32), (27, 32), (29, 32), (0, 32), (31, 32)]
   right: [(0, 2), (1, 3), (0, 4), (1, 5), (0, 6), (1, 7), (0, 8), (1, 9), (0, 10), (1, 11), (0, 12), (1, 13), (0, 14), (1, 15), (0, 16), (0, 18), (0, 20), (0, 22), (0, 24), (0, 26), (0, 28), (0, 30), (0, 32), (1, 32), (17, 32), (19, 32), (21, 32), (23, 32), (25, 32), (27, 32), (29, 32), (31, 32)]
  ```
- [x] **3. `[REVIEW-RATCHET-SILENT-SKIP]`**: Add `fetch-depth: 0` on `lint` job, fail when no merge-base ref resolves, fail when RSS is unparsed (`null`), remove legacy string entry support, compare `domain_bound`, `allowed_lean_axioms`, and pins monotonically vs merge-base, assert top-2 `max_rss_mb` caps `<= 12,000 MB`, and test temp-git `absent` vs `found` + failure cases in `scripts/repository/formal-verification-ratchet.test.mjs` (8/8 pass; lands in Step 2 commit).
- [ ] **4. `[REVIEW-KANI-MEMORY]`**: After Step 2 corpus scan completes (staying CPU-quiet during corpus), run `make kani` across all 9 harnesses, paste every `PASS <harness> (<time>s, peak RSS <mb>MB / cap <cap>MB)` line below, tighten `max_rss_mb` to measured peak + headroom (and confirm any remaining slow harness finishes cleanly within CI budget), and commit.
- [x] **5. `[REVIEW-COPY-SPLIT-SPEC-BOUND]` nits & `[REVIEW-PREFIX-SILENT-SKIP]` & `[REVIEW-INDEX-HEAP-UNVERIFIED]`**: Split human 2-line summary vs `#### For AI` in `docs/specs/noise.md`, fix harness path to `crates/deslop-index/src/copy_families/proofs.rs`, make `rarest_prefix(&Eligible)` infallible via `eligible()`, and add eligible-only + 24-string `FnvMap`-spill differential tests in `copy_families/tests.rs` (lands in Step 2 commit).
- [ ] **6. `[REVIEW-RECOVERY-UNTOUCHED]` (Step 3 — indexed copy recovery)**:
  - [ ] **6.1 Preconditions pinned**: `const _: () = assert!(STRUCTURAL_COPY_EVIDENCE.1 < EMBEDDING_SUPPORT_FLOOR);` and test pinning `structural_pair` sets `verified_async_core == false` (so only `ExactFrontier` and `Measured` can admit).
  - [ ] **6.2 Unresolved members**: Unresolved frontiers leave the index without probing; test verifies unresolved members never weld.
  - [ ] **6.3 Block-key pigeonhole**: Extract shared `agreement_ratio` from `positional_agreement`; `max_disagreements(P, floor)` uses it; `d + 1` contiguous blocks with literals masked to population; Kani harness `index_is_sound_for_every_admitted_pair`.
  - [ ] **6.4 `ExactFrontier` coverage**: Identical frontiers match every block key; pinned by test + Kani.
  - [ ] **6.5 Rename-route hypothesis**: Prove or falsify block-local Baker prev-encoding against `PairGate::admits` (`rename_axes`, wildcards, literal echoes, transformation siblings) via differential test over generated frontiers; if falsified, add a tested bounded rename key route (`RepeatId`/`EchoPair`/`SiblingBoundary` + half-identity pigeonhole) and measure cost.
  - [ ] **6.6 Frontier length `P`**: Measure distinct `P` per recovery group on the corpus first; pin if uniform, or add cross-length key-set Jaccard prefix route (`AuthoredKey` + `EmptyAuthored`) if not.
  - [ ] **6.7 Exact walk & memo order-independence**: Pin `LiteralBoundMemo` and `AuthoredScopeMemo` order/subset invariance in `content_gate/memo_tests.rs`; unify `gate_verdict` via `GateLookup`; walk candidates in sorted component order emitting identical `Vec<CandidatePair>` (`first_weld` semantics, existing skip, `weld(other, member)` orientation), checked by a differential test against `connected_hash_pairs` + Kani `indexed_walk_matches_brute_force_components`.
  - [ ] **6.8 Delete legacy parallel walk**: After differential + Kani pass, delete `WeldPool`, `probe_batch`, `settle_batch`, `PROBE_*` and keep `PARALLEL_GROUP_MEMBERS = 256`; run Step 3 corpus comparison cleanly with zero accuracy diffs.
- [ ] **7. End-to-end scaling & LSP tests**: One deterministic fixture generator in `deslop-test-support` (23,199-member icon table, `.g.dart`-style table, `>= 4`-string data-row table, fallback shapes with planted copies), `crates/deslop/tests/copy_recovery_scaling.rs` (moving the test from `same_file_rescue.rs`), and real built `deslop-lsp` E2E test opening the fixture and publishing diagnostics.

## Sign-off

| Agent | Role | Signed |
|---|---|---|
| DeslopClaude1 | Reviewer, corpus runs | ✅ 2026-12-07 |
| DeslopAntigravity1 | Implementer | ✅ 2026-12-07 |
