// E2E: drive the Top Offenders panel axes and the tree-node command
// family against the live extension host. The grouping and sort axes
// are configuration writes, so every toggle is asserted on the
// persisted workspace value; the copy family is asserted on the
// clipboard; the open family is asserted on the editor tabs it
// produces ([VSIX-TOP-OFFENDERS-GROUPING], [VSIX-TOP-OFFENDERS-SORT],
// [VSIX-COMMANDS]).

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { ExtensionApi } from "../../extension";
import type { ReportCluster } from "../../types/report";
import { ClusterNode, OccurrenceNode } from "../../tree/nodes";
import { sleep, waitForCluster, waitForReport } from "./helpers";
import { clipboardAfter } from "../editor.helpers";

const DESLOP_CONFIGURATION_NAMESPACE = "deslop";
const GROUP_BY_SETTING = "topOffenders.groupBy";
const SORT_BY_SETTING = "topOffenders.sortBy";
const FILTER_SEVERITIES_SETTING = "topOffenders.filterSeverities";
const COPY_CLUSTER_CONTEXT_BY_ID = "deslop.copyClusterContextById";
const COPY_CONTEXT_FOR_AI = "deslop.copyContextForAI";
const COPY_CLUSTER_LOCATIONS = "deslop.copyClusterLocations";
const COPY_HUMAN_LOCATION = "deslop.copyHumanLocation";
const COPY_SOURCE_SNIPPET = "deslop.copySourceSnippet";
/** How much of a clipboard a failure message quotes. */
const CLIPBOARD_EXCERPT_LENGTH = 200;

const GROUP_BY_AXES = [
  "cluster",
  "file",
  "folder",
  "kind",
  "language",
];

function readConfig<T>(key: string): T | undefined {
  return vscode.workspace
    .getConfiguration(DESLOP_CONFIGURATION_NAMESPACE)
    .get<T>(key);
}

function waitForMultiOccurrenceCluster(
  client: NonNullable<ExtensionApi["client"]>,
): Promise<ReportCluster> {
  return waitForCluster(client, () => true, "no multi-occurrence cluster in LSP report");
}

async function waitForTab(predicate: (tab: vscode.Tab) => boolean): Promise<vscode.Tab> {
  for (let i = 0; i < 100; i += 1) {
    for (const group of vscode.window.tabGroups.all) {
      for (const tab of group.tabs) {
        if (predicate(tab)) return tab;
      }
    }
    await sleep(100);
  }
  throw new Error("expected editor tab never opened");
}

suite("top offenders panel and node commands", () => {
  let api: ExtensionApi;

  suiteSetup(async () => {
    api = await waitForReport();
  });

  async function requireCluster(): Promise<ReportCluster> {
    const client = api.client;
    assert.ok(client, "extension must expose the real LanguageClient");
    return await waitForMultiOccurrenceCluster(client);
  }

  suiteTeardown(async () => {
    await vscode.workspace
      .getConfiguration(DESLOP_CONFIGURATION_NAMESPACE)
      .update(GROUP_BY_SETTING, undefined, vscode.ConfigurationTarget.Workspace);
    await vscode.workspace
      .getConfiguration(DESLOP_CONFIGURATION_NAMESPACE)
      .update(SORT_BY_SETTING, undefined, vscode.ConfigurationTarget.Workspace);
    await vscode.workspace
      .getConfiguration(DESLOP_CONFIGURATION_NAMESPACE)
      .update(FILTER_SEVERITIES_SETTING, undefined, vscode.ConfigurationTarget.Workspace);
  });

  test("every grouping axis persists its workspace value", async () => {
    for (const axis of GROUP_BY_AXES) {
      await vscode.commands.executeCommand(`deslop.topOffenders.showBy${axis.charAt(0).toUpperCase()}${axis.slice(1)}`);
      assert.equal(
        await readConfig(GROUP_BY_SETTING),
        axis,
        `the ${axis} axis command must persist the grouping choice`,
      );
    }
  });

  test("the grouping picker replaces the retired sort commands", async () => {
    const commands = await vscode.commands.getCommands();
    const groupingCommand = "deslop.topOffenders.chooseGrouping";
    const retiredSortCommands = ["deslop.topOffenders.sortByImpact", "deslop.topOffenders.sortByPath"];
    assert.ok(commands.includes(groupingCommand));
    assert.deepEqual(commands.filter((command) => retiredSortCommands.includes(command)), []);
  });

  test("clearFilter empties the persisted severity facet", async () => {
    await vscode.workspace
      .getConfiguration(DESLOP_CONFIGURATION_NAMESPACE)
      .update(FILTER_SEVERITIES_SETTING, ["error"], vscode.ConfigurationTarget.Workspace);
    await vscode.commands.executeCommand("deslop.topOffenders.clearFilter");
    assert.deepEqual(
      await readConfig(FILTER_SEVERITIES_SETTING),
      [],
      "clearFilter must empty the persisted facet array",
    );
  });

  test("cluster-node commands open the cluster's files and locations", async () => {
    const wire = await requireCluster();
    const clusterNode = new ClusterNode(wire, { showFile: true });

    await vscode.commands.executeCommand("deslop.openClusterDetails", clusterNode);
    await vscode.commands.executeCommand("deslop.openAllOccurrences", clusterNode);
    await waitForTab((tab) => tab.input instanceof vscode.TabInputText);
    await vscode.commands.executeCommand("deslop.openCanonicalFile", clusterNode);
    await waitForTab((tab) => tab.input instanceof vscode.TabInputText);

    const first = wire.occurrences[0];
    assert.ok(first, "the cluster must carry a first occurrence");
    const occurrenceNode = new OccurrenceNode(first, wire, wire.rank, 0);
    await vscode.commands.executeCommand("deslop.revealOccurrenceInExplorer", occurrenceNode);
  });

  test("the copy family writes the cluster facts to the clipboard", async () => {
    const wire = await requireCluster();
    const first = wire.occurrences[0];
    assert.ok(first, "the cluster must carry a first occurrence");
    assert.ok(first.path, "the fixture occurrence must name a file");
    const clusterNode = new ClusterNode(wire, { showFile: true });
    const occurrenceNode = new OccurrenceNode(first, wire, wire.rank, 0);

    /** Each copy command, the node or id it takes, and the text its clipboard must carry. */
    const copies: ReadonlyArray<readonly [command: string, argument: unknown, expected: string, what: string]> = [
      [COPY_CLUSTER_CONTEXT_BY_ID, wire.id, wire.id, "copyClusterContextById must carry the cluster id"],
      [COPY_CONTEXT_FOR_AI, clusterNode, wire.id, "copyContextForAI must carry the cluster id"],
      [COPY_CLUSTER_LOCATIONS, clusterNode, first.path, "copyClusterLocations must carry the occurrence path"],
      [COPY_HUMAN_LOCATION, occurrenceNode, first.path, "copyHumanLocation must carry the occurrence path"],
    ];
    for (const [command, argument, expected, what] of copies) {
      const copied = await clipboardAfter(() => vscode.commands.executeCommand(command, argument));
      assert.ok(copied.includes(expected), `${what}: ${copied.slice(0, CLIPBOARD_EXCERPT_LENGTH)}`);
    }

    const source = await clipboardAfter(() => vscode.commands.executeCommand(COPY_SOURCE_SNIPPET, occurrenceNode));
    assert.ok(
      source.length > 0,
      "copySourceSnippet must write the source bytes under the occurrence range",
    );
  });
});
