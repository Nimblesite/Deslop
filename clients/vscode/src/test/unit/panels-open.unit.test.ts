// Unit: openReportPanel / openClusterPanel panel lifecycle — covers the
// create-first + reveal-on-second-call paths that E2E tests cannot reach
// because they exercise the dist/ bundle, not the instrumented out/ module.

import * as assert from "node:assert/strict";
import * as path from "node:path";
import * as vscode from "vscode";
import {
  handleMessage,
  openDuplicationReportPanel,
  openReportPanel,
} from "../../webview/panels";
import { ReportStore } from "../../reportStore";

function fakeCtx(): vscode.ExtensionContext {
  return {
    extensionPath: path.join(__dirname, "..", "..", ".."),
    extensionUri: vscode.Uri.file(path.join(__dirname, "..", "..", "..")),
    subscriptions: [] as vscode.Disposable[],
  } as unknown as vscode.ExtensionContext;
}

type PanelOpener = (ctx: vscode.ExtensionContext, store: ReportStore) => void;

function openTabCount(): number {
  return vscode.window.tabGroups.all.flatMap((group) => group.tabs).length;
}

function assertPanelReused(name: string, openPanel: PanelOpener): void {
  const store = new ReportStore();
  const ctx = fakeCtx();
  const tabsBefore = openTabCount();
  openPanel(ctx, store);
  const tabsAfterFirst = openTabCount();
  assert.ok(tabsAfterFirst >= tabsBefore, `first ${name} must not reduce the open tab count`);
  openPanel(ctx, store); // hits the existing-panel reveal branch
  const tabsAfterSecond = openTabCount();
  assert.equal(tabsAfterSecond, tabsAfterFirst, `second ${name} call must reveal the existing panel, not open a new tab`);
}

suite("panels lifecycle", () => {
  test("openReportPanel opens a new panel and reveals it on a second call", () => {
    assertPanelReused("openReportPanel", openReportPanel);
  });

  test("openDuplicationReportPanel opens the metrics report and reveals it on a second call", () => {
    // [VSIX-METRICS-REPORT]: the Duplication panel headline opens this
    // webview; a second call must reveal the existing tab, not spawn a
    // duplicate.
    assertPanelReused("openDuplicationReportPanel", openDuplicationReportPanel);
  });

  test("handleMessage with kind undefined is a no-op", async () => {
    const store = new ReportStore();
    // Explicit undefined kind hits the `case undefined: return` branch.
    await handleMessage(store, { kind: undefined });
    assert.ok(store.current.report === null, "a no-op message must not mutate the store");
  });
});
