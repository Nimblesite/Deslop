# MCP shell — feeding the agent in real time

Thin Model Context Protocol shell that delegates **every** read and compute call to the running `deslop-lsp` over its IPC socket ([LIVE-IPC-SOCKET], [MCP-IPC-CLIENT]). The MCP binary runs **no analysis work** — no watcher on the workspace, no `PipelineSession`, no embeddings, no on-disk cache. All analysis runs in the single long-running LSP process; the MCP serves whatever the LSP's in-memory `latest_report` says **right now**. There is no on-disk staleness window between MCP and LSP.

Crate: `crates/deslop-mcp`. Transport: JSON-RPC 2.0 over stdio per MCP spec. Under 100 LOC of glue.

**External MCP client wiring.**

External MCP clients — Claude Code (CLI), Claude Desktop, Codex, Cursor, Continue — run outside the VS Code host process and do not inherit the extension's bundled `PATH`. They must be configured with an **absolute path into the unpacked VSIX**:

```
~/.vscode/extensions/nimblesite.deslop-live-<VERSION>[-<platform>]/bin/<platform>/deslop-mcp
```

Marketplace installs include `-<platform>` on the extension directory; `--install-extension <file>.vsix` omits it.

This is the same binary the VS Code extension launches for its in-process MCP host, so the agent sees identical analysis whether it talks to Copilot Chat inside VS Code or to Codex over its own stdio MCP. Per [DEPLOY-EXTERNAL-MCP-CONSUMER] this is the only supported wiring outside of the release-locked PATH forms (brew/scoop, the published fail-closed curl installer). Pointing a client at `target/release/deslop-mcp` or a `cargo install` artifact silently drifts the agent's analysis off the shipright-versioned wire contract and is forbidden by the rules in [CLAUDE.md](../../CLAUDE.md).

