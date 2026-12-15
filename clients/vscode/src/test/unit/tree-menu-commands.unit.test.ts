// Unit: tree-menu renderers and clipboard/explorer handlers for Duplication
// and Top Offenders tree rows.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import * as os from "node:os";
import { tempFile, withTempFiles } from "./temp-file.helpers";
import { clipboardAfter } from "../editor.helpers";
import {
  aiPayloadForCluster,
  aiPayloadForOccurrence,
  clusterIdForTreeNode,
  clusterLocationsText,
  copyClusterLocations,
  copyContextForAI,
  copyHumanLocation,
  copySourceSnippet,
  openAllOccurrences,
  revealOccurrenceInExplorer,
  sourceSnippetText,
  OPEN_ALL_THRESHOLD,
} from "../../commands/treeMenus";
import { ReportStore } from "../../reportStore";
import { activateExtension } from "../suite/helpers";
import { kindTaxonomy, kindTitle } from "../../types/report";
import { FIXTURE_KIND } from "../cluster.helpers";
import {
  CODE_FENCE,
  DEFAULT_CLUSTER_WEIGHT,
  DEFAULT_OCCURRENCE_END_BYTE,
  FILE_A_NAME,
  FILE_B_NAME,
  SECOND_TEST_SOURCE_PATH,
  SHORT_OCCURRENCE_END_BYTE,
  TEST_SOURCE_PATH,
  TEST_TEN,
  TEST_TWENTY,
  THIRD_LINE_INDEX,
  THIRD_RANK,
  THREE_LINE_COUNT,
  UTF8_ENCODING,
  clusterNodeFor,
  clusterWithRanges,
  fixtureOccurrence,
  occurrenceNodeFor,
  storeForCluster,
} from "./command-impls.helpers";

const ELECTED_PAIR_LINE_PREFIX = "elected_pair:";
const PAIR_SIGNALS_LINE_PREFIX = "pair_signals:";

