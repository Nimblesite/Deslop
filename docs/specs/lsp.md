# LSP shell

Thin Language Server Protocol shell over [LIVE-BINARY]. Makes the live Deslop report available to any LSP-compatible editor (VS Code via the VSIX, Neovim, Helix, Zed, Emacs `lsp-mode`, JetBrains via LSP4IJ). The VSIX is the polished reference client; the LSP is the open interface.

Crate: `crates/deslop-lsp`. Transport: JSON-RPC over stdio. Framework: `lspkit-server`, pinned to an exact release (framing, request dispatch and cancellation); the session, its routes and its lifecycle are Deslop's own ([LSP-TRANSPORT-DISPATCH]).

### [LSP-TRANSPORT] Transport + framing

Stdio JSON-RPC 2.0 per the LSP base protocol. No TCP, no named pipes, no WebSockets. The editor spawns the binary; the binary speaks LSP on stdin/stdout; `tracing` goes to stderr (picked up as the "server log" in the client). That stderr is a pipe into the client's log file, so log lines carry no ANSI colour unless stderr is a terminal ([UX-NO-COLOR]; `NO_COLOR` and `DESLOP_FORCE_COLOR` apply as for the CLI): escape codes would split every `key=value` field a reader greps for. `deslop-mcp` follows the same rule, `deslop_core::logging_colour::stderr_wants_colour`. One process per workspace root.

#### [LSP-TRANSPORT-DISPATCH] Reading never waits on analysis

The read loop only reads. What it reads is handed on at once, so `exit`, a cancellation or a closed stream is seen the moment it arrives, however long an analysis pass is taking.

| Frame | What happens to it |
|---|---|
| Request | Registered for cancellation, then run on its own task once every notification read before it has been handled, so a report asked for after an edit is a report of that edit. The reads answered from the published snapshot — `textDocument/diagnostic`, `textDocument/codeAction`, `textDocument/codeLens` — do not wait for earlier notifications: they must never wait on analysis ([LSP-NON-INTERFERENCE-NONBLOCKING]). What they consult besides the report — the diagnostic settings of `workspace/didChangeConfiguration` — takes effect as the notification is read, so a pull after a settings change sees the new settings; publishing the change still waits its turn. Four run at once; the rest wait their turn and can still be cancelled. |
| Notification | Queued for one worker that runs them in the order they were read, so `didOpen`, `didChange` and `didClose` for a file can never overtake each other. |
| `$/cancelRequest` | Handled in the read loop. The cancelled request stops waiting on its work and is answered `-32800 Request cancelled`. |
| Answer to a request the server sent | Delivered to whoever is waiting for it. |
| Malformed or oversized frame | Logged at `warn` and skipped; the session keeps serving. A body over lspkit's 64 MiB `MAX_FRAME_BYTES` is discarded unread, never held in memory, so the next frame is readable ([JSONRPC-FRAME-LIMIT]). A header block over 8 KiB has no known end, so it ends the session as a vanished client. |

Everything the server writes — responses, notifications, its own requests — goes through one queue of 16 frames, and the notification worker has a queue of 16 as well. Both are bounded on purpose: an editor that stops reading its pipe stops being read, instead of the server queueing output without limit ([LIVE-OPEN-BUFFERS]). The worker combines at most 16 consecutive changes to one document per dispatch, including the first change. A producer refilling the queue cannot extend that batch. Later changes keep their order.

A request before `initialize` is answered `-32002 Server not initialized`; a second `initialize`, or any request after `shutdown`, `-32600 Invalid request`; an unknown method `-32601`. Notifications outside an initialised session are dropped, and the server sends none of its own before `initialize` is answered except `window/showMessage` and `window/logMessage`.

#### [LSPKIT-ADOPT-LEAKS] Bounded session lifetimes

A request the server sends to the editor is remembered only while something waits for the answer. `window/showDocument` waits, because the command reports whether the document was shown; when that wait is abandoned — the handler was cancelled, the editor never answered — the entry goes with it. `workspace/diagnostic/refresh` waits for nothing: its answer is empty, and waiting would let an editor slow to answer hold back every notification queued behind it. Dropping a session frees its backend.

Implemented in `deslop-lsp/src/server.rs`, `server/stdio.rs`, `server/routes.rs` and `client.rs`; pinned by `src/server/tests.rs`, `src/client/tests.rs`, `tests/lifecycle.rs`, `tests/memory_lsp/main.rs` and `tests/state_file_and_ipc/slow_editor.rs`.

