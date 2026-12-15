// Unit: status bar scan-state rendering ([VSIX-STATUS-BAR], [VSIX-SCAN-STATE-ACCEPTANCE])
// and pure path helpers.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import { StatusBar, sameFile, shortPath } from "../../commands/statusBar";
import { ReportStore } from "../../reportStore";
import { Report } from "../../types/report";
import { emptyReport, repoMetrics } from "./report.helpers";
import { occurrence, wireCluster } from "../cluster.helpers";
import {
  assertUpdateTextClean,
  EXPECTED_STATUS_BAR_FULL_SCAN,
  EXPECTED_STATUS_BAR_STARTING,
  EXPECTED_STATUS_BAR_UPDATING_BARE,
  EXPECTED_STATUS_BAR_UPDATING_ONE_FILE,
  EXPECTED_STATUS_BAR_UPDATING_THREE_FILES,
  ONE_CHANGED_FILE,
  THREE_CHANGED_FILES,
} from "./scan-state.helpers";

const CLOSE_ALL_EDITORS = "workbench.action.closeAllEditors";
const RETIRED_ANALYSING_METHOD = "setAnalysing";
const EXPECTED_READY_TEXT = "dedup · 1 findings · #1=Alpha.cs · embed=off";
const EXPECTED_FAILED_TEXT = "$(error) dedup Stopped: server exited";
const FAILED_MESSAGE = "server exited";

function report(): Report {
  return emptyReport({
    tool_version: "v",
    files_analysed: 5,
    files_skipped: [],
    cache_stats: { hits: 1, misses: 2 },
    metrics: repoMetrics({
      analysed_loc: 200,
      duplicated_loc: 50,
      duplication_percent: 25,
      clusters_total: 2,
      duplicated_files: 1,
    }),
    clusters: [
      wireCluster({
        id: "a",
        mass: 10,
        canonical_node_count: 3,
        occurrences: [occurrence("/tmp/A/Alpha.cs", 0, 10)],
      }),
    ],
  });
}

suite("statusBar ([VSIX-STATUS-BAR] [VSIX-SCAN-STATE-ACCEPTANCE])", () => {
  test("renders starting, full scan, update (with and without file counts), ready, and failed", async () => {
    await vscode.commands.executeCommand(CLOSE_ALL_EDITORS);
    const store = new ReportStore();
    const bar = new StatusBar(store);
    try {
      assert.equal(
        RETIRED_ANALYSING_METHOD in bar,
        false,
        "setAnalysing must be removed; status bar reads store scan state directly",
      );
      assert.equal(bar.text, EXPECTED_STATUS_BAR_STARTING);

      store.setLifecycle({ kind: "fullScan" });
      assert.equal(bar.text, EXPECTED_STATUS_BAR_FULL_SCAN);

      store.setSnapshot(report(), 1);
      store.setLifecycle({ kind: "ready" });
      assert.equal(bar.text, EXPECTED_READY_TEXT);

      store.setLifecycle({ kind: "updating", changedFiles: THREE_CHANGED_FILES });
      const threeFilesText = bar.text;
      assert.equal(
        threeFilesText,
        `${EXPECTED_READY_TEXT}${EXPECTED_STATUS_BAR_UPDATING_THREE_FILES}`,
      );
      assertUpdateTextClean(threeFilesText);

      store.setLifecycle({ kind: "updating", changedFiles: ONE_CHANGED_FILE });
      const oneFileText = bar.text;
      assert.equal(
        oneFileText,
        `${EXPECTED_READY_TEXT}${EXPECTED_STATUS_BAR_UPDATING_ONE_FILE}`,
      );
      assertUpdateTextClean(oneFileText);

      store.setLifecycle({ kind: "updating", changedFiles: null });
      const bareUpdateText = bar.text;
      assert.equal(
        bareUpdateText,
        `${EXPECTED_READY_TEXT}${EXPECTED_STATUS_BAR_UPDATING_BARE}`,
      );
      assertUpdateTextClean(bareUpdateText);

      store.setLifecycle({ kind: "failed", message: FAILED_MESSAGE });
      assert.equal(bar.text, EXPECTED_FAILED_TEXT);
    } finally {
      bar.dispose();
    }
  });

  test("sameFile compares exact + suffix forms", () => {
    assert.equal(sameFile("/a/b/file.cs", "/a/b/file.cs"), true);
    assert.equal(sameFile("/a/b/file.cs", "file.cs"), true);
    assert.equal(sameFile("/a/b/file.cs", "/x/file.cs"), false);
  });

  test("shortPath strips everything before the last separator", () => {
    assert.equal(shortPath("/a/b/c.cs"), "c.cs");
    assert.equal(shortPath("C:\\a\\b\\c.cs"), "c.cs");
    assert.equal(shortPath("basename"), "basename");
  });
});