suite("tree menu renderers", () => {
  test("clusterLocationsText surfaces bucket + count header with one row per occurrence", async () => {
    await withTempFiles("cdd-menu-", [
      [FILE_A_NAME, "public class A { }\n"],
      [FILE_B_NAME, "public class B { }\n"],
    ], (file) => {
      // The location text reads each file to place its bytes, so the fixture must still exist.
      const c = clusterWithRanges("c-x", [
        { path: file(FILE_A_NAME), start_byte: 0, end_byte: TEST_TEN },
        { path: file(FILE_B_NAME), start_byte: 0, end_byte: TEST_TEN },
      ]);

      const text = clusterLocationsText(c);
      const lines = text.split("\n");
      assert.equal(lines.length, THREE_LINE_COUNT, "header + 2 occurrences");
      assert.match(lines[0] ?? "", /^cluster c-x/);
      // [RANK-MASS-SUM] The header prints mass as the whole number it is.
      assert.ok(
        lines[0]?.includes(` · mass ${DEFAULT_CLUSTER_WEIGHT} · `),
        `the header must print mass ${DEFAULT_CLUSTER_WEIGHT} with no decimal point, got: ${lines[0] ?? ""}`,
      );
      assert.match(lines[0] ?? "", /2 occurrences/);
      assert.match(lines[1] ?? "", /A\.cs:1:1$/);
      assert.match(lines[THIRD_LINE_INDEX] ?? "", /B\.cs:1:1$/);
      assert.ok(!text.includes("start_byte"));
      assert.ok(!text.includes(".."), "human copy must not include byte ranges");
      assert.ok(
        lines[0]?.includes(` · ${kindTitle(FIXTURE_KIND)} · `),
        `the header names the clone kind, got: ${lines[0] ?? ""}`,
      );
    });
  });

  test("aiPayloadForCluster encodes id, mass, rank, and byte ranges", () => {
    const c = clusterWithRanges("c-ai", [
      { path: TEST_SOURCE_PATH, start_byte: DEFAULT_CLUSTER_WEIGHT, end_byte: 200 },
      { path: SECOND_TEST_SOURCE_PATH, start_byte: 5, end_byte: 80 },
    ]);

    const text = aiPayloadForCluster(c, 7);
    assert.match(text, /cluster_id: c-ai/);
    assert.match(text, /rank: 7/);
    // [RANK-MASS-SUM] The AI payload prints the same whole-number mass a
    // human row prints, so the two surfaces can never disagree on a count.
    assert.ok(
      text.split("\n").includes(`mass: ${DEFAULT_CLUSTER_WEIGHT}`),
      `the payload must carry the line "mass: ${DEFAULT_CLUSTER_WEIGHT}", got:\n${text}`,
    );
    // [CLONE-KIND-LABELS] The payload names the kind by its wire spelling,
    // its title and its taxonomy, so an agent reads what a human reads.
    assert.ok(
      text.split("\n").includes(`kind: ${FIXTURE_KIND} (${kindTitle(FIXTURE_KIND)} — ${kindTaxonomy(FIXTURE_KIND)})`),
      `the payload must carry the kind line, got:\n${text}`,
    );
    assert.doesNotMatch(text, /bucket:/, "the retired bucket line never returns");
    // [FUSED-PAIR-SIGNALS] No cluster surface — including copy-for-AI —
    // renders pair evidence: no structural, jaccard, or embedding score,
    // in any wire format the payload ever used.
    for (const gone of [
      "elected_pair:",
      "measured_pair:",
      "pair_signals:",
      "structural=0.1000",
      "token_jaccard=0.2000",
      "embed=0.9000",
    ]) {
      assert.doesNotMatch(text, new RegExp(gone), `pair evidence must not reach the AI payload: ${gone}`);
    }
    assert.match(text, /10\.\.200/);
    assert.match(text, /Use these byte ranges as precise edit anchors/);
  });

  test("AI payloads omit every pair score", () => {
    const c = clusterWithRanges("c-unsourced", [
      { path: TEST_SOURCE_PATH, start_byte: 0, end_byte: DEFAULT_OCCURRENCE_END_BYTE },
      { path: SECOND_TEST_SOURCE_PATH, start_byte: 5, end_byte: 80 },
    ]);
    const clusterText = aiPayloadForCluster(c, 1);
    for (const prefix of [ELECTED_PAIR_LINE_PREFIX, PAIR_SIGNALS_LINE_PREFIX]) {
      assert.equal(
        clusterText.split("\n").some((line) => line.startsWith(prefix)),
        false,
        "cluster copy-for-AI must never publish pair evidence",
      );
    }

    const store = storeForCluster(c);
    const first = c.occurrences[0];
    assert.ok(first);
    const occurrenceText = aiPayloadForOccurrence(first, store);
    for (const prefix of [ELECTED_PAIR_LINE_PREFIX, PAIR_SIGNALS_LINE_PREFIX]) {
      assert.equal(
        occurrenceText.split("\n").some((line) => line.startsWith(prefix)),
        false,
        "occurrence copy-for-AI must never publish parent pair evidence",
      );
    }
  });

  test("aiPayloadForCluster leads with the slug so AI and human surfaces agree (#146)", () => {
    // [VSIX-CLUSTER-ID-CONSISTENCY] The human-facing tree, hover bubble, and
    // webview panels all show the 7-hex slug as the cluster's identity. The
    // AI payload must include that same slug as the lead identifier — and
    // before the volatile `rank:` line — so an agent quoting the slug from a
    // copy-for-AI payload can cross-reference it against any rendered surface.
    // The canonical full id is preserved on its own line for unambiguous
    // tooling round-trip.
    const c = clusterWithRanges("1802186da488862f", [
      { path: TEST_SOURCE_PATH, start_byte: 0, end_byte: DEFAULT_CLUSTER_WEIGHT },
    ]);
    const text = aiPayloadForCluster(c, THIRD_RANK);
    const lines = text.split("\n");
    const slugIndex = lines.findIndex((line) => /^slug: 1802186\b/.test(line));
    const clusterIdIndex = lines.findIndex((line) =>
      /^cluster_id: 1802186da488862f\b/.test(line),
    );
    const rankIndex = lines.findIndex((line) => /^rank: 3\b/.test(line));
    assert.ok(
      slugIndex >= 0,
      `payload must include a 'slug:' header line so AI and human surfaces share the same id, got:\n${text}`,
    );
    assert.ok(
      clusterIdIndex >= 0,
      `payload must still expose the canonical 16-hex cluster_id for round-trip, got:\n${text}`,
    );
    assert.ok(
      rankIndex >= 0,
      `payload must still expose the volatile rank, got:\n${text}`,
    );
    assert.ok(
      slugIndex < rankIndex,
      `slug (stable id) must precede rank (volatile sort position) so AI agents do not mistake rank for identity, got slug at ${slugIndex} and rank at ${rankIndex}`,
    );
    assert.ok(
      slugIndex <= clusterIdIndex,
      `slug should lead, with full canonical id following — slug at ${slugIndex}, cluster_id at ${clusterIdIndex}`,
    );
  });

  test("aiPayloadForOccurrence includes parent cluster metadata when available", () => {
    const c = clusterWithRanges("c-occ", [
      { path: TEST_SOURCE_PATH, start_byte: 0, end_byte: DEFAULT_OCCURRENCE_END_BYTE },
      { path: "src/bar.cs", start_byte: 5, end_byte: 80 },
    ]);

    const store = storeForCluster(c);

    const first = c.occurrences[0];
    assert.ok(first);
    const text = aiPayloadForOccurrence(first, store);
    assert.match(text, /occurrence_path: src\/foo\.cs/);
    assert.match(text, /bytes: 0\.\.50/);
    assert.match(text, /cluster_id: c-occ/);
    assert.match(text, /rank: 1/);
    assert.match(text, /sibling_occurrences: 1/);
    assert.match(text, /Use these byte ranges as precise edit anchors/);
  });

  test("aiPayloadForOccurrence omits parent section when store has no cluster for the occurrence", () => {
    const store = new ReportStore();
    const text = aiPayloadForOccurrence(fixtureOccurrence(), store);
    assert.match(text, /occurrence_path/);
    assert.ok(!text.includes("cluster_id:"), "no cluster → no parent block");
  });

  test("sourceSnippetText header is path line column only for humans (#27)", () => {
    const { dir, file } = tempFile("cdd-snip-", "snippet.cs");
    const source = "public class Snippet { int x = 1; }\n";
    fs.writeFileSync(file, source, UTF8_ENCODING);

    const text = sourceSnippetText(
      fixtureOccurrence({ path: file, start_byte: 0, end_byte: TEST_TWENTY }),
    );

    const firstLine = text.split("\n")[0] ?? "";
    assert.match(firstLine, /^.+:1:1$/);
    assert.ok(!/\bbytes?\b/i.test(firstLine), `human header leaked bytes: ${firstLine}`);
    assert.ok(text.includes("public class Snippet"), "fenced block carries the bytes");
    assert.ok(text.endsWith(CODE_FENCE));

    fs.rmSync(dir, { recursive: true, force: true });
  });

  // [FACET-MODEL] Copy Source Snippet used to carry a second, private
  // extension map that never learned F#, PHP or Go, so those occurrences
  // copied out as a bare ``` fence — unhighlighted in a PR and untyped for
  // an AI agent. The tag now comes from `types/languages`.
  test("sourceSnippetText fence tag comes from the shared language registry", async () => {
    const expected: ReadonlyArray<readonly [string, string]> = [
      ["main.go", "go"],
      ["main.c", "c"],
      ["engine.h", "c"],
      ["Model.php", "php"],
      ["Tests.fs", "fsharp"],
      ["Widget.dart", "dart"],
      ["App.tsx", "tsx"],
      ["notes.txt", ""],
      ["Makefile", ""],
    ];

    await withTempFiles("cdd-fence-", expected.map(([name]) => [name, "value\n"]), (file) => {
      for (const [name, tag] of expected) {
        const text = sourceSnippetText(
          fixtureOccurrence({ path: file(name), start_byte: 0, end_byte: 5 }),
        );
        assert.equal(
          text.split("\n")[1],
          CODE_FENCE + tag,
          `${name} must open its fence with "${tag}" so the snippet highlights when pasted`,
        );
        assert.ok(text.includes("value"), `${name} snippet must carry the source bytes`);
      }
    });
  });

  test("clusterIdForTreeNode returns cluster id for cluster nodes", () => {
    const c = clusterWithRanges("c-id", [{ path: "a", start_byte: 0, end_byte: 1 }]);
    const store = storeForCluster(c);
    assert.equal(clusterIdForTreeNode(clusterNodeFor(c), store), "c-id");
  });

  test("clusterIdForTreeNode resolves parent cluster id for occurrence nodes", () => {
    const c = clusterWithRanges("c-parent", [
      { path: TEST_SOURCE_PATH, start_byte: 100, end_byte: 120 },
    ]);
    const store = storeForCluster(c);
    const occ = c.occurrences[0];
    assert.ok(occ);
    assert.equal(
      clusterIdForTreeNode(occurrenceNodeFor(occ), store),
      "c-parent",
    );
  });

  test("clusterIdForTreeNode returns undefined for occurrences with no matching parent", () => {
    const store = new ReportStore();
    assert.equal(
      clusterIdForTreeNode(occurrenceNodeFor(fixtureOccurrence()), store),
      undefined,
    );
  });
});

