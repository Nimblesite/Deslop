// Unit: report & duplication webview contracts — occurrence counts, slug
// identity, and [VSIX-SCAN-STATE-ACCEPTANCE] host→webview scan-state feed and
// shared presentation rendering.

import * as assert from "node:assert/strict";
import * as ts from "typescript";
import * as vscode from "vscode";

import { ReportStore } from "../../reportStore";
import type { LifecyclePhase, ScanStatePresentation } from "../../scanState";
import { openDuplicationReportPanel, openReportPanel } from "../../webview/panels";
import { fakeExtensionContext as fakeCtx } from "./package.helpers";
import { cluster, report } from "./tree.helpers";
import {
  assertBusyPresentation,
  EXPECTED_FULL_SCAN_LABEL,
  EXPECTED_STARTING_LABEL,
  EXPECTED_SYNC_SPIN_ICON,
  EXPECTED_UPDATING_ICON,
  EXPECTED_UPDATING_LABEL,
  EXPECTED_UPDATING_ONE_FILE_LABEL,
  EXPECTED_UPDATING_THREE_FILES_LABEL,
  FULL_SCAN_PHASE,
  READY_PHASE,
  UPDATING_BARE_PHASE,
  UPDATING_COUNTED_PHASE,
  UPDATING_SINGLE_FILE_PHASE,
} from "./scan-state.helpers";
import { lastOfKind, withStubbedWebviewPanel } from "./webview-panel.helpers";
import {
  clusterBadgeLabelTemplates,
  descendants,
  jsxElementsNamed,
  parseWebviewSource,
} from "./webview-source.helpers";

const REPORT_WEBVIEW_SOURCE = "report/main.tsx";
const DUPLICATION_WEBVIEW_SOURCE = "duplication/main.tsx";
const SCAN_BANNER_SOURCE = "components/ScanStateBanner.tsx";
const WEBVIEW_STORE_SOURCE = "store.ts";
const SCAN_STATE_MESSAGE = "scan/state";
const REPORT_SNAPSHOT_MESSAGE = "report/snapshot";
const SCAN_BANNER_COMPONENT = "ScanStateBanner";
const SCAN_EMPTY_COMPONENT = "ScanStateEmpty";
const RETIRED_WARMING_TEXT = "warming up";
const SAMPLE_CLUSTER_MASS = 50;
const FIRST_GENERATION = 1;

interface PostedWebviewMessage {
  readonly kind: string;
  readonly state?: LifecyclePhase;
  readonly presentation?: ScanStatePresentation | null;
  readonly report?: { readonly clusters: readonly unknown[] };
}

interface CapturedPanel {
  readonly messages: PostedWebviewMessage[];
  readonly fireReady: () => void;
}

function parseReportWebview(): ts.SourceFile {
  return parseWebviewSource(REPORT_WEBVIEW_SOURCE);
}

function isOccurrenceArrayLength(node: ts.Node): boolean {
  return ts.isPropertyAccessExpression(node) &&
    node.name.text === "length" &&
    ts.isPropertyAccessExpression(node.expression) &&
    node.expression.name.text === "occurrences" &&
    ts.isIdentifier(node.expression.expression) &&
    node.expression.expression.text === "cluster";
}

function hasOccurrenceCountCall(root: ts.Node): boolean {
  return descendants(
    root,
    (node) => ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "occurrenceCount",
  ).length > 0;
}

function countOfKind(messages: readonly PostedWebviewMessage[], kind: string): number {
  return messages.filter((message) => message.kind === kind).length;
}

function withWebviewPanel(
  openFn: (ctx: vscode.ExtensionContext, store: ReportStore) => void,
  store: ReportStore,
  body: (captured: CapturedPanel) => void,
): void {
  withStubbedWebviewPanel<PostedWebviewMessage>(
    () => openFn(fakeCtx(), store),
    (fake) => body({ messages: fake.messages, fireReady: fake.fireReady }),
  );
}

