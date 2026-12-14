// Unit: MetricsProvider — the Duplication panel that replaces the former
// Focused File tree ([VSIX-METRICS-PANEL]). Drives getChildren() against
// a seeded store.

import * as assert from "node:assert/strict";
import * as path from "node:path";
import * as vscode from "vscode";
import { resolveWorkspaceRoot } from "../../extension";
import { MetricsProvider } from "../../tree/providers";
import { FileMetricNode, FolderMetricNode, MetricsHeadlineNode } from "../../tree/nodes";
import { ReportStore } from "../../reportStore";
import { fileMetric, labelText, metricsPanel, treeStore } from "./tree.helpers";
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
  ONE_CHANGED_FILE,
  THREE_CHANGED_FILES,
  treeIconId,
} from "./scan-state.helpers";

const STANDARD_ANALYSED_LOC = 100;
const PRIMARY_DUPLICATION_VALUE = 60;
const NESTED_FILE_TOTAL = 110;
const PRIMARY_FILE_METRIC_PATH = "/src/a/Alpha.cs";
const SOURCE_ROOT_FOLDER = "src";
const SOURCE_A_FOLDER = "src/a";
const ALPHA_FILE_NAME = "Alpha.cs";
const LOW_DUPLICATION_VALUE = 10;
const BETA_DUPLICATION_VALUE = 20;
const FOLDER_ANALYSED_LOC = 200;
const FOLDER_DUPLICATION_PERCENT = 30;
const FULL_DUPLICATION_PERCENT = 100;
const HEADLINE_DUPLICATION_PERCENT = 18.4;
const HEADLINE_DUPLICATED_LOC = 2_280;
const CONFIG_THRESHOLD_SOURCE = "config";
const ELSEWHERE_FOLDER = "elsewhere";
const ROLLUP_DUPLICATED_LOC = 90;
const EIGHT_DUPLICATION_VALUE = 8;

/** Builds a Duplication panel over a report describing exactly one file, so
 * the path-resolution cases below differ only in the path they feed in.
 * `percent` and `folders` are wire literals — exactly what the engine's
 * single calculation would emit for this corpus. */
function panelForOneFile(
  metricPath: string,
  analysedLoc: number,
  duplicatedLoc: number,
  percent: number,
  folders: ReturnType<typeof fileMetric>[],
): MetricsProvider {
  return metricsPanel(
    treeStore([], {
      duplicated_loc: duplicatedLoc,
      per_file: [fileMetric(metricPath, analysedLoc, duplicatedLoc, percent)],
      folders,
    }),
  );
}

/** Reads the URI a file row hands to `vscode.open` when it is clicked. */
function clickTarget(row: FileMetricNode): vscode.Uri | undefined {
  return row.command?.arguments?.[0] as vscode.Uri | undefined;
}

/** Workspace root the unit suite runs against (the csharp-small fixture),
 * read through the same resolver the extension itself uses. */
function fixtureRoot(): string {
  const root = resolveWorkspaceRoot();
  assert.ok(root, "the unit suite runs with the csharp-small fixture open");
  return root;
}

function thresholdHeadline(percent: number, duplicatedLoc: number, thresholdPercent: number, breached: boolean, value: number): MetricsHeadlineNode {
  const provider = metricsPanel(treeStore([], {
    duplication_percent: percent,
    duplicated_loc: duplicatedLoc,
    threshold: { percent: thresholdPercent, breached, source: CONFIG_THRESHOLD_SOURCE },
    per_file: [fileMetric(PRIMARY_FILE_METRIC_PATH, STANDARD_ANALYSED_LOC, value, value)],
    folders: [
      fileMetric(SOURCE_A_FOLDER, STANDARD_ANALYSED_LOC, value, value),
      fileMetric(SOURCE_ROOT_FOLDER, STANDARD_ANALYSED_LOC, value, value),
    ],
  }));
  const [headline] = provider.getChildren();
  assert.ok(headline instanceof MetricsHeadlineNode);
  return headline;
}

