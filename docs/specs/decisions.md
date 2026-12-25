# Decisions with fallback rules

### [DECISION-MIN-NODES] Minimum subtree size

Default `--min-nodes` = **30**. Subtrees below this threshold are excluded from fingerprinting, clustering, and embedding. Rationale: smaller subtrees (`return x;`, single-statement blocks) are noise and dominate the report.

**Tuning procedure** (run once per release cycle against at least three real-world C# repos — production backend, test-heavy library, generated-code-heavy repo):

1. Run with `--min-nodes` at each of `{15, 20, 25, 30, 40, 50}`. Save the JSON reports.
2. For each run, inspect the top-20 clusters by `mass`. Record whether each reported component is genuine duplication, noise, or uncertain without assigning a pair classification to the component.
   - **Signal** — a real duplication a reasonable reviewer would want to deduplicate.
   - **Noise** — boilerplate (single-statement clones, trivial getters, default `ToString` overrides, test-only assertions repeated across many tests).
3. The best default maximises **signal-in-top-20 / 20** across the three corpora. Break ties by picking the lower `--min-nodes` (better Type-3 recall).
4. Also check `clusters.len()` and the `cache_stats.misses` runtime — a default that produces >10 000 clusters or >3x the runtime of the next tier is hostile to the CLI workflow regardless of precision.
5. If the chosen default changes, bump the default in `crates/deslop/src/main.rs`, note the corpus and date in this decision, and re-run `tests/cli/` — several fixture-driven tests hard-code `--min-nodes` in their arg strings and will need their values revisited.

**Guardrails** (apply to any ship, with or without a tuning run):

- Never ship a default below **15** (catches fragment-level noise that overwhelms readers) or above **60** (misses entire short methods).
- Always keep the flag user-overridable; document it in `--help`.
- Publish the tuning corpus signature (repo, commit, LOC, language mix) next to any default change so the decision is reproducible.

### [DECISION-CROSS-LANGUAGE] Cross-language clones

Supported but opt-in. The normalization format is identical across languages, so the candidate union can compare fingerprints from different parser language ids without a second pipeline. However, the default user workflow is same-language refactoring, and mixed-language matches are often ports, generated clients, or syntax scaffolding rather than extractable duplication.

Default: cross-language comparison is disabled via [CONFIG-CROSS-LANGUAGE]. Users may enable it for audit scenarios, but the pipeline must not add heuristics, mappings, or type-system bridges until cross-language clone detection becomes an explicit feature goal.

### [DECISION-TYPE3-TWO-PASS] Type-3 recall via AST sibling-extension + token LSH

Ship both passes. Sibling-extension runs first because it is cheaper and produces byte-range-accurate matches. Token LSH runs second and surfaces Type-3 candidates whose structure diverged too far for sibling-extension. Fallback rule: if the LSH pass contributes fewer than 5% additional clusters on three consecutive representative corpora (measured in a calibration run), mark it as a future removal candidate and raise the issue — do not silently disable it.

### [DECISION-LITERALS] Literal & constant duplication is a first-class finding family

**Why it was missing.** The original research grounding sampled one lineage — academic fragment-clone detection (Baxter, Chilowicz, SourcererCC, NiCad, Roy/Cordy Type-1..4) — whose unit of analysis is the code fragment. Duplicate-literal findings live in a parallel industrial lineage (PMD `AvoidDuplicateLiterals`, SonarSource S1192/S109, Checkstyle `MagicNumber`, ESLint `no-magic-numbers`, goconst) that the landscape survey in [comparison.md](comparison.md) never sampled. Two pipeline mechanisms then made literals structurally undetectable, each sufficient alone: [PIPELINE-NORMALIZE-AST] rewrites every literal to `__literal__` before any fingerprint exists, and [DECISION-MIN-NODES] floors fingerprinting at 30 nodes while a literal is a 1-node leaf. The exclusion was an inherited blind spot, never a recorded decision — this file held exactly three decisions and zero mention of literals — and the blind spot was reinforced every time literal-driven repetition leaked through and was answered with a suppression (`data` demotion, structural-only demotion, the #61→#169 cluster-filter lineage), encoding "literal repetition = false positive" instead of "missing finding family".

**The decision.** Ship the value-level family per [literals.md](literals.md): capture literal identity as a side-channel during the existing walk (never weaken the `__literal__` collapse — Type-2 depends on it), classify **outside** Type-1..4 via the category axis ([CLONE-CATEGORY-REGISTRY](taxonomy.md#clone-category-registry-other-finding-kinds)), and keep [DECISION-MIN-NODES] intact for fragment clones with this family as the documented carve-out (size floors guard structural matching, not value indexing — micro-clone literature shows sub-floor fragments carry *more* maintenance burden, not less).

**Evidence-pinned defaults** (sources in [reading-list.md](reading-list.md#read-list-literals)): duplicate **strings** ship on by default (S1192 is the only literal rule any major vendor enables by default, across four languages incl. Dart); magic **numbers** ship opt-in (unanimous vendor verdict: S109 in no default profile, ESLint rule frozen, clippy's standing refusal, go-mnd opt-in); string threshold 3 occurrences / 5 content chars (Sonar + goconst; PMD's 4 is the outlier); numeric ignore set `{-1, 0, 1, 2}` ∪ `{0.0, 1.0}` (the convergent core of every shipping allowlist); constant-drift ranking grounding is **transferred by inference** from Engler SOSP 2001 / CP-Miner / Juergens ICSE 2009 — no direct study of named-constant divergence exists. Defaults only ship enabled while the [LITERAL-CENSUS] gate holds; the census numbers are recorded here.

**Census tuning procedure** (mirrors the [DECISION-MIN-NODES] procedure): run with default config over the reference corpora (this repository's crates + the multi-language fixture corpus); classify each literal finding kind's top 20 results as signal or noise; adjust the [LITERAL-NOISE] floors and ignore sets and re-run until the [LITERAL-CENSUS] bound holds; record the corpus signature (repo, commit, LOC, language mix) and per-category counts next to this decision so the calibration is reproducible.

### [DECISION-MCP-SURFACE] Seven core MCP analysis tools

> **Status: ⏳ Wholesale cutover.** The target contract is the seven-tool core analysis surface in [MCP-TOOLS]. The retired twelve-tool analysis-query surface is not a compatibility mode.

The old surface grew by accretion: overlapping report slicers and duplicate path-scoped calls exposed the same analysis through incompatible shapes. The replacement is exactly `find-similar`, `duplicates`, `compare-pair`, `cluster-by-id`, `rescan`, `session`, and `schema-doc`. `duplicates` owns cluster queries, while `compare-pair` is the only route to exact-endpoint admission evidence. Cluster filters cover cluster-owned language, path, canonical extent, and configured diagnostic severity; pair classification and literal finding kind never enter that filter block. Refactor tools specified by [AUTOFIX-MERGE-MCP] and [AUTOFIX-EXTRACT-AI-MCP-TOOLS] remain orthogonal and do not create alternate report or pair-evidence paths. There is no fallback surface.

### [DECISION-ALLOCATOR] `deslop-lsp` runs on the system allocator

**Decided 2026-12-07 (updated 2026-12-09):** mimalloc is removed. The owner's rule allows a custom allocator only when performance needs one, and the measurement below (plus the 14-release bisect v0.43–v0.52.2) shows it does not — mimalloc releases v0.47–v0.52.1 stranded 196–283 MiB of physical pages after corpus withdrawal. On macOS, Darwin's default `xzone` system allocator also defers returning empty `MALLOC_SMALL`/`MALLOC_LARGE` segments unless `MallocSpaceEfficient=1` is active; `deslop-lsp` therefore enables `MallocSpaceEfficient=1` via in-place `exec` at stdio startup when unset ([LIVE-SCHEDULER-HEAP-RETURN]), keeping the system allocator with zero replacement allocator crates while returning empty segments immediately to the OS.

**Measured on 0.52.0** with `scripts/reports/lsp_footprint.py`: nine saved edits on a 5,193-file corpus, two runs per allocator.

| | Footprint after edit 9 | Peak | Live heap after each pass |
|---|---|---|---|
| system allocator | 1.9–2.1 GB | 2.1 GB | 712–736 MiB (one sample 1,214 MiB) |
| mimalloc | 1.6–1.7 GB | 1.8–1.9 GB | not readable |

mimalloc also had costs. Its `override` feature routed every C `tree-sitter` allocation in the process through it, and it keeps a heap per thread. 0.52.1 spawned fresh worker threads for every copy-recovery batch, and was seen holding 4 GB at 100% CPU while it did. The raw runs are in `docs/reports/lsp-footprint.md`.

A large footprint is fixed by shrinking what a pass holds ([LIVE-SCHEDULER-HEAP-PASS-PEAK], [LIVE-SCHEDULER-MEMORY-CEILING]), never by swapping the allocator.

**Enforced by** `scripts/repository/allocator-gate.mjs`, which `make lint` runs: it reads the locked dependency graph from `cargo metadata` and fails when a replacement allocator crate (mimalloc, jemalloc, snmalloc and their `-sys` crates) resolves anywhere in it.

### [DECISION-PAIRWISE-BOUND] No stage compares every pair of a group the input sizes

**Decided 2026-12-07**, after `deslop-lsp` 0.52.1 sat at 100% CPU for over 28 minutes on generated icon tables. Copy recovery had 1,006,170,115 pairs in reach, and the edited-copy split ran about 250M set intersections on one 8,467-row table. Both compared every pair of a group whose size the scanned repository decides.

A stage that compares members pairwise, over a group no named constant caps, must do all three:

- reach its candidates through an index whose keys every admissible pair shares ([DECISION-INDEX-EXACT]);
- log a deterministic count of the comparisons it made (`comparisons`, `probed`) at the stage's exit;
- have a test that generates a large table and asserts that count against a bound linear in the members.

Where a worst case stays quadratic, the spec for that stage states it and pins its witness count, as [CLONE-NOISE-DATA-ROWS-COPY-SPLIT] does. Tests assert counters, never elapsed time.

### [DECISION-MEMBER-WALK] A member never pays for the rows around it

**Decided 2026-12-07.** With copy recovery fixed, the same icon table still held the noise split for over five minutes: the data-row filter walked from the file root for every member, and the class holding 8,825 icons has about 26,000 children. tree-sitter reaches a child only by stepping over the children before it, so each of 8,400 members stepped over thousands of rows, in every stage that asked.

What a filter reads about a member is fixed by the file and the member's byte range, so:

- a child walk bounded by a range seeks to the range inside tree-sitter (`ast::named_children_touching`) and never lists every child of a wide parent;
- what a filter reads from the whole file is read once per file and looked up by byte range: a member's string literals are a binary search in the file's own list. The list outlives the tree it was read from, and a cluster holds one tree per file for all of its members. A table whose files outgrow the tree budget evicts each tree while its rows are still being read; a list dropped with the tree was rebuilt by a whole-file walk for every row, and at half the budget the Flutter scan never left the noise split;
- a verdict that depends only on the member's range is remembered per range, under a cap, in the report's `ParseCache`.

None of this changes an answer. `the_seeking_walk_agrees_for_every_range_of_a_dart_class` checks the seek against the full walk for every byte range on every node, and the scan's report on the icon tables is byte-identical before and after. `string_spans_stay_remembered_after_their_tree_is_evicted` and `a_file_is_walked_for_its_strings_once_without_a_resident_tree` count the walks.

### [DECISION-INDEX-EXACT] An index may skip only the pairs the full check would reject

**Decided 2026-12-07.** Speed is never bought with accuracy. An index that replaces an all-pairs loop is a necessary condition only: the original predicate still judges every candidate, and the output has the same members in the same order as the pairwise algorithm. ❌ size caps, sampling, or skipping a group because it is large.

Every such index lands with:

- a differential test against the pairwise code, exhaustive over a bounded domain that contains rejected pairs as well as accepted ones;
- a Kani harness on the production functions ([DECISION-PROOF-RATCHET]);
- keys derived by calling the predicate's own functions, never a second copy of its arithmetic;
- the pairwise code deleted in the same commit, so one path remains;
- a corpus comparison against the last release with zero accuracy differences ([CORPUS-SCORE-COMPARE]).

### [DECISION-WORKER-POOL] One persistent worker pool; never a thread per batch

**Decided 2026-12-07.** 0.52.1 called `std::thread::scope` inside a per-batch loop and started about 290,000 OS threads in one process. `deslop-core` starts worker threads in one place, the process-wide pool in `state.rs` ([PIPELINE-SHARD-PERSISTENT-POOL]), and every sharded stage runs on it through `shard::map_chunks`. A pool that cannot be built is a typed error; there is no silent single-thread fallback. Results and worker states come back in input and spawn order, never completion order.

**Enforced by** `shard::tests::repeated_map_chunks_reuses_persistent_pool_threads` (50 rounds start no new thread) and the `threads_spawned` count logged at `render complete`.

### [DECISION-PROOF-RATCHET] Formal verification only ratchets up, and production is never bent to fit the prover

**Decided 2026-12-07, corrected 2026-12-25.** Kani harnesses run the production Rust of the index over a bounded domain, such as `crates/deslop-index/src/gate_math/proofs.rs`. They are the only formal proofs about Deslop's code, and they say nothing beyond their domain. `.github/formal-verification-ratchet.json` lists each harness, and `make lint` fails when one disappears, a count drops, a `domain_bound` shrinks or a memory cap rises.

The Lean files in `proofs/` prove nothing about Deslop. They hold general mathematics and models typed by hand from the code, and no test compares either with the code. The proof guard condemns them ([PROOF-GUARD]). Until they are tied to the code or deleted, the ratchet still lists their theorems and refuses a `sorry`, a changed statement and any axiom outside `propext`, `Classical.choice` and `Quot.sound`. A theorem may leave the list only when `main` has already condemned its file, so no single change condemns a file and deletes it.

A harness the verifier has not yet completed carries `"status": "pending"` and a link to its tracking issue. It stays in the code and in the count, `make kani` lists it as pending instead of running it, and a harness that has verified can never be marked pending again. Pending is not proof: every pending harness is open work, a file that holds only pending harnesses has the kind `unfinished` in the proof guard's manifest, and `make lint` fails on a spec, plan or site page that names a pending harness without saying so.

Two rules follow from mistakes made during this fix:

- **A proof domain must contain failures.** The first harnesses used 5 strings, where every pair of 4-string rows is a copy, so nothing was ever rejected and the proofs said nothing. A harness or exhaustive test asserts that its domain holds both outcomes.
- **Production code is not changed to make a proof cheaper.** A constant or algorithm changes only with a production measurement recorded in the plan. A harness that is too expensive gets a smaller domain under a new name, or its own model; it never gets a different production program.

### [PROOF-GUARD] No fake proofs, and no test that cannot fail

**Decided 2026-12-25.** A proof about a copy of the code says nothing about the code. CI fails on one, on a document that leans on one, and on a test that cannot fail:

| Check | Fails the build on | Runs in |
|---|---|---|
| `scripts/repository/proof-guard.sh` | a proof file (Lean, SMT and others) without a line in `scripts/repository/proof-guard/manifest.txt`, or whose line does not hold; a condemned file past its date; a sentence in a document that claims a proof and names no tied proof file, or names an unfinished or condemned one. A file counts as named by its path, or by an end of its path that no other file shares | `make lint`; the `site` job of `ci.yml` when only the website changed |
| `scripts/repository/proof-guard/Audit.lean` | a Lean theorem listed as tied that rests on `sorry` or on an axiom beyond Lean's three, that would hold for any code, or that is about nothing the shipped code is checked against | `make lint` |
| `cargo kani list` | a file with a harness that the manifest leaves out, or a listed file without one | `make kani` |
| `scripts/repository/pending-proofs.mjs` | a document that names a pending harness in a clause that does not say it is pending, unless the line is an open task; a manifest line that counts a file of pending harnesses as a proof | `make lint`, through the ratchet; the first check also in the `site` job when only the website changed |
| ESLint rule `deslop-local/no-hollow-assertion` | an assertion in the extension's tests that looks at nothing the code under test computed. It reads the syntax tree | `npm run lint` in `clients/vscode` |

Each manifest line says how a file is tied. `kani` means that a harness calls the shipped function itself. `unfinished` means that Kani has completed none of the file's harnesses. `condemned` means that nothing ties the file to the code: no document may cite it, and the build fails once its date has passed. `scripts/repository/proof-guard/allow.txt` explains the sentences that use such words and claim nothing; one phrase explains its own words, on one line. Each check has a test that plants the fake and requires the check to refuse it.

A green guard does not make a sentence true. Three things still need a reader: a sentence that names a tied proof file is taken at its word; in a document the list counts by lines, an edit to a counted line goes unnoticed; and hollow tests in Rust and Kotlin are left to review, except that clippy refuses `assert!(true)`.

### [LINT-DENY-ALLOCATION-WASTE] Wasted memory is a compile error

**Decided 2026-12-22.** `Cargo.toml` denies the lints that catch a collection nobody reads, a clone nobody needs, an allocation that could be avoided and a result silently dropped. `clippy.toml` lowers the size limits for stack arrays, stack frames, futures, enum variants and values passed by copy. Code is fixed, never exempted.

### [DECISION-FIX-SCOPE] A fix changes only what its measured causes require

**Decided 2026-12-07.** A bug fix starts from a table of measured causes. Every changed file traces to one row of that table, or to the test, proof or spec of that row. An unrelated improvement found on the way goes into its own change with its own evidence. Three more rules hold a fix together:

- **Tests never get weaker.** A test changed during a fix keeps every assertion and every condition that made it bite.
- **A tick records committed work.** A checklist box is ticked in the commit that does the work, never before.
- **The reviewer writes the acceptance test.** The end-to-end test that proves the reported failure is gone is written by the reviewing agent and turned green by the implementing agent.
