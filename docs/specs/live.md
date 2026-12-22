# Live analysis — in-process session in the LSP

`deslop-lsp` runs a persistent `AnalysisSession` that watches the workspace, re-analyses on every file change, and exposes the current in-memory report through a local IPC endpoint. `deslop-mcp` delegates to that endpoint — it runs no analysis of its own and does not read the warm-start state file. The CLI is unchanged: no watcher, no background threads, exits after one pass.

See also: [lsp.md](lsp.md), [mcp.md](mcp.md).

### [LIVE-PACKAGING] Crate + binary layout

The `live` module lives **inside `deslop-core`**, gated behind the `live` cargo feature. Only one binary links it:

- `crates/deslop-lsp` — JSON-RPC over stdio. Owns the `AnalysisSession`, the watcher, the scheduler, and all pipeline work. Writes the warm-start seed cache and exposes the IPC endpoint.

`crates/deslop-mcp` does **not** link the `live` feature. It is a pure transport adapter that delegates **every** read and compute call to the running LSP via the IPC socket ([LIVE-IPC-SOCKET]). It never reads `.deslop/cache/live-report.json` — that file is the LSP's private warm-start cache ([LIVE-SEED-CACHE]), not a wire contract.

`crates/deslop` (CLI) does not link `live` either — zero watcher, zero background threads.

```mermaid
flowchart LR
    CI(["CI / terminal"])

    subgraph VSCode["VS Code process"]
        direction TB
        UI["Deslop VSIX (bubble · tree · webview · status bar)"]
        LspClient["LSP client"]
        McpHost["Bundled MCP host"]
        UI --> LspClient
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
    Ollama[(Ollama /api/embed)]

    LspClient == "spawns · LSP stdio" ==> LspProc
    McpHost == "spawns · MCP stdio" ==> McpProc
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

### [LIVE-BINARY] The live binary
`deslop-lsp` is the single executable that links the `live` feature of `deslop-core` and owns the running `AnalysisSession`, file watcher, and scheduler ([LIVE-PACKAGING]). It is the only process that performs live analysis: the LSP client (VSIX, JetBrains, any editor) and the agent-facing MCP both delegate to it, the MCP over the IPC socket ([LIVE-IPC-SOCKET]) and the editor over LSP stdio. "The live binary" elsewhere in the specs (e.g. [lsp.md](lsp.md)) names this process.

### [LIVE-LIFECYCLE] Session lifecycle

One `AnalysisSession` per workspace root, owned by `deslop-lsp`. On `initialize`:

1. Opens `.deslop/cache/` for the root (fingerprint cache + embedding cache).
2. Starts the background pass. With no usable saved result it is a **full scan**; with one it is an **update** behind the results the seed restored ([LIVE-CACHE-SEED], [LIVE-PASS-KIND]). A warm fingerprint store makes either pass cheaper.
3. Writes the report to `.deslop/cache/live-report.json` ([LIVE-SEED-CACHE]) when that pass completes, so the next LSP startup can warm-start.
4. Starts the IPC socket ([LIVE-IPC-SOCKET]) — the read surface for the MCP.
5. Starts the file watcher ([LIVE-WATCHER]).
6. Starts the re-analysis scheduler ([LIVE-SCHEDULER]).
7. Pushes `analysisState` — `running` with the kind of pass in flight ([LIVE-PASS-KIND]), then `idle` when it completes — to the LSP client.

Shutdown: stop accepting new edits, finish the current pass, flush caches, remove the IPC socket, exit. The session never writes outside `.deslop/cache/` and never modifies source files.

### [LIVE-PARENT-LIVENESS] Parent checks create no child processes

The LSP and MCP check their parent's liveness without launching a command for each probe. Windows uses a native process handle and a zero-timeout wait; Unix retains its signal-zero check. A running process is alive, and a missing or exited process is dead. Access-denied or unknown probe errors remain conservatively alive. Each Windows handle closes when the probe returns.

`crates/deslop-core/src/process.rs` supplies both servers. The Windows test in `process/tests.rs` checks a live process and a reaped process while `scripts/lib/windows_job_probe.py` accounts for every process created by the probe, including children that have already exited. Platform scope is registered in `crates/deslop/tests/skip_policy_contract.rs`.

### [LIVE-PROFILING] CPU repro evidence

When `deslop-lsp` appears pegged at 100% CPU, capture both diagnosis channels:

1. Run the VS Code command `Deslop: Reveal CPU Report` and attach the markdown output.
2. Restart the extension host with `DESLOP_PROFILE_DIR=~/Desktop`, reproduce the spike, then zip and attach the generated `deslop-lsp-*-firefox-profile.json` file.

The profile path is compiled behind the `deslop-lsp` `profiling` cargo feature and is active only when `DESLOP_PROFILE_DIR` is set. The file is Firefox processed-profile JSON and can be opened at `https://profiler.firefox.com/` for stack inspection.

### [LIVE-EMBEDDING-CONSENT] Explicit live embedding consent

A fresh live session starts with structural + token/LSH signals only. The embedding pass is opt-in at the model boundary. The user selects a model from `embedding/listModels`; `embedding/setModel` is the consent boundary: the selected provider/model is recorded, the embedding cache is invalidated, and embedding work is queued immediately. Agent surfaces must not call this boundary autonomously or infer a preferred model.

Embedding refreshes are always low priority with bounded batches and yield states between them so the LSP transport, watcher, and editor remain responsive. `latest_report` serves the last complete structural/token report until the embedding-enhanced generation is ready.

Progress is observable: `queued`, `starting`, `running`, `complete`, `failed`.

The terminal phase is a function of **the embeddings the pass produced**, never of whether the pipeline returned a report. A refresh that indexed no subtrees while attempting some has produced no semantic axis at all: it terminates `failed`, with `done = 0` and a message naming the provider failure, and `latest_report` keeps the last good generation. Committing that embeddings-off snapshot and announcing `complete` would tell the user the semantic pass ran while every clone that needed it is missing from the report — a false negative with no surface on which to notice it. Pinned by `deslop-lsp/tests/embedding_failure_progress.rs`; `run_embedding_refresh` converts a zero-embedding pass into a typed refresh failure before any commit.

The one-shot CLI is a different contract: it renders whatever the pass measured, and `EmbeddingProvenance` carries `attempted_subtrees` / `indexed_subtrees` / `failed_subtrees` so a wholly failed pass is visible in the report rather than suppressed (`deslop/tests/ollama_failures.rs`).

A user-approved model switch from either live surface writes the shared workspace embedding settings (`.vscode/settings.json` keys `deslop.embedding.*`). The MCP must not hold a successful model change in process memory only — it writes the settings file so LSP picks it up on config reload.

### [LIVE-STATE] In-process state

```rust
pub struct AnalysisSession {
    pipeline: PipelineSession,
    latest_report: Arc<Report>,
    generation: u64,
    subscribers: Vec<Subscriber>,
    embedding_provider: Arc<dyn EmbeddingProvider>,
}
```

`PipelineSession` carries the file registry, per-file fingerprints, normalised trees, and source bytes ([PIPELINE-INCREMENTAL]). `AnalysisSession` adds orchestration state: the current snapshot, the generation counter, and the subscriber list. All mutable state is reachable from `AnalysisSession`. [STATE-FILE-REGISTRY] is still the only blessed process-global.

### [LIVE-SEED-CACHE] Warm-start seed cache

