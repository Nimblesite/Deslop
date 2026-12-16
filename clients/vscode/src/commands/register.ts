// Command palette + gutter interactions. Every command forwards to the LSP
// or opens a webview; nothing owns UI-only state.

import * as path from "node:path";
import * as vscode from "vscode";

import { ReportStore } from "../reportStore";
import { isFile } from "../pathUtils";
import { openClusterPanel, openDuplicationReportPanel, openReportPanel } from "../webview/panels";
import { showHtmlReport } from "../webview/htmlReport";
import { pickEmbeddingModel } from "./embeddingPicker";
import {
  chooseTopOffendersFilter,
  clearTopOffendersFilter,
  chooseTopOffendersGrouping,
  setTopOffendersGroupBy,
} from "./topOffendersView";
import { Report, ReportCluster, ReportOccurrence } from "../types/report";
import { ClusterNode, OccurrenceNode } from "../tree/providers";
import type { GroupBy } from "../tree/grouping";
import { comparePairEndpoints, compareWithCanonicalTarget } from "./compare";
import { ClientFactory, isNumber, isString, occurrenceFromCommandTarget } from "./deps";
import {
  aiPayloadForCluster,
  canonicalOccurrenceForCluster,
  clusterIdForTreeNode,
  copyClusterLocations,
  copyContextForAI,
  copyHumanLocation,
  copySourceSnippet,
  openAllOccurrences,
  revealOccurrenceInExplorer,
} from "./treeMenus";

const LSP_REFRESH_REPORT_COMMAND = "deslop.lsp.refreshReport";
const LSP_RENDER_HTML_REPORT_COMMAND = "deslop.lsp.renderHtmlReport";
const UTF8_ENCODING = "utf8";
const WORKSPACE_EXECUTE_COMMAND_METHOD = "workspace/executeCommand";
const LSP_CLIENT_NOT_READY_MESSAGE = "Deslop: LSP client is not ready.";
const SHOW_ALL_LENSES_SETTING = "showAllLenses";
const MARKDOWN_LANGUAGE = "markdown";
const UNKNOWN_VALUE = "unknown";

interface CommandDeps {
  readonly context: vscode.ExtensionContext;
  readonly store: ReportStore;
  readonly clientOf: ClientFactory;
}

interface CommandBinding {
  readonly id: string;
  readonly run: (deps: CommandDeps, ...args: unknown[]) => unknown;
}

/** Each grouping mode's palette entry, named for the mode it shows. [VSIX-TOP-OFFENDERS-GROUPING] */
const SHOW_GROUPING_COMMANDS: ReadonlyArray<readonly [GroupBy, string]> = [
  ["cluster", "deslop.topOffenders.showByCluster"],
  ["file", "deslop.topOffenders.showByFile"],
  ["folder", "deslop.topOffenders.showByFolder"],
  ["kind", "deslop.topOffenders.showByKind"],
  ["language", "deslop.topOffenders.showByLanguage"],
];

const nodeCommand = <T>(id: string, fn: (node: T) => unknown): CommandBinding => ({
  id,
  run: (_deps, node) => fn(node as T),
});

const clientCommand = (id: string, fn: (clientOf: ClientFactory) => unknown): CommandBinding => ({
  id,
  run: ({ clientOf }) => fn(clientOf),
});

const panelCommand = (
  id: string,
  fn: (context: vscode.ExtensionContext, store: ReportStore) => unknown,
): CommandBinding => ({
  id,
  run: ({ context, store }) => fn(context, store),
});

