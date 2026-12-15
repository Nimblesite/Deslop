// Unit: call the exported command implementations directly with a seeded
// store + active editor so the full branch coverage lands without colliding
// with the real extension's command registrations.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import * as fs from "node:fs";
import { tempFile, withTempFiles } from "./temp-file.helpers";
import { activeEditor } from "../editor.helpers";
import { assertCompareUnloadableDiagnostic } from "./comparison.helpers";
import type { LanguageClient } from "vscode-languageclient/node";
import {
  openWorstCluster,
  openOccurrence,
  jumpToNextOccurrence,
  openSchemaDoc,
  openCpuReport,
  renderCpuReport,
} from "../../commands/register";
import { comparePairEndpoints } from "../../commands/compare";
import { buildCompareUri } from "../../compare/provider";
import { ReportStore } from "../../reportStore";
import { storeWith } from "./report-store.helpers";
import { activateExtension } from "../suite/helpers";
import { fakeExtensionContext as fakeCtx } from "./package.helpers";
import {
  FILE_A_NAME,
  FILE_B_NAME,
  FILE_C_NAME,
  NO_CLIENT,
  SHORT_OCCURRENCE_END_BYTE,
  TEST_TEN,
  TEST_THREE,
  TEST_TWENTY,
  TEST_TWO,
  UTF8_ENCODING,
  closeAllDiffs,
  cluster,
  clusterWithRanges,
  commandsEventuallyInclude,
  diffTabLabel,
  fixtureOccurrence,
  openCompareDiff,
  packagedSchemaDocPath,
  report,
  storeForCluster,
} from "./command-impls.helpers";

const CYCLE_OCCURRENCE_END_BYTE = 16;
const NO_ENGINE_DIFF_TITLE = `${FILE_A_NAME} vs ${FILE_B_NAME}`;
const CYCLE_CLUSTER_ID = "c-cycle";
const REFRESH_REPORT_COMMAND = "deslop.refreshReport";
const OPEN_CLUSTER_COMMAND = "deslop.openCluster";
const MARKDOWN_LANGUAGE = "markdown";
const TWO_CHARACTER_OFFSET = TEST_TWO;
const THIRD_OCCURRENCE_INDEX = TEST_TWO;
const REPORT_GET_CALL_COUNT = TEST_TWO;
const CPU_WORK_MILLISECONDS = TEST_THREE;

