#!/usr/bin/env node
// [FORMAL-VERIFICATION-RATCHET] Ensures Lean 4 proofs, Lean axioms, Kani
// harnesses, Kani RSS ceilings, and formal-verification toolchain pins only
// ever ratchet upward.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** Maximum concurrent Kani harnesses run by `make kani`. */
const MAX_PARALLEL_KANI = 2;
/** Combined RSS budget (MiB) for the two largest caps on a 16 GB CI runner. */
const RUNNER_PAIR_RSS_BUDGET_MB = 12_000;

/** Recursively collects files under `dir` matching `ext`. */
function collectFiles(dir, ext) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    if (entry === ".lake" || entry === "target") continue;
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) {
      out.push(...collectFiles(full, ext));
    } else if (full.endsWith(ext)) {
      out.push(full);
    }
  }
  return out;
}

/** Strips Lean line (`--`) and block (`/- ... -/`) comments before scanning. */
function stripLeanComments(source) {
  return source
    .replace(/\/-[\s\S]*?-\//g, " ")
    .replace(/--[^\n]*/g, " ");
}

/** Extracts Lean `theorem <name>` declarations from `proofs/*.lean`. */
function findLeanProofs(root) {
  const files = collectFiles(join(root, "proofs"), ".lean");
  const theorems = new Set();
  const sorryFiles = [];
  for (const file of files) {
    const cleaned = stripLeanComments(readFileSync(file, "utf8"));
    for (const match of cleaned.matchAll(/\btheorem\s+([A-Za-z_][A-Za-z0-9_']*)\b/g)) {
      theorems.add(match[1]);
    }
    if (/\b(sorry|admit)\b/.test(cleaned)) {
      sorryFiles.push(file);
    }
  }
  return { theorems, sorryFiles };
}

/** Extracts `#print axioms DeslopProofs.<name>` entries from `CheckAxioms.lean`. */
function findCheckAxiomsTheorems(source) {
  const out = new Set();
  for (const match of stripLeanComments(source).matchAll(/#print\s+axioms\s+DeslopProofs\.([A-Za-z_][A-Za-z0-9_']*)\b/g)) {
    out.add(match[1]);
  }
  return out;
}

/** Extracts `#[kani::proof]` harness names from `crates/deslop-index/src`. */
function findKaniHarnessesStatic(root) {
  const files = collectFiles(join(root, "crates/deslop-index/src"), ".rs");
  const harnesses = new Set();
  const pattern = /#\[kani::proof\](?:\s*#\[[^\]]+\])*\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\b/g;
  for (const file of files) {
    const source = readFileSync(file, "utf8");
    for (const match of source.matchAll(pattern)) {
      harnesses.add(match[1]);
    }
  }
  return harnesses;
}

/** Parses `proofs/CheckAxioms.lean` output and rejects any non-core axiom. */
export function auditLeanAxiomOutput(output, expectedTheorems, allowedAxioms) {
  const failures = [];
  const allowed = new Set(allowedAxioms);
  const seen = new Set();
  for (const line of output.split("\n")) {
    const noAxioms = line.match(/^'DeslopProofs\.([^']+)' does not depend on any axioms$/);
    if (noAxioms) {
      seen.add(noAxioms[1]);
      continue;
    }
    const withAxioms = line.match(/^'DeslopProofs\.([^']+)' depends on axioms: \[([^\]]*)\]$/);
    if (withAxioms) {
      const [, name, list] = withAxioms;
      seen.add(name);
      for (const axiom of list.split(",").map((s) => s.trim()).filter(Boolean)) {
        if (!allowed.has(axiom)) {
          failures.push(`Lean theorem ${name} uses forbidden axiom: ${axiom}`);
        }
      }
    }
  }
  for (const name of expectedTheorems) {
    if (!seen.has(name)) {
      failures.push(`proofs/CheckAxioms.lean did not audit ratcheted theorem: ${name}`);
    }
  }
  return failures;
}

/** Compares dotted numeric versions (`a >= b` returns `>= 0`). */
function compareSemver(a, b) {
  const parse = (str) => (str.match(/\d+/g) ?? []).map(Number);
  const pa = parse(a);
  const pb = parse(b);
  const len = Math.max(pa.length, pb.length);
  for (let i = 0; i < len; i += 1) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

/** Verifies `headRatchet` never weakens `baseRatchet` (monotonic merge-base check). */
export function checkMonotonicUpgrade(baseRatchet, headRatchet) {
  const failures = [];
  if (headRatchet.min_lean_theorems < baseRatchet.min_lean_theorems) {
    failures.push(`min_lean_theorems regressed: ${headRatchet.min_lean_theorems} < base ${baseRatchet.min_lean_theorems}`);
  }
  if (headRatchet.min_kani_harnesses < baseRatchet.min_kani_harnesses) {
    failures.push(`min_kani_harnesses regressed: ${headRatchet.min_kani_harnesses} < base ${baseRatchet.min_kani_harnesses}`);
  }
  const baseAxioms = new Set(baseRatchet.allowed_lean_axioms ?? []);
  for (const axiom of headRatchet.allowed_lean_axioms ?? []) {
    if (!baseAxioms.has(axiom)) {
      failures.push(`allowed_lean_axioms widened vs merge-base: ${axiom}`);
    }
  }
  if (baseRatchet.pins?.lean && compareSemver(headRatchet.pins.lean, baseRatchet.pins.lean) < 0) {
    failures.push(`Lean pin regressed vs merge-base: ${headRatchet.pins.lean} < ${baseRatchet.pins.lean}`);
  }
  if (baseRatchet.pins?.kani && compareSemver(headRatchet.pins.kani, baseRatchet.pins.kani) < 0) {
    failures.push(`Kani pin regressed vs merge-base: ${headRatchet.pins.kani} < ${baseRatchet.pins.kani}`);
  }
  const headLean = new Set(headRatchet.lean_theorems);
  for (const name of baseRatchet.lean_theorems) {
    if (!headLean.has(name)) {
      failures.push(`Ratcheted Lean theorem removed vs merge-base: ${name}`);
    }
  }
  const headKani = new Map(headRatchet.kani_harnesses.map((entry) => [entry.name, entry]));
  for (const entry of baseRatchet.kani_harnesses) {
    const current = headKani.get(entry.name);
    if (!current) {
      failures.push(`Ratcheted Kani harness removed vs merge-base: ${entry.name}`);
      continue;
    }
    if (typeof entry.max_rss_mb === "number" && current.max_rss_mb > entry.max_rss_mb) {
      failures.push(`Kani harness ${entry.name} max_rss_mb ceiling weakened: ${current.max_rss_mb} > base ${entry.max_rss_mb}`);
    }
    if (typeof entry.domain_bound === "number" && current.domain_bound < entry.domain_bound) {
      failures.push(`Kani harness ${entry.name} domain_bound shrank: ${current.domain_bound} < base ${entry.domain_bound}`);
    }
  }
  return failures;
}

/**
 * Resolves merge-base ratchet JSON. Fails loudly if no base ref resolves
 * (e.g. shallow CI clone); returns `{ status: "absent" }` ONLY when a base
 * commit resolved cleanly and did not yet contain the ratchet file.
 */
export function loadMergeBaseRatchet(root, baseRefs = ["origin/main", "main"]) {
  let resolvedBase = null;
  for (const ref of baseRefs) {
    try {
      const base = execFileSync("git", ["merge-base", "HEAD", ref], {
        cwd: root,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim();
      if (base) {
        resolvedBase = base;
        break;
      }
    } catch {
      // Try next base ref.
    }
  }
  if (!resolvedBase) {
    return { status: "no_base_ref" };
  }
  try {
    const raw = execFileSync("git", ["show", `${resolvedBase}:.github/formal-verification-ratchet.json`], {
      cwd: root,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
    return { status: "found", ratchet: JSON.parse(raw) };
  } catch {
    return { status: "absent", base: resolvedBase };
  }
}

/** Resolves `lake` binary path (PATH or `~/.elan/bin/lake`), or null if absent. */
function findLake() {
  try {
    execFileSync("lake", ["--version"], { stdio: "ignore" });
    return "lake";
  } catch {
    const home = process.env.HOME ?? "";
    const elan = join(home, ".elan", "bin", "lake");
    return existsSync(elan) ? elan : null;
  }
}

/** Parses peak RSS in MiB from `/usr/bin/time -l` (macOS) or `-v` (Linux). */
export function parsePeakRssMb(stderr) {
  const mac = stderr.match(/(\d+)\s+maximum resident set size/i);
  if (mac) return Math.ceil(Number(mac[1]) / (1024 * 1024));
  const linux = stderr.match(/Maximum resident set size \(kbytes\):\s*(\d+)/i);
  if (linux) return Math.ceil(Number(linux[1]) / 1024);
  return null;
}

/** Validates measured RSS against `entry.max_rss_mb`, failing loudly on null/unparsed. */
export function checkHarnessRss(entry, rssMb) {
  if (rssMb === null || !Number.isFinite(rssMb)) {
    return `Kani harness ${entry.name} failed to parse peak RSS from /usr/bin/time`;
  }
  if (rssMb > entry.max_rss_mb) {
    return `Kani harness ${entry.name} peak RSS ${rssMb}MB exceeded cap ${entry.max_rss_mb}MB`;
  }
  return null;
}

/** Checks formal verification ratchet and pins under `root`; returns failure strings. */
export function checkRatchet(root, options = {}) {
  const failures = [];
  const ratchet = JSON.parse(readFileSync(join(root, ".github/formal-verification-ratchet.json"), "utf8"));
  const { theorems, sorryFiles } = findLeanProofs(root);
  const harnesses = findKaniHarnessesStatic(root);

  for (const file of sorryFiles) {
    failures.push(`Lean proof contains forbidden sorry/admit: ${file}`);
  }
  const ratchetedLean = new Set(ratchet.lean_theorems);
  for (const name of ratchetedLean) {
    if (!theorems.has(name)) failures.push(`Missing ratcheted Lean theorem: ${name}`);
  }
  for (const name of theorems) {
    if (!ratchetedLean.has(name)) failures.push(`Unratcheted Lean theorem missing from JSON: ${name}`);
  }
  if (theorems.size < ratchet.min_lean_theorems) {
    failures.push(`Lean theorem count ${theorems.size} < ratchet floor ${ratchet.min_lean_theorems}`);
  }

  const checkAxiomsTheorems = findCheckAxiomsTheorems(readFileSync(join(root, "proofs/CheckAxioms.lean"), "utf8"));
  for (const name of ratchetedLean) {
    if (!checkAxiomsTheorems.has(name)) {
      failures.push(`proofs/CheckAxioms.lean missing #print axioms for ${name}`);
    }
  }
  for (const name of checkAxiomsTheorems) {
    if (!ratchetedLean.has(name)) {
      failures.push(`proofs/CheckAxioms.lean audits unratcheted theorem: ${name}`);
    }
  }

  const ratchetedKani = new Set();
  const caps = [];
  for (const entry of ratchet.kani_harnesses) {
    if (typeof entry !== "object" || entry === null || typeof entry.name !== "string") {
      failures.push(`Invalid kani_harnesses entry (must be object with name, domain, max_rss_mb): ${JSON.stringify(entry)}`);
      continue;
    }
    const { name } = entry;
    ratchetedKani.add(name);
    if (!harnesses.has(name)) failures.push(`Missing ratcheted Kani harness: ${name}`);
    if (!entry.domain || entry.domain.trim() === "") {
      failures.push(`Kani harness ${name} missing documented domain`);
    }
    if (typeof entry.domain_bound !== "number" || entry.domain_bound <= 0) {
      failures.push(`Kani harness ${name} missing positive numeric domain_bound`);
    }
    if (typeof entry.max_rss_mb !== "number" || entry.max_rss_mb <= 0) {
      failures.push(`Kani harness ${name} missing positive max_rss_mb ceiling`);
    } else {
      caps.push(entry.max_rss_mb);
    }
  }
  for (const name of harnesses) {
    if (!ratchetedKani.has(name)) failures.push(`Unratcheted Kani harness missing from JSON: ${name}`);
  }
  if (harnesses.size < ratchet.min_kani_harnesses) {
    failures.push(`Kani harness count ${harnesses.size} < ratchet floor ${ratchet.min_kani_harnesses}`);
  }
  caps.sort((a, b) => b - a);
  const topPairSum = caps.slice(0, MAX_PARALLEL_KANI).reduce((acc, v) => acc + v, 0);
  if (topPairSum > RUNNER_PAIR_RSS_BUDGET_MB) {
    failures.push(`Top ${MAX_PARALLEL_KANI} Kani max_rss_mb caps sum to ${topPairSum}MB > runner budget ${RUNNER_PAIR_RSS_BUDGET_MB}MB`);
  }

  const toolchain = readFileSync(join(root, "proofs/lean-toolchain"), "utf8").trim();
  if (toolchain !== ratchet.pins.lean) {
    failures.push(`proofs/lean-toolchain "${toolchain}" != pinned "${ratchet.pins.lean}"`);
  }

  const ciYaml = readFileSync(join(root, ".github/workflows/ci.yml"), "utf8");
  if (/elan-init\.sh/.test(ciYaml)) {
    failures.push(`.github/workflows/ci.yml must not pipe unpinned elan-init.sh`);
  }
  if (!/leanprover\/lean-action@[0-9a-f]{40}\b/.test(ciYaml)) {
    failures.push(`.github/workflows/ci.yml must pin leanprover/lean-action to a 40-char commit SHA`);
  }
  if (!ciYaml.includes(ratchet.pins.lean)) {
    failures.push(`.github/workflows/ci.yml missing Lean pin comment/reference "${ratchet.pins.lean}"`);
  }
  if (!ciYaml.includes(`kani-verifier --version ${ratchet.pins.kani}`)) {
    failures.push(`.github/workflows/ci.yml missing Kani pin "${ratchet.pins.kani}"`);
  }

  const devcontainer = JSON.parse(readFileSync(join(root, ".devcontainer/devcontainer.json"), "utf8"));
  const env = devcontainer.containerEnv ?? {};
  if (env.DESLOP_LEAN_TOOLCHAIN !== ratchet.pins.lean) {
    failures.push(`.devcontainer/devcontainer.json DESLOP_LEAN_TOOLCHAIN "${env.DESLOP_LEAN_TOOLCHAIN}" != "${ratchet.pins.lean}"`);
  }
  if (env.DESLOP_KANI_VERSION !== ratchet.pins.kani) {
    failures.push(`.devcontainer/devcontainer.json DESLOP_KANI_VERSION "${env.DESLOP_KANI_VERSION}" != "${ratchet.pins.kani}"`);
  }

  if (options.checkMergeBase !== false) {
    const baseResult = loadMergeBaseRatchet(root, options.baseRefs);
    if (baseResult.status === "no_base_ref") {
      failures.push("Cannot resolve git merge-base against origin/main or main (ensure fetch-depth: 0)");
    } else if (baseResult.status === "found") {
      failures.push(...checkMonotonicUpgrade(baseResult.ratchet, ratchet));
    }
  }

  if (options.runLeanAxioms) {
    const lake = findLake();
    if (!lake) {
      failures.push("Lean 4 (lake) not installed; cannot audit theorem axioms");
    } else {
      const output = execFileSync(lake, ["env", "lean", "CheckAxioms.lean"], {
        cwd: join(root, "proofs"),
        encoding: "utf8",
      });
      failures.push(...auditLeanAxiomOutput(output, ratchet.lean_theorems, ratchet.allowed_lean_axioms));
    }
  }

  return { failures, leanCount: theorems.size, kaniCount: harnesses.size, ratchet };
}

/** Verifies `cargo kani list --format json` matches ratcheted harnesses, then runs each with RSS caps. */
async function runKaniSuite(root, ratchet) {
  const kaniEnv = { ...process.env, RUSTFLAGS: "--cap-lints=warn" };
  const crateDir = join(root, "crates/deslop-index");
  const listFile = join(crateDir, "kani-list.json");
  try {
    execFileSync("cargo", ["kani", "list", "--format", "json"], { cwd: crateDir, env: kaniEnv, stdio: "inherit" });
    const listed = JSON.parse(readFileSync(listFile, "utf8"));
    const compilerHarnesses = new Set(
      Object.values(listed["standard-harnesses"] ?? {})
        .flat()
        .map((full) => full.split("::").pop()),
    );
    const expected = new Set(ratchet.kani_harnesses.map((entry) => entry.name));
    for (const name of expected) {
      if (!compilerHarnesses.has(name)) throw new Error(`cargo kani list missing ratcheted harness: ${name}`);
    }
    for (const name of compilerHarnesses) {
      if (!expected.has(name)) throw new Error(`cargo kani list found unratcheted harness: ${name}`);
    }
  } finally {
    rmSync(listFile, { force: true });
  }

  const timeFlag = process.platform === "darwin" ? "-l" : "-v";
  const queue = [...ratchet.kani_harnesses];
  const failures = [];

  const runOne = (entry) =>
    new Promise((resolveOne) => {
      const started = Date.now();
      const child = spawn(
        "/usr/bin/time",
        [timeFlag, "cargo", "kani", "--output-format=terse", "-p", "deslop-index", "--harness", entry.name],
        { cwd: root, env: kaniEnv },
      );
      let stdout = "";
      let stderr = "";
      let settled = false;
      const finish = () => {
        if (!settled) {
          settled = true;
          resolveOne();
        }
      };
      child.on("error", (err) => {
        failures.push(`Kani harness ${entry.name} failed to launch /usr/bin/time: ${err.message}`);
        finish();
      });
      child.stdout.on("data", (d) => { stdout += d.toString(); });
      child.stderr.on("data", (d) => { stderr += d.toString(); });
      child.on("close", (code) => {
        if (settled) return;
        const secs = ((Date.now() - started) / 1000).toFixed(2);
        const rssMb = parsePeakRssMb(stderr);
        const ok = code === 0 && stdout.includes("VERIFICATION:- SUCCESSFUL");
        if (!ok) {
          failures.push(`Kani harness FAILED: ${entry.name} (exit ${code})\n${stdout.slice(-600)}`);
        } else {
          const rssError = checkHarnessRss(entry, rssMb);
          if (rssError) {
            failures.push(rssError);
          } else {
            console.log(`  PASS ${entry.name} (${secs}s, peak RSS ${rssMb}MB / cap ${entry.max_rss_mb}MB)`);
          }
        }
        finish();
      });
    });

  await Promise.all(
    Array.from({ length: Math.min(MAX_PARALLEL_KANI, queue.length) }, async () => {
      while (queue.length > 0) {
        const next = queue.shift();
        if (next) await runOne(next);
      }
    }),
  );

  if (failures.length > 0) {
    console.error(`Kani verification failed:\n${failures.join("\n")}`);
    process.exit(1);
  }
  console.log(`==> Kani verification passed (${ratchet.kani_harnesses.length}/${ratchet.kani_harnesses.length} harnesses within RSS caps)`);
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
  const runLeanAxioms = process.argv.includes("--audit-axioms");
  const runKani = process.argv.includes("--run-kani");
  const { failures, leanCount, kaniCount, ratchet } = checkRatchet(root, { runLeanAxioms });
  if (failures.length > 0) {
    console.error(`Formal verification ratchet failed:\n  ${failures.join("\n  ")}`);
    process.exit(1);
  }
  if (runKani) {
    await runKaniSuite(root, ratchet);
  } else {
    console.log(`==> Formal verification ratchet passed (${leanCount} Lean theorems, ${kaniCount} Kani harnesses${runLeanAxioms ? ", axioms audited" : ""})`);
  }
}
