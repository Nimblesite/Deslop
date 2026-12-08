#!/usr/bin/env node
// [DECISION-ALLOCATOR] deslop runs on the system allocator. A replacement
// allocator crate anywhere in the resolved dependency graph fails the lint, so
// mimalloc (removed after 0.52.1) cannot come back unnoticed. Reads
// `cargo metadata` (structured JSON), never manifest text.
//
// Usage: node scripts/repository/allocator-gate.mjs [workspace]
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

import { repoRoot } from "../lib/repo-root.mjs";

/** Crates that replace the process allocator. */
export const REPLACEMENT_ALLOCATORS = new Set([
  "jemalloc-sys",
  "jemallocator",
  "libmimalloc-sys",
  "mimalloc",
  "snmalloc-rs",
  "snmalloc-sys",
  "tikv-jemalloc-sys",
  "tikv-jemallocator",
]);

/** Largest `cargo metadata` document read, in bytes. */
const METADATA_MAX_BYTES = 512 * 1024 * 1024;

/** Sorted, distinct replacement allocators named in a `cargo metadata` document. */
export const replacementAllocators = (metadata) =>
  [...new Set(metadata.packages.map((pkg) => pkg.name))]
    .filter((name) => REPLACEMENT_ALLOCATORS.has(name))
    .sort();

/** The committed (`--locked`) dependency graph of the workspace at `root`. */
export const workspaceMetadata = (root) =>
  JSON.parse(
    execFileSync("cargo", ["metadata", "--quiet", "--format-version", "1", "--locked"], {
      cwd: root,
      encoding: "utf8",
      maxBuffer: METADATA_MAX_BYTES,
    }),
  );

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const found = replacementAllocators(workspaceMetadata(process.argv[2] ?? repoRoot));
  if (found.length > 0) {
    console.error(`Replacement allocator in the dependency graph ([DECISION-ALLOCATOR]): ${found.join(", ")}`);
    process.exit(1);
  }
  console.log("==> System allocator only: no replacement allocator crate resolved");
}
