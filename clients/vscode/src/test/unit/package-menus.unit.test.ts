// Unit: package contribution checks for VS Code menus. Reads package.json
// through JSON.parse so structured contributions stay validated as data.

import * as assert from "node:assert/strict";

import { extensionPackage, type MenuContribution, type PackageContribution } from "./package.helpers";

function commandTitle(pkg: PackageContribution, command: string): string | undefined {
  return pkg.contributes.commands.find((item) => item.command === command)?.title;
}

function navigationOrder(group?: string): number {
  const match = /navigation@(\d+)/.exec(group ?? "");
  return match ? Number(match[1]) : Number.MAX_SAFE_INTEGER;
}

/** The Top Offenders view's title-bar menu items, in manifest order. */
function topOffendersTitleItems(): MenuContribution[] {
  return (extensionPackage().contributes.menus["view/title"] ?? []).filter((item) =>
    item.when?.includes(TOP_OFFENDERS_VIEW),
  );
}

// [VSIX-PAIR-COMPARE] Tree rows expose the canonical comparison directly.
const CANONICAL_COMPARE_COMMANDS = [
  "deslop.compareWithCanonical",
  "deslop.compareOccurrenceWithCanonical",
] as const;

const COMPARE_PAIR_COMMAND = "deslop.comparePair";
const CHOOSE_GROUPING_COMMAND = "deslop.topOffenders.chooseGrouping";
const TOP_OFFENDERS_VIEW = "view == deslop.topOffenders";
const GROUPING_SLOT = "navigation@1";
const EXPAND_ALL_COMMAND = "deslop.topOffenders.expandAll";
const COLLAPSE_ALL_COMMAND = "deslop.topOffenders.collapseAll";

/** Settings under this prefix fed the retired `[ranking]` policy. */
const RETIRED_RANKING_SETTING_PREFIX = "deslop.ranking.";

