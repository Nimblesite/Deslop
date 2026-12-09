# macOS Deslop LSP memory across saves

Two mechanisms raise memory use. The editor keeps eight previous full analysis reports for delta requests, which kept almost 1 GiB of live allocations on a large Flutter input. Separately, macOS malloc keeps empty dirty or swapped pages charged to the server after analysis frees its allocations. The original editor session was not captured.

## Who owns the live memory in the editor

An isolated VS Code instance activated the installed 0.52.2 VSIX with its bundled LSP. It analysed 1,046 files from a Git archive of upstream Flutter’s `packages/flutter/lib` and `packages/flutter_tools/lib`, then saved edits in `button.dart`. The verified child environment included `MallocSpaceEfficient=1`. The table samples client report revisions, which can overlap further work on the server. The run stopped after six saves to free CPU on the shared host.

| Saves | Client report revision | Physical MiB | Live malloc MiB |
|---:|---:|---:|---:|
| 0 | 1 | 715.3 | 727.9 |
| 1 | 2 | 719.2 | 664.7 |
| 2 | 3 | 1010.1 | 976.7 |
| 3 | 4 | 1133.3 | 1108.5 |
| 4 | 5 | 1280.6 | 1240.3 |
| 5 | 6 | 1269.9 | 1204.7 |
| 6 | 7 | 1549.4 | 1503.9 |

The released server wrote a 122,879,468-byte report with 15,347 visible clusters. On each committed editor change, `commit_change` passes the outgoing `Arc<Report>` to `LiveService::remember_snapshot`. History retains up to eight distinct reports with their owned vectors and strings. This cap bounds the count but sets no byte limit. [Editor change handling](../../crates/deslop-lsp/src/backend_changes.rs) · [Report history](../../crates/deslop-core/src/live/api.rs)

To isolate ownership, a separate process loaded that same cached report into Deslop’s `Report` type and kept one template for the entire experiment. For each successive generation it cloned the template and moved the sole strong reference into the real `LiveService::remember_snapshot`. Weak references counted which generations survived. The process paused for `heap -s` between operations. Dropping the service released every historical report while the template remained live.

| Operation | Previous reports still live | Live malloc bytes |
|---|---:|---:|
| Template only | 0 | 159,639,424 |
| File generation 1 | 1 | 289,992,080 |
| File generation 2 | 2 | 420,344,352 |
| File generation 8 | 8 | 1,202,458,016 |
| File generation 9 | 8 | 1,202,458,720 |
| File generation 10 | 8 | 1,202,459,360 |
| Drop the service | 0 | 159,633,104 |

The eight retained reports cost 1,042,818,592 live bytes. Generations nine and ten evicted earlier reports as intended. The measured retention and the temporary memory used to compute a new report are distinct. [Report structure](../../docs/models/live-ipc.td)

The black-box regression drives nine same-length edits on Deslop’s own source and checks that the delta from eight edits ago is still available. On the released VSIX each report serialized to about 139,053 bytes. Measured result: `FAIL: live growth 1,367,600 B, two-report budget 278,108 B`. The allowance of two whole serialized reports leaves room for changes to the index and delta metadata. [Regression probe](../../scripts/reports/lsp_report_history.py)

## Released binary and matched one-file controls

One fresh instance analysed a single probe. A second analysed the same probe alongside an archive of Deslop source, processed nine saved changes, then analysed the same single-file input as the fresh instance. The test verifies the file count through the LSP and measures both live malloc bytes and kernel physical footprint. Only the allocator policy changes within each pair.

| Binary | Malloc policy | Files loaded | Fresh physical bytes | Live bytes after saves | Live bytes after removal | Physical bytes after removal | Physical surplus | Test |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| VSIX 0.52.2 | Default | 353 | 4,293,064 | 56,841,904 | 742,800 | 90,276,512 | 85,983,448 | FAIL |
| VSIX 0.52.2 | Space-efficient | 353 | 3,260,872 | 56,842,032 | 743,408 | 6,079,040 | 2,818,168 | PASS |
| Symbolized candidate | Default | 353 | 4,506,056 | 53,298,080 | 753,984 | 123,962,040 | 119,455,984 | FAIL |
| Symbolized candidate | Space-efficient | 353 | 3,457,456 | 53,299,616 | 755,520 | 5,489,192 | 2,031,736 | PASS |

All four runs inherited the editor’s `MallocNanoZone=0`. Removing that variable also reproduced the failure. Apple’s `MallocSpaceEfficient=1` was the sole intervention within each pair. Kernel measurements can fluctuate as the OS reclaims pages.

## Where the retained bytes went

