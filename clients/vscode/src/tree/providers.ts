// Tree providers for the Duplicate Clusters activity-bar container.
// Three trees per [VSIX-ACTIVITY-BAR]: Top Offenders, Focused File,
// Session panel. Top Offenders dispatches between cluster mode and
// file mode per [VSIX-TOP-OFFENDERS-GROUPING].

import * as vscode from "vscode";
import { computed, effect, ReadonlySignal } from "@preact/signals-core";
import type { LanguageClient } from "vscode-languageclient/node";

import { ReportStore, LifecyclePhase } from "../reportStore";
import { scanStatePresentation, WAITING_LABEL } from "../scanState";
import {
  applyFacetFilter,
  ClusterKind,
  EmbeddingProgress,
  FacetFilter,
  Report,
  ReportCluster,
  RepoMetrics,
  severityLabel,
  totalCountsCaption,
} from "../types/report";
import { readTopOffendersFilter } from "../commands/topOffendersView";
import {
  ClusterNode,
  FileNode,
  FolderMetricNode,
  FolderNode,
  GroupNode,
  MetricsHeadlineNode,
  Node,
  OccurrenceNode,
  SessionFieldNode,
  StatusNode,
} from "./nodes";
import {
  buildClusterMode,
  buildFileMode,
  buildKindMode,
  buildLanguageMode,
  getFileNodeChildren,
  getGroupNodeChildren,
  GroupBy,
  normalizeGroupBy,
  orderedOccurrences,
} from "./grouping";
import { buildFolderMode } from "./folder";
import { buildMetricRows } from "./metrics";
import { metricsThresholdStatus } from "./threshold";

// Re-export node classes so existing call sites
// (commands/register.ts, commands/treeMenus.ts, tests, e2e suites)
// keep working without import-path churn.
export {
  ClusterNode,
  FileMetricNode,
  FileNode,
  FolderMetricNode,
  FolderNode,
  GroupNode,
  MetricsHeadlineNode,
  OccurrenceNode,
  SessionFieldNode,
  StatusNode,
} from "./nodes";

const TICK_FRAME_MODULUS = 10;
const SPINNER_INTERVAL_MS = 120;
const STARTING_LIFECYCLE_KIND = "starting";
const FULL_SCAN_LIFECYCLE_KIND = "fullScan";
const FAILED_LIFECYCLE_KIND = "failed";
const INFORMATION_STATUS_KIND = "info";
const NO_DUPLICATION_LABEL = "No duplication detected";
const REVEAL_LOG_TOOLTIP_SUFFIX = "\n\nClick to open the Deslop log.";
const DESLOP_CONFIGURATION_NAMESPACE = "deslop";

// [VSIX-SCAN-STATE] Builds the shared status row from `scanStatePresentation`
// so Top Offenders, Duplication, and Session never drift in wording or icon.
function statusNodeFor(lifecycle: LifecyclePhase, frame: number): StatusNode | null {
  const presentation = scanStatePresentation(lifecycle, frame);
  if (!presentation) return null;
  const tooltip =
    lifecycle.kind === FAILED_LIFECYCLE_KIND
      ? `${lifecycle.message}${REVEAL_LOG_TOOLTIP_SUFFIX}`
      : undefined;
  return new StatusNode(presentation.label, presentation.kind, tooltip, presentation.iconId);
}

// [VSIX-PRINCIPLES] [VSIX-SCAN-STATE] An empty data panel. Never declare the
// codebase clean until the server confirms idle ("ready").
function cleanOrBusy(indicator: StatusNode | null): Node[] {
  return [indicator ?? new StatusNode(NO_DUPLICATION_LABEL, INFORMATION_STATUS_KIND)];
}

// [VSIX-SCAN-STATE] A panel without a report. The server's idle can arrive
// before the report it announces, so idle alone is never a verdict.
function waitingOrBusy(indicator: StatusNode | null): Node[] {
  return [indicator ?? new StatusNode(WAITING_LABEL, INFORMATION_STATUS_KIND)];
}

export class StatusTicker implements vscode.Disposable {
  private readonly emitter = new vscode.EventEmitter<number>();
  readonly onTick = this.emitter.event;
  private frame = 0;
  private handle: ReturnType<typeof setInterval> | undefined;
  private subscribers = 0;

  acquire(): vscode.Disposable {
    this.subscribers += 1;
    this.handle ??= setInterval(() => {
      this.frame = (this.frame + 1) % TICK_FRAME_MODULUS;
      this.emitter.fire(this.frame);
    }, SPINNER_INTERVAL_MS);
    let released = false;
    return {
      dispose: () => {
        if (released) return;
        released = true;
        this.subscribers -= 1;
        if (this.subscribers <= 0 && this.handle) {
          clearInterval(this.handle);
          this.handle = undefined;
        }
      },
    };
  }

