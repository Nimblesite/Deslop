// Unit: canonical cluster file command. Keeps the focused coverage out of the
// older command-impls file, which is already over the repo line budget.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";

import { withTempFiles } from "./temp-file.helpers";
import { openCanonicalOccurrence } from "../../commands/register";
import { canonicalOccurrenceForCluster } from "../../commands/treeMenus";
import { ClusterNode } from "../../tree/providers";
import { ReportCluster } from "../../types/report";
import { expectActiveSelection } from "../editor.helpers";
import { occurrence, wireCluster } from "../cluster.helpers";

const CANONICAL_FILE_NAME = "Canonical.cs";
const SIBLING_FILE_NAME = "Sibling.cs";
const CLOSE_ALL_EDITORS = "workbench.action.closeAllEditors";

function clusterWithRanges(
  id: string,
  occurrences: { path: string; start_byte: number; end_byte: number }[],
): ReportCluster {
  return wireCluster({
    id,
    mass: 10,
        occurrences: occurrences.map((o) =>
    occurrence(o.path, o.start_byte, o.end_byte),
  ),
  });
}

function clusterNodeFor(c: ReportCluster): ClusterNode {
  return new ClusterNode(c);
}

suite("canonical file command", () => {
  test("canonicalOccurrenceForCluster returns the first occurrence", () => {
    const c = clusterWithRanges("c-canonical", [
      {path: "src/canonical.cs", start_byte: 10, end_byte: 20},
      {path: "src/sibling.cs", start_byte: 30, end_byte: 40},
    ]);
    const first = c.occurrences[0];
    assert.ok(first, "cluster must have a canonical occurrence");
    assert.strictEqual(canonicalOccurrenceForCluster(clusterNodeFor(c)), first);
  });

  test("openCanonicalOccurrence opens the first occurrence at its line and column", async () => {
    const startByte = Buffer.byteLength("zero\n  ", "utf8");
    const endByte = startByte + Buffer.byteLength("canonical", "utf8");
    await withTempFiles("cdd-canon-", [
      [CANONICAL_FILE_NAME, "zero\n  canonical target\n"],
      [SIBLING_FILE_NAME, "sibling target\n"],
    ], async (file) => {
      const c = clusterWithRanges("c-open-canonical", [
        { path: file(CANONICAL_FILE_NAME), start_byte: startByte, end_byte: endByte },
        { path: file(SIBLING_FILE_NAME), start_byte: 0, end_byte: 7 },
      ]);

      try {
        await openCanonicalOccurrence(clusterNodeFor(c));
        expectActiveSelection(file(CANONICAL_FILE_NAME), 1, 2, 11, "canonical command must open an editor");
      } finally {
        await vscode.commands.executeCommand(CLOSE_ALL_EDITORS);
      }
    });
  });

  test("openCanonicalOccurrence is a no-op for an empty cluster", async () => {
    const c = clusterWithRanges("c-empty", []);
    await openCanonicalOccurrence(clusterNodeFor(c));
  });
});
