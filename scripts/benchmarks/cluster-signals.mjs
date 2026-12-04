// Ranked cluster signals: recreates the profiled 877-member exact group.
// Usage is in README.md.

import { runBench } from "./run-bench.mjs";

runBench(
  { bench: "cluster_signals", artifactStem: "cluster-signals", defaultRepetitions: "5" },
  process.argv.slice(2),
);
