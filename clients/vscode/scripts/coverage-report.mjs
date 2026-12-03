// What both coverage collectors do once istanbul has mapped every file: write
// the summary, print the per-file table worst first, and refuse to pass when
// nothing was mapped. [VSIX-TESTING-COVERAGE]
//
// One copy, because both collectors once failed open the same way: a broken
// harness that mapped nothing still exited 0, and CI read that as coverage.

import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const SUMMARY_FILE = "coverage-summary.json";
const PERCENT_WIDTH = 6;
const ROW_INDENT = "  ";
const BROKEN_HARNESS_EXIT = 1;

/**
 * Writes `total`'s summary under `outDir`, prints each `[file, percent]` in
 * `perFile` worst first under `heading(count)`, and exits 1 — naming `what` —
 * when nothing was mapped.
 *
 * @param {string} outDir where `coverage-summary.json` is written
 * @param {{ toJSON: () => object }} total an istanbul coverage summary
 * @param {Array<[string, number]>} perFile each mapped file and its line percentage
 * @param {(count: number) => string} heading the table's title, given the file count
 * @param {string} what what was to be mapped, for the failure message
 */
export function publishCoverage(outDir, total, perFile, heading, what) {
  mkdirSync(outDir, { recursive: true });
  writeFileSync(resolve(outDir, SUMMARY_FILE), JSON.stringify({ total: total.toJSON() }, null, 2));

  perFile.sort((a, b) => a[1] - b[1]);
  console.log(`\n${heading(perFile.length)}`);
  for (const [file, pct] of perFile) {
    console.log(`${ROW_INDENT}${pct.toFixed(1).padStart(PERCENT_WIDTH)}%  ${file}`);
  }

  const pct = Number(total.toJSON().lines.pct);
  if (perFile.length === 0 || !Number.isFinite(pct)) {
    console.error(`FAIL: no ${what} was mapped — the harness is broken, not passing by default`);
    process.exit(BROKEN_HARNESS_EXIT);
  }
  console.log("");
}
