// Unit: clone kind parity ([CLONE-KIND-LABELS], [CLONE-KIND-COLOR]). The
// engine owns the kind registry and folds every cluster's kind
// ([CLONE-KIND-FOLD]); the extension carries the titles and the paint so
// it can label and colour a cluster without a round trip. A drifted copy
// shows one word in the tree and another in the CLI, or paints one kind
// two colours across the editor and the HTML report. This suite holds
// every copy to what the bundled CLI renders: the wire labels its JSON and
// text reports carry, the titles and taxonomy names its HTML prints, the
// `--kind-*` colours its stylesheet declares, and the contributed
// `deslop.kind.*` theme colours the tree paints icons with.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";

import { scanWithBundledCli, stagedFixturePath, type ScannedFixture } from "../cli.helpers";
import { KIND_COLOR, KIND_THEME_COLOR } from "../../design";
import { CLUSTER_KINDS, kindChip, kindTaxonomy, kindTitle, type ClusterKind, type Severity } from "../../types/report";
import { extensionPackage } from "./package.helpers";

/** The class suffix the HTML report keys each kind's colour on —
 * `ClusterKind::labels().css_suffix` in the engine. */
const KIND_CSS_SUFFIX: Record<ClusterKind, string> = {
  identical: "identical",
  nearly_identical: "nearly-identical",
  same_behavior: "same-behavior",
  structural_only: "structural-only",
  loosely_similar: "loosely-similar",
};

/** The kinds the parity corpus must fold, so no HTML assertion can pass on
 * an empty report: the staged C# fixture is a renamed pair, the Rust pair
 * below is byte-identical, and the Osprey fixture repeats shapes. */
const IDENTICAL_KIND: ClusterKind = "identical";
const NEARLY_IDENTICAL_KIND: ClusterKind = "nearly_identical";
const SHAPE_ONLY_KIND: ClusterKind = "structural_only";
const CORPUS_KINDS: readonly ClusterKind[] = [IDENTICAL_KIND, NEARLY_IDENTICAL_KIND, SHAPE_ONLY_KIND];
/** Staged beside the C# fixture. */
const OSPREY_FIXTURE = "osprey-pairs";

/** Two byte-identical copies of one Rust function. Shaped around a `for`
 * loop over a slice so it can never join the C# pair's cluster. */
const IDENTICAL_RUST_FN = [
  "pub fn checksum(values: &[i64]) -> i64 {",
  "    let mut hash = 7;",
  "    for value in values {",
  "        hash = hash * 31 + value;",
  "        if hash > 1000000 {",
  "            hash %= 1000003;",
  "        }",
  "    }",
  "    hash",
  "}",
  "",
].join("\n");
const IDENTICAL_RUST_FILES = ["exact_a.rs", "exact_b.rs"] as const;
/** Low enough for the small Rust pair to clear the node floor. */
const MIN_NODES_ARGS = ["--min-nodes", "8"] as const;
const TEMP_DIR_PREFIX = "deslop-kind-parity-";
const THEME_COLOR_PREFIX = "deslop.kind.";
const CLI_TEXT_KIND_KEY = " kind=";
const RETIRED_NEUTRAL_TITLE = "Duplicate code";

/** [SEVERITY-DESLOP-MAP] The default diagnostic level for each category,
 * mirroring `ClusterKind::default_diagnostic_severity` in the engine. The
 * extension never recomputes severity — it publishes what the wire
 * carries — so this table is the only place a drift between the engine's
 * resolver and the settings manifest can be caught from the client side. */
const DEFAULT_SEVERITY: Record<ClusterKind, Severity> = {
  identical: "warning",
  nearly_identical: "warning",
  same_behavior: "information",
  loosely_similar: "information",
  structural_only: "none",
};

/** [SEVERITY-DIAGNOSTICS-STRUCTURAL-ONLY] The one category that is silent
 * by default, because it is not a clone. */
const SILENT_LEVEL: Severity = "none";