### [LSP-IPC] A second endpoint, for tools that are not the editor

The editor owns stdio, so anything else that wants the live report needs its own door. The LSP binds one: a per-workspace endpoint under `.deslop/cache/`, carrying the same line-delimited JSON-RPC the editor speaks, which `deslop-mcp` connects to so an agent reads the session the developer is actually looking at rather than starting a second analysis ([MCP-IPC-DISCOVERY]).

The endpoint is **an accessor, never a second engine**. It answers from the live session's current report and mutates nothing but the refresh it is explicitly asked for; the analysis, the watcher and the schedule stay the editor session's. It is bound at startup and removed on exit, so a stale artefact never advertises a server that has gone. Its transport is per platform — a Unix domain socket where those exist, TCP loopback with a per-session secret on Windows ([LIVE-IPC-SOCKET], [LIVE-IPC-TCP]) — and a reply it serves carries the producing version, so a client from another build is refused by name rather than left to misparse it ([MCP-IPC-WIRE-MISMATCH]).

Overlong Unix socket paths use the authenticated TCP transport automatically. If the endpoint cannot start, the editor receives an error notification after initialization naming the workspace, MCP availability and the underlying cause; a log warning alone is insufficient. The editor's analysis remains available.

Implemented in `deslop-lsp/src/ipc/`, bound through `deslop-core`'s shared transport; pinned by `crates/deslop-lsp/tests/state_file_and_ipc.rs`, `tests/notifications.rs` and `crates/deslop-mcp/tests/transport/workspace_paths.rs`.

### [LSP-CLI-HELP] Command-line help

`deslop-lsp --help` lists every accepted flag with its purpose and exits successfully without starting a language server. `crates/deslop-lsp/src/help.rs` owns the help text and `app.rs` dispatches it; `crates/deslop-lsp/tests/cli.rs` runs the binary and asserts its advertised flags.

### [LSP-RESOURCE-KNOBS] Background-ising the server

`--worker-threads N` sizes the server's async runtime, and `--nice N` lowers its scheduling priority (macOS and Linux; ignored with a warning elsewhere). Both are recorded in the startup log line (`worker_threads=`, `nice=`). `--nice` only ever **lowers** priority. When the editor or agent that launched the server already runs it at an equal or lower priority, the server keeps the niceness it inherited and logs `process_nice_kept`. It does not try to raise priority, which an unprivileged process may not do, and it never exits over it: a refusal there would take the editor's analysis down to honour a knob meant to make it gentler. Pinned by `tests/cpu_throttle_knob.rs`.

### [LSP-LIFECYCLE] How the server ends

The base protocol gives an editor three ways to end a session, and Deslop honours all three.

| What the client does | What the server does | Process exit code |
|---|---|---|
| `shutdown` | Answers, stops accepting new work, **keeps running** — the client still has to send `exit` | — |
| `exit` after `shutdown` | Ends | `0` |
| `exit` with no `shutdown` before it | Ends | `1` — the session was torn down out of order |
| Closes stdin (crashed, force-quit) | Ends | `0` — a vanished client is not a server fault |

A server that ignores `exit` outlives every editor window that opened it, and each abandoned process keeps its file watcher, its IPC socket, and its analysis threads. The machine then accumulates one live analyser per window the user has ever opened.

Two things had to be true for this to work, and neither is automatic:

- **The read loop has to stop on `exit` and on a closed stream, at once.** After `exit` the protocol tells the client there is nothing left to send, and a client that vanished will never collect the pass still running. The loop in `server/stdio.rs` ends on either the moment it reads it, and drops the work in flight rather than waiting for it ([LSP-TRANSPORT-DISPATCH]).
- **The process must not wait for stdin.** The stdio reader is a Tokio blocking task parked in a read that only returns at EOF, and dropping a runtime joins its blocking tasks. A client that says `exit` never closes stdin, so `app.rs` detaches the runtime rather than waiting on it.

Pinned by `crates/deslop-lsp/tests/lifecycle.rs`, which drives the real binary and asserts every row of the table above, exit code included.