  get currentFrame(): number {
    return this.frame;
  }

  dispose(): void {
    if (this.handle) clearInterval(this.handle);
    this.emitter.dispose();
  }
}

abstract class LifecycleAwareProvider implements vscode.TreeDataProvider<Node>, vscode.Disposable {
  protected readonly emitter = new vscode.EventEmitter<Node | undefined | void>();
  readonly onDidChangeTreeData = this.emitter.event;
  private tickerSub: vscode.Disposable | undefined;
  private bulkExpansion: "expand" | "collapse" | undefined;
  protected readonly disposables: vscode.Disposable[] = [];

  constructor(
    protected readonly store: ReportStore,
    protected readonly ticker: StatusTicker,
  ) {
    // [VSIX-REACTIVITY-INVARIANT] Reading `store.current` subscribes this
    // effect to every store signal — the visible report, lifecycle, facet
    // filter and the rest — so any change the panels render re-renders
    // them. Narrowing the read to the lifecycle alone would freeze every
    // figure on screen at the first report.
    this.disposables.push({
      dispose: effect(() => {
        void this.store.current;
        this.onLifecycleMaybeChanged();
      }),
    });
    this.disposables.push(ticker.onTick(() => {
      if (this.needsAnimation()) this.emitter.fire();
    }));
  }

  private onLifecycleMaybeChanged(): void {
    const needs = this.needsAnimation();
    if (needs && !this.tickerSub) this.tickerSub = this.ticker.acquire();
    if (!needs && this.tickerSub) {
      this.tickerSub.dispose();
      this.tickerSub = undefined;
    }
    // A data change rebuilds rows at their natural collapsed/expanded defaults,
    // so any one-shot Expand-All / Collapse-All override is released here.
    this.bulkExpansion = undefined;
    this.emitter.fire();
  }

  private needsAnimation(): boolean {
    // [VSIX-SCAN-STATE-UPDATING] Only starting and fullScan animate;
    // updating uses a static icon so it never looks like a from-scratch scan.
    const { lifecycle } = this.store.current;
    return (
      lifecycle.kind === STARTING_LIFECYCLE_KIND ||
      lifecycle.kind === FULL_SCAN_LIFECYCLE_KIND
    );
  }

  getTreeItem(node: Node): vscode.TreeItem {
    // [VSIX-TOP-OFFENDERS-TOOLBAR] Apply a pending Expand-All / Collapse-All to
    // every expandable row. Rows are rebuilt with fresh identity on each fire, so
    // VS Code honours the collapsible state we hand back here.
    if (this.bulkExpansion && node.collapsibleState !== vscode.TreeItemCollapsibleState.None) {
      node.collapsibleState =
        this.bulkExpansion === "expand"
          ? vscode.TreeItemCollapsibleState.Expanded
          : vscode.TreeItemCollapsibleState.Collapsed;
    }
    return node;
  }

  abstract getChildren(node?: Node): Node[];

  /**
   * [VSIX reactivity] The busy/error row for the current lifecycle, and the
   * rows a data panel shows instead of its data when the server failed: the
   * error row alone, never stale findings beneath it.
   */
  protected lifecycleRows(): { indicator: StatusNode | null; failed: Node[] | undefined } {
    const { lifecycle } = this.store.current;
    const indicator = statusNodeFor(lifecycle, this.ticker.currentFrame);
    if (lifecycle.kind !== FAILED_LIFECYCLE_KIND) return { indicator, failed: undefined };
    return { indicator, failed: indicator ? [indicator] : [] };
  }

  /** Force a tree rebuild. Used by config-driven view-state changes. */
  refresh(): void {
    this.emitter.fire();
  }

  /**
   * Expand or collapse the whole tree ([VSIX-TOP-OFFENDERS-TOOLBAR]).
   * Presentation-only: it rewrites the collapsible state the provider hands back
   * and never touches the report or the LSP ([VSIX-VIEW-STATE-UI-ONLY]). The
   * override is released on the next data change.
   */
  setBulkExpansion(mode: "expand" | "collapse"): void {
    this.bulkExpansion = mode;
    this.emitter.fire();
  }

  dispose(): void {
    this.tickerSub?.dispose();
    for (const d of this.disposables) d.dispose();
    this.emitter.dispose();
  }
}

// Reads one `deslop.topOffenders.*` view axis and normalises it, so an
// unrecognised setting value falls back rather than reaching the tree.
function readAxis<T>(key: string, fallback: string, normalise: (value: string) => T): T {
  return normalise(
    vscode.workspace.getConfiguration(DESLOP_CONFIGURATION_NAMESPACE).get<string>(key, fallback),
  );
}

