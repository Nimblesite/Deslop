import { buildServerArgs, currentInitializationOptions, syncEmbeddingSettingsToLsp, DESLOP_CONFIGURATION_NAMESPACE } from "./extensionConfiguration";
export { buildServerArgs, currentInitializationOptions, syncEmbeddingSettingsToLsp } from "./extensionConfiguration";
// Deslop VSIX entry point. Per CLAUDE.md: < 500 lines, thin glue,
// all UI logic split across bubble/, tree/, decorations/, commands/, webview/.

import { computed, effect } from "@preact/signals-core";
import * as vscode from "vscode";
import { watchDiagnosticPresentation } from "./diagnosticPresentation";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

import {
  BundledBinaryMissingError,
  UnsupportedPlatformError,
  ResolvedBinary,
  loadDeploymentManifest,
  resolveBinary,
  resolveHostBinaries,
  BinaryVerificationError,
  BinaryMissingError,
  DeploymentManifest,
  BinarySettings,
} from "./binary";
import { log, logError, initOutputChannel } from "./logging";
import { wireMcpRegistration } from "./mcpRegistration";
import { wireNotifications, wireSessionReset } from "./notifications";
import { promptToIgnoreCache } from "./gitignorePrompt";
import { ReportStore } from "./reportStore";
import { registerCommands } from "./commands/register";
import {
  isTopOffendersFilterActive,
  readTopOffendersFilter,
} from "./commands/topOffendersView";
import { normalizeGroupBy } from "./tree/grouping";
import {
  TopOffendersProvider,
  MetricsProvider,
  SessionProvider,
  StatusTicker,
} from "./tree/providers";
import { ANALYSED_LANGUAGE_IDS } from "./types/languages";
import { ClusterHoverProvider } from "./decorations/clusterHoverProvider";
import { DecorationManager } from "./decorations/manager";
import { LiveBubble } from "./bubble/live";
import { StatusBar } from "./commands/statusBar";
import { registerCompareProvider } from "./compare/provider";
import { registerClusterDocumentProvider } from "./clusterDocument";
import { Report } from "./types/report";

let client: LanguageClient | undefined;
let resolvedLsp: ResolvedBinary | undefined;
let resolvedMcp: ResolvedBinary | undefined;
let mcpDefinition: vscode.McpStdioServerDefinition | undefined;
let activeReportStore: ReportStore | undefined;
let activeMetricsView: MetricsProvider | undefined;

const REPORT_READY_CONTEXT = "deslop.reportReady";
const SET_CONTEXT_COMMAND = "setContext";

// Derived from the single language registry so a newly supported language
// reaches the hover card and LSP document sync without a per-site edit
// ([FACET-MODEL] anti-drift). See ANALYSED_LANGUAGE_IDS in types/languages.
const ANALYSED_DOCUMENTS = ANALYSED_LANGUAGE_IDS.map((language) => ({
  language,
  scheme: "file",
}));

/// Public API returned by `activate()`. Lets tests reach the live
/// LanguageClient without parallel activation or command-surface hacks.
export interface ExtensionApi {
  readonly client: LanguageClient | undefined;
  readonly resolvedLsp: ResolvedBinary | undefined;
  readonly resolvedMcp: ResolvedBinary | undefined;
  readonly mcpDefinition: vscode.McpStdioServerDefinition | undefined;
  readonly reportStore: ReportStore | undefined;
  /** The Duplication panel VS Code is rendering ([VSIX-METRICS-PANEL]). */
  readonly metricsView: MetricsProvider | undefined;
  /** The signals runtime `reportStore` belongs to: a consumer loaded
   * outside this bundle subscribes to the store through this `effect`. */
  readonly effect: typeof effect;
}

