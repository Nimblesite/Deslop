# LSP memory and CPU cause register

Every candidate cause of `deslop-lsp` memory growth or CPU burn found while
investigating the 0.52.x leak, with the evidence and the test or proof that
keeps it ruled out. Each entry retains its reproducer and guard. Portable ownership tests run in CI, Lean statement hashes are ratcheted, and macOS allocator probes run on the native release build. Status: ✅ guarded · 🟡 fixed, guard pending ·
🔴 open.

## Confirmed causes

| ID | Cause | Evidence | Fix | Guard | Status |
|---|---|---|---|---|---|
| [LIVE-MEMORY-CAUSE-HISTORY] | Eight full reports stayed alive for delta replay. | Dropping the service released 1,042,818,592 live bytes in the Flutter ownership probe. | `7b77f34c` stores IDs and digests. | Pinned Lean statements in [LiveHistory.lean](../../proofs/LiveHistory.lean), allocator and ownership assertions in [pass_peak.rs](../../crates/deslop-core/tests/memory_live/pass_peak.rs), and nine confirmed editor edits in the [matched controls](../reports/lsp-retention-controls.md). | ✅ |
| [LIVE-MEMORY-CAUSE-ALLOCATOR] | macOS libmalloc kept freed pages charged to the server. | The same candidate released the same live bytes under both policies. Disabling the space-efficient policy reproduced the physical surplus. | `7b77f34c` selects the space-efficient allocator policy at process startup. | [Physical-footprint E2E test](../../crates/deslop-lsp/tests/live/footprint_return.rs) and [matched native controls](../reports/lsp-retention-controls.md). Both memory probes run on the native arm64 release binary before packaging. | ✅ |

## Ruled out

| ID | Candidate | Why it is not the leak | Guard | Status |
|---|---|---|---|---|
| [LIVE-MEMORY-CAUSE-DEPENDENCY] | A recent transport dependency upgrade introduced the observed post-withdrawal footprint. | The footprint failure reproduced across releases spanning both transports. Changing only allocator policy on the same executable restored page return. | [Matched native controls](../reports/lsp-retention-controls.md) pin the post-withdrawal workload. Other dependency paths need their own evidence. | ✅ for this workload |
| [LIVE-MEMORY-CAUSE-LSPKIT-DISPATCH] | `lspkit-server` dispatcher retains requests | Cancellation registry is RAII-released, no result cache (DeslopPi1 audit) | `memory_lsp::lsp_session_returns_heap_to_baseline_after_edits_and_bursts` | ✅ |
| [LIVE-MEMORY-CAUSE-FUNCTION-RUNS] | `Verdicts.function_runs` carried across generations | `CarriedVerdicts::new` drops every `touched` file's keys; `StoreChanges::retire` marks removed files touched; the union is bounded by live records | `memory_live::churn::rotating_edits_across_files_return_the_heap_to_where_it_was`, `large_cluster_body_swaps_…`, `files_that_come_and_go_…` (19/19 green on `95e91fd9`) | ✅ |
| [LIVE-MEMORY-CAUSE-LEDGER-SLACK] | `PairLedger::carry` collects without `shrink_to_fit` | Capacity slack is at most one generation's pairs, not cumulative | same `memory_live` churn tests | ✅ |
| [LIVE-MEMORY-CAUSE-IPC-SUBSCRIBERS] | Disconnected `report/subscribe` clients | Fixed in v0.48.0 (#679) | `memory_lsp::disconnected_subscribers_release_their_receiver_without_a_generation_bump` | ✅ |
| [LIVE-MEMORY-CAUSE-KIND-NAMES] | Node-kind name interner | Fixed (#658); grammar-bounded | `memory_live` churn | ✅ |
| [LIVE-MEMORY-CAUSE-DEPARTED-FILE] | Departed file's signature segment and freshness entry | Fixed (#663) | `memory_live` churn | ✅ |

## Open: CPU

| ID | Candidate | Evidence | Status |
|---|---|---|---|
| [LIVE-CPU-CAUSE-COLD-PASS] | Cold pass on a large Flutter tree burns many cores for minutes | Not a regression: on the 198-file upstream Material slice, without `MallocStackLogging`, nice'd and one server at a time under machine load 60–80, `target/release/deslop-lsp` (`d2d59ad8`) went idle after ~266 s wall and 5 min 56 s CPU (footprint 190.8M, peak 874.8M); v0.43.0 had not gone idle after 10 min elapsed (sampled at ~290% CPU; its cumulative CPU time was not read). The claim is elapsed time to idle only. The earlier 20-minute flutter figure was profiler overhead | ✅ ruled out as an elapsed-time regression |
| [LIVE-CPU-CAUSE-EDIT-PASS] | Every queued `didChange` ran its own full pass | RED `870bdd69`: 12 queued edits ran 12 passes (limit 4); fixed by `d2d59ad8` coalescing. Worker refill could extend one dispatch past the queue capacity. `d62ded9a` caps each dispatch, with a regression covering every queue occupancy and the ordered remainder; guard `open_buffers::coalescing::queued_did_change_burst_coalesces_passes_while_preserving_final_version` GREEN | ✅ |
| [LIVE-CPU-CAUSE-DELTA-RESTAR] | A one-line edit re-starred unchanged peers in shared LSH buckets | RED `c64b93e4`: `lsh_scanned` 6,620 (3 peers) → 23,036 (12 peers); `820f0b10` avoided redundant edge updates but still inspected every peer. Counting each inspection reproduced the same scaling. `0bd02e1b` groups changed records by band key and visits only those records on the unchanged-centre path. The separate signature-discovery pass still scans the corpus; guard `live_edit_cost::editing_a_file_in_a_shared_bucket_does_not_scale_lsh_scans_with_unchanged_peers` GREEN | ✅ |
| [LIVE-CPU-CAUSE-DOUBLE-SAVE] | A save is analysed by the watcher and again by `didChangeWatchedFiles` | The second event re-parses one file, finds identical source bytes and returns `Untouched`: no render; guarded by `issue_299_no_op_pass_skips_rerender::unchanged_analysed_file_does_not_publish_new_generation` | ✅ |

## Report-size coverage

The `memory_live` and `memory_lsp` heap-steady tests run on three-to-five-file
C# fixtures, so a cost that scales with report size (eight retained reports of
a few KB) sits under their 16 KiB allowance. [LIVE-MEMORY-CAUSE-HISTORY] escaped
that way. The history test now files varying schema, occurrence and literal payloads through two full windows. One retained field exceeds the total heap budget. It also checks that the service releases each input report immediately, including replacements under the same generation.

## Independent red/green check

DeslopClaude3 re-ran both macOS gates on 2026-12-09, one server at a time:

| Gate | Released 0.52.2 `deslop-lsp` | Fixed `target/release/deslop-lsp` (`7b77f34c`) |
|---|---|---|
| `scripts/reports/lsp_report_history.py` | FAIL: live growth 1,381,600 B, budget 278,122 B | PASS: live growth 79,376 B, budget 278,128 B |
| `scripts/reports/lsp_heap_return.py` | FAIL: 56,251,680 live bytes released, 86,360,256 physical bytes above baseline | PASS: 52,703,232 live bytes released, 1,458,392 physical bytes above baseline |

After both CPU fixes, `memory_live` stays 20/20 green (DeslopClaude3 re-run on `d2d59ad8`).
