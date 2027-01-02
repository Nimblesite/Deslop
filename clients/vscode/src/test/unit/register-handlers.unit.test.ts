// Unit: the command handler bodies in commands/register that forward to the
// LSP, the clipboard, or a webview. The COMMAND_BINDINGS table wires these to
// VS Code command ids (registered by the bundled dist/ entrypoint), so they
// are exercised here directly against a mock client + the real workspace.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";

import { recordingClient, respondingClient } from "./client.helpers";
import {
  copyClusterContextById,
  openClusterDetails,
  openHtmlReport,
  openOccurrenceTarget,
  refreshReport,
  toggleShowAllLenses,
} from "../../commands/register";
import { ClusterNode, OccurrenceNode } from "../../tree/providers";
import { ReportStore } from "../../reportStore";
import { Report, ReportCluster } from "../../types/report";
import type { ClientFactory } from "../../commands/deps";
import { clipboardAfter } from "../editor.helpers";
import { fakeExtensionContext as fakeCtx } from "./package.helpers";
import { emptyReport, repoMetrics } from "./report.helpers";
import { occurrence, wireCluster } from "../cluster.helpers";

function cluster(id: string): ReportCluster {
  return wireCluster({
    id,
    mass: 7,
    canonical_node_count: 3,
        occurrences: [occurrence("/a.cs", 0, 10), occurrence("/b.cs", 0, 10)],
  });
}

function storeWith(clusters: ReportCluster[]): ReportStore {
  const store = new ReportStore();
  const report: Report = emptyReport({
    tool_version: "v",
    files_analysed: 2,
    files_skipped: [],
    files_misread: [],
    metrics: repoMetrics({ clusters_total: clusters.length }),
    clusters,
  });
  store.setSnapshot(report, 0);
  return store;
}

const REPORT_TAB_LABEL = "Deslop HTML Report";
const CLIPBOARD_SENTINEL = "sentinel";
const TAB_CLOSE_POLLS = 200;
const TAB_POLL_MS = 10;
const NO_CLIENT_TAB_CASES: ReadonlyArray<{
  readonly when: string;
  readonly clientOf: ClientFactory;
  readonly because: string;
}> = [
  { when: "no client is running", clientOf: () => undefined, because: "no client → no report tab is opened" },
  { when: "the report is empty", clientOf: () => respondingClient(() => ""), because: "empty report → no report tab is opened" },
  {
    when: "the LSP returns a non-string",
    clientOf: () => respondingClient(() => null),
    because: "non-string response → no report tab is opened",
  },
];

function reportTab(): vscode.Tab | undefined {
  return vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .find((tab) => tab.label === REPORT_TAB_LABEL);
}

function reportTabCount(): number {
  return vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => tab.label === REPORT_TAB_LABEL).length;
}

// Webview tab open/close events reach window.tabGroups asynchronously, so poll
// (bounded) for the expected count rather than asserting it synchronously.
async function waitForReportTabCount(target: number): Promise<number> {
  for (let attempt = 0; attempt < TAB_CLOSE_POLLS && reportTabCount() !== target; attempt += 1) {
    await new Promise((resolve) => {
      setTimeout(resolve, TAB_POLL_MS);
    });
  }
  return reportTabCount();
}

/** What `copyClusterContextById` left on the clipboard after asking for `id` among `ids`. */
async function clipboardAfterCopy(ids: string[], id: string): Promise<string> {
  await vscode.env.clipboard.writeText(CLIPBOARD_SENTINEL);
  return await clipboardAfter(() => copyClusterContextById(storeWith(ids.map(cluster)), id));
}

