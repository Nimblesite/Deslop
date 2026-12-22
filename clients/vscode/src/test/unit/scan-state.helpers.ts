// Shared scan-state test assertions and expected spec constants
// ([VSIX-SCAN-STATE], [VSIX-SCAN-STATE-UPDATING], [VSIX-SCAN-STATE-ACCEPTANCE]).
// Non-`.test.ts` so Mocha does not load this as a suite.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { ReportStore } from "../../reportStore";
import type { LifecyclePhase, ScanStatePresentation } from "../../scanState";
import type { AnalysisState } from "../../types/report";

export const EXPECTED_STARTING_LABEL = "Starting…";
export const EXPECTED_FULL_SCAN_LABEL = "Scanning workspace…";
export const EXPECTED_UPDATING_LABEL = "Updating results…";
export const EXPECTED_UPDATING_ONE_FILE_LABEL = "Updating results · 1 file changed…";
export const EXPECTED_UPDATING_THREE_FILES_LABEL = "Updating results · 3 files changed…";

export const EXPECTED_WAITING_LABEL = "Waiting for results…";

export const EXPECTED_SYNC_SPIN_ICON = "sync~spin";
export const EXPECTED_UPDATING_ICON = "arrow-circle-up";
export const EXPECTED_ERROR_ICON = "error";

export const EXPECTED_STATUS_BAR_STARTING = "$(sync~spin) dedup starting…";
export const EXPECTED_STATUS_BAR_FULL_SCAN = "$(sync~spin) dedup scanning workspace…";
export const EXPECTED_STATUS_BAR_UPDATING_BARE = " · $(arrow-circle-up) updating";
export const EXPECTED_STATUS_BAR_UPDATING_ONE_FILE = " · $(arrow-circle-up) updating 1 file";
export const EXPECTED_STATUS_BAR_UPDATING_THREE_FILES = " · $(arrow-circle-up) updating 3 files";

export const ONE_CHANGED_FILE = 1;
export const THREE_CHANGED_FILES = 3;
export const ZERO_CHANGED_FILES = 0;

export const FULL_SCAN_PHASE: LifecyclePhase = { kind: "fullScan" };
export const READY_PHASE: LifecyclePhase = { kind: "ready" };
export const UPDATING_BARE_PHASE: LifecyclePhase = { kind: "updating", changedFiles: null };
export const UPDATING_SINGLE_FILE_PHASE: LifecyclePhase = { kind: "updating", changedFiles: ONE_CHANGED_FILE };
export const UPDATING_COUNTED_PHASE: LifecyclePhase = { kind: "updating", changedFiles: THREE_CHANGED_FILES };

export const BUSY_CONTEXT = "deslop.status.busy";
export const INFO_CONTEXT = "deslop.status.info";

export const FORBIDDEN_UPDATE_WORDS: readonly string[] = [
  "scanning",
  "workspace",
  "analysing",
  "warming up",
];

const BRAILLE_SPINNER_PATTERN = /[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]/;

/** Returns the codicon id on a TreeItem's ThemeIcon, or empty string when absent. */
export function treeIconId(item: vscode.TreeItem): string {
  return item.iconPath instanceof vscode.ThemeIcon ? item.iconPath.id : "";
}

/** [VSIX-SCAN-STATE-UPDATING] An update label or status-bar string never implies a scan or spins. */
export function assertUpdateTextClean(text: string): void {
  const lowered = text.toLowerCase();
  for (const word of FORBIDDEN_UPDATE_WORDS) {
    assert.equal(
      lowered.includes(word),
      false,
      `update text must never contain "${word}", got: ${text}`,
    );
  }
  assert.doesNotMatch(
    text,
    BRAILLE_SPINNER_PATTERN,
    `update text must never carry a spinner glyph, got: ${text}`,
  );
  assert.equal(
    text.includes(EXPECTED_SYNC_SPIN_ICON),
    false,
    `update text must never reference ${EXPECTED_SYNC_SPIN_ICON}, got: ${text}`,
  );
}

/** Asserts that a tree status row carries the exact label, icon id, and busy context. */
export function assertBusyRow(
  row: vscode.TreeItem | undefined,
  expectedLabel: string,
  expectedIcon: string,
): void {
  assert.ok(row, `expected status row "${expectedLabel}"`);
  assert.equal(row.contextValue, BUSY_CONTEXT, `row "${expectedLabel}" must carry busy context`);
  const actualLabel = typeof row.label === "string" ? row.label : row.label?.label ?? "";
  assert.equal(actualLabel, expectedLabel, "status row label must match [VSIX-SCAN-STATE]");
  assert.equal(treeIconId(row), expectedIcon, "status row icon id must match [VSIX-SCAN-STATE]");
}

/** Asserts a busy ScanStatePresentation matches label/icon and obeys update copy rules. */
export function assertBusyPresentation(
  presentation: ScanStatePresentation | null | undefined,
  expectedLabel: string,
  expectedIcon: string,
  message?: string,
): ScanStatePresentation {
  const description = message ?? `expected presentation "${expectedLabel}"`;
  assert.ok(presentation, description);
  assert.deepEqual(
    presentation,
    { label: expectedLabel, iconId: expectedIcon, kind: "busy" },
    description,
  );
  if (expectedIcon === EXPECTED_UPDATING_ICON) assertUpdateTextClean(presentation.label);
  return presentation;
}

/** Sets `phase` on `store`, reads `provider.getChildren()`, and asserts the leading busy row. */
export function assertLeadingScanRow<T extends vscode.TreeItem>(
  store: ReportStore,
  provider: { getChildren(): T[] },
  phase: LifecyclePhase,
  expectedLabel: string,
  expectedIcon: string,
  expectedTotalRows?: number,
): { readonly row: T; readonly nodes: T[] } {
  store.setLifecycle(phase);
  const nodes = provider.getChildren();
  const [row] = nodes;
  if (expectedTotalRows !== undefined) {
    assert.equal(nodes.length, expectedTotalRows, `expected ${expectedTotalRows} rows for "${expectedLabel}"`);
  }
  assert.ok(row, `expected leading row "${expectedLabel}"`);
  assertBusyRow(row, expectedLabel, expectedIcon);
  if (expectedIcon === EXPECTED_UPDATING_ICON) {
    const label = typeof row.label === "string" ? row.label : row.label?.label ?? "";
    assertUpdateTextClean(label);
  }
  return { row, nodes };
}

/**
 * [VSIX-SCAN-STATE] Asserts that a panel whose server is idle but whose
 * report has not landed shows one waiting row, never a verdict.
 */
export function assertWaitsForResults(
  store: ReportStore,
  provider: { getChildren(): vscode.TreeItem[] },
): void {
  store.setLifecycle(READY_PHASE);
  const rows = provider.getChildren();
  assert.deepEqual(rows.map((row) => row.label), [EXPECTED_WAITING_LABEL]);
  assert.deepEqual(rows.map((row) => row.contextValue), [INFO_CONTEXT]);
}

/** Builds a tagged `running` AnalysisState wire payload for notification tests. */
export function runningAnalysisState(
  startedAtMs: number,
  pass: "full_scan" | "update",
  changedFiles?: number,
): AnalysisState {
  return { state: "running", started_at_ms: startedAtMs, pass, changed_files: changedFiles };
}