**This is also what makes the crate measurable.** A signalled process never runs libc's `atexit` handlers, so LLVM's profile runtime never writes its `.profraw` and every line the server executed is discarded. Measured against this repository's own instrumented binary: `SIGKILL` and `SIGTERM` each produce zero profile files, a closed stdin produces one. The E2E harness therefore reaps servers by closing stdin and waiting (`deslop_test_support::reap`), never by signalling them — which moved `deslop-lsp` from 92.5% to 94.0% line coverage without a single new assertion, because that 1.5% was being deleted at teardown rather than never executed.

### [LSP-CAPABILITIES] Server capabilities

#### [LSP-NON-INTERFERENCE] Deslop is additive — it never touches the editor's standard features

> **Hard invariant.** Deslop MUST NOT register, intercept, override, suppress, or slow standard language-intelligence requests, including definition, hover, references, implementation/type definition, completion, rename, signature help, formatting, highlights, and symbols. Those requests belong to the editor's language server.

Deslop's only `initialize` capabilities are therefore **purely additive** — each one contributes a Deslop-owned surface that stacks on top of the editor's features without replacing any of them:

| Capability | Purpose |
|---|---|
| `textDocumentSync = Incremental` | Receive the text of every open file and each edit to it, so the daemon analyses what the editor shows before save ([live.md §LIVE-OPEN-BUFFERS](live.md#live-open-buffers-open-editor-buffers-shadow-the-file-on-disk)). Affects no editor command. |
| `codeLensProvider` | Inline "N copies of this block — jump to next" badge at the head of every clone occurrence. A Deslop-owned lens, never a standard feature. |
| `executeCommandProvider` | Deslop's own `deslop.*` verbs ([LSP-COMMANDS]): refresh report, open full report, pick embedding model, etc. |
| `diagnosticProvider` (LSP 3.17 pull) | Apply [SEVERITY-DIAGNOSTICS](severity.md#severity-diagnostics-resolve-the-configured-level) and [SEVERITY-DIAGNOSTICS-GATE](severity.md#severity-diagnostics-gate-master-switch). Deslop diagnostics are additive and never replace another tool's diagnostics. |
| `workspace/didChangeWatchedFiles` | Register for writes outside the editor (build output, generated files, `git checkout`). |
| Custom: `deslop/*` | Methods listed in [LSP-CUSTOM-METHODS] — all namespaced; never a standard request. |

**Deslop deliberately does NOT advertise** `hoverProvider`, `definitionProvider`, `documentLinkProvider`, `referencesProvider`, `completionProvider`, `renameProvider`, or any other standard provider.

LSP clients merge responses from multiple providers and wait for the slowest. Registering a standard provider would therefore add clone locations to unrelated results and could delay editor commands during analysis. Deslop avoids both failures by not registering those providers.

Canonical-occurrence navigation uses Deslop-owned surfaces: the `deslop.jumpToNextOccurrence` code lens, `deslop.compareWithCanonical`, and the Top Offenders tree.

##### [LSP-NON-INTERFERENCE-NONBLOCKING] Even Deslop's own additive reads never block the editor

Every Deslop request handler that reads the report (`diagnostic`, `codeLens`) answers from a lock-free `RwLock<Arc<Report>>` snapshot published by the analysis session — it **never awaits the session mutex**, which an in-flight `apply_changes` pass can hold for seconds on a churning monorepo. So even Deslop's additive surfaces cannot freeze the editor. The freshness-checked read path that re-stats files on demand is reserved for the agent-facing MCP/IPC queries, where a synchronous edit must be reflected immediately ([LIVE-CLUSTER-OFFSET-FRESHNESS]); it never runs on an editor request.

### [LSP-SEVERITY] Diagnostic severity — the Problems-panel projection

The LSP consumes the configurable kind-to-diagnostic map in [SEVERITY-MODEL](severity.md#severity-model-severity-means-diagnostic-severity). This section owns how it reaches the Problems panel. Resolution reads the engine-authored kind, not raw pair evidence; mass rank never selects diagnostic severity.

#### [LSP-SEVERITY-BUCKET] Kind determines default diagnostic severity

Use the defaults, override rules and validation in [SEVERITY-CONFIG](severity.md#severity-config-configuration). `crates/deslop-lsp/src/diagnostics.rs::severity_for` is the single resolver; clients consume its result.

Diagnostic resolution is `master switch → configured kind severity → include-set suppression ([SEVERITY-DIAGNOSTICS-EXCLUDED](severity.md#severity-diagnostics-excluded-excluded-kinds-are-silent-by-default)) → category default → scope → publish or suppress`. `none` suppresses publication. Pull and push use the same resolver; configuration changes refresh diagnostics without re-analysis ([SEVERITY-CONFIG]).

### [LSP-DIAGNOSTICS] Diagnostic content

Each published diagnostic carries:

- `range` — derived from `(start_byte, end_byte)` of the occurrence on this file, using the open buffer's line-index.
- `severity` — per [LSP-SEVERITY].
- `data` — stable finding identity and engine-authored `kind`; clone diagnostics also carry `mass` and `rank`. Shape-only diagnostics enabled by override omit duplicate mass and ranking metadata. No diagnostic carries pair evidence ([LSP-AGENT-FRIENDLY], [CLONE-KIND-FOLD](taxonomy.md#clone-kind-fold-compare-the-actual-members)).
- `message` — clones use `"<kind title> × <count> — mass <mass>"`, e.g. `Identical code × 3 — mass 144`. Opted-in shape-only diagnostics say `"Same shape, different content — informational, not a clone"` and never claim duplicated mass ([CLONE-KIND-LABELS](taxonomy.md#clone-kind-labels-use-the-same-names-everywhere)). Pair explanations require explicit endpoints ([FUSED-PAIR-SIGNALS]).
- `source` — `"deslop"`.
- `tags` — never `Unnecessary` or `Deprecated`; duplication isn't dead code.
- `relatedInformation` — one entry per *other* occurrence of the cluster, with its `Location` and "occurrence N of M" label. This is what makes the Problems panel jumpable across occurrences.

Diagnostics refresh on every `report/changed` notification from the daemon. Pull-based (LSP 3.17) because push-based diagnostics can interleave badly with buffer edits; `tower-lsp` gives us pull for free.

### [LSP-DIAGNOSTICS-SCOPE] Open-file vs. workspace publication

**Status: ⏳ `workspace` mode is planned (#129).** Today only the default `open-files` pull behaviour ships; the `deslop.diagnostics.scope` setting and the `workspace`-mode push below are the target.

Pull-based diagnostics only travel to the editor for files the client actively pulls — in practice, files the user has open. With no tab open the Problems panel is empty even when the workspace contains thousands of offenders, which contradicts the Top Offenders tree (always full) and surprises users who expect Problems to mirror the tree. The fix is a single workspace setting that selects the publication scope. Tracked by [#129](https://github.com/Nimblesite/Deslop/issues/129).

| Setting | Type | Default | Effect |
|---|---|---|---|
| `deslop.diagnostics.scope` | `"open-files" \| "workspace"` | `"open-files"` | `open-files` keeps the LSP 3.17 pull contract: only files the editor pulls for receive diagnostics. `workspace` actively pushes `textDocument/publishDiagnostics` for **every** file with at least one occurrence after each pipeline pass, so Problems stays populated regardless of which tabs are open. |

**`workspace` mode publication contract:**

- After every `report/changed`, the LSP iterates the cluster set, groups occurrences by file, and pushes one `publishDiagnostics` per offender file with the full per-file diagnostic list (same payload `diagnostic()` would have produced for a pull).
- Files that drop out of the offender set in a later pass receive an empty `publishDiagnostics` so the editor clears their stale entries — this is non-negotiable per [LSP-PUSH] reactivity.
- Diagnostic severity and messages use the same resolver as pull mode ([LSP-SEVERITY]).
- Pull (`textDocument/diagnostic`) keeps working in both modes; `workspace` mode is additive, never replacing the pull path.

`open-files` is the default because pushing thousands of diagnostics on first open of a large workspace is noisy and slows the editor's Problems panel; users who want full coverage opt in. The setting is workspace-scoped (`scope: "window"` in the VSIX) and forwarded to the LSP at `initialize` and on `workspace/didChangeConfiguration`.

### [LSP-CODE-LENS] Code lens

At the first line of every clone occurrence, a code lens reads:

```
Identical code × 4 — mass 142 — jump to next
```

The lens title states the category and occurrence count, plus mass for actual clones. Shape-only information is identified as a non-clone. Use plain text.

A clone kind the total excludes ([METRICS-TOTAL-INCLUDE](pipeline.md#metrics-total-include-which-kinds-count-toward-the-total)) gets no lens, just as it gets no diagnostic under the defaults ([SEVERITY-DIAGNOSTICS-EXCLUDED](severity.md)). The editor greys that kind out, so nothing in the code may badge it as counted duplication. The server reads `metrics.total_includes` from its own report.

Clicking the lens runs the Deslop-owned `deslop.jumpToNextOccurrence` command, which cycles through the remaining occurrences, wrapping at the end. It deliberately does **not** route through `textDocument/definition` ([LSP-NON-INTERFERENCE]) — the code lens carries its own command so canonical navigation never touches the editor's Go To Definition. Shift-click runs `deslop.openCluster` (see [LSP-CUSTOM-METHODS]).

### [LSP-HOVER] No LSP hover — the clone card is an additive client surface

**The LSP does not register `hoverProvider`** ([LSP-NON-INTERFERENCE]). Deslop must never answer `textDocument/hover`, because hover results from every provider stack into one popup and the editor waits on the slowest — a duplication linter has no business sitting in that path.

The clone card a user sees on hover is rendered entirely client-side by the VSIX's `ClusterHoverProvider` ([VSIX-HOVER-PROVIDER]), registered as an ordinary `vscode.languages.registerHoverProvider`. VS Code stacks it alongside the language server's own hover. By default the card shows the clone kind, cluster id, occurrence count, mass, and human-readable locations. A Compare action belongs to each non-canonical occurrence, letting the user select the peer against the canonical range. It never chooses a peer or renders pair evidence automatically. The optional compact presentation keeps the brief 0.36.0 hover card ([VSIX-LIVE-BUBBLE]). Both read the in-memory report pushed through `deslop/reportChanged`, so neither needs an LSP hover round-trip.

Editors without a Deslop client lose nothing essential: the same clone information is always available through diagnostics ([LSP-DIAGNOSTICS]) — whose `relatedInformation` links to the canonical occurrence — and the code-lens badges ([LSP-CODE-LENS]).

### [LSP-EDITOR-SURFACES] Editor-neutral rendered surfaces

Every Deslop surface that returns rendered content (cluster detail, report, schema doc) is produced server-side as editor-neutral markdown/text, so any LSP client — VS Code, Neovim, Helix, Zed — gets identical output without re-deriving it from the report structure. The `deslop/virtualDocument` method ([LSP-VIRTUAL-DOC]) is the canonical example: it resolves each `deslop://` URI into a string the client opens in a read-only buffer. Rendering is pure and lives in `deslop-core::render` (e.g. `render_cluster_markdown`, `render_text`); the LSP only supplies a filesystem source lookup. No surface ships a client-specific shape — the client chooses presentation (syntax highlighting, theming), never content.

### [LSP-VIRTUAL-DOC] Virtual document scheme

The shell registers a `deslop://` URI scheme via `textDocument/didOpen` for paths the client resolves through the custom scheme. Three document types:

| URI | Content |
|---|---|
| `deslop://cluster/<id>` | Cluster membership and mass: all occurrences with source snippets and line numbers, with no pair evidence. |
| `deslop://report` | The current report rendered as the canonical text format ([OUTPUT-SCHEMA-JSON] → text renderer). Refreshes on `report/changed`. |
| `deslop://schema` | The embedded `schema_doc` from the report. |

The daemon is the authority — virtual docs are regenerated per request, not stored. Editors that support syntax highlighting on virtual docs (VS Code, Neovim, Helix) get highlighted source snippets for free; others fall back to monospace.

### [LSP-CUSTOM-METHODS] Custom LSP methods

Standard LSP does not have a "give me the live dedup report" request, so the shell exposes a small custom namespace. These are the thin forwarding layer over [LIVE-QUERY-API]:

| LSP method | Forwards to |
|---|---|
| `deslop/reportGet` | `report/get` |
| `deslop/reportSchemaDoc` | `report/schemaDoc` |
| `deslop/reportForFile` | `report/forFile` |
| `deslop/reportForRange` | `report/forRange` |
| `deslop/clusterById` | `cluster/byId` |
| `deslop/comparePair` | `pair/compare` |
| `deslop/duplicatesFindSimilar` | `duplicates/findSimilar` |
| `deslop/embeddingListModels` | `embedding/listModels` |
| `deslop/embeddingSetModel` | `embedding/setModel` |
| `deslop/sessionConfig` | `session/config` |

Notifications (`deslop/reportChanged`, `deslop/analysisState`, `deslop/embeddingProgress`) mirror the daemon push methods. Namespacing (`deslop/*`) keeps us well clear of reserved LSP methods and any other server's custom namespace.

The MCP-facing local IPC endpoint exposes the same live service for agent-side calls that do not travel through a full LSP client. Unix hosts use `.deslop/cache/deslop.sock`; Windows uses token-gated TCP loopback discovered through `.deslop/cache/deslop.port`. The full method surface is documented in [LIVE-IPC-SOCKET]. `pair/compare` accepts two exact endpoints and is the only IPC response containing pair evidence. `deslop.lsp.refreshReport` runs the same full-refresh command used by `workspace/executeCommand` so agent `rescan` calls force a re-analysis pass before the next `report/get`.

### [LSP-WIRE-BUDGET] Keeping the live wire small

Live responses must stay small enough to ship over JSON-RPC on every analysis pass, so each cluster's `occurrences` is capped at `LIVE_WIRE_OCCURRENCE_CAP` (100) with the pre-cap total preserved as `occurrences_total`. A cluster record carries identity, canonical extent, occurrence membership, mass, and mass-derived rank only; `summary`, `interpretation`, pair evidence, and pair classification are not cluster fields and clients must not regenerate them. The report-level `schema_doc` is served lazily through its own `deslop/reportSchemaDoc` method rather than riding every `deslop/reportGet`. Clients that need the remaining occurrences page them via `deslop/clusterById`; this keeps a pathological multi-thousand-occurrence cluster from blowing the wire from kilobytes into megabytes.

### [LSP-PUSH] Active push — the LSP never waits for the editor to ask

**This is the most critical correctness property of the live surface.** The LSP must push `deslop/reportChanged` (and `deslop/analysisState`) the moment re-analysis completes — unconditionally, regardless of which actor caused the file change.

**Three complementary triggers feed the same session:**

1. **`notify`-backed filesystem watcher** (`[LIVE-WATCHER]`) — started at LSP init against the full workspace root. Catches every mutation: terminal saves, `git pull`, AI coding agents editing files, CI pipelines, formatters, other editors. **This is the primary, non-negotiable trigger.** The LSP is not a VS Code extension; it cannot assume all mutations come from the editor.
2. **`textDocument/didOpen` / `didChange` / `didClose`** — editor-side events for files the user has open. These carry the buffer text itself, so unsaved edits are analysed the moment they happen; the OS watcher only ever sees the saved bytes ([live.md §LIVE-OPEN-BUFFERS](live.md#live-open-buffers-open-editor-buffers-shadow-the-file-on-disk)).
3. **`workspace/didChangeWatchedFiles`** — the editor's own file-event relay. Belt-and-suspenders.

All three routes call `AnalysisSession::apply_changes` on the **same `Arc<Mutex<AnalysisSession>>`** — no duplicate state, just serialised access. The watcher-driven path goes through `Scheduler` (with a 250 ms debounce); the editor-driven path goes directly.

When the `Scheduler` finishes a pass it broadcasts `ReportChangedNotification` and `AnalysisState`. A background tokio task (`crates/deslop-lsp/src/file_watch.rs`) drains those broadcasts and pushes `deslop/reportChanged` + `deslop/analysisState` to the editor with no request from the editor.

**The VSIX must never rely on polling.** Stale UI after any external mutation — git, terminal, AI agent, CI — is a push-path correctness bug, not a refresh issue. Fix the push.

The `LspBackend` struct owns `_watcher: LiveWatcher` and `_scheduler: Scheduler` for the session lifetime; dropping either stops the watch loop. Watcher startup failures (`LiveError::WatcherInit`) are fatal — the editor surfaces them through the standard "server crashed" notification.

### [LSP-PUSH-NOTIFICATIONS] Server-initiated notifications

Beyond responding to requests, the LSP pushes unsolicited JSON-RPC notifications the moment server-side state changes: `deslop/reportChanged` (a new analysis generation is ready) and `deslop/analysisState` (running/idle lifecycle). A background task drains the scheduler's broadcast channels and forwards each event to the client ([LSP-PUSH]), so editor surfaces stay live regardless of which actor mutated a file. Notifications are namespaced `deslop/*` ([LSP-CUSTOM-METHODS]); clients must never poll in their place, and a stale UI after an external mutation is a push-path bug, not a refresh issue ([vsix.md §VSIX-REACTIVITY-INVARIANT](vsix.md#vsix-reactivity-invariant)).

### [LSP-EMBEDDING-CONSENT] Startup embedding behaviour

The LSP starts with embeddings off unless its launch arguments carry a model that the user previously selected: `--embeddings auto|required`, `--embedding-provider`, `--embedding-model`, and `--embedding-endpoint`. A fresh VSIX install launches the LSP with `--embeddings off`, so the initial report is structural/token only and no local model work starts silently.

`deslop/embeddingSetModel` is the first-run consent boundary. The client prompts the user through [VSIX-EMBED-PICKER], calls this method with the selected model, and keeps rendering the last complete report while the LSP emits `deslop/embeddingProgress` updates. The embedding pass runs in low-priority batches with short yields between them.

The LSP and MCP must converge through the same workspace embedding settings. MCP must not choose, infer, rotate, or upgrade the embedding model on its own. When MCP changes the model after explicit user initiation, it persists `deslop.embedding.provider`, `deslop.embedding.model`, `deslop.embedding.endpoint`, and `deslop.embedding.mode` in the VSIX/LSP workspace settings contract before the change is considered accepted. The LSP must treat those settings as authoritative on startup and on configuration reload; neither live surface may keep a private model selection that silently diverges from the other.

### [LSP-COMMANDS] `workspace/executeCommand` verbs

`executeCommandProvider` advertises:

- `deslop.lsp.refreshReport` — force a full re-analysis (drop incremental state, re-run). Rarely needed; the scheduler is reliable. MCP `rescan` may call the same verb over the LSP IPC socket when an agent needs a synchronous post-edit refresh.
- `deslop.lsp.openCluster` — open `deslop://cluster/<id>` in the client.
- `deslop.lsp.openReport` — open `deslop://report`.
- `deslop.lsp.pickEmbeddingModel` — tell the client to prompt the user with the result of `embedding/listModels` and call `embedding/setModel` with the selection. The VSIX implements the prompt as a proper picker ([VSIX-EMBED-PICKER]); other clients fall back to a `showMessageRequest`.
- `deslop.lsp.toggleIncremental` — flip the daemon's incremental-cache behaviour (rare; mostly for debugging cache invalidation).

No `extract-to-function` command in v1 — that's an edit action that belongs downstream of a real refactor engine. Listed here as the eventual home for it so clients know where it will live.

### [LSP-AGENT-FRIENDLY] AI-agent-friendly behaviour

This LSP is used by AI agents (Claude Code, Cursor, Continue) the same way it's used by a human editor. Two implications:

- **Code lens and diagnostics carry the cluster id.** An agent can fetch the cluster's occurrences and mass without parsing rendered text, then request pair evidence only for two explicitly chosen endpoints.
- **`deslop/duplicatesFindSimilar` is documented as the agent-facing entry point.** Before the agent commits new code, it can ask "is this block already present elsewhere?" and get back concrete clusters to refactor into. See [MCP-TOOL-FINDSIMILAR] for the MCP equivalent.

The LSP does not attempt to auto-surface clone warnings to the agent — the agent asks. This keeps the protocol predictable and the agent in control of its own context budget.

### [LSP-TESTING] E2E tests

Coarse E2E only, per CLAUDE.md. `crates/deslop-lsp/tests/cli.rs` spawns the real LSP binary, talks JSON-RPC over stdio, and asserts against:

- `initialize` + `initialized` handshake returning expected capabilities.
- With the master diagnostic gate enabled, opening a fixture workspace produces the configured kind severity on known-clone files and no shape-only diagnostic by default ([SEVERITY-TESTING](severity.md#severity-testing-required-checks)).
- Editing a buffer triggers `deslop/reportChanged` with a non-empty delta.
- `deslop/reportForRange` returns the expected cluster for a known range.
- `deslop/duplicatesFindSimilar` returns the expected cluster for a hand-crafted snippet.
- `deslop/embeddingSetModel` queues the selected-model embedding refresh; the new provenance appears in `sessionConfig` after the background pass commits.

No mocking of the live session — the LSP binary links `deslop-core` with `features = ["live"]` and runs against `tests/fixtures/` workspaces.
