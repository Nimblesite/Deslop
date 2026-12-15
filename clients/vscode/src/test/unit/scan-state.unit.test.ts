// [VSIX-SCAN-STATE] [VSIX-SCAN-STATE-UPDATING] [VSIX-SCAN-STATE-ACCEPTANCE]
// Unit: pure scan-state presentation, wire mapping, status-bar fragments, and
// single-source-of-truth wording check across production sources.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";

import {
  lifecycleFromAnalysisState,
  scanStatePresentation,
  STATUS_BAR_FULL_SCAN,
  statusBarScanText,
  statusBarUpdateSuffix,
} from "../../scanState";
import type { AnalysisState } from "../../types/report";
import {
  assertUpdateTextClean,
  EXPECTED_ERROR_ICON,
  EXPECTED_FULL_SCAN_LABEL,
  EXPECTED_STARTING_LABEL,
  EXPECTED_STATUS_BAR_FULL_SCAN,
  EXPECTED_STATUS_BAR_STARTING,
  EXPECTED_STATUS_BAR_UPDATING_BARE,
  EXPECTED_STATUS_BAR_UPDATING_ONE_FILE,
  EXPECTED_STATUS_BAR_UPDATING_THREE_FILES,
  EXPECTED_SYNC_SPIN_ICON,
  EXPECTED_UPDATING_ICON,
  EXPECTED_UPDATING_LABEL,
  EXPECTED_UPDATING_ONE_FILE_LABEL,
  EXPECTED_UPDATING_THREE_FILES_LABEL,
  ONE_CHANGED_FILE,
  THREE_CHANGED_FILES,
  ZERO_CHANGED_FILES,
} from "./scan-state.helpers";
import { extensionPath, webviewUiPath } from "./webview-source.helpers";

const FRAME_ZERO = 0;
const FRAME_FIVE = 5;
const ERROR_MESSAGE = "watcher crashed";
const EXPECTED_STOPPED_LABEL = `Stopped: ${ERROR_MESSAGE}`;
const SAMPLE_STATUS_BASE = "dedup · 2 findings · #1=Alpha.cs · embed=off";
const TIMESTAMP_MS = 1_700_000_000_000;
const SCAN_STATE_FILENAME = "scanState.ts";
const TEST_DIR_NAME = "test";
const TYPESCRIPT_EXTENSIONS = new Set([".ts", ".tsx"]);

const SINGLE_OWNER_PHRASES: readonly string[] = [
  "Scanning workspace",
  "Analysing changes",
  "Updating results",
  "warming up",
  "(analysing…)",
];

function collectProductionFiles(dir: string, skipDirName?: string): string[] {
  const files: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (entry.name === skipDirName) continue;
      files.push(...collectProductionFiles(path.join(dir, entry.name), skipDirName));
    } else if (TYPESCRIPT_EXTENSIONS.has(path.extname(entry.name))) {
      files.push(path.join(dir, entry.name));
    }
  }
  return files;
}

