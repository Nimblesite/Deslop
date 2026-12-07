# Osprey Flutter cold scan, 7 December 2026

[PERF-FLUTTER-TODO-MEASURE] Two development binaries scanned the same archived Osprey Flutter source, commit `b599fb5d6aaaa9395e9c45dad8a47b44bfa71f42`, sequentially on macOS. Both ran with `--jobs 4 --no-incremental --embeddings off --notext --nohtml`. The reference includes diagnostic instrumentation. The host was running other workloads. Wall times are single observations.

| Binary | Binary SHA-256 | Wall seconds | User CPU seconds | System CPU seconds | Maximum RSS bytes |
|---|---|---:|---:|---:|---:|
| Reference prototype | `f00352ece54560b6e93ce9def3c58ccf36e1c01078f2501fc11179bd15428cf5` | 490.47 | 1052.49 | 32.55 | 2,342,797,312 |
| Candidate prototype | `46f2a9639607db398c2f7934a9b2fa903114b555d51f0a306a98d787b7a1b2ce` | 554.49 | 1075.62 | 41.63 | 2,389,852,160 |

Both scans finished. Their JSON reports match byte for byte (201,986,926 bytes, SHA-256 `c166045baa33b13055cf3db04b689b4347168c90a7dd513b5f1945bd8c7b7cd2`). These measurements compare prototypes assembled before the release branch split. They establish report equivalence on this checkout. The candidate took longer in this run.
