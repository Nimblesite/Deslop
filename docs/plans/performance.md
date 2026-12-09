# Performance and resources — remaining work

Two work streams: the full Flutter corpus within its ceilings, and the lspkit scaffolding swap with its leak proofs. Per-repo ceilings live only in `corpus/flutter.json` and are enforced by the corpus harness.

## Flutter analyzer performance [PERF-FLUTTER-TODO]

The analysis of `flutter/flutter` 3.38.9 (`67323de`) once died at 30 minutes in shared-subtree rescue after a 15-minute corpus build and a 14.6 GB peak. The corpus build is fixed (15 m 28 s → 3 m 32 s), the ranked-build stall is fixed ([PIPELINE-CLUSTER-SUBSUME-FILESET]), and the run now completes. The 26 August cold run took **51 minutes**:

| Stage | Time | Share |
|---|---:|---:|
| Shared-subtree rescue | 21 m 04 s | 41% |
| Ranked cluster build | 9 m 44 s | 19% |
| Verbatim noise split | 6 m 48 s | 13% |
| Report model build | ~4 m 51 s | 10% |
| Corpus build | 3 m 32 s | 7% |
| Structural family split | 2 m 18 s | 5% |
| Candidate pairs | 1 m 11 s | 2% |
| Report rendering | ~1 m 08 s | 2% |

The rescue is bounded by tree alignment, not pair volume: 4,150,168 candidates scanned, 2,241,176 eligible, 856,990 Zhang–Shasha alignments after the kind-multiset bound refuses 1,064,216. The ranked build measures 16 M occurrence pairs but aligns only 69,489; its long tail is a few very wide clusters whose O(k²) signal measurement runs on one worker (≈4.4× parallelism on 14).

This list defines required outcomes, not implementation techniques.

### Definition of done [PERF-FLUTTER-TODO-DONE]

- [ ] Preserve all curated precision, boilerplate-ranking, data-table, confidence and scan-scope guarantees.
- [ ] Demonstrate the result applies to the current release binary, not a stale or locally modified one.
- [ ] Demonstrate the result is repeatable under controlled conditions.
- [ ] Keep diagnostic logging useful and bounded for the full Flutter workload.
- [ ] Close only after the full Flutter report is produced inside both wall-time and memory ceilings with all accuracy checks passing.

### Trustworthy measurements [PERF-FLUTTER-TODO-MEASURE]

- [ ] Establish an uncontaminated result for the known-good `f92300e` revision.
- [ ] Record wall time, CPU time, peak working set, completion status and report identity for both revisions, repeated enough to separate regression from variance.
- [ ] Identify the first revision at which each independently observed regression appears.

### Corpus build [PERF-FLUTTER-TODO-CORPUS]

- [ ] Quantify work by language for every corpus-build substage.
- [ ] Quantify exact-node, synthetic-window, token-derived and fallback signature populations separately, and the nodes and tokens visited to produce them.
- [ ] Resource use scales predictably with file, AST-node, fingerprint and signature counts.
- [ ] Preserve support for pathologically deep but valid source files.

### Candidate-pair amplification [PERF-FLUTTER-TODO-PAIRS]

- [ ] Record LSH bucket counts and size distribution; identify which fingerprint classes, languages, files and shapes produce the largest collision populations.
- [ ] Record raw, duplicate and unique LSH pair emissions, policy-admitted candidates and final candidate objects separately, and compare each with `f92300e`.
- [ ] Determine how much of the pair population comes from sibling-window signatures and from newly represented operator or normalization tokens.
- [ ] Bound the resident pair population below the memory budget. Landed: slim packed-key set and per-axis evidence map; the first-seen-keys shard gate for parallel construction is designed but unwired.
- [ ] Preserve every candidate required for curated recall and confidence guarantees.

### Shared-subtree rescue [PERF-FLUTTER-TODO-RESCUE]

Still 41% of the budget; the ordered LCS bound ([FUSED-SHARED-SUBTREE-BOUND-ORDER]) only reaches pairs the multiset bound let through.

- [ ] Record how many candidates satisfy each eligibility condition, and the endpoint-size and alignment-work distributions.
- [ ] Determine whether the expensive population is materially larger than at the feature's acceptance fixtures.
- [ ] Preserve all recall cases that require the rescue.

### Ranked build and report model [PERF-FLUTTER-TODO-REPORT]

- [ ] Break the ranked build's long tail: one very wide cluster's O(k²) signal measurement runs on one worker.
- [ ] Instrument the report model build — nearly five minutes between the last pipeline stage event and the bucket distribution, with no stage records.

