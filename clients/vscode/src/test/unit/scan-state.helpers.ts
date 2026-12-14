// Shared scan-state test assertions and expected spec constants
// ([VSIX-SCAN-STATE], [VSIX-SCAN-STATE-UPDATING], [VSIX-SCAN-STATE-ACCEPTANCE]).
// Non-`.test.ts` so Mocha does not load this as a suite.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";

export const EXPECTED_STARTING_LABEL = "Starting…";
export const EXPECTED_FULL_SCAN_LABEL = "Scanning workspace…";
export const EXPECTED_UPDATING_LABEL = "Updating results…";
export const EXPECTED_UPDATING_ONE_FILE_LABEL = "Updating results · 1 file changed…";
export const EXPECTED_UPDATING_THREE_FILES_LABEL = "Updating results · 3 files changed…";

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

export const BUSY_CONTEXT = "deslop.status.busy";
export const ERROR_CONTEXT = "deslop.status.error";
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
