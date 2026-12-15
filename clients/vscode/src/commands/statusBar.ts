// [VSIX-STATUS-BAR] — `dedup · N · #1=File.cs:230 · embed=<model>`.
// Fully signal-driven: the effect() in the constructor tracks every
// signal read inside render(), so the bar updates automatically on
// any relevant store change ([VSIX-REACTIVITY], [VSIX-SCAN-STATE]).

import * as vscode from "vscode";
import { effect } from "@preact/signals-core";

import { isFile, shortPath } from "../pathUtils";
import { ReportStore } from "../reportStore";
import { scanStatePresentation, statusBarScanText } from "../scanState";
import { formatPercent } from "../types/format";
import { applyFacetFilter, isClone, type Report, type ReportCluster } from "../types/report";

export { shortPath } from "../pathUtils";

const STATUS_BAR_PRIORITY = 50;
const STATUS_BAR_NAME = "Deslop";
const OPEN_WORST_CLUSTER_COMMAND = "deslop.openWorstCluster";
const FULL_SCAN_PHASE = "fullScan";
const FAILED_PHASE = "failed";
const UNKNOWN_PATH = "?";
const EMBED_OFF = "off";

function clustersInActiveEditor(visibleClusters: readonly ReportCluster[]): readonly ReportCluster[] {
  const editorPath = vscode.window.activeTextEditor?.document.uri.fsPath;
  if (!editorPath) return visibleClusters;
  const inActiveFile = isFile(editorPath);
  return visibleClusters.filter((cluster) =>
    cluster.occurrences.some((occurrence) => inActiveFile(occurrence.path)),
  );
}

function formatStatusBarBase(
  report: Report,
  visibleClusters: readonly ReportCluster[],
  inFileCount: number,
): string {
  const worst = visibleClusters[0];
  const worstLabel =
    worst && isClone(worst)
      ? ` · #${worst.rank}=${shortPath(worst.occurrences[0]?.path ?? UNKNOWN_PATH)}`
      : "";
  const embed = report.embedding_provenance?.model_id ?? EMBED_OFF;
  return `dedup · ${inFileCount} findings${worstLabel} · embed=${embed}`;
}

function formatStatusBarTooltip(
  report: Report,
  visibleClusters: readonly ReportCluster[],
  inFileCount: number,
  statusLabel: string | undefined,
): vscode.MarkdownString {
  const statusLine = statusLabel ? `${statusLabel}\n\n` : "";
  return new vscode.MarkdownString(
    `**${STATUS_BAR_NAME}**\n\n` +
      statusLine +
      `${visibleClusters.length} findings shown, ${inFileCount} in this file\n\n` +
      `duplication: \`${formatPercent(report.metrics.duplication_percent)}\` ` +
      `(${report.metrics.duplicated_loc}/${report.metrics.analysed_loc} LOC)\n\n` +
      `Click to jump to the worst offender.`,
  );
}

export class StatusBar implements vscode.Disposable {
  private readonly item: vscode.StatusBarItem;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(private readonly store: ReportStore) {
    this.item = vscode.window.createStatusBarItem(
      vscode.StatusBarAlignment.Right,
      STATUS_BAR_PRIORITY,
    );
    this.item.name = STATUS_BAR_NAME;
    this.item.command = OPEN_WORST_CLUSTER_COMMAND;
    this.disposables.push(
      this.item,
      // Tracks visibleReport, lifecycle, and facetFilter signals. Runs
      // immediately (initial render) and again on every relevant change.
      { dispose: effect(() => this.render()) },
      vscode.window.onDidChangeActiveTextEditor(() => this.render()),
    );
    this.item.show();
  }

  /** Current text rendered on the status-bar item ([VSIX-STATUS-BAR]). */
  get text(): string {
    return this.item.text;
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
  }

  private render(): void {
    // [VSIX-STATE-DIRTY] [VSIX-STATUS-BAR] Render from visible projection and
    // the server's scan state through the shared module.
    const { visibleReport: report, lifecycle, facetFilter } = this.store.current;
    const presentation = scanStatePresentation(lifecycle);
    if (lifecycle.kind === FULL_SCAN_PHASE || lifecycle.kind === FAILED_PHASE || !report) {
      this.item.text = statusBarScanText(lifecycle, null);
      this.item.tooltip = presentation?.label ?? STATUS_BAR_NAME;
      return;
    }
    // [FACET-TOP-OFFENDERS-FILTER] The status-bar count must agree with
    // the filtered tree it summarises (#195's consistency clause).
    const visibleClusters = applyFacetFilter(report.clusters, facetFilter);
    const inFileCount = clustersInActiveEditor(visibleClusters).length;
    const baseText = formatStatusBarBase(report, visibleClusters, inFileCount);
    this.item.text = statusBarScanText(lifecycle, baseText);
    this.item.tooltip = formatStatusBarTooltip(
      report,
      visibleClusters,
      inFileCount,
      presentation?.label,
    );
  }
}
