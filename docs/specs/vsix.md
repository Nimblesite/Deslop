# VSIX — the VS Code extension

The VSIX is the reference client for the Deslop daemon. Other editors can integrate through the LSP ([lsp.md](lsp.md)).

Distribution: one platform-specific `.vsix` per VS Code target attached to each GitHub Release — see [.github/workflows/release.yml](../../.github/workflows/release.yml). Extension id: `nimblesite.deslop-live`. Install via `code --install-extension deslop-live-X.Y.Z-<target>.vsix`, or from the Marketplace/OpenVSX once we set up publisher accounts.

### [VSIX-PRINCIPLES] UX principles

1. **Immediate duplicate feedback.** When typed code matches an existing cluster, [VSIX-LIVE-BUBBLE] appears without waiting for save, CI, or an opened panel.
2. **Silent when the code is clean.** If there are no clusters overlapping the current file, no UI elements appear on that file. The activity bar badge disappears. The editor is untouched. Loudness is reserved for real duplication.
3. **The worst offender is always one click away.** The activity bar icon always jumps to cluster `#1` of the live report. The user never navigates through menus to find duplication hotspots.
4. **Every surface speaks the same schema.** Tree view, hover, code lens, status bar, bubble, webview — all render the same `Report` the JSON file carries. Humans and agents read the same truth.
5. **Never block an edit.** The daemon is a sidecar; analysis runs asynchronously; UI updates ride notifications. A typing pause of 250 ms triggers re-analysis, not every keystroke.
6. **Legible, not decorative.** No animated icons or gradients that obscure content. Severity uses a colour ramp and glyph.
7. **Human-readable before machine-readable.** The VSIX is for developers working in an editor, so ordinary UI labels use friendly file names, line numbers, and columns. Byte offsets are valid in the JSON/AI report and wire schema, but the tree, webviews, bubbles, hovers, status bar, and command titles must not expose raw byte markers as the primary location text.
8. **Reactive end-to-end.** Every surface — tree, decorations, bubble, code lens, status bar, hovers, webviews, badges — derives from `@preact/signals` over the single [VSIX-STATE] store. `deslop/reportChanged` updates settle in one microtask across every surface. Stale UI is a correctness bug per [VSIX-REACTIVITY-INVARIANT], not a polish issue.

### [VSIX-LIVE-BUBBLE] Live duplication bubble — the flagship UX

The bubble reports duplication while the edited code remains under the cursor.

**When it fires.** After every coalesced buffer edit ([LIVE-WATCHER] debounce = 250 ms), the VSIX issues `deslop/reportForRange` ([LSP-CUSTOM-METHODS]) on the range the user most recently touched. The bubble appears when the range belongs to a reported duplicate component and shows membership plus mass only. A cluster whose kind the include set excludes never bubbles ([VSIX-TOP-OFFENDERS-EXCLUDED], [METRICS-TOTAL-INCLUDE]) — the set comes from the server's `metrics.total_includes`, never a client-side calculation. Pair admission has already happened in the engine; the client neither receives nor filters on pair evidence. If nothing matches, no bubble.

**What it looks like.** An inline clone callout followed by a hoverable `ⓘ Details` inlay hint. Hovering over the hint or duplicated code opens the same rich VS Code card, without taking focus from the editor. Anatomy, from left to right:

- **Kind colour** — the bubble uses the category colour from [CLONE-KIND-COLOR](taxonomy.md#clone-kind-color-colour-describes-the-category). Diagnostic severity is configured separately ([SEVERITY-CONFIG](severity.md#severity-config-configuration)).
- **Verdict** — use the engine-authored category and shared title from [CLONE-KIND-LABELS](taxonomy.md#clone-kind-labels-use-the-same-names-everywhere), with informational handling from [CLONE-BUCKETS-STRUCTURAL-ONLY](taxonomy.md#clone-buckets-structural-only-shape-only-is-not-duplication).
- **Count + location** — `× 4 · UserService.cs` in the inline callout. The hover card gives human-readable line numbers for the canonical and other occurrences.
- **Details cue** — hovering opens a card with the verdict, copy count, duplicated mass, canonical location, and all reported occurrence locations. Each non-canonical occurrence has its own **Compare** action against the canonical range, so the user chooses the exact peer. **View cluster** and **Dismiss** remain available.

**How it's rendered.** VS Code doesn't give extensions a free-floating widget over a specific range, so the bubble uses two native editor surfaces:

- Primary: a `TextEditorDecorationType` with `after.contentText` attached to the end of the duplicated range's last line, carrying the cluster slug, the kind title, and the occurrence count, painted in the kind colour. This is the always-visible indicator.
- Secondary: an `InlayHint` at the edited range's end displays `ⓘ Details` and carries the shared hover card. The additive VSIX hover provider presents that card when the user hovers over the duplicated code ([VSIX-HOVER-PROVIDER]); the LSP does not advertise a hover provider ([LSP-HOVER]).

The decoration and inlay hint never steal the caret. Neither surface shows pair-only scores ([FUSED-PAIR-SIGNALS]); comparison requires selecting an occurrence.

**Ghost-line mode (opt-in, `deslop.liveBubble.mode = "ghost"`).** A whole-line decoration paints a dimmed, italic callout at the edited range. It changes no buffer text and has no inlay hint; switching back to inline restores the hoverable cue in Classic presentation.

**Presentation (`deslop.liveBubble.presentation`).** `classic` is the default and restores the hoverable `ⓘ Details` cue and full card. `compact` keeps the less intrusive 0.36.0 inline callout with no detail inlay and the brief hover card: slug, copy count, canonical path, and existing actions. The setting changes presentation only; both choices use the same report, admission, inline text renderer, and dismissal path. Changing it repaints an active bubble without another edit. In ghost-line mode there is no detail inlay in either presentation.

**Cooldown + budget.**
- Bubbles don't flicker: once shown for a range, the same cluster on the same range stays bubbled until the user moves out, even if debounce re-fires. Cluster stability across re-analyses ([LIVE-DELTA]) makes this trivial — same id, same bubble.
- The live-bubble query has a 250 ms budget on the daemon side ([LIVE-PERF-BUDGETS]); if it misses, the bubble is skipped for that edit cycle and will try again on the next debounce. No stale bubbles.
- The same pause that dispatches the probe is the pause that re-analyses the dirty buffer, so the refreshed report routinely lands around the probe. A refresh landing while the probe is in flight makes its answer stale ([VSIX-STATE-DIRTY]: the store's revision moved on), and a stale answer never paints. A probe that answered just before the refresh did so against a projection that still hid the edited file, so it could show nothing. In both cases the edit earned its bubble: the client re-issues the probe against the fresh report at once, cancelling an in-flight one, rather than skipping the edit cycle. A probe settled against an analysed buffer is final, and a buffer edited again in the meantime is left to its own debounce.
- At most one bubble visible per editor at a time (the highest-mass cluster overlapping the most-recently-edited range). Users reading a report do not need N bubbles competing for attention; the tree view ([VSIX-ACTIVITY-BAR]) shows all of them.

**Dismissal.**
- `Escape` dismisses the bubble until the next edit re-triggers.
- Clicking a `Dismiss for this cluster` action in the expanded card suppresses that cluster id for the session. Session-scoped, never persisted — the next day, the duplication is real again and we say so.
- `deslop.liveBubble.enabled = false` turns the bubble off globally for users who want the rest of the VSIX without the in-your-face moment. Off-by-default is **not** a setting we ship — silence-when-clean already gives users a tolerable floor; the bubble is on from the first install.

**Why this is the headline.** No competitor ([comparison.md](comparison.md)) tells a developer about duplication at typing time. PMD CPD runs on CI. jscpd runs on CI. SonarLint flags on save, after the thought is already committed. JetBrains' inspection flashes a Problems panel entry you have to look for. Deslop *shows the duplicate to the developer inside the IDE, inline with their cursor, as they type the thing*. First tool to do it. Called out on the Marketplace listing, the README, and every demo GIF.

### [VSIX-BUNDLE] Extension bundle

The VSIX ships:

- The extension TypeScript (`clients/vscode/src/extension.ts`, under 500 lines per CLAUDE.md; UI logic split into `webview/`, `tree/`, `decorations/`, `commands/`).
- A pre-built `deslop` CLI binary per platform, colocated with the server binaries for process-local PATH exposure after verification.
- A pre-built `deslop-lsp` binary per platform (darwin-arm64, darwin-x64, linux-x64, linux-arm64, win32-x64). Download-on-first-activate is **not** acceptable — the extension either works offline immediately or it doesn't install.
- A pre-built `deslop-mcp` binary per platform, colocated, registered with any MCP-aware VS Code host (Claude Code, Copilot Chat with MCP, etc.) via the extension's MCP contribution point.
- `shipwright.json` at the VSIX extension root. The manifest is the package authority for required executable components, expected versions, host startup checks, and allowed native files under `bin/<platform>/`.
- The shared `deslop-report-view` webview bundle (preact + no external CSS framework; see [webview-runtime.md §VSIX-WEBVIEW](webview-runtime.md#vsix-webview)).
- The extension's own `schema_doc.md` pulled from `docs/specs/REPORTING-CONTEXT.md` at build time — the same `include_str!` content the report embeds. Drift is impossible.

### [VSIX-BINARY-VERSIONING] Binary versioning + PATH exposure

**One version, one zip.** The bundled `deslop`, `deslop-lsp`, and `deslop-mcp` binaries ship inside the VSIX and are versioned **lock-step** with the extension. Version `X.Y.Z` of the VSIX always contains version `X.Y.Z` of the binaries — no independent bumps, no "works with any binary ≥ …" fuzziness. The publish workflow ([VSIX-PUBLISH]) builds the Rust workspace and the TypeScript extension in the same job so the binaries that leave CI are the ones the Marketplace listing installs. No post-install downloads, no network dependency at activation time, no drift between the bundled binary and the wire contract the extension speaks.

**Manifest-backed activation.** On activation, the extension loads `shipwright.json` from the extension root and reads `hosts.vscode.activationVerifies`. Required components, currently `deslop-lsp` and `deslop-mcp`, must be resolved and version-checked before the LSP client, MCP integration, file watchers, workspace parsing, or live analysis starts. The manifest's `expectedVersion`, component id, binary name, platform map, and required flag are authoritative; `package.json` must not become a second source of truth for executable compatibility.

**Overrides are resolver inputs.** Resolution is manifest-driven: the resolver tries each source the component declares, in order, and verifies every candidate against the manifest before use. Deslop's shipped manifest declares exactly two sources for `deslop-lsp` and `deslop-mcp`:

1. `deslop.lspPath` / `deslop.mcpPath` — an absolute path the user sets deliberately (the override).
2. The binary bundled under `${extensionPath}/bin/${platform}/`.

Nothing else is consulted — no `PATH` search, no environment variable, no cargo-bin, package-manager, or download fallback. The extension runs the binary it shipped with, or the one the user explicitly pointed at, or activation fails loudly. An override that resolves to the wrong component, wrong version, or a non-executable file blocks activation with a visible error instead of silently falling through to the bundle. A bundled binary mismatch blocks activation because the package itself is corrupt. Missing required binaries block activation; optional components may degrade only when the manifest marks them optional. The resolver library additionally supports manifest-declared environment inputs (`env.pathVar` / `env.dirVar`) for other hosts, but Deslop's manifest does not enable them.

If the verified bundled directory is selected, the extension may prepend that directory to the current VS Code process's `PATH` so integrated terminals, task runners, and Run/Debug can invoke `deslop` directly. This change is process-local — the extension never modifies `~/.bashrc`, `~/.zshrc`, PowerShell profiles, or `launchctl` environment. A user who wants the CLI available outside VS Code should install via `brew install nimblesite/tap/deslop` (Homebrew) or `scoop install deslop` (Scoop, after adding the [Nimblesite bucket](https://github.com/Nimblesite/scoop-bucket)); the VSIX does not try to be a system package manager.

Activation binaries are resolved once per session; a `Deslop: Reveal Active Binary` command (under [VSIX-COMMANDS]) shows the path, source, component id, and version that were accepted so a user debugging a mismatch can see the resolver result without reading logs. Package verification is covered by [DEPLOY-VSIX-PACKAGE] and release gates by [DEPLOY-CI-GATES].

#### [VSIX-BUNDLED-BINARY-TESTS] Extension tests use the bundle

VSIX tests must exercise the same binary layout the installed extension uses: `${extensionPath}/bin/${platform}/`. Test configuration must not point `DESLOP_BINARY_DIR`, `DESLOP_LSP_PATH`, or `DESLOP_MCP_PATH` at `target/release`, `~/.cargo/bin`, Homebrew, Scoop, PATH, or any other external install. The Makefile stages the release binaries into the extension bundle before `vsix-test`, `vsix-coverage`, and `vsix-test-ollama` run, then clears the override environment variables in the VS Code test host. Runtime uses the absolute bundled paths in `${extensionPath}/bin/${platform}/` and does not prepend that directory to PATH.

Before test entry points run, installed `deslop`, `deslop-lsp`, and `deslop-mcp` binaries are removed from the cargo install path and the build fails if any of those commands still resolve on `PATH`. A passing extension test must prove `resolvedLsp.source = "bundled"` and `resolvedMcp.source = "bundled"` so a stale machine-level install cannot hide a broken VSIX package.

### [VSIX-ACTIVATION] Activation

Activation events:

- `onLanguage:csharp`, `onLanguage:rust`, `onLanguage:python` — mirror the supported language set; extending requires a VSIX rebuild when `deslop-core` adds a language.
- `onCommand:deslop.openReport` — cold activation when the user explicitly asks for the report.
- `workspaceContains:**/*.cs`, `**/*.rs`, `**/*.py` — pre-warm the LSP on project open.

On activation: load `shipwright.json`, verify all required VS Code activation components from `hosts.vscode.activationVerifies`, then spawn the resolved `deslop-lsp` binary rooted at the first workspace folder and wire up the VSIX UI surfaces below. Multi-root workspaces get one LSP process per root, but binary verification is per extension activation session, not per workspace root.

### [VSIX-ACTIVITY-BAR] Activity bar + tree view

A dedicated activity bar icon (a stylised "dd" mark, the same one used in the Marketplace listing) opens the **Duplicate Clusters** view container. Inside:

- **Top Offenders** tree — see [VSIX-TOP-OFFENDERS-GROUPING] for the cluster / file / folder grouping modes, [VSIX-TOP-OFFENDERS-SORT] for fixed highest-weight-first ordering, and [VSIX-TOP-OFFENDERS-LANGUAGE-GROUP] for language grouping. In every mode, cluster rows show:
  - **Cluster slug** as the leading element of the bold label ([VSIX-TOP-OFFENDERS-CLUSTER-ID]) — the first 7 hex chars of `cluster.id`, identical to the slug used by the LSP hover bubble. The slug is stable across runs.
  - The clone kind title ([CLONE-KIND-LABELS]), with the kind's icon and colour ([CLONE-KIND-COLOR]).
  - Grey description tail: `rank #N · N copies · mass M`. The literal word **rank** appears on every surface that shows `#N` so neither humans nor AI agents confuse volatile rank for stable identity ([VSIX-TOP-OFFENDERS-RANK-GLOBAL]).
  - Full 16-hex `cluster.id` is preserved in the tooltip (`cluster id: \`...\``) and in every command argument; only the visible label is shortened.
  - Children: one node per occurrence, shown as `path:line:column` for humans. Clicking opens the file at that occurrence's file, line, and column. Raw byte ranges remain available to AI/report consumers but are not rendered in the normal tree label.
- **Duplication** panel ([VSIX-METRICS-PANEL]) — the codebase duplication summary that replaces the former Focused File tree: a headline duplication percentage over the whole corpus, then a per-folder → per-file breakdown of how much of each is duplicated. The headline opens the full [webview-runtime.md §VSIX-METRICS-REPORT](webview-runtime.md#vsix-metrics-report) webview.
- **Session** panel — compact footer with: active embedding model (linkable, opens the picker), `cache_stats`, `files_analysed`, daemon state (`idle` / `running`). While a pass is in flight the panel leads with the shared scan-state row ([VSIX-SCAN-STATE]).

Tree refresh is driven by `deslop/reportChanged`; the webview uses the same notification to bump its own state.

#### [VSIX-CLONE-TYPE-CHIP] Visible clone types

Every cluster badge shows a compact type chip beside its name. The native tree uses the same label in brackets after the cluster slug. Exact clones read **Type I**, nearly identical clones **Type II / III** because that engine category includes renamed copies and lightly edited copies, similar clones **Type III**, and same-behavior clones **Type IV**. Shape-only findings read **Shape** and never claim a clone type. The tooltip retains the fuller taxonomy name. The comparison editor uses the exact pair's engine evidence to label its title; it never borrows a folded cluster label. Byte-identical and indentation-only pairs read **Type I**. Unclassified pairs show only the engine's explanation.

Code: `types/report.ts`, `tree/nodes.ts`, `compare/title.ts`, `webview-ui/src/components/ClusterBadge.tsx`. Assertions: `kind.unit.test.ts`, `tree.topOffenders.unit.test.ts`, `compare-title.unit.test.ts`.

#### [VSIX-TOP-OFFENDERS-GROUPING] One grouping picker

The Top Offenders header has one **Group Top Offenders** picker with **Clone Category**, **Folder**, **Language**, **File** and **No Grouping**. It marks the current selection and persists `deslop.topOffenders.groupBy` to workspace settings (`kind`, `folder`, `language`, `file`, `cluster`). The default is **Clone Category** (`kind`). Canceling leaves the setting unchanged. Unknown values fall back to `kind`. Changing grouping is a local presentation operation.

Code: `commands/topOffendersView.ts`, `commands/register.ts`, `tree/grouping.ts`, `tree/providers.ts`, `package.json`. Assertions: `package-menus.unit.test.ts`, `topOffendersView.unit.test.ts`, `facets.unit.test.ts`, `topOffendersPanel.e2e.test.ts`.

#### [VSIX-TOP-OFFENDERS-EXCLUDED] Excluded kinds render excluded

Which clone kinds count toward the repo total is the server's include set ([METRICS-TOTAL-INCLUDE](pipeline.md#metrics-total-include-which-kinds-count-toward-the-total)), carried on `metrics.total_includes`. The extension reads it from the report and never re-derives it. Every kind the total does not count ([METRICS-TOTAL-COUNTED](pipeline.md#metrics-total-counted-one-marker-for-every-kind-that-does-not-count)) renders greyed wherever kinds are listed: the kind icon takes the disabled foreground colour, the group description reads `not counted in total`, and the group starts **collapsed** after the kinds that count. That is a clone kind the set leaves out and shape-only alike ([CLONE-BUCKETS-STRUCTURAL-ONLY]). A left-out clone's own row is greyed and ends `· not counted in total`; a shape-only row keeps its kind colour and its "Informational — not a clone." description ([CLONE-KIND-COLOR]). Every kind-group tooltip ends with "Counted in the duplication total." or "Not counted in the duplication total." Its clusters, ranks and occurrences stay — only their lines are outside the headline number. Editor decorations and bubbles go quiet only for a clone kind the set leaves out; shape-only keeps its own defaults. Enabling the kind in `.deslop.toml` makes its rows and bubbles reappear after the next live refresh.

Code: `tree/grouping.ts`, `tree/nodes.ts`, `bubble/live.ts`, `types/report.ts`. Assertions: `tree.topOffenders.groups.unit.test.ts`, `live-bubble-admission.unit.test.ts`.

The HTML report and VSIX report use the same clone-type order and group expansion defaults. Excluded rows stay selectable, retain the engine's rank, copies and mass, and render muted. Language grouping also marks excluded child rows. Report and duplication panels show configured per-kind verdicts, including excluded kinds; a zero included total with reported clones still shows its include-set caption and gate failures. `playwright-report-parity.spec.ts` drives both report surfaces with the same real CLI output and pins cluster IDs, kinds, copies, paths, mass and rank.

#### [VSIX-TOP-OFFENDERS-CLUSTER-MODE] Cluster mode

Clone rows follow the engine's mass rank and expand to their occurrences. The label is `<slug> <kind title> · <file>`; the description is `rank #N · N copies · mass M`. Shape-only information follows all clones and shows its title, locations and match count, without duplicate rank or duplicated-mass claim. The slug is the stable 7-hex prefix ([VSIX-TOP-OFFENDERS-CLUSTER-ID]).

#### [VSIX-TOP-OFFENDERS-FILE-MODE] File mode

Root rows are files. Each file expands directly to its clusters, and each cluster expands to its occurrence leaves.

Files sort by the engine rank of their worst cluster, then by path. Clusters within a file preserve engine rank. The client does not recompute maxima or sums.

Cluster row labels in file mode drop the trailing `· <file>` suffix because the parent file row already shows it. The bold label still leads with the cluster slug ([VSIX-TOP-OFFENDERS-CLUSTER-ID]); the rank still lives in the grey description tail. The tooltip is mode-invariant — it always carries the full path so the AI-scrapable hover surface stays stable.

#### [VSIX-TOP-OFFENDERS-FOLDER-MODE] Folder mode

Root rows are the top-level folders of the workspace; each folder expands into child folders and files that contain clusters. A file leaf behaves exactly like a file-mode root ([VSIX-TOP-OFFENDERS-FILE-MODE]): it expands to clusters, then occurrences. Single-child intermediate folders are path-compressed into their nearest branching ancestor.

Because each cluster is single-language ([CONFIG-CROSS-LANGUAGE]) and languages overwhelmingly live in separate directory trees, folder mode already separates most languages without an explicit language split. Each folder row's grey description carries its highest contained mass and the count of files beneath it that contain duplication.

Folder rows, child folders, and files sort per [VSIX-TOP-OFFENDERS-SORT]. Impact order uses the lowest engine rank beneath the row, then path `localeCompare`. The client neither sums nor recalculates cluster mass. Global rank ([VSIX-TOP-OFFENDERS-RANK-GLOBAL]) is unchanged.

#### [VSIX-TOP-OFFENDERS-CLUSTER-ID] Cluster slug leads the row, rank never does

The bold label on every cluster row leads with the cluster slug — the first 7 hex chars of `cluster.id`. The slug is stable across runs, deltas, snapshots, and grouping modes; it is the single identifier humans and AI agents can quote between sessions. The same slug is used by the LSP hover bubble ([VSIX-HOVER-SHARED]), via the shared `clusterSlug()` helper, so the UI never shows two different short forms of the same id.

The volatile rank (`#N`) is never the leading element of the label. Rendering rank as if it were an id has shipped two incidents (the LSP hover regression tracked in Deslop#149, and the Top Offenders tree regression that produced this section). Both humans and — critically — AI agents reading the rendered tree treat the leading element as the row's identity; using rank there means the "identity" changes on every snapshot, which silently breaks cross-message references in agent transcripts.

Rules:

1. The bold label must start with `<slug> <kind title>` or append `· <file>` in cluster mode. No pair evidence or `#N` prefix appears in the label.
2. The grey description must carry `rank #N · N copies · mass M`. The literal word `rank` appears before `#N`.
3. Every other surface that mentions `#N` — tooltip, accessibility label, copy-for-AI payload, occurrence-tooltip parent reference — must use the literal word **rank**. AI consumers parse for the word; bare `#N` is forbidden.
4. The full 16-hex `cluster.id` is preserved in the tooltip, cluster commands, and AI copy payloads. Pair comparison uses two occurrence identities rather than a cluster id as a substitute for pair selection.

#### [VSIX-TOP-OFFENDERS-RANK-GLOBAL] Global rank #N

A clone row shows the engine-stamped rank unchanged across modes. Informational shape-only rows have no duplicate rank ([RANK-MASS-SUM](pipeline.md#rank-mass-sum-rank-by-duplicated-mass-only)).

The tree reads the field; it never numbers rows from their array position. Numbering locally is only correct while the list the client holds is the whole report, and it is not: facet filters and the dirty-file projection both shorten it ([PRINCIPLES-ONE-CALCULATION](principles.md#principles-one-calculation)).

Rank lives in the grey description, not the bold label. The bold label leads with the stable cluster slug ([VSIX-TOP-OFFENDERS-CLUSTER-ID]).

#### [VSIX-TOP-OFFENDERS-CATEGORY-COLORS] Top Offenders kind colours

Use the shared kind colour and icon from [CLONE-KIND-COLOR]. Clone descriptions include rank, count and mass; informational rows follow [CLONE-BUCKETS-STRUCTURAL-ONLY]. Diagnostic levels follow [SEVERITY-CONFIG].

#### [VSIX-TOP-OFFENDERS-SORT] Highest weight first

Every grouping uses descending duplication weight. Cluster rows preserve the engine's rank and tie breaks; category and language groups follow their worst member's rank. Files and folders use their worst member's mass, then total contained mass, then path. These ordering keys never become displayed calculations. Informational findings follow ranked clones. Occurrences keep canonical order.

There is no sort toolbar button, sort command or configurable sort setting. A previously saved `topOffenders.sortBy` value cannot change the order. Sorting never renumbers engine ranks or requests analysis. Code: `tree/grouping.ts`, `tree/folder.ts`, `tree/sort.ts`, `tree/providers.ts`. Assertions: `tree.topOffenders.ordering.unit.test.ts`, `tree.topOffenders.groups.unit.test.ts`, `facets.unit.test.ts`, `package-menus.unit.test.ts`.

#### [VSIX-TOP-OFFENDERS-LANGUAGE-GROUP] Language in the grouping picker

Language is one choice in the grouping picker, with no separate language toggle. Each root contains the clusters whose canonical path resolves to that language through `languageForPath()`, and uses `languageDisplayName()` for its title. Empty groups are omitted. Groups and their children preserve worst-first order and global ranks. Code: `tree/grouping.ts`; assertions: `facets.unit.test.ts`, `topOffendersView.unit.test.ts`.

#### [VSIX-VIEW-STATE-UI-ONLY] Grouping, sorting, and filtering are UI-only

Grouping ([VSIX-TOP-OFFENDERS-GROUPING]), sorting ([VSIX-TOP-OFFENDERS-SORT]), language grouping ([VSIX-TOP-OFFENDERS-LANGUAGE-GROUP]), Expand All / Collapse All ([VSIX-TOP-OFFENDERS-TOOLBAR]), and the dirty-file projection ([VSIX-STATE-DIRTY]) are **pure presentation transforms over the report already held in the [VSIX-STATE] store**. This is non-negotiable:

- **They never reach the engine.** Changing the grouping mode or expanding the tree does **not** send an LSP request, trigger a re-scan, or invalidate the on-disk cache. The provider re-reads the persisted view-state and rebuilds its rows from `store.current.visibleReport` on the next `onDidChangeTreeData` fire. No round-trip means no spinner and no latency — the reorder is instant and synchronous.
- **They never mutate the canonical report.** The only writers of the canonical report are `setSnapshot` / `applyDelta`, driven by `deslop/reportChanged` — i.e. an actual **file change** picked up by the file watcher, never a view toggle.

The single deliberate exception is the **Refresh** button (`deslop.refresh` → `deslop/refreshReport`): an explicit, user-initiated force of a full re-analysis. Everything else in the toolbar is local. A view toggle that triggers a re-analysis is a correctness bug, not a feature.

#### [VSIX-TOP-OFFENDERS-TOOLBAR] Collapse / expand / refresh actions

The **Diagnostics toggle** ([VSIX-SEVERITY-CONTROL]) leads the title bar at `navigation@0`, ahead of everything else, because it is the control the user reaches for most. After it come the single grouping picker (`navigation@1`), then **Choose Filter** (`deslop.topOffenders.chooseFilter`, `navigation@4`, [facets.md §FACET-TOP-OFFENDERS-FILTER](facets.md#facet-top-offenders-filter)), then three icon actions, **adjacent and in order**: **Expand All** (`$(expand-all)`, `deslop.topOffenders.expandAll`, `navigation@5`), **Collapse All** (`$(collapse-all)`, `deslop.topOffenders.collapseAll`, `navigation@6`), and **Refresh** (`$(refresh)`, `deslop.refresh`, `navigation@7`).

Expand All and Collapse All are **provider-driven** (`TopOffendersProvider.setBulkExpansion`): the provider rewrites the collapsible state it returns from `getTreeItem` and fires `onDidChangeTreeData`, so the whole tree expands or collapses **in one shot at every level** — reliable in cluster, file, and folder mode, not just the first level (which is why we do not use the one-level `TreeView.reveal({ expand: true })` or rely on the built-in `showCollapseAll` button, which would render a second, detached collapse action). The override is presentation-only ([VSIX-VIEW-STATE-UI-ONLY]) and is released on the next data change. **Refresh** is the one toolbar action that reaches the engine — it forces a full workspace re-scan. The Session and Duplication panels keep VS Code's built-in Collapse All for consistency.

#### [VSIX-SEVERITY-CONTROL] Diagnostics toggle + severity configuration

**Status: planned.** The diagnostic switch and per-kind severity settings follow [SEVERITY-CONFIG].

The Top Offenders diagnostic toggle changes `deslop.diagnostics.enabled`. Severity settings edit `deslop.diagnostics.severityByKind` ([SEVERITY-CONFIG]). The LSP refreshes diagnostics without re-analysis; clone weight, percentages and category order do not change.

#### [VSIX-METRICS-PANEL] Duplication panel

The **Duplication** tree (`deslop.metrics`) replaces the former Focused File panel and answers one question at a glance: *how duplicated is this codebase, and where?* It renders from the last analysed snapshot's repo metrics (`Report.metrics`, [METRICS-REPO](pipeline.md#metrics-repo-repo-wide-duplication-metrics)) and refreshes on `deslop/reportChanged`.

- **Headline row** — the overall duplication percentage (`duplication_percent`) as the bold label, with the grey description carrying `analysed_loc`, `duplicated_loc`, `clusters_total`, and `duplicated_files` in plain language. When `metrics.threshold.breached`, the row shows a warning glyph and names the gate it crossed. Activating the row opens the [webview-runtime.md §VSIX-METRICS-REPORT](webview-runtime.md#vsix-metrics-report) webview.
- **Per-folder → per-file breakdown** — below the headline, a tree of folders expanding to the files within, each row showing its own duplication percentage in the grey description. The tree *structure* is derived from `metrics.per_file` paths; every *figure* — folder and file alike — is read verbatim from the engine's `metrics.folders` / `metrics.per_file` rows ([METRICS-REPO]). The extension performs **no arithmetic**: recomputing a percentage or re-summing LOC in the VSIX is prohibited. Worst-first by percentage, path `localeCompare` tiebreaker; rows with zero duplication are omitted from display. Single-child folder chains are path-compressed, matching folder mode. Activating a file row opens that file in an editor; because `metrics.per_file[].path` is scan-root-relative ([METRICS-REPO]), the row resolves it against the workspace before opening, and its `resourceUri` — which drives the file icon and theme decorations — carries the same resolved URI.
- **Clean / empty** — when there is no duplication, the panel shows a single "No duplication detected" row, honouring [VSIX-PRINCIPLES] principle 2.
- **Busy** — while a pass is in flight the panel leads with the shared scan-state row ([VSIX-SCAN-STATE]): a full-scan row before any result exists, an update row above the headline it already shows.
- **Reactive to config** — the headline is a `computed` signal over the store's visible report, so a new generation re-renders it with no other trigger. Editing `.deslop.toml` — exclusions, hide patterns or the `[threshold]` gate — while VS Code is open moves the percentage, the totals and the gate verdict on screen to exactly what the CLI prints for the same tree, including an edit made while the server was still scanning ([LIVE-CONFIG-LIVE], [LIVE-CONFIG-STARTUP]). The VSIX suite `config-reactivity.e2e.test.ts` drives that loop against the bundled CLI as the oracle.

#### [VSIX-WEBVIEW-DUPLICATION-REPORT] Duplication report webview

Activating the headline opens the duplication report webview — moved to [webview-runtime.md §VSIX-METRICS-REPORT](webview-runtime.md#vsix-metrics-report) along with the rest of the webview runtime.

### [VSIX-CODE-LENS] Code lens

The LSP's code lens ([LSP-CODE-LENS]) is the content source. The VSIX styles it with the same kind colour table so inline clone markers match the tree view.

Each lens has three actions in its command array:

- **"Jump"** — runs `deslop.jumpToNextOccurrence`, cycling through remaining occurrences. It never routes through `textDocument/definition`, so it cannot interfere with the editor's Go To Definition ([LSP-NON-INTERFERENCE]).
- **"Compare"** — the cluster panel's one-click canonical comparison opens a native diff of the canonical range and the clicked occurrence; tapping two rows compares those two. The diff title carries the engine's verdict on the pair, including whether it differs only by indentation ([webview-runtime.md §VSIX-PAIR-COMPARE](webview-runtime.md#vsix-pair-compare)).
- **"Open cluster"** — opens the webview ([webview-runtime.md §VSIX-WEBVIEW](webview-runtime.md#vsix-webview)) pinned to this cluster.

The lens uses the category colour from [CLONE-KIND-COLOR], independently of diagnostic settings. Informational shape-only matches are labelled as non-clones.

### [VSIX-DECORATIONS] Editor decorations

Occurrences in the active editor get a subtle gutter decoration (a thin bar in the cluster's kind colour) and a 1-pixel underline on the clone range in the same colour ([CLONE-KIND-COLOR]). Hover over the underline reveals the full cluster detail via the LSP hover provider.

No background highlighting, no border boxes, no emoji markers in the gutter. The decoration is visible at a glance but doesn't fight with any existing theme.

### [VSIX-STATE] Centralised state store

**All VSIX state lives in one place.** The extension owns a single in-process state container — the `ReportStore` — that every surface (tree, decorations, bubble, webviews, status bar, picker) reads from. Nothing renders from ad-hoc locals, nothing caches a parallel copy of the report, nothing keeps a "last-known" snapshot on the side. One truth, one listener tree, one invalidation path. This mirrors the `crates/deslop-core/src/state.rs` rule on the Rust side: centralised state is the contract, not an implementation detail.

Rules that fall out of that:

- The LSP's `deslop/reportChanged` notification is the **only** writer of the current report snapshot. The tree view does not call `reportGet` on its own, nor does the webview, nor the status bar — they all observe the store.
- Settings changes route through the LSP (`workspace/didChangeConfiguration`) and come back through the same store update path, so there's no "UI thinks the model is nomic-embed-text, LSP is actually using nomic-embed-code" drift window.
- When the LSP reconnects, the store is reset and every surface re-renders from empty — no stale colour on a tree node, no stale verdict on the bubble, no stale percentage on the status bar.
- Disposables are attached to the store, not scattered across provider objects, so extension shutdown tears everything down deterministically.

Centralisation is the enabler for [VSIX-REACTIVITY] below: one store + signal-backed derivations = no stale pixels.

#### [VSIX-STATE-DIRTY] Canonical report vs. visible projection — dirty tracking contract

Dirty tracking records the editor document version. `deslop/reportChanged` is sent for editor-driven analysis even when clone membership is unchanged, and carries only the generation and change summary. Applying that report and releasing the matching dirty version happen atomically; an acknowledgement of an older version cannot reveal a newer edit. Every live report answer (`deslop/reportGet`, `deslop/reportDelta`) names, in `analysed_buffers`, the editor version of each open buffer it analysed, read under the server lock that produced it; the client releases exactly those versions as that report lands, whichever refresh fetched it. A `reportChanged` notification can reach the client after the report it describes, so the acknowledgement rides on the report, never on the notification. A new server session releases only the versions its own reports name. Unsaved status alone never hides an occurrence after its editor version has been analysed ([LIVE-OPEN-BUFFERS]).

When a user types into a file that participates in a cluster, two things must happen at once: stale byte ranges must stop driving decorations and tree rows ([#78], [#117]) **and** every command that resolves a cluster by id (`deslop.compareWithCanonical`, `deslop.openCluster`, `deslop.openOccurrence`, `deslop.openCanonicalFile`, `deslop.copyClusterLocations`, the cluster detail webview's row navigation) must continue to find that cluster until the LSP itself retracts it via `deslop/reportChanged`. Both requirements are non-negotiable.

The store therefore exposes **two views of the same report**:

- **Canonical report.** The exact snapshot the LSP last published. Only `deslop/reportChanged` (full snapshot or applied delta) writes it. Editor-side dirty tracking **never** mutates the canonical report. Every command that takes a cluster id, occurrence id, or file path resolves through the canonical report. Lookup by id never returns `undefined` for a cluster the LSP still considers live.
- **Visible projection.** A `computed()` derived from the canonical report and the per-file versions awaiting analysis. For each unacknowledged editor version, occurrences in that file are filtered out of the projection. Clusters whose visible occurrence count drops below two are elided from the projection (a one-copy "top offender" is a contradiction — see [#117]). Engine figures such as `canonical_node_count` and mass remain unchanged. Tree providers, decorations, hovers, code lenses, the live bubble, the status bar, the activity-bar badge, and the session panel render the visible projection. Report and duplication webviews receive that projection; the anchored detail restores its selected cluster's original membership ([VSIX-PAIR-COMPARE]). Tree canonical markers resolve identity against the full report, never the first surviving peer. `report-store-dirty.unit.test.ts` and `compare-canonical.unit.test.ts` pin the figures and canonical identity.

`onDidChangeTextDocument` updates the dirty set, never the canonical report. The same edit reaches the LSP as `textDocument/didChange`, which re-analyses the buffer text and emits `deslop/reportChanged` ([live.md §LIVE-OPEN-BUFFERS](live.md#live-open-buffers-open-editor-buffers-shadow-the-file-on-disk)), so the canonical report follows the unsaved text as well; the dirty projection is the client-side guard for the moment between the keystroke and that notification. On `didSaveTextDocument` (or external file watcher fire) the file leaves the dirty set; the LSP re-analyses and emits a fresh `deslop/reportChanged` which then updates the canonical report. The visible projection recomputes through the signal graph in the same microtask as either change.

This makes the two requirements compose: the visible projection drops the cluster from the tree the moment the user types (no stale "1 copies"), while the canonical report keeps the cluster id resolvable for commands. When the LSP confirms the edited version, both views converge even while the editor remains unsaved.

Tests must respect this contract too: any e2e test that injects a synthetic edit into a fixture file is responsible for restoring it before the suite ends, otherwise the dirty set leaks across suites and downstream tests see an unexpectedly empty visible projection.

### [VSIX-REACTIVITY] Preact Signals everywhere — every VSIX surface is reactive

**This is a top-level invariant, not a webview implementation detail.** Deslop Live is reactive end-to-end: the file watcher fires, the scheduler re-analyses, the LSP pushes [`deslop/reportChanged`](live.md#live-notifications), the extension applies the delta to the [VSIX-STATE] store — and **every surface that displays report data must update in the same microtask**. Tree providers, decorations, the live bubble, code lenses, the status bar, hovers, the cluster webview, the embedding picker, the activity-bar badge, the session panel: all of them read from `@preact/signals`-backed values derived from the single store. **No surface holds its own cached copy of the report. No surface schedules its own refresh independent of a signal change.**

`@preact/signals-core` is a workspace dependency available to **both** `clients/vscode/src/**` (extension host) and `clients/vscode/webview-ui/**` (webview) — it is *not* limited to webview UI. The extension host owns the canonical `signal<Report | null>`; webviews receive `postMessage` updates that mirror those signals locally.

Three hard guarantees, applied to every surface (tree included):

1. **Zero stale UI after `deslop/reportChanged`.** The moment the store applies a delta, every dependent signal updates in the same microtask. A cluster that disappeared from the report cannot remain on screen — not in the bubble, not in the tree, not in a hover, not in the gutter, not in a code lens. "Last-known-good" rendering is impossible by construction because there is no imperative render loop that could fall behind.
2. **Deterministic updates.** Signals settle transactionally — batches of updates during one delta application produce a single render across all surfaces. No intermediate flash of a partially-updated tree, no half-updated bubble showing yesterday's signals.
3. **Shared signal graph between extension-host and webview.** Tree providers and decoration managers `effect()` over the same signals the webviews mirror, so a user with the activity-bar tree and a cluster webview open at once sees them update in lock-step.

#### [VSIX-REACTIVITY-TREE] Tree providers are signal-driven

`TopOffendersProvider`, `FocusedFileProvider`, `SessionProvider` — and any future tree — derive their `getChildren` output from the store's signals via a `computed()` view. Their `onDidChangeTreeData` event fires from one place: a `signals.effect()` watching the relevant computed value. **The tree must not call `reportGet` directly, must not maintain a parallel `clusters` array, and must not be refreshed from outside the signal graph.** Removing 500 lines from a watched file fires `deslop/reportChanged` → store applies delta → computed `topOffenders.value` recomputes → `onDidChangeTreeData` fires → VS Code calls `getChildren` → tree shows the new state. Any surface still showing a cluster that no longer exists in `report.clusters` is a correctness bug.

**Re-analysis data retention.** Whenever a report already exists and a pass is in flight, every tree panel **keeps rendering it**: the pass is an **update** and the panels are not cleared and not replaced with a spinner — the shared update row is added above the rows already on screen ([VSIX-SCAN-STATE], [VSIX-SCAN-STATE-UPDATING]). The spinner row shows only for a **full scan**, where there is nothing to keep, or when the LSP has `"failed"`. Which of the two it is comes from the server's state, never from whether the store happens to hold a report. Once `deslop/reportChanged` fires the tree updates atomically; blanking the tree during an update is a UX bug that breaks the "LIVE" brand promise.

#### [VSIX-REACTIVITY-DECORATIONS] Decorations and bubble are signal-driven

`DecorationManager` and `LiveBubble` `effect()` over `report` + `selectedClusterId` + `editorVisibleRanges`. When `deslop/reportChanged` removes a cluster, the corresponding decorations and bubbles disappear in the same microtask without an explicit `clear()` call from any handler — the effect re-runs, finds the cluster gone, and the diff drops the decoration set.

#### [VSIX-WEBVIEW-SIGNAL-GRAPH] Webviews mirror the signal graph

Webviews are reactive too: they mirror the extension-host signal graph through `postMessage`. The store/signals model — and the `[VSIX-WEBVIEW-REACTIVITY]` alias for the webview-side store — now live in [webview-runtime.md §VSIX-REACTIVITY-WEBVIEW](webview-runtime.md#vsix-reactivity-webview).

#### [VSIX-REACTIVITY-INVARIANT] Staleness is a correctness bug

**Stale UI is a correctness bug, not a polish bug** — showing a cluster that was refuted 300 ms ago breaks the brand promise. Concrete E2E (real LSP binary): open a fixture with N clusters; assert tree, decorations, and bubble all show N; delete one duplicate; after the [LIVE-WATCHER] debounce plus one scheduler pass, assert all three show N − 1 **without any user-initiated refresh** and that no surface still references the removed cluster id. Enforced by that E2E plus lint rules in `clients/vscode/eslint.config.js` that ban `setTimeout`-driven UI refresh, ad-hoc `reportGet` outside bootstrap, and `TreeDataProvider`s that don't subscribe to a store signal.

### [VSIX-SCAN-STATE] Scan state is one closed set, decided by the server

While Deslop works, every surface that says what it is doing shows one of five states and nothing else:

| State | Meaning | What the user sees |
|---|---|---|
| **Starting** | The extension is starting and the server has not said anything yet. | `Starting…` with the animated `sync~spin` icon. |
| **Full scan** | There are no earlier results for this workspace: a first run, caching switched off, or a saved result that was refused. Nothing is on screen yet. | `Scanning workspace…` with the animated `sync~spin` icon. This is the only state that may use this wording or an animated spinner. |
| **Updating** | Earlier results are on screen — restored from the saved result at startup, or left by the last completed pass — and the server is bringing them up to date. | The results stay on screen. One calm row reads `Updating results…`, or `Updating results · 3 files changed…` when the server knows how many files changed, with the static `arrow-circle-up` icon. No spinner, and never the words "scanning", "workspace", "analysing" or "warming up". See [VSIX-SCAN-STATE-UPDATING]. |
| **Ready** | The server has finished and the results are current. | No status row. The panels show results, or the single `No duplication detected` row when the results hold no duplication. Until those results reach a panel it reads `Waiting for results…`: no result is not a clean result. |
| **Failed** | The last pass failed. | `Stopped: <reason>` with the error icon and a **Reveal Deslop log** action, as today. |

The **server decides** which busy state applies and says so with every progress notification ([live.md §LIVE-PASS-KIND](live.md#live-pass-kind-the-server-says-which-kind-of-pass-is-in-flight)). A client never works it out from whether it happens to hold a report, from how many clusters that report has, or from which notification arrived first. The extension store holds the server's answer as the scan state, and nothing else writes it: a report landing from `deslop/reportChanged` changes the results, never the scan state.

**One function renders it everywhere.** The Top Offenders tree, the Duplication panel, the Session panel, the status bar, the report and duplication webviews, and every other client read the same scan state and render it through one shared function that returns the wording and the icon for a state. A second copy of the wording, an inline `? "Scanning" : "Analysing"` inside a provider, or a surface that picks its own label is a defect. The wording and icons in the table are the whole presentation: a surface may place them differently, but may not reword them. A restart of the editor on an unchanged workspace shows **Updating**, never **Full scan** ([VSIX-SETTINGS-CACHE-DEFAULT]).

A surface that already holds results keeps showing them in every busy state; the status row is added above or beside them, never in their place. A full scan is the one state where there is nothing to keep.

**For AI.** `deslop/analysisState` carries `AnalysisState.Running { started_at_ms, pass, changed_files }`, where `pass` is the generated `AnalysisPass` union (`full_scan` | `update`) and `changed_files` is `Option<Int>` ([LIVE-PASS-KIND](live.md#live-pass-kind-the-server-says-which-kind-of-pass-is-in-flight)). `ReportStore` replaces the `"analysing"` lifecycle phase with `{ kind: "fullScan" }` and `{ kind: "updating"; changedFiles: number | null }`, written only by the `analysisState` handler; `setSnapshot` / `applyDelta` no longer settle the lifecycle (the `clusters.length > 0 → ready` rule in `reportStore.ts` is deleted — the server's `idle` settles it). The shared renderer is a pure module with no `vscode` import so the webview bundle imports the same function: `scanStatePresentation(state, frame) → { label, iconId, kind: "busy" | "error" | "info" }`, with the labels and icon ids exactly as in the table. The JetBrains client renders the same field through its own single function with the same table ([LIVE-PASS-KIND]).

### [VSIX-SCAN-STATE-UPDATING] An update is never shown as a full scan

An update differs from a full scan in what the user can see, not only in the text:

- **Words.** `Updating results…`, or `Updating results · N files changed…` when the server reports the count. The words *scanning*, *workspace*, *analysing* and *warming up* never describe an update.
- **Icon.** The static `arrow-circle-up` icon. The animated `sync~spin` spinner belongs to Starting and Full scan alone, so an update never looks like work that has to finish before anything can be shown.
- **Progress.** An update shows no progress bar and no percentage; the changed-file count is its only figure. A full scan may show elapsed time in its tooltip.
- **Results.** Every result already on screen stays on screen — tree rows, the duplication headline, decorations, the status-bar count, webview tables — and is replaced in place when the pass completes. The tree keeps its expansion and selection.
- **Status bar.** The findings count and worst offender stay; the item gains ` · $(arrow-circle-up) updating N files` (or ` · $(arrow-circle-up) updating` when the server has not said how many). In a full scan the item is `$(sync~spin) dedup scanning workspace…`, because there is no count to show.

These rules apply identically in every client. The first results a user ever sees in a workspace arrive under a full scan; every later pass in that workspace — a restart, a reload of the window, an edit, an agent's save, a manual Refresh with results on screen — is an update.

**For AI.** Startup order matters: the client registers its `deslop/analysisState` handler before `client.start()`, and the store's initial phase is `starting` until the server speaks — never a guess. A server restart (`wireSessionReset`) returns the store to `starting`, not to a busy state. A manual **Refresh** with results on screen is `pass: update`, because the results stay; the command title keeps "force full re-analysis" because that is what the engine does.

#### [VSIX-SCAN-STATE-ACCEPTANCE] Acceptance — every surface, both busy states

The implementation adds these tests. Each asserts the exact label and icon, not merely the absence of the other wording:

- `clients/vscode/src/test/unit/scan-state.unit.test.ts` — `scanStatePresentation` answers `Scanning workspace…` with `sync~spin` for a full scan and `Updating results · 3 files changed…` with `arrow-circle-up` for an update of three files; `Starting…`, `Stopped: …` and the no-row `Ready` answer are pinned; no update label contains "scanning", "workspace", "analysing" or "warming up".
- `tree.topOffenders.lifecycle.unit.test.ts` — a full scan (no report) leads with the `Scanning workspace…` spinner row; an update (report held) leads with the `Updating results…` row and keeps every cluster row; the two rows carry different `iconPath.id` values, `sync~spin` and `arrow-circle-up`.
- `tree.metrics.unit.test.ts` — the Duplication panel shows the full-scan row before any result exists, and keeps the headline under the update row during an update.
- `tree.session.unit.test.ts` — the Session panel leads with the shared scan row in both busy states and keeps its rows during an update.
- `status-bar.unit.test.ts` — the item reads `$(sync~spin) dedup scanning workspace…` during a full scan, and keeps the findings count while appending `$(arrow-circle-up) updating 3 files` during an update; `setAnalysing` no longer exists.
- `notification-refresh.unit.test.ts` — the `analysisState` handler maps `running/full_scan` to `fullScan`, `running/update` with `changed_files: 3` to `updating` with `changedFiles: 3`, `idle` to `ready` and `errored` to `failed`; a snapshot with clusters that lands during an update leaves the state `updating`.
- `webview-report.unit.test.ts` and `playwright-scan-state.spec.ts` — the report and duplication webviews show `Scanning workspace…` for a full scan, and `Updating results…` above the rows they already hold for an update.
- `assertWaitsForResults` (the three tree suites) and `playwright-scan-state.spec.ts` — `ready` before any report reads `Waiting for results…` on every panel and webview, never `No duplication detected`.
- `crates/deslop-lsp/tests/state_file_and_ipc/pass_kind.rs` — against the real binary: each external one-file edit after the first pass pushes `running` with `pass: update` and `changed_files: 1`, then `idle`, before anything else. The startup kinds — `full_scan` for a cold start, `update` for a start with an accepted seed — are pinned in `crates/deslop-lsp/src/cache_seed/tests.rs`, which holds the startup pass open so the assertion cannot race its completion.

### [VSIX-CLUSTER-SYNC] Selected-cluster synchronisation

**Status: ⏳ Planned (#173).** Webview panels pin their own cluster today; the single cross-surface `selectedClusterId` signal and the editor-caret↔tree reveal below are the target, not yet wired on the extension host.

There is **one** notion of "the cluster the user is looking at," held in a single `selectedClusterId` signal on the [VSIX-STATE] store — the same signal decorations, bubble, and webview read ([VSIX-REACTIVITY-DECORATIONS], [webview-runtime.md §VSIX-REACTIVITY-WEBVIEW](webview-runtime.md#vsix-reactivity-webview)). Every surface both **writes** it (the editor caret resolved against the visible projection [VSIX-STATE-DIRTY]; `deslop.openCluster`; a tree row or the webview's prev/next arrows, [webview-runtime.md §VSIX-WEBVIEW-ACTIONS-CONTEXT](webview-runtime.md#vsix-webview-actions-context)) and **reacts** to it: a Top Offenders `effect()` calls `TreeView.reveal(node, { select: true, focus: false })` for that cluster's row — working in every grouping mode via the provider's `getParent` ([VSIX-TOP-OFFENDERS-GROUPING]), a no-op when the cluster is absent — so moving the caret into a duplicate selects its row without stealing the caret ([VSIX-PRINCIPLES] principle 5). No surface keeps a private selection; it survives a `deslop/reportChanged` while the cluster id exists ([LIVE-DELTA]) and clears in the same microtask if the cluster is retracted ([VSIX-REACTIVITY-INVARIANT]).

#### [VSIX-CLUSTER-SYNC-TESTS] Acceptance — sync is proven, not assumed

**Status: ⏳ Planned (#173)** alongside [VSIX-CLUSTER-SYNC]. Coarse E2E against the real LSP binary and extension host ([VSIX-TESTING]) assert the **same cluster id** across surfaces: `deslop.openCluster` → `topOffendersView.selection[0]` in cluster/file/folder modes (proving `getParent` reveal under nesting); editor caret into a clone → tree selection with the caret unmoved, clearing on a clean line; webview↔tree round-trip identity; and retraction clearing every surface after a watcher + scheduler pass.

### [VSIX-PERF] Extension-host performance budget

Every report-driven surface runs on VS Code's single extension-host thread, so the extension never does O(occurrences) blocking work per event. Source enrichment reads each file at most once and reuses it for all occurrences; bursts of store/editor events coalesce through a trailing-edge debounce; decorations repaint only when a fresh report lands or an editor becomes visible (never per keystroke), memoising per-report severity ranking and building each editor's byte→UTF-16 buffer once per redraw; webview feeds subscribe to the report signals alone so lifecycle and embedding-progress ticks do not re-push. These are correctness-adjacent: a synchronous-read or per-event-redraw regression stalls typing, which violates [VSIX-PRINCIPLES] ("never block an edit").

### [VSIX-WEBVIEW-RUNTIME] Webview runtime

Webview runtime sections — the cluster detail webview, the full report webview, the duplication report webview, the Preact signal store, the host↔webview message protocol, action wiring, cluster link documents, and the webview coverage gate — now live in their own centralised doc: [webview-runtime.md](webview-runtime.md). Anchors: [§VSIX-WEBVIEW](webview-runtime.md#vsix-webview) (cluster detail), [§VSIX-WEBVIEW-ACTIONS-CONTEXT](webview-runtime.md#vsix-webview-actions-context), [§VSIX-CLUSTER-DOCUMENT](webview-runtime.md#vsix-cluster-document), [§VSIX-CLUSTER-ID-CONSISTENCY](webview-runtime.md#vsix-cluster-id-consistency), [§VSIX-REPORT-WEBVIEW](webview-runtime.md#vsix-report-webview), [§VSIX-METRICS-REPORT](webview-runtime.md#vsix-metrics-report), [§VSIX-REACTIVITY-WEBVIEW](webview-runtime.md#vsix-reactivity-webview), and [§VSIX-WEBVIEW-COVERAGE](webview-runtime.md#vsix-webview-coverage). The cross-surface invariants ([VSIX-STATE], [VSIX-STATE-DIRTY], [VSIX-REACTIVITY], [VSIX-CLUSTER-SYNC]) stay here because they span every surface, not just the webviews.

### [VSIX-EMBED-PICKER] Embedding model picker

A first-class VSIX surface because the user explicitly asked for it. Trigger:

- Clicking the embedding-model label in the Session panel.
- Running `deslop.pickEmbeddingModel` from the command palette.
- The status bar item (see [VSIX-STATUS-BAR]) when Ollama is detected on the host.

Flow:

1. Fresh installs keep `deslop.embedding.mode = "off"` and show `Select model to enable AI matches` in the Session panel. The VSIX must not let the LSP start the live embedding pass until the user opens this picker and selects a model.
2. VSIX calls `embedding/listModels` on the LSP. The daemon queries Ollama's `/api/tags` endpoint and returns every local model with:
   - `provider_id` (always `ollama` — the only production-registered provider; the deterministic stub is test-only infrastructure and is never listed).
   - `model_id` (e.g. `nomic-embed-code`, `nomic-embed-text`, `codet5p`, `unixcoder`, user-pulled models).
   - `model_version` (`digest` from Ollama).
   - `dimensions` (if known).
   - `size_bytes` (from `/api/tags`).
   - `is_embedding_model: bool` — derived by probing `/api/embed` once and caching; non-embedding models are still shown but tagged as "may not support embeddings."
3. VSIX renders a QuickPick with:
   - A disabled notice that selecting a model starts local embedding calculations, may be slow, and progress remains visible in Session.
   - Each installed model as a primary entry, with a short description of its suitability for code (from a bundled hint table: `nomic-embed-code` → "recommended for code clone detection," `unixcoder` → "alternative; strong on cross-language"), and a dimension/size badge.
   - A separator + "Pull a new model…" action that opens `https://ollama.com/library` in a browser and a second "Refresh list" action.
4. On selection, VSIX calls `embedding/setModel`, persists `deslop.embedding.mode = "auto"`, and keeps the model id visible as pending until a fresh report arrives. The daemon queues the provider refresh, invalidates the embedding cache layer only ([FUSED-EMBED-PROVIDER]), and re-runs the embedding pass in low-priority background batches. Structural + LSH results remain available while this happens.
5. MCP uses the same workspace settings contract. An agent-hosted MCP client must not change the model unless the user explicitly initiated that change. If it does switch the model, it must write the same `deslop.embedding.*` settings the VSIX/LSP reads before the switch is accepted. The VSIX treats those settings as authoritative so LSP and MCP model state does not drift.
6. The status bar updates to `embed: nomic-embed-code`; the Session panel updates; a toast confirms `Embedding model switched to nomic-embed-code`.

### [VSIX-SESSION-PROGRESS] Session embedding progress

The Session panel is the canonical place to check what Deslop is doing. It always includes the active or pending embedding model. When no model has been selected it shows `Select model to enable AI matches` and links to the picker.

During embedding work the panel shows an `Embedding` row with the current phase (`queued`, `starting`, `running`, `failed`), model id, and `done / total` counts. `complete` clears the progress row after the new report lands; `failed` stays visible with the provider message until the user picks another model or a fresh progress event replaces it.

Failure modes:

- Ollama not running / `/api/tags` unreachable → QuickPick shows no selectable models; a disabled info row reads `Ollama not detected — install from ollama.com to use local embedding models`, and a link opens the docs. There is no stub fallback — the deterministic BLAKE3 stub is test-only infrastructure and never reaches a production picker.
- Selected model fails to produce an embedding on probe → VSIX shows the daemon's `EmbeddingProbeError` verbatim, keeps the previous model active.

The picker is the flagship customisation of the VSIX. It's the single UI knob that meaningfully changes analysis quality; every other setting is `min-nodes` and exclusion patterns.

### [VSIX-HOVER-SHARED] One hover card, two layouts

The clone card a developer hovers is rendered by one function, wherever it appears, so the bubble and the squiggle can never describe the same cluster differently. Two layouts share that renderer, and the only thing that varies between them is whether the card states the verdict:

- **Full** — the bubble and the in-editor hover: the stable slug and clone kind in bold, the authoritative copy count, duplicated mass, human-readable occurrence locations, and actions. A non-canonical row can compare that exact occurrence with the canonical one; no pair score is claimed on the cluster card.
- **Compact** — selected by `deslop.liveBubble.presentation = "compact"`: the 0.36.0 headline and canonical path with actions, without the detail cue, mass, or occurrence list. A source-code hover omits the verdict as in 0.36.0 and offers Copy for AI; the inline decoration still states the kind.

The verdict is the cluster's clone kind ([CLONE-KIND-LABELS]) and nothing else. The card leads with the **slug** — the first seven hex characters of the cluster id, stable across runs — resolved through the same `clusterSlug()` helper the tree uses, so one cluster is never shown under two short forms. **Rank may never take the slug's place** in the leading position: rank changes on every snapshot, and both humans and agents read the leading element as the row's identity (Deslop#149, Deslop#349).

### [VSIX-HOVER-PROVIDER] One card per hover, the highest-ranked cluster under the cursor

Occurrences overlap, so a cursor can sit inside several clusters at once. The provider answers with exactly one card: the highest-ranked cluster whose occurrence byte range contains the cursor, in the file being hovered. Clusters arrive already sorted worst-first, so the first match is the answer and no ranking is recomputed in the client.

One card is a deliberate limit, not a truncation to be lifted. A hover that stacks every overlapping cluster buries the finding that matters under the shapes that merely enclose it, and the user has the tree and the cluster panel for the full set. The provider uses the full card by default because diagnostics are off by default; `compact` deliberately restores the briefer 0.36.0 card.

### [VSIX-STATUS-BAR] Status bar

Right-aligned status bar item reading `dedup · 2040 · #1=TradeService.cs:230 · embed=nomic-embed-code`. Sections:

- `dedup` — cluster count in current file (or total if no file open).
- `#1=…` — shortcut to the worst offender. Click jumps to cluster `#1`.
- `embed=<model>` — click opens the embedding picker.
- diagnostics state — a `$(bell-slash)` / `$(bell)` glyph mirroring `deslop.diagnostics.enabled` ([VSIX-SEVERITY-CONTROL]); click runs `deslop.diagnostics.toggle`. Lets users flip the gate without the panel open.

While a pass is in flight the item shows the server's scan state through the shared function ([VSIX-SCAN-STATE]). A **full scan** replaces the item with `$(sync~spin) dedup scanning workspace…` — there is no count to show yet. An **update** keeps the findings count and the worst offender exactly as they are and appends ` · $(arrow-circle-up) updating N files` (` · $(arrow-circle-up) updating` when the server has not said how many): no spinner, never the scanning wording. Analysis never blocks the user; this is purely informational.

### [VSIX-COMMANDS] Command palette

Every interaction has a command palette entry:

- `Deslop: Open Report`
- `Deslop: Open Worst Cluster`
- `Deslop: Jump to Next Occurrence in Cluster`
- `Compare With Canonical`
- `Deslop: Pick Embedding Model`
- `Deslop: Refresh Report (force full re-analysis)`
- `Deslop: Toggle Show All Code Lenses`
- `Deslop: Toggle Diagnostics` (`deslop.diagnostics.toggle` — the gate in [VSIX-SEVERITY-CONTROL])
- `Deslop: Configure Severity…` (`deslop.severity.configure`)
- `Deslop: Show Schema Documentation`

VSIX command IDs stay in the `deslop.*` namespace for command palette, menus, and URI links. Any matching LSP `workspace/executeCommand` verb uses the `deslop.lsp.*` namespace so the language client does not double-register VSIX-owned commands during activation.

### [VSIX-SETTINGS] Settings

Exposed under `deslop.*` in VS Code settings:

| Setting | Default | Purpose |
|---|---|---|
| `deslop.minNodes` | `30` | Forwarded to the LSP at `initialize`. Matches CLI `--min-nodes`. |
| `deslop.embedding.provider` | `ollama` | `ollama` is the only production provider; the enum excludes the test-only stub. A stale `"stub"` value persisted by an older build is ignored in memory (treated as `ollama`, embeddings `off`) without rewriting user settings. |
| `deslop.embedding.model` | `nomic-embed-text` | Selected via picker; this is the persisted value. |
| `deslop.embedding.endpoint` | `http://127.0.0.1:11434` | Ollama endpoint. Loopback-only by default. |
| `deslop.embedding.mode` | `off` | Fresh live sessions do not run embeddings until the picker persists `auto` after model selection. |
| `deslop.incremental` | `true` | Caching for the editor: the on-disk fingerprint cache and the warm-start result are both used without configuration ([VSIX-SETTINGS-CACHE-DEFAULT]). `false` is the explicit opt-out and makes every start a full scan. Mirrors the CLI's `--no-incremental` ([PIPELINE-INCREMENTAL]). |
| `deslop.diagnostics.enabled` | `false` | Master gate — clone diagnostics are **off by default**. Flip via the prominent Top Offenders toggle ([VSIX-SEVERITY-CONTROL]). See [severity.md §SEVERITY-DIAGNOSTICS-GATE](severity.md#severity-diagnostics-gate-master-switch). |
| `deslop.diagnostics.severityByKind` | [SEVERITY-DESLOP-MAP](severity.md#severity-deslop-map-defaults-when-diagnostics-are-enabled) | Per-kind diagnostic settings; defaults, valid values and behaviour are defined in [SEVERITY-CONFIG]. |
| `deslop.diagnostics.scope` | `"open-files"` | `"open-files"` keeps LSP 3.17 pull behaviour (Problems only populated for tabs the editor has open); `"workspace"` makes the LSP push `publishDiagnostics` for every offender file so Problems mirrors the Top Offenders tree even with no tabs open. See [lsp.md §LSP-DIAGNOSTICS-SCOPE](lsp.md#lsp-diagnostics-scope). |
| `deslop.configPath` | `""` | Optional override for `.deslop.toml` — mirrors CLI `--config`. |
| `deslop.topOffenders.filterLanguages` / `.filterPaths` / `.filterSeverities` | `[]` | Presentation-only cluster filters over cluster-owned fields; see [facets.md §FACET-TOP-OFFENDERS-FILTER](facets.md#facet-top-offenders-filter). |
| `deslop.literals.enabled` | `default` | Literal-family detection setting; it cannot alter mass. See [literals.md §LITERAL-CONFIG](literals.md#literal-config). |

Settings changes hot-reload the LSP via `workspace/didChangeConfiguration`; `deslop.literals.enabled` takes effect when the language server restarts.

#### [VSIX-SETTINGS-CACHE-DEFAULT] Caching is on by default

A fresh install caches. Without any setting, the extension starts the server with the on-disk fingerprint cache and the warm-start result ([live.md §LIVE-SEED-CACHE](live.md#live-seed-cache-warm-start-seed-cache)) switched on, and a restart on an unchanged workspace shows the previous results at once and then updates them — it never shows a scan from scratch ([VSIX-SCAN-STATE-UPDATING]). Turning caching off is an explicit choice: `deslop.incremental = false`. The server must honour that setting as sent at `initialize`, exactly as it must honour `deslop.minNodes`, `deslop.configPath` and the `deslop.embedding.*` settings in the same payload; a setting the server accepts and ignores is a defect. `[analysis] incremental = false` in `.deslop.toml` is the same opt-out for every surface ([CONFIG-INCREMENTAL-OPTOUT](exclusion.md#config-incremental-optout-opting-out-of-persisted-processing)).

The setting's description in `package.json` says what it controls — both caches — and that `false` makes every start a full scan.

### [VSIX-NOTIFICATIONS] User-facing toasts

The extension posts VS Code notifications sparingly:

- On daemon startup failure (missing binary, permission denied) → error toast with a `Reveal log` button.
- On embedding model switch → info toast confirming the new provenance.
- On first activation ever → info toast `Deslop is watching this workspace. Open the Duplicate Clusters view to see the report.` — one-time per workspace, dismissible forever.
- No toasts for ordinary re-analysis. That's what the status bar is for.

### [VSIX-CACHE-IGNORE] Keeping the analysis cache out of the user's repository

Deslop writes its cache into `<workspace>/.deslop/cache/` — fingerprints, one blob per embedded subtree, the live report, and the IPC endpoint records. On a large workspace that is hundreds of thousands of files: gh #286 reported 700 MB across 150,000+ files, "95% of the files in the repo by count". Deslop's own `.gitignore` has carried `.deslop/cache/` since day one, which is precisely why the pollution was invisible to this project.

On activation the extension offers to fix it, and the consent rule is absolute:

- The prompt is `Ignore deslop files from git?` with `Yes` / `No`.
- On `Yes`, and only on `Yes`, `.deslop/cache/` is appended to the `.gitignore` beside the cache, creating the file when absent and preserving every existing rule.
- On `No` — or on dismissal — nothing is written and the answer is recorded in workspace state, so the question is never asked again.
- Nothing is asked when the workspace is outside a git working tree, when the entry is already present, or when no folder is open.

A user's `.gitignore` is tracked source: it lands in their next commit and changes what their whole team sees. The cache directory is Deslop's to write; that file is not. Writing it unprompted would be the extension committing on the user's behalf, so the write is gated on an explicit answer and never inferred. The repository is located by walking up from the workspace root, because a workspace is frequently a subfolder of the repository (a monorepo package, or `src/` opened directly) and those users are polluted just the same.

### [VSIX-MCP-INTEGRATION] MCP integration for in-VS-Code agents

VS Code's MCP-aware agent hosts (Claude Code, Copilot Chat with MCP) auto-discover the bundled `deslop-mcp` binary through the extension's `contributes.mcpServerDefinitionProviders` entry: activation calls `vscode.lm.registerMcpServerDefinitionProvider` with a single stdio server named `deslop` targeting the same workspace root the LSP uses (`--root`). The registered command is the absolute path produced by the manifest-driven resolver — the `deslop.mcpPath` override or the bundled binary, per `shipwright.json` sources — never a bare `$PATH` name, so the contribution cannot drift from the manifest. Agents inside VS Code can call `find-similar` and friends against the same live daemon the UI is driving — one analysis, two consumers, no duplication of state.

Users who run an agent *outside* VS Code (e.g. Claude Code CLI in a terminal) can still wire the MCP up manually via the agent's own config. The VSIX bundling is convenience, not a lock-in.

### [VSIX-TESTING] Extension tests

`clients/vscode/src/test/` runs the VS Code extension test harness against fixture workspaces:

- Extension activates on `.cs` file open; daemon spawns; activity bar badge appears.
- Tree view populates with clusters ranked worst-first.
- Clicking a cluster node opens the occurrence.
- Editing a buffer updates the tree within 1 s.
- Verify [SEVERITY-TESTING](severity.md#severity-testing-required-checks) through the diagnostic toggle and per-kind settings in the installed extension, including reactive clearing and unchanged clone totals.
- Scan state on every surface follows [VSIX-SCAN-STATE-ACCEPTANCE]: a full scan and an update are distinguishable by exact label and icon, and an LSP test pins the kind of pass reported for a cold start, a cache-seeded start and an edit.
- Selected-cluster sync: `deslop.openCluster` selects the cluster's Top Offenders row (in cluster, file, and folder modes); moving the caret into a clone selects the same row without stealing the caret; the tree, webview, and bubble agree on the selected id ([VSIX-CLUSTER-SYNC-TESTS]).
- Embedding picker shows the `Ollama not detected` empty state — and never a stub row — when Ollama is unreachable.
- Embedding picker lists Ollama models when a mock Ollama HTTP server is running on `127.0.0.1:11434`.
- Packaged `.vsix` carries no `stub` / `blake3-stub` / `StubProvider` strings in its settings enum or shipped `dist/*.{js,json,md}` assets ([FUSED-EMBED-PROVIDER]); enforced by the `stub-gate` packaging check.
- Cluster webview renders occurrences and duplicated mass only. Pair evidence is rendered only after an explicit comparison identifies two occurrences.
- Full-report webview refreshes on daemon notification.
- Manifest-backed activation tests cover configured paths, environment paths, `DESLOP_BINARY_DIR`, bundled success, `PATH` candidates ignored when the bundle is present, missing binary, component-name mismatch, and version mismatch.
- VSIX archive package tests prove `extension/shipwright.json` exists, `deslop`, `deslop-lsp`, and `deslop-mcp` are under the single target `extension/bin/<platform>/`, no other platform binary directory is present, no undeclared executable is present there, and every host-executable bundled binary reports the manifest `expectedVersion`.

Tests run in CI on every platform shipped in [VSIX-BUNDLE] via GitHub Actions `vscode-test` matrix. Per CLAUDE.md, these are coarse end-to-end tests, not unit tests.

#### [VSIX-TESTING-COVERAGE] Extension-host coverage gate

`make _vsix-coverage` (`npm run coverage:extension`) compiles the suite, instruments every compiled module, runs the full unit + E2E suite under `@vscode/test-cli`, and writes `coverage/extension/coverage-summary.json`. `make _vsix-coverage-check` enforces `.vsix.extension_threshold` from the repo-root `coverage-thresholds.json` with the same **+1% rounding slack** and ratchet-up-only discipline as every other floor.

**The counters live in the code, not in the process.** The desktop extension host writes no V8 profile for extension code — a raw `NODE_V8_COVERAGE` run captures VS Code's main process and nothing of ours (gh #440). That is a property of the host, not of the injection channel, so no amount of re-aiming c8 recovers it. `scripts/instrument-out.mjs` therefore compiles Istanbul counters into each module and `src/test/coverage-dump.ts` writes the accumulated table from inside the host on exit. The migration to `vscode.tests.createTestController` that gh #440 proposed is not required for this.

**The measured artifact is `out/**`, not `dist/extension.js`.** The extension ships as the bundle, but the suites import modules directly (`../../decorations/...`), which resolves to the separate `tsc` copy — so the bundle observes almost none of the suite's work. Measuring it scored 57.98% against 87.56% for `out/**`. The two copies cannot be merged: different toolchains produce different statement maps, and combining them would total tables that do not describe the same code. Measuring `out/**` alone therefore under-reports by whatever only the bundle's activation path executes, which is the safe direction — the number can never claim coverage no test produced.

**The denominator is every compiled module**, taken from the instrumentation baseline rather than from whatever loaded at runtime, so a module no test touches scores 0% instead of vanishing and inflating the total. The run fails if the module set in the report differs from the set instrumented, if the host writes no table at all, or if the table it writes is empty — a broken harness cannot pass by default.

`make _vsix-test` (`npm test`) re-runs the same suite uninstrumented against the packaged bundle, so the shipped artifact stays E2E-validated. The webview bundle has its own gate: [webview-runtime.md §VSIX-WEBVIEW-COVERAGE](webview-runtime.md#vsix-webview-coverage).

##### [VSIX-TESTING-COVERAGE-RESTORE] The instrumented tree is never left behind

Instrumentation is written **into** `out/**`, so the run recompiles that tree clean in a `finally` — on the passing path and on every failing one. That recompile is a gate, not a courtesy: `vsix-package` ships whatever is in `out/**`, and `make _vsix-test` runs against it, so a run that fails to restore and still exits `0` hands a green light to a packaged extension full of coverage counters.

The rule is therefore: **a failed restore fails the command, on its own.** When collection also failed, that failure is reported first — it explains the run — and the restore failure is kept alongside it rather than dropped. The diagnostic names `out/**`, the tree actually left instrumented.

The decision lives once, in `coverageRunExit` (`scripts/coverage-paths.mjs`), and is pinned twice: `scripts/extension-coverage.test.mjs` holds the four-way table, and `scripts/extension-coverage-contract.test.mjs` drives `scripts/extension-coverage.mjs` as a process with its tools stubbed and asserts the exit code and the message. Measured against the defect it replaces — the restore status discarded — the same black-box run exits `0` with the instrumented tree still staged.

##### [VSIX-SUITE-EXECUTES] A suite that did not run is not a pass

`vscode-test` globs `out/**/*.test.js`. An uncompiled `out/` matches nothing, so Mocha prints `0 passing` and exits 0 — a green light over a suite that never ran. npm fires `pre<name>` only for the exact script name, so every script that invokes `vscode-test` directly carries its own `pre<name>` hook running `npm run compile`; a script that merely delegates to one of those inherits its hook. Pinned by `clients/vscode/scripts/suite-compiles.test.mjs`, which enumerates the runner-invoking scripts out of `package.json` and refuses an empty set.
