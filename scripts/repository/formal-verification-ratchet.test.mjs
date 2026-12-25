// [FORMAL-VERIFICATION-RATCHET] Self-test for formal-verification-ratchet.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { repoRoot } from "../lib/repo-root.mjs";
import {
  auditLeanAxiomOutput,
  checkHarnessRss,
  checkMonotonicUpgrade,
  checkRatchet,
  kaniArgs,
  parseLeanStatementHashes,
  parsePeakRssMb,
} from "./formal-verification-ratchet.mjs";
import { condemnedProofs, loadMergeBaseRatchet } from "./condemned-proofs.mjs";
import { isPending } from "./pending-proofs.mjs";

function stageCopy() {
  const dir = mkdtempSync(join(tmpdir(), "deslop-fv-ratchet-"));
  for (const rel of [
    ".github/formal-verification-ratchet.json",
    ".github/workflows/ci.yml",
    "scripts/ci/install-tools.sh",
    "scripts/repository/proof-guard",
    "Makefile",
    "proofs",
    "crates/deslop-index/src",
  ]) {
    cpSync(join(repoRoot, rel), join(dir, rel), {
      recursive: true,
      filter: (path) => basename(path) !== ".lake",
    });
  }
  return dir;
}

test("[FORMAL-VERIFICATION-RATCHET] real repository passes ratchet", () => {
  const result = checkRatchet(repoRoot);
  assert.deepEqual(result.failures, []);
  assert.ok(result.leanCount >= 16);
  assert.ok(result.kaniCount >= 9);
});