suite("package menu contributions", () => {
  test("one grouping picker replaces the sort and language toolbar controls", () => {
    // [VSIX-TOP-OFFENDERS-GROUPING] / [VSIX-TOP-OFFENDERS-SORT]
    const pkg = extensionPackage();
    const controls = pkg.contributes.menus["view/title"] ?? [];
    const grouping = controls.filter((item) => item.when === TOP_OFFENDERS_VIEW && item.group === GROUPING_SLOT);
    assert.deepEqual(grouping.map((item) => item.command), [CHOOSE_GROUPING_COMMAND]);
    const removed = ["deslop.topOffenders.sortByImpact", "deslop.topOffenders.sortByPath", "deslop.topOffenders.toggleSplitByLanguage"];
    assert.deepEqual(controls.filter((item) => removed.includes(item.command)), []);
  });
  test("extension id stays aligned with the released VSIX id", () => {
    const pkg = extensionPackage();
    assert.equal(pkg.publisher, "nimblesite");
    assert.equal(pkg.name, "deslop-live");
  });

  test("activationEvents includes onStartupFinished so analysis begins at VS Code startup", () => {
    const pkg = extensionPackage();
    assert.ok(
      pkg.activationEvents.includes("onStartupFinished"),
      `activationEvents must include "onStartupFinished" — analysis must not wait for panel open. Got: ${JSON.stringify(pkg.activationEvents)}`,
    );
  });

  test("occurrence context menu compares the selected occurrence with its canonical", () => {
    const pkg = extensionPackage();
    const contextItems = pkg.contributes.menus["view/item/context"];
    assert.ok(contextItems, "view/item/context menu must be contributed");
    const occurrenceItems = contextItems.filter(
      (item) => item.when === "viewItem == deslop.occurrence",
    );

    assert.ok(occurrenceItems.some((item) => item.command === CANONICAL_COMPARE_COMMANDS[1]));
    assert.ok(!occurrenceItems.some((item) => item.command === CANONICAL_COMPARE_COMMANDS[0]));
    assert.ok(!occurrenceItems.some((item) => item.command === "deslop.openOccurrence"));
  });

  test("canonical comparison is contributed alongside the explicit pair command", () => {
    const pkg = extensionPackage();

    for (const command of CANONICAL_COMPARE_COMMANDS) {
      assert.equal(commandTitle(pkg, command), "Compare With Canonical");
    }

    assert.equal(
      commandTitle(pkg, COMPARE_PAIR_COMMAND),
      "Deslop: Compare Selected Occurrences",
    );
    const palette = pkg.contributes.menus.commandPalette ?? [];
    assert.ok(
      palette.some((item) => item.command === COMPARE_PAIR_COMMAND && item.when === "false"),
      "the explicit pair command requires endpoints and stays out of the palette",
    );
    const contextItems = pkg.contributes.menus["view/item/context"];
    assert.ok(
      !contextItems?.some((item) => item.command === COMPARE_PAIR_COMMAND),
      "tree rows use the canonical comparison command",
    );
    assert.ok(contextItems?.some((item) =>
      item.command === CANONICAL_COMPARE_COMMANDS[0] && item.when === "viewItem == deslop.clusterComparable"));
    assert.ok(!contextItems?.some((item) =>
      CANONICAL_COMPARE_COMMANDS.some((command) => command === item.command) && item.when === "viewItem == deslop.occurrenceCanonical"));
  });

  test("Expand All and Collapse All are adjacent Top Offenders title actions", () => {
    // [VSIX-TOP-OFFENDERS-TOOLBAR] The two bulk actions must sit next to each
    // other in the title bar, with no other action between them.
    const pkg = extensionPackage();
    const ordered = topOffendersTitleItems()
      .filter((item) => navigationOrder(item.group) !== Number.MAX_SAFE_INTEGER)
      .slice()
      .sort((left, right) => navigationOrder(left.group) - navigationOrder(right.group))
      .map((item) => item.command);

    const expandIndex = ordered.indexOf(EXPAND_ALL_COMMAND);
    const collapseIndex = ordered.indexOf(COLLAPSE_ALL_COMMAND);
    assert.ok(expandIndex >= 0, "Expand All must be a Top Offenders title action");
    assert.ok(collapseIndex >= 0, "Collapse All must be a Top Offenders title action");
    assert.equal(
      collapseIndex,
      expandIndex + 1,
      `Expand All and Collapse All must be adjacent in the title bar, got order: ${ordered.join(", ")}`,
    );
    assert.equal(commandTitle(pkg, COLLAPSE_ALL_COMMAND), "Deslop: Collapse All Top Offenders");
    assert.equal(commandTitle(pkg, EXPAND_ALL_COMMAND), "Deslop: Expand All Top Offenders");
  });

  // [FACET-TESTING] Pin the [VSIX-TOP-OFFENDERS-TOOLBAR] order exactly:
  // grouping/sort/split @1–@3, Choose Filter @4, then Expand All /
  // Collapse All / Refresh adjacent at @5/@6/@7.
  test("Choose Filter sits at navigation@4, ahead of expand/collapse/refresh", () => {
    const titleItems = topOffendersTitleItems();
    const at = (command: string): number[] =>
      titleItems.filter((item) => item.command === command).map((item) => navigationOrder(item.group));
    assert.deepEqual(at("deslop.topOffenders.chooseFilter"), [4]);
    assert.deepEqual(
      at("deslop.topOffenders.chooseFilterActive"),
      [4],
      "the active-filter icon variant shares slot @4",
    );
    const inactive = titleItems.find((i) => i.command === "deslop.topOffenders.chooseFilter");
    const active = titleItems.find((i) => i.command === "deslop.topOffenders.chooseFilterActive");
    assert.ok(
      inactive?.when?.includes("!deslop.topOffendersFiltered"),
      "plain filter button renders only while the filter is inactive",
    );
    assert.ok(
      active?.when?.includes("deslop.topOffendersFiltered") &&
        !active.when.includes("!deslop.topOffendersFiltered"),
      "filled filter button renders only while the filter is active",
    );
    assert.deepEqual(at("deslop.topOffenders.expandAll"), [5]);
    assert.deepEqual(at("deslop.topOffenders.collapseAll"), [6]);
    assert.deepEqual(at("deslop.refresh"), [7]);
  });

  test("Open HTML Report title action waits until a report is ready", () => {
    const pkg = extensionPackage();
    const titleItems = pkg.contributes.menus["view/title"] ?? [];
    const item = titleItems.find(
      (candidate) => candidate.command === "deslop.openHtmlReport",
    );

    assert.ok(item, "Open HTML Report must be a contributed title action");
    assert.ok(
      item.when?.includes("view == deslop.topOffenders"),
      `Open HTML Report must stay scoped to Top Offenders, got: ${item.when ?? ""}`,
    );
    assert.ok(
      item.when?.includes("deslop.reportReady"),
      `Open HTML Report must stay hidden until a report exists, got: ${item.when ?? ""}`,
    );
  });

  // [FACET-GROUP-BY-KIND] All modes are discoverable in one picker.
  test("grouping picker includes clone category and language modes", () => {
    const pkg = extensionPackage();
    const titleItems = (pkg.contributes.menus["view/title"] ?? []).filter(
      (item) =>
        item.when?.includes("view == deslop.topOffenders") && item.group === "navigation@1",
    );
    assert.deepEqual(titleItems.map((item) => item.command), [CHOOSE_GROUPING_COMMAND]);
    assert.equal(titleItems[0]?.when, TOP_OFFENDERS_VIEW);
    assert.equal(commandTitle(pkg, "deslop.topOffenders.showByLanguage"), "Deslop: Group Top Offenders by Language");
    assert.deepEqual(pkg.contributes.configuration.properties["deslop.topOffenders.groupBy"]?.enum, ["cluster", "file", "folder", "kind", "language"]);
    // [RANK-MASS-SUM] No setting reweights or hides a category: the retired
    // shape-only ranking preference must not be offered.
    assert.deepEqual(
      Object.keys(pkg.contributes.configuration.properties).filter((key) => key.startsWith(RETIRED_RANKING_SETTING_PREFIX)),
      [],
    );
    assert.equal(
      commandTitle(pkg, "deslop.topOffenders.showByKind"),
      "Deslop: Group Top Offenders by Clone Category",
    );
    // The clone-type axis is retired: no type-mode toggle may exist.
    assert.equal(
      commandTitle(pkg, "deslop.topOffenders.showByType"),
      undefined,
      "type-mode grouping was removed with the bucket axes",
    );
  });

  test("CPU report command is contributed for issue #29 diagnostics", () => {
    const pkg = extensionPackage();
    assert.equal(
      commandTitle(pkg, "deslop.revealCpuReport"),
      "Deslop: Reveal CPU Report",
    );
  });
});
