# Clients — remaining work

VS Code extension, JetBrains plugin, the LSP ↔ client wire, and MCP acceptance work. Specs are the source of truth: [vsix.md](../specs/vsix.md), [jetbrains.md](../specs/jetbrains.md), [lsp.md](../specs/lsp.md), [mcp.md](../specs/mcp.md). Clients stay thin: detection, mass ranking, report schema, severity and pair comparison stay in Rust.

## VS Code extension

- [ ] **Selected-cluster synchronisation** — one `selectedClusterId` signal locks the editor caret, Top Offenders tree, cluster webview and bubble together: `deslop.openCluster` and an in-clone caret both `TreeView.reveal(..., { select: true, focus: false })` the matching row (needs `getParent` for every grouping mode); the tree never steals the caret ([VSIX-CLUSTER-SYNC]). E2E across cluster/file/folder modes and on retraction ([VSIX-CLUSTER-SYNC-TESTS]). Issue [#178](https://github.com/Nimblesite/Deslop/issues/178).
- [ ] **Server-side occurrence columns** — add `start_col`/`end_col` to `ReportOccurrence` in [live-ipc.td](../models/live-ipc.td), computed in the LSP, so the webview and `locations.ts` need zero file reads. Ripples into every renderer's E2E snapshots; a self-contained change.
- [ ] **Close #129** (diagnostics scope): `deslop.diagnostics.scope` ships; verify on the released VSIX and document the test on the ticket.

### Coverage of the shipped artifact — #440

> **The extension-host coverage number must describe `dist/extension.js` — the code that ships — measured by the run that proves the suite passes.** Spec: [vsix.md §VSIX-TESTING-COVERAGE](../specs/vsix.md#vsix-testing-coverage).

The desktop extension host writes no V8 profile for extension code, so the interim gate compiles Istanbul counters into `out/**` (`scripts/instrument-out.mjs`, `src/test/coverage-dump.ts`, `scripts/extension-coverage.mjs`; 87.6% across 43 modules). It measures `out/**`, not the bundle, and scores bundle-only activation paths as zero. A Testing API run (`vscode.tests.createTestController` + `TestRunProfileKind.Coverage`) instruments the loaded bundle and closes both gaps.

**Blocker first:** the host loads `dist/extension.js` while unit suites import `out/`, so two module instances exist. Under a shared module, `command-impls.unit.test.ts` (`activation keeps VSIX commands separate from namespaced LSP commands`) fails: `deslop.lsp.refreshReport` is never registered, suggesting the language client does not start from that entry. If so, the test is right and the migration is wrong until understood.

- [ ] Diagnose that failure under a shared module; do not modify the test until the cause is known.
- [ ] Flip `main` to `./out/extension.js`, run without `bail`, record every failure, and classify each as *assertion encodes the split* (strengthen it) or *real divergence* (fix the product or stop).
- [ ] Test-build-only controller ([VSIX-BUNDLE]); existing suites as `TestItem`s; a Run profile passing exactly the current test count; a Coverage profile reporting `dist/extension.js`.
- [ ] Point `make _vsix-coverage` at it; map bundle coverage to `src/**/*.ts` through the sourcemap with the module set asserted equal to the bundle's `sources`; keep the fail-closed guards (no coverage, empty table, module mismatch).
- [ ] Record the new number, then set `vsix.extension_threshold` to it, explaining any drop (different artifact).
- [ ] Once green in CI: delete the interim scripts and `istanbul-lib-instrument` if unused; update the spec and [release-audit.md](../release-audit.md); report on #440 without closing it.

Never lower a floor or weaken an assertion to fit the harness; a suite that did not run is not a pass ([VSIX-SUITE-EXECUTES]).

## JetBrains plugin

One LSP4IJ artifact (`deslop-lsp4ij`), `since-build = 243`, Java 21 toolchain. Landed: LSP diagnostics and Problems entries, the **Deslop** tool window (JCEF HTML report, Refresh, `Tools → Deslop: Open HTML Report`), descriptor, report-panel, live-refresh and real-binary contract tests. Kotlin never infers pair evidence, never ports the VSIX webviews, and never parses hover markdown.

Parity gaps, in priority order:

- [ ] **Copy Context For AI** and the copy family (`copyHumanLocation`, `copyClusterLocations`, `copySourceSnippet`) on the editor and every tree row — the AGENTS.md hard rule.
- [ ] Top Offenders tab over `deslop/reportGet` order, with grouping (cluster/file/folder), sort, split-by-language and collapse/expand/refresh ([VSIX-TOP-OFFENDERS-*]).
- [ ] Duplication metrics tab (`RepoMetrics.per_file`) and Session tab (`deslop/analysisState`).
- [ ] Navigation to occurrences (go to, open canonical, reveal, open all, open worst cluster); a neutral cluster detail view with identity, membership, canonical extent, mass and rank only.
- [ ] Native rich hover fed by a custom LSP method.
- [ ] Explicit two-occurrence compare in the IDE diff viewer, rendering endpoint-keyed evidence compactly.
- [ ] Embedding model picker over `deslop/embeddingListModels` / `deslop/embeddingSetModel`, with non-blocking refresh progress.
- [ ] IDE settings page for the `deslop.*` contract (launch is `.deslop.toml`-driven today, embeddings forced off).
- [ ] Severity-by-kind colours, selected-cluster synchronisation, live bubble; verify code-lens `jumpToNextOccurrence` round-trips.
- [ ] **Full-IDE E2E** (Starter framework or project-backed `BasePlatformTestCase`, once the slim-classpath SVG-indexing gap is resolved): launch Android Studio / IntelliJ with the plugin and bundled `deslop-lsp` against a duplicate fixture; assert native diagnostics, code lens and the settings-derived LSP arguments. No fake LSP.

## tdbin across the LSP ↔ client boundary — [LSP-WIRE-TDBIN]

> **Every `deslop/*` payload between `deslop-lsp` and an editor client is one framed tdbin message generated from `docs/models/live-ipc.td`. No JSON payload body, no hand-written codec, no fallback.**

Why: `deslop/reportChanged`/`reportGet` carry the whole report each pass, which is why [LSP-WIRE-BUDGET] caps occurrences at 100. tdbin is schema-known, packed and verified on decode. The VSIX ships lock-step with its binaries, so the cut is one change.

Decisions: the envelope stays JSON-RPC, each `deslop/*` param/result/notification becoming `{ "tdbin": "<base64 framed packed message>" }`; framed `TDB1` with `PACKED` + `HASH`, each root decoded against its generated compatibility-major hash. Scope is every `deslop/*` method, VSIX and JetBrains together. Out of scope: the MCP IPC socket, webview `postMessage`, JSON reports. One Rust type per model, the codec an extra impl on the serde type. The 100-occurrence cap stays for this change.

**Blocked on typeDiagram** (epic [typeDiagram#66](https://github.com/Nimblesite/typeDiagram/issues/66), gaps in [#85](https://github.com/Nimblesite/typeDiagram/issues/85)); Deslop never works around these:

- [ ] Release-conformant TS codec for every schema form Deslop uses, with Rust ↔ TS byte-identity fixtures in Node and the browser.
- [ ] Lossless TS `Int` (`bigint`) with i64 range checks.
- [ ] Generated compatibility-major hash per root, in TS and Rust.
- [ ] Codec emitted on the existing Rust type with serde derives intact.
- [ ] Width-refined numerics or a codec-respected per-field override, and a Path type — retiring `scripts/typediagram/type-config-*.mjs` overrides.
- [ ] Serde attribute emission from the `.td`, retiring `rust-postprocess.mjs` and `ts-postprocess.mjs`.
- [ ] Kotlin/JVM codegen and runtime (blocks the cut-over), base64 helpers in TS and Kotlin runtimes, and published npm, crate and JVM artifacts.

Deslop phases:

- [ ] **Phase 0 — measure.** A script encodes captured `reportGet`/`reportChanged` payloads as JSON and as base64 tdbin, recording bytes and client decode time to `docs/reports/tdbin-wire-<UTC>.md`. If tdbin is not smaller **and** faster on the largest corpus report, stop: the decision moves to a binary side channel.
- [ ] **Phase 1 — models.** Every wire shape in `live-ipc.td` (retire `EXTERNAL_TYPES`/`EXTERNAL_TS_TYPES`); roots for every ad-hoc `deslop/*` param and result.
- [ ] **Phase 2 — server.** One generic `tdbin_params<T>`/`tdbin_result<T>` in `custom_methods.rs` wrapping every handler and push; decode failures return typed JSON-RPC errors naming the cause; `tracing` with root type, byte count and hash.
- [ ] **Phase 3 — VSIX.** One `deslopRequest`/`onDeslopNotification` on the generated codecs; no direct `sendRequest("deslop/…")` left; bundle-size delta recorded.
- [ ] **Phase 4 — JetBrains.** Decode through generated Kotlin codecs; delete Gson report parsing.
- [ ] **Phase 5 — specs and tests.** `[LSP-WIRE-TDBIN]` in lsp.md; third-party clients told to decode tdbin; E2E over every `deslop/*` method, an edit round-trip per fixture language, and corrupted, wrong-hash and unknown-variant payloads; Rust ↔ TS ↔ Kotlin byte identity.

Risks: base64's +33% may cancel packing on small payloads (Phase 0 decides); third-party LSP clients lose plain JSON (accepted); TS `bigint` needs one shared `Number()` render helper.

## [MCP-REPORT-FOLLOWUP] SharpLsp findings — acceptance work

The [SharpLsp report](https://github.com/Nimblesite/SharpLsp/blob/main/docs/reviews/DESLOP-MCP-REPORT.md) describes observed behaviour; verify each complaint on the current engine with fixtures and rendered output before marking it resolved. Clone selection, query order, pagination and workspace-buffer scoping are pinned. Still open:

- [ ] **Totals** — literal-heavy data, overlapping extents and MCP/CLI comparisons need current-engine fixtures; label query-selection totals and configured repository totals as different scopes.
- [ ] **Navigation** — summaries show a representative occurrence while a path filter may match another member; make that visible.
- [ ] **Capability limits** — helper applicability, behavioural-divergence explanations, tiny named definitions and TypeScript merge planning; never advertise them because another tool returns a related cluster.
- [ ] Sidecar auto-spawn ([design](../designs/mcp-lsp-sidecar-autospawn.md)) remains proposed.