After the **initial** full pipeline pass, after every **cold-pass install** (the post-cache-seed background refresh), and after every pass that **reloads `.deslop.toml`**, the LSP writes the current report to:

```
{workspace_root}/.deslop/cache/live-report.json
```

**Write is atomic:** write to `live-report.json.tmp`, then `rename()`. Readers always see a complete file or the previous version — never a partial write.

**Format:** canonical `Report` JSON — identical schema to `deslop --output report.json`.

**Use:** the file is an **LSP-private startup cache**, not an IPC channel. On the next LSP startup, [LIVE-CACHE-SEED] (`AnalysisSession::open_for_refresh`) loads it so the editor sees clusters within milliseconds while the cold full pass runs in the background.

### [LIVE-CACHE-DEFAULT] Both caches are on unless the user opts out

The parse store ([PIPELINE-INCREMENTAL]) and this warm-start seed are used by every client without configuration: the fingerprint cache is consulted on every pass and the seed is read on every start. The only ways off are `deslop.incremental = false`, sent by an editor at `initialize`; `[analysis] incremental = false` in `.deslop.toml` ([CONFIG-INCREMENTAL-OPTOUT]); or the CLI's `--no-incremental`. With caching off the seed is neither read nor written, and every start is a full scan.

A restart on an unchanged workspace therefore never presents a from-scratch scan: the seed puts the previous results on screen at once, and the pass that follows is an **update** ([LIVE-PASS-KIND]) whose state says so. The server honours the `incremental`, `minNodes`, `configPath` and embedding settings an editor sends at `initialize` — they are inputs to the seed key ([LIVE-CACHE-SEED-KEY]) — and the process arguments supply only the defaults for an editor that sends none. A server that accepted those settings and ignored them would both compute the wrong key and make the settings do nothing.

### [LIVE-CACHE-SEED] A session answers from the last run's report while the real pass runs

A cold pass over a large workspace takes seconds, and an editor that shows nothing for those seconds looks broken. So a starting session seeds itself from `{root}/.deslop/cache/live-report.json` — the report the previous session left behind — and answers queries from it immediately, while the real pass runs in the background and replaces it.

The seed is a **cache, never a result**. It is offered only at startup, it is never written back by the session that read it, and the first completed pass overwrites every cluster it supplied. A seed that cannot be read at all is not an error: the session simply starts empty and waits for its own pass. `AnalysisSession::open_for_refresh` implements it; [LIVE-CACHE-SEED-KEY] states the compatibility a seed must satisfy before it may be served, and [LIVE-CLUSTER-OFFSET-FRESHNESS] states what a seeded cluster may claim about how current it is.

A start seeded this way is an **update**, not a scan: the restored results stay on screen while the background pass runs, and the state the server pushes says so ([LIVE-PASS-KIND]). A start with no usable seed is the one case the user sees described as a full scan ([LIVE-COLD-START]).

### [LIVE-CACHE-SEED-READINESS] Cached startup is not completed analysis

A cached report may appear while the real pipeline is being built, but queuing changes into a seed-only session must not announce `Idle` as though an analysis pass completed. Cold-pass `Idle` means the real pipeline has been installed and changes already deferred into `AnalysisSession::pending_changes` have been replayed. It does not promise an empty watcher or debounce queue: a later batch follows the normal scheduler lifecycle. `live/scheduler.rs` and `deslop-lsp/src/cache_seed.rs` implement this ordering; deterministic scheduler tests in `live/scheduler/tests.rs` pin deferred delivery and the final state transition.

The LSP retains its latest startup state, including the exact error message when a cold refresh fails. A late `initialized` notification receives that retained outcome instead of interpreting an inactive pass as successful `Idle`. Retaining and publishing startup state use the same order, so a late initial notification cannot overwrite a newer startup outcome with an older one. `deslop-lsp/src/cache_seed/tests/readiness.rs` pins the failed-refresh ordering.

### [LIVE-PASS-KIND] The server says which kind of pass is in flight

Every pass the server runs is one of two kinds, and the server — never the client — says which:

- **Full scan** — no earlier result for this workspace is being served when the pass starts: a first run, a start with caching off ([LIVE-CACHE-DEFAULT]), or a start whose saved result was refused ([LIVE-CACHE-SEED-KEY]).
- **Update** — an earlier result is being served (restored from the seed, or left by the last completed pass) and the pass brings it up to date. A manual refresh with results on screen is an update, because the results stay on screen while it runs.

The rule is stated in terms of what the server is serving, so it cannot disagree with what the client sees: a client is served a result before the pass begins if and only if that pass is an update. The kind is fixed when the pass starts and is never revised while it runs. An update also carries the number of files that caused it whenever the server knows it — the size of the change set for a watcher or editor pass — and omits it otherwise; the startup update behind a seed does not know it yet.

