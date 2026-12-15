// Shared fixtures and diff helpers for command-implementation unit suites.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import * as path from "node:path";
import type { LanguageClient } from "vscode-languageclient/node";
import { comparePairEndpoints } from "../../commands/compare";
import { reportWithClusters } from "./report.helpers";
import { ReportStore } from "../../reportStore";
import { storeWith } from "./report-store.helpers";
import { ClusterNode, OccurrenceNode } from "../../tree/providers";
import { Report, ReportCluster, ReportOccurrence } from "../../types/report";
import { occurrence, wireCluster } from "../cluster.helpers";
import { extensionRoot } from "./package.helpers";

export const UTF8_ENCODING = "utf8";
// [VSIX-PAIR-COMPARE] Without a language client the diff still opens; the
// title then carries the two names and no engine verdict.
export const NO_CLIENT = (): LanguageClient | undefined => undefined;
export const TEST_SOURCE_PATH = "src/foo.cs";
export const SECOND_TEST_SOURCE_PATH = "src/bar.cs";
export const FILE_A_NAME = "A.cs";
export const FILE_B_NAME = "B.cs";
export const FILE_C_NAME = "C.cs";
export const TEST_TEN = 10;
export const TEST_TWENTY = 20;
export const DEFAULT_CLUSTER_WEIGHT = TEST_TEN;
export const DEFAULT_OCCURRENCE_END_BYTE = 50;
export const TEST_TWO = 2;
export const TEST_THREE = 3;
export const SHORT_OCCURRENCE_END_BYTE = TEST_THREE;
export const THIRD_LINE_INDEX = TEST_TWO;
export const THREE_LINE_COUNT = TEST_THREE;
export const THIRD_RANK = TEST_THREE;
export const CODE_FENCE = "```";

export async function findDiffTab(): Promise<vscode.TabInputTextDiff> {
  for (let i = 0; i < TEST_TWENTY; i += 1) {
    for (const group of vscode.window.tabGroups.all) {
      for (const tab of group.tabs) {
        if (tab.input instanceof vscode.TabInputTextDiff) return tab.input;
      }
    }
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 50);
    });
  }
  throw new Error("no diff tab opened after comparePairEndpoints");
}

export function diffTabLabel(): string | undefined {
  return vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .find((tab) => tab.input instanceof vscode.TabInputTextDiff)?.label;
}

export async function closeAllDiffs(): Promise<void> {
  await vscode.commands.executeCommand("workbench.action.closeAllEditors");
}

type CompareEndpoint = Parameters<typeof comparePairEndpoints>[1];

export async function openCompareDiff(
  message: string,
  left: CompareEndpoint,
  right: CompareEndpoint,
) {
  await closeAllDiffs();
  await comparePairEndpoints(NO_CLIENT, left, right);
  const diff = await findDiffTab();
  assert.notEqual(diff.original.toString(), diff.modified.toString(), message);
  const leftDocument = await vscode.workspace.openTextDocument(diff.original);
  const rightDocument = await vscode.workspace.openTextDocument(diff.modified);
  return { diff, left: leftDocument, right: rightDocument };
}

export async function commandsEventuallyInclude(...ids: string[]): Promise<string[]> {
  for (let i = 0; i < 30; i += 1) {
    const commands = await vscode.commands.getCommands(true);
    if (ids.every((id) => commands.includes(id))) return commands;
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 100);
    });
  }
  return await vscode.commands.getCommands(true);
}

export function cluster(id: string, paths: string[]): ReportCluster {
  return wireCluster({
    id,
    mass: DEFAULT_CLUSTER_WEIGHT,
    occurrences: paths.map((p) =>
      occurrence(p, 0, DEFAULT_OCCURRENCE_END_BYTE),
    ),
  });
}

export function clusterWithRanges(
  id: string,
  occurrences: { path: string; start_byte: number; end_byte: number }[],
  rank = 1,
): ReportCluster {
  return wireCluster({
    id,
    rank,
    mass: DEFAULT_CLUSTER_WEIGHT,
    occurrences: occurrences.map((o) =>
      occurrence(o.path, o.start_byte, o.end_byte),
    ),
  });
}

export function report(clusters: ReportCluster[]): Report {
  return reportWithClusters(
    clusters,
    { schema_doc: "# docs" },
    {
      analysed_loc: TEST_TEN,
      duplicated_loc: 5,
      duplication_percent: 50,
      duplicated_files: 1,
    },
  );
}

export function storeForCluster(candidate: ReportCluster): ReportStore {
  return storeWith(report([candidate]));
}

export function packagedSchemaDocPath(): string {
  return path.join(extensionRoot(), "dist", "schema_doc.md");
}

export function fixtureOccurrence(
  overrides: Partial<ReportOccurrence> = {},
): ReportOccurrence {
  return {
    ...occurrence(TEST_SOURCE_PATH, 0, DEFAULT_OCCURRENCE_END_BYTE),
    ...overrides,
  };
}

export function clusterNodeFor(c: ReportCluster): ClusterNode {
  return new ClusterNode(c);
}

export function occurrenceNodeFor(o: ReportOccurrence): OccurrenceNode {
  return new OccurrenceNode(o);
}
