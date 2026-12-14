// Unit: SessionProvider. Drives getChildren() against a seeded store.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";
import { ReportStore } from "../../reportStore";
import { cluster, labelText, report, sessionPanel, storeWith, treeStore } from "./tree.helpers";
import {
  assertBusyRow,
  assertUpdateTextClean,
  EXPECTED_ERROR_ICON,
  EXPECTED_FULL_SCAN_LABEL,
  EXPECTED_STARTING_LABEL,
  EXPECTED_SYNC_SPIN_ICON,
  EXPECTED_UPDATING_ICON,
  EXPECTED_UPDATING_LABEL,
  EXPECTED_UPDATING_ONE_FILE_LABEL,
  EXPECTED_UPDATING_THREE_FILES_LABEL,
  ONE_CHANGED_FILE,
  THREE_CHANGED_FILES,
  treeIconId,
} from "./scan-state.helpers";

const STRING_TYPE_NAME = "string";
const EMBEDDING_MODEL_LABEL = "Embedding model";
const SESSION_ROW_COUNT = 5;
const LEADING_SCAN_ROW_COUNT = 1;
const FULL_SCAN_PHASE = { kind: "fullScan" } as const;
const UPDATING_COUNTED_PHASE = { kind: "updating", changedFiles: THREE_CHANGED_FILES } as const;
const UPDATING_SINGLE_FILE_PHASE = { kind: "updating", changedFiles: ONE_CHANGED_FILE } as const;
const UPDATING_BARE_PHASE = { kind: "updating", changedFiles: null } as const;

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
  test("renders four session rows when a report is loaded", () => {
    const provider = sessionPanel(treeStore([cluster("a", 1, "/f")]), NO_CLIENT);
    const nodes = provider.getChildren();
    assert.equal(nodes.length, SESSION_ROW_COUNT);
    assert.equal(provider.getChildren(nodes[0]).length, 0);
  });

  test("omits internal report format fields from the human session panel (#118)", () => {
    const nodes = sessionPanel(treeStore([cluster("a", 1, "/f")]), NO_CLIENT).getChildren();
    const labels = nodes.map(labelText);
    assert.deepEqual(labels, [EMBEDDING_MODEL_LABEL, "Cache", "Files analysed", "Files skipped", "State"]);
    assert.equal(nodes.length, SESSION_ROW_COUNT);
    assert.ok(labels.includes(EMBEDDING_MODEL_LABEL));
    assert.ok(labels.includes("Files analysed"));
    assert.ok(labels.includes("State"));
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
    const nodes = sessionPanel(store, NO_CLIENT).getChildren();
    assert.equal(nodes.length, LEADING_SCAN_ROW_COUNT, "only the scan row renders before a report");
    assertBusyRow(nodes[0], EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);
  });

  test("leads with the update row (with and without a changed-file count) and keeps every session row", () => {
    const store = treeStore([cluster("a", 1, "/f")]);
    const provider = sessionPanel(store, NO_CLIENT);

    store.setLifecycle(FULL_SCAN_PHASE);
    const [fullScanRow] = provider.getChildren();
    assert.ok(fullScanRow, "full scan row must lead");
    assertBusyRow(fullScanRow, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);

    store.setLifecycle(UPDATING_COUNTED_PHASE);
    const counted = provider.getChildren();
    const [countedRow] = counted;
    assert.equal(counted.length, SESSION_ROW_COUNT + LEADING_SCAN_ROW_COUNT, "update row plus the five session rows");
    assert.ok(countedRow, "counted update row must lead");
    assertBusyRow(countedRow, EXPECTED_UPDATING_THREE_FILES_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(countedRow));
    assert.notEqual(treeIconId(fullScanRow), treeIconId(countedRow), "fullScan and updating icons must differ");
    assert.equal(provider.getChildren(countedRow).length, 0, "the scan row has no children");

    store.setLifecycle(UPDATING_SINGLE_FILE_PHASE);
    const [singleRow] = provider.getChildren();
    assert.ok(singleRow, "single-file update row must lead");
    assertBusyRow(singleRow, EXPECTED_UPDATING_ONE_FILE_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(singleRow));

    store.setLifecycle(UPDATING_BARE_PHASE);
    const bare = provider.getChildren();
    const [bareRow] = bare;
    assert.equal(bare.length, SESSION_ROW_COUNT + LEADING_SCAN_ROW_COUNT, "update row plus the five session rows");
    assert.ok(bareRow, "bare update row must lead");
    assertBusyRow(bareRow, EXPECTED_UPDATING_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(bareRow));
    const labels = bare.map((n) => (typeof n.label === STRING_TYPE_NAME ? n.label : ""));
    assert.deepEqual(
      labels.slice(LEADING_SCAN_ROW_COUNT),
      [EMBEDDING_MODEL_LABEL, "Cache", "Files analysed", "Files skipped", "State"],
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