After removing 198 archived upstream Flutter files from a 199-file run, live allocations fell from 193,865,888 to 2,720,256 bytes. The kernel still counted 1.3G of physical footprint. The same post-removal VM map identifies whole empty allocator regions that remained dirty or swapped.

| Empty region class | Dirty | Swapped |
| --- | ---: | ---: |
| `MALLOC_SMALL (empty)` | 846.7M | 61.7M |
| `MALLOC_LARGE (empty)` | 274.3M | 49.2M |

On the smaller Deslop corpus, VM allocation stacks for empty regions included 7 from Tree-sitter reductions and 1 from new parser leaves via `ts_malloc_default`. Other VM stacks entered Apple’s `xzm_segment_group_alloc_segment` and `xzm_malloc_large_huge`. A region allocation stack identifies the original requester, including when all of its objects have since been freed.

The largest live malloc stack after nine saves was `pipeline::corpus` → `SignatureSegment::from_signatures` → `shrink_to_fit`, accounting for 39,120,256 bytes in 344 allocations. The cold profile showed the same count and size. After removal, the entire live heap was 837,184 bytes and `leaks` reported zero unreachable bytes in that capture.

The space-efficient xzone policy changes several reclamation and caching settings. Disabling just the large cache reduced the footprint in a separate run while leaving more surplus than enabling the full policy. [Apple libmalloc source](https://github.com/apple-oss-distributions/libmalloc/blob/c49dafa25f1efe8607701ae6014a663ad2ee437f/src/xzone_malloc/xzone_malloc.c#L8576)

## Repeated edits on a constant corpus

The candidate analysed the 198 Dart files in the upstream Flutter Material library at `67323de285b00232883f53b84095eb72be97d35c`. Each disk save replaced one short function in `button.dart`. Each sample followed the running and idle notifications. The table shows physical and live memory in MiB.

| Saves | Default physical | Default live | Space-efficient physical | Space-efficient live |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 523.9 | 188.5 | 187.0 | 185.0 |
| 1 | 545.2 | 185.9 | 171.1 | 181.7 |
| 3 | 267.5 | 188.7 | 190.5 | 181.7 |
| 6 | 553.6 | 199.3 | 205.7 | 181.8 |
| 9 | 819.9 | 188.1 | 203.4 | 181.8 |
| 12 | 550.8 | 194.3 | 205.2 | 181.8 |

At save nine, `vmmap` recorded 522.9M of default-zone fragmentation, up from 154.3M before editing. The live heap was 188.5 MiB before editing and 188.1 MiB at save nine. By save twelve the footprint had fallen again.

An editor-protocol run on the Deslop corpus sent `didOpen` and 16 `didChange` messages. The live heap reached 55,712,048 bytes after eight edits and 55,713,424 after sixteen, a difference of 1,376 bytes. The editor path remembers eight report generations for delta requests. The disk watcher takes a different path. [Editor changes](../../crates/deslop-lsp/src/backend_changes.rs) · [Report history bound](../../crates/deslop-core/src/live/api.rs)

## Reproduce the regressions

The test ran on macOS 26.7.1 arm64 with 36 GiB RAM. The first two commands reproduce the history and physical-footprint failures on the named VSIX. The final command enables the allocator control for the footprint test. Inputs come from Deslop Git objects. The test reads `footprint --noCategories -f bytes` and `heap -s`. The separate allocation-site profile enabled `MallocStackLogging=lite` and used `malloc_history -allBySize`, `vmmap -stacks` and `leaks`.

```sh
binary="$HOME/.vscode/extensions/nimblesite.deslop-live-0.52.2-darwin-arm64/bin/darwin-arm64/deslop-lsp"
python3 scripts/reports/lsp_report_history.py --binary "$binary" --revision cba6d99a
env -u MallocSpaceEfficient MallocNanoZone=0 python3 scripts/reports/lsp_heap_return.py --binary "$binary" --revision cba6d99a
MallocNanoZone=0 MallocSpaceEfficient=1 python3 scripts/reports/lsp_heap_return.py --binary "$binary" --revision cba6d99a
```

- VSIX 0.52.2 SHA-256 `062b0294c473fe4d2437a43ffac069b1c5a5b7833863ade2b36c57f1b3aef969`.
- Symbolized candidate SHA-256 `cab93c15b7d5e574e7087fd46d96c42d5db1d3f373bc747755202a9cf773bc48`.

PR #699 removed mimalloc in v0.52.2. The team observed excess physical footprint on older releases too. Apple’s `heap` cannot enumerate every Rust allocation in a mimalloc build. Those releases require a different allocator profiler for live-heap comparisons. No single introducing PR has been demonstrated. [PR #699](https://github.com/Nimblesite/Deslop/pull/699)
