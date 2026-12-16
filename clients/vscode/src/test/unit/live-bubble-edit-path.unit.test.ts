// Unit: LiveBubble onEdit path — buffer edits reaching probe dispatch,
// probe-rejection recovery, and the config kill-switch. Split from
// live-bubble.unit.test.ts to honour the 500-line file rule; assertions
// unchanged.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";
import { LiveBubble, REPORT_FOR_RANGE_METHOD } from "../../bubble/live";
import {
  capturingEditor,
  openLiveDocument,
  probeCluster as cluster,
  renderFullConfidenceBubble,
  FIXTURE_KIND_TITLE,
} from "./bubble.helpers";
import { reportWithClusters } from "./report.helpers";
import { rejectingClient } from "./client.helpers";

const EDIT_LINE = 0;
const EDIT_COLUMN = 3;
// The probe is debounced 250ms; 500ms lets the probe and its render land.
const PROBE_SETTLE_MS = 500;
// Short of the debounce, so a short-circuited edit has had no chance to probe.
const SHORT_CIRCUIT_SETTLE_MS = 350;

/** Types `text` after the fixture's three characters and waits `settleMs` for the probe. */
async function editAndSettle(editor: vscode.TextEditor, text: string, settleMs: number): Promise<void> {
  await editor.edit((builder) => builder.insert(new vscode.Position(EDIT_LINE, EDIT_COLUMN), text));
  await new Promise<void>((resolve) => {
    setTimeout(resolve, settleMs);
  });
}

async function openConfiguredLiveDocument(content: string, enabled: boolean) {
  const opened = await openLiveDocument(content);
  const cfg = vscode.workspace.getConfiguration("deslop");
  await cfg.update("liveBubble.enabled", enabled, vscode.ConfigurationTarget.Workspace);
  return { ...opened, cfg };
}

suite("LiveBubble onEdit path", () => {
  test("buffer edit path reaches probe and the LSP request is dispatched with byte offsets", async () => {
    // Exercises onEdit → debounced probe → client.sendRequest → render.
    // Covers utf8ByteOffset and the AbortController timeout branch.
    const { editor, store } = await openConfiguredLiveDocument("abc\n", true);
    const requests: { method: string; params: unknown }[] = [];
    const fakeClient = {
      sendRequest: (method: string, params: unknown) => {
        requests.push({ method, params });
        return Promise.resolve([cluster("c-probe", 10, 0.95)]);
      },
    } as unknown as LanguageClient;
    const bubble = new LiveBubble(store, () => fakeClient);
    try {
      await editAndSettle(editor, "d", PROBE_SETTLE_MS);
      const duplicateProbe = requests.find((r) => r.method === REPORT_FOR_RANGE_METHOD);
      assert.ok(
        duplicateProbe,
        `probe must dispatch ${REPORT_FOR_RANGE_METHOD}, got ${JSON.stringify(requests)}`,
      );
      const params = duplicateProbe.params as {
        path: string;
        start_byte: number;
        end_byte: number;
      };
      assert.equal(typeof params.path, "string");
      assert.equal(typeof params.start_byte, "number");
      assert.equal(typeof params.end_byte, "number");
      assert.ok(params.end_byte > params.start_byte, "end byte must be past start byte");
    } finally {
      bubble.dispose();
    }
  });

  test("probe rejection clears the bubble without propagating the error", async () => {
    const { editor, store } = await openLiveDocument("xyz\n");
    const fakeClient = rejectingClient("probe boom");
    const bubble = new LiveBubble(store, () => fakeClient);
    const capture = capturingEditor();
    // [VSIX-LIVE-BUBBLE] Only reported clusters render, so seed the report
    // with both clusters the test renders.
    store.setSnapshot(
      reportWithClusters([cluster("c-seed", 10), cluster("c-after", 10)]),
      0,
    );
    try {
      // Seed an active bubble so we can observe the rejection → clearBubble path
      // exercise the `active.editor` branch of clearBubble.
      renderFullConfidenceBubble(capture, bubble, 0, "c-seed");

      await editAndSettle(editor, "d", PROBE_SETTLE_MS);

      // A rejected probe must not poison the surface: the next successful
      // render still paints, at unchanged confidence.
      const visible = renderFullConfidenceBubble(capture, bubble, 6, "c-after");
      assert.match(
        visible,
        new RegExp(FIXTURE_KIND_TITLE),
        "the recovered bubble keeps its clone kind verdict",
      );
    } finally {
      bubble.dispose();
    }
  });

  test("live bubble disabled via config short-circuits onEdit before probe", async () => {
    const { editor, store, cfg } = await openConfiguredLiveDocument("pqr\n", false);
    const calls: number[] = [];
    const fakeClient = {
      sendRequest: () => {
        calls.push(1);
        return Promise.resolve([]);
      },
    } as unknown as LanguageClient;
    const bubble = new LiveBubble(store, () => fakeClient);
    try {
      await editAndSettle(editor, "s", SHORT_CIRCUIT_SETTLE_MS);
      assert.equal(calls.length, 0, "disabled bubble must not dispatch LSP requests");
    } finally {
      await cfg.update("liveBubble.enabled", true, vscode.ConfigurationTarget.Workspace);
      bubble.dispose();
    }
  });
});