Wiring examples per client live in the [root README](../../README.md#use-deslop-from-an-ai-agent-mcp) and the paste-ready [`docs/snippets/agents-md-recipe.md`](../snippets/agents-md-recipe.md).

### [MCP-WHY-LIVE] Why the agent sees a live report

An agent that runs the CLI once at the start of a session sees a stale report after its first edit. The LSP re-analyses on every file change. The MCP reads the LSP's in-memory `latest_report` over the IPC socket on every tool call — same `LiveService` lock the LSP itself reads. The agent always works against a report that reflects the current source, with **no on-disk caching layer** in between to drift out of sync. No duplicate CPU, no extra watcher, no divergent analysis state, no race window where a hidden cluster can resurface in the MCP after the LSP has dropped it.

### [MCP-CAPABILITIES] MCP server capabilities

The MCP surface splits into **tools**, **resources**, and **notifications**.

### [MCP-WIRE-FRAMING] JSON-RPC stdio framing

The MCP stdio transport carries one JSON-RPC 2.0 message per line: each frame is UTF-8 JSON terminated by a single `\n`, written under one mutex so responses and server→client notifications never interleave. One frame in produces zero frames out for a notification (no `id`) or exactly one for a request. Error frames are strict JSON-RPC envelopes — `{ "jsonrpc": "2.0", "id": <n>, "error": { "code", "message", "data"? } }` with no extra top-level or error keys — using the canonical reserved codes: ParseError (-32700) for malformed JSON, InvalidRequest (-32600) for a wrong `jsonrpc` version, MethodNotFound (-32601) for an unknown method, and InvalidParams (-32602) for bad arguments. The strict shape is what keeps stricter clients (Codex's `rmcp_client`) from tripping on an unexpected envelope.

The integration harness initializes the companion LSP using `Content-Length` framing. If the child's stdout ends before the header block is complete, the shared reader returns `io::ErrorKind::UnexpectedEof` immediately. Child startup failures must fail the test rather than leave it spinning at EOF.

### [MCP-TOOLS] Seven core analysis tools

> **Normative cutover.** The server exposes the seven core analysis tools below. The retired twelve-tool analysis-query surface is deleted wholesale; it is neither a compatibility alias nor an alternate mode. `duplicates` owns report queries, `session` owns session and embedding-model management, and `compare-pair` is the only pair-evidence tool. Orthogonal refactor tools remain governed by [AUTOFIX-MERGE-MCP] and [AUTOFIX-EXTRACT-AI-MCP-TOOLS]; they do not create another report or pair-evidence path.

**Exactly seven core analysis tools** ([DECISION-MCP-SURFACE]). Three calls carry the analysis product: `find-similar` before writing code, `duplicates` when fixing duplication, and `compare-pair` when inspecting one exact relation. The other four provide drill-in, freshness, session, and schema support. `tools/list` returns these seven plus the separately specified refactor tools that are implemented in the current build.

| Tool | Role | One-line description shape |
|---|---|---|
| `find-similar` | **Prevention keystone.** Call BEFORE writing new code. | see [MCP-TOOL-FINDSIMILAR] |
| `duplicates` | **The one report tool.** Mass-ranked clusters, worst-first; scope by path/range; filter by language or path ([MCP-TOOL-FILTERS]); `detail` picks slim or full payloads. | "Duplicate clusters ranked by mass. Start here when fixing duplicates." |
| `compare-pair` | Evidence for two explicitly identified occurrences. | "Compare exactly two occurrences and return their pair admission evidence." |
| `cluster-by-id` | Escape hatch for one full cluster, no occurrence budget. | "Full cluster record by stable id (shown in report text and LSP diagnostics)." |
| `rescan` | Force the LSP's full refresh, then return a fresh filtered `duplicates` page plus `generation` + change summary. Use when watcher lag is suspected. | accepts the same filter and pagination params as `duplicates`, plus `paths?` |
| `session` | Session metadata + embedding-model management in one tool: `action = "get"` (default) \| `"list-embedding-models"` \| `"set-embedding-model"`. | see [MCP-TOOL-SESSION] |
| `schema-doc` | One-shot schema markdown for clients with weak resource support. | "One-shot report schema markdown. Call once for field meanings; report pages omit it by default." |

All seven analysis tools are source-read-only except `session`'s `set-embedding-model` action ([MCP-EMBEDDING-CONSENT]); `rescan` never edits source, but it triggers the LSP's full refresh before returning. Refactor-tool mutation boundaries are specified under [AUTOFIX-*]. Every result is subject to the global payload cap; cap-truncation `next_action` hints name `duplicates`.

### [MCP-TOOL-FILTERS] The shared filter block

Every cluster-returning tool (`duplicates`, `rescan`, `find-similar`) accepts one identical filter block, AND-combined, applied **before** pagination and before the occurrence budget. One schema builder, one wire `filters` echo type, one matching function — never per-tool copies (DRY hard rule). This is the agent-side spelling of [FACET-MODEL]; same wire vocabulary as every UI surface.

```text
languages?:      [enum]   // the core language registry (the #170/#198 anti-drift fix)
kinds?:          [enum]   // explicit per-call clone-kind selection; omission inherits configuration
path_contains?:  string
severities?:     [enum]   // configured diagnostic severity
min_size?:       integer
```

Empty or absent language and severity arrays impose no restriction; a one-element array is the single-value form. Language values derive from the canonical parser registry. Pair evidence, literal kind, category, and confidence are not cluster filters. Filtered tools echo the applied filters so transcripts are reproducible; `total_clusters` reflects the post-filter count.

#### [MCP-TOOL-FILTERS-KINDS] Configured clone kinds are the default selection

`duplicates`, `find-similar`, and `rescan` inherit the running engine's `metrics.total_includes` when `kinds` is omitted. That selection comes from `.deslop.toml`'s `[total] include` and defaults to `identical` and `nearly_identical`. An explicit `kinds` array replaces it for that call only; an empty array selects no clusters. Values come from the core `ClusterKind` registry; unknown values or non-array inputs are `InvalidParams`. The response echoes the effective selection, deduplicated in registry display order. Kind filtering combines with every other filter before pagination and occurrence budgeting and preserves engine ranking. Repository metrics retain the configured whole-workspace totals; a query filter does not redefine those totals. `existing` snippet matches are occurrences without a cluster kind and remain independent of this filter.

Implemented in `crates/deslop-mcp/src/page/filters.rs`, `tools/handlers.rs`, and the generated `DuplicatesFilters` model in `docs/models/live-ipc.td`. Pinned by `page/tests.rs::selected_kind_and_occurrence_filters_retain_the_ranked_pair` and `tests/query/kinds.rs::configured_clone_kinds_are_inherited_and_explicit_arguments_override_one_call`. Open acceptance work is tracked under [MCP-REPORT-FOLLOWUP] in [clients.md](../plans/clients.md#mcp-report-followup-sharplsp-findings--acceptance-work).

#### [MCP-START-WORK] For AI: start small in a new repository

For a new repository, call `session {}` and verify the absolute root, then `duplicates {"detail":"summary","limit":5}`. Use `kinds` and path scope to narrow work, `cluster-by-id` to inspect a selected finding, and `find-similar` before authoring. Pair evidence belongs to `compare-pair`. `merge-plan` is optional for supported transformations and `rescan` is recovery for watcher lag. Its change summary describes that forced refresh, not the difference since the caller's last observation; a zero summary cannot prove that no prior edits occurred.

#### [MCP-START-RECOVERY] For AI: recover from JSON without a live engine

If MCP is unreliable, parse an existing canonical JSON report first: the normal CLI output, a documented custom output, then the editor seed. Check provenance and current source ranges; snapshots can be stale and cannot search unwritten snippets. With no usable report, run the CLI adjacent to the versioned MCP binary against the same root using `--notext --nohtml --no-color`. Persisted caching is enabled by default, subject to `[analysis] incremental = false`; do not discard caches or silently override repository configuration. An error or stale empty result is never evidence of uniqueness.

An unavailable-engine error supplies `report_fallback`, the existing `cache_fallback`, `cli_fallback`, `fallback_order`, and an absolute `guide` URL. The CLI fallback contains the adjacent executable's absolute path, separate argument strings, the JSON output path, and a cache/configuration warning. It never suggests an unrelated PATH binary. Every path in the payload is rendered as display text, so a workspace whose path is not valid UTF-8 still gets its recovery guidance instead of a crashed MCP. Implemented in `tools/recovery.rs`; pinned by the real-process `tests/query/recovery.rs::unavailable_engine_provides_json_first_and_cached_cli_recovery` and, on Unix, `tools/recovery/tests.rs::recovery_for_a_non_utf8_workspace_reports_every_path_lossily`. The [AI guide](../../site/src/docs/for-ai.md) and [instruction recipe](../snippets/agents-md-recipe.md) carry the same procedure.

The shared pagination block rides beside it on `duplicates`, `rescan`, and `find-similar`:

```text
limit?:           integer >= 1, default 5
offset?:          integer >= 0, default 0
detail?:          "full" (default) | "summary"   // full = ReportCluster + occurrence budget;
                                                 // summary = slim ClusterSummary rows
max_occurrences?: integer >= 1, default 15        // detail = "full" only ([MCP-OCCURRENCE-BUDGET])
include_per_file?: boolean, default false         // opt in to per-file metrics
```

Every page preserves the engine's mass-descending, cluster-id-ascending order. The MCP has no alternate score, occurrence-count, size, or client-local sort mode.

`rescan` additionally accepts `paths?: [string]` — workspace-relative files the caller just changed, scoping the forced refresh to those files; absent = full refresh. Paths outside the pinned workspace root are rejected per [MCP-SAFETY].

### [MCP-TOOL-DUPLICATES] `duplicates` — one tool, every report view

Inputs: the filter block + shape block above, plus an optional scope:

- no scope — whole-workspace ranked list;
- `path` — clusters whose occurrences touch that file;
- `path` + `start_byte` + `end_byte` — clusters overlapping the byte range (range params require `path` and each other; violations are `InvalidParams`).

Output (`DuplicatesPage` — the one page wire type, whatever the scope or detail):

```text
{
  generation, tool_version, files_analysed, min_nodes, clusters_hidden,
  embedding_provenance, cache_stats, metrics,
  total_clusters, total_occurrences,
  page: { offset, limit, returned, next_offset, has_more },
  filters: { …echo of applied filter block… },
  clusters: [ClusterSummary…] | [ReportCluster…],  // per `detail`
  truncated, truncated_reason, next_action
}
```

`ClusterSummary` (slim — no `occurrences[]`): `{ id, rank, kind, mass, size_nodes, occurrence_count, language, first_occurrence: { path, start_byte, end_byte, start_line, end_line } }`. `kind` is the engine's folded clone kind ([CLONE-KIND-FOLD](taxonomy.md#clone-kind-fold-compare-the-actual-members)). Line numbers accompany byte offsets because humans reason in lines. When `path_contains` is active, `first_occurrence` surfaces the first occurrence matching that filter rather than an earlier sibling outside it, and `clusters_hidden` counts only hidden clone clusters matching the query's active filters and optional file/range scope. Until the first pass after opening a repository from saved results, it is the repository-wide count. The summary's `language` derives from the canonical occurrence path via the **core parser registry's** extension map — the single source shared with the HTML renderer, so every registered language (Dart included, #164) reports its real id, never `"unknown"`.

`metrics` carries the headline repo totals on every page. Its **`per_file` breakdown is opt-in** via `include_per_file: true` and empty otherwise: it holds one row per analysed file, so on a workspace of a thousand files — or a few hundred deeply nested ones — that block alone exceeds the whole [MCP-RESULT-SIZE-CAP] budget before a single cluster is added, which made every page overflow ([issue #286](https://github.com/Nimblesite/Deslop/issues/286)). Every `per_file` path is rendered relative to the scan root, the same form occurrence paths use, so a report never mixes the two and never carries the user's home directory.

`schema_doc` is intentionally absent from every page; agents call `schema-doc` or read `deslop://schema` once. `total_clusters` lets the agent decide whether to keep paging; exhaustive audits page until `offset + returned >= total_clusters`.

#### [MCP-PAGE-CONTINUATION] Budget limits disclose what remains

Every page reports `has_more` and `next_offset`, computed from the rows actually returned rather than the requested limit. `next_offset` is null when no matched clusters remain. Occurrence-budget omissions set top-level `truncated: true`, a reason, and a continuation hint, even when only an occurrence tail was omitted. Ordinary pagination alone does not set `truncated`. A byte cap includes these markers in its budget and reconciles `page.returned`, `next_offset`, and `has_more` after trimming, including inside a `rescan.page` envelope. Callers keep the same filters when following a cursor and use `cluster-by-id` for omitted occurrences. When a byte cap leaves zero rows, change the request to a smaller summary without per-file metrics rather than repeating a cursor that cannot advance. A snapshot's generation may change between calls; re-read the page sequence if a consistent inventory is required.

The discovery schema for each paginated tool exposes the same page controls, so strict clients can follow `next_offset` and request the summary or metrics settings suggested by recovery guidance. Implemented by `page/continuation.rs`, `tools/schemas.rs`, and `tools/limits.rs`; pinned by `tests/query/pagination.rs::occurrence_budget_exposes_continuation_and_preserves_the_complete_pairs`, `tests/query/pagination.rs::similarity_schema_supports_the_returned_cursor_and_recovery_controls`, `tests/query/pagination.rs::similarity_summary_pages_preserve_filters_and_exhaust_the_cursor`, and `tools/limits.rs::byte_budget_includes_markers_and_updates_the_returned_page`. The SharpLsp acceptance work is tracked under [MCP-REPORT-FOLLOWUP].

### [MCP-OCCURRENCE-BUDGET] Per-call total-occurrence budget

Every call that ships full `ReportCluster` shapes — `duplicates`, `rescan`, or `find-similar` with `detail: "full"` — accepts `max_occurrences` (default **15**) bounding the **total** occurrences across **all** returned clusters. The budget is the fix for [issue #136](https://github.com/Nimblesite/Deslop/issues/136): an unbounded full-detail response on a real workspace ships 50+ occurrences per cluster, enough to crash some MCP clients (e.g. Codex's `rmcp_client`). No tool result is allowed to be large enough to break the agent.

**Algorithm.** Walk the candidate clusters worst-first. Track running `used` occurrences. For each cluster:

- If `used >= max_occurrences`: **drop this cluster and every following cluster.**
- Else if `cluster.occurrences.len() <= remaining_budget`: include the cluster fully, advance `used`.
- Else: include the cluster with `occurrences` truncated to the `remaining_budget`, set `occurrences_truncated = true`, mark `used = max_occurrences`. Stop after this cluster.

A budget exactly consumed by a cluster's full occurrence list does **not** set `occurrences_truncated`; truncation only fires when a tail was actually dropped.

**`total_occurrences`.** Every payload reports the **un-budgeted** occurrence count across the full post-filter cluster set (before pagination and before the budget) so agents know how much exists beyond what this page shipped. **`page.returned`** counts clusters actually present in `clusters[]`, i.e. after any budget drop. **Per-cluster `occurrences_total`** stays accurate when a tail is dropped.

**`cluster-by-id`** is the escape hatch: the full cluster, no budget (the agent asked for exactly one), capped at the live-wire occurrence cap of 100 per call. It accepts `offset?` (integer ≥ 0, default 0) over the occurrence list, so a large clone component is fully enumerable by paging until fewer than 100 come back. Dedicated literal findings are not addressable as clusters.

The tool schema documents the occurrence budget. The budget behavior is pinned by the issue-136 tests named in [MCP-TESTING] and the continuation assertions under [MCP-PAGE-CONTINUATION].

### [MCP-RESULT-SIZE-CAP] Defensive tool-result size cap

Every `tools/call` success response is bounded at a fixed wire budget of **204800 bytes**. The budget covers the complete serialized JSON-RPC frame: the actual numeric or escaped string request identifier, both `content.text` and `structuredContent`, JSON escaping, truncation metadata, and the terminating newline. The same measurement is used before returning a payload and while trimming clusters. This is the outer guard layered on top of the per-call occurrence budget ([MCP-OCCURRENCE-BUDGET]).

When a frame exceeds the cap the dispatcher drops clusters from the tail of the inner `clusters[]` array until the complete frame fits. The response carries `truncated: true`, a human-readable `truncated_reason`, `truncated_at_bytes`, and a `next_action` pointer to the paginated report tool. Payloads with no `clusters` array, and payloads still over budget once every cluster has been dropped, degrade to a stub carrying the same markers. Before dispatch, the server rejects `tools/call` identifiers that leave no room for the bounded fallback, returning `InvalidRequest` with a null ID so the error frame also stays within budget. Every truncation emits a `tracing::warn!` so operators can size their corpora. A companion budget keeps the whole `tools/list` payload ≤16 KB with each description ≤200 chars so long-form rationale stays in the `deslop://schema` resource.

Error frames also stay within the same complete-frame budget. The writer replaces an oversized error message and data with a compact error carrying the original error code, truncation markers, and guidance to retry with a shorter identifier and smaller arguments to retrieve the full error and recovery guidance. It preserves the request ID when that compact response fits, otherwise uses a null ID. Responses already within budget remain unchanged. Full `resources/read` success responses retain their canonical content; the tool-success cap does not truncate resources.

### [MCP-EMBEDDING-CONSENT] Embedding model consent

Follows [LIVE-EMBEDDING-CONSENT]. Default startup serves deterministic-only reports. An agent or host must call `session { action: "list-embedding-models" }`, present the choice to the user, then call `session { action: "set-embedding-model", … }` with `user_initiated: true`. If no explicit human request, the only valid MCP behaviour is to leave the current model unchanged.

The set action writes only `deslop.embedding.*` workspace settings, never source files. If the MCP cannot write those settings, it must fail the switch instead of silently diverging from the LSP.

### [MCP-TOOL-FINDSIMILAR] `find-similar` — the keystone tool

Input variants (both collect matching candidates before the shared filters and caller result limit):

1. **Range on an open file:** `{ path, start_byte, end_byte }` — the LSP already has this parsed; the query is a cache lookup + LSH + ANN probe.
2. **Snippet + language:** `{ snippet, language }` — for code the agent is *about to write*. The LSP parses in-memory, fingerprints, probes, and returns matches. Nothing is written to the cache.

Discovery uses `oneOf` with the required fields of these two variants: exactly one complete input is required. Empty inputs, incomplete inputs without another complete variant, and simultaneous complete range and snippet inputs are rejected. A complete snippet may also carry a partial range block such as `path` to scope the results. Pinned by `tests/query/pagination.rs::similarity_schema_requires_exactly_one_complete_input_variant`, which checks discovery against the real handler and retains the shared continuation controls.

Both delegate to the LSP via [LIVE-IPC-SOCKET]. Budget: < 250 ms ([LIVE-PERF-BUDGETS]).

The tool description keeps its prevention framing: **"Call BEFORE writing new code to PREVENT duplication."** `find-similar` returns clone clusters only. Dedicated literal findings remain a separate top-level collection in the canonical report available through `deslop://report`; they are never exposed as cluster filters or cluster fields.

`find-similar` accepts the [MCP-TOOL-FILTERS] block and the shared `limit`, `offset`, `detail`, `max_occurrences`, and `include_per_file` controls. Follow `page.next_offset` with the same input and filters to retrieve remaining clusters ([MCP-PAGE-CONTINUATION]).

Output: a page of up to `limit` clusters in report order by duplicated mass ([RANK-MASS-SUM](pipeline.md#rank-mass-sum-rank-by-duplicated-mass-only)), using the full or summary shape selected by `detail`, plus the filter echo and continuation metadata. Pair signals, classifications, and explanations are absent; `compare-pair` owns them.

#### [MCP-TOOL-FINDSIMILAR-EXISTING] Every place that already holds the snippet is named

A cluster needs two copies. Code that exists exactly once in the workspace is in no cluster, so a snippet that is a verbatim copy of it used to come back empty — and an empty answer is the one an agent reads as "nothing like this exists, go ahead". The most common way a new duplicate gets written is by copying code that exists once.

Code that exists twice is in a cluster, but a cluster also holds renamed and near copies, so it does not say which place to reuse (gh #644).

So a snippet answer also carries `existing`. It lists every place whose normalised code equals the whole snippet, whether or not a returned cluster lists it; comments and blank lines around the snippet are not part of it. It also lists each place that equals only part of the snippet (a subtree of at least `min_nodes` nodes, the same unit a scan fingerprints) when no returned cluster lists that place. Only the outermost match in each region is listed. Each entry is `{ occurrence, text_identity }`: the ordinary occurrence with path, bytes, lines and the report's `hidden` flag, and how far its text is the snippet's text — `byte_identical`, `indentation_only` or `different` (names, literals or layout differ), the same verdict `compare-pair` gives. Entries are ordered by that verdict, closest first, then by path. `existing` is empty for a range query, whose range is already part of the workspace. `total_occurrences` still counts cluster occurrences only.

Pinned by `crates/deslop-core/tests/live_find_similar.rs` and, over MCP → IPC → LSP, by `lsp_integration::find_similar_reports_the_only_existing_copy_of_code_found_once`.

Edge cases:

- Empty snippet → empty result.
- Unparseable snippet → `UnparseableInputError` with tree-sitter error range.
- Language not registered → `UnsupportedLanguageError` listing registered languages.
- Snippet below `min-nodes` after normalisation → empty result with `below_min_nodes: true`.
- LSP not running → `LspNotRunning` error.

### [MCP-TOOL-COMPARE-PAIR] `compare-pair` — exact endpoint evidence

Input is `PairComparisonParams { left, right }`; each endpoint is `{ path, start_byte, end_byte }`, and the endpoints must be distinct occurrences within the pinned workspace. A cluster id is invalid input because the server never chooses comparison endpoints from a component.

Output is `PairComparison { left, right, evidence }`. The response echoes both endpoints and returns only that relation's structural similarity, token Jaccard, embedding cosine, content agreement, rename consistency, literal fraction, how far the two raw ranges are the same text (`text_identity`: byte-identical, indentation-only, or different), fused admission score, content-gate applicability and result, final admission result, optional pair classification, and engine-authored explanation. It contains no cluster mass. No value is cached or copied onto a cluster.

The server recomputes or retrieves the endpoint-keyed pair record through `pair/compare`. Reversing endpoint order preserves the symmetric measurements and admission result while the echoed endpoint order follows the request. Replacing either endpoint asks a different question and cannot reuse evidence from the first pair.

### [MCP-TOOL-SESSION] `session` — metadata + embedding management

One tool, three actions, replacing three plumbing tools:

- `{ }` or `{ action: "get" }` — root, min-nodes, active languages, incremental flag, embedding provenance, cache stats, generation counter.
- `{ action: "list-embedding-models" }` — enumerate available models (one IPC round-trip).
- `{ action: "set-embedding-model", provider_id, model_id, endpoint?, user_initiated: true }` — switch the live model. The schema keeps `user_initiated` as a **required const-`true`** property for this action, and the handler rejects its absence — the [MCP-EMBEDDING-CONSENT] invariant carries over verbatim. The agent must never call this autonomously.

### [MCP-RESOURCES] Resources

| Resource URI | Contents |
|---|---|
| `deslop://report` | Current report, canonical JSON. Each `resources/read` issues one fresh `report/get` IPC call to the LSP. |
| `deslop://schema` | The `schema_doc` block from the report. An agent new to Deslop reads this once to learn the schema. |

Content refreshes on every `resources/read` — always whatever the LSP's in-memory `latest_report` says right now.

#### [MCP-RESOURCES-TEMPLATES] Template discovery

Deslop serves two fixed resources. `resources/templates/list` returns `{ "resourceTemplates": [] }`, and the same connection can list and read both fixed resources.

#### [MCP-RESOURCES-SUBSCRIPTIONS] Report subscriptions

`resources/subscribe` and `resources/unsubscribe` accept every listed resource, `deslop://report` and `deslop://schema`, and return `{}`, so the advertised `subscribe` capability holds for each one. Each connection starts unsubscribed. The report is the only resource that changes: a schema subscription is accepted and never notified, and only a report subscription turns standard updates on or off. An unlisted URI returns `InvalidParams` (`every_listed_resource_accepts_a_subscription`). After a successful unsubscribe response, the connection stops receiving standard resource updates.

### [MCP-IPC-CLIENT] IPC client (single source of truth)

Every read tool issues exactly one JSON-RPC request over the LSP's IPC endpoint. The MCP holds **no on-disk cache** and **no in-memory `Report` cache** — caching layers are exactly what create the staleness window the IPC architecture exists to eliminate. Per-call cost is one local IPC round-trip (Unix socket, or TCP loopback per [LIVE-IPC-TCP]; sub-millisecond either way), bounded entirely by the LSP's `LiveService` lock contention. If the socket is missing or the LSP exits mid-call, every read returns `LspNotRunning`; the MCP does **not** fall back to a second pipeline. CI / one-shot audits are the `deslop` CLI's job, not the MCP's.

During first analysis without a usable seed, report tools return `-32005` and callers can retry on the existing connection after `reportChanged`. The unavailable-server recovery instructions apply only when the endpoint is absent ([LIVE-COLD-START]).

### [MCP-IPC-TRANSPORT] A failed IPC exchange is a transport error

An exchange with the LSP that fails in transit — the connection breaks, a frame is not JSON, the reply has no `result`, or the LSP answers with an unrecognised JSON-RPC error — is reported as `BackendError::IpcTransport`, rendered `ipc transport failure: <detail>`. It is distinct from an LSP that is not running ([MCP-IPC-CLIENT]) and from a reply written by another build ([MCP-IPC-WIRE-MISMATCH]).

### [MCP-IPC-WIRE-MISMATCH] A reply from another build is refused by name

The MCP and the LSP are two binaries, and they can come from two builds: an extension bundle installed last week beside an engine built today. Every reply the MCP decodes is a document the LSP produced, and the LSP stamps **every reply envelope** — result or error, whole report or one-cluster page — with its producer's version in a top-level `tool_version`. Before reading anything in the reply, the MCP compares that stamp with its own version. A different version is refused without decoding anything, and so is a reply with no stamp, which can only come from an engine older than the stamp. A page that happens to decode is still another build's answer, so it is refused too. Every envelope also carries `deslop_mcp`, the absolute path of the `deslop-mcp` installed beside the replying `deslop-lsp`. After a VSIX upgrade an agent still launches the old bundle's binary by absolute path, and reinstalling never rewrites that registration, so a refusal whose reply names one adds the exact change: point the agent's MCP server at that path instead of this binary's own. A reply that does not decode at the same version — a field the wire renamed, a development build carrying the same version string as another development build — is refused the same way. Either refusal names both versions, the IPC endpoint, what was found, and the remedy: reinstall the VSIX so both binaries ship from one bundle, then re-run the analysis. No raw field error reaches a caller, and no tool answers a mismatched reply with an empty page an agent could read as "no duplicates".

**For AI.** `deslop-lsp/src/ipc/mod.rs` writes `tool_version` on every response envelope; `crates/deslop-mcp/src/backend/wire.rs::refuse_foreign_envelope`, called from `backend/ipc.rs::decode_response`, refuses an absent or foreign stamp before the `result` or `error` is read, naming the older engine by its whole-report stamp when that is all it carries. `crates/deslop-mcp/src/backend/wire.rs::decode` then guards every IPC decode — `report/get`, `report/forFile`, `report/forRange`, `report/hiddenCount`, `session/config`, `duplicates/findSimilar`, `cluster/byId`, `pair/compare`, `merge/plan`, `embedding/listModels`, `embedding/setModel` — and returns `BackendError::WireMismatch`. Message shape: `deslop-mcp <mcp> cannot read the "<method>" reply from deslop-lsp <engine> at "<socket>": <detail>. The two binaries are from different Deslop builds — reinstall the Deslop VSIX so deslop-mcp and deslop-lsp ship from one bundle, then re-run the analysis.` `<engine>` is the reply's `tool_version`, or `unknown (reply carries no tool_version)` for a page that is not a whole report. Pinned by `backend/wire/tests.rs` (a foreign version is refused before decoding; a same-version drift names the field the wire moved; an unstamped reply says so; a report from this version decodes) and by `tests/ipc_wire_mismatch.rs`, where a stub LSP serves what another release serves — a report carrying `weight` where this wire carries `mass`: `duplicates` is refused on the stamp before decoding, `cluster-by-id`, whose page carries no stamp, is refused on the moved field, and neither returns a page.

`duplicates/findSimilar` decodes the complete generated `FindSimilarResult` through this same guard. Its `clusters`, `below_min_nodes`, and `total_occurrences` fields are required. Missing fields produce the named wire mismatch; they never default to an empty match list. The wire decoder's unit tests cover each missing field.

### [MCP-NOTIFICATIONS] Notifications (server → client)

On startup, the MCP opens a single long-lived `report/subscribe` connection on the LSP socket ([LIVE-IPC-SOCKET]). The LSP keeps that connection open and writes one `report/changed` notification frame per generation bump. For each frame the MCP pushes notifications under one mutex lock:

- `notifications/resources/updated` — standard MCP. Subscribed connections receive `{ uri: "deslop://report" }`.
- `notifications/deslop/reportChanged` — custom; payload `{ generation: <u64> }`.

When both frames are sent, they arrive consecutively in the order shown. Agents reconcile against the `generation` cursor. The MCP receives file changes through the LSP.

### [MCP-AGENT-PROMPT-GUIDANCE] Tool descriptions are prompt engineering

Three rules the descriptions follow:

1. **Tell the agent when to call the tool.** `find-similar`: *"Before you write a new block, call this."* `duplicates`: *"Start here when fixing duplicates."*
2. **Tell the agent what the result means.** `duplicates`: *"Worst offenders first."*
3. **Keep cluster and pair vocabulary separate.** `duplicates` documents membership and mass filters; `compare-pair` documents pair classifications and evidence.

A small tool list is itself prompt engineering: every extra tool is a description the agent must read and a wrong choice it can make.

### [MCP-SAFETY] Safety + scope

- **Read-only by default.** All tools are pure reads except `session`'s `set-embedding-model` action, which writes only the embedding provider setting.
- **No arbitrary command execution.** No `exec`, no `shell`, no `write-file`.
- **No secrets in payloads.** Snippets echoed by `find-similar` are normalised AST summaries, not raw source. Literal-family `literal_value` / `constant_value` fields are capped at 80 chars ([LITERAL-WIRE]) and never logged.
- **One workspace per MCP session.** `initialize` pins the workspace root; path-scoped `duplicates` calls reject paths outside it.

### [MCP-TESTING] E2E tests

`crates/deslop-mcp/tests/cli.rs` drives the real MCP binary over stdio with raw JSON-RPC frames. No mocking.

- `initialize` + `tools/list` returns exactly the seven core analysis tools with matching schemas, plus only the separately specified refactor tools implemented in that build, and no `null` capability values.
- `duplicates {}` returns 5 full clusters, budget applied, `total_clusters` + `total_occurrences` populated.
- `duplicates { detail: "summary" }` pages: slim rows contain no `occurrences[]` or pair evidence, language is populated, and paging past the end returns empty `clusters[]` with `returned == 0`.
- Each cluster filter is honoured independently and in combination; language values come from the parser registry; pair classifications and evidence fields are rejected as cluster filters.
- Scope: `duplicates { path }` returns the expected cluster; `{ path, start_byte, end_byte }` honours the range; range params without `path` → `InvalidParams`.
- Cluster results remain in engine mass order; no tool-local sort can replace that order.
- `cluster-by-id` returns the full clone cluster with `occurrences[]`, membership, canonical extent, mass, and rank fields only.
- `rescan` returns `generation` + change summary + a filtered page; the issue-135/137/153 freshness behaviours hold (stale-watcher recovery, fresh generation, no stale ranges).
- `session {}` returns the config; `list-embedding-models` action lists; `set-embedding-model` without `user_initiated: true` is rejected; with it, a follow-up `session {}` shows the new provenance.
- `schema-doc` returns the same markdown as `resources/read deslop://schema`; pages omit inline `schema_doc`.
- `find-similar` keystone cases remain: snippet match, unparseable input, below-min-nodes, and limit handling.
- `compare-pair` requires two concrete endpoints and returns only that pair's `S`, `J`, `E`, `A`, `R`, literal fraction, admission result, and classification.
- `resources/read deslop://report` returns valid canonical JSON. A file change triggers `notifications/resources/updated` only while the connection has subscribed to the report.
- A report served by another Deslop build is refused with the [MCP-IPC-WIRE-MISMATCH] message from `duplicates` and `cluster-by-id` alike, with no result page.