// [VSIX-COMMANDS] Single source of truth for every command-palette entry.
// Exported read-only so tests can pin the palette contract without
// colliding with the real extension's registrations in a shared host.
export const COMMAND_BINDINGS: readonly CommandBinding[] = [
  panelCommand("deslop.openReport", openReportPanel),
  panelCommand("deslop.openWorstCluster", openWorstCluster),
  { id: "deslop.openCluster", run: ({ context, store }, id) => openClusterPanel(context, store, id as string) },
  nodeCommand<unknown>("deslop.openOccurrence", openOccurrenceTarget),
  { id: "deslop.pickEmbeddingModel", run: ({ store, clientOf }) => pickEmbeddingModel(store, clientOf) },
  clientCommand("deslop.refreshReport", refreshReport),
  { id: "deslop.toggleShowAllLenses", run: toggleShowAllLenses },
  { id: "deslop.showSchemaDoc", run: ({ context, store, clientOf }) => openSchemaDoc(context, store, clientOf) },
  clientCommand("deslop.revealCpuReport", openCpuReport),
  // [VSIX-CODE-LENS] The lens "Jump" action cycles occurrences without
  // routing through textDocument/definition ([LSP-NON-INTERFERENCE]).
  { id: "deslop.jumpToNextOccurrence", run: ({ store }, clusterId, occurrenceIndex) => jumpToNextOccurrence(store, clusterId, occurrenceIndex) },
  { id: "deslop.comparePair", run: ({ clientOf }, left, right) => comparePairEndpoints(clientOf, left, right) },
  { id: "deslop.compareWithCanonical", run: ({ store, clientOf }, target, occurrence) => compareWithCanonicalTarget(store, clientOf, target, occurrence) },
  { id: "deslop.compareOccurrenceWithCanonical", run: ({ store, clientOf }, target) => compareWithCanonicalTarget(store, clientOf, target) },
  nodeCommand<ClusterNode>("deslop.openAllOccurrences", openAllOccurrences),
  nodeCommand<ClusterNode>("deslop.openCanonicalFile", openCanonicalOccurrence),
  { id: "deslop.openClusterDetails", run: ({ context, store }, node) => openClusterDetails(context, store, node as ClusterNode | OccurrenceNode) },
  ...SHOW_GROUPING_COMMANDS.map(([mode, id]) => ({ id, run: () => setTopOffendersGroupBy(mode) })),
  { id: "deslop.topOffenders.chooseGrouping", run: chooseTopOffendersGrouping },
  { id: "deslop.topOffenders.chooseFilter", run: ({ store }) => chooseTopOffendersFilter(store) },
  // Same handler as chooseFilter; separate id so the toolbar can swap in
  // the active-filter icon via the deslop.topOffendersFiltered context key.
  { id: "deslop.topOffenders.chooseFilterActive", run: ({ store }) => chooseTopOffendersFilter(store) },
  { id: "deslop.topOffenders.clearFilter", run: () => clearTopOffendersFilter() },
  panelCommand("deslop.openDuplicationReport", openDuplicationReportPanel),
  clientCommand("deslop.openHtmlReport", openHtmlReport),
  { id: "deslop.copyContextForAI", run: ({ store }, node) => copyContextForAI(node as ClusterNode | OccurrenceNode, store) },
  { id: "deslop.copyClusterContextById", run: ({ store }, id) => copyClusterContextById(store, id) },
  nodeCommand<OccurrenceNode>("deslop.copyHumanLocation", copyHumanLocation),
  nodeCommand<ClusterNode>("deslop.copyClusterLocations", copyClusterLocations),
  nodeCommand<OccurrenceNode>("deslop.copySourceSnippet", copySourceSnippet),
  nodeCommand<OccurrenceNode>("deslop.revealOccurrenceInExplorer", revealOccurrenceInExplorer),
];

export function registerCommands(
  context: vscode.ExtensionContext,
  store: ReportStore,
  clientOf: ClientFactory,
): void {
  const deps = { context, store, clientOf };
  for (const binding of COMMAND_BINDINGS) {
    context.subscriptions.push(
      vscode.commands.registerCommand(binding.id, (...args: unknown[]) =>
        binding.run(deps, ...args),
      ),
    );
  }
}

