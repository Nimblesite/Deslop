// [PROOF-GUARD] [FORMAL-VERIFICATION-RATCHET] Which Lean theorems the proof guard's
// manifest condemns: their file says nothing about shipped code, so the ratchet
// lets them leave once `main` has condemned them, and counts none as a proof.
import { execFileSync } from "node:child_process";

export const MANIFEST = "scripts/repository/proof-guard/manifest.txt";
export const RATCHET = ".github/formal-verification-ratchet.json";
const CONDEMNED = "condemned";

/** Strips Lean line (`--`) and block (`/- ... -/`) comments before scanning. */
export function stripLeanComments(source) {
  return source.replace(/\/-[\s\S]*?-\//g, " ").replace(/--[^\n]*/g, " ");
}

/** The names of the theorems that Lean `source` declares. */
export function theoremNames(source) {
  const declared = stripLeanComments(source).matchAll(/\btheorem\s+([A-Za-z_][A-Za-z0-9_']*)\b/g);
  return [...declared].map(([, name]) => name);
}

/** The path and the kind on each line of the proof guard's `manifest`. */
export function manifestEntries(manifest) {
  return manifest
    .split("\n")
    .filter((line) => line.trim() !== "" && !line.trimStart().startsWith("#"))
    .map((line) => line.split("|").map((field) => field.trim()))
    .map(([path, kind]) => ({ path, kind }));
}

/**
 * The theorems that only condemned files declare, with `read` giving a repository
 * file's text. The ratchet knows a theorem by its name alone, so one that another
 * file declares too stays.
 */
export function condemnedProofs(read) {
  const lean = manifestEntries(read(MANIFEST)).filter(({ path }) => path.endsWith(".lean"));
  const declared = (files) => files.flatMap(({ path }) => theoremNames(read(path)));
  const kept = new Set(declared(lean.filter(({ kind }) => kind !== CONDEMNED)));
  return new Set(declared(lean.filter(({ kind }) => kind === CONDEMNED)).filter((name) => !kept.has(name)));
}

function git(root, args) {
  return execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
}

/** The first merge base of HEAD with one of `refs`, or undefined when none resolves. */
function mergeBase(root, refs) {
  for (const ref of refs) {
    try {
      return git(root, ["merge-base", "HEAD", ref]).trim();
    } catch {
      // Try the next ref.
    }
  }
  return undefined;
}

/** `condemnedProofs` at commit `base`: none when it predates the manifest. */
function condemnedAt(root, base) {
  const read = (path) => git(root, ["show", `${base}:${path}`]);
  const listed = git(root, ["ls-tree", "--name-only", base, "--", MANIFEST]).trim() !== "";
  return listed ? condemnedProofs(read) : new Set();
}

/** The ratchet JSON at commit `base`, or undefined when it has none. */
function ratchetAt(root, base) {
  try {
    return JSON.parse(git(root, ["show", `${base}:${RATCHET}`]));
  } catch {
    return undefined;
  }
}

/** Resolves merge-base ratchet JSON; fails loudly if no base ref resolves. */
export function loadMergeBaseRatchet(root, baseRefs = ["origin/main", "main"]) {
  const base = mergeBase(root, baseRefs);
  if (!base) return { status: "no_base_ref" };
  const ratchet = ratchetAt(root, base);
  return ratchet
    ? { status: "found", ratchet, condemned: condemnedAt(root, base) }
    : { status: "absent", base };
}
