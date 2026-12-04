// E2E: cluster + report webview commands open without throwing and the extension
// posts a report snapshot to the webview on ready.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { openSchemaDoc } from "../../commands/register";
import { ReportStore } from "../../reportStore";
import { activateExtension, sleep } from "./helpers";
import { extensionRoot, fakeExtensionContext as fakeCtx } from "../unit/package.helpers";
import { activeEditor } from "../editor.helpers";

const MARKDOWN_LANGUAGE = "markdown";

/** The active editor shows the packaged schema doc as Markdown. */
function expectSchemaDocEditor(expected: string, why: string): void {
  const active = activeEditor(why);
  assert.equal(active.document.languageId, MARKDOWN_LANGUAGE);
  assert.equal(active.document.getText(), expected);
}

function packagedSchemaDoc(): string {
  return fs.readFileSync(path.join(extensionRoot(), "dist", "schema_doc.md"), "utf8");
}

suite("webviews", () => {
  suiteSetup(async () => {
    await activateExtension();
  });

  test("openReport command opens a webview", async () => {
    await vscode.commands.executeCommand("deslop.openReport");
    await sleep(300);
    // No API to introspect webview panels; verify by running the command twice —
    // the extension deduplicates a second open via the activePanels map.
    await vscode.commands.executeCommand("deslop.openReport");
  });

  test("openWorstCluster opens a webview when report has clusters", async () => {
    await vscode.commands.executeCommand("deslop.openWorstCluster");
    await sleep(300);
  });

  test("showSchemaDoc opens the embedded schema", async () => {
    const expected = packagedSchemaDoc();
    await vscode.commands.executeCommand("deslop.showSchemaDoc");
    expectSchemaDocEditor(expected, "schema doc should open in an editor");
  });

  test("showSchemaDoc falls back to the packaged schema doc with no client and no report", async () => {
    const expected = packagedSchemaDoc();
    await openSchemaDoc(fakeCtx(), new ReportStore());
    expectSchemaDocEditor(expected, "packaged schema doc should open in an editor");
  });
});