export function refreshReport(clientOf: ClientFactory): Thenable<unknown> | undefined {
  return clientOf()?.sendRequest(WORKSPACE_EXECUTE_COMMAND_METHOD, {
    command: LSP_REFRESH_REPORT_COMMAND,
    arguments: [],
  });
}

// [OUTPUT-HUMAN-HTML] Asks the LSP to render the full standalone HTML report
// and shows it in an in-editor browser tab. The renderer lives in the engine,
// so neither this client nor the JetBrains plugins re-implement it. The render
// is synchronous on the LSP side and can be slow on large workspaces, so the
// round-trip runs under a progress notification that clears when the tab opens
// or on error — otherwise the click reads as a frozen UI (#256).
export async function openHtmlReport(clientOf: ClientFactory): Promise<void> {
  const client = clientOf();
  if (!client) {
    void vscode.window.showInformationMessage(LSP_CLIENT_NOT_READY_MESSAGE);
    return;
  }
  const html = await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Notification, title: "Deslop: rendering HTML report…" },
    () =>
      client.sendRequest<string>(WORKSPACE_EXECUTE_COMMAND_METHOD, {
        command: LSP_RENDER_HTML_REPORT_COMMAND,
        arguments: [],
      }),
  );
  if (!isString(html) || html.length === 0) {
    void vscode.window.showInformationMessage("Deslop: no HTML report available yet.");
    return;
  }
  showHtmlReport(html);
}

export async function toggleShowAllLenses(): Promise<void> {
  const cfg = vscode.workspace.getConfiguration("deslop");
  const next = !cfg.get<boolean>(SHOW_ALL_LENSES_SETTING, false);
  await cfg.update(SHOW_ALL_LENSES_SETTING, next, vscode.ConfigurationTarget.Workspace);
}

export async function openOccurrenceTarget(target: unknown): Promise<void> {
  const occurrence = occurrenceFromCommandTarget(target);
  if (occurrence) await openOccurrence(occurrence);
  else void vscode.window.showInformationMessage("Deslop: no occurrence resolved for this command.");
}

export async function copyClusterContextById(store: ReportStore, id: unknown): Promise<void> {
  const clusterId = isString(id) ? id : String(id);
  const cluster = store.current.report?.clusters.find((c) => c.id === clusterId);
  if (!cluster) return;
  const rank = (store.current.report?.clusters.indexOf(cluster) ?? -1) + 1;
  await vscode.env.clipboard.writeText(aiPayloadForCluster(cluster, rank));
  void vscode.window.showInformationMessage("Copied AI context to clipboard");
}

export function openClusterDetails(
  context: vscode.ExtensionContext,
  store: ReportStore,
  node: ClusterNode | OccurrenceNode,
): void {
  const id = clusterIdForTreeNode(node, store);
  if (id) openClusterPanel(context, store, id);
  else void vscode.window.showInformationMessage("Deslop: no cluster resolved for this tree row.");
}

export async function openCanonicalOccurrence(node: ClusterNode): Promise<void> {
  const occurrence = canonicalOccurrenceForCluster(node);
  if (!occurrence) {
    void vscode.window.showInformationMessage(
      "Deslop: no canonical occurrence resolved for this cluster.",
    );
    return;
  }
  await openOccurrence(occurrence);
}

export function openWorstCluster(ctx: vscode.ExtensionContext, store: ReportStore): void {
  const report = store.current.report;
  const worst = report?.clusters[0];
  if (!worst) {
    vscode.window.showInformationMessage("Deslop: no duplication detected.");
    return;
  }
  openClusterPanel(ctx, store, worst.id);
}

export function resolveOccurrenceUri(occurrencePath: string): vscode.Uri {
  if (path.isAbsolute(occurrencePath)) return vscode.Uri.file(occurrencePath);
  const root = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  const resolved = root ? path.join(root, occurrencePath) : occurrencePath;
  return vscode.Uri.file(resolved);
}

