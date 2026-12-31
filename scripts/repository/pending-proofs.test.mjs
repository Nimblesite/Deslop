// [PROOF-GUARD] [DECISION-PROOF-RATCHET] Self-test for pending-proofs.mjs: a
// harness Kani has not finished is planted as a proof, and the check refuses it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { repoRoot } from "../lib/repo-root.mjs";
import { misfiledHarnesses, pendingHarnesses } from "./pending-proofs.mjs";

const CHECK = fileURLToPath(new URL("./pending-proofs.mjs", import.meta.url));
const RATCHET = {
  kani_harnesses: [
    { name: "segment_is_sound" },
    { name: "index_is_sound", status: "pending" },
    { name: "walk_is_sound", status: "pending" },
  ],
};

/** Runs the check on a repository that holds `document` at `path`. */
function check(path, document) {
  const root = mkdtempSync(join(tmpdir(), "deslop-pending-"));
  try {
    for (const [file, text] of [[".github/formal-verification-ratchet.json", JSON.stringify(RATCHET)], [path, document]]) {
      mkdirSync(dirname(join(root, file)), { recursive: true });
      writeFileSync(join(root, file), text);
    }
    const { status, stdout, stderr } = spawnSync(process.execPath, [CHECK, root], { encoding: "utf8" });
    return { status, stdout, stderr };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("[PROOF-GUARD] a document that cites a pending harness as a proof is refused", () => {
  const cited = [
    "Kani proves `index_is_sound`.",
    "Kani proves `index_is_sound`; the docs are pending.",
    "Kani proves `index_is_sound`. The docs are pending.",
    "Kani proves `index_is_sound`, but the docs are pending.",
    "Kani proves `index_is_sound` while `walk_is_sound` is pending.",
    "- [x] Kani proves `index_is_sound`.",
    "Kani proves `index_is_sound`; every box `- [ ]` is open work.",
  ];
  for (const line of cited) {
    for (const path of ["docs/specs/live.md", "docs/plans/index.md", "site/src/docs/proofs.njk"]) {
      const { status, stderr } = check(path, `# Index\n\n${line}\n`);
      assert.equal(status, 1, `${path}: ${line}`);
      assert.match(stderr, new RegExp(`${path}:3 cites index_is_sound, which Kani has not finished`));
      assert.doesNotMatch(stderr, /cites (walk|segment)_is_sound/, line);
    }
  }
});

test("[PROOF-GUARD] a document that says the harness is pending, or that it is a task, is accepted", () => {
  const honest = [
    "Pending, so not proof yet: `index_is_sound`, `walk_is_sound`.",
    "Kani proves `segment_is_sound`; `index_is_sound` is still pending.",
    "| `index_is_sound` | every admitted pair | pending |",
    "- [ ] Get Kani to finish `index_is_sound`.",
    "  * [ ] Get Kani to finish `walk_is_sound`.",
    "Kani proves `segment_is_sound`, and `reindex_is_sound_too` is another name.",
  ];
  const { status, stdout, stderr } = check("docs/specs/live.md", honest.join("\n"));
  assert.equal(status, 0, stderr);
  assert.match(stdout, /No document cites one of the 2 pending Kani harnesses as a proof/);
});

test("[PROOF-GUARD] a file's kind says exactly what Kani has finished in it", () => {
  const harnesses = { "a.rs": ["one", "two"], "b.rs": ["three"] };
  const manifest = (a, b) => `# files\na.rs | ${a} | Cargo.toml | kani\nb.rs | ${b} | Cargo.toml | kani\n`;
  assert.deepEqual(misfiledHarnesses(manifest("kani", "unfinished"), harnesses, ["two", "three"]), []);
  assert.deepEqual(misfiledHarnesses(manifest("kani", "kani"), harnesses, ["two", "three"]), [
    "b.rs holds no harness Kani has finished: its kind is 'unfinished', not 'kani'",
  ]);
  assert.deepEqual(misfiledHarnesses(manifest("unfinished", "unfinished"), harnesses, ["two", "three"]), [
    "a.rs holds a harness Kani has finished: its kind is 'kani', not 'unfinished'",
  ]);
});

test("[FORMAL-VERIFICATION-RATCHET] a change to any script that picks the harnesses runs the Kani job", () => {
  const workflow = readFileSync(join(repoRoot, ".github/workflows/ci.yml"), "utf8");
  const [, filter] = workflow.match(/grep -qE '([^']+)'; then\n\s+echo "fv=true"/);
  const ratchet = readFileSync(join(repoRoot, "scripts/repository/formal-verification-ratchet.mjs"), "utf8");
  const imported = [...ratchet.matchAll(/from "\.\/([^"]+)"/g)].map(([, file]) => file);
  assert.deepEqual(imported, ["condemned-proofs.mjs", "pending-proofs.mjs"]);
  for (const file of ["formal-verification-ratchet.mjs", "proof-guard.sh", ...imported]) {
    assert.match(`scripts/repository/${file}`, new RegExp(filter), file);
  }
  assert.doesNotMatch("scripts/repository/taxonomy-gate.sh", new RegExp(filter));
});

test("[PROOF-GUARD] the site job runs both document checks, because a site-only change skips the linters", () => {
  const workflow = readFileSync(join(repoRoot, ".github/workflows/ci.yml"), "utf8");
  const [, site] = workflow.split("\n  site:\n");
  const [job] = site.split(/\n  [a-z-]+:\n/);
  for (const script of ["proof-guard.sh", "pending-proofs.mjs"]) assert.ok(job.includes(`scripts/repository/${script}`), script);
  assert.ok(pendingHarnesses(repoRoot).length > 0, "this repository's own pending harnesses are read");
});