// [VSIX-TOP-OFFENDERS-GROUPING] Reads `deslop.topOffenders.groupBy`
// (cluster | file | folder | kind | language, default kind).
function readGroupBy(): GroupBy {
  return readAxis("topOffenders.groupBy", "kind", normalizeGroupBy);
}

export class TopOffendersProvider extends LifecycleAwareProvider {
  getChildren(node?: Node): Node[] {
    const totalIncludes = this.store.current.visibleReport?.metrics.total_includes;
    if (node instanceof FolderNode) return node.children;
    if (node instanceof FileNode) return totalIncludes ? getFileNodeChildren(node, totalIncludes) : [];
    // One machinery for both group axes: file-mode kind sections and
    // kind-mode roots.
    if (node instanceof GroupNode) return totalIncludes ? getGroupNodeChildren(node, totalIncludes) : [];
    if (node instanceof ClusterNode) {
      // [VSIX-PAIR-COMPARE] Dirty projection and path sorting never promote
      // a surviving peer into the original canonical occurrence.
      const [canonical] = this.store.current.report?.clusters
        .find((cluster) => cluster.id === node.cluster.id)?.occurrences ?? [];
      return orderedOccurrences(node.cluster).map(({ occurrence, index }) =>
        new OccurrenceNode(occurrence, node.cluster, node.rank, index, canonical ?? null),
      );
    }
    if (node) return [];
    // [VSIX-STATE-DIRTY]: tree rows render from the visible projection so a
    // file the user is mid-edit drops out instantly. The canonical report
    // gates the scan-kind label (cold vs incremental).
    const { indicator, failed } = this.lifecycleRows();
    if (failed) return failed;
    const { visibleReport } = this.store.current;
    if (!visibleReport) return waitingOrBusy(indicator);
    if (visibleReport.clusters.length === 0) return cleanOrBusy(indicator);
    const roots = buildRoots(visibleReport.clusters, visibleReport.metrics.total_includes);
    // [req: incremental indicator] Keep clusters visible during a
    // re-analysis (stale > blank) and lead with a busy badge so the user
    // sees an update is in flight ([VSIX-REACTIVITY-TREE]).
    return indicator ? [indicator, ...roots] : roots;
  }

  // [VSIX-TOP-OFFENDERS-TOOLBAR] Required by TreeView.reveal for the
  // Expand All toolbar action. Only roots are ever revealed (their
  // parent is the implicit root), so returning undefined is sufficient.
  getParent(): Node | undefined {
    return undefined;
  }
}

// [VSIX-TOP-OFFENDERS-GROUPING] Group the filtered report without changing engine ranks.
function buildRoots(
  clusters: ReportCluster[],
  totalIncludes: readonly ClusterKind[],
): Node[] {
  const groupBy = readGroupBy();
  const filter = readTopOffendersFilter();
  const visible = applyFacetFilter(clusters, filter);
  const build = (subset: ReportCluster[]): Node[] => {
    if (groupBy === "file") return buildFileMode(subset);
    if (groupBy === "folder") return buildFolderMode(subset);
    if (groupBy === "kind") return buildKindMode(subset, totalIncludes);
    if (groupBy === "language") return buildLanguageMode(subset);
    return buildClusterMode(subset, totalIncludes);
  };
  return [...filterStatusRow(filter), ...build(visible)];
}

// [FACET-TOP-OFFENDERS-FILTER-EMPTY] A non-collapsible status row leads
// the tree whenever a facet filter is active, with the clear action
// bound — a filtered-empty tree must never be mistakable for the
// "No duplication detected" clean state.
function filterStatusRow(filter: FacetFilter): Node[] {
  const parts = filter.severities.map((severity) => severityLabel(severity));
  if (parts.length === 0) return [];
  const row = new StatusNode(
    `Filtered: ${parts.join(" · ")} — Clear filter`,
    "info",
    "Only clusters matching the facet filter are shown. Click to clear the filter.",
  );
  row.command = { command: "deslop.topOffenders.clearFilter", title: "Clear filter" };
  return [row];
}

// [VSIX-METRICS-PANEL] The Duplication panel — replaces the former
// Focused File tree. A headline duplication score over the whole corpus
// plus a per-folder/per-file breakdown. Renders from the visible
// projection's repo metrics ([METRICS-REPO]); refreshes on every report
// change. Folder rows expand to their dup-bearing files.
export class MetricsProvider extends LifecycleAwareProvider {
  /** The headline row as a signal derived from the visible report: the
   * repo-wide percentage on screen is this value, recomputed the moment
   * the engine publishes new metrics ([VSIX-METRICS-PANEL]). */
  readonly headline: ReadonlySignal<MetricsHeadlineNode | undefined> = computed(() => {
    const report = this.store.visibleReport.value;
    return report ? metricsHeadline(report.metrics) : undefined;
  });