suite("scanStatePresentation ([VSIX-SCAN-STATE-ACCEPTANCE])", () => {
  test("pins exact labels and icon ids for starting, fullScan, failed, and ready", () => {
    assert.deepEqual(scanStatePresentation({ kind: "starting" }, FRAME_ZERO), {
      label: EXPECTED_STARTING_LABEL,
      iconId: EXPECTED_SYNC_SPIN_ICON,
      kind: "busy",
    });
    assert.deepEqual(scanStatePresentation({ kind: "fullScan" }, FRAME_FIVE), {
      label: EXPECTED_FULL_SCAN_LABEL,
      iconId: EXPECTED_SYNC_SPIN_ICON,
      kind: "busy",
    });
    assert.deepEqual(scanStatePresentation({ kind: "failed", message: ERROR_MESSAGE }, FRAME_ZERO), {
      label: EXPECTED_STOPPED_LABEL,
      iconId: EXPECTED_ERROR_ICON,
      kind: "error",
    });
    assert.equal(scanStatePresentation({ kind: "ready" }, FRAME_ZERO), null);
  });

  test("renders updating distinctly from fullScan, with singular/plural/null counts and no banned words", () => {
    const fullScan = scanStatePresentation({ kind: "fullScan" }, FRAME_ZERO);
    const bare = scanStatePresentation({ kind: "updating", changedFiles: null }, FRAME_FIVE);
    const zero = scanStatePresentation({ kind: "updating", changedFiles: ZERO_CHANGED_FILES }, FRAME_ZERO);
    const single = scanStatePresentation({ kind: "updating", changedFiles: ONE_CHANGED_FILE }, FRAME_ZERO);
    const plural = scanStatePresentation({ kind: "updating", changedFiles: THREE_CHANGED_FILES }, FRAME_FIVE);

    assert.deepEqual(bare, { label: EXPECTED_UPDATING_LABEL, iconId: EXPECTED_UPDATING_ICON, kind: "busy" });
    assert.deepEqual(zero, { label: EXPECTED_UPDATING_LABEL, iconId: EXPECTED_UPDATING_ICON, kind: "busy" });
    assert.deepEqual(single, { label: EXPECTED_UPDATING_ONE_FILE_LABEL, iconId: EXPECTED_UPDATING_ICON, kind: "busy" });
    assert.deepEqual(plural, { label: EXPECTED_UPDATING_THREE_FILES_LABEL, iconId: EXPECTED_UPDATING_ICON, kind: "busy" });
    assert.notEqual(fullScan?.iconId, plural?.iconId, "fullScan and updating must carry distinct icons");

    for (const item of [bare, zero, single, plural]) {
      assert.ok(item);
      assertUpdateTextClean(item.label);
    }
  });

  test("exports exact status-bar fragments and keeps findings during updates", () => {
    assert.equal(STATUS_BAR_FULL_SCAN, EXPECTED_STATUS_BAR_FULL_SCAN);
    assert.equal(statusBarUpdateSuffix(null), EXPECTED_STATUS_BAR_UPDATING_BARE);
    assert.equal(statusBarUpdateSuffix(ZERO_CHANGED_FILES), EXPECTED_STATUS_BAR_UPDATING_BARE);
    assert.equal(statusBarUpdateSuffix(ONE_CHANGED_FILE), EXPECTED_STATUS_BAR_UPDATING_ONE_FILE);
    assert.equal(statusBarUpdateSuffix(THREE_CHANGED_FILES), EXPECTED_STATUS_BAR_UPDATING_THREE_FILES);

    assert.equal(statusBarScanText({ kind: "starting" }, null), EXPECTED_STATUS_BAR_STARTING);
    assert.equal(statusBarScanText({ kind: "fullScan" }, SAMPLE_STATUS_BASE), EXPECTED_STATUS_BAR_FULL_SCAN);

    const updatedThree = statusBarScanText(
      { kind: "updating", changedFiles: THREE_CHANGED_FILES },
      SAMPLE_STATUS_BASE,
    );
    const updatedBare = statusBarScanText({ kind: "updating", changedFiles: null }, SAMPLE_STATUS_BASE);
    assert.equal(updatedThree, `${SAMPLE_STATUS_BASE}${EXPECTED_STATUS_BAR_UPDATING_THREE_FILES}`);
    assert.equal(updatedBare, `${SAMPLE_STATUS_BASE}${EXPECTED_STATUS_BAR_UPDATING_BARE}`);
    assertUpdateTextClean(updatedThree);
    assertUpdateTextClean(updatedBare);
  });

  test("maps wire AnalysisState (including JSON null changed_files) onto LifecyclePhase", () => {
    const fullScanWire: AnalysisState = {
      state: "running",
      started_at_ms: TIMESTAMP_MS,
      pass: "full_scan",
      changed_files: undefined,
    };
    const updateCountWire: AnalysisState = {
      state: "running",
      started_at_ms: TIMESTAMP_MS,
      pass: "update",
      changed_files: THREE_CHANGED_FILES,
    };
    const updateNullWire = {
      state: "running",
      started_at_ms: TIMESTAMP_MS,
      pass: "update",
      changed_files: null,
    } as unknown as AnalysisState;

    assert.deepEqual(lifecycleFromAnalysisState(fullScanWire), { kind: "fullScan" });
    assert.deepEqual(lifecycleFromAnalysisState(updateCountWire), {
      kind: "updating",
      changedFiles: THREE_CHANGED_FILES,
    });
    assert.deepEqual(lifecycleFromAnalysisState(updateNullWire), {
      kind: "updating",
      changedFiles: null,
    });
    assert.deepEqual(lifecycleFromAnalysisState({ state: "idle" }), { kind: "ready" });
    assert.deepEqual(lifecycleFromAnalysisState({ state: "errored", message: ERROR_MESSAGE }), {
      kind: "failed",
      message: ERROR_MESSAGE,
    });
  });

  test("scanState.ts is the sole production file holding scan-state wording ([VSIX-SCAN-STATE])", () => {
    const extensionFiles = collectProductionFiles(extensionPath("src"), TEST_DIR_NAME).filter(
      (file) => path.basename(file) !== SCAN_STATE_FILENAME,
    );
    const webviewFiles = collectProductionFiles(webviewUiPath(""));
    const inspected = [...extensionFiles, ...webviewFiles];
    assert.ok(inspected.length > 0, "must inspect extension and webview production sources");

    for (const file of inspected) {
      const content = fs.readFileSync(file, "utf8");
      for (const phrase of SINGLE_OWNER_PHRASES) {
        assert.equal(
          content.includes(phrase),
          false,
          `${file} must not duplicate scan-state phrase "${phrase}"`,
        );
      }
    }
  });
});