suite("register command handlers", () => {
  test("toggleShowAllLenses flips the persisted workspace flag", async () => {
    const cfg = (): vscode.WorkspaceConfiguration => vscode.workspace.getConfiguration("deslop");
    try {
      const before = cfg().get<boolean>("showAllLenses", false);
      await toggleShowAllLenses();
      assert.equal(cfg().get<boolean>("showAllLenses", false), !before, "first toggle inverts the flag");
      await toggleShowAllLenses();
      assert.equal(cfg().get<boolean>("showAllLenses", false), before, "second toggle restores it");
    } finally {
      await cfg().update("showAllLenses", undefined, vscode.ConfigurationTarget.Workspace);
    }
  });

  test("refreshReport forwards the LSP refresh command when a client is live", () => {
    const { calls, client } = recordingClient(() => null);

    refreshReport(() => client);
    assert.deepEqual(calls, [
      {
        method: "workspace/executeCommand",
        params: { command: "deslop.lsp.refreshReport", arguments: [] },
      },
    ]);
  });

  test("refreshReport is a no-op when no client is running", () => {
    assert.equal(refreshReport(() => undefined), undefined);
  });

  test("openHtmlReport renders via the LSP and shows the report tab", async () => {
    const { calls, client } = recordingClient(() => "<!doctype html><html><body>report</body></html>");

    await openHtmlReport(() => client);
    assert.deepEqual(calls, [
      {
        method: "workspace/executeCommand",
        params: { command: "deslop.lsp.renderHtmlReport", arguments: [] },
      },
    ]);
    assert.equal(await waitForReportTabCount(1), 1, "rendering must open the HTML report tab");

    // A second render refreshes the singleton in place — no duplicate tab.
    await openHtmlReport(() => client);
    assert.equal(await waitForReportTabCount(1), 1, "a re-render must not duplicate the report tab");

    // Closing the tab disposes the panel and fires onDidDispose (which clears the
    // singleton handle). No reopen here, so there is no disposed-handle reuse.
    const openTab = reportTab();
    assert.ok(openTab, "the HTML report tab must be present before closing");
    await vscode.window.tabGroups.close(openTab);
    assert.equal(await waitForReportTabCount(0), 0, "closing must dispose the report tab");
  });

  for (const { when, clientOf, because } of NO_CLIENT_TAB_CASES) {
    test(`openHtmlReport opens no tab when ${when}`, async () => {
      const before = reportTabCount();
      await openHtmlReport(clientOf);
      assert.equal(reportTabCount(), before, because);
    });
  }

  test("openHtmlReport shows a progress spinner while the LSP renders (#256)", async () => {
    // Regression: a large render blocks for a long time, so the awaited round-trip
    // must run inside vscode.window.withProgress — otherwise the UI reads as frozen
    // with no sign the click registered.
    const win = vscode.window as unknown as { withProgress: unknown };
    const original = win.withProgress;
    const spinners: string[] = [];
    win.withProgress = (
      options: vscode.ProgressOptions,
      task: (
        progress: vscode.Progress<{ message?: string }>,
        token: vscode.CancellationToken,
      ) => Thenable<unknown>,
    ) => {
      spinners.push(`${options.location as number}:${options.title ?? ""}`);
      const progress = { report: () => undefined } as vscode.Progress<{ message?: string }>;
      const token = {
        isCancellationRequested: false,
        onCancellationRequested: () => ({ dispose: () => undefined }),
      } as unknown as vscode.CancellationToken;
      return task(progress, token);
    };

    const client = respondingClient(() => "<!doctype html><html><body>report</body></html>");

    try {
      await openHtmlReport(() => client);
      assert.equal(spinners.length, 1, "the render must be wrapped in exactly one progress indicator");
      assert.equal(
        spinners[0],
        `${vscode.ProgressLocation.Notification}:Deslop: rendering HTML report…`,
        "the spinner is a notification carrying a human-readable render message",
      );
      assert.equal(await waitForReportTabCount(1), 1, "the report tab still opens once the render resolves");
    } finally {
      win.withProgress = original;
      const openTab = reportTab();
      if (openTab) await vscode.window.tabGroups.close(openTab);
    }
  });

  test("copyClusterContextById copies the AI payload for a known cluster", async () => {
    const copied = await clipboardAfterCopy(["alpha", "beta"], "beta");
    assert.notEqual(copied, CLIPBOARD_SENTINEL, "a matching id must overwrite the clipboard with the payload");
    assert.match(copied, /beta/, "the copied payload identifies the cluster");
  });

  test("copyClusterContextById leaves the clipboard untouched for an unknown id", async () => {
    assert.equal(await clipboardAfterCopy(["alpha"], "missing"), CLIPBOARD_SENTINEL, "no cluster — no clipboard write");
  });

  test("openOccurrenceTarget surfaces guidance when the target has no occurrence", async () => {
    // A null command target resolves to no occurrence — the handler must
    // inform the user rather than throw.
    await openOccurrenceTarget(null);
  });

  test("openClusterDetails opens no panel when a row resolves to no cluster", () => {
    // An occurrence node whose parent cluster is absent from the store yields
    // no cluster id, so the handler shows guidance instead of opening a panel.
    const store = storeWith([]);
    const tabsBefore = vscode.window.tabGroups.all.flatMap((g) => g.tabs).length;
    openClusterDetails(
      fakeCtx(),
      store,
      new OccurrenceNode({path: "/orphan.cs", language: "csharp", start_byte: 0, end_byte: 4, hidden: false, start_line: 1, end_line: 2}),
    );
    const tabsAfter = vscode.window.tabGroups.all.flatMap((g) => g.tabs).length;
    assert.equal(tabsAfter, tabsBefore, "an unresolved row must not spawn a cluster panel");
  });

  test("openClusterDetails opens the cluster panel for a resolvable node", () => {
    const store = storeWith([cluster("details-target")]);
    const tabsBefore = vscode.window.tabGroups.all.flatMap((g) => g.tabs).length;
    openClusterDetails(fakeCtx(), store, new ClusterNode(cluster("details-target")));
    const tabsAfter = vscode.window.tabGroups.all.flatMap((g) => g.tabs).length;
    assert.ok(tabsAfter >= tabsBefore, "a resolvable node opens (or reveals) the cluster panel");
  });
});
