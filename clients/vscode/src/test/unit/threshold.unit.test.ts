// Unit: thresholdStatus — the shared duplication-gate formatter rendered
// by both the sidebar Duplication tree and the report webview, so the two
// panels stay identical ([VSIX-METRICS-PANEL]).

import * as assert from "node:assert/strict";
import { thresholdStatus } from "../../tree/threshold";

/** Each gate the formatter renders, and what both panels must show for it. */
const GATES: ReadonlyArray<{
  readonly name: string;
  readonly threshold: Parameters<typeof thresholdStatus>[0];
  readonly configured: boolean;
  readonly breached: boolean;
  readonly label: string;
}> = [
  {
    name: "renders nothing when no gate is configured",
    threshold: { percent: 0, breached: false, source: "none" },
    configured: false,
    breached: false,
    label: "",
  },
  {
    name: "flags an over-budget gate with a warning",
    threshold: { percent: 20, breached: true, source: "config" },
    configured: true,
    breached: true,
    label: "⚠ over 20.0% gate",
  },
  {
    name: "shows a within-budget gate with a checkmark",
    threshold: { percent: 20, breached: false, source: "cli" },
    configured: true,
    breached: false,
    label: "✓ within 20.0% gate",
  },
];

suite("thresholdStatus", () => {
  for (const { name, threshold, configured, breached, label } of GATES) {
    test(name, () => {
      const status = thresholdStatus(threshold);
      assert.equal(status.configured, configured);
      assert.equal(status.breached, breached);
      assert.equal(status.label, label);
    });
  }
});