test("[FORMAL-VERIFICATION-RATCHET] each live invariant remains a named proof obligation", () => {
  const dir = stageCopy();
  try {
    const verify = () => checkRatchet(dir, { checkMergeBase: false });
    const baseline = verify();
    assert.deepEqual(baseline.failures, []);
    rmSync(join(dir, "proofs/LiveInvariants.lean"));
    const mutated = verify();
    const obligations = [
      "active_edit_suffix_preserves_state", "active_edit_suffix_at_most_one_full_replace",
      "active_edit_suffix_length_le", "bounded_drain_respects_capacity",
      "carry_pairs_endpoints_live", "carry_pairs_length_le", "unchanged_centre_star_equals_full_restar",
      "baseline_diff_matches_full_report", "debounce_cap_prevents_starvation", "debounce_quiet_fires_when_idle",
    ];
    assert.equal(baseline.leanCount - mutated.leanCount, obligations.length);
    for (const name of obligations) assert.ok(mutated.failures.includes(`Missing ratcheted Lean theorem: ${name}`), name);
    assert.equal(mutated.kaniCount, baseline.kaniCount);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[LIVE-DELTA-HISTORY] removing the memory proof module fails both pinned obligations", () => {
  const dir = stageCopy();
  try {
    const expected = [
      "Missing ratcheted Lean theorem: history_payload_independent",
      "Missing ratcheted Lean theorem: history_reserved_bytes_bounded",
    ];
    const verify = () => checkRatchet(dir, { checkMergeBase: false }).failures
      .filter((message) => expected.includes(message));
    assert.deepEqual(verify(), []);
    rmSync(join(dir, "proofs/LiveHistory.lean"));
    assert.deepEqual(verify(), expected);
    rmSync(join(dir, "proofs/LiveDispatch.lean"));
    assert.ok(checkRatchet(dir, { checkMergeBase: false }).failures.includes(
      "Missing ratcheted Lean theorem: dispatch_bounded_ordered",
    ));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

function appendText(filePath, suffix) {
  writeFileSync(filePath, `${readFileSync(filePath, "utf8")}${suffix}`);
}

function assertFailuresContain(failures, fragments) {
  for (const fragment of fragments) {
    assert.ok(failures.some((msg) => msg.includes(fragment)), `expected failure matching ${fragment}`);
  }
}

test("[FORMAL-VERIFICATION-RATCHET] rejects sorry in Lean proof and missing Kani harness", () => {
  const dir = stageCopy();
  try {
    appendText(join(dir, "proofs/RecoveryIndex.lean"), "\ntheorem bad : True := by sorry\n");
    const kaniPath = join(dir, "crates/deslop-index/src/shard_order.rs");
    writeFileSync(kaniPath, readFileSync(kaniPath, "utf8").replace("map_chunks_preserves_order", "renamed_away"));
    assertFailuresContain(checkRatchet(dir, { checkMergeBase: false }).failures, [
      "sorry/admit",
      "map_chunks_preserves_order",
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[FORMAL-VERIFICATION-RATCHET] rejects sorryAx, custom axiom, or statement hash drift in axiom audit output", () => {
  const output = [
    "@DeslopProofs.good : ∀ n : Nat, n = n",
    "'DeslopProofs.good' depends on axioms: [propext, Quot.sound]",
    "@DeslopProofs.gutted : True",
    "'DeslopProofs.gutted' depends on axioms: [propext, sorryAx]",
  ].join("\n");
  const hashes = parseLeanStatementHashes(output);
  assert.ok(hashes.good && hashes.gutted);
  const failures = auditLeanAxiomOutput(
    output,
    ["good", "gutted"],
    ["propext", "Classical.choice", "Quot.sound"],
    { good: "0".repeat(64), gutted: hashes.gutted },
  );
  assertFailuresContain(failures, ["sorryAx", "statement hash changed"]);
});

test("[FORMAL-VERIFICATION-RATCHET] rejects drifted Lean pin, installer Kani pin, Kani installed past the installer, unpinned elan pipe, or Kani file hash drift", () => {
  const dir = stageCopy();
  try {
    writeFileSync(join(dir, "proofs/lean-toolchain"), "leanprover/lean4:v4.0.0\n");
    appendText(join(dir, ".github/workflows/ci.yml"), "\ncurl https://example/elan-init.sh | sh\n");
    const installer = join(dir, "scripts/ci/install-tools.sh");
    writeFileSync(installer, readFileSync(installer, "utf8").replace("KANI_VERSION=", "KANI_VERSION=9"));
    appendText(join(dir, "Makefile"), "\nstray:\n\tcargo install kani-verifier\n");
    appendText(join(dir, "crates/deslop-index/src/shard_order.rs"), "\n// tampered harness file\n");
    assertFailuresContain(checkRatchet(dir, { checkMergeBase: false }).failures, [
      "lean-toolchain",
      "elan-init.sh",
      "scripts/ci/install-tools.sh missing Kani pin",
      "Makefile must install Kani through",
      "kani_file_hashes",
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[FORMAL-VERIFICATION-RATCHET] fails when no merge-base ref resolves; distinguishes absent vs found at resolved base", () => {
  const missingRef = checkRatchet(repoRoot, { baseRefs: ["refs/heads/does-not-exist-99999"] });
  assert.ok(missingRef.failures.some((msg) => msg.includes("Cannot resolve git merge-base")));

  const dir = mkdtempSync(join(tmpdir(), "deslop-fv-git-"));
  try {
    const git = (...args) =>
      execFileSync("git", args, {
        cwd: dir,
        env: {
          ...process.env,
          GIT_AUTHOR_NAME: "Test",
          GIT_AUTHOR_EMAIL: "test@example.com",
          GIT_COMMITTER_NAME: "Test",
          GIT_COMMITTER_EMAIL: "test@example.com",
        },
        stdio: "ignore",
      });
    git("init", "-b", "main");
    writeFileSync(join(dir, "README.md"), "base\n");
    git("add", "README.md");
    git("commit", "-m", "base without ratchet");
    assert.equal(loadMergeBaseRatchet(dir, ["main"]).status, "absent");

    cpSync(join(repoRoot, ".github/formal-verification-ratchet.json"), join(dir, ".github/formal-verification-ratchet.json"), { recursive: true });
    git("add", ".github/formal-verification-ratchet.json");
    git("commit", "-m", "add ratchet");
    const found = loadMergeBaseRatchet(dir, ["main"]);
    assert.equal(found.status, "found");
    assert.ok(found.ratchet.min_lean_theorems >= 16);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[FORMAL-VERIFICATION-RATCHET] rejects string kani entries and runner budget overflow", () => {
  const dir = stageCopy();
  try {
    const jsonPath = join(dir, ".github/formal-verification-ratchet.json");
    const data = JSON.parse(readFileSync(jsonPath, "utf8"));
    data.kani_harnesses[0] = "legacy_string_entry";
    data.kani_harnesses[1].max_rss_mb = 7000;
    data.kani_harnesses[2].max_rss_mb = 7000;
    writeFileSync(jsonPath, JSON.stringify(data, null, 2));
    assertFailuresContain(checkRatchet(dir, { checkMergeBase: false }).failures, [
      "Invalid kani_harnesses entry",
      "runner budget",
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[FORMAL-VERIFICATION-RATCHET] monotonic merge-base check rejects drops, widened axioms, pin regressions, statement drift, and weakened RSS caps", () => {
  const base = {
    pins: { lean: "leanprover/lean4:v4.25.0", kani: "0.68.0" },
    allowed_lean_axioms: ["propext", "Classical.choice", "Quot.sound"],
    min_lean_theorems: 16,
    lean_theorems: ["a", "b"],
    lean_statement_hashes: { a: "aaa", b: "bbb" },
    min_kani_harnesses: 9,
    kani_harnesses: [{ name: "h1", domain: "d1", domain_bound: 64, max_rss_mb: 512 }],
  };
  const regressed = {
    pins: { lean: "leanprover/lean4:v4.24.0", kani: "0.67.0" },
    allowed_lean_axioms: ["propext", "Classical.choice", "Quot.sound", "customAx"],
    min_lean_theorems: 15,
    lean_theorems: ["a"],
    lean_statement_hashes: { a: "changed" },
    min_kani_harnesses: 8,
    kani_harnesses: [{ name: "h1", domain: "d1", domain_bound: 32, max_rss_mb: 1024 }],
  };
  assertFailuresContain(checkMonotonicUpgrade(base, regressed), [
    "min_lean_theorems",
    "Lean theorem removed",
    "statement hash changed vs merge-base",
    "allowed_lean_axioms widened",
    "Lean pin regressed",
    "Kani pin regressed",
    "max_rss_mb",
    "domain_bound shrank",
  ]);
});

test("[PROOF-GUARD] a theorem leaves the ratchet only after main has condemned its file", () => {
  const meta = { pins: { lean: "leanprover/lean4:v4.25.0", kani: "0.68.0" }, allowed_lean_axioms: [], min_kani_harnesses: 0, kani_harnesses: [] };
  const base = { ...meta, min_lean_theorems: 2, lean_theorems: ["tied", "untied"], lean_statement_hashes: { tied: "aaa", untied: "bbb" } };
  const burned = { ...meta, min_lean_theorems: 1, lean_theorems: ["tied"], lean_statement_hashes: { tied: "aaa" } };
  assert.deepEqual(checkMonotonicUpgrade(base, burned, new Set(["untied"])), []);
  assertFailuresContain(checkMonotonicUpgrade(base, burned), ["min_lean_theorems regressed: 1 < base 2", "removed vs merge-base: untied"]);
  const both = { ...burned, min_lean_theorems: 0, lean_theorems: [], lean_statement_hashes: {} };
  assertFailuresContain(checkMonotonicUpgrade(base, both, new Set(["untied"])), ["min_lean_theorems regressed: 0 < base 1", "removed vs merge-base: tied"]);
  const reworded = { ...base, lean_statement_hashes: { tied: "aaa", untied: "changed" } };
  assertFailuresContain(checkMonotonicUpgrade(base, reworded, new Set(["untied"])), ["untied statement hash changed"]);
});

test("[PROOF-GUARD] a condemned file frees no theorem that another file declares too", () => {
  const files = {
    "scripts/repository/proof-guard/manifest.txt": "Old.lean | condemned | a copy | 2027-01-08\nMath.lean | proves-source | src/Math.lean | proofs\n",
    "Old.lean": "theorem copied : True := trivial\ntheorem old : True := trivial\n",
    "Math.lean": "theorem copied : 1 + 1 = 2 := rfl\n",
  };
  assert.deepEqual([...condemnedProofs((path) => files[path])], ["old"]);
});

test("[PROOF-GUARD] one change cannot condemn a proof and delete it", () => {
  const dir = stageCopy();
  try {
    const git = (...args) => execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args], { cwd: dir, stdio: "ignore" });
    const manifest = join(dir, "scripts/repository/proof-guard/manifest.txt");
    const condemned = readFileSync(manifest, "utf8");
    writeFileSync(manifest, "# nothing is condemned yet\n");
    git("init", "-b", "main");
    git("add", "-A");
    git("commit", "-m", "tied");
    assert.equal(loadMergeBaseRatchet(dir, ["main"]).condemned.size, 0);
    writeFileSync(manifest, condemned);
    assert.equal(loadMergeBaseRatchet(dir, ["main"]).condemned.size, 0, "only what main condemned counts");
    git("commit", "-am", "condemn");
    const { condemned: names } = loadMergeBaseRatchet(dir, ["main"]);
    assert.ok(names.has("debounce_cap_prevents_starvation") && names.has("pigeonhole_prefix"), [...names].join());
    assert.equal(checkRatchet(dir, { baseRefs: ["main"] }).condemnedCount, names.size);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("[FORMAL-VERIFICATION-RATCHET] parses macOS/Linux peak RSS and rejects null/over-cap RSS", () => {
  assert.equal(parsePeakRssMb("  536870912  maximum resident set size\n"), 512);
  assert.equal(parsePeakRssMb("  Maximum resident set size (kbytes): 262144\n"), 256);
  assert.equal(parsePeakRssMb("no rss line"), null);
  const entry = { name: "h1", max_rss_mb: 512 };
  const gnuTime = (kb) => [
    "\tAverage total size (kbytes): 0",
    `\tMaximum resident set size (kbytes): ${kb}`,
    "\tAverage resident set size (kbytes): 0",
  ].join("\n");
  assert.equal(parsePeakRssMb(gnuTime(524288)), 512);
  assert.equal(checkHarnessRss(entry, parsePeakRssMb(gnuTime(524288))), null);
  assert.match(checkHarnessRss(entry, parsePeakRssMb(gnuTime(524289))), /513MB exceeded cap 512MB/);
  assert.match(checkHarnessRss(entry, parsePeakRssMb(gnuTime(0))), /failed to parse peak RSS/);
  assert.equal(parsePeakRssMb("123\n maximum resident set size"), null);
  assert.ok(checkHarnessRss(entry, null)?.includes("failed to parse peak RSS"));
  assert.ok(checkHarnessRss(entry, 600)?.includes("exceeded cap"));
  assert.equal(checkHarnessRss(entry, 512), null);
});

test("[LIVE-SCHEDULER-HEAP-PROVED] every Kani harness runs with the memory-leak check, handed to CBMC", () => {
  const args = kaniArgs("-l", "some_harness");
  assert.deepEqual(args.slice(0, 3), ["-l", "cargo", "kani"]);
  assert.equal(args[args.indexOf("--harness") + 1], "some_harness");
  assert.deepEqual(args.slice(-4), ["-Z", "unstable-options", "--cbmc-args", "--memory-leak-check"]);
});

test("[FORMAL-VERIFICATION-RATCHET] a verified harness never returns to pending, and a pending one must link its issue", () => {
  const harness = { name: "h1", domain: "d1", domain_bound: 4, max_rss_mb: 512 };
  const pending = { ...harness, status: "pending", issue: "https://github.com/Nimblesite/Deslop/issues/698" };
  const meta = { pins: { lean: "leanprover/lean4:v4.25.0", kani: "0.68.0" }, allowed_lean_axioms: [], min_lean_theorems: 1, lean_theorems: [], min_kani_harnesses: 1 };
  assert.equal(isPending(pending), true);
  assert.equal(isPending(harness), false);
  const downgraded = checkMonotonicUpgrade({ ...meta, kani_harnesses: [harness] }, { ...meta, kani_harnesses: [pending] });
  assert.ok(downgraded.some((msg) => msg.includes("went from verified back to pending")));
  assert.deepEqual(checkMonotonicUpgrade({ ...meta, kani_harnesses: [pending] }, { ...meta, kani_harnesses: [harness] }), []);
  const dir = stageCopy();
  try {
    const file = join(dir, ".github/formal-verification-ratchet.json");
    const data = JSON.parse(readFileSync(file, "utf8"));
    data.kani_harnesses[0].status = "pending";
    data.kani_harnesses[1].status = "skipped";
    writeFileSync(file, JSON.stringify(data, null, 2));
    const result = checkRatchet(dir);
    assert.ok(result.failures.some((msg) => msg.includes(`Pending Kani harness ${data.kani_harnesses[0].name} must link its tracking issue`)));
    assert.ok(result.failures.some((msg) => msg.includes(`${data.kani_harnesses[1].name} status must be absent`)));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
