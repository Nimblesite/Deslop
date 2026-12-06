// System-allocator gate. [DECISION-ALLOCATOR]
//
// mimalloc's `override` sat under 0.52.1's thread churn when deslop-lsp held
// 4 GB at 100% CPU, and it was removed. These tests drive the real gate as a
// process: the workspace passes, a fixture workspace that resolves replacement
// allocators fails and names each one, and `make lint` runs the gate.
// Run with `node --test`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { repoRoot } from "../lib/repo-root.mjs";
import { recipeBlocks } from "../lib/makefile.mjs";
import { REPLACEMENT_ALLOCATORS } from "./allocator-gate.mjs";

/** The gate under test and the target that must run it. */
const GATE = "scripts/repository/allocator-gate.mjs";
const LINT_TARGET = "_ci-analyze";
/** Allocators planted in the fixture, in the order the gate must report them. */
const PLANTED = ["libmimalloc-sys", "mimalloc", "tikv-jemallocator"];
/** What the gate prints on success and on failure. */
const PASS_LINE = "System allocator only";
const FAIL_LINE = "Replacement allocator in the dependency graph";

/** Runs the gate against `workspace` (the repository when omitted). */
const runGate = (...workspace) =>
  spawnSync(process.execPath, [resolve(repoRoot, GATE), ...workspace], { encoding: "utf8" });

/** Writes a path-only crate named `name` under `root`, depending on `deps`. */
const writeCrate = (root, name, deps) => {
  mkdirSync(join(root, "src"), { recursive: true });
  const dependencies = deps.map((dep) => `${dep} = { path = "../${dep}" }`).join("\n");
  writeFileSync(
    join(root, "Cargo.toml"),
    `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\n${dependencies}\n`,
  );
  writeFileSync(join(root, "src", "lib.rs"), "");
};

/** A workspace whose `app` crate resolves every planted allocator offline. */
const fixtureWorkspace = () => {
  const root = mkdtempSync(join(tmpdir(), "allocator-gate-"));
  PLANTED.forEach((name) => writeCrate(join(root, name), name, []));
  writeCrate(join(root, "app"), "app", PLANTED);
  writeFileSync(join(root, "Cargo.toml"), `[workspace]\nmembers = ["app"]\nresolver = "2"\n`);
  const lock = spawnSync("cargo", ["generate-lockfile", "--offline"], { cwd: root, encoding: "utf8" });
  assert.equal(lock.status, 0, `fixture lockfile: ${lock.stderr}`);
  return root;
};

test("the workspace resolves no replacement allocator", () => {
  const run = runGate();
  assert.equal(run.status, 0, run.stderr);
  assert.ok(run.stdout.includes(PASS_LINE), run.stdout);
  assert.equal(run.stderr, "");
});

test("a workspace resolving replacement allocators fails and names each one", () => {
  const root = fixtureWorkspace();
  try {
    PLANTED.forEach((name) => assert.ok(REPLACEMENT_ALLOCATORS.has(name), `${name} must be banned`));
    const run = runGate(root);
    assert.equal(run.status, 1, run.stdout);
    assert.ok(run.stderr.includes(FAIL_LINE), run.stderr);
    assert.ok(run.stderr.includes(PLANTED.join(", ")), run.stderr);
    assert.ok(!run.stderr.includes("app"), `the workspace's own crate is not an allocator: ${run.stderr}`);
    assert.equal(run.stdout, "");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("make lint runs the gate", () => {
  const blocks = recipeBlocks(LINT_TARGET);
  assert.equal(blocks.length, 1, `the Makefile must declare exactly one \`${LINT_TARGET}\` recipe`);
  assert.ok(blocks[0].body.includes(`node ${GATE}`), `${LINT_TARGET} must run ${GATE}; an unrun gate defends nothing`);
});