// [VSIX-ACTIVATION] Entry point: resolve binaries, start the LSP client,
// wire reports/commands/decorations before live analysis begins.
export async function activate(
  context: vscode.ExtensionContext,
): Promise<ExtensionApi> {
  initOutputChannel();
  log("extension activating", {
    extensionPath: context.extensionPath,
    version: currentExtensionVersion(context),
    platform: process.platform,
    arch: process.arch,
  });

  const reportStore = new ReportStore();
  activeReportStore = reportStore;
  context.subscriptions.push(reportStore);
  context.subscriptions.push({
    dispose: () => {
      activeReportStore = undefined;
      activeMetricsView = undefined;
    },
  });
  registerClusterDocumentProvider(context, reportStore);

  const ticker = new StatusTicker();
  context.subscriptions.push(ticker);

  // [VSIX-TOP-OFFENDERS-GROUPING] / [VSIX-TOP-OFFENDERS-SORT] /
  // [VSIX-TOP-OFFENDERS-LANGUAGE-GROUP] Seed the context keys
  // synchronously BEFORE the tree view is created so the title-bar
  // toggles have `when`-clause values to match against on cold start.
  syncTopOffendersContext();
  context.subscriptions.push({ dispose: watchReportReadyContext(reportStore) });
  // [FACET-TOP-OFFENDERS-FILTER] Seed the store's facet-filter mirror so
  // the status bar and webviews slice correctly from the first render.
  reportStore.setFacetFilter(readTopOffendersFilter());
  context.subscriptions.push(watchDiagnosticPresentation(reportStore));

  const topOffenders = new TopOffendersProvider(reportStore, ticker);
  const metrics = new MetricsProvider(reportStore, ticker);
  activeMetricsView = metrics;
  const session = new SessionProvider(reportStore, ticker, () => client);
  // [VSIX-TOP-OFFENDERS-TOOLBAR] Expand All / Collapse All are provider-driven
  // (setBulkExpansion) so they reliably reach every level and sit adjacent in the
  // title bar — no built-in showCollapseAll, which would render a second,
  // detached collapse button.
  const topOffendersView = vscode.window.createTreeView("deslop.topOffenders", {
    treeDataProvider: topOffenders,
  });
  context.subscriptions.push(
    topOffenders,
    metrics,
    session,
    topOffendersView,
    vscode.window.createTreeView("deslop.metrics", {
      treeDataProvider: metrics,
      showCollapseAll: true,
    }),
    vscode.window.createTreeView("deslop.session", {
      treeDataProvider: session,
      showCollapseAll: true,
    }),
    vscode.commands.registerCommand("deslop.revealLog", () =>
      initOutputChannel().show(true),
    ),
    vscode.commands.registerCommand("deslop.topOffenders.expandAll", () => {
      topOffenders.setBulkExpansion("expand");
    }),
    vscode.commands.registerCommand("deslop.topOffenders.collapseAll", () => {
      topOffenders.setBulkExpansion("collapse");
    }),
    vscode.commands.registerCommand("deslop.refresh", () => {
      topOffenders.refresh();
      metrics.refresh();
      session.refresh();
      void vscode.commands.executeCommand("deslop.refreshReport");
    }),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (
        !event.affectsConfiguration("deslop.topOffenders.groupBy") &&
        !event.affectsConfiguration("deslop.topOffenders.filterSeverities")
      ) {
        return;
      }
      syncTopOffendersContext();
      // [FACET-TOP-OFFENDERS-FILTER] Mirror the filter into the store so
      // the status-bar count and webviews slice in lock-step with the tree.
      reportStore.setFacetFilter(readTopOffendersFilter());
      topOffenders.refresh();
    }),
  );

  try {
    const manifest = loadDeploymentManifest(context.extensionPath);
    const resolved = resolveHostBinaries(
      context.extensionPath,
      "vscode",
      manifest,
      currentBinarySettings(),
    );
    resolvedLsp = requireResolved(resolved, "deslop-lsp");
    // [VSIX-MCP-INTEGRATION] Resolve the bundled deslop-mcp so VS Code's
    // MCP-aware agent hosts drive the same live daemon as the UI.
    resolvedMcp = resolved["deslop-mcp"];
    log("lsp resolved", {
      path: resolvedLsp.path,
      source: resolvedLsp.source,
      version: resolvedLsp.version,
    });
    if (resolvedMcp) {
      log("mcp resolved", {
        path: resolvedMcp.path,
        source: resolvedMcp.source,
        version: resolvedMcp.version,
      });
    }
    client = startLanguageClient(resolvedLsp, resolveWorkspaceRoot());
  } catch (err) {
    surfaceStartupFailure(err, reportStore);
    return currentApi();
  }

  // [VSIX-MCP-INTEGRATION] Register the bundled MCP with VS Code's MCP API
  // so agent hosts launch it by absolute path, never a $PATH lookup (#267).
  mcpDefinition = wireMcpRegistration(context, resolvedMcp, resolveWorkspaceRoot());

  // [VSIX-CACHE-IGNORE] Offer to keep `.deslop/` out of git (#286).
  // Deliberately not awaited: activation must not block on a dialog.
  promptToIgnoreCache(context, resolveWorkspaceRoot()).catch((error: unknown) => {
    log("cache ignore prompt failed", { message: String(error) });
  });

  context.subscriptions.push(wireDirtyDocuments(reportStore));

  const decorations = new DecorationManager(reportStore);
  context.subscriptions.push(decorations);

  context.subscriptions.push(
    vscode.languages.registerHoverProvider(
      ANALYSED_DOCUMENTS,
      new ClusterHoverProvider(reportStore),
    ),
  );

  const bubble = new LiveBubble(reportStore, () => client);
  context.subscriptions.push(bubble);

  const statusBar = new StatusBar(reportStore);
  context.subscriptions.push(statusBar);

  registerCompareProvider(context);
  registerCommands(context, reportStore, () => client);
  context.subscriptions.push(
    vscode.commands.registerCommand("deslop.revealActiveBinary", () =>
      revealActiveBinary(resolvedLsp, resolvedMcp),
    ),
  );

  if (client) {
    // [VSIX-SCAN-STATE-UPDATING] Leave the store in `starting` until the server
    // announces its pass kind, and register notifications BEFORE start() so the
    // first deslop/analysisState is never missed. wireSessionReset is armed
    // before start() too so the initial Running transition counts as session one.
    context.subscriptions.push(wireSessionReset(client, reportStore));
    wireNotifications(client, reportStore);
    try {
      await client.start();
    } catch (err) {
      surfaceStartupFailure(err, reportStore);
      return currentApi();
    }
    await seedInitialReport(client, reportStore);
  } else {
    // No workspace folder → nothing to analyse. The LSP was not started
    // (#201), so settle into the idle state rather than a perpetual scan
    // spinner. `scanStatePresentation` renders "ready" as a clean empty view.
    reportStore.setLifecycle({ kind: "ready" });
  }
  context.subscriptions.push(
    // [VSIX-SETTINGS] Hot-reload deslop.* settings to the running LSP
    // without a restart (embedding settings sync here).
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (!event.affectsConfiguration("deslop.embedding")) return;
      syncEmbeddingSettingsToLsp(reportStore, () => client).catch(
        (err: unknown) => logError(err, "sync embedding settings to LSP"),
      );
    }),
  );
  return currentApi();
}

