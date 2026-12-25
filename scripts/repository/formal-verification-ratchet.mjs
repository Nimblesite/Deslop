#!/usr/bin/env node
// [FORMAL-VERIFICATION-RATCHET] Ensures Lean 4 proofs, Lean statements/axioms,
// Kani harnesses, harness file hashes, Kani RSS ceilings, and toolchain pins
// only ever ratchet upward.
import { createHash } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { condemnedProofs, loadMergeBaseRatchet, MANIFEST, stripLeanComments, theoremNames } from "./condemned-proofs.mjs";
import { misfiledHarnesses, pendingCitations } from "./pending-proofs.mjs";

/** Maximum concurrent Kani harnesses run by `make kani`. */
const MAX_PARALLEL_KANI = 2;
/** Combined RSS budget (MiB) for the two largest caps on a 16 GB CI runner. */
const RUNNER_PAIR_RSS_BUDGET_MB = 12_000;
/** Pattern matching `#[kani::proof]` harness declarations. */
const KANI_HARNESS_RE =
  /#\[kani::proof\](?:\s*#\[[^\]]+\])*\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\b/g;

/** Returns lowercase SHA-256 hex digest of UTF-8 `text`. */
export function sha256Hex(text) {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

/** Recursively collects files under `dir` matching `ext`, sorted deterministically. */
function collectFiles(dir, ext) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    if (entry === ".lake" || entry === "target") continue;
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...collectFiles(full, ext));
    else if (full.endsWith(ext)) out.push(full);
  }
  return out.sort();
}

/** Extracts Lean `theorem <name>` declarations and any `sorry`/`admit` files. */
function findLeanProofs(root) {
  const theorems = new Set();
  const sorryFiles = [];
  for (const file of collectFiles(join(root, "proofs"), ".lean")) {
    const source = readFileSync(file, "utf8");
    const cleaned = stripLeanComments(source);
    for (const name of theoremNames(source)) theorems.add(name);
    if (/\b(sorry|admit)\b/.test(cleaned)) sorryFiles.push(file);
  }
  return { theorems, sorryFiles };
}

/** Extracts theorem names matching `regex` from `CheckAxioms.lean`. */
function findCheckDirectiveTheorems(source, regex) {
  const out = new Set();
  for (const m of stripLeanComments(source).matchAll(regex)) out.add(m[1]);
  return out;
}

/** Extracts Kani harness names and SHA-256 hashes of every harness-bearing file. */
export function scanKaniFiles(root) {
  const harnesses = new Set();
  const byFile = {};
  const fileHashes = {};
  for (const file of collectFiles(join(root, "crates/deslop-index/src"), ".rs")) {
    const source = readFileSync(file, "utf8");
    const found = [...source.matchAll(KANI_HARNESS_RE)];
    if (found.length === 0) continue;
    for (const m of found) harnesses.add(m[1]);
    const rel = relative(root, file).replace(/\\/g, "/");
    fileHashes[rel] = sha256Hex(source);
    byFile[rel] = found.map((m) => m[1]);
  }
  return { harnesses, byFile, fileHashes };
}

