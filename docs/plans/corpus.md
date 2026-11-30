# Corpus gate and clone register — remaining work

The real-repository gate is specified in [corpus.md](../specs/corpus.md). One rule governs this plan:

> **A green corpus run must mean something, and it must never claim more than it earned.**

Landed already: the scan-scope rails ([CORPUS-SCOPE]), curated precision surface ([CORPUS-PRECISION-CURATED]), recall at the Type-2 bar with `min_nodes` extent ([CORPUS-RECALL], #439), and the tree-sitter heritage predicate that replaced the text-matching ranking rule (#401).

## Where the gate still over-claims

- **Most repositories carry no curated ground truth.** Only flutter, tornado, nest and tokio curate `must_find`/`must_find_type2`; django, react, jellyfin, laravel, hugo and fsharp curate none. An empty report passes them on recall.
- **No manifest curates `must_not_cluster` or `max_rank`.** The precision and rank surfaces exist and judge nothing.
- **Determinism is asserted on 2 of 10 repositories** (`corpus_determinism_nest_typescript`, `corpus_determinism_jellyfin_csharp`), and [PIPELINE-DETERMINISM] is what makes every other figure quotable.
- **A check id proves a check ran, not that it judged.** A repository with empty curated lists still "passes" `recall`, `type2_recall` and `precision`, and the `known-failures.json` ratchet reads that as evidence.
- **A green scheduled slice reads as full coverage.** Nothing asserts the summary names the skipped repositories.

## Work

### Determinism everywhere

- [ ] Extend the determinism assertion to all 10 repositories: same tree, two runs, exact agreement on cluster count and `duplication_percent`.
- [ ] Assert the values, not only their equality, so two equally broken runs cannot pass.

### Curate every repository, every language

Hand-verified ground truth at the nest/tokio bar — a real diff quoted in `verified`, against the pinned `sha`. Per repo: **≥2 `must_find`, ≥1 `must_find_type2`, ≥2 `must_not_cluster`**, plus `max_rank` where a rank matters.

- [ ] **django** (python) — #103 belongs here
- [ ] **react** (javascript) — #79 and #283
- [ ] **jellyfin** (csharp)
- [ ] **laravel** (php)
- [ ] **hugo** (go)
- [ ] **fsharp** — #336 and #339; curate after #339
- [ ] **flutter** — add renames and precision; re-verify #331 against the heritage predicate (blocked on a flutter scan)
- [ ] **tornado**, **nest**, **tokio** — add the missing categories
- [ ] Place #71, #284, #285 against whichever repository reproduces each, and say so in the issue
- [ ] #426: curate `[CORPUS-SCOPE]` bounds for flutter and fsharp once their memory ceilings pass; then un-ignore `every_manifest_curates_a_non_vacuous_scan_scope`

### Make emptiness red, not chatty

`warn_when_accuracy_unasserted` prints `ACCURACY UNASSERTED` and passes.

- [ ] `corpus_manifest_contract.rs`: every manifest carries curated ground truth in all three categories, and every shipped language has at least one curated repository — landed as a ratchet on today's counts.
- [ ] Assert the scheduled summary names the skipped repositories.
- [ ] A check whose curated input is empty reports **unasserted**, distinct from **passed**; the baseline ratchet never reads one as the other.

### Smooth

- [ ] One command runs one repository end to end; a failure names the check, the curated entry and the reported cluster it disagreed with.
- [ ] Clone/scan caching so re-running one repository during curation is cheap.
- [ ] Slice scheduling that rotates through all ten repositories across a week, with the summary saying which day covered what.
- [ ] `make test-corpus` stays strict locally (ignores `known-failures.json`).

## Why the suite is skipped, and how the skip ends — #422

Tracked by **#422**, blocked on **#166**. The corpus suite stays out of `make test` because of its cost, stated at each test as `#[ignore = "[SKIP-TOO-LARGE-FOR-CI] GH #422 …"]` ([release.md §TEST-SELECTION-SKIP](../specs/release.md), [corpus.md §CORPUS-CI](../specs/corpus.md)). flutter and fsharp exceed a hosted runner's memory (fsharp >13 GB peak); the other eight take minutes each. Wall time and RSS are runner-dependent, so [CORPUS-CEILINGS] cannot assert a stable budget on shared hardware either.

- [ ] **#166** stream the analysis rather than holding the corpus in RAM.
- [ ] Re-measure peak RSS and wall time per repository on a hosted runner.
- [ ] Move `corpus_tokio_rust` and `corpus_nest_typescript` into the PR gate: delete their `#[ignore]` and their `skip_policy_contract.rs` entries.
- [ ] Repeat per repository, cheapest first and flutter/fsharp last, until #422 covers nothing; then close it.

Until then the scheduled slice ([CORPUS-CI]) is the only thing between a pipeline regression and the next release.

## [CORPUS-REGISTER-CRITERIA] Measured verdict criteria

The registers hold mostly NOT CLEAR pairs, and a NOT CLEAR pair asserts nothing. The judging skill's tests rest on feeling ("a shred of doubt"), so two careful judges split on byte-identical blocks filed as test scaffolding. Each pair is decided by the first tier that applies; tiers 1 and 2 are measured by a script independent of Deslop's engine.

**Tier 1 — measured CLEARLY IN.** Ranges do not overlap; each has at least `MIN_CLONE_LINES` = 6 non-blank, non-comment lines; compared as tree-sitter leaf tokens without comments they are identical (Type I) or identical apart from a consistent one-to-one renaming of identifiers, literals and type names (Type II); at least one statement is not an import. No test or scaffolding exemption — whether a copy is worth refactoring is a ranking question.

**Tier 2 — measured CLEARLY OUT.** A short fragment against a much longer region (length ratio ≥ 3) sharing no identifier or literal beyond keywords, or aligning for less than `MAX_UNRELATED_ALIGNMENT` = 30 %.

**Tier 3 — ragged boundaries are settled.** If the longest aligned token run inside both ranges passes Tier 1, the pair is CLEARLY IN with its candidate ranges unchanged; `verified` names the core's lines.

**Tier 4 — Type III/IV stay with judges, with numbers.** Judges see the aligned-statement ratio and edited-statement count. ≥ 70 % aligned with edits in ≤ 2 contiguous blocks is CLEARLY IN unless the judge names a concrete reason; below 40 % is NOT CLEAR at best. A disagreement goes to one blinded third judge.

The register never grows by softening a verdict, and no entry is deleted to make a run pass ([CORPUS-REGISTER]).

- [ ] Two independent judge sessions over the prepared folders (`~/clone-judging-claude`/`-codex`, `~/clone-judging-queued-claude`/`-codex`), then `make _merge-verdicts`.
- [ ] The measurement as test-support Rust: `crates/deslop-test-support/src/corpus_score/criteria.rs`, tokenising with the workspace grammars and none of the pipeline's normalisation, fingerprinting or clustering. Every threshold a named, config-overridable constant.
- [ ] Fixtures for every tier boundary: exactly 5 and 6 lines; one inconsistent rename; overlapping ranges; import-only blocks; 29 % and 31 % alignment.
- [ ] Dry run over the NOT CLEAR and left-out pairs; the script writes `docs/reports/verdict-criteria-dry-run.md` with counts per tier and repository and every promoted pair.
- [ ] Hand-check a seeded random sample of 30 promotions per tier; any wrong promotion stops that tier until its rule is fixed.
- [ ] Amend [CORPUS-REGISTER] and the judging skill, then apply; promoted entries carry `verified` with the measured diff and `"decided_by": "criteria tier N"`.
- [ ] Run the score gate. New CLEARLY IN pairs Deslop misses are real false negatives, filed as such.

### External judgments

No public clone benchmark can be imported under licence today (Deslop is MIT and commercial): BigCloneBench and its CodeXGLUE copy are CC BY-NC; GPTCloneBench is non-commercial, no-derivatives and synthetic; SemanticCloneBench has no published licence. Bellon's benchmark is the one candidate worth a written permission request to its authors (not yet sent); anything imported is re-verified by tiers 1–4.