export async function deactivate(): Promise<void> {
  if (client) {
    await client.stop();
    client = undefined;
  }
}

export function currentApi(): ExtensionApi {
  return {
    get client() {
      return client;
    },
    get resolvedLsp() {
      return resolvedLsp;
    },
    get resolvedMcp() {
      return resolvedMcp;
    },
    get mcpDefinition() {
      return mcpDefinition;
    },
    get reportStore() {
      return activeReportStore;
    },
    get metricsView() {
      return activeMetricsView;
    },
    effect,
  };
}

// [VSIX-TOP-OFFENDERS-GROUPING] Mirror grouping and filter state for view commands.
export function syncTopOffendersContext(): void {
  const cfg = vscode.workspace.getConfiguration(DESLOP_CONFIGURATION_NAMESPACE);
  const groupBy = normalizeGroupBy(cfg.get<string>("topOffenders.groupBy", "kind"));
  void vscode.commands.executeCommand(SET_CONTEXT_COMMAND, "deslop.topOffendersGroupBy", groupBy);
  void vscode.commands.executeCommand(
    SET_CONTEXT_COMMAND,
    "deslop.topOffendersFiltered",
    isTopOffendersFilterActive(),
  );
}

/** Writes the `deslop.reportReady` context key. */
function setReportReadyContext(ready: boolean): void {
  void vscode.commands.executeCommand(SET_CONTEXT_COMMAND, REPORT_READY_CONTEXT, ready);
}

/** Keeps `deslop.reportReady` in step with the store; returns the disposer.
 * Reads only the report signal through a `computed`, so the key is written
 * when readiness changes, not on every keystroke or generation
 * ([VSIX-STATE-DIRTY]). */
export function watchReportReadyContext(
  store: ReportStore,
  setContext: (ready: boolean) => void = setReportReadyContext,
): () => void {
  const ready = computed(() => store.report.value !== null);
  return effect(() => setContext(ready.value));
}

export function startLanguageClient(
  lsp: ResolvedBinary,
  workspaceRoot: string | undefined,
): LanguageClient | undefined {
  if (!workspaceRoot) {
    // No workspace folder ⇒ nothing to analyse. Do not launch the server:
    // vscode-languageclient would append its `--stdio` transport flag as the
    // only argv, the Rust binary would read `--stdio` as the workspace root,
    // and the file watcher would crash-loop on that bogus path (#201). This
    // mirrors the MCP guard in wireMcpRegistration.
    log("no workspace folder open; LSP not started (nothing to analyse)", {});
    return undefined;
  }
  const runArgs = buildServerArgs(workspaceRoot, false);
  const debugArgs = buildServerArgs(workspaceRoot, true);
  log("starting language client", {
    lspPath: lsp.path,
    workspaceRoot,
    args: runArgs,
  });
  const serverOptions: ServerOptions = {
    run: { command: lsp.path, transport: TransportKind.stdio, args: runArgs },
    debug: {
      command: lsp.path,
      transport: TransportKind.stdio,
      args: debugArgs,
    },
  };
  const clientOptions: LanguageClientOptions = {
    documentSelector: ANALYSED_DOCUMENTS,
    synchronize: {
      configurationSection: DESLOP_CONFIGURATION_NAMESPACE,
      fileEvents: vscode.workspace.createFileSystemWatcher("**/*.{cs,rs,py}"),
    },
    outputChannel: initOutputChannel(),
    initializationOptions: currentInitializationOptions(),
    // [LSP-NON-INTERFERENCE] No middleware. Deslop's LSP advertises no
    // hover/definition/etc. providers, so there is nothing to intercept
    // or suppress — the editor's own language server owns those. The
    // clone card is rendered by the additive ClusterHoverProvider
    // (registered separately), which stacks alongside the language
    // server's hover instead of replacing it.
  };
  return new LanguageClient(DESLOP_CONFIGURATION_NAMESPACE, "Deslop", serverOptions, clientOptions);
}

