# Webview runtime — the VSIX Preact webviews

This file specifies the three Preact webviews (cluster detail, full report, and duplication report), their signal store, host↔webview protocol, cross-surface contracts, and coverage gate.

This file owns webview-specific requirements; cross-surface invariants remain in [vsix.md](vsix.md):

- [vsix.md §VSIX-STATE](vsix.md#vsix-state) — the single in-process `ReportStore`. Webviews are readers of that store, never holders of a parallel copy.
- [vsix.md §VSIX-STATE-DIRTY](vsix.md#vsix-state-dirty) — canonical report vs. visible projection. Webviews receive the **visible projection** through `postMessage`, while commands that resolve a cluster by id still go through the canonical report.
- [vsix.md §VSIX-REACTIVITY](vsix.md#vsix-reactivity) — Preact Signals everywhere; every surface settles in one microtask after `deslop/reportChanged`.
- [vsix.md §VSIX-CLUSTER-SYNC](vsix.md#vsix-cluster-sync) — one `selectedClusterId` notion across tree, decorations, bubble, and webview.

All webviews follow [PRINCIPLES-LIVE-IS-REACTIVE](principles.md#principles-live-is-reactive).

## [VSIX-WEBVIEW-PROTOCOL] Host↔webview message protocol

The extension host owns data shaping ([VSIX-PRINCIPLES](vsix.md#vsix-principles) principle 4); webview state changes only through host `postMessage` calls. The contract joins `clients/vscode/src/webview/panels.ts` and `clients/vscode/webview-ui/src/store.ts`.

**Handshake.** When a webview mounts it posts `{ kind: "ready" }` to the host (`wireMessagePump()` in `store.ts`). The host delays the first feed for the cluster panel until that `ready` arrives (`wireClusterFeed` in `panels.ts`), so the opened cluster is never pushed into a webview that has not yet wired its message listener.

**Host → webview messages.** The `HostMessage` union in `store.ts` is the authoritative set the webview accepts; any payload without a string `kind` is ignored. `applyHostMessage` is the **sole** batched writer of webview signals — it folds each message into the signal graph inside a single `batch()` so a delta produces one render:

| `kind` | Payload | Effect on webview signals |
|---|---|---|
| `report/snapshot` | `report` | Replaces `report`, bumps `lastUpdatedAt`. The full current snapshot. |
| `report/delta` | `report` | Same writer as snapshot — replaces `report`, bumps `lastUpdatedAt`. (The host always sends a whole report; the webview never reassembles a delta.) |
| `scan/state` | `state`, `presentation?` | Sets `scanState` and `scanPresentation` (`starting` / `fullScan` / `updating` / `ready` / `failed`) from the server's `deslop/analysisState` ([VSIX-SCAN-STATE](vsix.md#vsix-scan-state-scan-state-is-one-closed-set-decided-by-the-server)). Lifecycle ticks alone do not re-push the report ([vsix.md §VSIX-PERF](vsix.md#vsix-perf)). |
| `select/cluster` | `id` (`string \| null`) | Sets `selectedClusterId` and marks the selection received. The cluster panel pushes this after each feed so the opened cluster stays resolved across id churn. |
| `filter/set` | `filters` | Sets the `filters` signal (severity / kind / pathGlob) used by the report webview. |
| `facetFilter/set` | `filter` | Sets the workspace `facetFilter` signal shared across the report webview and tree ([FACET-TOP-OFFENDERS-FILTER](vsix.md#facet-top-offenders-filter)). |

**Webview → host messages.** The webview posts intents the host turns into real VS Code commands (`handleMessage` in `panels.ts`); an unknown `kind` is a no-op, never a throw:

- `ready` — the mount handshake above.
- `navigate/cluster` `{ id }` — the cluster panel moved to another cluster with `n` / `p` or its arrows; the host re-anchors the panel there and pushes that cluster's feed ([VSIX-WEBVIEW-LOADING]).
- `open/cluster` `{ id }` → `deslop.openCluster`.
- `open/occurrence` `{ occurrence }` → `deslop.openOccurrence`.
- `compare/canonical` `{ clusterId, occurrence }` → `deslop.compareWithCanonical`, preserving the clicked row's exact path and byte range.
- `compare/pair` `{ left, right }` → `deslop.comparePair`, preserving both supplied endpoints.
- `refresh` → `deslop.refreshReport`.

The host pushes the **visible projection** for the report and duplication webviews (`store.visibleReport`). The anchored cluster detail (`clusterPanelFeed`) keeps the selected cluster's original occurrence list and engine figures, including when dirty-file projection still leaves two clean peers. Hiding the original canonical must never promote a clean peer into its identity ([VSIX-PAIR-COMPARE], [vsix.md §VSIX-STATE-DIRTY](vsix.md#vsix-state-dirty)). Every other cluster in the detail feed travels as a navigation entry only — id, rank, kind and counts, no locations — so opening one cluster never serialises, or reads the source of, every location in the workspace ([VSIX-WEBVIEW-LOADING]). The dirty projection still decides which clusters are listed. Each webview's locations are rendered for humans via `reportWithDisplayLocations` before they leave the host — byte offsets never become the primary location text ([vsix.md §VSIX-PRINCIPLES](vsix.md#vsix-principles) principle 7).

## [VSIX-REACTIVITY-WEBVIEW] Webviews mirror the signal graph

**Webviews are built with Preact + `@preact/signals`, not plain React, not manual `useState` ceremony, not event emitters.** `clients/vscode/webview-ui/src/store.ts` exports the `signal<T>` collection: `report`, `selectedClusterId`, `scanState`, `scanPresentation`, `filters`, `facetFilter`, `severityByClusterId` (a `computed` over `report`). The extension process posts `postMessage` updates that the webview handler writes into signals; no other path mutates webview state. Components are function components using `@preact/signals` — `const cluster = selectedCluster.value` — not effects, not refs, not class lifecycle. No direct DOM manipulation, no untyped `any` escapes, no `setTimeout`-driven state. If a piece of UI feels like it needs imperative wiring, it's wrong — fold it into a signal or a computed. (The webview-side store is also referenced in code as `[VSIX-WEBVIEW-REACTIVITY]`; the two ids name the same contract.)

## [VSIX-WEBVIEW] Cluster detail webview

Command `deslop.openCluster` opens a webview tab. The tab renders a single cluster with:

- Header: the clone kind title ([CLONE-KIND-LABELS](taxonomy.md#clone-kind-labels-use-the-same-names-everywhere)), cluster id, rank, mass, occurrence count, a coloured badge with the visible type chip ([VSIX-CLONE-TYPE-CHIP](vsix.md#vsix-clone-type-chip-visible-clone-types)), and jump-to-next-cluster / jump-to-prev-cluster arrows.
- Cluster membership and mass only. The panel carries no pair evidence, pair classification, interpretation derived from pair evidence, or source-pair selection.
- One collapsible panel per occurrence, each containing:
  - File path plus human position (`line:column`), clickable to open the file at that exact editor position.
  - Line-numbered, syntax-highlighted source snippet (reusing the [OUTPUT-HUMAN-HTML](pipeline.md#output-human-html-human-readable-html-mode) rendering path — the daemon returns the snippet as pre-highlighted HTML so the webview stays dumb).
  - A file link and separate canonical and arbitrary-pair comparison buttons ([VSIX-PAIR-COMPARE]).

Navigation is keyboard-first: `j/k` move occurrence focus, `n/p` move cluster focus, `Enter` opens the file at the focused occurrence, `?` shows the shortcut help. The webview is self-contained — no network fetches, no external CDNs, CSP locked to the extension origin.

### [VSIX-WEBVIEW-LOADING] The cluster panel shows loading as loading

From the moment it mounts until its cluster's locations arrive, the cluster panel shows an accessible loading state: a spinner and `Loading cluster…` in a `role="status"` region, with the panel marked `aria-busy`. It never shows "No cluster selected." while loading — that text means the delivered report does not hold the selection. The panel is loading until it has received both a report and a selection, and while the selected cluster is a navigation entry without locations. Moving with `n` / `p` or the arrows shows the next cluster at once when its locations are already present, and otherwise posts `navigate/cluster` and shows the loading state until the host's feed arrives. Assertions: `playwright-webview-smoke.spec.ts` (every viewport and message order, empty report, navigation), `panels-cluster-selection.unit.test.ts` (one-cluster payload across workspace sizes, positions, re-analysis, unsaved canonical, navigation before and after `ready`).

### [VSIX-WEBVIEW-ACTIONS-CONTEXT] Clear actions and readable help

The cluster panel leads with the category, location count and engine-provided duplicated mass. Full cluster id, rank and canonical syntax-node count live in a collapsed Technical details section. Informational findings make no duplication claim. Navigation sits directly below the occurrences.

The file link opens and selects its exact range; there is no redundant Open button. Occurrence rows have no separate info buttons. Shared section help uses 22-pixel targets and appears immediately on hover or keyboard focus. It renders local Markdown with headings, emphasis, lists and code formatting; raw HTML is disabled. Help remains within the viewport, is scrollable when needed, and Escape dismisses it. Each help topic links to the documentation.

`Previous cluster` and `Next cluster` use the same selected-cluster signal and host request as `p` and `n` ([VSIX-WEBVIEW-LOADING]). Code: `cluster/main.tsx`, `cluster/OccurrenceList.tsx`, `components/HelpBubble.tsx`, `theme.ts`. Assertions: `playwright-webview-smoke.spec.ts`, `webview-cluster.unit.test.ts`.

### [VSIX-PAIR-COMPARE] Explicit canonical and selected comparisons

**Compare To Canonical** always opens the canonical occurrence on the left and that exact row on the right. It is disabled on the canonical row, which has a visible Canonical label. The occurrence context menu offers the same comparison. A row is compared against the canonical of the cluster that holds it: when the id it was drawn with no longer names that cluster, the row's own cluster answers. A row no cluster holds, a malformed row, a cluster with no second location and the canonical row itself open no diff and never substitute another peer; each tells the user why in a warning and is logged.

Every occurrence has **Select for Compare**. Selecting it changes that row's action to **Clear Selection**, and other rows to **Compare with Selected**. Clicking another row's action opens the selected range on the left and the clicked range on the right. This supports any pair within the cluster, including two non-canonical occurrences. Selection clears after comparison, cluster navigation, or a live update that removes the selected range. File links and canonical comparison do not change the selected pair endpoint. Row taps remain a shortcut through the same selection state.

The diff opens at once, titled with both file names; the engine's verdict never holds it back. While a pair's verdict is being measured, further clicks on the same pair reuse that request. When the verdict arrives the open diff is re-titled in place; a diff the user has already closed stays closed, and a failing engine leaves the names-only title. A missing or malformed side, or the same location twice, tells the user why and opens nothing. The verdict title names both endpoints, a compact type chip ([VSIX-CLONE-TYPE-CHIP](vsix.md#vsix-clone-type-chip-visible-clone-types)), and the engine's verdict on exactly that pair, read from `pair/compare`: `Identical bytes` when the engine's `text_identity` is `byte_identical`, `Differs only by indentation` when it is `indentation_only` (the same lines once each line's leading whitespace is removed), otherwise the classification's kind title ([CLONE-KIND-LABELS]), or the engine's explanation for a pair it does not classify. An unclassified pair has no type chip. Without a connected engine the title names the endpoints alone and claims nothing; the log says why.

Both canonical commands and the explicit `deslop.comparePair` command share the occurrence-range virtual-document provider. Same-file peers remain distinct documents and show only their saved bytes. Canonical resolution reads the current full report, so an unsaved edit does not make the cluster unresolvable ([VSIX-STATE-DIRTY]). Tree context menus mark the original canonical by identity, independent of path sorting or dirty-file projection; every surviving non-canonical peer keeps its Compare action. The detail panel gets the same guarantee through its feed rather than through a second identity check: `p` and `n` ask the host to re-anchor the panel ([VSIX-WEBVIEW-LOADING]), and the cluster the feed ships arrives with the membership the engine published. A cluster reached by navigating therefore shows its own canonical occurrence first — never the first member that happens to be saved, which would wear the canonical label, lose its own Compare action, and hand the peer below it the wrong range to diff. The dirty projection still decides which clusters the panel lists. Code: `commands/register.ts`, `commands/compare.ts`, `compare/title.ts`, `webview/panels.ts`, `clusterSelection.ts`, `tree/providers.ts`, `store.ts`, `cluster/OccurrenceList.tsx`. Assertions: `clusters.e2e.test.ts`, `compare-responsiveness.e2e.test.ts` and `compare-feedback.e2e.test.ts` (real LSP, held verdicts), `compare-verdict.unit.test.ts`, `compare-canonical.unit.test.ts`, `compare-title.unit.test.ts`, `command-impls.unit.test.ts`, `panels-cluster-selection.unit.test.ts`, `package-menus.unit.test.ts`, `webview-cluster.unit.test.ts`, and `playwright-webview-smoke.spec.ts`.

### [VSIX-PAIR-EVIDENCE] Pair evidence remains scoped to its endpoints

The native Compare editor renders the two source ranges, titled with the engine's verdict on exactly that pair ([VSIX-PAIR-COMPARE]). It does not calculate or display structural similarity, token Jaccard, embedding similarity, content agreement, rename consistency, or literal fraction. These measured values belong to an engine response naming both exact endpoints; selecting a canonical comparison does not turn them into cluster facts ([FUSED-PAIR-SIGNALS]).

Pair evidence never changes the parent cluster's mass, rank, severity, label, membership, or occurrence ordering. Cluster webview assertions pin the absence of pair-signal panels and values; Compare provider assertions pin the exact source bytes shown.

### [VSIX-CLUSTER-DOCUMENT] Cluster link documents

Cluster references rendered anywhere are emitted as `deslop://cluster/<id>` URIs. The read-only virtual document contains the occurrence list and duplicated mass only. Pair evidence is absent until a user explicitly compares two occurrences; an unknown id renders a placeholder rather than throwing.

### [VSIX-CLUSTER-ID-CONSISTENCY] One short identity across every surface

Every cluster surface (Top Offenders tree, hover bubble, cluster webview, report webview) and the copy-for-AI payload identify a cluster by the same stable 7-hex slug from the single `clusterSlug()` helper — never two short forms, never the volatile `#N` rank as identity. The slug leads each rendered row and leads the AI payload ahead of the `rank:` line; the full 16-hex `cluster.id` is preserved separately for tooling round-trip. It is the cross-surface twin of [vsix.md §VSIX-TOP-OFFENDERS-CLUSTER-ID](vsix.md#vsix-top-offenders-cluster-id), which governs slug-vs-rank inside the tree.

## [VSIX-REPORT-WEBVIEW] Full report webview

Command `deslop.openReport` opens the live report view and refreshes on report notifications. Grouping, filtering and ordering follow [FACET-REPORT-WEBVIEW]; category definitions come from [CLONE-KIND-LABELS].

## [VSIX-METRICS-REPORT] Duplication report webview

Activating the headline opens a webview (`deslop.openDuplicationReport`) styled like the existing report webview ([VSIX-REPORT-WEBVIEW]). It presents the same data with more room: the headline totals and threshold verdict, then a sortable per-folder / per-file table of duplication percentages. It renders from the `report/snapshot` the panel host already pushes — carrying `metrics.per_file` and the engine-computed `metrics.folders` rollup ([METRICS-REPO](pipeline.md#metrics-repo-repo-wide-duplication-metrics)), which the webview nests and renders verbatim, never recomputing a figure — so the webview stays dumb and the extension host owns all data shaping ([vsix.md §VSIX-PRINCIPLES](vsix.md#vsix-principles) principle 4).

### [VSIX-METRICS-REPORT-NAVIGATE] Rows open files and fold folders

Every row of the breakdown acts. A file row opens that file in the editor with the selection on its occurrence in the highest-ranked cluster that touches the file; a file no cluster touches opens at line 1. A folder row hides or shows everything beneath it, and stays as the reader left it across live report refreshes.

Rows are `role="treeitem"` with `tabIndex=0`, a pointer cursor and a hover/focus highlight; Enter or Space activates the focused row, and a folder carries `aria-expanded`.

The webview posts `open/file` with the row's path. The host resolves the occurrence with `topOccurrenceInFile` (`src/tree/rollup.ts`), which reads the engine's `rank` and ranks nothing itself, then runs `deslop.openOccurrence` — the command every occurrence link already uses, so there is one navigation path (gh #634).

Tests: `panels.unit.test.ts` (editor path and line, rank over arrival order, line 1 fallback, malformed rows), `playwright-webview-smoke.spec.ts` (click and Enter on a file, folder fold by click and by keyboard, state kept across a refresh).

## [VSIX-WEBVIEW-COVERAGE] Webview coverage gate

The webview bundle (`webview-ui/src` → esbuild → `media/webview/*.js`) is **invisible to the `vscode-test --coverage` c8 pass**, which only measures the extension host under `out/**`. That blind spot is real: bug #254 — a runtime value erased by `import type`, which froze every cluster panel on "No cluster selected." — shipped straight through it because the host-side coverage number never touched the bundle.

This gate closes the blind spot by exercising the real bundle in a real browser and measuring it directly:

- **Coverage build.** `clients/vscode/webview-ui/build.mjs --coverage` emits **unminified** bundles with **inline** sourcemaps. Minified single-line output collapses every statement onto one line, which destroys the line mapping the V8 coverage converter needs; the inline sourcemap travels with the bundle so the converter can map executed ranges back to `webview-ui/src`.
- **Real-browser smoke run.** The Playwright smoke suite (`clients/vscode/scripts/playwright-webview-smoke.spec.ts`) is the same suite that proves the webviews render — one set of interactions, no duplicate rendering harness. It runs through the coverage fixture (`clients/vscode/scripts/webview-coverage-fixture.ts`), which imports `test`/`expect` and wraps the `page` fixture to call `page.coverage.startJSCoverage({ resetOnNavigation: false, reportAnonymousScripts: true })` when `WEBVIEW_COVERAGE=1`. `reportAnonymousScripts` is required because the bundle loads as **inline ESM** via `setContent`, which V8 treats as an anonymous script that Playwright otherwise drops. The fixture keeps only the entry whose source carries a `sourceMappingURL` (the bundle) and writes the raw V8 dumps under `coverage/webview/raw/`.
- **Convert + merge.** `clients/vscode/scripts/webview-coverage.mjs` reads every raw V8 dump, converts each with `v8-to-istanbul` (anchored at the bundle's own directory so relative sourcemap sources resolve), keeps only files under `webview-ui/src`, and merges them with `istanbul-lib-coverage` into one map — yielding per-file and total line coverage written to `coverage/webview/coverage-summary.json`.
- **The floor.** The threshold lives in the `.github/coverage-thresholds.json` at `.vsix.webview_threshold` (currently **95**), enforced with the same **+1% rounding slack** as `check-coverage.mjs` and the Rust `_coverage_check`: the run fails if `measured + 1.0 < threshold`. It also fails hard if **zero** `webview-ui/src` coverage was mapped, so a broken harness can never pass by default. Like every other floor in `coverage-thresholds.json`, it ratchets upward only.
- **Wiring.** `make ci` runs the gate via the `_vsix-webview-coverage` target (after `_vsix-coverage`); `npm run coverage:webview` runs it locally. After measuring, the run rebuilds the **production (minified, external-sourcemap)** bundle so a coverage run never leaves the unminified inline-sourcemap output staged for packaging.

Acceptance is the gate itself: a webview-only regression like #254 lands a coverage drop (or a smoke-suite failure) instead of shipping silently.

Production restoration follows [VSIX-TESTING-COVERAGE-RESTORE]: build, browser and mapping failures must all reach cleanup before the process exits. A failed restoration also fails the command and names `media/webview` as still instrumented, retaining any collection failure alongside it. `clients/vscode/scripts/webview-coverage.test.mjs` drives the real runner through these failure paths; the shared `coverageRunExit` decision also governs extension-host restoration.
