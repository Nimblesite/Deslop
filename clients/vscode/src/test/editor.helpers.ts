// What every editor-opening and clipboard command is held to: an editor is
// showing the file the command was asked for, with the occurrence selected,
// and a copy leaves its payload on the clipboard.
// Non-`.test.ts` so the Mocha glob does not load this as a suite.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";

/** Runs the copying `command`, then reads back what it left on the clipboard. */
export async function clipboardAfter(command: () => Promise<unknown> | Thenable<unknown>): Promise<string> {
  await command();
  return await vscode.env.clipboard.readText();
}

/** A plaintext document holding `content`, opened in the real host. */
export async function plaintextDocument(content: string): Promise<vscode.TextDocument> {
  return await vscode.workspace.openTextDocument({ content, language: "plaintext" });
}

/** The active editor, asserted present. */
export function activeEditor(why: string): vscode.TextEditor {
  const editor = vscode.window.activeTextEditor;
  assert.ok(editor, why);
  return editor;
}

/** The active editor shows `file` with `line` selected from `startColumn` to `endColumn`. */
export function expectActiveSelection(
  file: string,
  line: number,
  startColumn: number,
  endColumn: number,
  why: string,
): void {
  const editor = activeEditor(why);
  assert.equal(editor.document.uri.fsPath, file);
  assert.equal(editor.selection.start.line, line);
  assert.equal(editor.selection.start.character, startColumn);
  assert.equal(editor.selection.end.character, endColumn);
}
