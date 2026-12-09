# LSP memory and CPU cause register

Every candidate cause of `deslop-lsp` memory growth or CPU burn found while
investigating the 0.52.x leak, with the evidence and the test or proof that
keeps it ruled out. A cause leaves this register only when a test or a Kani
proof guards it in `make ci`. Status: ✅ guarded · 🟡 fixed, guard pending ·
🔴 open.

## Confirmed causes

| ID | Cause | Evidence | Fix | Guard | Status |
|---|---|---|---|---|---|
| [LIVE-MEMORY-CAUSE-HISTORY] | `LiveService` kept 8 full `Arc<Report>`s for `report/delta` | 1,046-file Flutter VSIX: 8 reports held 1,042,818,592 live bytes (OspreyCodex23 probe); released VSIX grew 1,367,600 B on nine ~139 KB reports | `7b77f34c` compact delta baselines | `scripts/reports/lsp_report_history.py` (`9de042b9`) GREEN after fix (+81 KB); Rust test pending | 🟡 |
| [LIVE-MEMORY-CAUSE-ALLOCATOR] | macOS libmalloc keeps freed pages charged (empty `MALLOC_SMALL`/xzone segments) | Material 198 files: live heap 188.5→188.1 MiB while fragmentation 154→523 MiB over 9 saves; flutter HEAD idle 1.35 GB live vs 3.2 GB footprint | `7b77f34c` re-exec with `MallocSpaceEfficient=1` | `crates/deslop-lsp/tests/live/footprint_return.rs` (`489e7cb4`), `scripts/reports/lsp_heap_return.py` GREEN after fix (+1.98 MB vs +88–119 MB) | 🟡 |

## Ruled out

| ID | Candidate | Why it is not the leak | Guard | Status |
|---|---|---|---|---|
| [LIVE-MEMORY-CAUSE-DEPENDENCY] | A dependency version (`tower-lsp` → `lspkit-server` 0.11, `tokio` 1.54, `crossbeam`) | Live heap is flat across saves at HEAD; the growth is allocator slack and report history, both in Deslop code. The 14-release bisect (v0.43.0 → HEAD, tower-lsp and lspkit alike) fails the footprint gate on every release | `footprint_return.rs` covers whichever transport ships | ✅ by bisect |
| [LIVE-MEMORY-CAUSE-LSPKIT-DISPATCH] | `lspkit-server` dispatcher retains requests | Cancellation registry is RAII-released, no result cache (DeslopPi1 audit) | `memory_lsp::lsp_session_returns_heap_to_baseline_after_edits_and_bursts` | ✅ |
| [LIVE-MEMORY-CAUSE-FUNCTION-RUNS] | `Verdicts.function_runs` carried across generations | `CarriedVerdicts::new` drops every `touched` file's keys; `StoreChanges::retire` marks removed files touched; the union is bounded by live records | `memory_live::churn::rotating_edits_across_files_return_the_heap_to_where_it_was`, `large_cluster_body_swaps_…`, `files_that_come_and_go_…` (19/19 green on `95e91fd9`) | ✅ |
| [LIVE-MEMORY-CAUSE-LEDGER-SLACK] | `PairLedger::carry` collects without `shrink_to_fit` | Capacity slack is at most one generation's pairs, not cumulative | same `memory_live` churn tests | ✅ |
| [LIVE-MEMORY-CAUSE-IPC-SUBSCRIBERS] | Disconnected `report/subscribe` clients | Fixed in v0.48.0 (#679) | `memory_lsp::disconnected_subscribers_release_their_receiver_without_a_generation_bump` | ✅ |
| [LIVE-MEMORY-CAUSE-KIND-NAMES] | Node-kind name interner | Fixed (#658); grammar-bounded | `memory_live` churn | ✅ |
| [LIVE-MEMORY-CAUSE-DEPARTED-FILE] | Departed file's signature segment and freshness entry | Fixed (#663) | `memory_live` churn | ✅ |

## Open: CPU

| ID | Candidate | Evidence | Status |
|---|---|---|---|
| [LIVE-CPU-CAUSE-COLD-PASS] | Cold pass on a 1.4k-file Flutter tree runs 7+ cores for 20+ minutes | Measured under `MallocStackLogging`, which inflates cost; unmeasured without it against v0.43.0 | 🔴 |
| [LIVE-CPU-CAUSE-EDIT-PASS] | Every `didChange` runs a full incremental pass under the session lock, with no debounce | Same design in v0.43.0; per-pass cost at HEAD on large repos unmeasured | 🔴 |
| [LIVE-CPU-CAUSE-DOUBLE-SAVE] | A save is analysed by the watcher and again by `didChangeWatchedFiles` | The second event re-parses one file, finds identical source bytes and returns `Untouched`: no render; guarded by `issue_299_no_op_pass_skips_rerender::unchanged_analysed_file_does_not_publish_new_generation` | ✅ |

## Guard gap

The `memory_live` and `memory_lsp` heap-steady tests run on three-to-five-file
C# fixtures, so a cost that scales with report size (eight retained reports of
a few KB) sits under their 16 KiB allowance. [LIVE-MEMORY-CAUSE-HISTORY] escaped
that way. Every retention guard needs a variant whose report is large enough
that one retained copy exceeds the allowance.
