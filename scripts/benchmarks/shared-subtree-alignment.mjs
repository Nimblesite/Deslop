// Shared-subtree alignment over `flat`, `chain`, `balanced` or `all` shapes.
// Usage is in README.md.

import { runBench } from "./run-bench.mjs";

runBench(
  {
    bench: "shared_subtree_alignment",
    artifactStem: "shared-subtree-alignment",
    defaultRepetitions: "100",
    extraDefaults: ["all"],
  },
  process.argv.slice(2),
);