export async function openOccurrence(occurrence: ReportOccurrence): Promise<void> {
  const uri = resolveOccurrenceUri(occurrence.path);
  const doc = await vscode.workspace.openTextDocument(uri);
  const editor = await vscode.window.showTextDocument(doc);
  const start = byteToPosition(doc, occurrence.start_byte);
  const end = byteToPosition(doc, occurrence.end_byte);
  editor.revealRange(new vscode.Range(start, end), vscode.TextEditorRevealType.InCenter);
  editor.selection = new vscode.Selection(start, end);
}

export async function jumpToNextOccurrence(
  store: ReportStore,
  clusterId?: unknown,
  occurrenceIndex?: unknown,
): Promise<void> {
  const report = store.current.report;
  if (!report) return;
  const commandTarget = occurrenceAfterCommandIndex(report, clusterId, occurrenceIndex);
  if (commandTarget) {
    await openOccurrence(commandTarget).catch(() => undefined);
    return;
  }
  if (clusterId !== undefined || occurrenceIndex !== undefined) return;

  const editor = vscode.window.activeTextEditor;
  if (!editor) return;
  const here = editor.selection.active;
  const activePath = editor.document.uri.fsPath;
  const cluster = findClusterContaining(report.clusters, activePath, editor.document, here);
  if (!cluster) {
    vscode.window.showInformationMessage("Deslop: no cluster at cursor.");
    return;
  }
  const inActiveFile = isFile(activePath);
  const others = cluster.occurrences.filter((o) => !inActiveFile(o.path));
  const next = others[0] ?? cluster.occurrences[0];
  if (!next) return;
  await openOccurrence(next).catch(() => undefined);
}

function occurrenceAfterCommandIndex(
  report: Report,
  clusterId: unknown,
  occurrenceIndex: unknown,
): ReportOccurrence | undefined {
  if (
    !isString(clusterId) ||
    !isNumber(occurrenceIndex) ||
    !Number.isInteger(occurrenceIndex) ||
    occurrenceIndex < 0
  ) {
    return undefined;
  }
  const cluster = report.clusters.find((candidate) => candidate.id === clusterId);
  if (!cluster?.occurrences.length) return undefined;
  return cluster.occurrences[(occurrenceIndex + 1) % cluster.occurrences.length];
}

export async function openSchemaDoc(
  ctx: vscode.ExtensionContext,
  store: ReportStore,
  clientOf?: ClientFactory,
): Promise<void> {
  // The packaged markdown is the current extension-facing reference.
  // RPC/snapshot fallbacks are only for unusual packaging failures;
  // persisted reports may be discarded and recreated when their shape
  // no longer matches.
  const packaged = await readPackagedSchemaDoc(ctx);
  const remote = await fetchSchemaDocViaRpc(clientOf);
  const fallback = store.current.report?.schema_doc;
  const content =
    firstNonEmpty(packaged, remote, fallback) ?? "Schema doc unavailable.";
  const doc = await vscode.workspace.openTextDocument({
    language: MARKDOWN_LANGUAGE,
    content,
  });
  await vscode.window.showTextDocument(doc, { preview: true });
  void ctx;
}

async function fetchSchemaDocViaRpc(clientOf?: ClientFactory): Promise<string | undefined> {
  const client = clientOf?.();
  if (!client) return undefined;
  try {
    const text = await client.sendRequest<string>("deslop/reportSchemaDoc");
    return isString(text) && text.length > 0 ? text : undefined;
  } catch {
    return undefined;
  }
}

async function readPackagedSchemaDoc(
  ctx: vscode.ExtensionContext,
): Promise<string | undefined> {
  try {
    const uri = vscode.Uri.joinPath(ctx.extensionUri, "dist", "schema_doc.md");
    const bytes = await vscode.workspace.fs.readFile(uri);
    const text = Buffer.from(bytes).toString(UTF8_ENCODING);
    return text.length > 0 ? text : undefined;
  } catch {
    return undefined;
  }
}

