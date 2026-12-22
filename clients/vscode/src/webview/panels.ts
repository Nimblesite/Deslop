// Extension-side glue for the two Preact webviews. Per [VSIX-STATE]:
// the extension is the only writer of the webview's signals — any change
// to the report here fans out as a postMessage. Zero ad-hoc state.

import * as vscode from "vscode";
import * as path from "node:path";
import { effect, untracked } from "@preact/signals-core";

import { COLOR } from "../design";
import { reportWithDisplayLocations } from "../locations";
import { logError, logWarn } from "../logging";
import { ReportStore } from "../reportStore";
import { scanStatePresentation, type LifecyclePhase } from "../scanState";
import { anchorForClusterId, ClusterAnchor, clusterPanelFeed } from "../clusterSelection";
import { PairEndpoint, Report, ReportOccurrence } from "../types/report";
import { fileStartOccurrence, topOccurrenceInFile } from "../tree/rollup";

/** The context every failed webview message is logged under. */
export const HANDLE_MESSAGE_FAILED = "webview: handleMessage failed";

/** #606 The cluster panel asks for the locations of the cluster `n` / `p` moved to. */
const NAVIGATE_CLUSTER_MESSAGE = "navigate/cluster";
const SCAN_STATE_MESSAGE = "scan/state";
const FACET_FILTER_MESSAGE = "facetFilter/set";
const READY_MESSAGE = "ready";

type PanelKind = "cluster" | "report" | "duplication";

const CLUSTER_PANEL_KIND: PanelKind = "cluster";
const REPORT_PANEL_KIND: PanelKind = "report";
const DUPLICATION_PANEL_KIND: PanelKind = "duplication";

// [VSIX-PAIR-COMPARE] The wire endpoint identity: path plus byte range. A
// payload without all three well-typed fields is not an endpoint. The shape
// is the generated wire type — a second hand-written copy here could drift
// from what the engine actually sends.
export type PairEndpointPayload = PairEndpoint;

export function compareEndpointFromPayload(
  value: unknown,
  requireInteger = false,
): PairEndpointPayload | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const candidate = value as Partial<PairEndpointPayload>;
  const validOffset = requireInteger ? Number.isInteger : Number.isFinite;
  if (typeof candidate.path !== "string" || candidate.path.length === 0) return undefined;
  if (typeof candidate.start_byte !== "number" || !validOffset(candidate.start_byte)) return undefined;
  if (typeof candidate.end_byte !== "number" || !validOffset(candidate.end_byte)) return undefined;
  return { path: candidate.path, start_byte: candidate.start_byte, end_byte: candidate.end_byte };
}

interface WebviewPanelState {
  panel: vscode.WebviewPanel;
  kind: PanelKind;
  storeSubscription: vscode.Disposable;
}

const activePanels = new Map<string, WebviewPanelState>();

// Reveal-or-create, shared by every panel: a second open of the same key
// raises the live panel instead of stacking a duplicate, and disposal drops
// both the store subscription and the registry entry.
function openPanel(
  context: vscode.ExtensionContext,
  store: ReportStore,
  key: string,
  kind: PanelKind,
  title: string,
  selection?: ClusterSelection,
): void {
  const existing = activePanels.get(key);
  if (existing) return existing.panel.reveal(vscode.ViewColumn.Active);
  const panel = createPanel(context, kind, title);
  const unsub = wirePanel(panel, store, kind, selection);
  wireMessages(panel, store);
  panel.onDidDispose(() => {
    unsub.dispose();
    activePanels.delete(key);
  });
  activePanels.set(key, { panel, kind, storeSubscription: unsub });
}

export function openClusterPanel(
  context: vscode.ExtensionContext,
  store: ReportStore,
  clusterId: string,
): void {
  const anchor = anchorForClusterId(store.current.report, clusterId);
  openPanel(
    context,
    store,
    `cluster:${clusterId}`,
    CLUSTER_PANEL_KIND,
    `Deslop: cluster ${clusterId}`,
    { anchor },
  );
}

// [VSIX-REPORT-WEBVIEW] Full report webview — the host pushes report
// snapshots; the webview stays dumb and renders from store signals.
export function openReportPanel(context: vscode.ExtensionContext, store: ReportStore): void {
  openPanel(context, store, "report", REPORT_PANEL_KIND, "Deslop: report");
}

// [VSIX-METRICS-REPORT] Duplication report — the headline of the
// Duplication panel opens this. Reuses the report-snapshot push so the
// webview renders the per-folder/per-file breakdown from the same data.
export function openDuplicationReportPanel(
  context: vscode.ExtensionContext,
  store: ReportStore,
): void {
  openPanel(context, store, "duplication", DUPLICATION_PANEL_KIND, "Deslop: Duplication");
}

