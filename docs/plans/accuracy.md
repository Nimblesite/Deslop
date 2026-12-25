# Accuracy engine — remaining work

Open engine work that changes what the detector finds: rename recall, embedding pairs, the pair-admission cutover's last steps, and the tuning levers. Specs are the source of truth: [fused.md](../specs/fused.md), [taxonomy.md](../specs/taxonomy.md), [pipeline.md](../specs/pipeline.md), [exclusion.md](../specs/exclusion.md). Every fix is a replacement: the defective code is deleted, never guarded or thresholded.

## Rename recall — #367, #369, #373

One defect family: **a consistently renamed real duplicate never reaches the report.** The token signature drops the pair before it clusters (#367, and downstream #369), and the noise filters hide the cluster after it forms (#373). #370 (terminal embedding-refresh frame) is closed and its test runs; the C#-only LSH promotion gate is deleted.

> The bracketed IDs `[FUSED-SIGNALS-TOKEN-MULTISET]` and `[CLONE-NOISE-COPY-PROOF]` are proposed, not registered. Do not cite them from code, tests or specs until checklist item 8 registers them.

### Fix 1 — [FUSED-SIGNALS-TOKEN-MULTISET] (#367, root cause)

`lsh.rs::minhash_signature` estimates Jaccard over the **set** of distinct k-grams. A repetitive body has a small distinct-gram set, so one inserted node displaces a large share of it: two functions 99.7% identical by node count measure `token_jaccard = 0.664`, `structural = 0`, and `bounded_fused < FUSED_THRESHOLD` kills the pair.

**Delete** the distinct-gram feed (`pipeline/signatures.rs::signature_for_tokens`). **Replace** it with a multiset signature: each k-gram occurrence tagged with its per-type ordinal, so one inserted node perturbs a handful of features. `estimate_jaccard`, `BANDS`, `ROWS_PER_BAND` and `SIGNATURE_LEN` are unchanged. Lowering `FUSED_THRESHOLD` or `LSH_ONLY_MIN_JACCARD` is not permitted; validate recall on shape-changing Type-3 and zero new false positives on repetitive scaffolding.

### Fix 2 — [CLONE-NOISE-COPY-PROOF] (#373)

Every noise filter's generic raw-byte-divergence shortcut risks convicting a genuine consistently renamed clone; post-closure filters cannot inspect pair content evidence. **Delete** `enclosing_function_bodies_differ` and the generic `raw_snippet_texts_differ` conviction shortcut at every call site. Replace each with the filter family's positive CST idiom predicate and the exhaustive [CLONE-NOISE-VERBATIM-SUBGROUP] result. Do not thread pair evidence into `is_noise_pattern`, synthesize cluster content, or add a fallback conviction. Independent of the other fixes.

### Fix 3 — [FUSED-EMBED-PROVIDER] (#369a)

`crates/deslop/tests/cli/mock_embedding_vector.rs::embed_vector` floors every cosine with two constant lanes and aliases `sin` over length, manufacturing two embedding-only false positives. **Delete** it; **replace** with a 128-lane signed shingle signature (L2-normalised distinct 5-char shingles, sign-folded). Keep `CosinePoint`'s precomputed norm. Recalibrate the ~88 dependent `embedding_cos` assertions to equal or stronger discrimination; none deleted or loosened.

### Fix 4 — [PAIR-SIZE-COHERENCE] (#369b)

`pair.rs::survival_decision` applies the LSH-only floors only when `structural <= 0 && embedding_cos <= 0`, so any ε of cosine waives both floors. **Delete** the `embedding_cos <= 0` conjunct: every `structural <= 0` pair clears `lsh_only_node_floor`; the Jaccard floor is waived only when `embedding_cos >= fused_min_score`. No new constants.

### Order and checklist

`1 → 3 → 4`; Fix 2 may land first. After each fix: the un-ignored tests, `cargo test --workspace --all-targets --features deslop-core/live`, then the self-scan gate. No assertion weakened, no `#[ignore]` added.

- [ ] **0.** Commit the repros as fixtures: `ts-rename-paren` (#367), `py-renamed-helper` (#373).
- [ ] **1a.** Red E2E, no embeddings: rename + one paren pair, `--min-nodes 100` → the exact endpoint pair is admitted; one visible cluster holds both full-function occurrences (`start_byte <= 9`, `end_byte >= 1200`) with exact mass and `clusters_hidden == 0`.
- [ ] **1b.** Replace the distinct-gram feed with the ordinal-tagged multiset signature.
- [ ] **1c.** Corpus sweep both directions — recall up, zero new false positives, no threshold touched.
- [ ] **2a.** Red E2E: same-named helper, consistent rename, two files → pair classified `NearlyIdentical`, one cluster with both occurrences, exact mass, `clusters_hidden == 0`; byte-identical control classified `Identical`.
- [ ] **2b.** Replace every generic raw-divergence conviction shortcut with family-specific positive CST predicates.
- [ ] **2c.** Correct the `cluster_filters/mod.rs` header claims to match the code.
- [ ] **3.** Replace `embed_vector`; recalibrate the `embedding_cos` assertions.
- [ ] **4.** Delete the `embedding_cos <= 0` conjunct in `survival_decision`.
- [ ] **7.** Un-ignore `issue_343_sum_clamp_saturation` and `lsp_embedding_determinism` (#369).
- [ ] **8.** Register `[FUSED-SIGNALS-TOKEN-MULTISET]` and `[CLONE-NOISE-COPY-PROOF]` in `docs/specs/`.
- [ ] **9.** `make ci` green, coverage ratchet held, self-scan gate passes.

## Overfit noise rules — #665, #666, #667, #668

Four noise rules hid real copies because they keyed on one project's names or convicted a whole member for one line it contained. Each fix is a replacement or a deletion; none adds a rule that names a project's trait, type, method or test.

- [x] **#665** [CLONE-NOISE-PY-MODULE-PREAMBLE] convicts only when no definition body appears in two members; `partly_edited_copied_module_still_surfaces` green with the three older preamble tests.
- [x] **#668** [CLONE-NOISE-RUST-ITER-COLLECT] convicts only when the chain is all the logic a member holds; `copies_are_reported_whatever_names_their_project_uses` (rust-iter) and `rust_iter_map_collect_idiom_does_not_cluster_across_unrelated_types` green.
- [x] **#666** `LanguageParser` filter deleted ([CLONE-NOISE-RUST-TRAIT-ADAPTERS]); Deslop's own adapters deduplicated behind `LanguageSpec` ([PIPELINE-LANG-TRAIT]) so no filter is needed; `only_the_copied_implementation_of_a_shared_trait_is_reported` pins it on a fixture.
- [x] **#667** HS256 filter deleted ([CLONE-NOISE-PY-INDEPENDENT-VERIFIER], out of scope like the workspace mirror); `hs256_signer_repeated_in_test_modules_is_reported` asserts the copies the old test required hidden.
- [ ] Whole workspace suite and `make ci` green on the four changes together.
- [ ] `make score-gate`: no judged corpus pair lost; `corpus/register/outcomes.json` committed.
- [x] Verify each issue on the next release's own binary: #665, #667 to #672 pass on 0.53.1 and are closed; #666 passes and waits for its rewritten test to ship.
- [x] **#669** [CLONE-NOISE-PY-PARAMETRIC-INVARIANT-TESTS]: one enum token hid a copied test body. Fixed: a tree-sitter proof of the parametric family (a same-file sibling that differs only by enum members) replaces the byte scan; `python-enum` green.
- [x] **#670** [CLONE-NOISE-CONSTANT-TABLE]: one edited value hid a copied table. Fixed: edited copies are never convicted and are split out of larger clusters; all three tests green.
- [x] **#671** [CLONE-NOISE-PY-KWARGS-CTOR]: one added keyword hid a copied constructor call. Fixed: a pair sharing most keywords keeps the cluster; green.
- [x] **#672** ECMAScript data-shape filter (no spec section): one renamed field hid a copied interface. Fixed: a pair sharing most field names keeps the cluster; spec [CLONE-NOISE-TS-DATA-SHAPE] written; green.
- [ ] Triage the 18 unverified overfitting leads from the pi hunt (`~/Documents/Code/PiNotes/2026-12-01-deslop-overfit-review.md`): a failing fixture and an issue for each that reproduces.
- [ ] Run Overwatch, the AI check for overfitting, on every pull request once it has passed the owner's gates in its own repository. Until then a reader looks for behaviour keyed on a project's name or a test's input ([PROOF-GUARD]); no script here can see it.

## Embedding pairs — #489, #491

Embeddings propose and support exact pairs. They never create cluster evidence, classification, severity, weight or a repository metric. `E(p)` is the canonical cosine for one pair (`f64`, clamped to `[0,1]`, zero for absent or zero-norm vectors); ANN distance only proposes neighbours. Admission uses `max(S,J,E)` under [FUSED-ALGEBRA](../specs/fused.md#fused-algebra). Cluster mass stays [RANK-MASS-SUM] whether or not embeddings ran.

### Replacement

- [ ] One exact endpoint-keyed pipeline: embed eligible occurrences, exclude provider failures, build exact or ANN neighbours, remeasure every proposed pair with the canonical cosine, hand it to the common admission function.
- [ ] Restore the exact-pair path at or below `candidates.embedding_exact_pair_limit`; delete any top-k-only shortcut that can lose a qualifying small-corpus pair.
- [ ] Delete every path that copies an embedding value into a cluster, selects a component edge by it, changes cluster severity or order, or synthesizes an AI-match label.
- [ ] Enforce role-mismatch and endpoint-size guards before an embedding-carried edge is admitted.
- [ ] Keep the deterministic embedding stub behind `test-support`, absent from `ProviderRegistry::production` and the VSIX.
- [ ] Cache identity binds provider, model, version, dimensions, normalization contract, source bytes, language and semantic epoch; delete stale key paths.
- [ ] Exact failure accounting: `attempted = succeeded + failed`, `indexed ≤ succeeded`; failed occurrences never become zero vectors.
- [ ] Embedding provenance at report/session level only; pair responses carry `E(p)` only for measured endpoints.

### Assertions

- [ ] Exact-pair tests assert both endpoints, exact cosine, all other pair evidence, admission and classification; none reads embedding evidence from a cluster.
- [ ] A qualifying pair outside an ANN top-k neighbourhood is still found by exact enumeration.
- [ ] ANN vs exact candidate recall on a fixed corpus, with deterministic endpoint pairs after remeasurement.
- [ ] Provider failures: excluded occurrences, accounting identities, no zero-vector pair, structural/token results unchanged.
- [ ] Role-mismatch and size-coherence fixtures reject the false pair and keep a nearby genuine semantic pair.
- [ ] Embeddings off/on: admitted pairs, membership, mass and order unchanged except where a new embedding edge legitimately changes closure.
- [ ] Cache: provider/model change misses, identical input hits, corrupted entries self-heal, cold/warm pair records identical.
- [ ] VSIX: no cluster surface shows embedding similarity; Compare shows the pair value only while the pair view is open.

### Calibration and skips

- [ ] Measure recall and false positives per model, representation, exact/ANN, top-k and candidate floor on the real-Ollama corpus; record endpoint pairs, outcomes, failures and runtime. Change a default only with a [FUSED-TUNING-LEVERS] provenance row and positive and negative fixtures.
- **#489** — `embedding_perf::duplicate_subtree_embeddings_are_collapsed_before_ann` is ignored: the ANN representative collapse finds every copy, but the published cluster loses the byte-verbatim proof. Ends when the collapse carries byte identity through to the published cluster (the exact pipeline above).
- **#491** — `embedding_route_invariance::embeddings_on_reports_every_file_set_embeddings_off_reported` is ignored: cosine-carried pairs skip the shared-subtree echo test and weld the byte-identical `ledger_d`/`ledger_e` pair into the `ts-mixed-band` family. Ends when embedding edges pass the same echo and content guards as every other route.

## Pair admission cutover — what is left

The cluster-evidence wire, ranking multipliers, weighted metrics and `[ranking]` configuration are gone; pair evidence lives only on explicit endpoint comparisons.

- [ ] Literal findings separate from clone closure: the wire separation exists, but the literal detector is unimplemented (`report.rs` emits empty `literal_findings`). Tracked in [features.md](features.md#literal-and-constant-findings).
- [ ] Whole-system proof: full `make ci`, installed-VSIX check of category names/order, explicit comparisons, diagnostic defaults/overrides and clone-only totals; then [spec-check](../../.agents/skills/spec-check/SKILL.md) and [ci-prep](../../.agents/skills/ci-prep/SKILL.md).

## Tuning levers as configuration — [FUSED-TUNING-LEVERS]

Every compiled accuracy threshold becomes a configuration item with its current value as default ([fused.md §FUSED-TUNING-LEVERS](../specs/fused.md#fused-tuning-levers), [exclusion.md §[tuning]](../specs/exclusion.md)). Category routing thresholds already load from `[tuning.routing]` (`config/tuning.rs`). **The migration is behaviour-preserving**: every phase lands with the same reports; a default change is a separate test-first change with its own corpus measurement. Land phases 0–2 before the next calibration PR, which otherwise adds compiled constants this plan must chase.

- [ ] **Phase 0 — pin defaults.** Golden reports over the fixture set and pinned corpus; a named assertion per `DEFAULT_*`; an empty `[tuning]` table equals no table.
- [ ] **Phase 1 — `TuningPolicy`.** A validated `Copy` struct resolved once at load, editor override from `crate::state`. Every range rejection and cross-key invariant asserted; a fully populated table round-trips. The invariants, each rejected at load because breaking it makes a later stage unreachable: `content_gate.support_floor ≤ content_gate.promote_floor`; `admission.lsh_only_min_jaccard ≥ admission.fused_threshold`; `candidates.embedding_min_cosine ≤ admission.fused_threshold`; `content_gate.saturating_token_floor ≤` the Identical token floor.
- [ ] **Phase 2 — name the unnamed literals.** The inline sites in the [FUSED-TUNING-LEVERS] unnamed table become `DEFAULT_*` constants with provenance; the four shape-identical `0.99` collapse to one.
- [ ] **Phase 3 — admission.** `pair/candidates.rs` sources `fused_min_score`, `lsh_only_min_jaccard`, `lsh_only_node_floor` and the cross-language threshold from the policy. Tests name one endpoint pair admitted under a lower value and rejected at the default, for each key.
- [ ] **Phase 4 — content gate and routing.** `classify_signals`, `is_structural_only_signals`, `lacks_content_support`, `has_saturating_shape_evidence`, `attach_content_evidence` take the policy. Tuned variants of the routing fixtures; the #197 and #331 fixtures hold at defaults.
- [ ] **Phase 5 — candidate generation and pair guards.** `embedding_min_cosine`, `embedding_top_k`, `embedding_exact_pair_limit` and endpoint-keyed role/size guards; delete cluster Type-4 dampeners and `is_low_structure_embedding_mega_cluster`.
- [ ] **Phase 6 — representation and cache key**, in one change ([CONFIG-TUNING-CACHE]): changing a key forces a full cache miss and a cold-identical report; reject `minhash_signature_len % lsh_bands != 0`; `rows_per_band` is derived.
- [ ] **Phase 7 — surfaces.** `--tune <table>.<key>=<value>`, the VSIX channel, the `tuning` block in JSON and its one-line statement in HTML/text ([CONFIG-TUNING-DECLARED]); precedence asserted at all four levels (flag, editor setting, `[tuning]`, compiled default); the corpus gate refuses non-default baselines.
- [ ] **Phase 8 — provenance gaps.** Sweep `embedding_top_k`, `embedding_exact_pair_limit`, `type4_embedding_floor`, `low_structural_type4_ceiling`, `low_structural_type4_weight`, `proven_identical_token_floor`, `literal_table_min_fraction`, `literal_table_min_literals` against the pinned corpus and record each in the ledger. A wrong value is a defect: failing test and quarantine.

Ordering: 0 → 1 → 2 gate everything; 3, 4, 5 are independent after 2; 6 lands whole; 7 needs 3–6; 8 needs 7.