/** Parses `#check @DeslopProofs.<name>` statements from `CheckAxioms.lean` output. */
export function parseLeanStatementHashes(output) {
  const statements = {};
  let currentName = null;
  let currentLines = [];
  const flush = () => {
    if (!currentName) return;
    const normalized = currentLines.join(" ").replace(/\s+/g, " ").trim();
    statements[currentName] = sha256Hex(normalized);
    currentName = null;
    currentLines = [];
  };
  for (const line of output.split("\n")) {
    const checkMatch = line.match(/^@?DeslopProofs\.([A-Za-z_][A-Za-z0-9_']*)\s*:(.*)$/);
    if (checkMatch) {
      flush();
      currentName = checkMatch[1];
      currentLines = [`${checkMatch[1]} :${checkMatch[2]}`];
    } else if (/^'DeslopProofs\./.test(line) || line.trim() === "") {
      flush();
    } else if (currentName) {
      currentLines.push(line);
    }
  }
  flush();
  return statements;
}

/** Parses `proofs/CheckAxioms.lean` output for forbidden axioms and statement drift. */
export function auditLeanAxiomOutput(output, expectedTheorems, allowedAxioms, expectedHashes = null) {
  const failures = [];
  const allowed = new Set(allowedAxioms);
  const seen = new Set();
  for (const line of output.split("\n")) {
    const noAx = line.match(/^'DeslopProofs\.([^']+)' does not depend on any axioms$/);
    if (noAx) {
      seen.add(noAx[1]);
      continue;
    }
    const withAx = line.match(/^'DeslopProofs\.([^']+)' depends on axioms: \[([^\]]*)\]$/);
    if (!withAx) continue;
    seen.add(withAx[1]);
    for (const ax of withAx[2].split(",").map((s) => s.trim()).filter(Boolean)) {
      if (!allowed.has(ax)) failures.push(`Lean theorem ${withAx[1]} uses forbidden axiom: ${ax}`);
    }
  }
  for (const name of expectedTheorems) {
    if (!seen.has(name)) failures.push(`proofs/CheckAxioms.lean did not audit ratcheted theorem: ${name}`);
  }
  if (expectedHashes) {
    const actual = parseLeanStatementHashes(output);
    for (const name of expectedTheorems) {
      if (!actual[name]) failures.push(`proofs/CheckAxioms.lean missing #check output for ${name}`);
      else if (actual[name] !== expectedHashes[name]) {
        failures.push(`Lean theorem ${name} statement hash changed (expected ${expectedHashes[name]}, got ${actual[name]})`);
      }
    }
  }
  return failures;
}

/** Compares dotted numeric versions (`a >= b` returns `>= 0`). */
function compareSemver(a, b) {
  const pa = (a.match(/\d+/g) ?? []).map(Number);
  const pb = (b.match(/\d+/g) ?? []).map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i += 1) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

/** Checks scalar counts, axioms, and toolchain pins never regress vs merge-base. */
function checkMonotonicMeta(base, head, floor, failures) {
  if (head.min_lean_theorems < floor) {
    failures.push(`min_lean_theorems regressed: ${head.min_lean_theorems} < base ${floor}`);
  }
  if (head.min_kani_harnesses < base.min_kani_harnesses) {
    failures.push(`min_kani_harnesses regressed: ${head.min_kani_harnesses} < base ${base.min_kani_harnesses}`);
  }
  const baseAxioms = new Set(base.allowed_lean_axioms ?? []);
  for (const ax of head.allowed_lean_axioms ?? []) {
    if (!baseAxioms.has(ax)) failures.push(`allowed_lean_axioms widened vs merge-base: ${ax}`);
  }
  for (const [key, label] of [["lean", "Lean"], ["kani", "Kani"]]) {
    if (base.pins?.[key] && compareSemver(head.pins[key], base.pins[key]) < 0) {
      failures.push(`${label} pin regressed vs merge-base: ${head.pins[key]} < ${base.pins[key]}`);
    }
  }
}

/**
 * A harness the verifier has not yet completed: kept in code and JSON, counted
 * toward the floor, skipped by `--run-kani`, and tracked by its `issue`.
 */
export function isPending(entry) {
  return entry?.status === "pending";
}

/**
 * Verifies `headRatchet` never weakens `baseRatchet` (monotonic merge-base check).
 * A theorem may leave only when the merge base already `condemned` its file as
 * tied to no shipped code ([PROOF-GUARD]), so no one change condemns and deletes.
 */
export function checkMonotonicUpgrade(baseRatchet, headRatchet, condemned = new Set()) {
  const failures = [];
  const headLean = new Set(headRatchet.lean_theorems);
  const gone = new Set(baseRatchet.lean_theorems.filter((name) => !headLean.has(name)));
  const burned = new Set([...gone].filter((name) => condemned.has(name)));
  checkMonotonicMeta(baseRatchet, headRatchet, baseRatchet.min_lean_theorems - burned.size, failures);
  for (const name of gone) {
    if (!burned.has(name)) failures.push(`Ratcheted Lean theorem removed vs merge-base: ${name}`);
  }
  for (const [name, baseHash] of Object.entries(baseRatchet.lean_statement_hashes ?? {})) {
    if (burned.has(name)) continue;
    const headHash = headRatchet.lean_statement_hashes?.[name];
    if (headHash !== baseHash) {
      failures.push(`Lean theorem ${name} statement hash changed vs merge-base (use a new theorem name for a new statement)`);
    }
  }
  const headKani = new Map(headRatchet.kani_harnesses.map((entry) => [entry.name, entry]));
  for (const entry of baseRatchet.kani_harnesses) {
    const cur = headKani.get(entry.name);
    if (!cur) {
      failures.push(`Ratcheted Kani harness removed vs merge-base: ${entry.name}`);
      continue;
    }
    if (typeof entry.max_rss_mb === "number" && cur.max_rss_mb > entry.max_rss_mb) {
      failures.push(`Kani harness ${entry.name} max_rss_mb ceiling weakened: ${cur.max_rss_mb} > base ${entry.max_rss_mb}`);
    }
    if (typeof entry.domain_bound === "number" && cur.domain_bound < entry.domain_bound) {
      failures.push(`Kani harness ${entry.name} domain_bound shrank: ${cur.domain_bound} < base ${entry.domain_bound}`);
    }
    if (!isPending(entry) && isPending(cur)) {
      failures.push(`Kani harness ${entry.name} went from verified back to pending vs merge-base`);
    }
  }
  return failures;
}

/** Resolves `lake` binary path (PATH or `~/.elan/bin/lake`), or null if absent. */
function findLake() {
  try {
    execFileSync("lake", ["--version"], { stdio: "ignore" });
    return "lake";
  } catch {
    const elan = join(process.env.HOME ?? "", ".elan", "bin", "lake");
    return existsSync(elan) ? elan : null;
  }
}

/** Parses peak RSS in MiB from `/usr/bin/time -l` (macOS) or `-v` (Linux). */
export function parsePeakRssMb(stderr) {
  const mac = stderr.match(/^[ \t]*(\d+)[ \t]+maximum resident set size[ \t]*\r?$/im);
  if (mac) return Math.ceil(Number(mac[1]) / (1024 * 1024));
  const linux = stderr.match(/^[ \t]*Maximum resident set size \(kbytes\):[ \t]*(\d+)[ \t]*\r?$/im);
  if (linux) return Math.ceil(Number(linux[1]) / 1024);
  return null;
}

/** Validates measured RSS against `entry.max_rss_mb`, failing loudly on null/unparsed. */
export function checkHarnessRss(entry, rssMb) {
  if (!Number.isFinite(rssMb) || rssMb <= 0) {
    return `Kani harness ${entry.name} failed to parse peak RSS from /usr/bin/time`;
  }
  if (rssMb > entry.max_rss_mb) {
    return `Kani harness ${entry.name} peak RSS ${rssMb}MB exceeded cap ${entry.max_rss_mb}MB`;
  }
  return null;
}

function checkRatchetSetAndFloor(actual, ratcheted, floor, label, failures) {
  for (const name of actual) {
    if (!ratcheted.has(name)) failures.push(`Unratcheted ${label} missing from JSON: ${name}`);
  }
  if (actual.size < floor) failures.push(`${label} count ${actual.size} < ratchet floor ${floor}`);
}

function isPositiveNumber(value) {
  return typeof value === "number" && value > 0;
}

/** Checks Lean theorem set, sorry absence, and `CheckAxioms.lean` coverage. */
function checkLeanSection(root, ratchet, theorems, sorryFiles, failures) {
  for (const file of sorryFiles) failures.push(`Lean proof contains forbidden sorry/admit: ${file}`);
  const ratcheted = new Set(ratchet.lean_theorems);
  for (const n of ratcheted) if (!theorems.has(n)) failures.push(`Missing ratcheted Lean theorem: ${n}`);
  checkRatchetSetAndFloor(theorems, ratcheted, ratchet.min_lean_theorems, "Lean theorem", failures);
  const src = readFileSync(join(root, "proofs/CheckAxioms.lean"), "utf8");
  const printed = findCheckDirectiveTheorems(src, /#print\s+axioms\s+DeslopProofs\.([A-Za-z_][A-Za-z0-9_']*)\b/g);
  const checked = findCheckDirectiveTheorems(src, /#check\s+@DeslopProofs\.([A-Za-z_][A-Za-z0-9_']*)\b/g);
  for (const n of ratcheted) {
    if (!printed.has(n)) failures.push(`proofs/CheckAxioms.lean missing #print axioms for ${n}`);
    if (!checked.has(n)) failures.push(`proofs/CheckAxioms.lean missing #check @DeslopProofs.${n}`);
    if (!ratchet.lean_statement_hashes?.[n]) failures.push(`Ratchet JSON missing lean_statement_hashes entry for ${n}`);
  }
  for (const n of printed) if (!ratcheted.has(n)) failures.push(`proofs/CheckAxioms.lean audits unratcheted theorem: ${n}`);
}

/** Checks Kani harness metadata, runner RSS pair budget, and harness file hashes. */
function checkKaniSection(ratchet, harnesses, fileHashes, failures) {
  const ratcheted = new Set();
  const caps = [];
  for (const entry of ratchet.kani_harnesses) {
    if (typeof entry !== "object" || entry === null || typeof entry.name !== "string") {
      failures.push(`Invalid kani_harnesses entry (must be object with name, domain, max_rss_mb): ${JSON.stringify(entry)}`);
      continue;
    }
    ratcheted.add(entry.name);
    if (!harnesses.has(entry.name)) failures.push(`Missing ratcheted Kani harness: ${entry.name}`);
    if (!entry.domain?.trim()) failures.push(`Kani harness ${entry.name} missing documented domain`);
    if (!isPositiveNumber(entry.domain_bound)) {
      failures.push(`Kani harness ${entry.name} missing positive numeric domain_bound`);
    }
    if (entry.status !== undefined && !isPending(entry)) {
      failures.push(`Kani harness ${entry.name} status must be absent (verified) or "pending"`);
    }
    if (isPending(entry) && !/^https:\/\/github\.com\/.+\/issues\/\d+$/.test(entry.issue ?? "")) {
      failures.push(`Pending Kani harness ${entry.name} must link its tracking issue`);
    }
    if (!isPositiveNumber(entry.max_rss_mb)) {
      failures.push(`Kani harness ${entry.name} missing positive max_rss_mb ceiling`);
    } else caps.push(entry.max_rss_mb);
  }
  checkRatchetSetAndFloor(harnesses, ratcheted, ratchet.min_kani_harnesses, "Kani harness", failures);
  const topPair = caps.sort((a, b) => b - a).slice(0, MAX_PARALLEL_KANI).reduce((a, b) => a + b, 0);
  if (topPair > RUNNER_PAIR_RSS_BUDGET_MB) {
    failures.push(`Top ${MAX_PARALLEL_KANI} Kani max_rss_mb caps sum to ${topPair}MB > runner budget ${RUNNER_PAIR_RSS_BUDGET_MB}MB`);
  }
  checkKaniFileHashes(ratchet.kani_file_hashes ?? {}, fileHashes, failures);
}

/** Verifies every Kani harness file's SHA-256 matches `ratchet.kani_file_hashes`. */
function checkKaniFileHashes(pinned, actual, failures) {
  for (const [rel, hash] of Object.entries(actual)) {
    if (!pinned[rel]) failures.push(`Ratchet JSON missing kani_file_hashes entry for ${rel}`);
    else if (pinned[rel] !== hash) {
      failures.push(`Kani harness file ${rel} changed without updating kani_file_hashes (expected ${pinned[rel]}, got ${hash})`);
    }
  }
  for (const rel of Object.keys(pinned)) {
    if (!actual[rel]) failures.push(`Ratchet JSON kani_file_hashes references missing/empty harness file: ${rel}`);
  }
}

/** The one script that names the Kani version CI, the dev container and `make setup` install. */
const INSTALL_TOOLS = "scripts/ci/install-tools.sh";

/** Checks the Lean and Kani version pins, and that nothing installs Kani past the shared script. */
function checkToolchainPins(root, ratchet, failures) {
  const toolchain = readFileSync(join(root, "proofs/lean-toolchain"), "utf8").trim();
  if (toolchain !== ratchet.pins.lean) failures.push(`proofs/lean-toolchain "${toolchain}" != pinned "${ratchet.pins.lean}"`);
  const ciYaml = readFileSync(join(root, ".github/workflows/ci.yml"), "utf8");
  if (/elan-init\.sh/.test(ciYaml)) failures.push(`.github/workflows/ci.yml must not pipe unpinned elan-init.sh`);
  if (!/leanprover\/lean-action@[0-9a-f]{40}\b/.test(ciYaml)) {
    failures.push(`.github/workflows/ci.yml must pin leanprover/lean-action to a 40-char commit SHA`);
  }
  if (!ciYaml.includes(ratchet.pins.lean)) failures.push(`.github/workflows/ci.yml missing Lean pin "${ratchet.pins.lean}"`);
  if (!ciYaml.includes(`kani-${ratchet.pins.kani}`)) failures.push(`.github/workflows/ci.yml Kani cache key missing pin "${ratchet.pins.kani}"`);
  const installer = readFileSync(join(root, INSTALL_TOOLS), "utf8").split("\n");
  if (!installer.includes(`KANI_VERSION=${ratchet.pins.kani}`)) failures.push(`${INSTALL_TOOLS} missing Kani pin "${ratchet.pins.kani}"`);
  for (const path of [".github/workflows/ci.yml", "Makefile"]) {
    if (readFileSync(join(root, path), "utf8").includes("kani-verifier")) failures.push(`${path} must install Kani through ${INSTALL_TOOLS}`);
  }
}

/** Runs `lake env lean CheckAxioms.lean` and audits axioms and statement hashes. */
function runLeanAxiomAudit(root, ratchet, failures) {
  const lake = findLake();
  if (!lake) {
    failures.push("Lean 4 (lake) not installed; cannot audit theorem axioms");
    return;
  }
  const output = execFileSync(lake, ["env", "lean", "CheckAxioms.lean"], {
    cwd: join(root, "proofs"),
    encoding: "utf8",
  });
  failures.push(
    ...auditLeanAxiomOutput(output, ratchet.lean_theorems, ratchet.allowed_lean_axioms, ratchet.lean_statement_hashes),
  );
}

/** Checks formal verification ratchet and pins under `root`; returns failure strings. */
export function checkRatchet(root, options = {}) {
  const failures = [];
  const ratchet = JSON.parse(readFileSync(join(root, ".github/formal-verification-ratchet.json"), "utf8"));
  const { theorems, sorryFiles } = findLeanProofs(root);
  const { harnesses, byFile, fileHashes } = scanKaniFiles(root);
  checkLeanSection(root, ratchet, theorems, sorryFiles, failures);
  checkKaniSection(ratchet, harnesses, fileHashes, failures);
  checkToolchainPins(root, ratchet, failures);
  if (options.checkMergeBase !== false) {
    const base = loadMergeBaseRatchet(root, options.baseRefs);
    if (base.status === "no_base_ref") failures.push("Cannot resolve git merge-base against origin/main or main (ensure fetch-depth: 0)");
    else if (base.status === "found") failures.push(...checkMonotonicUpgrade(base.ratchet, ratchet, base.condemned));
  }
  if (options.runLeanAxioms) runLeanAxiomAudit(root, ratchet, failures);
  // The proof guard reports a condemned file that is gone but still listed.
  const read = (path) => (existsSync(join(root, path)) ? readFileSync(join(root, path), "utf8") : "");
  const condemnedCount = condemnedProofs(read).size;
  const pending = ratchet.kani_harnesses.filter(isPending).map((entry) => entry.name);
  failures.push(...misfiledHarnesses(read(MANIFEST), byFile, pending), ...pendingCitations(root, pending, collectFiles));
  return { failures, leanCount: theorems.size, condemnedCount, kaniCount: harnesses.size, pendingCount: pending.length, ratchet };
}

/** Verifies `cargo kani list --format json` matches ratcheted harnesses exactly. */
function verifyKaniHarnessList(root, ratchet, kaniEnv) {
  const crateDir = join(root, "crates/deslop-index");
  const listFile = join(crateDir, "kani-list.json");
  try {
    execFileSync("cargo", ["kani", "list", "--format", "json"], { cwd: crateDir, env: kaniEnv, stdio: "inherit" });
    const listed = JSON.parse(readFileSync(listFile, "utf8"));
    const compiler = new Set(Object.values(listed["standard-harnesses"] ?? {}).flat().map((s) => s.split("::").pop()));
    const expected = new Set(ratchet.kani_harnesses.map((e) => e.name));
    for (const n of expected) if (!compiler.has(n)) throw new Error(`cargo kani list missing ratcheted harness: ${n}`);
    for (const n of compiler) if (!expected.has(n)) throw new Error(`cargo kani list found unratcheted harness: ${n}`);
  } finally {
    rmSync(listFile, { force: true });
  }
}

/**
 * The `/usr/bin/time` arguments that verify `name`. CBMC's memory-leak check
 * makes every harness also prove that each allocation it reaches is freed
 * ([LIVE-SCHEDULER-HEAP-PROVED]); everything after `--cbmc-args` goes to CBMC.
 */
export function kaniArgs(timeFlag, name) {
  return [
    timeFlag, "cargo", "kani", "--output-format=terse", "-p", "deslop-index", "--harness", name,
    "-Z", "unstable-options", "--cbmc-args", "--memory-leak-check",
  ];
}

/** Runs a single Kani harness under `/usr/bin/time` and checks its RSS ceiling. */
function runSingleKaniHarness(root, kaniEnv, timeFlag, entry, failures) {
  return new Promise((resolveOne) => {
    const started = Date.now();
    const child = spawn("/usr/bin/time", kaniArgs(timeFlag, entry.name), { cwd: root, env: kaniEnv });
    let stdout = "";
    let stderr = "";
    let settled = false;
    const finish = () => { if (!settled) { settled = true; resolveOne(); } };
    child.on("error", (err) => { failures.push(`Kani harness ${entry.name} failed to launch /usr/bin/time: ${err.message}`); finish(); });
    child.stdout.on("data", (d) => { stdout += d.toString(); });
    child.stderr.on("data", (d) => { stderr += d.toString(); });
    child.on("close", (code) => {
      if (settled) return;
      const secs = ((Date.now() - started) / 1000).toFixed(2);
      const rssMb = parsePeakRssMb(stderr);
      if (code !== 0 || !stdout.includes("VERIFICATION:- SUCCESSFUL")) {
        failures.push(`Kani harness FAILED: ${entry.name} (exit ${code})\n${stdout.slice(-600)}`);
      } else {
        const rssError = checkHarnessRss(entry, rssMb);
        if (rssError) failures.push(rssError);
        else console.log(`  PASS ${entry.name} (${secs}s, peak RSS ${rssMb}MB / cap ${entry.max_rss_mb}MB)`);
      }
      finish();
    });
  });
}

/** Runs the full Kani harness suite with bounded concurrency and per-harness RSS caps. */
async function runKaniSuite(root, ratchet) {
  const kaniEnv = { ...process.env, RUSTFLAGS: "--cap-lints=warn" };
  verifyKaniHarnessList(root, ratchet, kaniEnv);
  const timeFlag = process.platform === "darwin" ? "-l" : "-v";
  const queue = ratchet.kani_harnesses.filter((entry) => !isPending(entry));
  for (const entry of ratchet.kani_harnesses.filter(isPending)) {
    console.log(`  PENDING ${entry.name} (not yet verified: ${entry.issue})`);
  }
  const verified = queue.length;
  const failures = [];
  await Promise.all(
    Array.from({ length: Math.min(MAX_PARALLEL_KANI, queue.length) }, async () => {
      while (queue.length > 0) {
        const next = queue.shift();
        if (next) await runSingleKaniHarness(root, kaniEnv, timeFlag, next, failures);
      }
    }),
  );
  if (failures.length > 0) {
    console.error(`Kani verification failed:\n${failures.join("\n")}`);
    process.exit(1);
  }
  console.log(`==> Kani verification passed (${verified}/${ratchet.kani_harnesses.length} harnesses verified within RSS caps)`);
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
  const runLeanAxioms = process.argv.includes("--audit-axioms");
  const runKani = process.argv.includes("--run-kani");
  const { failures, leanCount, condemnedCount, kaniCount, pendingCount, ratchet } = checkRatchet(root, { runLeanAxioms });
  if (failures.length > 0) {
    console.error(`Formal verification ratchet failed:\n  ${failures.join("\n  ")}`);
    process.exit(1);
  }
  if (runKani) await runKaniSuite(root, ratchet);
  else {
    const lean = `${leanCount - condemnedCount} Lean theorems tied to shipped code, ${condemnedCount} condemned`;
    console.log(`==> Formal verification ratchet passed (${kaniCount} Kani harnesses, ${pendingCount} of them pending, ${lean}${runLeanAxioms ? ", axioms audited" : ""})`);
  }
}
