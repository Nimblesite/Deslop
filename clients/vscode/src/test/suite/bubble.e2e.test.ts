// [VSIX-LIVE-BUBBLE] / [VSIX-HOVER-PROVIDER] Real VS Code surfaces against
// the bundled LSP, including the classic and compact hover presentations.

import * as assert from "node:assert/strict";
import * as path from "node:path";
import * as vscode from "vscode";
import {
  openFixture, openVisibleCloneFixture, waitFor, waitForCluster, waitForClusterHolding, activateExtension, deleteRange,
} from "./helpers";

const SHIPPING_FILE = "Shipping.cs";
const ALPHA_FILE = "Alpha.cs";
const ALPHA_EDIT_LINE = 2;
const ALPHA_INSERTED_LINE = "    var extra = 42;\n";
const SHIPPING_KIND_TITLE = "Nearly identical code";
const SHIPPING_FIRST_LINE = 8;
const SHIPPING_SECOND_LINE = 20;
const SHIPPING_COPY_COUNT = 2;
const HOVER_PROVIDER_COMMAND = "vscode.executeHoverProvider";
const HOVER_REPORT_TIMEOUT_MS = 15_000;
const INSIDE_OCCURRENCE_BYTE = 1;
const BUBBLE_PRESENTATION_SETTING = "liveBubble.presentation";
const DETAIL_CUE_LABEL = "ⓘ Details";
const EDIT_LINE = 10;
const EDIT_COLUMN = 4;
const INSERTED_SPACE = " ";
const HINT_PROVIDER_COMMAND = "vscode.executeInlayHintProvider";
const LIVE_BUBBLE_TIMEOUT_MS = 15_000;

async function deslopHover(uri: vscode.Uri, cursor: vscode.Position, slug: string): Promise<vscode.MarkdownString> {
  const hovers = await vscode.commands.executeCommand<vscode.Hover[]>(HOVER_PROVIDER_COMMAND, uri, cursor);
  const card = hovers?.flatMap((hover) => hover.contents)
    .find((content) => content instanceof vscode.MarkdownString && content.value.includes(slug));
  assert.ok(card instanceof vscode.MarkdownString, "hovering over the clone opens Deslop's card");
  return card;
}

interface BinaryExport {
  readonly source?: string;
  readonly path?: string;
}

interface ExtensionExports {
  readonly resolvedLsp?: BinaryExport;
  readonly resolvedMcp?: BinaryExport;
}

