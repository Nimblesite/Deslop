// [VSIX-SCAN-STATE-ACCEPTANCE] The report and duplication webviews in a real
// browser, driven by the host's own messages: what each scan state shows
// before any results exist, and above the results once they do.
import type { Page } from "@playwright/test";

import { scanStatePresentation, WAITING_LABEL, type LifecyclePhase } from "../src/scanState";
import { loadView, postHostMessage, sampleReport, type ViewKind } from "./playwright-webview-fixture";
import { VIEWPORTS } from "./playwright-viewports";
import { expect, test } from "./webview-coverage-fixture";

const CLEAN_CLAIM = "No duplication detected.";
const STATUS_ROLES = "[role=status], [role=alert]";
const FULL_SCAN: LifecyclePhase = { kind: "fullScan" };
const READY: LifecyclePhase = { kind: "ready" };
const FAILED: LifecyclePhase = { kind: "failed", message: "disk full" };
const UPDATING: LifecyclePhase = { kind: "updating", changedFiles: 3 };

/** Each view, with text that only its loaded results show. */
const VIEWS: ReadonlyArray<readonly [view: ViewKind, resultText: string]> = [
  ["report", "Nearly identical code"],
  ["duplication", "alpha.dart"],
];

/** Every row a scan state may lead with: the state, its exact label and its icon. */
const ROWS: ReadonlyArray<readonly [state: LifecyclePhase, label: string, icon: string]> = [
  [FULL_SCAN, "Scanning workspace…", "sync~spin"],
  [FAILED, "Stopped: disk full", "error"],
  [UPDATING, "Updating results · 3 files changed…", "arrow-circle-up"],
];

async function postScanState(page: Page, state: LifecyclePhase): Promise<void> {
  await postHostMessage(page, { kind: "scan/state", state, presentation: scanStatePresentation(state) });
}

async function expectRow(page: Page, label: string, icon: string): Promise<void> {
  const row = page.locator(STATUS_ROLES);
  await expect(row).toHaveCount(1);
  await expect(row).toContainText(label);
  await expect(row).toHaveAttribute("data-scan-icon", icon);
  await expect(page.getByText(CLEAN_CLAIM)).toHaveCount(0);
}

for (const viewport of VIEWPORTS) {
  for (const [view, resultText] of VIEWS) {
    test(`${viewport.name}: the ${view} view names every scan state and claims nothing before results arrive`, async ({ page }) => {
      const errors = await loadView(page, view, viewport);
      await expectRow(page, "Starting…", "sync~spin");

      for (const [state, label, icon] of ROWS) {
        await postScanState(page, state);
        await expectRow(page, label, icon);
      }

      // The server's idle can land before the report it announces.
      await postScanState(page, READY);
      await expect(page.getByText(WAITING_LABEL, { exact: true })).toBeVisible();
      await expect(page.locator(STATUS_ROLES)).toHaveCount(0);
      await expect(page.getByText(CLEAN_CLAIM)).toHaveCount(0);

      await postHostMessage(page, { kind: "report/snapshot", report: sampleReport });
      await expect(page.getByText(resultText).first()).toBeVisible();
      await expect(page.getByText(WAITING_LABEL)).toHaveCount(0);
      await expect(page.locator(STATUS_ROLES)).toHaveCount(0);

      for (const [state, label, icon] of ROWS) {
        await postScanState(page, state);
        await expectRow(page, label, icon);
        await expect(page.getByText(resultText).first()).toBeVisible();
      }
      expect(errors, errors.join("\n")).toEqual([]);
    });
  }
}