suite("MetricsProvider", () => {
  // [METRICS-TOTAL-INCLUDE] Excluding all kinds does not erase findings or failed limits.
  test("a zero included total still exposes excluded findings and their breached gate", () => {
    const store = treeStore([], { analysed_loc: STANDARD_ANALYSED_LOC, duplicated_loc: 0, duplication_percent: 0,
      clusters_total: 1, total_includes: [], per_kind: [{ kind: "loosely_similar", duplicated_loc: 40,
        duplication_percent: 40, included_in_total: false, threshold: { source: "config", percent: 20, breached: true } }] });
    store.setLifecycle({ kind: "ready" });
    const first = metricsPanel(store).getChildren()[0];
    assert.ok(first instanceof MetricsHeadlineNode);
    assert.ok(first.tooltip instanceof vscode.MarkdownString);
    assert.ok(first.tooltip.value.includes("No clone kinds"));
    assert.ok(String(first.description).includes("Similar code"));
    assert.ok(String(first.description).includes("over 20.0% gate"));
  });
  test("shows the shared Starting… and full-scan rows before the first report arrives", () => {
    const store = new ReportStore();
    const provider = metricsPanel(store);
    const [starting] = provider.getChildren();
    assertBusyRow(starting, EXPECTED_STARTING_LABEL, EXPECTED_SYNC_SPIN_ICON);

    store.setLifecycle({ kind: "fullScan" });
    const [fullScan] = provider.getChildren();
    assertBusyRow(fullScan, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);
  });

  // [VSIX-METRICS-PANEL] [VSIX-SCAN-STATE-ACCEPTANCE] Keep the headline and
  // folder rows under the calm update row during an update, with distinct icons.
  test("keeps the headline and breakdown under the update row during an update", () => {
    const store = treeStore([], {
      duplication_percent: HEADLINE_DUPLICATION_PERCENT,
      duplicated_loc: HEADLINE_DUPLICATED_LOC,
      analysed_loc: 12400,
      clusters_total: 37,
      duplicated_files: 9,
      per_file: [
        fileMetric(
          PRIMARY_FILE_METRIC_PATH,
          STANDARD_ANALYSED_LOC,
          PRIMARY_DUPLICATION_VALUE,
          PRIMARY_DUPLICATION_VALUE,
        ),
      ],
      folders: [
        fileMetric(SOURCE_A_FOLDER, STANDARD_ANALYSED_LOC, PRIMARY_DUPLICATION_VALUE, PRIMARY_DUPLICATION_VALUE),
        fileMetric(SOURCE_ROOT_FOLDER, STANDARD_ANALYSED_LOC, PRIMARY_DUPLICATION_VALUE, PRIMARY_DUPLICATION_VALUE),
      ],
    });
    const provider = metricsPanel(store);
    const coldStore = new ReportStore();
    coldStore.setLifecycle({ kind: "fullScan" });
    const [fullScanRow] = metricsPanel(coldStore).getChildren();
    assert.ok(fullScanRow, "full-scan row must render before any result exists");
    assertBusyRow(fullScanRow, EXPECTED_FULL_SCAN_LABEL, EXPECTED_SYNC_SPIN_ICON);

    store.setLifecycle({ kind: "updating", changedFiles: null });
    const bare = provider.getChildren();
    const [bareRow, bareHeadline, bareFolder] = bare;
    assert.ok(bareRow, "update row leads the Duplication panel");
    assertBusyRow(bareRow, EXPECTED_UPDATING_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(bareRow));
    assert.notEqual(treeIconId(fullScanRow), treeIconId(bareRow), "fullScan and updating icons must differ");
    assert.ok(bareHeadline instanceof MetricsHeadlineNode, "headline stays beneath the update row");
    assert.ok(bareFolder instanceof FolderMetricNode, "folder breakdown stays beneath the headline");

    store.setLifecycle({ kind: "updating", changedFiles: THREE_CHANGED_FILES });
    const [countedRow, countedHeadline] = provider.getChildren();
    assert.ok(countedRow, "counted update row leads the Duplication panel");
    assertBusyRow(countedRow, EXPECTED_UPDATING_THREE_FILES_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(countedRow));
    assert.ok(countedHeadline instanceof MetricsHeadlineNode, "headline stays during a counted update");

    store.setLifecycle({ kind: "updating", changedFiles: ONE_CHANGED_FILE });
    const [singleRow] = provider.getChildren();
    assert.ok(singleRow, "single-file update row leads");
    assertBusyRow(singleRow, EXPECTED_UPDATING_ONE_FILE_LABEL, EXPECTED_UPDATING_ICON);
    assertUpdateTextClean(labelText(singleRow));
  });

  test("renders 'No duplication detected' only when clean and ready, never during an update", () => {
    const store = treeStore([], { duplicated_loc: 0, duplication_percent: 0 });
    store.setLifecycle({ kind: "updating", changedFiles: null });
    const provider = metricsPanel(store);
    const [busyOnly] = provider.getChildren();
    assertBusyRow(busyOnly, EXPECTED_UPDATING_LABEL, EXPECTED_UPDATING_ICON);

    store.setLifecycle({ kind: "ready" });
    const nodes = provider.getChildren();
    assert.equal(nodes.length, 1);
    const [only] = nodes;
    assert.ok(only);
    assert.match(labelText(only), /No duplication detected/);
  });

  test("headline shows the duplication score and opens the report", () => {
    const provider = metricsPanel(
      treeStore([], {
        duplication_percent: HEADLINE_DUPLICATION_PERCENT,
        duplicated_loc: HEADLINE_DUPLICATED_LOC,
        analysed_loc: 12400,
        clusters_total: 37,
        duplicated_files: 9,
        per_file: [
          fileMetric(
            PRIMARY_FILE_METRIC_PATH,
            STANDARD_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            PRIMARY_DUPLICATION_VALUE,
          ),
        ],
        folders: [
          fileMetric(
            SOURCE_A_FOLDER,
            STANDARD_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            PRIMARY_DUPLICATION_VALUE,
          ),
          fileMetric(
            SOURCE_ROOT_FOLDER,
            STANDARD_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            PRIMARY_DUPLICATION_VALUE,
          ),
        ],
      }),
    );
    const [headline] = provider.getChildren();
    assert.ok(headline instanceof MetricsHeadlineNode, "first row is the headline");
    assert.match(labelText(headline), /18\.4%/);
    assert.match(labelText(headline), /duplicated/);
    assert.match(String(headline.description ?? ""), /37 clusters across 9 files/);
    assert.equal(headline.command?.command, "deslop.openDuplicationReport");
  });

  test("headline flags a breached threshold", () => {
    const headline = thresholdHeadline(
      HEADLINE_DUPLICATION_PERCENT,
      HEADLINE_DUPLICATED_LOC,
      LOW_DUPLICATION_VALUE,
      true,
      PRIMARY_DUPLICATION_VALUE,
    );
    assert.match(String(headline.description ?? ""), /over 10\.0% gate/);
  });

  test("headline shows the configured gate when within budget", () => {
    const headline = thresholdHeadline(EIGHT_DUPLICATION_VALUE, 800, BETA_DUPLICATION_VALUE, false, EIGHT_DUPLICATION_VALUE);
    assert.match(String(headline.description ?? ""), /within 20\.0% gate/);
  });

  test("rolls per_file into a folder tree, worst-first, expanding to files", () => {
    const provider = metricsPanel(
      treeStore([], {
        duplicated_loc: ROLLUP_DUPLICATED_LOC,
        per_file: [
          fileMetric(
            PRIMARY_FILE_METRIC_PATH,
            STANDARD_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            PRIMARY_DUPLICATION_VALUE,
          ),
          fileMetric(
            "/src/a/Beta.cs",
            STANDARD_ANALYSED_LOC,
            BETA_DUPLICATION_VALUE,
            BETA_DUPLICATION_VALUE,
          ),
          fileMetric(
            "/src/b/Gamma.cs",
            STANDARD_ANALYSED_LOC,
            LOW_DUPLICATION_VALUE,
            LOW_DUPLICATION_VALUE,
          ),
        ],
        folders: [
          fileMetric(SOURCE_A_FOLDER, FOLDER_ANALYSED_LOC, 80, 40),
          fileMetric(
            SOURCE_ROOT_FOLDER,
            300,
            ROLLUP_DUPLICATED_LOC,
            FOLDER_DUPLICATION_PERCENT,
          ),
          fileMetric(
            "src/b",
            STANDARD_ANALYSED_LOC,
            LOW_DUPLICATION_VALUE,
            LOW_DUPLICATION_VALUE,
          ),
        ],
      }),
    );
    const [, src] = provider.getChildren();
    assert.ok(src instanceof FolderMetricNode, "second row is a folder rollup");
    assert.equal(labelText(src), SOURCE_ROOT_FOLDER);
    const [folderA, folderB] = provider.getChildren(src);
    assert.ok(folderA && folderB, "src contains folders a and b");
    assert.equal(labelText(folderA), "a", "folder a (40%) sorts before b (10%)");
    assert.match(String(folderA.description ?? ""), /40\.0% duplicated/);
    assert.equal(labelText(folderB), "b");
    const [firstFile] = provider.getChildren(folderA);
    assert.ok(firstFile instanceof FileMetricNode);
    assert.equal(labelText(firstFile), ALPHA_FILE_NAME, "Alpha (60%) sorts before Beta (20%)");
  });

  test("folder percentage uses the full denominator; clean files are hidden", () => {
    const provider = metricsPanel(
      treeStore([], {
        duplicated_loc: PRIMARY_DUPLICATION_VALUE,
        per_file: [
          fileMetric(
            PRIMARY_FILE_METRIC_PATH,
            STANDARD_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            PRIMARY_DUPLICATION_VALUE,
          ),
          fileMetric("/src/a/Clean.cs", STANDARD_ANALYSED_LOC, 0, 0),
        ],
        folders: [
          fileMetric(
            SOURCE_A_FOLDER,
            FOLDER_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            FOLDER_DUPLICATION_PERCENT,
          ),
          fileMetric(
            SOURCE_ROOT_FOLDER,
            FOLDER_ANALYSED_LOC,
            PRIMARY_DUPLICATION_VALUE,
            FOLDER_DUPLICATION_PERCENT,
          ),
        ],
      }),
    );
    const [, folder] = provider.getChildren();
    assert.ok(folder instanceof FolderMetricNode);
    // 60 duplicated / 200 analysed (clean file counted in the denominator).
    assert.match(String(folder.description ?? ""), /30\.0% duplicated/);
    const files = provider.getChildren(folder);
    assert.equal(files.length, 1, "the clean file is omitted from the display");
    const [onlyFile] = files;
    assert.ok(onlyFile);
    assert.equal(labelText(onlyFile), ALPHA_FILE_NAME);
  });

  // [Deslop#328] The engine renders every `per_file` path relative to the
  // scan root (`report_metrics.rs` `relative_to_scan_root`, added for #286),
  // the same form occurrence rows carry. A file row must resolve that against
  // the workspace before opening, or the click lands on a phantom path at the
  // filesystem root and VS Code offers to create the file.
  test("opens the workspace file when the metric path is scan-root-relative", async () => {
    const root = fixtureRoot();
    const provider = panelForOneFile(
      ALPHA_FILE_NAME,
      STANDARD_ANALYSED_LOC,
      PRIMARY_DUPLICATION_VALUE,
      PRIMARY_DUPLICATION_VALUE,
      [],
    );
    const fileNode = provider.getChildren().find((node) => node instanceof FileMetricNode);
    assert.ok(fileNode instanceof FileMetricNode, "the relative-path metric renders a file row");

    const target = clickTarget(fileNode);
    assert.ok(target, "the file row carries an open target");
    const opened = await vscode.workspace.openTextDocument(target);
    assert.match(
      opened.getText(),
      /public class Alpha/,
      "clicking the row opens the real fixture file",
    );

    const expected = path.join(root, ALPHA_FILE_NAME);
    assert.equal(target.fsPath, expected, "the open target is the workspace file");
    assert.equal(
      fileNode.resourceUri?.fsPath,
      expected,
      "resourceUri drives the file icon and decorations, so it must resolve too",
    );
  });

  // [Deslop#328] The reported case: a file several folders deep. The row is
  // reached by expanding the folder rollup, and both the click target and the
  // decoration URI must still name the workspace file.
  test("resolves a deeply nested scan-root-relative metric path against the workspace", () => {
    const root = fixtureRoot();
    const relative = "admin/src/components/ui/avatar.tsx";
    const provider = panelForOneFile(
      relative,
      NESTED_FILE_TOTAL,
      NESTED_FILE_TOTAL,
      FULL_DUPLICATION_PERCENT,
      [
        fileMetric(
          "admin/src/components/ui",
          NESTED_FILE_TOTAL,
          NESTED_FILE_TOTAL,
          FULL_DUPLICATION_PERCENT,
        ),
        fileMetric(
          "admin/src/components",
          NESTED_FILE_TOTAL,
          NESTED_FILE_TOTAL,
          FULL_DUPLICATION_PERCENT,
        ),
        fileMetric(
          "admin/src",
          NESTED_FILE_TOTAL,
          NESTED_FILE_TOTAL,
          FULL_DUPLICATION_PERCENT,
        ),
        fileMetric(
          "admin",
          NESTED_FILE_TOTAL,
          NESTED_FILE_TOTAL,
          FULL_DUPLICATION_PERCENT,
        ),
      ],
    );
    const folder = provider.getChildren().find((node) => node instanceof FolderMetricNode);
    assert.ok(folder instanceof FolderMetricNode, "nested files roll up into a folder row");
    const [fileNode] = provider.getChildren(folder);
    assert.ok(fileNode instanceof FileMetricNode, "the folder expands to the file row");
    assert.equal(labelText(fileNode), "avatar.tsx");

    const expected = path.join(root, ...relative.split("/"));
    const target = clickTarget(fileNode);
    assert.equal(target?.fsPath, expected, "the click target is the workspace file");
    assert.equal(fileNode.resourceUri?.fsPath, expected, "so is the decoration URI");
  });

  // [Deslop#328] An absolute `per_file` path must survive untouched — the
  // resolver may not prefix the workspace onto a path that already has a root.
  test("leaves an absolute metric path untouched", () => {
    const absolute = path.join(path.sep, ELSEWHERE_FOLDER, ALPHA_FILE_NAME);
    const provider = panelForOneFile(
      absolute,
      STANDARD_ANALYSED_LOC,
      PRIMARY_DUPLICATION_VALUE,
      PRIMARY_DUPLICATION_VALUE,
      [
        fileMetric(
          ELSEWHERE_FOLDER,
          STANDARD_ANALYSED_LOC,
          PRIMARY_DUPLICATION_VALUE,
          PRIMARY_DUPLICATION_VALUE,
        ),
      ],
    );
    const folder = provider.getChildren().find((node) => node instanceof FolderMetricNode);
    assert.ok(folder instanceof FolderMetricNode);
    const [fileNode] = provider.getChildren(folder);
    assert.ok(fileNode instanceof FileMetricNode);
    assert.equal(
      clickTarget(fileNode)?.fsPath,
      absolute,
      "an already-absolute path is used verbatim",
    );
  });

  test("surfaces a failed lifecycle as an error status row", () => {
    const store = new ReportStore();
    store.setLifecycle({ kind: "failed", message: "oh no" });
    const provider = metricsPanel(store);
    const errorNode = provider
      .getChildren()
      .find((node) => node.contextValue === "deslop.status.error");
    assert.ok(errorNode, "duplication panel must show a failed-lifecycle banner");
    assert.match(labelText(errorNode), /Stopped: oh no/);
  });
});