/** The staged fixtures plus the byte-identical Rust pair, in a scratch root. */
function parityCorpus(): string {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), TEMP_DIR_PREFIX));
  const fixture = stagedFixturePath();
  for (const source of [fixture, path.join(path.dirname(fixture), OSPREY_FIXTURE)]) {
    fs.cpSync(source, root, { recursive: true });
  }
  for (const file of IDENTICAL_RUST_FILES) {
    fs.writeFileSync(path.join(root, file), IDENTICAL_RUST_FN);
  }
  return root;
}

/** The card title the HTML report prints for a kind. */
function cardTitle(kind: ClusterKind): string {
  return `<h3 class="cluster-card__title" title="${kindTaxonomy(kind)}">${kindTitle(kind)}</h3>`;
}

/** The opening of the kind's collapsible group in the HTML report. Shape-only
 * is not a clone, so its group is greyed out and starts closed. */
function groupSummary(kind: ClusterKind): string {
  const state = kind === SHAPE_ONLY_KIND ? ' clone-group--excluded"' : '" open';
  return (
    `<details class="clone-group clone-group--${KIND_CSS_SUFFIX[kind]}${state}>` +
    `<summary title="${kindTaxonomy(kind)}">${kindTitle(kind)} — `
  );
}

/** The CSS variable the HTML report declares for a kind's colour. */
function cssColour(kind: ClusterKind): string {
  return `--kind-${KIND_CSS_SUFFIX[kind]}:${KIND_COLOR[kind]}`;
}

/** The text-report row for one cluster. */
function textRow(text: string, clusterId: string): string {
  const row = text.split("\n").find((line) => line.includes(`[${clusterId}]`));
  assert.ok(row, `the text report must print a row for ${clusterId}:\n${text}`);
  return row;
}

