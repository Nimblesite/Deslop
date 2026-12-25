// [PROOF-GUARD] [DECISION-PROOF-RATCHET] A Kani harness that Kani has not finished
// proves nothing yet. The ratchet marks it `pending`; these checks keep the proof
// guard's manifest and the documents from counting it as a proof all the same.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { manifestEntries } from "./condemned-proofs.mjs";

/** Documents that say what holds today, or what is still owed. */
const DOCUMENTS = ["docs/specs", "docs/plans", "site/src"];
const DOCUMENT_TYPES = [".md", ".njk"];
/** What a line that names a pending harness must also hold: the word, or an open task. */
const SAYS_PENDING = /\bpending\b|- \[ \]/i;

/** Whether `line` holds `name` as a whole word. */
function mentions(line, name) {
  return line.split(/[^A-Za-z0-9_]+/).includes(name);
}

/** Every line of the documents that names one of `pending` as if Kani had finished it. */
export function pendingCitations(root, pending, collect) {
  const present = DOCUMENTS.map((folder) => join(root, folder)).filter((folder) => existsSync(folder));
  const files = present.flatMap((folder) => DOCUMENT_TYPES.flatMap((type) => collect(folder, type)));
  return files.flatMap((file) =>
    readFileSync(file, "utf8")
      .split("\n")
      .flatMap((line, at) => pending
        .filter((name) => mentions(line, name) && !SAYS_PENDING.test(line))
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