function createPanel(
  context: vscode.ExtensionContext,
  kind: PanelKind,
  title: string,
): vscode.WebviewPanel {
  const mediaRoot = vscode.Uri.file(path.join(context.extensionPath, "media"));
  const panel = vscode.window.createWebviewPanel(
    `deslop.${kind}`,
    title,
    vscode.ViewColumn.Active,
    {
      enableScripts: true,
      retainContextWhenHidden: true,
      localResourceRoots: [mediaRoot],
    },
  );
  panel.webview.html = buildHtml(panel.webview, context, kind);
  return panel;
}

function wireMessages(panel: vscode.WebviewPanel, store: ReportStore): void {
  panel.webview.onDidReceiveMessage((msg: unknown) => {
    handleMessage(store, msg).catch((err: unknown) => logError(err, HANDLE_MESSAGE_FAILED));
  });
}

interface ClusterSelection {
  readonly anchor: ClusterAnchor;
}

function wirePanel(
  panel: vscode.WebviewPanel,
  store: ReportStore,
  kind: PanelKind,
  selection?: ClusterSelection,
): vscode.Disposable {
  void kind;
  const pushReport = (report: Report | null): void => {
    if (!report) return;
    void panel.webview.postMessage({
      kind: "report/snapshot",
      report: reportWithDisplayLocations(report),
    });
  };
  if (selection) return wireClusterFeed(panel, store, selection.anchor, pushReport);
  return wireReportFeed(panel, store, pushReport);
}

// [VSIX-SCAN-STATE] Post the server's scan state alongside its shared
// presentation so the report and duplication webviews never reword it.
function pushScanState(panel: vscode.WebviewPanel, state: LifecyclePhase): void {
  void panel.webview.postMessage({
    kind: SCAN_STATE_MESSAGE,
    state,
    presentation: scanStatePresentation(state),
  });
}

function pushReportFeed(
  panel: vscode.WebviewPanel,
  store: ReportStore,
  pushReport: (report: Report | null) => void,
): void {
  void panel.webview.postMessage({
    kind: FACET_FILTER_MESSAGE,
    filter: store.facetFilter.value,
  });
  pushReport(store.visibleReport.value);
}

// [VSIX-STATE-DIRTY] [FACET-TOP-OFFENDERS-FILTER] [VSIX-SCAN-STATE] [VSIX-PERF]
// Separate effects keep scan-state pushes tiny without re-serialising reports.
function wireReportFeed(
  panel: vscode.WebviewPanel,
  store: ReportStore,
  pushReport: (report: Report | null) => void,
): vscode.Disposable {
  const reportSub = effect(() => pushReportFeed(panel, store, pushReport));
  const scanSub = effect(() => pushScanState(panel, store.lifecycle.value));
  const onReady = panel.webview.onDidReceiveMessage((message: unknown) => {
    if (messageKind(message) !== READY_MESSAGE) return;
    untracked(() => {
      pushReportFeed(panel, store, pushReport);
      pushScanState(panel, store.lifecycle.value);
    });
    onReady.dispose();
  });
  return {
    dispose: () => {
      reportSub();
      scanSub();
      onReady.dispose();
    },
  };
}

// The cluster detail panel pins to a stable anchor instead of the volatile
// content-hash id, re-resolving the live cluster on every generation so the
// selection survives id churn and dirty elision (#173). Delays the first push
// until the webview has mounted and acknowledged via `ready`.
function wireClusterFeed(
  panel: vscode.WebviewPanel,
  store: ReportStore,
  opened: ClusterAnchor,
  pushReport: (report: Report | null) => void,
): vscode.Disposable {
  let ready = false;
  let anchor = opened;
  const push = (): void => {
    if (ready) pushClusterFeed(panel, store, anchor, pushReport);
  };
  // [VSIX-PERF] Track only the report signals. The explicit reads keep the
  // subscription alive while we wait for `ready`, and they exclude lifecycle /
  // embedding-progress / pending-model ticks so those no longer re-push the feed.
  const sub = { dispose: effect(() => {
    void store.report.value;
    void store.visibleReport.value;
    push();
  }) };
  const once = panel.webview.onDidReceiveMessage((m: unknown) => {
    if (messageKind(m) !== "ready") return;
    ready = true;
    push();
    once.dispose();
  });
  // #606 `n` / `p` move the panel to a cluster it holds only as an id; the
  // host re-anchors there and ships that cluster's locations.
  const navigate = panel.webview.onDidReceiveMessage((m: unknown) => {
    const id = messageKind(m) === NAVIGATE_CLUSTER_MESSAGE ? (m as { id?: unknown }).id : undefined;
    if (typeof id !== "string") return;
    anchor = anchorForClusterId(untracked(() => store.report.value), id);
    push();
  });
  panel.onDidDispose(() => {
    once.dispose();
    navigate.dispose();
  });
  return sub;
}

