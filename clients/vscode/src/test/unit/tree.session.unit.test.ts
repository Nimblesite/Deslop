// Unit: SessionProvider. Drives getChildren() against a seeded store.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";
import { ReportStore } from "../../reportStore";
import { cluster, labelText, report, sessionPanel, storeWith, treeStore } from "./tree.helpers";
import {
  assertBusyRow,
  assertLeadingScanRow,
  assertWaitsForResults,
  EXPECTED_ERROR_ICON,
  EXPECTED_FULL_SCAN_LABEL,
  EXPECTED_STARTING_LABEL,
  EXPECTED_SYNC_SPIN_ICON,
  EXPECTED_UPDATING_ICON,
  EXPECTED_UPDATING_LABEL,
  EXPECTED_UPDATING_ONE_FILE_LABEL,
  EXPECTED_UPDATING_THREE_FILES_LABEL,
  FULL_SCAN_PHASE,
  treeIconId,
  UPDATING_BARE_PHASE,
  UPDATING_COUNTED_PHASE,
  UPDATING_SINGLE_FILE_PHASE,
} from "./scan-state.helpers";

const STRING_TYPE_NAME = "string";
const EMBEDDING_MODEL_LABEL = "Embedding model";
const MISREAD_FILES_LABEL = "C++ files partly read";
/** Every Session row of a loaded report, in the order the panel lists them
 *  ([LANG-CAND-CPP-MISREAD]: the panel counts the C++ files read in part). */
const SESSION_ROW_LABELS = [EMBEDDING_MODEL_LABEL, "Cache", "Files analysed", "Files skipped", MISREAD_FILES_LABEL, "State"];
const SESSION_ROW_COUNT = SESSION_ROW_LABELS.length;
/** The unit report names no misread file, so the row counts none. */
const NO_MISREAD_FILES = "0";
const LEADING_SCAN_ROW_COUNT = 1;

/** No LSP client resolved — the panel reports a stopped session. */
const NO_CLIENT = (): LanguageClient | undefined => undefined;
/** A resolved client: the panel only checks presence, never its methods. */
const RUNNING_CLIENT = (): LanguageClient => ({}) as never;

function rowDescription(store: ReportStore, label: string): string {
  const row = rowNamed(sessionPanel(store, RUNNING_CLIENT).getChildren(), label);
  assert.ok(row, `${label} row must be rendered`);
  return String(row.description ?? "");
}

/** The one session row carrying `label`, or undefined when absent. */
function rowNamed(nodes: vscode.TreeItem[], label: string): vscode.TreeItem | undefined {
  return nodes.find((node) => typeof node.label === STRING_TYPE_NAME && node.label === label);
}