suite("live bubble (real LSP)", () => {
  test("editing a real duplicate shows a hoverable classic bubble", async () => {
    const api = await activateExtension();
    const { editor, cluster: originalCluster } = await openVisibleCloneFixture(api, SHIPPING_FILE, HOVER_REPORT_TIMEOUT_MS);
    const editAt = new vscode.Position(EDIT_LINE, EDIT_COLUMN);
    const queryRange = editor.document.lineAt(EDIT_LINE).range;
    await editor.edit((builder) => builder.insert(editAt, INSERTED_SPACE));
    try {
      // [LIVE-OPEN-BUFFERS] [VSIX-STATE-DIRTY] Wait for changed source offsets,
      // proving this report describes the unsaved buffer rather than disk.
      const refreshedCluster = await waitFor(() => api.reportStore?.current.report?.clusters.find((item) =>
        item.id === originalCluster.id && item.occurrences.some((occurrence, index) =>
          occurrence.end_byte > (originalCluster.occurrences[index]?.end_byte ?? occurrence.end_byte)),
      ), HOVER_REPORT_TIMEOUT_MS);
      assert.ok(editor.document.isDirty, "the editor source remains unsaved after analysis");
      // [LIVE-OPEN-BUFFERS] [VSIX-STATE-DIRTY] The report that carries the
      // unsaved offsets also acknowledges this buffer version, so the
      // visible projection shows the cluster again and the bubble may paint.
      assert.equal(
        api.reportStore?.isFileDirty(editor.document.uri.fsPath),
        false,
        "the refreshed report acknowledges the unsaved buffer it analysed",
      );
      assert.equal(refreshedCluster.kind, originalCluster.kind, "whitespace preserves the clone bucket");
      assert.equal(refreshedCluster.occurrence_count, SHIPPING_COPY_COUNT, "the unsaved report retains both copies");
      assert.deepEqual(
        api.reportStore?.current.visibleReport?.clusters.find((item) => item.id === refreshedCluster.id),
        refreshedCluster,
        "fresh unsaved clones must remain visible with the engine's membership, counts, mass and rank",
      );
      const hint = await waitFor(async () => {
        const hints = await vscode.commands.executeCommand<vscode.InlayHint[]>(
          HINT_PROVIDER_COMMAND, editor.document.uri, queryRange,
        );
        return hints?.find((item) => item.label === DETAIL_CUE_LABEL);
      }, LIVE_BUBBLE_TIMEOUT_MS);
      assert.equal(hint.label, DETAIL_CUE_LABEL, "the in-editor detail cue is visible after the edit");
      assert.ok(hint.tooltip instanceof vscode.MarkdownString, "hovering the cue opens the shared card");
      assert.match(hint.tooltip.value, /Mass: /, "the live hover shows duplicated mass");
      assert.match(hint.tooltip.value, /command:deslop\.openCluster/, "the live hover opens the cluster");
    } finally {
      await deleteRange(editor, EDIT_LINE, EDIT_COLUMN, EDIT_LINE, EDIT_COLUMN + INSERTED_SPACE.length);
      await editor.document.save();
    }
  });

  test("hovering over a real clone shows the 0.32.0-style detail card", async () => {
    const api = await activateExtension();
    const { editor, cluster } = await openVisibleCloneFixture(api, SHIPPING_FILE, HOVER_REPORT_TIMEOUT_MS);
    const occurrence = cluster.occurrences.find((item) => path.basename(item.path) === SHIPPING_FILE);
    assert.ok(occurrence, "the real report must locate a Shipping clone");
    assert.equal(cluster.occurrence_count, SHIPPING_COPY_COUNT, "the engine reports both copies");
    const cursor = editor.document.positionAt(occurrence.start_byte + INSIDE_OCCURRENCE_BYTE);
    const card = await deslopHover(editor.document.uri, cursor, cluster.id.slice(0, 7));
    assert.match(card.value, new RegExp(SHIPPING_KIND_TITLE), "the card states the clone kind");
    assert.match(card.value, /× 2/, "the card states the copy count");
    assert.match(card.value, /Mass: /, "the card explains the duplicated mass");
    assert.ok(card.value.includes(`${SHIPPING_FILE}:${SHIPPING_FIRST_LINE}`), "the card locates the first method");
    assert.ok(card.value.includes(`${SHIPPING_FILE}:${SHIPPING_SECOND_LINE}`), "the card locates the second method");
    assert.match(card.value, /command:deslop\.compareWithCanonical/, "the chosen copy can be compared");
    assert.match(card.value, /command:deslop\.openCluster/, "the complete cluster can be opened");
    const config = vscode.workspace.getConfiguration("deslop");
    await config.update(BUBBLE_PRESENTATION_SETTING, "compact", vscode.ConfigurationTarget.Workspace);
    try {
      const compact = await deslopHover(editor.document.uri, cursor, cluster.id.slice(0, 7));
      assert.match(compact.value, /× 2/, "Compact retains the copy count");
      assert.match(compact.value, /Canonical: `.*Shipping\.cs`/, "Compact retains the canonical path");
      assert.match(compact.value, /command:deslop\.openCluster/, "Compact retains the cluster action");
      assert.doesNotMatch(compact.value, /Nearly identical code|Mass:|Occurrences:|Compare/, "Compact matches the brief 0.36.0 card");
    } finally {
      await config.update(BUBBLE_PRESENTATION_SETTING, undefined, vscode.ConfigurationTarget.Workspace);
    }
  });

  test("extension spawns bundled Deslop binaries", async () => {
    const ext = vscode.extensions.getExtension<ExtensionExports>("nimblesite.deslop-live");
    assert.ok(ext, "extension must be installed");
    const api = await ext.activate();
    assert.ok(ext.isActive, "extension must be active against the real LSP");
    assert.equal(api.resolvedLsp?.source, "bundled");
    assert.equal(api.resolvedMcp?.source, "bundled");
    assert.match(api.resolvedLsp?.path ?? "", /[/\\]bin[/\\][^/\\]+[/\\]deslop-lsp(?:\.exe)?$/);
    assert.match(api.resolvedMcp?.path ?? "", /[/\\]bin[/\\][^/\\]+[/\\]deslop-mcp(?:\.exe)?$/);
  });

  test("editing a duplicated range triggers re-analysis", async () => {
    const api = await activateExtension();
    assert.ok(api.client, "extension must expose the real LanguageClient");
    const holdsAlpha = (occurrence: { path: string }): boolean => path.basename(occurrence.path) === ALPHA_FILE;
    const before = await waitForClusterHolding(api.client, ALPHA_FILE);
    const endBefore = before.occurrences.find(holdsAlpha)?.end_byte;
    assert.ok(endBefore !== undefined, "the report locates the copy in Alpha.cs before the edit");
    const editor = await openFixture(ALPHA_FILE);
    await editor.edit((builder) => builder.insert(new vscode.Position(ALPHA_EDIT_LINE, 0), ALPHA_INSERTED_LINE));
    try {
      // [LIVE-OPEN-BUFFERS] The copy ends later only once the engine has
      // analysed the unsaved line, so this is the re-analysis itself.
      const edited = await waitForCluster(
        api.client,
        (candidate) => candidate.occurrences.some((occurrence) => holdsAlpha(occurrence) && occurrence.end_byte > endBefore),
        "the report never moved the Alpha.cs copy after the edit",
      );
      assert.equal(
        edited.occurrences.find(holdsAlpha)?.end_byte,
        endBefore + ALPHA_INSERTED_LINE.length,
        "the copy grew by exactly the inserted line",
      );
    } finally {
      // Leave the fixture as the next suite expects to find it: the edit
      // undone, saved, and the report back on the unedited copy.
      await deleteRange(editor, ALPHA_EDIT_LINE, 0, ALPHA_EDIT_LINE + 1, 0);
      await editor.document.save();
      await waitForCluster(
        api.client,
        (candidate) => candidate.occurrences.some((occurrence) => holdsAlpha(occurrence) && occurrence.end_byte === endBefore),
        "the report never returned to the unedited Alpha.cs copy",
      );
    }
    const commands = await vscode.commands.getCommands(true);
    assert.ok(commands.includes("deslop.bubble.dismiss"));
    assert.ok(commands.includes("deslop.bubble.dismissCluster"));
  });

  test("escape dismisses the bubble", async () => {
    await vscode.commands.executeCommand("deslop.bubble.dismiss");
  });
});
