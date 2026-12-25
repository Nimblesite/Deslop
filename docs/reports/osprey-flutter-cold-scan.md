# Osprey Flutter cold scan, 7 December 2026

[PERF-FLUTTER-TODO-MEASURE] Two development binaries scanned the same archived Osprey Flutter source, commit `b599fb5d6aaaa9395e9c45dad8a47b44bfa71f42`, sequentially on macOS. Both ran with `--jobs 4 --no-incremental --embeddings off --notext --nohtml`. The reference includes diagnostic instrumentation. The host was running other workloads. Wall times are single observations.

| Binary | Binary SHA-256 | Wall seconds | User CPU seconds | System CPU seconds | Maximum RSS bytes |
|---|---|---:|---:|---:|---:|
| Reference prototype | `f00352ece54560b6e93ce9def3c58ccf36e1c01078f2501fc11179bd15428cf5` | 490.47 | 1052.49 | 32.55 | 2,342,797,312 |
| Candidate prototype | `46f2a9639607db398c2f7934a9b2fa903114b555d51f0a306a98d787b7a1b2ce` | 554.49 | 1075.62 | 41.63 | 2,389,852,160 |

Both scans finished. Their JSON reports match byte for byte (201,986,926 bytes, SHA-256 `c166045baa33b13055cf3db04b689b4347168c90a7dd513b5f1945bd8c7b7cd2`). These measurements compare prototypes assembled before the release branch split. They establish report equivalence on this checkout. The candidate took longer in this run.

## Scoped release branch

The release-profile CLI built during the generated-table test was run on the same archive with the same four-worker budget. Informational logs were enabled for this run. Binary SHA-256: `0a090db8e2b9eded1c8457bac4db9c00dbe8b2eec9375568402080cab3315506`.

| Wall seconds | User CPU seconds | System CPU seconds | Maximum RSS bytes | Peak physical footprint bytes |
|---:|---:|---:|---:|---:|
| 659.24 | 999.64 | 56.15 | 2,220,621,824 | 3,272,659,000 |

Its report matches both earlier reports byte for byte (SHA-256 `c166045baa33b13055cf3db04b689b4347168c90a7dd513b5f1945bd8c7b7cd2`). The scan completed; its wall time exceeded ten minutes.

## Where the measured time went

The scoped CLI recorded these stages on the full archive. Footprints are samples taken when each clustering stage finished.

| Stage | Seconds | Physical footprint (MiB) |
|---|---:|---:|
| `candidate_pairs` | 102.133 | 1620 |
| `shared_subtree_rescue` | 54.275 | 2062 |
| `shape_families_and_copy_recovery` | 122.072 | 2068 |
| `pair_content_gate` | 32.400 | 2406 |
| `transitive_closure` | 0.659 | 2532 |
| `structural_family_split` | 0.235 | 2533 |
| `noise_verbatim_split` | 27.561 | 2756 |
| `ranked_build` | 160.507 | 2906 |
| `report_build` | 83.759 | — |

## Worker-count and schedule checks

On the gestures package from the same Flutter archive, each CLI ran with one, two and four workers, cold cache and embeddings disabled.

| CLI SHA-256 | Workers | Clusters | JSON bytes | JSON SHA-256 |
|---|---|---:|---:|---|
| `0a090db8e2b9eded1c8457bac4db9c00dbe8b2eec9375568402080cab3315506` | 1, 2, 4 | 193 | 284,566 | `233016c48bea137dac2bfb91e71623d2776dc492989c672a9c5bd23bc939bfd7` |
| `042d4e85f3baa69d5ed86f2aeb74a210aabad078e84940355bf047c73f26b92b` | 1, 2, 4 | 193 | 284,566 | `233016c48bea137dac2bfb91e71623d2776dc492989c672a9c5bd23bc939bfd7` |

The index crate passed 31 tests. Its public reassembly test exercises all 12,768 combinations of worker completion order, chunk order and worker assignment for 3 workers and zero through 4 chunks. Reversing worker order and reversing chunk order each caused this test to fail.

## Published extension check

On the macOS arm64 Marketplace VSIX 0.52.1, the bundled language server scanned the four C# files in `crates/deslop-mcp/tests/fixtures/csharp-mcp`. Its bundled MCP server advertised eight tools, returned two ranked clusters, and returned both `Alpha.cs` and `Beta.cs` for the first cluster. The known first-scan failure on a large workspace remains open in [#697](https://github.com/Nimblesite/Deslop/issues/697).

On the six-language fixture the released CLI and LSP agreed on 12 files, 210 analysed lines, 136 duplicated lines and all 6 cluster records. At a 12.8% limit the CLI exited 3, and at 75% it exited 0. The LSP agreed with both decisions. [Verification on #276](https://github.com/Nimblesite/Deslop/issues/276#issuecomment-7481363949)

## Formal verification

The pinned Lean build and axiom checks passed for 23 theorems. They are tied to no shipped code, so they prove nothing about Deslop ([PROOF-GUARD]). Local Kani runs recorded successful verification within their memory ceilings for 11 of 18 harnesses. The remaining harnesses have no recorded pass in this run.

| Verified Kani harness | Wall seconds | Peak RSS (MiB) | Ceiling (MiB) |
|---|---:|---:|---:|
| `disjoint_sets_exact_equivalence_closure` | 101.06 | 1745 | 3072 |
| `disjoint_sets_union_preserves_prior_connectivity` | 20.90 | 861 | 3072 |
| `posting_tail_shortcut_is_sound` | 211.63 | 2511 | 4096 |
| `mostly_shared_min_bound_and_symmetry` | 8.74 | 243 | 512 |
| `prefix_len_for_copy_share_sound` | 6.09 | 285 | 512 |
| `max_disagreements_is_exact` | 19.23 | 398 | 1024 |
| `min_anchor_count_for_floor_exact` | 6.29 | 140 | 1024 |
| `literal_keys_sound_for_real_literal_text` | 33.93 | 878 | 3072 |
| `prefix_shingle_count_sound` | 19.96 | 634 | 1024 |
| `candidate_exists_matches_linear_scan` | 5.70 | 234 | 1024 |
| `transformation_sibling_boundary_sound` | 13.15 | 511 | 2048 |

Outstanding harnesses: `map_chunks_preserves_order`, `copy_families_index_is_exact`, `sets_are_copies_index_is_exact`, `some_pair_copied_across_groups_is_exact`, `index_is_sound_for_every_admitted_pair`, `indexed_walk_matches_brute_force_components`, `class_split_sound_and_separates_same_class`.


CBMC reported probable memory exhaustion for `map_chunks_preserves_order`, `sets_are_copies_index_is_exact`. Both exited 1 without a counterexample. The other 5 outstanding harnesses were interrupted for the deadline. [Verifier bug #698](https://github.com/Nimblesite/Deslop/issues/698)
