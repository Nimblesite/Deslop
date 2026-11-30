# Osprey recovery and comparison responsiveness

## [LANG-CAND-OSPREY-RECOVERY]

An unfinished declaration must not remove findings for intact neighboring functions. Reproduce through the CLI against the existing Osprey ML fixture, asserting the exact clone, both paths, source ranges, occurrence count, bucket and rank. Follow the accuracy quarantine in `AGENTS.md` before implementing recovery; accepting error-containing ASTs indiscriminately is not a grammar fix.

- [x] Locate the whole-file rejection in `crates/deslop-core/src/lang/osprey.rs`.
- [x] Confirm the new black-box test fails against the original implementation: expected one intact clone cluster, reported zero.
- [x] Quarantine the defective rejection and confirm the test fails at the quarantine; the clean baseline passes the same cluster, range, bucket and rank assertions first.
- [x] Obtain acknowledgment required by the accuracy quarantine and fix-bug skill (user goal, 2026-11-08).
- [x] Repair the upstream Osprey grammar with construct-specific fixtures and update the pin. The ML scanner placed the zero-width `_dedent` after following blank lines, so `describe` spanned `[0..85]`. The Osprey team fixed it as Nimblesite/osprey#374 (`e82980cf1`, DEDENT ends at the block's last line break); the fix was verified unchanged. The current pin is upstream main `093f04242c7d8b2f56d8d5051dd813b9e9d280f3`, whose grammar directories are byte-identical to the fixed revision; validation is tracked in [the pin plan](osprey-grammar-pin.md).
- [x] Implement recovery without inventing matches inside erroneous syntax: `osprey.rs::intact_root` keeps only error-free top-level declarations; a file with no intact declaration stays a visible skip.
- [x] Verify the real LSP edit/recovery cycle and run required gates: `make test` green at b4d08e0e, Osprey VSIX suite 5/5, dev VSIX installed.

## [VSIX-PAIR-COMPARE]

`clients/vscode/src/commands/compare.ts::openCompareDiff` awaits `measurePair` before invoking `vscode.diff`; the client request in `clients/vscode/src/compare/title.ts` has no bounded wait. Pair evidence therefore blocks the source comparison. The comparison should show both occurrence ranges while the engine measurement remains pending, then show the engine's exact pair verdict without losing the selected ranges.

Completed duplication analysis does not avoid this request: `PipelineSession::measure_pair` reparses the two files, regenerates candidate anchors across the workspace through `comparison_anchor_pairs`, constructs fresh measurement indices, and requests fresh embeddings when a provider is active. These are confirmed code paths; their individual contributions to the observed latency have not yet been measured.

- [x] Identify the engine request on the diff opening path.
- [x] Reproduce repeated discovery with the real engine after report completion: `completed_discovery_is_reused_by_repeated_pair_comparisons` asserts the engine's endpoint echoes and admitted verdict for three requests, including reversal, then fails because discovery ran four times instead of once.
- [x] Confirm the failure with the user as required by the invoked skill (user goal, 2026-11-08).
- [x] Implement and verify responsive comparisons and truthful verdicts: pair comparisons reuse completed discovery's exact-copy anchors (`session/anchors.rs`), so `completed_discovery_is_reused_by_repeated_pair_comparisons` sees one discovery across three requests and the Osprey suite asserts each title is the engine's verdict.

## [VSIX-PAIR-COMPARE] Osprey pair comparison suite

`clients/vscode/src/test/osprey/osprey-pairs.e2e.test.ts` (launch label `osprey`, fixture `src/test/fixtures/osprey-pairs`) and `crates/deslop/tests/cli/detection/osprey_vocabulary.rs` (fixture `osprey-renamed-handlers`) drive both Osprey flavors through the real engine.

- [x] Workspace reports 6 files, 0 skipped; identical `.osp` and `.ospml` copies compare as byte-identical with equal documents.
- [x] Assertions follow the spec: `drafts.osp`/`notes.osp` keep 5 names, rename 8 and preserve no literal, so [FUSED-CONTENT-GATE-RENAME] refuses the aligned pair, and [FUSED-SHARED-SUBTREE-CORE] ("if the core is not a copy the wider view cannot be one") refuses the lopsided window `drafts [51..380]` vs `notes [0..298]` in both orders.
- [x] 🛑 Accuracy quarantine. The lopsided window was admitted through the shared-subtree rescue: its aligned core passed `pair_rename_is_consistent` because `PairScope::core` excused it from the vocabulary clause. The spec justifies the excusal by saying the rescue's overlap and token floors vouch for vocabulary, but both floors measure `__ident__`-collapsed kinds (pipeline.md, fused.md "The token echo is shape evidence too"), so they cannot. The excusal in `content/rename/consistent.rs` is replaced by a panic; `osprey_vocabulary` fails at it.
- [x] Spec decision, then a fresh implementation: a core is excused from the vocabulary clause unless aligned literal positions exist and none affirms ([FUSED-SHARED-SUBTREE-CORE], `content/rename/consistent.rs`); `python-type3` keeps its `0`s, the Osprey handlers preserve nothing. Corpus score gate PASS, zero judged pairs wrong.
- [x] The fix exposed `dart-type3`'s one-line increments as a shape-only family published beside the method pair: informational families were subsumed apart from the clones. Clone and shape-only views are now one ranked set ([PIPELINE-CLUSTER-SUBSUME]); `type3_enclosing_method` is green in every language.
- [x] Suite re-run against the fixed engine: Osprey 5/5, workspace 550 passing. The lopsided window's refusal reason is the LSH-only guard (structural 0.77 and token 0.78 clear the rescue floors, so only the refused core stops the rescue; unrescued, 0.78 is below the LSH-only 0.90 floor, and `content_ok` is true).
- [x] Dev VSIX packaged and installed into every VS Code profile (`0.0.0-dev`), carrying the CPU fix. Measured without any window: `scripts/reports/idle_churn.py --churn scoping` writes `osprey.toml`/`.gitignore`/`.ignore` inside excluded `target/`; 0.40.1 holds ~102% of a core during and after the churn, HEAD stays near 1% with an unchanged report (`docs/reports/idle-cpu-scoping-churn.md`).