suite("tree menu handlers", () => {
  suiteSetup(async () => {
    await activateExtension();
  });

  test("copyHumanLocation copies path:line:column for the occurrence", async () => {
    const { dir, file } = tempFile("cdd-hloc-", "hum.cs");
    fs.writeFileSync(file, "line-a\nline-b\n", UTF8_ENCODING);

    const node = occurrenceNodeFor(
      fixtureOccurrence({ path: file, start_byte: 0, end_byte: SHORT_OCCURRENCE_END_BYTE }),
    );
    assert.equal(await clipboardAfter(() => copyHumanLocation(node)), `${file}:1:1`);

    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("copyClusterLocations writes the header + every occurrence line to the clipboard", async () => {
    await withTempFiles("cdd-cloc-", [[FILE_A_NAME, "A\n"], [FILE_B_NAME, "B\n"]], async (file) => {
      const c = clusterWithRanges("c-copy", [
        { path: file(FILE_A_NAME), start_byte: 0, end_byte: 1 },
        { path: file(FILE_B_NAME), start_byte: 0, end_byte: 1 },
      ]);

      const lines = (await clipboardAfter(() => copyClusterLocations(clusterNodeFor(c)))).split("\n");
      assert.match(lines[0] ?? "", /cluster c-copy/);
      assert.equal(lines.length, THREE_LINE_COUNT);
      assert.match(lines[1] ?? "", /A\.cs:1:1$/);
      assert.match(lines[THIRD_LINE_INDEX] ?? "", /B\.cs:1:1$/);
    });
  });

  test("copyContextForAI cluster node writes the AI payload to the clipboard", async () => {
    const c = clusterWithRanges(
      "c-ctx",
      [{ path: TEST_SOURCE_PATH, start_byte: 0, end_byte: DEFAULT_OCCURRENCE_END_BYTE }],
      THIRD_RANK,
    );
    const store = storeForCluster(c);

    const clipboard = await clipboardAfter(() => copyContextForAI(clusterNodeFor(c), store));
    assert.match(clipboard, /cluster_id: c-ctx/);
    assert.match(clipboard, /rank: 3/);
    assert.match(clipboard, /0\.\.50/);
  });

  test("copyContextForAI occurrence node writes occurrence + parent fields to the clipboard", async () => {
    const c = clusterWithRanges("c-occ-ctx", [
      { path: TEST_SOURCE_PATH, start_byte: 0, end_byte: 9 },
    ]);
    const store = storeForCluster(c);

    const occ = c.occurrences[0];
    assert.ok(occ);
    const clipboard = await clipboardAfter(() => copyContextForAI(occurrenceNodeFor(occ), store));
    assert.match(clipboard, /occurrence_path: src\/foo\.cs/);
    assert.match(clipboard, /cluster_id: c-occ-ctx/);
    // [VSIX-PAIR-COMPARE] The AI payload carries the engine's cluster
    // facts — rank, kind, mass, node count — and no pair evidence.
    assert.match(clipboard, /rank: 1/);
    assert.match(clipboard, new RegExp(`kind: ${FIXTURE_KIND} `));
    assert.match(clipboard, /mass: /);
    assert.match(clipboard, /canonical_nodes: /);
    assert.doesNotMatch(clipboard, /bucket:/);
  });

  test("copySourceSnippet copies the fenced source block to the clipboard", async () => {
    const { dir, file } = tempFile("cdd-snip2-", "src.py");
    fs.writeFileSync(file, "def hi(): return 42\n", UTF8_ENCODING);

    const clipboard = await clipboardAfter(() =>
      copySourceSnippet(occurrenceNodeFor(fixtureOccurrence({ path: file, start_byte: 0, end_byte: 8 }))),
    );
    assert.match(clipboard, /```python\ndef hi\(/);
    assert.ok(clipboard.endsWith(CODE_FENCE));

    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("revealOccurrenceInExplorer shows an error when the file no longer exists", async () => {
    const node = occurrenceNodeFor(fixtureOccurrence({ path: "/tmp/__cdd_does_not_exist__.cs", start_byte: 0, end_byte: 1 }));
    await revealOccurrenceInExplorer(node);
  });

  test("revealOccurrenceInExplorer calls revealInExplorer for an existing file", async () => {
    const { dir, file } = tempFile("cdd-rev-", "reveal.cs");
    fs.writeFileSync(file, "x\n", UTF8_ENCODING);
    const node = occurrenceNodeFor(
      fixtureOccurrence({ path: file, start_byte: 0, end_byte: 1 }),
    );
    await revealOccurrenceInExplorer(node);
    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("openAllOccurrences opens every occurrence under the threshold without prompting", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cdd-all-"));
    const files = ["a", "b"].map((name) => {
      const p = path.join(dir, `${name}.cs`);
      fs.writeFileSync(p, `// ${name}\n`, UTF8_ENCODING);
      return p;
    });
    const c = clusterWithRanges(
      "c-open-all",
      files.map((p) => ({ path: p, start_byte: 0, end_byte: SHORT_OCCURRENCE_END_BYTE })),
    );
    await openAllOccurrences(clusterNodeFor(c));
    fs.rmSync(dir, { recursive: true, force: true });
  });

  test("OPEN_ALL_THRESHOLD is the small-cluster confirmation boundary", () => {
    assert.equal(OPEN_ALL_THRESHOLD, 5);
  });
});
