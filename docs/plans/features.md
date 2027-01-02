# Features — remaining work

New finding families, refactoring and language support. Specs are the source of truth; each section names its own.

## Literal and constant findings

Specs: [literals.md](../specs/literals.md) (`[LITERAL-*]`), [taxonomy.md §CLONE-CATEGORY-REGISTRY](../specs/taxonomy.md#clone-category-registry-other-finding-kinds), [pipeline.md §RANK-LITERAL-FAMILY / §RANK-UNUSED-PUBLIC](../specs/pipeline.md#rank-literal-family-literal-families-use-the-same-mass-formula), [facets.md](../specs/facets.md), [decisions.md §DECISION-LITERALS](../specs/decisions.md#decision-literals). The seven-tool MCP surface ([DECISION-MCP-SURFACE]) has shipped.

Literal finding kinds live only on `LiteralFinding` and never widen a clone-cluster enum or filter. Wire changes start in `docs/models/live-ipc.td` plus regeneration. Today the wire carries an empty `literal_findings` collection; there is no detector.

### A0 — literal-kind consolidation

One `literal_kind(raw: &str) -> Option<LiteralKind>` per language is the single source of truth ([LITERAL-DETECT]).

1. Audit each `lang/<lang>.rs` against its pinned grammar's literal node kinds (suspects: C# `raw_string_literal` not collapsed, a dead `interpolated_string_text` arm).
2. Add `LiteralKind { Str, Number, Bool, Null, Char }` and per-language `literal_kind()` in a new `crates/deslop-core/src/literals/` tree; `normalise_kind` and the highlight renderer delegate to it; delete the superseded lists.
3. A normalisation change is fingerprint-changing: update affected goldens in the same PR and say so.
4. E2E per language: each literal kind normalises to `__literal__` and fingerprints stably across a raw-string edit ([PIPELINE-NORMALIZE-AST]).

### A1 — detection, finding kinds, mass, config, census

Layout: `literals/{mod,value,join,render}.rs`, per-language `literals/<lang>.rs` constant recognisers (**move** the Python UPPER_SNAKE predicates out of `cluster_filters`), and `[literals]`/`[workspace]` config with overrides only in `state.rs`.

1. Thread source bytes and one `WalkHooks` struct through `build_normalised_root`/`normalise_node`; capture is config-independent.
2. Cache the two site vectors per file; decode failure is a cache miss.
3. `LiteralFindingKind` with the five wire labels, consumed only by `LiteralFinding`.
4. `build_literal_findings` beside clone materialisation returns a separate mass-ranked collection ([RANK-LITERAL-FAMILY]); excluded from clone line metrics and `clusters_total`.
5. Wire: `LiteralFinding`, `LiteralOccurrence`, `LiteralFindingKind`, `CanonicalTarget` — never fields on `ReportCluster`/`ReportOccurrence`.
6. LSP `--literals-enabled`, CLI `--no-literals`, VS Code setting ([LITERAL-CONFIG]).
7. REPORTING-CONTEXT.md documents the separate record.
8. **Census** ([LITERAL-CENSUS]) over this repo and the fixture corpus; record numbers in [DECISION-LITERALS]; gate `enabled = true` on its exit criterion.
9. E2E suites of [LITERAL-TESTING]; the #61/#62/#64/#66/#112/#169 fixtures stay green; update `docs/snippets/agents-md-recipe.md` and site docs (en + zh).

Advances #70/#79 (prerequisite for literal-only-variation demotion) and #133.

### A2 — unused-public-constant marker

[LITERAL-UNUSED-MARKER] + [RANK-UNUSED-PUBLIC]: identifier and string-word indexes on the cached file entry, the specced suppression cascade, confidence 60/75/90, `[workspace] monorepo = "auto"`. Occurrence metadata only — never changes mass or order, never a deletion code action. E2E asserts the badge "0 references found in this repo" verbatim.

### B — surfaces

- [ ] VSIX: category grouping and severity filtering per [FACET-GROUP-BY-KIND] and [SEVERITY-CONFIG]; a separate literal-finding view (#195 successor); coverage per [FACET-TESTING].
- [ ] HTML and CLI ([FACET-HTML], [FACET-CLI]): shared category names, mass only for actual clones, shape-only last, literal findings in their own section.

### Checklist

- [ ] A0 literal-kind consolidation and normalizer audit
- [ ] A1 detector, finding kinds, mass, config, census, E2E
- [ ] A2 unused-public-constant marker
- [ ] B surfaces
- [ ] Issue pass: verify-close #170/#198, note prerequisites on #70/#79/#133, record #195 disposition

Not scheduled: Python `typing.Final`, C#/Dart enum members as constants; an approx-float-constant check; literal-index demotion for #70/#79; the [AUTOFIX-CATALOG] "consolidate duplicate constant" row consuming `canonical_target`; standalone unused-constant findings.

## AI-assisted Extract Method — fallback after [AUTOFIX-MERGE]

Spec: [autofix-extract.md §[AUTOFIX-EXTRACT-AI]](../specs/autofix-extract.md#autofix-extract-ai-ai-assisted-extraction-for-type-2-and-type-3). Mechanical merge handles leaf-gap Type-2 and constrained Type-3 components; this path covers only the residue `[AUTOFIX-MERGE-GATE]` routes to `AiOrHuman`. Two MCP tools, `extract-method-plan` and `extract-method-apply`, combine a mechanical scaffold with AI-chosen names: the AI picks a method name and one name per parameter slot; Deslop synthesises the `WorkspaceEdit` deterministically. Non-goals: LSP `codeAction`, AI-written body code, AI-chosen destination or types, freeform extract.

Rules: placeholder sentinels (`__deslop_param_<i>`) cannot occur in valid source; apply is idempotent and pure; every AI string passes [AUTOFIX-EXTRACT-AI-VALIDATION] before any edit; tool descriptions follow [MCP-AGENT-PROMPT-GUIDANCE].

- [ ] `LanguageParser::align_slots(occurrences) -> Option<SlotMapping>` ([AUTOFIX-EXTRACT-AI-NORTH-STAR]); C# first, E2E on a rename-only fixture asserting a stable slot mapping, count and candidate names.
- [ ] `refactor/scaffold.rs` (`compute_scaffold`) and `refactor/slots.rs` ([AUTOFIX-EXTRACT-AI-SCAFFOLD]); E2E against a C# golden, including arity-mismatch rejection.
- [ ] `refactor/apply.rs` (`apply_scaffold`); E2E over every validation branch (invalid identifier, collision, arity, duplicate, scope collision).
- [ ] Both MCP tools in `tools/mod.rs` and `protocol.rs` ([AUTOFIX-EXTRACT-AI-MCP-TOOLS]); E2E with the real `deslop-mcp` binary round-tripping to a golden `WorkspaceEdit`.
- [ ] Repeat for Rust, then Python.
- [ ] Extend eligibility to slot-alignable Type-3 ([AUTOFIX-EXTRACT-AI-PRECONDITIONS]); E2E for success and arity-mismatch rejection.
- [ ] Manual check with a real MCP client against a fixture, then `make ci`.

## Languages

C#, C, C++, Java, Bash, Rust, Python, JavaScript/TypeScript (JSX/TSX), Dart, PHP, F#, Go and all three Osprey flavours ship ([languages.md](../specs/languages.md), registry `crates/deslop-core/src/lang/mod.rs`).

- [ ] **[LANG-PHP-WIRING] PHP filter parity** — PHP shares `cluster_filters/accessors.rs` with Java; bring its noise filtering to parity with the other shipped languages, each filter with its own fixture.
- [x] **[LANG-JAVA] Java** — a `LanguageParser` under [PIPELINE-LANG-TRAIT], a contract in languages.md, editor registration and a fixture suite.
- [ ] Before any release or tag, confirm the pinned Osprey grammar revision is reachable on Osprey main: `gh api repos/Nimblesite/osprey/commits/<rev>`.

## Interactive TUI (deferred)

Not on the critical path; shape it from real operator feedback. `deslop --interactive` opens a paginated worst-offenders view over the canonical `Report`, with cluster/occurrence navigation and source previews. No forked rendering logic; batch behaviour unchanged without the flag; refactor actions out of scope.

- [ ] Collect feedback on what CLI/HTML users inspect first; decide between analysing first and `--from-report`.
- [ ] Pick the TUI crate (`ratatui` likely) and event model; design keyboard navigation.
- [ ] Neutral `Duplicate code` rows with occurrence count, mass and rank — never pair evidence; previews from source bytes.
- [ ] Deterministic E2E for opening, navigation and empty reports.
