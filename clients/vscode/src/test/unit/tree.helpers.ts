// Shared factories for tree-provider unit tests.
// Non-`.test.ts` so the Mocha glob does not load this as a suite.

import * as vscode from "vscode";
import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as nodePath from "node:path";
import type { LanguageClient } from "vscode-languageclient/node";
import {
  ClusterKind,
  FileMetric,
  RepoMetrics,
  Report,
  ReportCluster,
  Severity,
} from "../../types/report";
import { ReportStore } from "../../reportStore";
import {
  MetricsProvider,
  SessionProvider,
  StatusTicker,
  TopOffendersProvider,
} from "../../tree/providers";
import { emptyReport, metrics as zeroMetrics, storeWith } from "./report-store.helpers";
import { FIXTURE_KIND, occurrence, stampRanks, wireCluster } from "../cluster.helpers";
import type { Node } from "../../tree/nodes";

/** Re-exported so a tree suite reaches for one helper module, not two. */
export { storeWith };

/** A store seeded with the tree suites' `report(..)` shape at generation 0
 * — the seeding line every tree suite opened with. */
export function treeStore(
  clusters: ReportCluster[] = [],
  metricsOverride: Partial<RepoMetrics> = {},
): ReportStore {
  return storeWith(report(clusters, metricsOverride));
}

/** The Top Offenders panel over `store`. The panel constructors take a
 * fresh `StatusTicker` in every suite; building it here keeps the ticker
 * out of 35 call sites. */
export function topOffenders(store: ReportStore): TopOffendersProvider {
  return new TopOffendersProvider(store, new StatusTicker());
}

/** The Duplication panel over `store`. */
export function metricsPanel(store: ReportStore): MetricsProvider {
  return new MetricsProvider(store, new StatusTicker());
}

/** The Session panel over `store`, resolving its LSP client through
 * `clientOf` exactly as the extension does. */
export function sessionPanel(
  store: ReportStore,
  clientOf: () => LanguageClient | undefined,
): SessionProvider {
  return new SessionProvider(store, new StatusTicker(), clientOf);
}

export function cluster(
  id: string,
  mass: number,
  occurrencePath: string,
  startByte = 0,
  endByte = 20,
  severity: Severity = "information",
  rank = 1,
  kind: ClusterKind = FIXTURE_KIND,
): ReportCluster {
  return wireCluster({
    id,
    rank,
    severity: severity,
    kind,
    mass,
    occurrences: [
      occurrence(occurrencePath, startByte, endByte),
      occurrence(`${occurrencePath}.other`, startByte, endByte),
    ],
  });
}

export function labelText(item: vscode.TreeItem): string {
  return typeof item.label === "string" ? item.label : item.label?.label ?? "";
}

export function iconColorId(item: vscode.TreeItem): string {
  const icon = item.iconPath as vscode.ThemeIcon | undefined;
  const color = icon?.color;
  return String(color?.id ?? "");
}

export function tooltipText(item: vscode.TreeItem): string {
  if (item.tooltip instanceof vscode.MarkdownString) return item.tooltip.value;
  return String(item.tooltip ?? "");
}

/** The first child of `provider` under `parent` — the roots when omitted — asserted present. */
export function firstChildOf(provider: { getChildren(node?: Node): Node[] }, parent?: Node): Node {
  const [first] = provider.getChildren(parent);
  assert.ok(first, parent ? `a child of "${labelText(parent)}" must exist` : "the provider must have a root");
  return first;
}

/** The first root's collapsible state, as `getTreeItem` reports it. */
export function assertRootCollapsible(
  provider: TopOffendersProvider,
  state: vscode.TreeItemCollapsibleState,
  why: string,
): void {
  const root = provider.getChildren()[0];
  assert.ok(root, "the provider must have a root");
  assert.equal(provider.getTreeItem(root).collapsibleState, state, why);
}

/** The first two rows of `provider`, asserted present under `why`. */
export function twoRowsOf(
  provider: { getChildren(): vscode.TreeItem[] },
  why: readonly [string, string],
): [vscode.TreeItem, vscode.TreeItem] {
  const [first, second] = provider.getChildren();
  assert.ok(first, why[0]);
  assert.ok(second, why[1]);
  return [first, second];
}

/** How often a tree provider announced new data. */
export interface RefreshCounter {
  readonly count: () => number;
  readonly dispose: () => void;
}

/** Counts the tree-data change events `provider` fires until `dispose` is called. */
export function countTreeRefreshes(provider: vscode.TreeDataProvider<unknown>): RefreshCounter {
  const changed = provider.onDidChangeTreeData;
  if (!changed) throw new Error(`${provider.constructor.name} fires no tree-data change events`);
  let fires = 0;
  const subscription = changed(() => {
    fires += 1;
  });
  return {
    count: () => fires,
    dispose: () => {
      subscription.dispose();
    },
  };
}

