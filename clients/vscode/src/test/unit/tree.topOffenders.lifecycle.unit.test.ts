import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import { StatusTicker, TopOffendersProvider } from "../../tree/providers";
import { ReportStore } from "../../reportStore";
import { assertRootCollapsible, cluster, countTreeRefreshes, labelText, report, storeWith, topOffenders, useClusterGrouping, withGroupBy } from "./tree.helpers";
import { delta } from "./report-store.helpers";
import { HIGHEST_CLUSTER_MASS, HIGH_CLUSTER_MASS, TIED_CLUSTER_MASS, MIXED_FILE_PATH, REPO_A_PATH, REPO_B_PATH, FIRST_CLUSTER_ID, SECOND_CLUSTER_ID, FIRST_FIXTURE_PATH, PAIR_COUNT, SECOND_GENERATION, CACHE_HIT_COUNT, EXPECTED_TREE_REFRESH_COUNT, MIN_VISIBLE_NODE_COUNT, LOW_CLUSTER_WEIGHT, DIRTY_OCCURRENCE_START_BYTE, DIRTY_FILE_PATH, reportOccurrence, withOccurrences } from "./tree.topOffenders.fixtures";
import {
  assertBusyRow,
  assertUpdateTextClean,
  EXPECTED_FULL_SCAN_LABEL,
  EXPECTED_STARTING_LABEL,
  EXPECTED_SYNC_SPIN_ICON,
  EXPECTED_UPDATING_ICON,
  EXPECTED_UPDATING_LABEL,
  EXPECTED_UPDATING_ONE_FILE_LABEL,
  EXPECTED_UPDATING_THREE_FILES_LABEL,
  INFO_CONTEXT,
  ONE_CHANGED_FILE,
  THREE_CHANGED_FILES,
  treeIconId,
} from "./scan-state.helpers";

const FULL_SCAN_PHASE = { kind: "fullScan" } as const;
const READY_PHASE = { kind: "ready" } as const;
const UPDATING_BARE_PHASE = { kind: "updating", changedFiles: null } as const;
const UPDATING_COUNTED_PHASE = { kind: "updating", changedFiles: THREE_CHANGED_FILES } as const;
const UPDATING_SINGLE_FILE_PHASE = { kind: "updating", changedFiles: ONE_CHANGED_FILE } as const;
const STARTING_ROW_COUNT = 1;
const TWO_CLUSTER_ROW_COUNT = 2;