function assertPanelScanStates(
  panelName: string,
  openFn: (ctx: vscode.ExtensionContext, store: ReportStore) => void,
): void {
  const store = new ReportStore();
  withWebviewPanel(openFn, store, (captured) => {
    assertBusyPresentation(
      lastOfKind(captured.messages, SCAN_STATE_MESSAGE)?.presentation,
      EXPECTED_STARTING_LABEL,
      EXPECTED_SYNC_SPIN_ICON,
      `${panelName} starts in Starting…`,
    );

    store.setLifecycle(FULL_SCAN_PHASE);
    const fullScan = assertBusyPresentation(
      lastOfKind(captured.messages, SCAN_STATE_MESSAGE)?.presentation,
      EXPECTED_FULL_SCAN_LABEL,
      EXPECTED_SYNC_SPIN_ICON,
      `${panelName} posts Scanning workspace… for a full scan`,
    );

    store.setSnapshot(
      report([cluster("a1b2c3d4", SAMPLE_CLUSTER_MASS, "/repo/Alpha.cs")]),
      FIRST_GENERATION,
    );
    const snapshotsAfterSeed = countOfKind(captured.messages, REPORT_SNAPSHOT_MESSAGE);
    assert.equal(snapshotsAfterSeed, 1, `${panelName} receives the seeded report snapshot`);

    store.setLifecycle(UPDATING_BARE_PHASE);
    const bareUpdate = assertBusyPresentation(
      lastOfKind(captured.messages, SCAN_STATE_MESSAGE)?.presentation,
      EXPECTED_UPDATING_LABEL,
      EXPECTED_UPDATING_ICON,
      `${panelName} posts update presentation`,
    );
    assert.notEqual(
      fullScan.iconId,
      bareUpdate.iconId,
      `${panelName} fullScan and updating icons must differ`,
    );

    for (const [phase, expectedLabel] of [
      [UPDATING_COUNTED_PHASE, EXPECTED_UPDATING_THREE_FILES_LABEL],
      [UPDATING_SINGLE_FILE_PHASE, EXPECTED_UPDATING_ONE_FILE_LABEL],
    ] as const) {
      store.setLifecycle(phase);
      assertBusyPresentation(
        lastOfKind(captured.messages, SCAN_STATE_MESSAGE)?.presentation,
        expectedLabel,
        EXPECTED_UPDATING_ICON,
      );
    }

    assert.equal(
      countOfKind(captured.messages, REPORT_SNAPSHOT_MESSAGE),
      snapshotsAfterSeed,
      `${panelName} lifecycle updates must not re-serialise or clear the held report ([VSIX-PERF])`,
    );

    store.setLifecycle(READY_PHASE);
    const ready = lastOfKind(captured.messages, SCAN_STATE_MESSAGE);
    assert.equal(ready?.presentation, null, `${panelName} clears the status banner on ready`);

    const countBeforeReady = captured.messages.length;
    captured.fireReady();
    assert.ok(
      captured.messages.length > countBeforeReady,
      `${panelName} replays current state on webview ready handshake`,
    );
  });
}

suite("report webview occurrence counts", () => {
  test("cluster rows render authoritative occurrence counts", () => {
    // GH #26: `cluster.occurrences` may be a capped or filtered slice.
    // Visible totals must use the canonical count helper so the main
    // panel cannot disagree with editor hover/details for the cluster.
    const root = parseReportWebview();
    assert.equal(
      descendants(root, isOccurrenceArrayLength).length,
      0,
      "report rows must not present cluster.occurrences.length as the total occurrence count",
    );
    assert.equal(
      hasOccurrenceCountCall(root),
      true,
      "report rows must use the shared occurrenceCount helper",
    );
  });

  test("cluster badge label leads with the stable slug, not the volatile #N rank (#146)", () => {
    // [VSIX-TOP-OFFENDERS-CLUSTER-ID] applies to every cluster-row surface, not
    // just the activity-bar tree. The volatile rank/index is never the row's
    // identity — humans and AI agents scraping the report panel must see the
    // same stable 7-hex slug everywhere ([VSIX-CLUSTER-ID-CONSISTENCY]).
    const root = parseReportWebview();
    const badgeLabels = clusterBadgeLabelTemplates(root);
    assert.ok(
      badgeLabels.length > 0,
      "report panel must render a ClusterBadge per cluster row",
    );
    for (const label of badgeLabels) {
      assert.doesNotMatch(
        label,
        /^#\$\{/,
        `cluster badge must not lead with the volatile #N rank, got: ${label}`,
      );
      assert.doesNotMatch(
        label,
        /^#\d/,
        `cluster badge must not lead with a literal #N, got: ${label}`,
      );
      assert.match(
        label,
        /\bslug\b/i,
        `cluster badge must reference the cluster slug, got: ${label}`,
      );
    }
  });
});

suite("report & duplication webview scan state ([VSIX-SCAN-STATE-ACCEPTANCE])", () => {
  test("openReportPanel posts exact full-scan and update presentations without clearing rows", () => {
    assertPanelScanStates("report webview", openReportPanel);
  });

  test("openDuplicationReportPanel posts exact full-scan and update presentations without clearing rows", () => {
    assertPanelScanStates("duplication webview", openDuplicationReportPanel);
  });

  test("report and duplication webviews render shared scan-state components instead of 'warming up'", () => {
    for (const file of [REPORT_WEBVIEW_SOURCE, DUPLICATION_WEBVIEW_SOURCE]) {
      const root = parseWebviewSource(file);
      assert.equal(
        root.getFullText().toLowerCase().includes(RETIRED_WARMING_TEXT),
        false,
        `${file} must not render retired "${RETIRED_WARMING_TEXT}" wording`,
      );
      assert.ok(
        jsxElementsNamed(root, SCAN_EMPTY_COMPONENT).length > 0,
        `${file} must render <${SCAN_EMPTY_COMPONENT}> before a snapshot arrives`,
      );
      assert.ok(
        jsxElementsNamed(root, SCAN_BANNER_COMPONENT).length > 0,
        `${file} must render <${SCAN_BANNER_COMPONENT}> above existing rows during an update`,
      );
    }

    const banner = parseWebviewSource(SCAN_BANNER_SOURCE);
    assert.equal(banner.getFullText().toLowerCase().includes(RETIRED_WARMING_TEXT), false);
    assert.ok(
      banner.getFullText().includes("SYNC_SPIN_ICON_ID"),
      "ScanStateBanner must gate the spinner exclusively on SYNC_SPIN_ICON_ID",
    );

    const storeSource = parseWebviewSource(WEBVIEW_STORE_SOURCE, ts.ScriptKind.TS);
    const storeText = storeSource.getFullText();
    assert.ok(storeText.includes(SCAN_STATE_MESSAGE), "webview store must handle scan/state messages");
    assert.ok(storeText.includes("scanStatePresentation"), "webview store must import shared scanStatePresentation");
  });
});