function firstNonEmpty(...values: (string | undefined)[]): string | undefined {
  return values.find((value) => isString(value) && value.length > 0);
}

interface CpuPhaseRecord {
  readonly phase?: string;
  readonly started_at_ms?: number;
  readonly duration_ms?: number;
  readonly cpu_ms?: number;
  readonly files_touched?: readonly string[];
}

interface CpuReport {
  readonly current_phase?: string;
  readonly last_100_phases?: readonly CpuPhaseRecord[];
  readonly handler_counts?: Readonly<Record<string, number>>;
  readonly in_flight?: {
    readonly pending_watcher_events?: number;
    readonly pending_embed_requests?: number;
    readonly in_progress_parse_batch?: number | null;
  };
}

export async function openCpuReport(clientOf: ClientFactory): Promise<void> {
  const client = clientOf();
  if (!client) {
    void vscode.window.showInformationMessage(LSP_CLIENT_NOT_READY_MESSAGE);
    return;
  }
  const report = await client.sendRequest<CpuReport>("deslop/cpuReport");
  const doc = await vscode.workspace.openTextDocument({
    language: MARKDOWN_LANGUAGE,
    content: renderCpuReport(report),
  });
  await vscode.window.showTextDocument(doc, { preview: true });
}

export function renderCpuReport(report: CpuReport): string {
  const inFlight = report.in_flight ?? {};
  const handlers = Object.entries(report.handler_counts ?? {}).sort(([left], [right]) =>
    left.localeCompare(right),
  );
  const phases = report.last_100_phases ?? [];
  const lines = [
    "# Deslop CPU Report",
    "",
    `- Current phase: ${report.current_phase ?? UNKNOWN_VALUE}`,
    `- Pending watcher events: ${inFlight.pending_watcher_events ?? 0}`,
    `- Pending embedding requests: ${inFlight.pending_embed_requests ?? 0}`,
    `- In-progress parse batch: ${inFlight.in_progress_parse_batch ?? 0}`,
    "",
    "## Handler Counts",
    "",
    "| Handler | Count |",
    "|---|---:|",
    ...handlers.map(([name, count]) => `| \`${name}\` | ${count} |`),
    "",
    "## Last 100 Phases",
    "",
    "| Phase | Started ms | Wall ms | CPU ms | Files |",
    "|---|---:|---:|---:|---|",
    ...phases.map((phase) => {
      const files = (phase.files_touched ?? []).join(", ");
      return `| ${phase.phase ?? UNKNOWN_VALUE} | ${phase.started_at_ms ?? 0} | ${phase.duration_ms ?? 0} | ${phase.cpu_ms ?? 0} | ${files || "-"} |`;
    }),
  ];
  return lines.join("\n");
}

export function findClusterContaining(
  clusters: ReportCluster[],
  filePath: string,
  document: vscode.TextDocument,
  position: vscode.Position,
): ReportCluster | undefined {
  const byte = utf8ByteOffset(document, position);
  const inThisFile = isFile(filePath);
  return clusters.find((c) =>
    c.occurrences.some(
      (o) => inThisFile(o.path) && byte >= o.start_byte && byte <= o.end_byte,
    ),
  );
}

export function byteToPosition(doc: vscode.TextDocument, byte: number): vscode.Position {
  const buffer = Buffer.from(doc.getText(), UTF8_ENCODING);
  const slice = buffer.slice(0, Math.min(byte, buffer.length)).toString(UTF8_ENCODING);
  return doc.positionAt(slice.length);
}

export function utf8ByteOffset(doc: vscode.TextDocument, position: vscode.Position): number {
  return Buffer.byteLength(
    doc.getText(new vscode.Range(new vscode.Position(0, 0), position)),
    UTF8_ENCODING,
  );
}