  getChildren(node?: Node): Node[] {
    if (node instanceof FolderMetricNode) return node.children;
    if (node) return [];
    const { indicator, failed } = this.lifecycleRows();
    if (failed) return failed;
    const { visibleReport } = this.store.current;
    const headline = this.headline.value;
    if (!visibleReport || !headline) return waitingOrBusy(indicator);
    const metrics = visibleReport.metrics;
    if (metrics.duplicated_loc === 0 && metrics.clusters_total === 0) return cleanOrBusy(indicator);
    // [VSIX-METRICS-PANEL] [VSIX-SCAN-STATE-UPDATING] Lead with the shared
    // scan-state row while keeping the headline and breakdown intact.
    const rows: Node[] = [headline, ...buildMetricRows(metrics)];
    return indicator ? [indicator, ...rows] : rows;
  }
}

// [VSIX-METRICS-PANEL] Headline row: repo-wide percentage + plain-English
// totals, with the configured duplication gate and an over/within verdict
// appended whenever `.deslop.toml` sets one.
function metricsHeadline(metrics: RepoMetrics): MetricsHeadlineNode {
  const includes = ` · total counts: ${totalCountsCaption(metrics.total_includes)}`;
  const detail =
    `${metrics.analysed_loc.toLocaleString()} LOC analysed · ` +
    `${metrics.duplicated_loc.toLocaleString()} duplicated · ` +
    `${metrics.clusters_total} clusters across ${metrics.duplicated_files} files${includes}`;
  return new MetricsHeadlineNode(
    metrics.duplication_percent,
    detail,
    metricsThresholdStatus(metrics),
  );
}

export class SessionProvider extends LifecycleAwareProvider {
  constructor(
    store: ReportStore,
    ticker: StatusTicker,
    private readonly clientOf: () => LanguageClient | undefined,
  ) {
    super(store, ticker);
  }

  getChildren(node?: Node): Node[] {
    if (node) return [];
    const { indicator, failed } = this.lifecycleRows();
    if (failed) return failed;
    const { report, pendingEmbeddingModel, embeddingProgress } = this.store.current;
    if (!report) return waitingOrBusy(indicator);
    // [VSIX-ACTIVITY-BAR] [VSIX-SCAN-STATE-UPDATING] Lead with the shared
    // scan-state row whenever a pass is in flight and retain every session row.
    const rows = this.sessionRows(report, pendingEmbeddingModel, embeddingProgress);
    return indicator ? [indicator, ...rows] : rows;
  }

  private sessionRows(
    report: Report,
    pendingEmbeddingModel: string | null,
    embeddingProgress: EmbeddingProgress | null,
  ): Node[] {
    const activeModel =
      report.embedding_provenance?.model_id ?? "Select model to enable AI matches";
    const model = pendingEmbeddingModel
      ? `${pendingEmbeddingModel} (loading…)`
      : activeModel;
    const cache = `${report.cache_stats.hits} hit / ${report.cache_stats.misses} miss`;
    const state = this.clientOf() ? "running" : "stopped";
    const rows: Node[] = [
      new SessionFieldNode("Embedding model", model, "deslop.pickEmbeddingModel"),
    ];
    if (embeddingProgress) {
      rows.push(new SessionFieldNode("Embedding", formatProgress(embeddingProgress)));
    }
    rows.push(
      new SessionFieldNode("Cache", cache),
      new SessionFieldNode("Files analysed", String(report.files_analysed)),
      new SessionFieldNode("Files skipped", String(report.files_skipped.length)),
      new SessionFieldNode("C++ files partly read", String(report.files_misread.length)),
      new SessionFieldNode("State", state),
    );
    return rows;
  }
}

// The percentage is the engine's ([METRICS-REPO]) — the same `percent`
// function every report figure goes through, carried on the progress
// payload. This row only truncates it to whole percent for the width it
// has; dividing `done` by `total` here would be a second percentage
// engine.
function formatProgress(progress: {
  phase: string;
  done: number;
  total: number;
  percent: number;
  model_id: string;
  message: string | undefined;
}): string {
  const done = progress.done.toLocaleString();
  const total = progress.total.toLocaleString();
  const percent = Math.floor(progress.percent);
  const phase = progress.phase.replace(/_/g, " ");
  const detail = progress.message ? ` · ${progress.message}` : "";
  return `${phase} · ${progress.model_id} · ${done} / ${total} (${percent}%)${detail}`;
}
