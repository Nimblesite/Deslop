// The one `cargo bench` wrapper the isolated benchmarks share: label the run,
// point it at its baseline, keep the JSON artifact, and fail loudly.
//
// Usage lives in README.md; each benchmark script is one call to `runBench`.

import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { spawnSync } from "node:child_process";

const ARTIFACT_DIRECTORY = "target/perf-artifacts";
const DEFAULT_LABEL = "run";
/** Every bench takes `<label> <repetitions> <baselineLabel>`; later positionals are its own. */
const SHARED_ARGUMENT_COUNT = 3;
const MAX_OUTPUT_BYTES = 20 * 1024 * 1024;

/**
 * Runs one `deslop-core` criterion bench and keeps its JSON under `target/perf-artifacts/`.
 *
 * @param {object} bench
 * @param {string} bench.bench the cargo bench target name
 * @param {string} bench.artifactStem the artifact's name before `-<label>.json`
 * @param {string} bench.defaultRepetitions
 * @param {string[]} [bench.extraDefaults] defaults for positionals after the shared three
 * @param {string[]} argv the command line after the script name
 */
export function runBench({ bench, artifactStem, defaultRepetitions, extraDefaults = [] }, argv) {
  const [label = DEFAULT_LABEL, repetitions = defaultRepetitions, baselineLabel] = argv;
  const extra = extraDefaults.map((fallback, index) => argv[index + SHARED_ARGUMENT_COUNT] ?? fallback);
  const artifact = resolve(ARTIFACT_DIRECTORY, `${artifactStem}-${label}.json`);
  const baseline = baselineLabel
    ? resolve(ARTIFACT_DIRECTORY, `${artifactStem}-${baselineLabel}.json`)
    : "";
  mkdirSync(ARTIFACT_DIRECTORY, { recursive: true });
  const result = spawnSync(
    "cargo",
    [
      "bench", "--quiet", "-p", "deslop-core", "--bench", bench, "--features", "benchmark", "--",
      label, repetitions, baseline, ...extra,
    ],
    { encoding: "utf8", maxBuffer: MAX_OUTPUT_BYTES },
  );
  if (result.status !== 0) {
    process.stderr.write(result.stderr);
    process.exit(result.status ?? 1);
  }
  JSON.parse(result.stdout);
  writeFileSync(artifact, result.stdout);
  process.stdout.write(result.stdout);
}