suite("clone kind parity with the engine", () => {
  let scanned: ScannedFixture;

  suiteSetup(() => {
    scanned = scanWithBundledCli(parityCorpus(), MIN_NODES_ARGS);
  });

  test("the corpus folds an identical, a renamed and a shape-only cluster, on wire labels the extension knows", () => {
    const kinds = new Set(scanned.clusters.map((cluster) => cluster.kind));
    for (const kind of CORPUS_KINDS) {
      assert.ok(kinds.has(kind), `the corpus must fold a ${kind} cluster: ${JSON.stringify(scanned.clusters)}`);
    }
    for (const kind of kinds) {
      assert.ok(CLUSTER_KINDS.includes(kind), `the engine folded a kind the extension cannot title: ${kind}`);
    }
  });

  test("every cluster carries the category's default diagnostic level, whatever its mass or rank", () => {
    // [SEVERITY-DESLOP-MAP] Severity follows the kind and nothing else.
    // [SEVERITY-MODEL] Mass and rank never select a diagnostic level, so
    // the heaviest and the lightest cluster of one kind must agree.
    const byKind = new Map<ClusterKind, Severity[]>();
    for (const cluster of scanned.clusters) {
      assert.equal(
        cluster.severity,
        DEFAULT_SEVERITY[cluster.kind],
        `${cluster.kind} must default to ${DEFAULT_SEVERITY[cluster.kind]}, got ${cluster.severity}`,
      );
      byKind.set(cluster.kind, [...(byKind.get(cluster.kind) ?? []), cluster.severity]);
    }
    assert.ok(byKind.size > 0, `the corpus must fold clusters: ${JSON.stringify(scanned.clusters)}`);
    for (const [kind, levels] of byKind) {
      assert.equal(new Set(levels).size, 1, `${kind} must publish one level across every rank: ${levels.join()}`);
    }
    const masses = scanned.clusters.map((cluster) => cluster.mass);
    assert.ok(Math.max(...masses) > 0, "a clone corpus must carry mass, or the rank-independence claim is vacuous");
    const silent = [...byKind].filter(([, levels]) => levels.includes(SILENT_LEVEL)).map(([kind]) => kind);
    assert.deepEqual(silent, [SHAPE_ONLY_KIND], "shape-only alone is silent by default, because it is not a clone");
  });

  test("the text report prints every cluster's wire label", () => {
    for (const cluster of scanned.clusters) {
      const row = textRow(scanned.text, cluster.id);
      assert.ok(
        row.endsWith(`${CLI_TEXT_KIND_KEY}${cluster.kind}`),
        `the row must close with the cluster's kind: ${row}`,
      );
    }
  });

  test("the HTML report titles and groups every cluster by the extension's words", () => {
    for (const cluster of scanned.clusters) {
      assert.ok(scanned.html.includes(cardTitle(cluster.kind)), `card title for ${cluster.kind} must render`);
      assert.ok(scanned.html.includes(groupSummary(cluster.kind)), `group for ${cluster.kind} must render`);
    }
    assert.ok(!scanned.html.includes(RETIRED_NEUTRAL_TITLE), "the neutral title is retired");
    assert.ok(!scanned.text.includes(RETIRED_NEUTRAL_TITLE), "the neutral title is retired");
  });

  test("the HTML report declares every kind colour the extension paints with", () => {
    for (const kind of CLUSTER_KINDS) {
      assert.ok(scanned.html.includes(cssColour(kind)), `${kind} must be painted ${KIND_COLOR[kind]} in the report`);
    }
  });

  test("package.json contributes every kind colour with the paint table's value", () => {
    const contributed = extensionPackage().contributes.colors.filter((colour) =>
      colour.id.startsWith(THEME_COLOR_PREFIX),
    );
    assert.equal(contributed.length, CLUSTER_KINDS.length, "one theme colour per kind, no strays");
    for (const kind of CLUSTER_KINDS) {
      const colour = contributed.find((candidate) => candidate.id === KIND_THEME_COLOR[kind]);
      assert.ok(colour, `${kind} must be contributed as ${KIND_THEME_COLOR[kind]}`);
      const defaults = Object.values(colour.defaults);
      assert.ok(defaults.length > 0, `${colour.id} must declare theme defaults`);
      for (const value of defaults) {
        assert.equal(value, KIND_COLOR[kind], `${colour.id} must default to the paint table's ${KIND_COLOR[kind]}`);
      }
      assert.ok(colour.description.startsWith(kindTitle(kind)), `${colour.id} must be described by its title`);
    }
  });
});

// [CLONE-KIND-LABELS] Human names and category order follow the shared spec.
const TYPE_I_CHIP = "Type I";
const TYPE_II_III_CHIP = "Type II / III";
const TYPE_III_CHIP = "Type III";
const TYPE_IV_CHIP = "Type IV";
const SHAPE_CHIP = "Shape";
const EXPECTED_KIND_LABELS: readonly (readonly [ClusterKind, string, string, string])[] = [
  ["identical", "Identical code", "Type-1 exact clone", TYPE_I_CHIP],
  ["nearly_identical", "Nearly identical code", "Type-2 / close Type-3 clone", TYPE_II_III_CHIP],
  ["loosely_similar", "Similar code", "Type-3 clone with larger edits", TYPE_III_CHIP],
  ["same_behavior", "Same behavior, different code", "Type-4 semantic clone", TYPE_IV_CHIP],
  ["structural_only", "Same shape, different content", "Informational non-clone", SHAPE_CHIP],
];
suite("clone category presentation", () => {
  test("category display order places informational shape matches last", () => {
    assert.deepEqual(CLUSTER_KINDS, EXPECTED_KIND_LABELS.map(([kind]) => kind));
  });
  for (const [kind, title, taxonomy, chip] of EXPECTED_KIND_LABELS) {
    test(kind, () => {
      assert.equal(kindTitle(kind), title);
      assert.equal(kindTaxonomy(kind), taxonomy);
      assert.equal(kindChip(kind), chip);
    });
  }
});