suite("register command implementations", () => {
  suiteSetup(async () => {
    await activateExtension();
  });

  test("openWorstCluster shows info when store is empty", () => {
    openWorstCluster(fakeCtx(), new ReportStore());
  });

  test("activation keeps VSIX commands separate from namespaced LSP commands", async () => {
    const commands = await commandsEventuallyInclude(
      REFRESH_REPORT_COMMAND,
      OPEN_CLUSTER_COMMAND,
      "deslop.lsp.refreshReport",
      "deslop.lsp.openCluster",
    );
    assert.equal(
      commands.filter((command) => command === REFRESH_REPORT_COMMAND).length,
      1,
    );
    assert.equal(
      commands.filter((command) => command === OPEN_CLUSTER_COMMAND).length,
      1,
    );
    assert.ok(commands.includes(REFRESH_REPORT_COMMAND));
    assert.ok(commands.includes(OPEN_CLUSTER_COMMAND));
    assert.ok(commands.includes("deslop.lsp.refreshReport"));
    assert.ok(commands.includes("deslop.lsp.openCluster"));
  });

  test("openWorstCluster opens a panel when the report has clusters", () => {
    const store = storeWith(report([cluster("c-top", ["/tmp/cdd-A.cs", "/tmp/cdd-B.cs"])]));
    openWorstCluster(fakeCtx(), store);
  });

  test("path-style deslop cluster URI resolves to a readonly document", async () => {
    // [VSIX-CLUSTER-DOCUMENT] Issue #24: links emitted as
    // deslop://cluster/<id> must resolve through the extension provider.
    const uri = vscode.Uri.parse("deslop://cluster/cluster-for-test");
    const doc = await vscode.workspace.openTextDocument(uri);
    const text = doc.getText();
    assert.equal(doc.uri.scheme, "deslop");
    assert.equal(doc.uri.authority, "cluster");
    assert.match(text, /cluster-for-test/);
    assert.match(text, /Deslop cluster/i);
  });

  test("openOccurrence opens the referenced file at the byte range", async () => {
    const { dir, file } = tempFile("cdd-occ-", "occ.txt");
    fs.writeFileSync(file, "hello\nworld\n", UTF8_ENCODING);
    await openOccurrence(
      fixtureOccurrence({
        path: file,
        start_byte: 0,
        end_byte: SHORT_OCCURRENCE_END_BYTE,
      }),
    );
    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("jumpToNextOccurrence navigates to the sibling when the cursor sits inside a cluster", async () => {
    const doc = await vscode.workspace.openTextDocument({
      content: "line-one\nline-two\n",
      language: "plaintext",
    });
    const editor = await vscode.window.showTextDocument(doc);
    editor.selection = new vscode.Selection(
      new vscode.Position(0, TWO_CHARACTER_OFFSET),
      new vscode.Position(0, TWO_CHARACTER_OFFSET),
    );
    const store = storeForCluster(cluster("c-1", [doc.uri.fsPath, "/tmp/cdd-sibling.cs"]));
    await jumpToNextOccurrence(store);
  });

  test("jumpToNextOccurrence uses code-lens cluster id and occurrence index deterministically", async () => {
    await withTempFiles("cdd-lens-jump-", [
      [FILE_A_NAME, "public class A { int x = 1; }\n"],
      [FILE_B_NAME, "public class B { int y = 2; }\n"],
      [FILE_C_NAME, "public class C { int z = 3; }\n"],
    ], async (file) => {
      const store = storeForCluster(clusterWithRanges(CYCLE_CLUSTER_ID, [
        { path: file(FILE_A_NAME), start_byte: 0, end_byte: CYCLE_OCCURRENCE_END_BYTE },
        { path: file(FILE_B_NAME), start_byte: 0, end_byte: CYCLE_OCCURRENCE_END_BYTE },
        { path: file(FILE_C_NAME), start_byte: 0, end_byte: CYCLE_OCCURRENCE_END_BYTE },
      ]));

      await jumpToNextOccurrence(store, CYCLE_CLUSTER_ID, 0);
      let editor = vscode.window.activeTextEditor;
      assert.equal(editor?.document.uri.fsPath, file(FILE_B_NAME));
      assert.match(editor?.document.getText() ?? "", /public class B/);
      assert.equal(editor?.selection.start.line, 0);
      assert.equal(editor?.selection.start.character, 0);
      assert.equal(editor?.selection.end.character, CYCLE_OCCURRENCE_END_BYTE);

      await jumpToNextOccurrence(store, CYCLE_CLUSTER_ID, THIRD_OCCURRENCE_INDEX);
      editor = vscode.window.activeTextEditor;
      assert.equal(editor?.document.uri.fsPath, file(FILE_A_NAME));
      assert.match(editor?.document.getText() ?? "", /public class A/);
      assert.equal(editor?.selection.end.character, CYCLE_OCCURRENCE_END_BYTE);
    });
  });

  test("jumpToNextOccurrence shows the info message when no cluster overlaps", async () => {
    const doc = await vscode.workspace.openTextDocument({
      content: "z",
      language: "plaintext",
    });
    await vscode.window.showTextDocument(doc);
    const store = storeForCluster(cluster("c", ["/other"]));
    await jumpToNextOccurrence(store);
  });

  test("jumpToNextOccurrence bails when there is no active editor", async () => {
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    const store = storeForCluster(cluster("c", ["/p"]));
    await jumpToNextOccurrence(store);
  });

  test("comparePairEndpoints opens a diff whose two sides are distinct resources with the matching occurrence bytes", async () => {
    // Left side: bytes 0..16 of A.cs == "public class A {"
    // Right side: bytes 0..16 of B.cs == "public class B {"
    // Distinct files, distinct content — exercises the cross-file diff path.
    await withTempFiles("cdd-cmp-", [
      [FILE_A_NAME, "public class A { int x = 1; }\n"],
      [FILE_B_NAME, "public class B { int y = 2; }\n"],
    ], async (file) => {
      // [VSIX-PAIR-COMPARE] Both endpoints are explicit; the host never
      // invents a canonical side.
      const { left, right } = await openCompareDiff(
        "compare diff must reference two distinct resources — the bug was pointing both sides at the same URI",
        { path: file(FILE_A_NAME), start_byte: 0, end_byte: CYCLE_OCCURRENCE_END_BYTE },
        { path: file(FILE_B_NAME), start_byte: 0, end_byte: CYCLE_OCCURRENCE_END_BYTE },
      );
      assert.equal(left.getText(), "public class A {");
      assert.equal(right.getText(), "public class B {");
      // [VSIX-PAIR-COMPARE] With no engine to ask, the title names the two
      // endpoints and claims nothing about them.
      assert.equal(diffTabLabel(), NO_ENGINE_DIFF_TITLE);

      await closeAllDiffs();
    });
  });

  test("comparePairEndpoints opens distinct diff sides for two occurrences that live inside the same file", async () => {
    const { dir, file } = tempFile("cdd-cmp-same-", "same.cs");
    // Two clone regions inside a single source file. This is the case the
    // user reported: the old implementation handed `vscode.diff` the same
    // file URI twice, so the diff editor rendered the whole file against
    // itself. The fix must ensure each side shows only the clone bytes.
    const source =
      "OCCURRENCE_A_____________________________\n" +
      "middle middle middle middle middle middle\n" +
      "OCCURRENCE_B_____________________________\n";
    fs.writeFileSync(file, source, "utf8");
    const firstLineEnd = source.indexOf("\n");
    const thirdLineStart = source.indexOf("OCCURRENCE_B");
    const thirdLineEnd = source.indexOf("\n", thirdLineStart);

    const { left, right } = await openCompareDiff(
      "same-file cluster must NOT produce a diff that points both sides at the file itself",
      { path: file, start_byte: 0, end_byte: firstLineEnd },
      { path: file, start_byte: thirdLineStart, end_byte: thirdLineEnd },
    );
    assert.notEqual(
      left.getText(),
      right.getText(),
      "same-file diff must show the two distinct occurrences, not the full file on both sides",
    );
    assert.ok(
      left.getText().startsWith("OCCURRENCE_A"),
      `left side should contain occurrence A bytes, got: ${JSON.stringify(left.getText())}`,
    );
    assert.ok(
      right.getText().startsWith("OCCURRENCE_B"),
      `right side should contain occurrence B bytes, got: ${JSON.stringify(right.getText())}`,
    );

    await closeAllDiffs();
    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("comparePairEndpoints is a no-op for missing, malformed, or identical endpoints", async () => {
    // [VSIX-PAIR-COMPARE] There is no canonical fallback: a missing,
    // malformed, or identical endpoint pair must never open a diff.
    await closeAllDiffs();
    await comparePairEndpoints(NO_CLIENT, undefined, undefined);
    await comparePairEndpoints(NO_CLIENT, { path: "a.ts", start_byte: 0, end_byte: 1 }, undefined);
    await comparePairEndpoints(NO_CLIENT, undefined, { path: "a.ts", start_byte: 0, end_byte: 1 });
    await comparePairEndpoints(NO_CLIENT, { path: "a.ts", start_byte: 0, end_byte: 1 }, "not-an-object");
    await comparePairEndpoints(NO_CLIENT, 
      { path: "a.ts", start_byte: 0, end_byte: 1 },
      { path: "a.ts", start_byte: 0, end_byte: 1 },
    );
    assert.equal(vscode.window.tabGroups.all.flatMap((group) => group.tabs).length, 0);
  });

  test("compare provider renders a friendly fallback for a stale occurrence file", async () => {
    const uri = buildCompareUri(
      fixtureOccurrence({
        path: "missing-deslop-compare-file.cs",
        start_byte: 0,
        end_byte: TEST_TWENTY,
      }),
      "a",
    );

    const doc = await vscode.workspace.openTextDocument(uri);
    assertCompareUnloadableDiagnostic(doc.getText(), "selected-pair");
  });

  test("openSchemaDoc prefers packaged docs over a stale snapshot", async () => {
    const expected = fs.readFileSync(packagedSchemaDocPath(), UTF8_ENCODING);
    const store = storeWith(report([]));
    await openSchemaDoc(fakeCtx(), store);
    const active = activeEditor("schema doc editor should be active");
    assert.equal(active.document.languageId, MARKDOWN_LANGUAGE);
    assert.equal(active.document.getText(), expected);
    assert.doesNotMatch(active.document.getText(), /# docs/);
  });

  test("openSchemaDoc reads the packaged fallback when schema_doc is absent", async () => {
    const expected = fs.readFileSync(packagedSchemaDocPath(), UTF8_ENCODING);
    await openSchemaDoc(fakeCtx(), new ReportStore());
    const active = activeEditor("packaged schema doc editor should be active");
    assert.equal(active.document.languageId, MARKDOWN_LANGUAGE);
    assert.equal(active.document.getText(), expected);
  });

  test("openCpuReport fetches the LSP CPU report and opens markdown", async () => {
    await openCpuReport(() => ({
      sendRequest: (method: string) => {
        assert.equal(method, "deslop/cpuReport");
        return Promise.resolve({
          current_phase: "idle",
          handler_counts: { "deslop/reportGet": REPORT_GET_CALL_COUNT, hover: 1 },
          in_flight: {
            pending_watcher_events: 0,
            pending_embed_requests: 0,
            in_progress_parse_batch: null,
          },
          last_100_phases: [
            {
              phase: "report_rendering",
              started_at_ms: TEST_TEN,
              duration_ms: CPU_WORK_MILLISECONDS,
              cpu_ms: CPU_WORK_MILLISECONDS,
              files_touched: ["src/Alpha.cs"],
            },
          ],
        });
      },
    }) as unknown as LanguageClient);
    const active = activeEditor("CPU report editor should be active");
    assert.equal(active.document.languageId, MARKDOWN_LANGUAGE);
    const text = active.document.getText();
    assert.match(text, /# Deslop CPU Report/);
    assert.match(text, /Current phase: idle/);
    assert.match(text, /`deslop\/reportGet` \| 2/);
    assert.match(text, /report_rendering/);
  });

  test("renderCpuReport keeps zero-valued in-flight fields visible", () => {
    const text = renderCpuReport({
      current_phase: "idle",
      handler_counts: {},
      in_flight: {
        pending_watcher_events: 0,
        pending_embed_requests: 0,
        in_progress_parse_batch: null,
      },
      last_100_phases: [],
    });
    assert.match(text, /Pending watcher events: 0/);
    assert.match(text, /Pending embedding requests: 0/);
    assert.match(text, /In-progress parse batch: 0/);
  });
});