suite("TopOffendersProvider lifecycle", () => {
  useClusterGrouping();

  test("renders a Starting… row with the spin icon before the first report arrives", () => {
    const store = new ReportStore();
    const provider = topOffenders(store);
    const nodes = provider.getChildren();
    assert.equal(nodes.length, STARTING_ROW_COUNT);
    assertBusyRow(nodes[0], EXPECTED_STARTING_LABEL, EXPECTED_SYNC_SPIN_ICON);
  });

  // [VSIX-SCAN-STATE] A full scan (no report yet) leads with the exact
  // `Scanning workspace…` spinner row and never claims the codebase clean.
  test("leads with the Scanning workspace… spinner row during a full scan with no report", () => {
    const store = new ReportStore();
    store.setLifecycle(FULL_SCAN_PHASE);
    store.setSnapshot(report([]), 0);
    const provider = topOffenders(store);
    const [only] = provider.getChildren();
    assert.ok(only, "a progress row must render during a full scan");
    assertBusyRow(only, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);
    assert.doesNotMatch(
      labelText(only),
      /No duplication/,
      "must not declare the codebase clean until the server reports idle",
    );
  });

  test("declares 'No duplication detected' only once the server reports idle (ready) with no clusters", () => {
    const store = storeWith(report([]));
    store.setLifecycle(READY_PHASE);
    const provider = topOffenders(store);
    const nodes = provider.getChildren();
    const [only] = nodes;
    assert.equal(nodes.length, STARTING_ROW_COUNT);
    assert.ok(only);
    assert.equal(only.contextValue, INFO_CONTEXT);
    assert.match(labelText(only), /No duplication detected/);
  });

  // [VSIX-SCAN-STATE-ACCEPTANCE] [VSIX-SCAN-STATE-UPDATING] An update leads
  // with the exact `Updating results…` row, keeps every cluster row, and the
  // two busy rows carry different iconPath.id values.
  test("leads with the Updating results… row during an update and keeps every cluster row", () => {
    const store = storeWith(report([cluster(FIRST_CLUSTER_ID, HIGHEST_CLUSTER_MASS, REPO_A_PATH), cluster(SECOND_CLUSTER_ID, HIGH_CLUSTER_MASS, REPO_B_PATH)]));
    const provider = topOffenders(store);
    store.setLifecycle(FULL_SCAN_PHASE);
    const [fullScanRow] = provider.getChildren();
    assert.ok(fullScanRow, "full scan row must exist");
    assertBusyRow(fullScanRow, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);

    store.setLifecycle(UPDATING_BARE_PHASE);
    const nodes = provider.getChildren();
    const [updateRow] = nodes;
    assert.equal(nodes.length, TWO_CLUSTER_ROW_COUNT + STARTING_ROW_COUNT, "update row plus both cluster rows");
    assert.ok(updateRow, "update row must lead the list");
    assertBusyRow(updateRow, EXPECTED_UPDATING_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(updateRow));
    const labels = nodes.map(labelText);
    assert.ok(labels.some((l) => /A\.cs/.test(l)), "existing clusters stay visible during the update");
    assert.ok(labels.some((l) => /B\.cs/.test(l)), "the second cluster stays visible during the update");
    assert.notEqual(
      treeIconId(fullScanRow),
      treeIconId(updateRow),
      "fullScan (sync~spin) and updating (arrow-circle-up) must carry different iconPath.id values",
    );
  });

  test("an update names the changed-file count exactly, with a singular for one file", () => {
    const store = storeWith(report([cluster(FIRST_CLUSTER_ID, HIGHEST_CLUSTER_MASS, REPO_A_PATH)]));
    const provider = topOffenders(store);
    store.setLifecycle(UPDATING_COUNTED_PHASE);
    const nodes = provider.getChildren();
    const [countedRow] = nodes;
    assert.equal(nodes.length, TWO_CLUSTER_ROW_COUNT, "update row plus the cluster row");
    assert.ok(countedRow, "counted update row must lead");
    assertBusyRow(countedRow, EXPECTED_UPDATING_THREE_FILES_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(countedRow));

    store.setLifecycle(UPDATING_SINGLE_FILE_PHASE);
    const singleNodes = provider.getChildren();
    const [singleRow, clusterRow] = singleNodes;
    assert.equal(singleNodes.length, TWO_CLUSTER_ROW_COUNT);
    assert.ok(singleRow && clusterRow, "update row and existing cluster row must both render");
    assertBusyRow(singleRow, EXPECTED_UPDATING_ONE_FILE_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(singleRow));
    assert.match(labelText(clusterRow), /A\.cs/, "the cluster row stays beneath the update row");
  });

  test("animation ticker runs only for starting and fullScan, never for updating ([VSIX-SCAN-STATE-UPDATING])", () => {
    class CountingTicker extends StatusTicker {
      active = 0;
      override acquire(): vscode.Disposable {
        this.active += 1;
        const inner = super.acquire();
        return {
          dispose: () => {
            this.active -= 1;
            inner.dispose();
          },
        };
      }
    }
    const store = new ReportStore();
    const ticker = new CountingTicker();
    const provider = new TopOffendersProvider(store, ticker);
    try {
      assert.equal(ticker.active, 1, "starting acquires the ticker");
      store.setLifecycle(FULL_SCAN_PHASE);
      assert.equal(ticker.active, 1, "fullScan keeps the ticker running");
      store.setLifecycle(UPDATING_BARE_PHASE);
      assert.equal(ticker.active, 0, "updating releases the ticker because its icon is static");
      store.setLifecycle(READY_PHASE);
      assert.equal(ticker.active, 0, "ready keeps the ticker stopped");
    } finally {
      provider.dispose();
      ticker.dispose();
    }
  });

  test("setting flip refreshes the tree", () => {
    // [VSIX-TOP-OFFENDERS-GROUPING] The provider exposes a refresh()
    // hook the activation bridge calls when the setting changes.
    const store = storeWith(report([cluster("c", HIGHEST_CLUSTER_MASS, MIXED_FILE_PATH)]));
    const provider = topOffenders(store);
    const fires = countTreeRefreshes(provider);
    try {
      provider.refresh();
      assert.ok(fires.count() >= 1, "refresh must fire the tree-data change emitter");
    } finally {
      fires.dispose();
    }
  });

  test("getTreeItem returns the node verbatim", () => {
    const store = storeWith(report([cluster("a", LOW_CLUSTER_WEIGHT, FIRST_FIXTURE_PATH)]));
    const provider = topOffenders(store);
    const [root] = provider.getChildren();
    assert.ok(root, "root node must exist");
    assert.strictEqual(provider.getTreeItem(root), root);
  });

  test("reacts to LSP-fed store snapshots and deltas", () => {
    const store = new ReportStore();
    store.setLifecycle(READY_PHASE);
    const ticker = new StatusTicker();
    const provider = new TopOffendersProvider(store, ticker);
    const treeRefreshes = countTreeRefreshes(provider);

    try {
      store.setSnapshot(report([cluster("stale", 1, "/stale.cs")]), 1);
      assert.equal(treeRefreshes.count(), 1, "snapshot must refresh the tree");
      assert.match(
        String(provider.getChildren()[0]?.description ?? ""),
        /\brank\s+#1\b.*\b\d+ copies\b/,
        "description must show rank then copy count after snapshot",
      );

      store.applyDelta(delta({
        from_generation: 1,
        to_generation: SECOND_GENERATION,
        clusters_added: [cluster("fresh", TIED_CLUSTER_MASS, "/fresh.cs")],
        clusters_removed: ["stale"],
        cache_stats: { hits: CACHE_HIT_COUNT, misses: 0 },
        tool_version: "v2",
      }));

      assert.equal(treeRefreshes.count(), EXPECTED_TREE_REFRESH_COUNT, "delta must refresh the tree");
      assert.match(
        String(provider.getChildren()[0]?.description ?? ""),
        /\brank\s+#1\b.*\b\d+ copies\b/,
        "description must show rank then copy count after delta",
      );
    } finally {
      treeRefreshes.dispose();
      provider.dispose();
      ticker.dispose();
    }
  });

  test("does not surface removed-cluster progress or historical counts (#128)", () => {
    const store = storeWith(
      report([
        cluster("fixed", HIGHEST_CLUSTER_MASS, "/repo/Fixed.cs"),
        cluster("next", 95, "/repo/Next.cs"),
        cluster("still", HIGH_CLUSTER_MASS, "/repo/Still.cs"),
      ]),
      1,
    );
    const provider = topOffenders(store);

    store.applyDelta(delta({
      from_generation: 1,
      to_generation: SECOND_GENERATION,
      clusters_removed: ["fixed"],
      cache_stats: { hits: CACHE_HIT_COUNT, misses: 0 },
      tool_version: "v2",
    }));

    const nodes = provider.getChildren();
    const labels = nodes.map(labelText);
    const joined = labels.join("\n");

    assert.equal(nodes.length, PAIR_COUNT, "top offenders must only show current report clusters");
    assert.match(labels[0] ?? "", /Next\.cs/, "highest remaining offender must be first");
    assert.ok(labels.some((label) => /Next\.cs/.test(label)), "next offender must remain visible");
    assert.ok(labels.some((label) => /Still\.cs/.test(label)), "remaining offender must remain visible");
    assert.doesNotMatch(joined, /no longer reported/i, "removed-cluster history is not product state");
    assert.doesNotMatch(joined, /\bremaining\b/i, "top offenders must not show historical counters");
    assert.doesNotMatch(joined, /generation\s+\d+/i, "top offenders must not expose generation summaries");
    assert.doesNotMatch(joined, /Fixed\.cs/, "removed cluster must leave the offender list");
  });

  test("dirty file edits prune stale offsets from top offenders immediately (#78)", () => {
    const dirtyOnly = withOccurrences(
      cluster("dirty-only", 100, DIRTY_FILE_PATH),
      [reportOccurrence(DIRTY_FILE_PATH, DIRTY_OCCURRENCE_START_BYTE, 20)],
    );
    const mixedSingleton = withOccurrences(
      cluster("mixed-singleton", 95, DIRTY_FILE_PATH),
      [
        reportOccurrence(DIRTY_FILE_PATH, 30, 40),
        reportOccurrence("/repo/Clean.cs", 50, 60),
      ],
    );
    const mixedPeers = withOccurrences(
      cluster("mixed-peers", 90, DIRTY_FILE_PATH),
      [
        reportOccurrence(DIRTY_FILE_PATH, 70, 80),
        reportOccurrence("/repo/CleanA.cs", 90, 100),
        reportOccurrence("/repo/CleanB.cs", 110, 120),
      ],
    );
    const clean = withOccurrences(
      cluster("clean", 80, "/repo/Other.cs"),
      [
        reportOccurrence("/repo/OtherA.cs", 130, 140),
        reportOccurrence("/repo/OtherB.cs", 150, 160),
      ],
    );
    const store = storeWith(report([dirtyOnly, mixedSingleton, mixedPeers, clean]), 9);
    const ticker = new StatusTicker();
    const provider = new TopOffendersProvider(store, ticker);
    const treeRefreshes = countTreeRefreshes(provider);

    try {
      const before = provider.getChildren();
      assert.equal(before.length, 4, "fixture starts with four top-offender rows");
      assert.match(before.map(labelText).join("\n"), /Dirty\.cs/, "fixture must expose dirty offsets");

      store.markFileDirty(DIRTY_FILE_PATH);

      const after = provider.getChildren();
      const labels = after.map(labelText);
      const mixedNode = after.find((node) => labelText(node).includes("CleanA.cs"));

      assert.equal(treeRefreshes.count(), 1, "dirty pruning must refresh the tree once");
      assert.equal(after.length, PAIR_COUNT, "dirty-only and singleton clusters must disappear from top offenders");
      assert.doesNotMatch(labels.join("\n"), /Dirty\.cs/, "stale dirty-file offsets must be hidden");
      assert.doesNotMatch(labels.join("\n"), /Clean\.cs/, "one-copy mixed cluster must be hidden");
      assert.ok(mixedNode, "mixed cluster must remain via its clean peer occurrences");
      // Inverted deliberately. This row used to read `rank #1` because the
      // tree numbered its own array, so hiding two stale rows promoted the
      // third cluster to "the repository's worst" — a figure the engine
      
      // [PRINCIPLES-ONE-CALCULATION]); the dirty projection hides rows, it
      // does not re-rank the repository.
      assert.match(
        String(mixedNode.description ?? ""),
        /\brank\s+#3\b/,
        "the survivor keeps the global rank the engine gave it — pruning never renumbers",
      );
      assert.equal(provider.getChildren(mixedNode).length, PAIR_COUNT, "only clean peer occurrences remain expandable");
    } finally {
      treeRefreshes.dispose();
      provider.dispose();
      ticker.dispose();
    }
  });

  test("surfaces a failed lifecycle as an error status row", () => {
    const store = new ReportStore();
    store.setLifecycle({ kind: "failed", message: "crash" });
    const provider = topOffenders(store);
    const nodes = provider.getChildren();
    const errorNode = nodes.find(
      (n) => typeof n.contextValue === "string" && n.contextValue === "deslop.status.error",
    );
    assert.ok(errorNode, "top offenders must show a failed-lifecycle banner");
    assert.match(labelText(errorNode), /Stopped: crash/);
  });

  test("retains existing clusters during an update — stale > blank ([VSIX-REACTIVITY-TREE])", async () => {
    const store = storeWith(
      report([
        cluster(FIRST_CLUSTER_ID, HIGHEST_CLUSTER_MASS, REPO_A_PATH),
        cluster(SECOND_CLUSTER_ID, HIGH_CLUSTER_MASS, REPO_B_PATH),
      ]),
    );
    store.setLifecycle(UPDATING_COUNTED_PHASE);
    await withGroupBy("cluster", () => {
      const provider = topOffenders(store);
      const nodes = provider.getChildren();
      assert.ok(nodes.length >= MIN_VISIBLE_NODE_COUNT + STARTING_ROW_COUNT, "update row plus both cluster rows must remain visible");
      assertBusyRow(nodes[0], EXPECTED_UPDATING_THREE_FILES_LABEL, EXPECTED_UPDATING_ICON);
      const labels = nodes.map(labelText);
      assert.ok(labels.some((l) => /A\.cs/i.test(l) || /c1/i.test(l)), "A.cs cluster must stay visible");
      assert.ok(labels.some((l) => /B\.cs/i.test(l) || /c2/i.test(l)), "B.cs cluster must stay visible");
    });
  });

  // [VSIX-TOP-OFFENDERS-TOOLBAR] Expand All / Collapse All rewrite the collapsible
  // state the provider returns and release on the next data change.
  test("Expand All / Collapse All set the collapsible state the provider returns; released on data change", () => {
    const store = storeWith(
      report([cluster("a", HIGHEST_CLUSTER_MASS, REPO_A_PATH), cluster("b", HIGH_CLUSTER_MASS, REPO_B_PATH)]),
      1,
    );
    const provider = topOffenders(store);
    const fires = countTreeRefreshes(provider);
    try {
      assertRootCollapsible(provider, vscode.TreeItemCollapsibleState.Collapsed, "clusters default to collapsed");

      provider.setBulkExpansion("expand");
      assert.ok(fires.count() >= 1, "Expand All refreshes the tree");
      assertRootCollapsible(provider, vscode.TreeItemCollapsibleState.Expanded, "Expand All forces every expandable row open");

      provider.setBulkExpansion("collapse");
      assertRootCollapsible(provider, vscode.TreeItemCollapsibleState.Collapsed, "Collapse All forces every expandable row closed");

      provider.setBulkExpansion("expand");
      store.setSnapshot(
        report([cluster("a", HIGHEST_CLUSTER_MASS, REPO_A_PATH), cluster("b", HIGH_CLUSTER_MASS, REPO_B_PATH)]),
        SECOND_GENERATION,
      );
      assertRootCollapsible(
        provider,
        vscode.TreeItemCollapsibleState.Collapsed,
        "a fresh report releases the bulk override back to the natural collapsed state",
      );
    } finally {
      fires.dispose();
    }
  });
});