suite("SessionProvider", () => {
  test("renders every session row when a report is loaded", () => {
    const provider = sessionPanel(treeStore([cluster("a", 1, "/f")]), NO_CLIENT);
    const nodes = provider.getChildren();
    assert.equal(nodes.length, SESSION_ROW_COUNT);
    assert.equal(provider.getChildren(nodes[0]).length, 0);
  });

  test("omits internal report format fields from the human session panel (#118)", () => {
    const nodes = sessionPanel(treeStore([cluster("a", 1, "/f")]), NO_CLIENT).getChildren();
    const labels = nodes.map(labelText);
    assert.deepEqual(labels, SESSION_ROW_LABELS);
    assert.equal(nodes.length, SESSION_ROW_COUNT);
    assert.ok(labels.includes(EMBEDDING_MODEL_LABEL));
    assert.ok(labels.includes("Files analysed"));
    assert.ok(labels.includes("State"));
    assert.equal(rowDescription(treeStore([cluster("a", 1, "/f")]), MISREAD_FILES_LABEL), NO_MISREAD_FILES);
    assert.ok(!labels.some((label) => /schema/i.test(label)));
  });

  test("renders the shared Starting… scan row before a report arrives", () => {
    const nodes = sessionPanel(new ReportStore(), NO_CLIENT).getChildren();
    assert.equal(nodes.length, LEADING_SCAN_ROW_COUNT);
    assertBusyRow(nodes[0], EXPECTED_STARTING_LABEL, EXPECTED_SYNC_SPIN_ICON);
  });

  // [VSIX-SCAN-STATE-ACCEPTANCE] The Session panel leads with the shared scan
  // row in both busy states and keeps its rows during an update.
  test("leads with the full-scan row before any report exists", () => {
    const store = new ReportStore();
    store.setLifecycle(FULL_SCAN_PHASE);
    const provider = sessionPanel(store, NO_CLIENT);
    const nodes = provider.getChildren();
    assert.equal(nodes.length, LEADING_SCAN_ROW_COUNT, "only the scan row renders before a report");
    assertBusyRow(nodes[0], EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);
    assertWaitsForResults(store, provider);
  });

  test("leads with the update row (with and without a changed-file count) and keeps every session row", () => {
    const store = treeStore([cluster("a", 1, "/f")]);
    const provider = sessionPanel(store, NO_CLIENT);
    const totalWithScan = SESSION_ROW_COUNT + LEADING_SCAN_ROW_COUNT;

    const { row: fullScanRow } = assertLeadingScanRow(
      store, provider, FULL_SCAN_PHASE, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON,
    );
    const { row: countedRow } = assertLeadingScanRow(
      store, provider, UPDATING_COUNTED_PHASE, EXPECTED_UPDATING_THREE_FILES_LABEL, EXPECTED_UPDATING_ICON, totalWithScan,
    );
    assert.notEqual(treeIconId(fullScanRow), treeIconId(countedRow), "fullScan and updating icons must differ");
    assert.equal(provider.getChildren(countedRow).length, 0, "the scan row has no children");

    assertLeadingScanRow(
      store, provider, UPDATING_SINGLE_FILE_PHASE, EXPECTED_UPDATING_ONE_FILE_LABEL, EXPECTED_UPDATING_ICON,
    );
    const { nodes: bare } = assertLeadingScanRow(
      store, provider, UPDATING_BARE_PHASE, EXPECTED_UPDATING_LABEL, EXPECTED_UPDATING_ICON, totalWithScan,
    );
    const labels = bare.map((n) => (typeof n.label === STRING_TYPE_NAME ? n.label : ""));
    assert.deepEqual(
      labels.slice(LEADING_SCAN_ROW_COUNT),
      SESSION_ROW_LABELS,
      "every session row stays beneath the update row in order",
    );
  });

  test("marks state as running when the clientFactory returns a value", () => {
    const nodes = sessionPanel(treeStore(), RUNNING_CLIENT).getChildren();
    assert.ok(rowNamed(nodes, "State"));
  });

  test("renders an Embedding progress row while a swap is in flight", () => {
    // [VSIX-SESSION-PROGRESS]
    const store = treeStore();
    store.setEmbeddingProgress({
      phase: "starting",
      provider_id: "ollama",
      model_id: "nomic-embed-text",
      done: 0,
      total: 23797,
      percent: 0,
      message: undefined,
    });
    assert.match(
      rowDescription(store, "Embedding"),
      /0\s*\/\s*23[,.]?797/,
      "progress description must carry done / total",
    );
  });

  test("Embedding model row shows the pending id with a loading suffix while a swap is in flight", () => {
    // [VSIX-SESSION-PROGRESS]
    const store = treeStore();
    store.setPendingEmbeddingModel("nomic-embed-text");
    assert.match(
      rowDescription(store, EMBEDDING_MODEL_LABEL),
      /nomic-embed-text.*loading/i,
      "pending model id must be visible with a loading hint",
    );
  });

  test("Embedding model row prompts for selection when live embeddings are off", () => {
    // [LIVE-EMBEDDING-CONSENT]
    const snapshot = report([]);
    snapshot.embedding_provenance = undefined;
    const store = storeWith(snapshot);
    assert.match(
      rowDescription(store, EMBEDDING_MODEL_LABEL),
      /select model/i,
      "session panel must make model selection discoverable",
    );
  });

  test("failed lifecycle renders a Stopped error status node with a revealLog command and the error icon", () => {
    // Exercises the shared presentation's failed branch (StatusNode kind=error).
    const store = new ReportStore();
    store.setLifecycle({ kind: "failed", message: "binary missing" });
    const nodes = sessionPanel(store, NO_CLIENT).getChildren();
    const errorNode = nodes.find(
      (n) => typeof n.contextValue === STRING_TYPE_NAME && n.contextValue === "deslop.status.error",
    );
    assert.ok(errorNode, `expected an error StatusNode, got ${JSON.stringify(nodes.map(labelText))}`);
    assert.equal(labelText(errorNode), "Stopped: binary missing");
    assert.equal(treeIconId(errorNode), EXPECTED_ERROR_ICON);
    assert.equal(errorNode.command?.command, "deslop.revealLog");
  });

  test("retains session data during an update — stale > blank ([VSIX-REACTIVITY-TREE])", () => {
    const store = treeStore([cluster("a", 1, "/f")]);
    store.setLifecycle(UPDATING_BARE_PHASE);
    const nodes = sessionPanel(store, NO_CLIENT).getChildren();
    assert.equal(nodes.length, SESSION_ROW_COUNT + LEADING_SCAN_ROW_COUNT, "the update row plus every session row must remain visible");
    const labels = nodes.map((n) => (typeof n.label === STRING_TYPE_NAME ? n.label : ""));
    assert.ok(labels.includes(EMBEDDING_MODEL_LABEL), "Embedding model row must stay visible");
    assert.ok(labels.includes("State"), "State row must stay visible");
  });
});