The kind travels with the `running` state on `deslop/analysisState`, so every client renders it from one field ([VSIX-SCAN-STATE](vsix.md#vsix-scan-state-scan-state-is-one-closed-set-decided-by-the-server)). Every pass is announced the same way, whatever caused it: a watcher pass, the startup pass and a manual refresh each push `running` with their kind, then `idle` when they finish. A pass caused by the user editing a buffer speaks only once it has run for 400 ms (`ANNOUNCE_AFTER` in `crates/deslop-lsp/src/pass_announcement.rs`): a keystroke's pass usually ends sooner, and announcing each one would redraw every client twice per keystroke; a slow one is announced once as the update it is and then settles `idle`. A client that connects late is told the current state again on `initialized` ([LIVE-CACHE-SEED-READINESS]), so the kind never depends on which notification arrived first.

`running` reaches the client while the pass runs, never with its `idle`. Every announced pass runs through `run_beside_readers` (`crates/deslop-core/src/live/notifications.rs`), which frees the tasks that deliver the notice from the thread the pass is about to occupy. Pinned by `live/notifications/tests.rs`.

**For AI.** In `docs/models/live-ipc.td`: `union AnalysisPass { FullScan | Update }` and `Running { started_at_ms: Int, pass: AnalysisPass, changed_files: Option<Int> }`. The kind is `Update` when the session's generation is at least one — a seed was served or a report was published — and `FullScan` when it is zero; `open_for_refresh` already sets the generation from the seed. Producers: `cache_seed.rs` (the startup pass takes its kind from the seed flag), `scheduler.rs::dispatch_pending` (`Update`, `changed_files = changed.len()`; a pass that defers because no pipeline is installed is not announced: its changes fold into the startup pass, which is already announced and settles the state itself), `backend_changes.rs::run_session_change` (`changed_files = Some(1)` for a buffer edit, armed as a `PassAnnouncement` under the session lock and settled before it is released; nothing is armed while the session is seed-only), and `commands.rs::run_full_refresh` (kind by the same generation rule, announced through `LiveService::announced`). Every producer broadcasts on the scheduler's one state channel (`LiveService::announcing_on`). Regenerate with `make _typediagram-gen`; the generated Rust and TypeScript are never hand-edited.

### [LIVE-COLD-START] Reach the server during the first scan

With no matching saved report, the language server opens its IPC endpoint and answers the editor handshake while the first analysis runs in the background. This is the one start that is a full scan ([LIVE-PASS-KIND]); every later start in the workspace is an update. MCP report queries return `-32005` until a measured report is available. A failed first pass retains its diagnostic for subsequent queries. Only an absent endpoint carries instructions to start the server. The first published report is generation one, including when the scan genuinely finds no duplicates. Edits received during the first scan are replayed before the resulting report is served.

### [LIVE-CACHE-SEED-KEY] A seed must have been produced by this run's settings

A cache seed is served to the editor **as an answer**, and an answer computed under different settings is a wrong answer, not a slightly old one. The seed was accepted on one condition — that the bytes deserialise as a `Report`. Nothing else was compared: not the tool version that produced it, not the `min_nodes` it was clustered at, not the configuration that scoped it, not the embedding provider that scored it. A report analysed at `--min-nodes 4` with embeddings on was therefore served verbatim to a session running at `--min-nodes 40` with embeddings off, and [LIVE-CLUSTER-OFFSET-FRESHNESS] then stamped current mtimes over those clusters, so the answer read as **fresh** rather than as a placeholder: byte offsets from a different analysis, pointing into files the editor has since changed, under a duplication figure the user is no longer asking for.

The run that writes the state file therefore records its own identity in `{workspace_root}/.deslop/cache/live-report.key`, one component per line: tool version, canonicalised workspace root, `min_nodes`, the incremental flag, the config file the run actually read — an explicit `--config`, else `<root>/.deslop.toml` when one exists — **and a digest of its bytes** (`config=none` only when neither exists), and the embedding mode plus provider/model/version/dimensions. The loader refuses a seed whose key is absent, unreadable, or different, and deletes the report so the next start is a cold pass. An absent key is a refusal, not a pass: a seed with no recorded provenance is a seed of unknown provenance, which is also how every cache written before the key existed is retired.

The config **digest** is what makes an edited `.deslop.toml` invalidate the seed — the path alone never changes when the user edits it. The editor never passes `--config`, so a key that recorded only an explicit path read `config=none` whatever the workspace file said, and Reload Window served duplicates in files the user had just excluded.

Ordering is deliberate: the report is written first and the key second. A crash between them leaves the previous key, which either still describes the run — in which case the seed is an ordinary earlier generation, which is all a seed ever is — or does not, in which case it is refused. No interleaving produces an accepted incompatible seed. Implemented in `live/cache_seed_key.rs`.

**Written on a config reload:** a `.deslop.toml` edit rescopes the whole report, and the for-AI page tells agents to read this file when MCP is unavailable. So the pass that applies the reload rewrites the report and its key, and no reader of the file sees an occurrence in a path the current config excludes. The rewritten key also matches the next start, so Reload Window after a config edit is instant and current.

**Not written on:** per-keystroke incremental updates ([LIVE-SCHEDULER]) and embedding refresh commits — those used to spam the disk and contributed nothing to startup latency. The MCP never reads this file ([MCP-IPC-CLIENT]); it gets live state via the IPC socket. An agent reading it gets a snapshot that may predate incremental edits, which the for-AI page says.

### [LIVE-STATE-FILE] State file (alias)
`[LIVE-STATE-FILE]` is an alias for the `.deslop/cache/live-report.json` warm-start cache specified in full by [LIVE-SEED-CACHE]: written atomically on the initial full pass, on each cold-pass install and on each `.deslop.toml` reload, holding canonical `Report` JSON. It is the LSP's startup cache and the on-disk path named in the MCP's `LspNotRunning` recovery payload ([MCP-IPC-DISCOVERY]); it is not an IPC channel and is not rewritten on other incremental passes. Prefer the [LIVE-SEED-CACHE] tag for new references.

### [LIVE-IPC-SOCKET] IPC endpoint

The LSP exposes its in-memory `latest_report` directly through a local IPC endpoint. **This is the only read path used by the MCP.** No on-disk cache is consulted on the read side.

- **Unix/macOS:** `{workspace_root}/.deslop/cache/deslop.sock` (Unix domain socket) — the default when the complete path fits the platform's Unix socket address. Longer paths use authenticated TCP, including when Unix transport is explicitly selected. Rust's socket address validation determines the platform limit.
- **Windows:** TCP loopback per [LIVE-IPC-TCP] — Windows has no Unix sockets, so `deslop-lsp` binds `127.0.0.1` and publishes the endpoint in a discovery record.

The LSP creates the endpoint on startup and removes its on-disk artifacts on clean shutdown. The MCP connects on demand (lazy, not persistent). Protocol: line-delimited JSON-RPC 2.0 on both transports.

A `report/subscribe` client is released the moment it disconnects, not when the next generation fails to reach it. A subscriber sends nothing after its request, so the server reads that connection until end of file; reaching it ends the subscription, which frees the connection's thread, both socket halves and its broadcast receiver. Without this, every MCP server that exited left one of each behind for as long as the workspace stayed unchanged: about one thread, two descriptors and 240 KiB per departed subscriber. `disconnected_subscribers_release_their_receiver_without_a_generation_bump` (`crates/deslop-lsp/tests/memory_lsp/ipc_subscribers.rs`) runs 24 subscribe-and-disconnect cycles against the real server and requires no receiver left and at most 4 KiB of heap growth.

### [LIVE-IPC-TCP] TCP loopback transport

Where Unix domain sockets do not exist (Windows), the workspace's socket path exceeds the platform limit, or `deslop-lsp` is started with `--ipc-transport tcp`, the IPC server binds an OS-assigned TCP port on `127.0.0.1` and publishes a **discovery record** at `{workspace_root}/.deslop/cache/deslop.port`. The record is the `IpcEndpointFile` wire model (typeDiagram, `docs/models/live-ipc.td`): `{ "port": <u16>, "token": "<64-hex>" }`.

- **Token gate.** The token is fresh per LSP session (128 bits of OS entropy, hex-encoded). A TCP client must present it as the **first line** of every connection, before any JSON-RPC; the server drops mismatching connections without a response. This keeps the analysis server closed to other local processes and turns a stale record colliding with a foreign listener into a clean failure instead of a garbage exchange. Unix-socket connections present no token — the filesystem already permission-guards the socket (the record itself is written `0600` where Unix permissions exist).
- **Same protocol.** Past the token line, both transports carry identical line-delimited JSON-RPC ([LIVE-IPC-SOCKET] method table applies verbatim).
- **Platform-neutral by construction.** The TCP path is plain `std::net` compiled on every platform. The long-root E2E test (`crates/deslop-mcp/tests/transport/workspace_paths.rs`) exercises automatic TCP selection on Unix; `crates/deslop-mcp/tests/tcp_transport.rs` exercises the Windows transport.
- The transport choice lives in `deslop_core::live::transport::IpcMode` (`platform_default()`: Unix socket where available, otherwise TCP).

### [LIVE-WATCHER] File watcher

**The watcher runs only in `deslop-lsp`.** `deslop-mcp` watches nothing at all — it learns about changes from its `report/subscribe` connection ([MCP-NOTIFICATIONS]).

Use the `notify` crate (cross-platform, zero C deps). Watch the workspace root recursively, filtered by `LanguageParser::file_extensions()`. Debounce: **250 ms** of quiet after the last event, capped at **2 s** total accumulation so a formatter burst doesn't starve the scheduler.

Events matching `[EXCLUSION-CONFIG]` `exclude` patterns are dropped before debounce. The watcher has no hidden-directory filter and no `.gitignore` pass, so [CONFIG-EXCLUDE-BUILTIN] is its only built-in filter; it must bind the workspace root into the `ExclusionConfig` (`with_scan_root`) or that rule cannot tell a `node_modules` inside the workspace from one the workspace merely sits under.

The LSP supplements the watcher with `textDocument/didChange` and `workspace/didChangeWatchedFiles` from the editor — belt-and-suspenders for in-buffer edits where the OS watcher may lag. Both paths converge on the same `AnalysisSession`.

### [LIVE-WATCHER-OWN-OUTPUT] The server's own writes are not changes

Every event under the workspace's `.deslop/` directory is dropped before debounce, whatever its kind: the server writes its live report, seed key and IPC endpoint there, and discovery never analyses it. Without this, each cache save (a temporary file renamed into place, a new cache directory) started a pass of its own and was announced as an update of files nobody touched. The directory is matched both as given and as the OS reports it (`/var` vs `/private/var` on macOS). Pinned by `the_servers_own_cache_writes_never_start_a_pass` and by `crates/deslop-lsp/tests/state_file_and_ipc/pass_kind.rs`, whose one-file edits must count one changed file.

### [LIVE-WATCHER-DELIVERY] Bursts retain every admitted change

Every path admitted by the watcher reaches the scheduler in arrival order, including bursts larger than the former 256-path queue and events received during an analysis pass. Repeated paths within one callback coalesce; the same path in a later callback remains a new change. Delivery uses a queue without retry threads or polling timers. A closed scheduler receiver lets the watcher callback return promptly.

When the watcher closes its sender, the scheduler drains accepted paths and dispatches the final pending changeset without waiting for the debounce timeout. An installed pipeline finishes that pass before the scheduler stops; a seed-only session retains the changes for replay during cold installation ([LIVE-CACHE-SEED-READINESS]). `live/watcher/tests/delivery.rs` pins queue retention and closure, and `live/scheduler/tests.rs` pins final dispatch with a deterministic clock. Their implementations are `live/watcher.rs` and `live/scheduler.rs`.

The real LSP fixture in `crates/deslop-lsp/tests/live/bursts.rs` checks the complete watcher-to-report loop: a burst of new source files, clone removal and restoration, and directory deletion. Its assertions preserve file counts, cluster kind and rank, occurrence paths, and complete cluster and metric equality.

### [LIVE-WATCHER-DIRECTORIES] New and renamed directories retain their contents

A directory creation or rename can arrive after its first children were written but before the operating system installed recursive watches. Admit the structural directory event and reconcile its current source files through the existing discovery and incremental analysis paths. Renames must also evict membership and cached ignore rules under the old path. Resolve changed-path aliases before applying workspace boundaries: a source target outside the workspace must not enter its report. Watched configuration aliases retain their separate policy-refresh route. The resulting report includes every admitted file, including empty source files, without relying on another child event.

Keep the original workspace's configuration and ancestor ignore rules, including new rules inside the changed subtree. Reconcile only the affected subtree; do not traverse unrelated sibling subtrees or perform discovery in the watcher callback. Excluded build and dependency directories must remain excluded before traversal. Discovery must complete successfully before its results can justify deleting corpus membership; an unreadable subtree is not an empty subtree. Preserve ordinary non-source file filtering and no-op report behavior. The real LSP burst test in `crates/deslop-lsp/tests/live/bursts.rs` and deterministic directory-event tests cover the watcher and session implementations.

### [LIVE-WATCHER-RESCAN] Recover when the operating system loses events

A notification marked as requiring rescan must schedule workspace reconciliation even when it has no paths or an otherwise irrelevant event kind. Reload configuration and ignore rules because their changes may also have been lost. Reuse directory reconciliation to add or update discovered files and evict previously tracked files that are absent or no longer admitted. This full traversal is recovery from an explicit lost-event notification, not a periodic task. After reconciliation, the scheduler returns to its ordinary idle wait.

### [LIVE-WATCHER-REMOVAL] Known non-source file removals need no analysis

A removal explicitly identified as a file must match a supported source extension to enter the scheduler. Watched configurations and ignore-rule files always bypass that filter. Source-file removals bypass current exclusions so a formerly admitted file can still leave the corpus. Directory removals and removals with an unknown or other kind keep every path, regardless of extension, because they may invalidate source descendants or aliases. `live/watcher.rs` implements the policy; `live/watcher/tests/delivery/removals.rs` pins every event class and exclusion bypass.

### [LIVE-WATCHER-CONFIG-COST] Unrelated file events avoid config resolution

Checking whether an event names a watched configuration must not canonicalise every unrelated build file. The watcher and incremental pipeline use the same matcher in `config/paths.rs`, so repeated pipeline admission checks retain the same lookup bound. Exact registered paths match directly. Config filenames reached through parent-directory aliases and differently named leaf symlinks still resolve normally; uncertain Unicode, case, and platform filename aliases retain the conservative filesystem lookup. Missing unrelated paths need no canonical lookup. This changes lookup cost only, preserving event admission and configuration reload behavior. Resolver-call and alias assertions in `config/paths/tests.rs` pin the shared contract without requiring the `live` feature.

### [LIVE-SCHEDULER] Re-analysis scheduler

After the watcher emits a coalesced changeset:

1. Calls `PipelineSession::update_files(changed: &[PathBuf]) -> Option<Report>`.
2. Pipeline reuses fingerprint and embedding caches.
3. Returns `None` when the changeset touched no analysed file ([LIVE-SCHEDULER-NOOP]); steps 4-5 are then skipped entirely.
4. Recomputes clustering + ranking over the updated fingerprint set.
5. Atomically swaps `latest_report`; bumps `generation`.
6. Broadcasts the new generation through `report_changed` so both LSP push notifications and IPC `report/subscribe` subscribers receive the same event ([LIVE-IPC-SOCKET]).
7. **Does NOT** rewrite `live-report.json`, unless the changeset reloaded `.deslop.toml` ([LIVE-SEED-CACHE]).

Single-threaded per session. Consecutive queued changesets merge before dispatch.

Budget: ≤ 10 changed files, warm cache, 100 K-LOC → **< 500 ms**. Miss the budget → `tracing::warn!` with timing breakdown.

### [LIVE-SCHEDULER-IDLE] Quiet workspaces stay asleep

The scheduler waits for a watcher event while no file changes are pending, including after a completed pass. Debounce timers run only while changes are queued. Time spent idle never becomes a burst of overdue timer ticks when the next change arrives. Closing the watcher channel drains and dispatches accepted work before the scheduler stops ([LIVE-WATCHER-DELIVERY]).

### [LIVE-SCHEDULER-REST] A pass earns a rest

Live analysis never takes more than a quarter of the time on a workspace, however large it is and however fast files change. When a pass ends, the scheduler measures what it cost on its clock and starts no pass for the next `REST_FACTOR` (3) times that cost, up to `REST_CAP_MS` (5 minutes). Changes that arrive during the rest are kept, coalesced, and analysed together in one pass when the rest ends; none is dropped. A pass that cost a few milliseconds rests for a few milliseconds, so small workspaces and no-op passes behave as before. The final drain on a closed watcher ([LIVE-WATCHER-DELIVERY]) does not wait for a rest. Each pass logs `live pass complete` with `cost_ms` and `rest_ms`. `live/scheduler.rs` implements it; `live/scheduler/tests.rs` pins it with a stepping clock.

### [LIVE-SCHEDULER-REMOVAL-COST] Removed paths use the corpus index

A removed path that matches no analysed file must be rejected through the corpus path index without scanning every analysed path. Matching leaves and whole subtrees are still evicted, while a component-prefix sibling such as `pkg_twin` survives removal of `pkg`. Lookup work grows with the matching files plus the logarithm of the analysed file count.

A path already known to be missing resolves its nearest surviving ancestor directly, without first attempting a doomed canonical lookup of the missing leaf or its removed parents. Existing paths retain native alias resolution, and dangling symlinks retain their fallback behavior. Corpus updates, editor buffers, and path guards share `pipeline/open_buffers.rs::canonicalise_path`. `pipeline/session/change/tests.rs` keeps the one-resolution assertion even when a parent is absent and checks existing-file and real/broken-symlink controls; `tests/live/scope.rs` pins removal of a buffer whose parent directory disappeared.

### [LIVE-SCHEDULER-REGISTRY-BOUNDED] File handles end with the file

A long-running session holds one file handle per file it currently analyses, no more. A file that cannot be analysed is skipped and holds none, whether it was found at startup or broke later; once repaired it gets a fresh handle. Deleting a file releases its handle; saving a file by writing a temporary copy and renaming it over the original, as many editors do, leaves the handle count where it was. A path that comes back after removal gets a fresh handle, so nothing cached under the old handle can attach to the new file. `tests/live/file_handles.rs` drives delete, recreate and rename cycles through a live session and asserts the handle count equals the analysed file count after every step.

### [LIVE-SCHEDULER-HEAP-STEADY] Heap returns to where it was

A live session that is edited and then put back holds the same heap it held before. Each edit runs a fresh analysis pass, so anything a pass keeps for good (a cache keyed on a thread that has exited, a copy of every node-kind name per worker, a report generation nobody reads, unshrunk `CorpusStore` fingerprint/signature shard capacity or session map capacity after files enter and leave mid-corpus) grows with every keystroke or branch switch and has no ceiling. Node-kind names are kept once for the whole process, never once per worker thread: the set of names is fixed by the grammars, so it stops growing once each kind has been seen. `CorpusStore` reserves exact space when splicing into a shard segment and reclaims excess capacity on removal, and per-file session maps and `FreshnessTracker` shrink excess capacity after bursts leave. Warm-started cache-seed refreshes build an edit-capable `PipelineSession` so live edits re-pair incrementally instead of re-pairing the whole corpus. The `memory_live` and `memory_lsp` test targets ([TEST-MEMORY-BINARY]) edit, restore, delete, recreate, rename-save, and burst-churn files through live and LSP sessions, then count live heap bytes across rounds that each return the workspace to the same bytes, and require the count to stay put.

### [LIVE-SCHEDULER-HEAP-PASS-PEAK] One edit borrows heap in proportion to the session

A saved edit's pass may allocate a working set beside the session's resident data, but that working set scales with what the session holds, never with corpus size times worker count. The `memory_live` target's `one_edit_pass_borrows_heap_in_proportion_to_the_session` warms a session of near-duplicate classes and holds one edit's peak heap to `MAX_PASS_PEAK_PERCENT` of the heap at rest. The per-worker gate memos were the case this rule names ([FUSED-CONTENT-GATE-MEMO-SPARSE]).

### [LIVE-SCHEDULER-HEAP-LOOKUP-PEAK] One snippet lookup borrows heap in proportion to the snippet

The parts of a snippet nest: a long sum holds a shorter sum, which holds a shorter one again. A lookup compares every part with the workspace ([MCP-TOOL-FINDSIMILAR-EXISTING]), so it reads each part's text from the one snippet and copies none of them; copies would grow with the square of the snippet. The `memory_live` target's `a_nested_snippet_lookup_borrows_heap_in_proportion_to_the_snippet` doubles a nested snippet and holds the borrowed heap to `MAX_DOUBLED_PERCENT` of the shorter one's.

### [LIVE-SCHEDULER-HEAP-RETURN] Freed pass memory returns to the OS

Every live pass frees its working set when it ends. `deslop-lsp` runs on the system allocator ([DECISION-ALLOCATOR]). On macOS Darwin's default `xzone` allocator otherwise retains freed `MALLOC_SMALL` and `MALLOC_LARGE` segments as dirty pages charged to the process's physical footprint until system memory pressure — stranding 88–150 MiB on medium Rust repos and 285–600+ MiB on Flutter Dart repos even when live heap drops near zero. On macOS stdio startup, `deslop-lsp` therefore opts in to `MallocSpaceEfficient=1` (via in-place `exec` before the runtime starts, unless the caller already set `MallocSpaceEfficient`), enabling aggressive `madvise` reclamation of empty segments while keeping the system allocator and preserving PID, PPID, and stdio descriptors. Both live heap and OS physical footprint must return near baseline after repeated saves and corpus withdrawal. Pinned by `crates/deslop-lsp/tests/live/footprint_return.rs` and `scripts/reports/lsp_heap_return.py`; `scripts/reports/lsp_footprint.py` records steady-state runs in `docs/reports/lsp-footprint.md`.

**Current headroom (not a leak, still optimisable).** The steady-state footprint is flat. Signatures are stored as two-byte slot codes ([LSH-SIGNATURE-SLOT-CODES]); what remains is mostly that pool plus incremental pair-reuse state, kept in RAM for fast edits and tracked in [performance.md](../plans/performance.md#memory).

### [LIVE-SCHEDULER-HEAP-PROVED] Freedom from leaks is proved where the prover reaches, measured elsewhere

Three checks cover leaks, each where the others cannot see:

- **Proved.** Every Kani harness runs with CBMC's `--memory-leak-check`, so a harness also proves that each block it allocates is freed. The segment harnesses in `signature_segment/proofs.rs` cover building, removing and sweeping, on fixed inputs of at most two signatures. They do not cover `splice`, which needs more memory than a CI runner has, nor the language server as a whole.
- **Counted.** `scripts/reports/lsp_footprint.py` runs macOS `leaks` on a live server and fails on any leaked block of up to 32 KiB. Larger blocks are not counted, because `leaks` reports live hash tables of that size as leaked.
- **Watched.** A larger leak shows as growth in live malloc bytes across edits, in the same script and in the `memory_live` tests.

### [LIVE-SCHEDULER-MEMORY-CEILING] A session over its memory ceiling sheds reuse state

A live session has a memory ceiling, `memory_ceiling_mib` under `[tuning.live]` in `.deslop.toml`, 4096 MiB by default. A ceiling of zero is refused at config load, by key and file. Before each pass pairs anything, the session reads the process's physical footprint ([OBSERVE-FOOTPRINT]). When the footprint is above the ceiling the session:

- logs a warning, `live memory ceiling reached`, carrying `footprint_mib` and `ceiling_mib`;
- drops what it keeps only to make the next edit cheaper: the previous pass's pairs and per-pair verdicts ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS], [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]);
- pairs and measures the whole corpus on that pass, as a one-shot scan does, and keeps none of it afterwards.

The check runs on every pass, so a session whose footprint falls back under the ceiling keeps reuse state again from its next pass. Shedding costs time, never accuracy: the pass publishes exactly the report an unconstrained session publishes. `tests/live/memory_ceiling.rs` runs a session under the smallest ceiling beside an unconstrained one through a cold pass and three edits, and asserts the warning's figures, that each constrained edit pairs what a cold pass pairs, and that the two reports are equal after every pass.

### [LIVE-SCHEDULER-NOOP] No-op pass early-out

A changeset whose every path is rejected before it can touch the corpus — an unsupported extension, an `exclude` match, an ignore-rule match ([LIVE-WATCHER]), a removal naming a file the corpus never held, or **an analysed file whose bytes on disk are identical to the bytes already ingested** — leaves the fingerprint set byte-identical. The report is therefore provably identical too, so `update_files` returns `None` and the scheduler:

- does **not** run LSH, embedding, candidate-pair, clustering, or ranking;
- does **not** swap `latest_report`;
- does **not** bump `generation` or broadcast `report_changed`.

The last point is a correctness requirement, not just an optimisation: a generation bump is a promise to every subscriber that the report changed, and honouring it forces the panel, the diagnostics, and every MCP client to re-fetch an identical snapshot.

Only a mutation to an analysed file re-renders. A watched config or ignore-rule path always counts as a mutation ([LIVE-CONFIG-LIVE]) because it re-scopes rendering itself — hide patterns and thresholds — not merely the file set.

Suppression of step 6 keys off the **generation**, never off which paths the changeset held: no filter over paths can be wrong about a generation, and an unannounced generation is exactly what a subscriber does not have.

The scheduler therefore remembers the generation it last announced — seeded at startup from the session, because `initialize` and `reportGet` have already handed subscribers that one — and broadcasts only when the current generation differs from it. Comparing the generation across the pass instead would be a bug: every read calls `refresh_if_stale` ([LIVE-CLUSTER-OFFSET-FRESHNESS]), which ingests pending edits and advances the generation *without* broadcasting, and on a busy editor that read path routinely beats the watcher to the same edit. The pass that follows then finds nothing left to do, and a scheduler asking "did *I* change anything" would go silent on a generation nobody had heard about — freezing the panel on a stale report. Asking "have subscribers heard this generation" covers both origins.

`analysis/state` (`Running` → `Idle`) is still broadcast for every pass — it carries the pass kind ([LIVE-PASS-KIND]), drives the panel's progress indicator, and costs one enum on the wire.

Without this early-out, steps 4-6 ran on every filesystem event the watcher delivered. One production LSP session spent **11h17m of CPU across 1086 passes** on a 172-file workspace, re-deriving 4,972 clusters from 422,711 fingerprints and 366,765 candidate pairs roughly every 30 seconds; 139 of 157 logged passes published a byte-identical report (#299).

Editors re-deliver the same buffer constantly — `textDocument/didChange` fires per keystroke, atomic saves emit write-then-rename pairs, and a build rewriting ignored output trees floods the watcher — so the unchanged-bytes gate carries most of the traffic in practice. A second production session ran **53 whole-corpus renders in two hours**, 24 of them back-to-back at an 11-second cadence over ~262,000 fingerprints, holding `deslop-lsp` at 99.9% CPU and 2.35 GiB RSS; the announcements those passes emitted drew 281 `reportGet` round-trips for a report that never changed (#314).

### [LIVE-CONFIG-LIVE] Live `.deslop.toml` reload
Editing `<root>/.deslop.toml` (or the explicit `--config` override) is a watched change ([LIVE-WATCHER]): the watch set always includes the canonical and as-given config paths. When such a file lands in a changeset, the scheduler reloads the exclusion config and re-evaluates the whole live corpus against it — dropping files the new `exclude` patterns now match and re-discovering files a removed pattern re-admits — then bumps the generation like any other pass ([LIVE-SCHEDULER]). A malformed config is logged at `warn` and the previous exclusion is kept; a typo never bricks the daemon or empties the report.

### [LIVE-CONFIG-STARTUP] Config edits during the cold scan
The session reads `.deslop.toml` when the cold scan starts, but the watcher only attaches once that scan returns — two minutes on a large checkout. An edit inside that window raises no event, so without a recovery step the live report keeps the old scope until the file happens to change again, while the CLI already reports the new figure for the same tree.

The server therefore snapshots the bytes of every watched config path (`ConfigBaseline`) **before** the session reads them. The watcher attaches first and diffs second: any path whose bytes were created, rewritten or deleted since the snapshot is delivered to the scheduler exactly as a live edit would be, and [LIVE-CONFIG-LIVE] rescopes the corpus and publishes a new generation. An edit after the diff raises a real event, so nothing falls between the two. A cache-seeded startup needs no extra step: its watcher attaches before the cold pass reads the config, and edits during that pass are queued and replayed on install ([LIVE-CACHE-SEED]).

A config that cannot be read when the server starts fails the first scan, and the failure names the file. The server keeps watching it: each later save starts the first scan again, so fixing the file brings the results up without restarting the editor. A manual refresh that finishes while the first scan is still running wins: the older scan's result is discarded, so saves made since the refresh are never lost. Pinned by `a_config_broken_at_startup_recovers_when_it_is_fixed` in `crates/deslop-lsp/tests/state_file_and_ipc/pass_kind.rs`.

### [LIVE-DELTA] Report deltas

`ReportDelta` is the wire diff between two generations. LSP subscribers consume deltas instead of full snapshots so update traffic stays small.

```rust
pub struct ReportDelta {
    pub from_generation: u64,
    pub to_generation: u64,
    pub clusters_added: Vec<ReportCluster>,
    pub clusters_removed: Vec<String>,
    pub clusters_updated: Vec<ReportCluster>,
    pub literal_findings_added: Vec<LiteralFinding>,
    pub literal_findings_removed: Vec<String>,
    pub literal_findings_updated: Vec<LiteralFinding>,
    pub metrics: RepoMetrics,
    pub cache_stats: CacheStats,
    pub tool_version: String,
}
```

`ChangeSummary` reports the three clone-cluster counts, the three literal-finding counts, and `worst_mass`; it contains no evidence score.

Cluster ids are stable across runs ([REPORTING-CONTEXT §"How to read the report format"]). Clients that miss generations ask for a full snapshot via `report/get`, then resume delta consumption at the snapshot's generation.

**A delta from generation 0 is a restatement, never a diff.** Generations start at 1, so when `since_generation` names a generation the server no longer holds (or 0), it answers with `from_generation: 0`, every live cluster in `clusters_added` and nothing in `clusters_removed` — it has no baseline to name removals against. A client **replaces** its cluster list with a restatement; it never merges one. The VSIX seeds its first report at generation 0, so the first change after startup always arrives as a restatement; merging it kept every cluster the server had dropped since the seed, and after a `.deslop.toml` exclusion the percentage moved while the excluded file's clusters stayed listed. A restatement carries the server's own current generation, so the client accepts it even when its own label has run ahead of the server, rather than rejecting every later report.

**A cluster whose id survived is updated when any cluster field changed.** Cluster diffing covers occurrence membership and locations, canonical extent, mass, truncation, diff tags, and rank. Pair evidence and pair classification are not cluster fields and travel only in an explicit pair-comparison response. The comparison is derived from the wire model rather than a hand-written observed-field list, so new cluster fields cannot silently bypass live refresh.

`ReportCluster` therefore derives `PartialEq` in the generated wire module and the delta compares whole values. A field added to `docs/models/live-ipc.td` is covered the day it lands. `is_empty` — which gates the `report/changed` notification ([LIVE-NOTIFICATIONS]) — reads the same verdict. Pinned by `crates/deslop-core/tests/live_delta_field_coverage.rs`, which walks the rendered cluster's own JSON and mutates one scalar leaf at a time rather than naming the fields, so the test cannot drift either.

### [LIVE-DELTA-HISTORY] The server keeps a compact delta history

`report/delta` can diff only against a generation whose baseline the server still holds. It keeps a compact `DeltaBaseline` (sorted cluster and literal-finding ids mapped to canonical 32-byte BLAKE3 digests of their complete wire payloads — releasing each outgoing `Arc<Report>` immediately instead of pinning full copies) for the last `DELTA_HISTORY_GENERATIONS` (8) generations it filed, and releases anything older. A generation is filed when an editor change, a refresh or an embedding change replaces it; a generation published without being filed (a watcher pass, or a stale read refreshing the report) is never held. A delta from a generation the server does not hold is a restatement (above). Keeping full `Report` snapshots across 8 generations pinned ~1.04 GiB of live heap on a 1,046-file Flutter workspace (8 × 130 MiB reports); compact baselines cut that by >100× while preserving exact field-for-field delta semantics. Pinned by `deslop-core/tests/live_delta_field_coverage.rs`, `deslop-core/tests/memory_live/main.rs`, `deslop-lsp/tests/live/delta_history.rs`, and `scripts/reports/lsp_report_history.py`.

### [LIVE-QUERY-API] Query API (LSP-internal)

The `live` module exposes the `LiveApi` trait. The LSP holds a `LiveApi` impl and routes both LSP-transport requests and IPC dispatches to it. The MCP does **not** hold `LiveApi`; every MCP read becomes one IPC round-trip to the LSP-held `LiveService` ([LIVE-IPC-SOCKET]). Single source of truth — no second copy of analysis state exists in the MCP process.

| Method | Input | Output | Purpose |
|---|---|---|---|
| `report/get` | `{}` | `Report` | Full current snapshot. |
| `report/schemaDoc` | `{}` | `SchemaDocPayload` | Return the canonical report and pair-evidence schema markdown without embedding it in every report page. |
| `report/delta` | `{ since_generation: u64 }` | `ReportDelta \| null` | Pull changes since a known generation. |
| `report/forFile` | `{ path }` | `FileReport` | Clusters touching this file. |
| `report/forRange` | `{ path, start_byte, end_byte }` | `Vec<ReportCluster>` | Clusters overlapping the byte range. |
| `report/hiddenCount` | `HiddenCountParams` | `HiddenCountResult` | How many hidden clusters match one `duplicates` query. Until the first pass installs, a session opened from saved results only knows the repository-wide count and returns that. |
| `cluster/byId` | `{ id }` | `ReportCluster` | Fetch by stable id. |
| `pair/compare` | `{ left: { path, start_byte, end_byte }, right: { path, start_byte, end_byte } }` | `PairComparison` | Recompute and return admission evidence for exactly the two named occurrences; never infer endpoints from a cluster. |
| `duplicates/findSimilar` | `{ path, start_byte, end_byte }` or `{ snippet, language }` | `Vec<ReportCluster>` | Parse + fingerprint + LSH + embedding against the live index. No cache mutation. |
| `embedding/listModels` | `{}` | `Vec<EmbeddingModelInfo>` | Enumerate available Ollama models. |
| `embedding/setModel` | `{ provider_id, model_id, endpoint? }` | `EmbeddingProvenance \| null` | Switch the live embedding model; write workspace settings. |
| `session/config` | `{}` | `SessionConfig` | min-nodes, languages, embedding provenance, exclusion config, cache dir. |

### [LIVE-FILE-LOOKUP] One file answers for itself
A caller names a file by its absolute path or by its path from the workspace root. Either is turned into the spelling the report uses (`report_path` in `crates/deslop-core/src/report_render.rs`) and compared whole. A file that only shares a name, such as `Alpha.cs` beside `sub/Alpha.cs`, never matches. `report/forFile`, `report/forRange`, `report/hiddenCount`, the diagnostics, the code lenses and the code actions all use this one rule. Pinned by `crates/deslop-mcp/tests/cli/duplicates_same_name.rs` and `a_namesake_in_another_folder_carries_no_badges_or_findings` in `crates/deslop-lsp/tests/code_lens.rs`.

### [LIVE-RESCAN-FRESHNESS] Single-call rescan freshness
`rescan` (the `deslop.lsp.refreshReport` IPC method) blocks until a fresh full pass completes and returns that pass's report — never one from before the refresh. The `paths` argument is informational; the LSP always runs a full `refresh_full` under the session lock. The response's `generation` and `clusters` fields are drawn from the same post-refresh generation, so one call surfaces the post-edit state — eliminated clusters disappear and surviving clusters carry post-edit offsets without a second call.

### [LIVE-CLUSTER-OFFSET-FRESHNESS] Cluster offset freshness on read
A `cluster/byId` read (and `report/forFile` / `report/forRange` / `duplicates/findSimilar`) returns occurrence byte and line ranges that map onto the current on-disk file — or, for a file an editor holds open, onto its current buffer ([LIVE-OPEN-BUFFERS]) — even when the agent has edited files without an explicit `rescan` between reads. The session re-stats every occurrence path on each IPC read ([LIVE-CLUSTER-OFFSET-FRESHNESS]) and synchronously re-analyses any file whose mtime is newer than last observed, before resolving the cluster. A stale offset that overshoots the post-edit file length would corrupt agent context, so this gate is mandatory on every agent-facing read path, not just `rescan`.

### [LIVE-WORKSPACE-SCOPE] Only workspace buffers enter the session

Open, edit, and close operations validate the resolved path against the pinned workspace root before retaining editor text or changing analysis state. An external scratch file returns `PathOutsideWorkspace`; its text, paths, lines, and clone memberships never enter the workspace report. Missing leaves resolve through the buffer map's canonical surviving parent so unsaved and deleted workspace files remain valid on Windows and through path aliases. The existing live path guard is shared with range queries. Implemented by `live/session_buffers.rs`, `AnalysisSession::guard_path`, and `pipeline/open_buffers.rs::canonical_key`; pinned by both scope tests in `tests/live/scope.rs` and the real LSP deletion test in `deslop-lsp/tests/open_buffers/deletion.rs`, and tracked under [MCP-REPORT-FOLLOWUP].

### [LIVE-OPEN-BUFFERS] Open editor buffers shadow the file on disk

Every live report answer (`deslop/reportGet`, `deslop/reportDelta`) carries, in `analysed_buffers`, the generated `AnalysedBuffer` wire model for each open buffer that report analysed: its path and LSP document version, read under the lock that produced it. CLI and MCP reports omit the field. The `deslop/reportChanged` notification carries the generation and change summary only. It is emitted for editor-driven analysis even when the analysis leaves clone membership unchanged, so the VSIX can release its stale-offset guard without waiting for save ([VSIX-STATE-DIRTY]).
What the editor shows is what gets analysed. From the moment an editor opens a file until it closes it, the session analyses that file from the editor's text, not from the bytes on disk. Every edit the editor reports is applied to that text and re-analysed at once, so a clone the user deletes in an unsaved buffer leaves the report, the diagnostics, the code lenses, the live bubble and every `report/forRange` answer before the file is saved. Restoring the text brings the clone back. Closing the buffer without saving makes the disk the truth again and the report returns to what the saved bytes say.

The rules:

- An opened buffer whose text equals the disk changes nothing ([LIVE-SCHEDULER-NOOP]).
- Selecting an embedding model captures the current editor text and analyses it before rendering the background report. If an edit changes the sources while that job runs, its result is discarded and the current selection is retried against the latest sources; it never overwrites the newer report. Code: `live/embedding_refresh.rs`, `live/api.rs`, `pipeline/session/initialise.rs`. Tests: `deslop-lsp/tests/open_buffers/embedding.rs` and `embedding_refresh_keeps_latest_report_readable_while_provider_is_blocked` in `deslop-core/tests/live.rs`.
- An edit to a file the editor never opened is refused (`buffer_not_open`) and changes nothing — there is no text to apply it to.
- Unsaved text is never written to the on-disk fingerprint cache ([PIPELINE-INCREMENTAL]). A keystroke is not a file state worth persisting.
- A full pass (`refresh_full`, the cold start) reads disk, then re-applies every open buffer before its report is served, so a full refresh never silently reverts to saved bytes behind the user's back.
- When a file is open in an editor and also edited on disk by another actor, the editor's buffer wins until it is closed. The editor shows one text and reports a conflict on save; the report describes that text.
- Removing the disk file or its parent directory preserves any open editor source, including during directory reconciliation and full refresh. Closing that buffer removes the source if no disk file remains. Code: `pipeline/session/change.rs`; tests: `deslop-lsp/tests/open_buffers.rs` and `deslop-lsp/tests/open_buffers/deletion.rs`.

Code: `OpenBuffers` (`crates/deslop-core/src/pipeline/open_buffers.rs`), `AnalysisSession::open_buffer` / `edit_buffer` / `close_buffer` (`crates/deslop-core/src/live/session_buffers.rs`), the `didOpen` / `didChange` / `didClose` handlers in `crates/deslop-lsp/src/backend.rs`. Tests: `crates/deslop-core/tests/live_open_buffers.rs`, `crates/deslop-lsp/tests/open_buffers.rs`, `an unsaved deleted clone is absent from reportForRange` in `clients/vscode/src/test/suite/live-refresh.e2e.test.ts`.

### [LIVE-NOTIFICATIONS] Push notifications

The LSP pushes three notification types to LSP clients (VSIX, other editors):

- `report/changed` — fires after every pass with a non-empty delta. Payload: `{ generation: u64, summary: ChangeSummary }`. Must fire for pure removals — suppressing it is a bug.
- `analysis/state` — fires on `idle → running`, `running → idle`, and on scheduler errors. Every `running` carries the kind of pass in flight and, for an update, the number of changed files when known ([LIVE-PASS-KIND]); the startup pass, buffer-edit passes and manual refreshes announce it too.
- `embedding/progress` — fires around embedding refreshes. Payload: `{ phase, provider_id, model_id, done, total, percent, message? }`. `percent` is `done / total` as a percentage, computed by the engine's single `percent` function ([METRICS-REPO](pipeline.md#metrics-repo-repo-wide-duplication-metrics)) so a progress readout is derived exactly where every other Deslop percentage is ([PRINCIPLES-ONE-CALCULATION](principles.md#principles-one-calculation)).

The MCP **is** an IPC subscriber. It opens one long-lived `report/subscribe` connection over the socket and re-emits each `report/changed` notification to its own client as `notifications/deslop/reportChanged` ([MCP-NOTIFICATIONS]). It never reads `.deslop/cache/live-report.json` and never watches the workspace.

### [LIVE-REPORT-DISPLAY] Human-readable report display
On-screen cluster views (LSP cluster virtual documents, hover bubbles, tree rows) are for humans, not AI: they render `line:column` locations and source snippets, never raw byte offsets. The cluster markdown renderer takes a source lookup and, when source is unavailable, prints the occurrence path alone and omits the snippet block rather than leaking offset internals. The raw JSON report retains byte offsets for AI consumers ([REPORTING-CONTEXT.md](REPORTING-CONTEXT.md)); the display layer translates them.

### [LIVE-PERF-BUDGETS] Performance budgets

| Scenario | Budget |
|---|---|
| Cold start, empty cache, 100 K LOC | Same as a CLI first-run against an empty cache. |
| Warm start, warm cache, 100 K LOC | < 2 s to `ready`. |
| Incremental re-analysis, ≤ 10 changed files | < 500 ms end-to-end. |
| `report/forFile`, 100 K-LOC report | < 50 ms. |
| `duplicates/findSimilar`, ≤ 200-node snippet | < 250 ms. |

Missed budgets → `tracing::warn!` with timing breakdown. Ratchet only.

**Rules inherited.**

No regex on source, no `unwrap`, no panics, `thiserror` for library errors, structured `tracing` only, 500-line file budget, coarse E2E tests only. E2E tests drive the real LSP binary over stdio with a fixture workspace and assert against rendered deltas — never reach into `AnalysisSession` internals.

### [MCP-IPC-DISCOVERY] Client endpoint discovery

The MCP resolves the endpoint per call: try the Unix socket where the platform has one and its complete path fits the socket address; when the path cannot fit, the socket is absent, or it refuses, read the discovery record and dial loopback (presenting the token). When neither endpoint answers, every IPC call returns `LspNotRunning` naming **both** candidate paths so `--root` mismatches stay diagnosable ([Deslop#151]). A stale discovery record whose port no longer listens maps to the same `LspNotRunning`, never a hang. Other connection failures name the workspace and retain the underlying cause. `crates/deslop-mcp/tests/transport/workspace_paths.rs` drives the real binaries under a long root and pins agreement with the CLI's ranked clusters, occurrence paths, counts and duplication percentage.

**Single-shot methods** (one request → one response, connection closes):

| Method | MCP tool consumer |
|---|---|
| `report/get` | `duplicates` |
| `report/schemaDoc` | `schema-doc` |
| `report/forFile` | `duplicates { path, … }` |
| `report/forRange` | `duplicates { path, start_byte, end_byte, … }` |
| `report/hiddenCount` | `duplicates`, `rescan` |
| `cluster/byId` | `cluster-by-id` |
| `pair/compare` | `compare-pair` |
| `session/config` | `session` |
| `duplicates/findSimilar` | `find-similar` |
| `embedding/listModels` / `embedding/setModel` | `session` |
| `deslop.lsp.refreshReport` | `rescan` |

**Long-lived subscription**:

| Method | MCP behaviour |
|---|---|
| `report/subscribe` | One frame per generation bump until the subscriber disconnects. The MCP forwards each frame as `notifications/deslop/reportChanged` to its own client. |

If no endpoint is live ([MCP-IPC-DISCOVERY]), every IPC call returns `LspNotRunning` immediately. The MCP exposes that variant to its own client with an actionable message; it does **not** fall back to a second pipeline. CI / one-shot audits use the `deslop` CLI instead.

### [PERF-BUDGET-TYPE12] Batch CLI cold-pass budget (Type-1/2, no embeddings)
A cold-cache `deslop` batch run over a 100 K-LOC C# corpus with embeddings disabled (structural + token LSH passes only) completes in **< 30 s** on a release binary. This is the CLI counterpart to the daemon budgets above; the embedding pass is excluded because Ollama latency dominates and is bounded separately ([FUSED-EMBED-PROVIDER]). The budget is validated **manually** against a release build on a real corpus — coverage-instrumented `cargo test` triples runtime, so the E2E suite carries only a lax anti-quadratic regression guard plus correctness assertions (every file analysed, ≥ 1 ranked cluster). Ratchet only.
