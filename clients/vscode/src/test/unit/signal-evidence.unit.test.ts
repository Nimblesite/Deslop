// Unit: the VS Code cluster surfaces render no pair-only signal evidence
// ([FUSED-PAIR-SIGNALS]).
//
// The admission signals (structural, token Jaccard, embedding cosine, content
// agreement, rename consistency, literal fraction) are measurements of one
// exact pair of occurrences. They never belong to the cluster: the cluster
// carries its occurrence membership and duplicated mass only, and no cluster
// JSON, text, HTML, LSP, MCP, editor, or AI-context surface renders any of
// them. An explicit pair comparison is the only surface that may quote a
// pair's values.
//
// The *reading* of those numbers — the bucket and the verdict — is the
// engine's and arrives on the wire. Its wording is pinned where it is
// written, in `deslop-core::render::signals`; what is asserted here is that
// no VS Code cluster surface manufactures a second one or renders a pair
// measurement as a cluster fact.

import * as assert from "node:assert/strict";
import { parseWebviewSource } from "./webview-source.helpers";

const CLUSTER_RENDERER_PATH = "cluster/main.tsx";

suite("cluster surfaces render no pair evidence", () => {
  test("the cluster panel renders no signal strip and no pair-evidence panel", () => {
    const renderer = parseWebviewSource(CLUSTER_RENDERER_PATH);
    const source = renderer.getFullText();
    for (const gone of [
      "SignalStrip",
      "PairEvidence",
      "signal_source",
      "pair_agreement",
      "pair_rename_consistency",
      "literal_fraction",
      "structural",
      "evidence_verdict",
      "CONTENT EVIDENCE",
      "ELECTED PAIR",
    ]) {
      assert.ok(
        !source.includes(gone),
        `the cluster panel must not render pair evidence: ${gone}`,
      );
    }
  });

  test("the help bubbles carry no signal help copy", () => {
    const bubble = parseWebviewSource("components/HelpBubble.tsx");
    const source = bubble.getFullText();
    for (const restated of [
      "SIGNAL_HELP",
      "AST-shape similarity",
      "Combined clone score",
      "content-evidence",
    ]) {
      assert.ok(
        !source.includes(restated),
        `HelpBubble must not restate signal copy: ${restated}`,
      );
    }
  });
});