### Memory

The rules memory work must keep are specified in [PERF-FLUTTER-TODO-MEMORY] (`docs/specs/pipeline.md`).

- [ ] Record logical element counts and allocated capacity for the dominant retained collections.
- [ ] Identify data whose lifetime exceeds its last required use, and data retained in more than one representation at once.
- [ ] A peak-memory budget per major stage whose combined maximum stays below the per-repo ceiling. (A file-backed `SignatureLookup` was deleted rather than wired: the banding and pair-gate consumers read signatures ~10⁸ times per run, too hot for disk.)
- [ ] Peak memory within budget in both normal and diagnostic logging modes.
- [ ] Memory returns to a steady state after each analysis in long-running sessions.
- [ ] Shrink steady-state live-session footprint beyond leak-free baseline (not a bug, optimisation opportunity per [LIVE-SCHEDULER-HEAP-RETURN]): halve `[u64; 128]` MinHash signatures (e.g. `u32`) and trim idle incremental pair-reuse state so multi-window VS Code sessions use substantially less RAM (target <500 MB on `osprey`, <250 MB on `Deslop`).
- [ ] Memory improvements remove nothing ranking, rendering or incremental updates need.

### Observability [PERF-FLUTTER-TODO-OBSERVABILITY]

- [ ] Debug logging does not materially change the performance conclusion of the workload being diagnosed.

### Correctness while performance changes [PERF-FLUTTER-TODO-ACCURACY]

- [ ] Every curated byte-identical Flutter duplicate stays visible with all expected occurrences.
- [ ] Framework-mandated Flutter scaffolding never displaces genuine duplication at the top.
- [ ] Data tables follow their detection-time visibility rule; every survivor keeps unmodified mass.
- [ ] Type-2 and Type-3 admission guarantees stay live for their exact curated endpoints.
- [ ] Cross-file and same-file behaviour matches the documented rescue contract.
- [ ] Incremental and full analyses agree on the same final corpus state.
- [ ] Any false positive, false negative, changed occurrence set or unexplained ranking change fails the performance change.

### Enforcement [PERF-FLUTTER-TODO-GATE]

- [ ] Fail when required provenance or resource measurements are missing.
- [ ] Band the visible-cluster total (e.g. ±20% of a captured baseline) purely to catch a scoring collapse, never to pin a figure.
- [ ] Keep performance failures distinct from accuracy, scope and determinism failures in test output.

### Documentation [PERF-FLUTTER-TODO-DOCS]

- [ ] Replace stale Flutter timing and memory claims with controlled measurements, with exact corpus and binary provenance, distinguishing measured facts, inferred causes and open hypotheses.
- [ ] Document cold-run and warm-run expectations separately.
- [ ] Record the confirmed regression points relative to `f92300e`, the final stage-by-stage time/memory/cardinality breakdown, and the accuracy evidence behind each shipped change.

## lspkit adoption [LSPKIT-ADOPT-SCOPE]

`deslop-lsp` runs on `lspkit-server` (pinned in `Cargo.toml`) in place of `tower-lsp`; framing, dispatch and cancellation are lspkit's. All five lspkit leak classes have a Deslop proof test ([LSPKIT-ADOPT-LEAKS] in [lsp.md](../specs/lsp.md)), `FileRegistry` is bounded, and node-kind interning is per process ([LIVE-SCHEDULER-HEAP-STEADY]). Still Deslop's own, in [repo-index](../repo-index.md) migration-table order: the live watcher and scheduler, the MCP server and tool registry, the config loader, tracing setup. Analysis code stays in Deslop.

- [ ] Replace the remaining scaffolding piece by piece; each replacement deletes the Deslop code it replaces in the same change.
- [ ] Re-run every leak test against the lspkit-backed code.
- [ ] `scripts/reports/edit_cost.py` and `scripts/reports/idle_churn.py` before and after each replacement; resident memory and CPU per edit must not rise.
- [ ] `scripts/compare-versions.sh <last release> HEAD` after the last replacement: the swap moves no judged pair.
- [ ] Retire `deslop-lsp/src/client/pending.rs` once lspkit ships a handle for server-to-editor requests, an id-resolvable sidecar correlator and `Display` on its JSON-RPC error (logged upstream; Deslop does not work around them).

Gates: a leak test red in the released lspkit, or a Deslop leak test red against lspkit-backed code, blocks adoption.
