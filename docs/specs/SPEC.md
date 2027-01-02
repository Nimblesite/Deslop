# Deslop — Research & Spec

This document indexes Deslop's research and design specs. The primary product is an incremental, byte-range-addressable duplicate-code server for editors and AI agents; the same engine powers the one-shot CLI used by CI and cold-cache audits. Explicit pair classification follows [CLONE-BUCKETS](taxonomy.md#clone-buckets-pair-classifications); clusters contain membership and mass.

**Live = Reactive.** Every long-running surface applies each `deslop/reportChanged` generation in the same microtask; removed clusters must disappear from every reader. The CLI is the sole non-reactive surface. See [PRINCIPLES-LIVE-IS-REACTIVE](principles.md#principles-live-is-reactive), [LIVE-NOTIFICATIONS](live.md#live-notifications), and [VSIX-REACTIVITY-INVARIANT](vsix.md#vsix-reactivity-invariant).

The spec is split into topic files for readability and the 500-line file budget. Hierarchical `[GROUP-TOPIC-DETAIL]` IDs (e.g. `[PIPELINE-RANK-WORST-FIRST]`) are stable across the split — `grep -r '\[PIPELINE-' docs/` still finds every reference.

**Definition owners:** [taxonomy.md](taxonomy.md) owns category meanings, names, research mapping, order and category thresholds. [severity.md](severity.md) owns diagnostic levels, defaults and overrides. [pipeline.md](pipeline.md#rank-mass-sum-rank-by-duplicated-mass-only) owns weight and [duplication calculations](pipeline.md#metrics-repo-repo-wide-duplication-metrics). Other specs reference these definitions rather than restating them.

**Status:** the revised category, diagnostic and non-clone exclusion contracts are specified; implementation and acceptance coverage are pending. The existing AST-node mass formula is retained.

**Architecture at a glance.** Every binary is a **thin shell over one shared library** (`deslop-core`). Live analysis is a feature-gated `live` module inside that crate, owned exclusively by `deslop-lsp`. `deslop-mcp` runs no analysis — it delegates reads and compute calls to the running LSP over the local IPC endpoint. A language is added once, in the core, and every shell inherits it. See [live.md §[LIVE-PACKAGING]](live.md) for the full flow chart.

Every shippable executable and editor package is governed by the Deployment Toolkit manifest contract in [deployment.md](deployment.md).

```mermaid
flowchart LR
    CI(["CI / terminal"])

    subgraph VSCode["VS Code process"]
        VSIX["Deslop VSIX (bubble · tree · webview · status bar)"]
        LspClient2["LSP client"]
        McpHost2["Bundled MCP host"]
        VSIX --> LspClient2
    end

    subgraph JetBrains["JetBrains IDE process (Rider first)"]
        JBPlugin["Deslop IntelliJ Platform plugin"]
    end

    subgraph AgentHost["AI agent host (Claude Code · Cursor · Continue)"]
        Agent["Agent + MCP client"]
    end

    subgraph LspProc["deslop-lsp process"]
        LspInner["AnalysisSession · watcher · scheduler · LiveApi\n(deslop-core live feature linked in)"]
    end

    subgraph McpProc["deslop-mcp process"]
        McpInner["IPC delegate\n(no analysis work)"]
    end

    CliProc(["deslop CLI process\n(one-shot batch)"])

    StateFile[(".deslop/cache/live-report.json")]
    IpcSocket[(".deslop/cache/deslop.sock\nor .deslop/cache/deslop.port")]
    DiskCache[(".deslop/cache/\nfingerprints + embeddings")]
    Workspace[(Workspace files)]
    Ollama[(Ollama)]

    LspClient2 == "spawns · LSP stdio" ==> LspProc
    McpHost2 == "spawns · MCP stdio" ==> McpProc
    JBPlugin == "spawns · LSP stdio" ==> LspProc
    Agent == "spawns · MCP stdio" ==> McpProc
    CI == "spawns one-shot" ==> CliProc

    Workspace -- "file events (notify)" --> LspProc
    Workspace -- "walk + read" --> CliProc

    LspProc -- "warm-start seed" --> StateFile
    LspProc -- "read/write" --> DiskCache
    LspProc -- "listens" --> IpcSocket
    LspProc <-- "embed batches" --> Ollama

    McpProc -- "all reads · find-similar · listModels" --> IpcSocket

    CliProc -- "read/write" --> DiskCache
    CliProc <-- "embed batches" --> Ollama
```

The hot loop — **Developer → VSIX → LSP → `live` module → `update_files` → pipeline** — is one process hop. The agent path — **Agent → MCP → LSP IPC** — is zero analysis work: the MCP serves the latest report the LSP already produced. The CI path — **CI → CLI → pipeline** — skips `live` entirely.

## [SPEC-TOPIC-FILES] Topic files

- [principles.md](principles.md) — `[PRINCIPLES-*]` audience-for-AI-agents, long-running-daemon constraints.
- [languages.md](languages.md) — `[LANG-CAND-*]` and `[PARSE-*-NORMALIZE]` supported grammar selection, normalization, and fixture contracts.
- [rendering.md](rendering.md) — `[CLI-TEXT]` and `[LOCATION-LINE-COLUMN]` text report facts and human occurrence locations.
- [signatures.md](signatures.md) — `[PIPELINE-SIGNATURE-FOLD]` and `[PIPELINE-SIGNATURE-FALLBACK]` token composition and fingerprint-scoped fallback.
- [testing.md](testing.md) — `[TEST-ONE-BINARY]` integration-suite registration and linkage.
- [noise-dart.md](noise-dart.md) — `[CLONE-NOISE-DART-WIDGET-SCAFFOLD]` Flutter declaration scaffolding and the boundary protecting copied bodies.
- [admission.md](admission.md) — `[ADMISSION-GUIDE]` the five-step plain-language account of how a pair becomes a clone, linking to the rules that own each step.
- [taxonomy.md](taxonomy.md) — `[CLONE-BUCKETS]` explicit-pair classifications, pair-only labelling, evidence routing, the `[CLONE-BUCKETS-IDENTICAL]` byte-equivalence proof, and academic `[CLONE-TYPE-TAXONOMY]` reference.
- [noise.md](noise.md) — `[CLONE-NOISE-*]` false-positive suppression filters: shape-identical-but-not-extractable patterns (language scaffolding, framework mirrors, schema/data tables, test idioms) hidden after clustering and before ranking, each with a verbatim escape hatch.
- [literals.md](literals.md) — `[LITERAL-*]` the planned literal and constant finding family: magic literals, shadowed constants, and constant duplicates, drift and aliases. Not yet implemented; work is tracked in [`plans/features.md`](../plans/features.md#literal-and-constant-findings).
- [landscape.md](landscape.md) — `[TECH-*]` survey of token / AST / hashing / neural / LLM techniques (2009 → 2026).
- [fused.md](fused.md) — `[FUSED-*]` pair-only structural, token, embedding, and content evidence; pair admission and shared-subtree rescue; transitive closure; pure-mass cluster ranking; complete algebra; and `[FUSED-TUNING-LEVERS]`.
- [pipeline.md](pipeline.md) — `[PIPELINE-*]`, `[STATE-*]`, `[OUTPUT-*]`, `[METRICS-*]`, `[EXIT-CODES]` per-stage design: language plugin trait, discovery, normalization, Merkle fingerprint, clustering, ranking, `[PIPELINE-INCREMENTAL]` persisted parse processing (content-addressed on-disk store), `[PIPELINE-INCREMENTAL-INTEGRITY]` blob binding digest and bounded decode, `[PIPELINE-INCREMENTAL-RETENTION]` store pruning and size budget, `[PIPELINE-INCREMENTAL-ANALYSIS]` reuse contract for incremental passes, `[PIPELINE-DETERMINISM]` cross-run reproducibility, JSON / text / HTML output, human-readable HTML mode, repo-wide duplication metric + fail-over threshold.
- [cli.md](cli.md) — `[CLI-*]`, `[UX-*]`, `[OUTPUT-FORMAT-DERIVED]` the one-shot `deslop` binary: invocation contract (path / help / version / `--embeddings`), derived output formats, and terminal UX (preamble, plain vs `--technical` summary, colour and logging controls).
- [exclusion.md](exclusion.md) — `[EXCLUSION-CONFIG]` `.deslop.toml` `exclude` / `report_hide` tiers and per-language overlays; `[CONFIG-EXCLUDE-BUILTIN]` built-in dependency/artefact component lists and their scan-root scope; `[CONFIG-EXCLUDE-DEPENDENCIES]` the `include_dependencies` opt-in; `[CONFIG-CROSS-LANGUAGE]` candidate-pair language scope; `[CONFIG-INCREMENTAL-OPTOUT]` the `[analysis] incremental` escape hatch for persisted processing; the `[tuning.routing]` and `[tuning.live]` settings, `[CONFIG-TUNING-CACHE]` the planned cache-key rule for representation parameters, and `[CONFIG-TUNING-DECLARED]` the report's tuning declaration.
- [decisions.md](decisions.md) — `[DECISION-*]` defaults with fallback rules (`--min-nodes`, cross-language, two-pass Type-3 recall).
- [reading-list.md](reading-list.md) — deduplicated bibliography.
- [live.md](live.md) — `[LIVE-*]` in-process analysis session inside the LSP: lifecycle, watcher, scheduler, state file, IPC socket, delta protocol, `LiveApi` query surface, push notifications.
- [lsp.md](lsp.md) — `[LSP-*]` Language Server Protocol shell: capabilities, diagnostics, code lens, hover, virtual docs, custom methods.
- [severity.md](severity.md) — `[SEVERITY-*]` diagnostic defaults by kind, user overrides and the master diagnostics gate.
- [facets.md](facets.md) — `[FACET-*]` the axes a cluster list may be grouped or filtered by, on every surface, and the pair measurements that are forbidden as cluster facets.
- [mcp.md](mcp.md) — `[MCP-*]` Model Context Protocol shell: tools, resources, notifications. `find-similar` is the keystone tool for AI agents.
- [deployment.md](deployment.md) — `[DEPLOY-*]` Deployment Toolkit manifest, executable version contract, editor-host binary resolvers, VSIX / JetBrains package contents, and release gates.
- [release.md](release.md) — `[CI-*]`, `[BUILD-*]`, `[LINT-*]`, `[TEST-SELECTION*]`, `[GITHUB-*]`, `[ACTION-*]` CI and supply-chain gates, distribution channels, and the GitHub Marketplace action.
- [vsix.md](vsix.md) — `[VSIX-*]` VS Code extension: tree view, decorations, embedding-model picker (Ollama integration), status bar, settings, and the cross-surface state/reactivity invariants.
- [webview-runtime.md](webview-runtime.md) — `[VSIX-WEBVIEW-*]` / `[VSIX-REACTIVITY-WEBVIEW]` / `[VSIX-METRICS-REPORT]` the VSIX Preact webview runtime: cluster / report / duplication webviews, the signal store, the host↔webview message protocol (`[VSIX-WEBVIEW-PROTOCOL]`), cluster link documents, and the `[VSIX-WEBVIEW-COVERAGE]` coverage gate.
- [jetbrains.md](jetbrains.md) — `[JETBRAINS-*]` IntelliJ Platform plugin: Rider-first LSP client, binary resolution, native IDE surfaces, packaging, and testing.
- [corpus.md](corpus.md) — `[CORPUS-*]` the real-repository accuracy and resource gate: pinned clones, curated duplicates, ranking rules, resource ceilings, and the known-failures ratchet that keeps tracked defects visible without blocking merges.
- [comparison.md](comparison.md) — landscape of clone-detection tooling (CPD, Simian, jscpd, Sonar CPD, NiCad, ConQAT, SourcererCC) and where Deslop beats them.
- [autofix-extract.md](autofix-extract.md) — `[AUTOFIX-*]` the mechanical (zero-risk, no-AI) deduplication family: `[AUTOFIX-EXTRACT]` Type-1 verbatim extract, `[AUTOFIX-MERGE]` leaf-gap Type-2/3 call-site merge via anti-unification with default-valued parameters, `[AUTOFIX-CONSOLIDATE]` cross-file identical-definition consolidation, the `[AUTOFIX-CATALOG]` of further fixes, and the `[AUTOFIX-EXTRACT-AI]` fallback. Safety is underwritten by the static type checker (`[AUTOFIX-ZERO-RISK]`; Dart/C#/Rust first, Python under strict typing).

**Implementation map.** The pipeline draws on a small handful of clone-detection research lines. Every algorithm called out in [landscape.md](landscape.md) and [fused.md](fused.md) is mapped here to the file that implements it (✅) or to the plan file that tracks it (⏳). Status markers are mechanical; they reflect what `cargo build` and `make ci` produce today, not aspirations.

| Research line | Status | Implementation pointer |
| --- | --- | --- |
| Tree-sitter parsing per language ([PIPELINE-LANG-TRAIT]) | ✅ C / C++ / C# / Rust / Python / Dart / JavaScript / TypeScript / TSX / PHP / F# / Go / Java / Bash / Osprey | [`crates/deslop-core/src/lang/`](../../crates/deslop-core/src/lang/) — `c.rs` (C and C++), `csharp.rs`, `rust_lang.rs`, `python.rs`, `dart.rs`, `javascript.rs`, `typescript.rs`, `ecmascript.rs`, `php.rs`, `fsharp.rs`, `go.rs`, `java.rs`, `bash.rs`, `osprey.rs`, `shared.rs` |
| Baxter-style AST normalization ([PIPELINE-NORMALIZE-AST]) | ✅ | `crates/deslop-core/src/lang/shared.rs::build_normalised_root` / operator leaves in `lang/operators.rs` |
| Boilerplate-only filter ([PIPELINE-BOILERPLATE-FILTER]) | ✅ | `crates/deslop-core/src/boilerplate.rs` (called from `fingerprint.rs` + `sibling.rs`) |
| Chilowicz Merkle subtree fingerprints ([PIPELINE-FINGERPRINT-MERKLE]) | ✅ BLAKE3 | `crates/deslop-core/src/fingerprint/merkle.rs` |
| Sibling-window extension (Type-3 recall) | ✅ widths 2–8 | `crates/deslop-core/src/sibling.rs::collect_non_boilerplate_sibling_fingerprints` |
| Exact-clone clustering ([PIPELINE-CLUSTER-EXACT]) | ✅ | `crates/deslop-core/src/pair/candidates/builder.rs::add_structural_pairs` |
| SourcererCC token k-grams + Jaccard | ✅ | `crates/deslop-core/src/tokens.rs` |
| MinHash signatures (Broder 1997) | ✅ 128 hashes | `crates/deslop-core/src/lsh.rs::minhash_signature` |
| LSH banding (Indyk & Motwani) | ✅ 32 bands × 4 rows | `crates/deslop-core/src/lsh/banding.rs::for_each_band_collision` |
| Embedding pass — local-by-default | ✅ Ollama provider | `crates/deslop-core/src/embedding/ollama.rs`, `crates/deslop-core/src/embedding/provider.rs` |
| HNSW ANN index ([FUSED-EMBED-PROVIDER]) | ✅ `instant-distance` | `crates/deslop-core/src/embedding/pairs.rs` |
| Embedding cache keyed by `(content, provider, model, version)` | ✅ | `crates/deslop-core/src/embedding/cache.rs` |
| Pair admission ([FUSED-STRATEGY-BOUNDED-MAX]) | ✅ `max(S,J,E)` plus applicable pair-content support; all values pair-only | `crates/deslop-core/src/pair.rs` |
| Cross-language opt-in ([CONFIG-CROSS-LANGUAGE]) | ✅ | `crates/deslop-core/src/pair/candidates.rs::candidate_pairs_for_language_policy` |
| Accuracy levers as configuration ([FUSED-TUNING-LEVERS]) | ⏳ compiled `const` today; migration in [`plans/accuracy.md`](../plans/accuracy.md#tuning-levers-as-configuration--fused-tuning-levers) | `pair.rs`, `buckets.rs`, `content.rs`, `cluster.rs`, `embedding/pairs.rs`, `report.rs` |
| Built-in exclusion scoped to the scan root ([CONFIG-EXCLUDE-BUILTIN]) | ✅ gh #342 | `crates/deslop-core/src/config/builtin.rs::corpus_built_in_excluded` |
| Dependency analysis opt-in ([CONFIG-EXCLUDE-DEPENDENCIES]) | ✅ `[analysis] include_dependencies` | `crates/deslop-core/src/config/builtin.rs::dependency_components` |
| Transitive-closure clustering | ✅ | `crates/deslop-core/src/cluster.rs` |
| Worst-offenders ranking ([RANK-MASS-SUM](pipeline.md#rank-mass-sum-rank-by-duplicated-mass-only)) | AST-node mass formula retained; non-clone zero-weight exclusion and separate informational display pending | `crates/deslop-core/src/report_weight.rs`; required coverage in [CLONE-KIND-TESTING](taxonomy.md#clone-kind-testing-required-examples-and-assertions) |
| Repo-wide metrics + fail-over threshold ([METRICS-REPO](pipeline.md#metrics-repo-repo-wide-duplication-metrics), [EXIT-CODES]) | Clone-only counting required; shape-only exclusion pending | `crates/deslop-core/src/report_metrics.rs`; required CLI coverage in [METRICS-REPO] |
| Evidence-weighted cluster metric | ❌ prohibited: pair evidence cannot weight a cluster; repo duplication is mechanical duplicated mass | — |
| Persisted parse processing ([PIPELINE-INCREMENTAL]) | ✅ on by default, `--no-incremental` / `[analysis] incremental = false` opt out — parse stage plus per-fingerprint MinHash signatures, blobs bound to their address by a binding digest ([PIPELINE-INCREMENTAL-INTEGRITY]), pruned under a 2 GiB budget after every full pass ([PIPELINE-INCREMENTAL-RETENTION]) | `crates/deslop-core/src/fpcache.rs` |
| Incremental analysis ([PIPELINE-INCREMENTAL-ANALYSIS]) | ⏳ signature reuse ✅ (persisted beside fingerprints, validated on hit, pinned by `signature_reuse.rs`); warm/cold equivalence ✅ on both reuse paths (`incremental_equivalence.rs` across processes, `live_session_equivalence.rs` inside one session); remaining downstream stages per gh #383 | `crates/deslop-core/src/pipeline/corpus.rs`, `crates/deslop-core/src/pipeline/signatures.rs` |
| JSON / text / human-HTML renderers ([OUTPUT-SCHEMA-JSON], [OUTPUT-HUMAN-HTML]) | ✅ | `crates/deslop-core/src/render/`, `crates/deslop-core/src/report_render.rs` |
| Live `AnalysisSession` + watcher + scheduler ([LIVE-*]) | ✅ debounce 250 ms / cap 2 s | `crates/deslop-core/src/live/` (`session.rs`, `watcher.rs`, `scheduler.rs`, `debouncer.rs`) |
| LSP server with diagnostics, hover, code lens, custom `deslop/*` methods ([LSP-*]) | ✅ | `crates/deslop-lsp/src/` |
| MCP server with seven core analysis tools: `find-similar`, `duplicates`, `compare-pair`, `cluster-by-id`, `rescan`, `session`, and `schema-doc` ([MCP-*]) | ✅ | `crates/deslop-mcp/src/` |
| State-file + IPC architecture | ✅ warm-start `live-report.json`, Unix socket, token-gated TCP | `crates/deslop-lsp/tests/state_file_and_ipc.rs`, `crates/deslop-mcp/tests/lsp_integration.rs`, `crates/deslop-mcp/tests/tcp_transport.rs` |
| Pair classifications and group kinds ([CLONE-BUCKETS], [CLONE-KIND-FOLD](taxonomy.md#clone-kind-fold-compare-the-actual-members)) | ✅ [category contract](taxonomy.md), exhaustive fold | `buckets.rs`, `buckets/grouping.rs`, `pipeline/session/pair_compare/cluster_kind.rs`; [CLONE-KIND-TESTING] |
| Deployment Toolkit manifest ([DEPLOY-*]) | ✅ | `shipwright.json`, `scripts/deployment/verify-*` |
| VS Code extension ([VSIX-*]) | ✅ v0.1, signal-driven reactivity | `clients/vscode/` (preact-signals wired through `ReportStore`) |
| JetBrains plugin ([JETBRAINS-*]) | ⏳ scaffold + LSP support; native UX in [`plans/clients.md`](../plans/clients.md#jetbrains-plugin) | `clients/jetbrains/` |
| Type-1 pair proof (autofix prerequisite) | ✅ byte-equivalence routing ([CLONE-BUCKETS-IDENTICAL](taxonomy.md#clone-buckets-identical-identity-needs-source-text)), shipped via [#42](https://github.com/Nimblesite/Deslop/issues/42) / PR #63 | `crates/deslop-core/src/buckets.rs` |
| Autofix `refactor.extract` for Type-1 ([AUTOFIX-EXTRACT]) | ✅ C# / Rust / Python | `crates/deslop-core/src/refactor/` |
| Mechanical call-site merge — anti-unification + default params ([AUTOFIX-MERGE]) | ✅ C# / Rust / Dart; Python refuses pending strict-typing detection | `crates/deslop-core/src/refactor/merge/` |
| Cross-file identical-definition consolidation ([AUTOFIX-CONSOLIDATE]) | ✅ v1.1 Rust sibling modules incl. definition runs + binding-drift gate; conservative limits tracked in [#281](https://github.com/Nimblesite/Deslop/issues/281) | `crates/deslop-core/src/refactor/consolidate/` |
| Autofix AI-assisted Extract — fallback after [AUTOFIX-MERGE] | ⏳ | [`plans/features.md`](../plans/features.md#ai-assisted-extract-method--fallback-after-autofix-merge) |
| Rator-style node degrees-of-freedom encoding | 🚫 not implemented | research only — would replace LSH if adopted; background in [landscape.md](landscape.md#tech-llm-hybrid) |
| HyClone-style execution-validated Type-4 | 🚫 not implemented | research only — Python-specific; background in [landscape.md](landscape.md#tech-llm-hybrid) |
| LLM-ensemble embedding combination (multi-model max/sum) | 🚫 not implemented | single embedding model today; provider trait keeps this open |
| Winnowing / SimHash primitives | 🚫 not used | MinHash chosen per [In Defense of MinHash Over SimHash](http://proceedings.mlr.press/v33/shrivastava14.pdf) |

Site-facing version of the same map: [`site/src/docs/research-background.md`](../../site/src/docs/research-background.md).

## [SPEC-SIBLING-DOCS] Sibling docs

- [REPORTING-CONTEXT.md](REPORTING-CONTEXT.md) — the `schema_doc` markdown agents fetch on demand (`schema-doc` tool / `deslop://schema` resource); rendered CLI reports carry the field present-but-empty (#110/#111, [OUTPUT-SCHEMA-JSON]).
- [../plans/](../plans/) — remaining work, grouped into accuracy, corpus, performance, clients and features.