/** A webview message's `kind`, or undefined for anything that is not a message. */
function messageKind(message: unknown): unknown {
  return message !== null && typeof message === "object" ? (message as { kind?: unknown }).kind : undefined;
}

// Pushes the snapshot + selection so the opened cluster is always resolvable,
// logging when it has genuinely left the report so the failure is never silent.
function pushClusterFeed(
  panel: vscode.WebviewPanel,
  store: ReportStore,
  anchor: ClusterAnchor,
  pushReport: (report: Report | null) => void,
): void {
  const canonical = store.report.value;
  const visible = store.visibleReport.value;
  if (!canonical || !visible) return;
  const feed = clusterPanelFeed(canonical, visible, anchor);
  pushReport(feed.report);
  void panel.webview.postMessage({ kind: "select/cluster", id: feed.selectedId });
  if (feed.selectedId === null) {
    logWarn("cluster no longer exists", {
      clusterId: anchor.id,
      // Diagnostic only — read untracked so it doesn't widen the effect's deps.
      generation: untracked(() => store.current.generation),
    });
  }
}

function buildHtml(
  webview: vscode.Webview,
  context: vscode.ExtensionContext,
  kind: PanelKind,
): string {
  const scriptPath = vscode.Uri.file(
    path.join(context.extensionPath, "media", "webview", `${kind}.js`),
  );
  const scriptUri = webview.asWebviewUri(scriptPath).toString();
  const csp = [
    `default-src 'none'`,
    `style-src ${webview.cspSource} 'unsafe-inline'`,
    `script-src ${webview.cspSource}`,
    `font-src ${webview.cspSource}`,
    `img-src ${webview.cspSource} data:`,
  ].join("; ");
  return /* html */ `<!doctype html>
    <html lang="en">
      <head>
        <meta charset="utf-8" />
        <meta http-equiv="Content-Security-Policy" content="${csp}" />
        <title>Deslop</title>
        <style>body { background: ${COLOR.surface}; margin: 0; }</style>
      </head>
      <body>
        <div id="root"></div>
        <script type="module" src="${scriptUri}"></script>
      </body>
    </html>`;
}

export async function handleMessage(store: ReportStore, message: unknown): Promise<void> {
  if (!message || typeof message !== "object") return;
  const m = message as { kind?: string } & Record<string, unknown>;
  switch (m.kind) {
    case "open/cluster": {
      const id = typeof m["id"] === "string" ? m["id"] : null;
      if (id) await vscode.commands.executeCommand("deslop.openCluster", id);
      return;
    }
    case "open/occurrence": {
      const occurrence = m["occurrence"] as ReportOccurrence | undefined;
      if (occurrence) await vscode.commands.executeCommand("deslop.openOccurrence", occurrence);
      return;
    }
    case "open/file": {
      // [VSIX-METRICS-REPORT-NAVIGATE] A Duplication panel file row opens
      // the file at its highest-ranked duplicate, through the same
      // command every occurrence link uses. It resolves from the visible
      // projection the panel renders, so an unsaved file's stale ranges
      // are never a target ([VSIX-STATE-DIRTY]).
      const filePath = m["path"];
      if (typeof filePath !== "string" || filePath.length === 0) return;
      const report = store.current.visibleReport;
      if (!report) return;
      const occurrence = topOccurrenceInFile(report.clusters, filePath) ?? fileStartOccurrence(report.metrics, filePath);
      if (!occurrence) return;
      await vscode.commands.executeCommand("deslop.openOccurrence", occurrence);
      return;
    }
    case "compare/canonical": {
      // [VSIX-PAIR-COMPARE] Preserve the clicked row and resolve its current canonical.
      const id = m["clusterId"];
      const occurrence = compareEndpointFromPayload(m["occurrence"]);
      if (typeof id === "string" && occurrence) {
        await vscode.commands.executeCommand("deslop.compareWithCanonical", id, occurrence);
      }
      return;
    }
    case "compare/pair": {
      // [VSIX-PAIR-COMPARE] Both endpoints arrive explicitly from the
      // caller; the host never substitutes an endpoint in this route.
      const left = compareEndpointFromPayload(m["left"]);
      const right = compareEndpointFromPayload(m["right"]);
      if (left && right) {
        await vscode.commands.executeCommand("deslop.comparePair", left, right);
      }
      return;
    }
    case "refresh":
      await vscode.commands.executeCommand("deslop.refreshReport");
      return;
    case undefined:
      return;
    default:
      return;
  }
}
