# Code similarity categories

## [CLONE-BUCKETS-NORTH-STAR] What the four categories mean

| Category  |  What to expect  |  Research taxonomy  |  Counts as duplication? |
| --- | --- | --- | --- |
| **Identical code**  |  The same source text, apart from whitespace and comments.  |  **Type-1** exact copies.  |  Yes |
| **Nearly identical code**  |  The same work in almost the same code. Names, inputs, constants or messages may differ; small edits may be present.  |  **Type-2** renamed/parameterized copies and close **Type-3** copies with small edits.  |  Yes |
| **Similar code**  |  Substantial copied work remains, but statements or control flow have changed enough that it is no longer a near-copy.  |  More extensively edited **Type-3** clones. This is not Type-4.  |  Yes, for established clone occurrences |
| **Same shape, different content**  |  A similar layout, but none or almost none of the actual content is shared. Only the shape matches. **Not a clone; listed for interest.**  |  No research clone type. This is Deslop's informational category.  |  **No** |

The corpus pins known examples: CLEARLY IN must be found and CLEARLY OUT must not be reported as clones. Other code can qualify through sufficiently strong evidence; it need not already appear in the corpus. Shape without reasonable content similarity does not qualify.

Repeating the same calls in the same order with different arguments or test messages belongs in **Nearly identical code**. Changing names or values does not, by itself, make code shape-only. A systematic rename or parameter substitution is still a copy, including the methods of a renamed collaborator; asking the same collaborator for a different operation is not a rename ([FUSED-CONTENT-GATE-CALL-TARGET](fused.md#fused-content-gate-call-target-changing-an-external-operation-is-not-a-local-rename)).

The optional fifth category, **Same behavior, different code**, corresponds to **Type-4**: equivalent work implemented in different ways. Deslop uses embedding evidence to find candidates; similarity between embeddings alone is not proof that a refactor preserves behaviour.

### [CLONE-BUCKETS-STRUCTURAL-ONLY] Shape-only is not duplication

**Shape-only means matching structure with no or negligible content similarity. It is not a clone.** It is always the last category, below Similar, regardless of its size or number of matches. Wherever kinds are grouped it carries the same `not counted in total` marker as a clone kind left out of the total, and starts collapsed ([METRICS-TOTAL-COUNTED](pipeline.md#metrics-total-counted-one-marker-for-every-kind-that-does-not-count)).

Shape-only contributes nothing to duplicated lines, duplicated files, clone counts, duplicated mass, repository/file/folder/diff percentages or threshold breaches. Its source lines remain in the analysed-line denominator. Showing it, hiding it or enabling its diagnostics cannot change those figures ([METRICS-REPO](pipeline.md#metrics-repo-repo-wide-duplication-metrics)).

Keep genuine clones inside a mixed group. An unrelated member must neither make its lines count nor hide a real copied subset. If a real clone and an informational finding cover the same line, that line counts once for the real clone.

Shape-only publishes no diagnostic by default, even when clone diagnostics are enabled. The user can explicitly choose another severity; it remains a non-clone ([SEVERITY-DIAGNOSTICS-STRUCTURAL-ONLY](severity.md#severity-diagnostics-structural-only-shape-only-is-silent-by-default)).

#### [CLONE-BUCKETS-STRUCTURAL-ONLY-COUNT-BOUND] Skip impossible informational families

A shape-only pair must clear the configured structural similarity floor. Its shared nodes cannot exceed the smaller occurrence's node count, so a family with no pair whose node-count ratio reaches that floor cannot produce shape-only information. Apply this bound only to informational ranking, before measuring kinds. Keep families with missing member data or equal structural hashes for the ordinary verdict; never use this shortcut to discard clones. The `informational_count_bound` tests pin far, near, mixed, unresolved, and equal-hash families.

## [CLONE-TYPE-TAXONOMY] How this relates to the research

The standard taxonomy describes pairs of code fragments:

- **Type-1:** identical apart from whitespace and comments.
- **Type-2:** the same structure with renamed identifiers, types or changed literals.
- **Type-3:** a copy with added, removed or modified statements.
- **Type-4:** equivalent behaviour implemented with different code.

Deslop splits Type-3 between Nearly identical and Similar for readability. That boundary is a product choice, not a fifth research type. Shape-only is outside the clone taxonomy. Source: [Roy, Cordy and Koschke, 2009](https://doi.org/10.1016/j.scico.2009.02.007).

## [CLONE-KIND] How a group gets its label

### [CLONE-KIND-FOLD] Compare the actual members

Compare each member with the group's reference occurrence. Use the weakest **established** relation to describe the group, while preserving stronger clone subsets. A chain of matches does not prove that its first and last members match. Separate groups where necessary; a rejected or unmeasured comparison must not turn near-copies into Similar code.

A stronger subset is its own finding beside the weaker group it sits in: three renamed copies stay Nearly identical when an edited fourth makes the family Similar, and both are published. The subset is still a piece of that group to the noise filters. When a filter convicts the group, or a convicted finding holds every member of it, the subset is hidden with it unless it is the copy that filter's escape hatch protects ([CLONE-NOISE-VERBATIM-SUBGROUP-CROSS-FILE](noise.md#clone-noise-verbatim-subgroup-cross-file-a-verbatim-family-must-be-a-copy-and-usually-a-copy-spans-files)). Implemented in `buckets/grouping.rs` and `report/fold_fragment.rs`; pinned by `renamed_osprey_functions_stay_nearly_identical_beside_an_edited_relative`, `wrappers_sharing_a_body_keep_the_family_visible` and `produce_then_assert_scenarios_are_suppressed_while_a_real_clone_survives`.

Classify and separate informational findings before applying [RANK-MASS-SUM](pipeline.md#rank-mass-sum-rank-by-duplicated-mass-only) and [METRICS-REPO].

#### [CLONE-KIND-FOLD-EXHAUSTIVE] The fold is checked against every component of four

The fold is a small function over a relation matrix, so its contract is checked exhaustively rather than by example. Every symmetric matrix over four members — each of the six pairs unmeasured or one of the five kinds, 46,656 in all — is folded, and six properties must hold for every one of them:

- **Soundness.** A group states only relations measured between its reference and each member, and its kind is exactly the weakest of them.
- **Completeness.** Every measured clone relation sits inside some clone group. A pair the fold never publishes is a false negative.
- **Strength.** Every measured clone relation sits inside a clone group at least as strong. An identical pair shown only inside a Similar group is reported as a weaker finding than it is.
- **Minimality.** No group's relations are all restated, at least as strongly, by another group of the same clone-ness.
- **No nesting.** No clone group's members all sit inside another clone group at least as strong. Judged on member sets alone, so it does not lean on the fold's own restatement test: a nested group shows one duplication twice and counts its mass twice.
- **Information.** Every measured shape-only relation sits in an informational group, and an informational group claims only shape-only relations to its reference.

The check found that the earlier fold never made a claimed member a reference, so the path `0–3–2–1` published `{0,3}` and `{1,2}` and dropped the measured pair `{2,3}` (1,536 matrices), and a stronger pair could survive only inside a weaker group (1,890). The first star cover still nested groups (4,317 matrices): it kept a star a later star of its level contained. The fold is now a star cover per clone level, strongest first: a relation of exactly that kind is open until a star of that level holds both its members; the smallest member holding an open relation becomes a reference, and its group is every member related to it at that kind or stronger; a group another restates, or one whose members all sit in a clone group at least as strong, is dropped. Taking the widest star instead was rejected on the corpus: a hub related to two unrelated copies joins them into one finding (hugo `content_map_test.go`). Skipping a weaker pair because a stronger group merely lists both members was rejected too: that group can be absorbed downstream, losing the pair (fastapi `security/tutorial005`). Implemented in `buckets/grouping/exhaustive.rs`.

### [CLONE-KIND-LABELS] Use the same names everywhere

| Kind | Display title | Research label |
|---|---|---|
| `identical` | Identical code | Type-1 exact clone |
| `nearly_identical` | Nearly identical code | Type-2 / close Type-3 clone |
| `loosely_similar` | Similar code | Type-3 clone with larger edits |
| `same_behavior` | Same behavior, different code | Type-4 semantic clone |
| `structural_only` | Same shape, different content | Informational non-clone |

This is the category display order — Identical, Nearly identical, Similar, Same behavior, then shape-only last. Display order is presentation policy, not relation strength: Similar code lists above Same behavior because it is the more actionable finding, while the fold still treats Same behavior as the stronger relation ([CLONE-KIND-FOLD](#clone-kind-fold-compare-the-actual-members)). `loosely_similar` remains the machine key; its human title is **Similar code**. Every renderer, tree, hover, diagnostic and Copy Context For AI uses this registry. Titles describe the relation; they do not promise that merging is safe. Diagnostic defaults and user overrides come from [SEVERITY-DESLOP-MAP](severity.md#severity-deslop-map-defaults-when-diagnostics-are-enabled), not from mass rank.

### [CLONE-KIND-COLOR] Colour describes the category

Use crimson for Identical, amber for Nearly identical, violet for Same behavior, blue for Similar, and muted grey for shape-only. Keep an icon for each so colour is not the only distinction.

### [CLONE-KIND-TESTING] Required examples and assertions

CLI fixtures must cover exact copies, consistent renames, the same calls with changed inputs/messages, small edits, larger edits, and shape-only matches. Assert category, occurrence count, paths and order. Include a mixed group so unrelated content cannot hide near-copies.

A corpus containing only shape-only information must report zero duplication. A mixed corpus must count only its genuine clone lines, once, with exact repository/file/folder/diff percentages and threshold verdicts. Shape-only appears last and changing its visibility or diagnostic severity changes none of those figures. Diagnostic defaults and overrides must pass [SEVERITY-TESTING](severity.md#severity-testing-required-checks).

## [CLONE-IMPLEMENTATION] For AI: implementation contract

### [CLONE-BUCKETS] Pair classifications

Classifications describe two explicit source ranges. `Identical`, `NearlyIdentical`, `SameBehavior` and `LooselySimilar` require the corresponding clone evidence. `StructuralOnly` is informational and never admitted as a clone. Other rejected or unmeasured pairs receive no clone classification; they must not fall into a catch-all LooselySimilar bucket.

### [CLONE-BUCKETS-DUAL-LABEL] Label ownership

Pair records identify both endpoints and may include their evidence and admission decision. Group records carry their kind and membership, never one selected pair's measurements. Clone records also carry mass and rank; informational records do not claim those duplicate quantities.

### [CLONE-BUCKETS-ROUTING] Classification must match the definitions

Use the shared pair measurement and admission rules ([FUSED-CONTENT-GATE], [FUSED-STRATEGY-BOUNDED-MAX]). Exact text proof selects Identical. A consistent rename, parameter substitution or near-copy selects NearlyIdentical. An established copy with substantial edits selects LooselySimilar. Independent evidence of equivalent behaviour with different code selects SameBehavior.

Identical normalized structure with no or negligible content similarity and no independent evidence strong enough to establish a clone selects StructuralOnly. Failing `content_gate.support_floor` or `content_gate.promote_floor` is not enough: moderate content similarity is not negligible. Near-zero content uses `routing.shape_only_max_content`; category defaults and TOML keys are listed below. Missing measurements are unknown, not proof of zero similarity.

Do not lower admission thresholds merely to repair a misleading label. Consistent renaming, parameter substitutions and shared copied operations are content evidence even when many raw names or literals differ. Classification must consider that evidence. Every relation lacking meaningful content similarity and independent evidence strong enough to establish a clone is excluded from metrics regardless of its label.

### [CLONE-BUCKETS-THRESHOLDS] Defaults and TOML settings

These settings classify a pair after the clone-admission checks. They never make a rejected pair into a clone. Exact copies and proven consistent renames/parameter substitutions keep their Identical/Nearly identical classification without a raw-name similarity penalty.

| TOML key under `[tuning.routing]` | Default | Meaning |
|---|---|---|
| `nearly_identical_min_shape` | `0.90` | Minimum code-structure similarity for the general near-copy route. |
| `nearly_identical_min_content` | `0.70` | Minimum content support for that route. |
| `similar_min_content` | `0.50` | Minimum content support for the general Similar route; the pair must also pass clone admission. |
| `shape_only_max_content` | `0.05` | At most this much content support counts as none or negligible, provided shape matches and no independent clone evidence qualifies. |

**These configurable defaults remain provisional pending corpus validation.** They are Deslop settings, not research-mandated boundaries. Content support uses matching content or consistent-renaming evidence, not just equal identifier spellings. Pairs between the Similar minimum and the shape-only maximum are not silently counted as clones. Missing evidence is not zero evidence.

```toml
[tuning.routing]
nearly_identical_min_shape = 0.90
nearly_identical_min_content = 0.70
similar_min_content = 0.50
shape_only_max_content = 0.05
```

All values must be finite and within `[0, 1]`; require `shape_only_max_content < similar_min_content <= nearly_identical_min_content`. Reject invalid settings. [FUSED-TUNING-LEVERS] lists the existing admission, structural, token and embedding thresholds with their defaults; all remain configurable through `.deslop.toml`. Classification must not confuse admission floors with the near-zero ceiling. Record effective settings in reports. Before implementation is accepted, corpus and CLI assertions must verify every default, boundary and override, including changed arguments/messages remaining Nearly identical.

### [CLONE-BUCKETS-IDENTICAL] Identity needs source text

`Identical` requires equal source content after ASCII-whitespace folding, with comments set aside: a comment is not code, so copies that differ only inside comment nodes are Identical. A comment is whatever the grammar parses as one; text inside a string literal that merely looks like a comment is content. Whitespace inside a literal is content and must still match. Byte-for-byte equality stays a separate, stricter fact that only a rewrite reads ([AUTOFIX-EXTRACT-PRECONDITIONS](autofix-extract.md)). Equal normalized trees or token signatures cannot prove identity because names and literals have been removed. Missing source cannot prove identity. Every member must satisfy this rule against its reference. An unchanged method does not make its containing class Identical if the class name differs.

### [CLONE-CATEGORY-REGISTRY] Other finding kinds

These describe dedicated findings rather than research clone types. They never turn an informational finding into a clone or alter the clone mass formula.

| Finding kind | Wire label | Purpose | Status |
|---|---|---|---|
| `Logic` | `logic` | Ordinary code repetition. | Shipped |
| `DataTable` | `data` | Repeated data-table shape. | Shipped |
| `MagicLiteral` | `magic_literal` | Repeated inline literal. | Planned |
| `ShadowedConstant` | `shadowed_constant` | Inline value already named by a constant. | Planned |
| `ConstantDuplicate` | `constant_duplicate` | Same constant declared repeatedly. | Planned |
| `ConstantDrift` | `constant_drift` | Same constant name resolves to conflicting values. | Planned |
| `ConstantAlias` | `constant_alias` | One value has several constant names. | Planned |

Only the shipped kinds exist in code: `CloneCategory::all()` lists `Logic` and `DataTable`, and every report carries one of those two wire labels. The five planned kinds arrive with the literal finding family ([LITERAL-CATEGORY](literals.md), [features.md](../plans/features.md#literal-and-constant-findings)) and join the registry then.

Dedicated literal records follow [LITERAL-WIRE]. Generated wire models must keep informational findings distinct from clone counts and ranking; update `docs/models/live-ipc.td`, never hand-written wire types.
