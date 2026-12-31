// [PROOF-GUARD] [DECISION-PROOF-RATCHET] A Kani harness that Kani has not finished
// proves nothing yet. The ratchet marks it `pending`; these checks keep the proof
// guard's manifest and the documents from counting it as a proof all the same.
//
// Run by itself it checks the documents alone, which needs no history and no build:
// the job of a website-only pull request, where `make lint` does not run, does that.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { manifestEntries, RATCHET } from "./condemned-proofs.mjs";

/** Documents that say what holds today, or what is still owed. */
const DOCUMENTS = ["docs/specs", "docs/plans", "site/src"];
const DOCUMENT_TYPES = [".md", ".njk"];
/** A line that is a task nobody has done yet. */
const OPEN_TASK = /^\s*[-*] \[ \]/;
/** What the clause that names a pending harness must also hold. */
const SAYS_PENDING = /\bpending\b/i;
/** Where one clause of a line ends and the next, which may be about something else, begins. */
const CLAUSE_END = /;|[.!?]\s|\b(?:but|while|whereas)\b/i;

/** Recursively collects files under `dir` matching `ext`, sorted deterministically. */
export function collectFiles(dir, ext) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    if (entry === ".lake" || entry === "target") continue;
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...collectFiles(full, ext));
    else if (full.endsWith(ext)) out.push(full);
  }
  return out.sort();
}

/** Whether a ratcheted harness is `pending`: in place and counted, but not finished by Kani. */
export function isPending(entry) {
  return entry?.status === "pending";
}

/** Whether `text` holds `name` as a whole word. */
function mentions(text, name) {
  return text.split(/[^A-Za-z0-9_]+/).includes(name);
}

/** Whether `line` names the pending harness `name` in a clause that does not say so. */
function citesAsProof(line, name) {
  return !OPEN_TASK.test(line)
    && line.split(CLAUSE_END).some((clause) => mentions(clause, name) && !SAYS_PENDING.test(clause));
}

/** Every line of the documents that names one of `pending` as if Kani had finished it. */
export function pendingCitations(root, pending) {
  const present = DOCUMENTS.map((folder) => join(root, folder)).filter((folder) => existsSync(folder));
  const files = present.flatMap((folder) => DOCUMENT_TYPES.flatMap((type) => collectFiles(folder, type)));
  return files.flatMap((file) =>
    readFileSync(file, "utf8")
      .split("\n")
      .flatMap((line, at) => pending
        .filter((name) => citesAsProof(line, name))
        .map((name) => `${file.slice(root.length + 1)}:${at + 1} cites ${name}, which Kani has not finished: say that it is pending`)),
  );
}

/** Every manifest line whose kind says more, or less, than Kani has finished in that file. */
export function misfiledHarnesses(manifest, harnessesByFile, pending) {
  return manifestEntries(manifest).flatMap(({ path, kind }) => {
    const harnesses = harnessesByFile[path] ?? [];
    const finished = harnesses.some((name) => !pending.includes(name));
    if (kind === "kani" && !finished) return [`${path} holds no harness Kani has finished: its kind is 'unfinished', not 'kani'`];
    if (kind === "unfinished" && finished) return [`${path} holds a harness Kani has finished: its kind is 'kani', not 'unfinished'`];
    return [];
  });
}

/** The names of the harnesses that the ratchet under `root` holds as pending. */
export function pendingHarnesses(root) {
  const ratchet = JSON.parse(readFileSync(join(root, RATCHET), "utf8"));
  return ratchet.kani_harnesses.filter(isPending).map((entry) => entry.name);
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const root = resolve(process.argv[2] ?? fileURLToPath(new URL("../..", import.meta.url)));
  const pending = pendingHarnesses(root);
  const failures = pendingCitations(root, pending);
  if (failures.length > 0) {
    console.error(`A document cites a harness that Kani has not finished:\n  ${failures.join("\n  ")}`);
    process.exit(1);
  }
  console.log(`==> No document cites one of the ${pending.length} pending Kani harnesses as a proof`);
}