export function resolveWorkspaceRoot(): string | undefined {
  const folders = vscode.workspace.workspaceFolders;
  if (!folders || folders.length === 0) return undefined;
  const first = folders[0];
  return first?.uri.fsPath;
}

export function wireDirtyDocuments(store: ReportStore): vscode.Disposable {
  // [LIVE-OPEN-BUFFERS] [VSIX-STATE-DIRTY] Hide stale offsets until the LSP
  // publishes a report that acknowledges this exact editor version.
  const onChange = vscode.workspace.onDidChangeTextDocument((event) => {
    if (event.contentChanges.length === 0) return;
    store.markFileDirty(event.document.uri.fsPath, event.document.version);
  });
  const onSave = vscode.workspace.onDidSaveTextDocument((doc) => {
    store.clearFileDirty(doc.uri.fsPath);
  });
  return {
    dispose: () => {
      onChange.dispose();
      onSave.dispose();
    },
  };
}

export async function seedInitialReport(
  c: LanguageClient,
  store: ReportStore,
): Promise<void> {
  try {
    const snapshot = await c.sendRequest<Report>("deslop/reportGet");
    store.setSnapshot(snapshot, 0);
  } catch (err) {
    logError(err, "seed initial report");
  }
}

export function tryResolveOptional(
  extensionPath: string,
  kind: "mcp",
  manifest: DeploymentManifest,
  settings: BinarySettings = {},
): ResolvedBinary | undefined {
  try {
    return resolveBinary(extensionPath, kind, manifest, settings);
  } catch (err) {
    logError(err, `resolve ${kind} (optional)`);
    return undefined;
  }
}

export function currentBinarySettings(): BinarySettings {
  const cfg = vscode.workspace.getConfiguration(DESLOP_CONFIGURATION_NAMESPACE);
  return {
    lspPath: cfg.get<string>("lspPath", ""),
    mcpPath: cfg.get<string>("mcpPath", ""),
  };
}

export function requireResolved(
  resolved: Record<string, ResolvedBinary>,
  componentId: string,
): ResolvedBinary {
  const binary = resolved[componentId];
  if (!binary)
    throw new Error(
      `Required Deslop component ${componentId} did not resolve.`,
    );
  return binary;
}

export function currentExtensionVersion(
  context: vscode.ExtensionContext,
): string {
  const raw = context.extension.packageJSON as { version?: unknown };
  return typeof raw.version === "string" ? raw.version : "0.0.0";
}

export function revealActiveBinary(
  lsp: ResolvedBinary | undefined,
  mcp: ResolvedBinary | undefined,
): void {
  const lines = [
    lsp
      ? `deslop-lsp → ${lsp.path}  [${lsp.source}, version=${lsp.version ?? "unknown"}]`
      : "deslop-lsp → not resolved",
    mcp
      ? `deslop-mcp → ${mcp.path}  [${mcp.source}, version=${mcp.version ?? "unknown"}]`
      : "deslop-mcp → not bundled",
  ];
  void vscode.window
    .showInformationMessage(lines.join("\n"), { modal: true })
    .then(undefined, (err) => logError(err, "show active binary dialog"));
}

export function surfaceStartupFailure(err: unknown, store?: ReportStore): void {
  logError(err, "language client startup");
  const isMissing = err instanceof BundledBinaryMissingError;
  const isUnsupported = err instanceof UnsupportedPlatformError;
  const isMismatch = err instanceof BinaryVerificationError;
  const isConfiguredMissing = err instanceof BinaryMissingError;
  const message =
    isMissing || isUnsupported || isMismatch || isConfiguredMissing
      ? err.message
      : "Deslop failed to start its analysis server. See the Deslop output channel.";
  store?.setLifecycle({ kind: "failed", message });
  // [VSIX-NOTIFICATIONS] Daemon startup failure → error toast with a
  // "Reveal log" button (sparing notifications only).
  vscode.window.showErrorMessage(message, "Reveal log").then(
    (choice) => {
      if (choice === "Reveal log") initOutputChannel().show();
    },
    (uiErr) => logError(uiErr, "showErrorMessage"),
  );
}
