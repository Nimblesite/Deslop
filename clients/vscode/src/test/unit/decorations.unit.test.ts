// Unit: decorations helpers. Runs under vscode-test so the real vscode
// module is available for TextDocument/Position wiring.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import { clusterHoverMarkdown } from "../../clusterHover";
import { byteRangeToRange } from "../../decorations/manager";
import { kindTitle, ReportCluster, ReportOccurrence } from "../../types/report";
import { FIXTURE_KIND, occurrence, pairCluster } from "../cluster.helpers";
import { assertCanonicalComparison } from "./comparison.helpers";

const HOVER_CLUSTER_ID = "cluster-1";
const HOVER_CLUSTER_MASS = 10;
const HOVER_CLUSTER_NODE_COUNT = 2;
const HOVER_CLUSTER_COPIES = 4;
const HOVER_PATHS = ["/a.cs", "/b.cs"] as const;

function cluster(): ReportCluster {
  return pairCluster(HOVER_CLUSTER_ID, HOVER_CLUSTER_MASS, HOVER_PATHS, HOVER_CLUSTER_NODE_COUNT, HOVER_CLUSTER_COPIES);
}

suite("decorations helpers", () => {
  test("the cluster hover renders the shared card design without raw AI data", () => {
    const md = clusterHoverMarkdown(cluster());
    const text = md.value;
    // Clone kind title and count visible. The count is the engine's
    // `occurrence_count` — the fixture carries four copies and ships two
    // of them, exactly as the live wire does when it caps the list — so
    // this also pins that the hover shows the cluster's real size rather
    // than the length of the slice it happens to hold. The hover and the
    // hover provider used to answer this question with two different
    // helpers ([PRINCIPLES-ONE-CALCULATION]).
    assert.match(text, new RegExp(kindTitle(FIXTURE_KIND)), "the hover is titled by the clone kind");
    assert.equal(cluster().occurrences.length, 2, "fixture: only two occurrences travelled");
    assert.match(text, /×\s*4/, "instance count must be the engine's, not the carried list's");
    // Canonical section present.
    assert.match(text, /Canonical/, "canonical section must be shown");
    // Action links present.
    assert.match(text, /command:deslop.openCluster/);
    // [VSIX-PAIR-COMPARE] A link must identify the chosen peer range; the
    // canonical endpoint is resolved from the same current cluster.
    assertCanonicalComparison(text, cluster());
    assert.doesNotMatch(text, /command:deslop\.comparePair/);
    // No raw AI data.
    assert.doesNotMatch(text, /Type-/);
    assert.doesNotMatch(text, /structural/i);
    assert.doesNotMatch(text, /jaccard/i);
    assert.doesNotMatch(text, /embedding/i);
    assert.doesNotMatch(text, /fused/i);
  });

  test("byteRangeToRange returns null when range exceeds the document", async () => {
    const doc = await vscode.workspace.openTextDocument({
      content: "abc\ndef\n",
      language: "plaintext",
    });
    const targetOccurrence: ReportOccurrence = { ...occurrence("/x", 0, 9999), language: "plaintext" };
    assert.equal(byteRangeToRange(doc, targetOccurrence), null);
  });

  test("byteRangeToRange maps bytes to positions inside the document", async () => {
    const doc = await vscode.workspace.openTextDocument({
      content: "hello\nworld\n",
      language: "plaintext",
    });
    const targetOccurrence: ReportOccurrence = { ...occurrence("/x", 0, 5), language: "plaintext" };
    const range = byteRangeToRange(doc, targetOccurrence);
    assert.ok(range);
    assert.equal(range.start.line, 0);
    assert.equal(range.start.character, 0);
    assert.equal(range.end.line, 0);
    assert.equal(range.end.character, 5);
  });
});
