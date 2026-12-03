import * as assert from "node:assert/strict";
import type { ReportCluster } from "../../types/report";

const COMPARE_LINK_PATTERN = /command:deslop\.compareWithCanonical\?([^)]*)/;
const SELECTED_PEER_INDEX = 1;
const CLUSTER_ARGUMENT_INDEX = 0;
const PEER_ARGUMENT_INDEX = 1;

/** [VSIX-PAIR-COMPARE] The diagnostic a compare side shows when its source cannot be read:
 * what happened, what to do, and which pair and side the occurrence belonged to. */
export function assertCompareUnloadableDiagnostic(text: string, pairLabel: string): void {
  assert.match(text, /Deslop could not load this compare occurrence/);
  assert.match(text, /Refresh the Deslop report and try Compare again/);
  assert.match(text, new RegExp(`Pair: ${pairLabel}`));
  assert.match(text, /Side: [AB]/);
  assert.match(text, /Path:/);
  assert.match(text, /Details:/);
}

/** [VSIX-PAIR-COMPARE] Pin the cluster and exact peer encoded in the rendered link. */
export function assertCanonicalComparison(text: string, candidate: ReportCluster): void {
  const compare = text.match(COMPARE_LINK_PATTERN);
  assert.ok(compare, "a non-canonical occurrence offers an explicit comparison");
  const args = JSON.parse(decodeURIComponent(compare[SELECTED_PEER_INDEX] ?? "")) as unknown[];
  assert.equal(args[CLUSTER_ARGUMENT_INDEX], candidate.id, "the comparison keeps the cluster identity");
  assert.deepEqual(args[PEER_ARGUMENT_INDEX], candidate.occurrences[SELECTED_PEER_INDEX], "the comparison names the selected peer range");
}