/** Builds a `FileMetric` (a file or folder wire row). The percentage is
 * a literal, exactly as the engine's single `percent` function would
 * emit it — deriving it here would be a second calculation, which
 * [METRICS-REPO] prohibits outside the Rust core. */
export function fileMetric(
  path: string,
  analysedLoc: number,
  duplicatedLoc: number,
  duplicationPercent: number,
): FileMetric {
  return {
    path,
    analysed_loc: analysedLoc,
    duplicated_loc: duplicatedLoc,
    duplication_percent: duplicationPercent,
  };
}

/** The tree suites' populated metrics block, over the shared zero base. */
export function metrics(overrides: Partial<RepoMetrics> = {}): RepoMetrics {
  return zeroMetrics({
    analysed_loc: 100,
    duplicated_loc: 10,
    duplication_percent: 10,
    duplicated_files: 2,
    ...overrides,
  });
}

export function report(
  clusters: ReportCluster[],
  metricsOverride: Partial<RepoMetrics> = {},
): Report {
  return emptyReport({
    tool_version: "v",
    files_analysed: 5,
    files_skipped: [],
    files_misread: [],
    cache_stats: { hits: 1, misses: 2 },
    metrics: metrics({ clusters_total: clusters.length, ...metricsOverride }),
    schema_doc: "docs",
    embedding_provenance: {
      provider_id: "ollama",
      model_id: "nomic-embed-text",
      model_version: "1",
      dimensions: 768,
      attempted_subtrees: 0,
      succeeded_subtrees: 0,
      indexed_subtrees: 0,
      failed_subtrees: 0,
    },
    // The engine stamps the ranking onto the report it publishes, so a
    
    clusters: stampRanks(clusters),
  });
}

// Save and restore a persisted `deslop.*` setting so a dispatch-style
// test that flips it cannot leak into the next test in the same
// vscode-test process. Restores the prior Global value (undefined
// clears it back to the package default).
export async function withSetting<T>(
  key: string,
  value: T,
  body: () => Promise<void> | void,
): Promise<void> {
  const cfg = () => vscode.workspace.getConfiguration("deslop");
  const previous = cfg().inspect<T>(key)?.globalValue;
  await cfg().update(key, value, vscode.ConfigurationTarget.Global);
  try {
    await body();
  } finally {
    await cfg().update(key, previous, vscode.ConfigurationTarget.Global);
  }
}

/** Runs a Top Offenders suite in ungrouped cluster mode and restores the user's setting. */
export function useClusterGrouping(): void {
  suiteSetup(async () => {
    await vscode.workspace.getConfiguration("deslop").update("topOffenders.groupBy", "cluster", vscode.ConfigurationTarget.Global);
  });
  suiteTeardown(async () => {
    await vscode.workspace.getConfiguration("deslop").update("topOffenders.groupBy", undefined, vscode.ConfigurationTarget.Global);
  });
}

export function withGroupBy(
  value: "cluster" | "file" | "folder" | "kind" | "language",
  body: () => Promise<void> | void,
): Promise<void> {
  return withSetting("topOffenders.groupBy", value, body);
}

/** Load a retired setting as an existing workspace file would, without registering it again. */
export async function withSavedSetting(key: string, value: unknown, body: () => Promise<void> | void): Promise<void> {
  const folder = vscode.workspace.workspaceFolders?.[0];
  assert.ok(folder, "saved-setting tests require a fixture workspace");
  const settingsPath = nodePath.join(folder.uri.fsPath, ".vscode", "settings.json");
  const original = fs.existsSync(settingsPath) ? fs.readFileSync(settingsPath, "utf8") : "{}";
  const settings = JSON.parse(original) as Record<string, unknown>;
  settings[`deslop.${key}`] = value;
  await writeSavedSettings(settingsPath, JSON.stringify(settings), key);
  try {
    assert.deepEqual(vscode.workspace.getConfiguration("deslop").get(key), value);
    await body();
  } finally {
    await writeSavedSettings(settingsPath, original, key);
  }
}

function writeSavedSettings(settingsPath: string, contents: string, key: string): Promise<void> {
  fs.mkdirSync(nodePath.dirname(settingsPath), { recursive: true });
  return new Promise((resolve) => {
    const subscription = vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration(`deslop.${key}`)) {
        subscription.dispose();
        resolve();
      }
    });
    fs.writeFileSync(settingsPath, contents);
  });
}
