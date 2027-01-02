# Pipeline stages (v1, hybrid by default)

### [PIPELINE-LANG-TRAIT] Language plugin trait
The single extension point. Implementations live in `deslop-core::lang::<name>`. Each implementation provides: (a) tree-sitter grammar factory, (b) file-extension filter, (c) per-language node-kind normalization rules that collapse identifier / literal / trivia nodes into their structural kind. The trait output type (`NormalizedNode`) is identical across languages so downstream stages are language-agnostic. v1 ships with `csharp` (`tree-sitter-c-sharp`), `rust` (`tree-sitter-rust`), `python` (`tree-sitter-python`), `dart` (`tree-sitter-dart`), `javascript` (`tree-sitter-javascript`), `typescript`, `tsx` (`tree-sitter-typescript`), `php` (`tree-sitter-php`), `fsharp` (`tree-sitter-fsharp`, source grammar `LANGUAGE_FSHARP` for `.fs`/`.fsx`), `go` (`tree-sitter-go`), `c` (`tree-sitter-c`, `.c`/`.h`), `cpp` (`tree-sitter-cpp`, sharing `lang::c`'s kind tables for C++ sources, headers and modules), `java` (`tree-sitter-java`, `.java`), and `bash` (`tree-sitter-bash`, `.sh`/`.bash`). The three are data: each implementation supplies one `LanguageSpec` table (identifier, extensions, grammar, comment kinds, kind mapping) and the trait's default methods do the parsing, so no plugin repeats adapter code ([CLONE-NOISE-RUST-TRAIT-ADAPTERS]). Adding a language = one `LanguageSpec` + one `LanguageParser` impl returning it + pinning the grammar version in `Cargo.toml`. Shared walking / interning plumbing lives in `lang::shared`; JavaScript, TypeScript, and TSX additionally share `lang::ecmascript` so their normalisation surface stays aligned.

### [PIPELINE-DISCOVER-FILES] File discovery
Walk the target path with the `ignore` crate, respecting `.gitignore` and Git's standard ignore rules. Filter by the set of file extensions contributed by registered `LanguageParser`s. Content-sensitive extensions — Osprey flavor selection ([LANG-CAND-OSPREY]) and shared `.h` headers routed between `c` and `cpp` ([LANG-CAND-CPP-HEADER]) — resolve through one shared `discover::resolve_language` function used by both batch discovery and the live session's incremental file reconciler (`pipeline/session/change.rs`), so cold scans and live edits never disagree on a file's parser identity. Additionally drop paths matching built-in or configured `[EXCLUSION-CONFIG]` `exclude` patterns — those files are never parsed. Every surviving path is registered with [STATE-FILE-REGISTRY] and downstream code traffics in `FileId`, never `Path`.

### [PIPELINE-NORMALIZE-AST] AST normalization
For each file, parse with the selected language's tree-sitter grammar and walk the resulting tree bottom-up, producing a `NormalizedNode`: a `kind`, its ordered children, a byte range and a file id. Identifier / literal / comment / whitespace nodes are collapsed to their structural kind so Type-2 clones (renamed identifiers) hash identically. Byte ranges are preserved and are the source of truth for any later rendering — line numbers are derived.

The synthetic `__file__` root spans the nodes normalization kept, not the tree-sitter parse root. The parse root covers leading and trailing trivia — a licence header, a comment block — that normalization has already dropped, so inheriting it reports bytes contributing zero nodes to the match: a whole-file occurrence opens on comments instead of the code it duplicates, and its start offset stops tracking edits that move that code. Real nodes keep their own span, because a declaration's braces belong to the duplication even when a comment sits between them. A file that normalizes to nothing keeps the parse root's span. Pinned by `crates/deslop-mcp/tests/issue_153_rescan_freshness.rs` ([LIVE-RESCAN-FRESHNESS]).

Heredoc text with no bytes is dropped: `tree-sitter-bash` closes every heredoc that ends on an expansion with a zero-width `heredoc_content`, which says nothing the expansion before it has not said. Every other literal with no bytes is kept, because an empty literal is still a literal: Go's empty raw string holds a zero-width content node, and dropping it would give an emptied string a different shape from the string it was copied from, turning one edited value into a structural difference. Pinned by the `edited-copies/go-empty-raw-string` fixture and the Bash AST golden.

#### [PIPELINE-NORMALIZE-AST-MASS] A node knows its own size
Almost every stage after parsing asks how many nodes a subtree holds: the fingerprint floor, the size of a sibling window, the alignment caps, the resolver that finds a fingerprint's node again. Answering by walking the subtree made each question cost the whole subtree, and a deeply nested file was walked once per level.

A node is therefore built once, with its children and its size, and neither changes afterwards. The size is read, never counted. The children are stored at their exact length with no spare capacity, because a corpus-scale run holds millions of nodes at once ([PERF-FLUTTER-TODO-MEMORY]).

**For AI.** `NormalizedNode::new(kind, children, byte_range, file_id)` is the only constructor; the child list and the cached mass are private, read through `children()` and `subtree_node_count()`. The mass saturates at `u32::MAX`. Pinned by `ast::tests::a_node_caches_the_mass_of_its_subtree`.

### [PIPELINE-NORMALIZE-AST-OPERATOR] Operators survive normalization

Every grammar here spells the operator of a binary, unary or compound-assignment expression as an **anonymous** token, and the walk above reads named children only. `alpha + beta` and `alpha - beta` therefore normalized to the same subtree with the same identifier frontier and the same literals: no stage downstream held any evidence that they differ. The pair measured `structural = 1.00`, `token_jaccard = 1.00`, `agreement = 1.00` — the engine's strongest evidence, made about code that computes a different answer. Sign errors and inverted comparisons are exactly the class of defect that survives review.

Behaviour-bearing anonymous tokens are therefore kept as leaves **carrying their own token**: the normalized kind is `__op__+`, never a shared `__op__`. Operators must not collapse the way identifiers collapse to `__ident__` and literals to `__literal__`, because collapsing them breaks the premise the digest rests on. Identifiers and literals collapse because a rename and a constant edit preserve behaviour, so equal hashes mean *the same code up to renames* and unequal hashes mean the code itself differs — the premise [PIPELINE-CLUSTER-CLOSURE] applies to pair admission. An operator swap is neither a rename nor a literal edit, so a shared placeholder makes `alpha + beta` and `alpha - beta` hash identically and the fingerprint asserts a sameness that does not exist. Every stage reading the digest inherits it: `structural` saturates at 1.00, `token_jaccard` echoes it, the LSH bands collide, and [FUSED-CONTENT-GATE] is left pricing four disagreeing frontier positions out of twenty as a ten-percent discount, still routing the pair as near-identical. Discrimination belongs in the fingerprint, not in a downstream gate correcting for it.

Type-2 recall is untouched. A consistently renamed clone changes identifiers and literals, which still collapse; it does not change its operators, so the operator leaves stay equal and the subtree still hashes identically.

The prefix keeps the operator namespace disjoint from every grammar kind, so an operator can never be confused with a named production that happens to spell itself `in`, `is` or `not`. The leaf is also a **position on the content frontier** whose raw bytes are the operator, which is what lets the content stage report *which* positions disagreed rather than only that the shapes did.

The list is an allowlist over token text, one list for every grammar because tree-sitter names an anonymous node by its own token: arithmetic, comparison, boolean (symbolic and worded), membership and identity, bitwise and shifts, compound assignment, null handling, and ranges. Framing stays out — brackets, commas, semicolons, colons, dots, arrows and the plain `=` of an assignment are already implied by the parent production, and keeping them would inflate every subtree with positions no two members can disagree on.

A grammar may instead name its operator: Bash's `test_operator` is a **named** childless node sitting in the parent's `operator` field. Such a node becomes an operator leaf carrying its own source text (`__op__-f`), under the same rule and for the same reason; the allowlist does not apply because the grammar itself has declared the node an operator. C++'s `lambda_default_capture` (`[=]` against `[&]`) is a named operator kind with no field and is kept the same way. Where a production opens with the token that decides its meaning and closes with framing — Bash's `<(` against `>(`, `[` against `[[` — only that first token is kept. Bash's `fallthrough` field (`;&`, `;;&`) is an operator field.

Operators are a **third** content population, belonging to neither the identifier nor the literal one. There is no substitution that turns `+` into `-`, so counting an operator as an identifier would report a broken rename, and counting it as a literal would report a data table; `literal_fraction` is measured over the identifier/literal vocabulary alone so a data table stays exactly as literal-dominated as it was. An operator that changed is `substance_varies` on its own evidence.

The same predicate is what `cluster_filters::body_shape` compares bodies by, so the signature-only and polymorphic suppressions no longer answer "these bodies are the same" about implementations that compute different answers. Pinned by `crates/deslop/tests/operator_drift_is_not_duplication.rs`, which asserts in the same run that a byte-identical control still buckets `identical` and still saturates — a normalization change wide enough to separate the operator families must not have separated everything.

### [PIPELINE-BOILERPLATE-FILTER] Boilerplate-only clone filtering
Language front-ends classify syntax-only scaffolding before fingerprinting. Import declarations, C# `using` directives, namespace/package headers, Python decorators such as FastAPI route declarations, and equivalent module prologues are treated as **boilerplate carriers**, not business logic. A subtree or sibling window made only from these carriers is excluded from structural fingerprints, sibling-extension windows, token LSH input, and embedding input by default.

Rationale: clone detection literature and mature tools normalize or filter irrelevant syntactic features before comparison. Repeated import blocks produce high-copy false positives that drown out actionable duplication. They are still useful style signals, so the renderer may emit a low-noise action hint rather than a clone warning.

C# special case: if the same non-static `using` directives appear across many files in the same project, the human-facing hint is `Consider moving repeated usings to a global using file` and links to the affected namespaces. This is not a clone cluster and contributes neither mass nor `duplicated_loc`. The JSON/AI report may carry the suppressed byte ranges as `boilerplate_hints` so an agent can propose a safe `GlobalUsings.cs` or project-file `<Using Include="..." />` change.

Configuration:

- Default: boilerplate-only clones are suppressed and no hint is emitted (`boilerplate.imports = "suppress"`).
- Opt-in diagnostic mode: `.deslop.toml` can set `boilerplate.imports = "report"` under `[defaults]` or `[language.<id>]` to include them as low-severity hints for teams that explicitly want import hygiene audits. This mode does not restore import-only clone warnings; it emits structured `boilerplate_hints` instead.
- No mode may rank import/using-only ranges above executable or declarative code clones.

### [PIPELINE-FINGERPRINT-MERKLE] Structural fingerprint (Merkle)
Bottom-up Merkle hash over `NormalizedNode`. Each node's hash combines its own `kind` string with the ordered hashes of its children using `blake3`. Each node stores `(hash, subtree_node_count, byte_range, file_id)`. Nodes whose subtree size is below `--min-nodes` are excluded from clustering per [DECISION-MIN-NODES].

#### [PIPELINE-FINGERPRINT-MERKLE-TABLE] A tree is hashed once
A subtree's hash depends on nothing but the tree, yet it used to be worked out again and again. The sibling-window pass hashed every child afresh at every level, so a file cost its nodes times its depth. And each time a later stage found a fingerprint's code again, it re-hashed the whole candidate to prove it had the right node — once per stage, for every member it read. In a profile of flutter/flutter, a fifth of the copy-recovery stage was that proof.

Four rules replace the repetition.

1. **One pass per file.** Fingerprinting a file computes each node's hash exactly once. That pass yields the subtree fingerprints and feeds the sibling windows. The order of the result does not change: subtrees first, then windows, narrowest first and left to right under each parent.
2. **A parsed tree keeps the hashes of its larger subtrees.** While a render holds a tree, it holds beside it the hash of every subtree of at least sixteen nodes. Proving a fingerprint's identity then costs the descent to its node, not the size of the code under it. A smaller subtree is cheaper to hash again than to store, and the kept hashes stay under a tenth of the tree on ordinary source.
3. **A kept hash is never a guess.** It is always the hash a fresh walk would give. Where two different subtrees could be mistaken for one another — zero-width neighbours of equal size — nothing is kept for either, and the hash is worked out afresh.
4. **No hash changes.** Every persisted fingerprint, cache entry and report id stays valid.

The gates count node digests, never time: a file is digested once however deep it is, and proving a fingerprint with the kept hashes digests no subtree of sixteen nodes or more.

**For AI.** `fingerprint::merkle`: `MerkleTable` (every node's hash by pre-order position, dropped when the file is done), `MerkleIndex` (`(start, end, nodes) → hash`, sorted, `MERKLE_INDEX_MIN_NODES`), `NodeHasher` (index first, re-hash on a miss). `sibling::collect_tree_fingerprints` is the one pass; `TreeSource::merkle` exposes a tree's index and `LazyTrees` builds it on first use; `tokens::resolve_fingerprint` is the indexed resolver every stage calls. Tests: `crates/deslop-core/src/fingerprint/merkle/tests.rs` (`a_tree_is_digested_once_however_deep`, `confirming_a_fingerprint_digests_no_large_subtree`, and parity of every table and index answer with a fresh walk).

#### [PIPELINE-FINGERPRINT-MERKLE-TYPE-REFERENCE] Type references belong to their enclosing code
Rust type annotations alone are not copied implementations. Generic types, type arguments, references, pointers, arrays, tuples, function types and scoped type identifiers retain their complete hashes and node counts in the enclosing declaration or expression, but do not produce standalone fingerprint candidates. This keeps `Vec<&str>` from becoming a duplicate across otherwise unrelated functions while preserving the evidence of a copied function that uses it. Implemented by `fingerprint.rs::is_type_reference`; pinned by `crates/deslop/tests/rust_issue_147_iter_collect_idiom.rs`, including its positive control asserting a real clone's files, occurrences, extent, kind, rank and canonical node count.

#### [PIPELINE-FINGERPRINT-MERKLE-ROOT] When the file root is a view

The synthetic `__file__` root is hashed like any node, because its children's hashes fold into it, and by default it is also a candidate view: a module copied whole — import line and all — is one duplication at the extent of the file, and the same-file collapse of [PIPELINE-CLUSTER-EXACT-SCOPE] publishes it there rather than as the declaration below the import. Two cases deny the root a view of its own; its children are fingerprinted either way.

- **It re-describes its only child.** [PIPELINE-NORMALIZE-AST] gives the root the extent of the nodes normalisation kept, so a file holding a single declaration yields a root whose bytes are that declaration's. Fingerprinting both reports one region twice — it double-counts in `clusters_total` and the duplication metric, and the embedding pass scores the two byte-identical spans a perfect match inside one file. The declaration is the view.
- **The file carries a prologue its language mandates.** An import is a line the author chose and may have copied with the code beneath it; Go's `package` clause is dictated by the directory the file lives in and would read the same whether or not anything was copied. A whole-file view claims it as duplication, and being the widest range in its file it would win the same-file collapse over the declaration actually copied: two Go files holding one renamed function each were published as `alpha.go:1-13` against `beta.go:1-13`, `package` clause included, and a file holding a type plus two functions was published whole against a two-function run in its counterpart. The root's children and the sibling pass carry the copy instead, so a whole-file copy is still reported at the extent of what was copied. The mandated clauses are named per language in `boilerplate.rs` (`is_mandated_prologue`); today those are Go's `package_clause` and Java's `package_declaration`.
- **A C translation unit holds preprocessor scaffolding.** C lists every `#include` and `#define` as its own top-level node, and [LANG-CAND-C-PREPROC] refuses them as clone evidence. A whole-file view still opens on that block, and as the widest range in its file it paired the includes, a copied helper and an uncopied `main` against a three-function run in another file: `print_array.c:23-100` against `print_object.c:27-83`. Such a root gets no view (`is_whole_file_scaffolding`); a C file copied whole is still one identical cluster over everything after its includes, the same rows in both files.

Implemented in `fingerprint.rs` (`is_viewless_root`). Pinned by `python_inherited_contract_boundary`, `js_ts_extensions`, `verbatim_subgroup_survives_noise` and `js_ts_false_positive_filters` (the whole-module view), `issue_343_sum_clamp_saturation` (the only-child rule), the Go scope contract every Go suite calls (`crates/deslop/tests/common/go_scope.rs`) with `cluster_extent_alignment` (the mandated prologue), `c_cluster_occurrences_never_pair_a_whole_file_with_a_function_run` and `a_c_file_copied_whole_is_one_identical_cluster_without_its_includes` (C scaffolding), and the per-language unit tests in `fingerprint/tests.rs`.

Token signatures use the bottom-up fold [PIPELINE-SIGNATURE-FOLD] and fingerprint-scoped fallback [PIPELINE-SIGNATURE-FALLBACK], specified in [signatures.md](signatures.md).

#### [PIPELINE-FINGERPRINT-SIBLING-HOST] A loop header is not a run of statements

Sibling windows ([DECISION-TYPE3-TWO-PASS]) are runs of two to eight neighbouring statements or declarations under one parent. In C, C#, JavaScript, TypeScript, Dart and PHP a `for_statement` holds its initialiser, condition and update as direct children beside the body, so a window over those children is either the bare header — `for (int i = 0; i < n; i++)` is an idiom every loop in the file shares, not a copy — or the header plus the body, which the `for_statement` subtree already fingerprints at the same extent. Neither adds evidence, so no window is emitted over a `for_statement`'s children; windows inside the body, and windows that include the whole loop as one sibling, are unaffected. Go wraps the three clauses in a `for_clause` and never formed such a window. Found when two C loops that shared nothing but `for (int index = 0; index < count; index++)` published as a nearly identical pair. Implemented in `sibling.rs` (`hosts_sibling_windows`); pinned by `c_headers_are_analysed_without_manufacturing_clusters`.

### [PIPELINE-CLUSTER-EXACT] Exact subtree clustering
Group `NormalizedNode` fingerprints by `hash` to propose exact candidate pairs. This covers Type-1 and normalized Type-2 deterministically in O(n). A hash bucket is not a cluster: each concrete pair must still pass [FUSED-STRATEGY-BOUNDED-MAX]. Candidate pairs are language-scoped by default per [CONFIG-CROSS-LANGUAGE]; the exact same hash may still be compared across languages when `.deslop.toml` opts into cross-language comparison.

### [PIPELINE-CLUSTER-EXACT-SCOPE] Inside one declaration the widest view is the finding

One duplication is fingerprinted at many depths, so several candidate views can cover the same region. Before pair admission, a same-file overlap run selects its physical view by authored scope and width only. When one view encloses another inside the same authored declaration, the enclosing view is proposed; otherwise the wider view is proposed when another copy matches its width ([PIPELINE-CLUSTER-EXACT-SCOPE-MATCHED]), with stable byte-range ordering as the tie-breaker — except where two views straddle each other and one of them is a declaration ([PIPELINE-CLUSTER-EXACT-SCOPE-STRADDLE]). Pair scores cannot choose a view because no pair has been admitted yet.

Declarations are read from the normalised tree and keyed by language. A view that is the declaration is treated as the enclosing authored scope. Pinned by the TypeScript, JavaScript, and F# scope fixtures, which assert proposed ranges and eventual admitted pairs without attaching a grade to a cluster.

#### [PIPELINE-CLUSTER-EXACT-SCOPE-STRADDLE] A view that is the declaration beats a view that cuts through it

Two views can overlap without either containing the other: one starts at a `namespace` line and ends in the middle of a method, the other is that method, modifier through closing brace. The first welds a cut-off body to whatever sits beside it — a namespace line, a class shell, a sibling member — and no author wrote that region. When two views straddle each other like this, the view whose range **is** a function-like declaration is the finding, whatever its width. Views where one contains the other are untouched by this rule: a whole file that holds a method whole is still the wider authored scope and still wins. Pinned by `issue_389_subsumption_modifier_straddle` (C#: the namespace-to-mid-method window loses to the authored `ReconcileEntries` method) and the `incremental-multilang` expectation table.

#### [PIPELINE-CLUSTER-EXACT-SCOPE-SCRAPS] A view that is the function beats a window that merely wraps it

A same-file window can enclose an authored function whole while adding only scraps around it — the two field declarations above a Dart accessor, a constructor line. Such a window is a view Deslop cut over a run of siblings, not something the author wrote, and it shares almost nothing beyond the function it wraps. When a window that is not itself a node of the tree encloses an authored function-like declaration and holds fewer than `admission.shared_subtree_min_node_count` nodes beyond it, the function is the finding, whatever the window's width. A node the author wrote — a class body, a module, a whole file holding the function — keeps the width rule of [PIPELINE-CLUSTER-EXACT-SCOPE] ([PIPELINE-FINGERPRINT-MERKLE-ROOT] says when the file root is such a view). Without this, one method of a seven-member family published as "fields plus method" while its six siblings published as methods. Pinned by `rename_needs_an_anchor` (Dart: every accessor publishes at its own extent).

#### [PIPELINE-CLUSTER-EXACT-SCOPE-MATCHED] A wider view is the finding only when another copy matches it

Width is evidence only when a copy has the same width. A view is **matched** when one of its copies — a view it is paired with in another file, or in the same file without overlapping it — holds, among its own top-level nodes, the kind of the view's first node and the kind of its last. A window that opens on a type declared just above a copied function, against copies that are only the function, opens on a kind no copy has: the extra rows are whatever the author wrote next to the duplication, not part of it.

A view with copies of which none holds both kinds is **unmatched**. A view with no copy of its own — it joined the cluster only through another view of the same region — is unproven: nothing speaks for or against its width. Between two views of one overlapping run, a matched view beats an unmatched one; in every other case the width rule of [PIPELINE-CLUSTER-EXACT-SCOPE] stands. A run of nodes of one kind — statements, dictionary entries, functions — is always matched, so the rule never decides between two readings of a homogeneous run. [PIPELINE-CLUSTER-EXACT-SCOPE-STRADDLE], [PIPELINE-CLUSTER-EXACT-SCOPE-SCRAPS] and the enclosing rule inside one declaration decide first.

Without this, cobra's yaml page generator published two option types and its pair of page-writing functions as one copy of the markdown generator's bare pair, and the types' rows counted as duplicated. Pinned by `cluster_extent_alignment::unmatched_width` (Go: two and three generators; the type never reaches an occurrence or `duplicated_loc`).

#### [PIPELINE-CLUSTER-EXACT-ADJACENT] A byte-identical run between unrelated neighbours stays whole

Two files can share an identical run of adjacent statements while each wraps it in code of its own: one opens on an interface and closes on an exported constant, the other opens on a function and closes on a class. The whole files are near-copies only because the run dominates them, and the extra rows at each end are not duplication. The synthetic file root is therefore read like a window over its top-level declarations for [PIPELINE-CLUSTER-EXACT-SCOPE-MATCHED]: a root whose first or last declaration has no kind in the other copy is unmatched, and the matched run is the finding at its full extent. A module copied whole still opens and closes on the same kinds in every copy, so it stays matched and keeps its whole-file view. Implemented in `cluster/matched.rs` (`top_level`). Pinned by `clone_extent_recovery::adjacent_calls::identical_adjacent_calls_keep_their_full_extent` (TypeScript: seven identical `axios` calls and their handler publish as one identical clone at lines 2-32 in both files, rank 1).

### [PIPELINE-CLUSTER-CLOSURE] Clusters are exactly the transitive closure of admitted pairs

Candidate generation may propose a pair through exact fingerprints, token LSH, or embedding neighbours, but proposal is not admission. [FUSED-STRATEGY-BOUNDED-MAX] evaluates structural similarity, token Jaccard, embedding similarity, and content similarity for that exact pair. Only a pair that passes the complete admission contract becomes an edge.

Clusters are formed as the connected components of the admitted-pair graph. No component-level average, edge selection, family score, label, or post-admission similarity judgement may add, remove, or redirect an admission edge. A bridge that passes admission legitimately connects its endpoints; a bridge that should not connect them must fail the pair admission rule. Tests pin the admitted edges and their closure.

Post-closure processing preserves admission decisions. [PIPELINE-CLUSTER-ELECT] separates structural families joined by a token bridge; [CLONE-NOISE-VERBATIM-SUBGROUP] preserves qualifying identical families when removing noise. Final group membership, labels and any further separation follow [CLONE-KIND-FOLD](taxonomy.md#clone-kind-fold-compare-the-actual-members). Calculate each surviving clone's mass under [RANK-MASS-SUM].

Pair evidence remains attached to the admitted edge. Published group fields follow [CLONE-BUCKETS-DUAL-LABEL](taxonomy.md#clone-buckets-dual-label-label-ownership).

### [PIPELINE-CLUSTER-CANDIDATE-CONTAINER] Container candidates obey the same pair admission rule

A class or sliding window is an ordinary candidate endpoint: it enters a component only through admitted pairs, and admission is never revised for it. A container that merely concatenates an existing family is removed under [PIPELINE-CLUSTER-ELECT-CONTAINER], so the family publishes at its own extent. It then follows [PIPELINE-CLUSTER-CLOSURE].

### [PIPELINE-CLUSTER-ELECT] A token bridge may not weld two structural families into one cluster

Clusters are the connected components of the admitted-pair graph, and that graph carries two kinds of edge. A **structural** edge joins members whose normalised subtrees hash to the same value — the same code, up to the identifier and literal renames normalisation erases. A **token** edge joins members an LSH band collision found merely similar. Transitive closure treats them alike, so a single token edge is enough to weld two structural families into one component.

The component that results is a clone of nothing. Its members do not agree, so every content measure over the union reads low, the report demotes or hides it, and both real families are lost *to the presence of each other*. The loss grows with the corpus: the more code a scan reaches, the more token bridges it finds. On the `Polly` corpus a parameter-list family and a 628-occurrence mega-cluster of unrelated shapes reached the report exactly this way.

The rule holds inside **one language** and is not applied outside it. Two normalised subtrees of one grammar differ because the code differs; two subtrees of *different* grammars differ because the grammars do, and nothing follows about whether either is a copy of the other. A component spanning languages exists only because [CONFIG-CROSS-LANGUAGE](exclusion.md#config-cross-language) was opted into, so splitting it per language would delete precisely the finding that opt-in asks for. Such components are left whole, as is any component whose languages cannot be resolved.

Families of **two or more members** are the unit, taken before any signal is measured, and the members belonging to none are dropped. Splitting on the digest is safe in the direction that matters: two distinct hashes mean two distinct normalised subtrees, and no rename and no literal edit can produce that, because normalisation collapses exactly those.

A family is not yet a finding, because one duplication is fingerprinted at many depths and each depth is its own family. Families are first merged into the **regions** they cover: two families describe one region when every occurrence of each shares bytes with some occurrence of the other. That is [PIPELINE-CLUSTER-SUBSUME]'s own coverage question, asked here so this pass never answers it — a copied method and the statement run inside it stay in one cluster, where the same-file overlap collapse and subsumption elect between the views.

One-way coverage is not a nesting. A shallow shape duplicated across four files encloses a two-file clone in two of them and covers code that clone never reaches in the other two, so neither is a view of the other and both are real findings. Such a bridge is exactly what welds two disjoint clones into one component, and merging only on *mutual* coverage leaves it in its own region rather than gluing the corpus back together. Mutual coverage also fails one way when an enclosing view reaches **fewer** files than the run nested inside it — a whole-module shape shared by two files, and the function shape inside it that also appears in a third. Nothing was welded there, and splitting it would publish the enclosing view as a narrower cluster beneath the spread floors that were suppressing it — a false positive manufactured out of a finding the report had correctly withheld (`python_issue_112_dict_fixture`).

A component is therefore split only when it spans **two or more regions** *and* two of those regions **share no byte**. Disjoint bytes are what make two regions distinct code, and distinct code is what a token edge welds. Where a component is split, it becomes one cluster per region: such a component is a merge, not an N-way clone, and reporting the regions separately publishes strictly more true duplication than reporting their union. A component covering **one** region is left whole — an ordinary Type-3 cluster with a fringe of near-misses is one region, and its fringe members are occurrences a reader wants.

The mechanism is [CLONE-NOISE-VERBATIM-SUBGROUP]'s, one layer earlier and keyed on the subtree digest instead of the source bytes; both share `cluster_filters/family.rs`. Implemented in `cluster_filters/structural_families.rs`, run from `pipeline/session/render.rs` directly after closure. Pinned by `crates/deslop/tests/csharp_merged_clone_families.rs`, where a summing loop copied across two files and a multiplying loop copied across two more are each reported alone and, without this rule, reported **nothing at all** when scanned together; by the unit tests in `cluster_filters/structural_families/tests.rs`, which hold the region cases the E2E cannot reach — the four-file bridge, the nesting that must survive it, and the enclosing view whose nested run reaches a file it does not; and by `config_can_enable_cross_language_clusters` in `crates/deslop/tests/cross_language.rs` for the language boundary.

#### [PIPELINE-CLUSTER-ELECT-EXHAUSTIVE] The split is checked against every placement of three families

Mutual coverage is not transitive: a family can cover two others that do not cover each other, so the regions built along the way depend on the order families are met in. What the split publishes must not. Every placement of three two-member families over four spans (overlapping, adjacent, enclosing) in two files — 262,144 placements — is split in all six family orders, and each must publish the same regions or keep the component whole in every order. Implemented in `cluster_filters/structural_families/tests/region_exhaustive.rs`.

### [PIPELINE-CLUSTER-ELECT-CONTAINER] A concatenation of a family is not a finding

A token edge can also weld a structural family to the views that merely *contain* it — the class holding seven shape-identical methods, the sliding window spanning two of them. Left inside the component they destroy it from within: they glue every occurrence in a file into one overlapping run, and the same-file overlap collapse then publishes the family as one container occurrence per file. Seven findings become two, and the constructors, fields and imports between the methods are counted as duplicated.

So before the region question is asked, members that **concatenate** a family are elected out of the component. A member concatenates a family when all of the following hold, each measured, none a heuristic in isolation:

- the family **outnumbers** the member's own family — the container cannot express the occurrences it swallows;
- the family supplies at least **two thirds of the member's bytes** — the boundary between "this duplication plus code that is not duplicated" and "a view of a finding that is real at full extent"; an encloser most of whose bytes are its own code is the extractable view subsumption must be allowed to elect;
- every family occurrence carries the **copied-block node floor** (`VERBATIM_OVERTURN_MIN_NODES`, 16 nodes) — a run of byte-equal idiom lines, four `assert` statements that are most of a small test helper, confers no container standing however much of the umbrella it covers;
- the member strictly encloses **two or more** family occurrences, and the family **overflows** the member's own family — or encloses one, when the member's own family is itself reportable and the enclosed family continues past it *in the member's own file*. One enclosed occurrence with no same-file continuation is ordinary nesting.

The overflow test carries one forfeit: a view family whose own occurrences overlap one another in a file — sliding windows tiling a sibling row — forfeits the no-overflow exemption outright. The tiling counts the shared siblings twice, so its coverage is not an occurrence list a report could publish. A family that genuinely covers the enclosed family whole keeps its members: the window is the finding, and the shapes inside it are its fine structure.

Implemented in `cluster_filters/structural_families/containers.rs`. Pinned by the container cases in `cluster_filters/structural_families/tests/container_tests.rs` and end-to-end by `rank_structural_only_policy` (all seven method occurrences at whole-method extents) and `rename_needs_an_anchor` (the published family windows contain the endpoint literal they were previously elected to exclude).

### [PIPELINE-CLUSTER-SUBSUME] Cross-cluster subsumption
One physical duplication can be fingerprinted at several AST depths and therefore appear as several closure components covering the same bytes. Subsumption removes duplicate views; it never changes the membership of a component and never recomputes admission.

Two components describe the same physical duplication only when their occurrences pair by containment in the same file. Either they pair one to one, with each copy of one containing, or contained by, one distinct copy of the other. Or one reads the other at a coarser grain: every copy of the wider view lies in a file of its own and holds the same number of the other's copies, and each of those copies sits in exactly one of them. Two wider copies in one file never stand in for the copies they hold: they are two places in that file, and the copy repeated inside one of them is a duplicate the wider pair does not report. The blocks repeated twice inside each of two vite HMR tests are judged CLEARLY IN beside the test pair (corpus register), and so are serde's `Token::Seq` runs repeated inside each of two tests. A broad window that holds two copies of an identical setup while its partner holds one cannot stand in for them. A shape-only view reports no duplication, so a wider view that strictly encloses it, with some of it inside each of its own copies, re-describes it however unevenly ([CLONE-BUCKETS-STRUCTURAL-ONLY](taxonomy.md#clone-buckets-structural-only-shape-only-is-not-duplication)). Bare intersection and one-way coverage are insufficient. A view naming a file the other does not name is never dropped. An exact fragment nested inside an edited enclosing clone is the same duplication read narrower, so the enclosing view survives it. A stronger subset the fold publishes is not such a fragment: it is its own finding beside its family and beside every view enclosing that family ([CLONE-KIND-FOLD](taxonomy.md#clone-kind-fold-compare-the-actual-members)). Bronze's and Silver's byte-identical interior in `csharp-merge-defaults` stays listed beside the three near-miss tier methods (`one_lens_per_occurrence_anchored_at_the_occurrence_first_line`), as the identical body pair of `dart-forwarding-duplicate-route` stays beside its five wrappers (`wrappers_sharing_a_body_keep_the_family_visible`). Clone and shape-only views are subsumed in separate passes and meet once visibility is known: a shape-only view that a *visible* clone re-describes this way is absorbed by it, so the one-line increments nested inside `dart-type3`'s two methods (three `x = x + n` statements, two in one method and one in the other) are not listed beside the near-miss method pair that encloses them (`type3_enclosing_method`). Only a published view absorbs: a clone the noise filters hide releases the shape-only views inside it, so the keyword-argument constructor pair of `python-issue-100-kwargs-ctor` is hidden and its three shape-only findings stay listed (`python_issue_100_kwargs_ctor`).

When two components describe the same duplication, the survivor is selected by file coverage, physical enclosure, occurrence coverage, duplicated mass, and stable cluster-id tie-breaking in that order. Structural, Jaccard, embedding, content, rename, literal, pair classification, and any presentation label are forbidden inputs to that survivor order. A view is published when no published view describes the same duplication and outranks it; every other view is absorbed by one that does. That is a property of the published set, not of the order views were met in, so whatever a view absorbed is judged again against the views that remain when it leaves the report ([PIPELINE-CLUSTER-SUBSUME-KERNEL]).

Pinned by the one-to-one, even-holding, same-file-windows and split-and-merge cases in `crates/deslop-core/tests/cluster_subsumption/region.rs`, the repeated `Token::Seq` runs in `crates/deslop/tests/rust_escaped_string_literals.rs` and the three repeated C# transitions in `crates/deslop/tests/cluster_extent_alignment/same_file_tail.rs`. Assertions must prove the survivor's files, occurrences, ranges, and mass; pair scores cannot be asserted on a cluster.

#### [PIPELINE-CLUSTER-SUBSUME-STRADDLE] Two views that straddle a nested view are padded readings of it

Two admitted windows can overlap without either containing the other: a byte-identical block with one differing statement kept on its left in one view and one differing statement kept on its right in the other. Each window clears the content floor on the strength of the block it shares, and their union does not, so neither can absorb the other and both would reach the report — the same block published twice, under two extents that each count a line the other refuses.

Before deciding whether overhangs are padding, overlapping two-file windows that are identical or nearly identical are joined into the run they read. Their complete union must be one normalised shape in both files, its endpoints must be sibling boundaries in both parse trees, and the union itself must be admitted as an identical or nearly identical clone by the same pair measurement every fingerprinted view passes, under the same content scope — two windows inside a function pay the interior-window rule ([FUSED-CONTENT-GATE], [FUSED-CONTENT-GATE-INTERIOR], [CLONE-KIND-FOLD]) — so a joined run is admitted by nothing weaker than any other view. This preserves a copied run longer than the eight-statement window limit whether the copy is verbatim or renamed: the sync and async `AdvancedCircuitBreaker` specs share eleven renamed checks, and that run is one nearly identical finding at its full extent, not three overlapping fragments of it. Two padded windows around a shared block are not joined, because their union fails the content floor the block alone cleared. Joining only adds: a run is a new view wider than any window the scan fingerprinted, and every window stays in place, because enclosure is the kernel's verdict and a window is the core, or the partner, the straddle rule reads when a run's padded neighbours reach it. When the bytes prove the union is copied but no valid sibling run can be formed, neither window is dropped as padding.

When the union is not a complete copied run, and two components name the same files, each view has one occurrence per file, every occurrence of each overlaps its same-file counterpart, and a third component lies strictly inside both in every file, an unsupported straddling view is dropped. A separately admitted clone wholly within the view's exclusive overhang in every file proves that the overhang is copied code rather than padding, so that view stays. If neither view has such evidence, both are dropped and the nested view is the finding. Straddles are looked for among the published views; their file set is resolved again without the removed views, so whatever either had absorbed is judged again. Two overlapping regions with no admitted view nested in both stay two findings: a shared byte, a half overlap, or an overhang is never enough on its own.

The one-occurrence-per-file condition matters when a file contains repeated, shifted copies. In that case a geometric overlap may pair different occurrences, and a nested fragment cannot establish that two complete admitted windows are merely padding around one clone. Keep both windows unless ordinary same-region subsumption can identify one as the redundant view. This preserves the full copied extension-method families in `FSharp.Data.Html.Core/HtmlOperations.fs` (`fsharp_call_target_families`) while the cross-file padded-window controls still publish only their common block.

Implemented in `cluster/copied_runs.rs` and `cluster/subsume/kernel.rs`; pinned by `copied_straddling_windows_are_not_discarded_without_a_join`, `copied_overhang_keeps_its_full_window`, `two_windows_straddling_one_nested_view_publish_that_view`, `a_view_that_yielded_to_a_straddler_is_released_when_it_dies` and `a_view_nested_in_only_one_straddler_leaves_both_published` in `crates/deslop-core/tests/cluster_subsumption/straddle.rs`, by `renamed_windows_join_into_one_nearly_identical_run`, `a_view_nested_in_an_admitted_extent_is_kept`, `windows_whose_union_is_shape_only_stay_separate` and `similar_windows_are_never_joined` in `cluster/copied_runs/tests.rs`, and by `cross_cluster_collapse::{long_verbatim_statement_run_is_one_complete_clone,padded_windows_straddling_a_verbatim_block_publish_the_block}` and `clone_extent_recovery::circuit_breaker_sync_async_copy_is_one_complete_run` end to end.

#### [PIPELINE-CLUSTER-SUBSUME-KERNEL] Survivors are a property of the published set, not of scan order

The views over one file set, with the survivor order between every pair that describes the same duplication, form a directed graph: an edge runs from the preferred view to the view it re-describes. The published set is that graph's kernel — no published view is outranked by another published view, and every unpublished view is outranked by a published one. It is found by publishing, in rank order, whichever undecided view no undecided or published view outranks, and absorbing every undecided view of its region as it goes. A view whose absorber is later removed, whether outranked or dropped as a straddler, is therefore judged again against the views that remain, and nothing a removed view absorbed is forgotten.

Implemented in `cluster/subsume/kernel.rs`; pinned by `a_view_released_by_its_absorber_is_judged_against_the_views_that_remain` in `crates/deslop-core/tests/cluster_subsumption/release.rs`, and by the report contract every subsumption test holds its result to: survivors in rank order with unique ids and the mass [RANK-MASS-SUM] gives them, no two survivors describing one duplication, and every unpublished view re-described by a survivor over its own files or straddling a nested view a survivor reports.

#### [PIPELINE-CLUSTER-SUBSUME-CYCLE] A cycle in the survivor order is decided by coverage, mass and id

Three views can each outrank the next: enclosure decides one pair, and the coverage-mass-id order decides the other two crossed pairs the opposite way. Then no view of the cycle is free of an undecided rival and no kernel exists. The view that leads on occurrence coverage, duplicated mass and stable id is published, and every other view of its region is absorbed by it — the tie-break the survivor order already ends in, applied once more. The region is still reported exactly once.

Pinned by `three_views_that_outrank_each_other_in_a_cycle_publish_the_leader` in `crates/deslop-core/tests/cluster_subsumption/release.rs`.

#### [PIPELINE-CLUSTER-SUBSUME-FILESET] Views are judged only against views over exactly their own files

Every verdict above needs both views to name the same set of files: same-region coverage pairs each occurrence with a same-file partner in both directions, and a straddle demands file coverage both ways before it looks for a core, whose own occurrences must lie inside both straddlers in every file. Two views over different file sets therefore always keep each other, and a view is only ever absorbed, released or chosen as a core within its own file set.

Each file set is resolved on its own, in rank order. On the Flutter corpus that is the difference between 217,045 views squared — a stage that held one core for half an hour without a record — and a sum of small squares. No verdict changes.

The stage reports its counts — views, file sets, pairs evaluated, same-region pairs, absorptions, cycles, straddle rounds and straddlers — in a completion record and a fixed-interval progress record ([PIPELINE-OBSERVABILITY-STAGES]).

Pinned by `each_file_set_is_judged_on_its_own` and `disjoint_file_sets_are_never_compared` in `crates/deslop-core/tests/cluster_subsumption/release.rs`.

### [PIPELINE-DETERMINISM] Cross-run determinism
Two runs of the pipeline over an unchanged corpus produce bit-identical deterministic output: identical MinHash signatures (blake3 XOF, fixed k-gram ordering), identical pair evidence (`token_jaccard` compared bit-for-bit), identical admitted pairs, closure components, cluster ids, mass, and ranking. Determinism is what makes persisted processing ([PIPELINE-INCREMENTAL]) sound and cluster ids stable across sessions. The embedding/ANN layer is the only approximate stage and is bounded separately ([FUSED-EMBED-PROVIDER]); a missed ANN neighbour only loses recall, never changes an already admitted pair.

Determinism holds over corpus *state*, not edit history: identical paths and bytes produce an identical report whatever sequence of edits got there. Every pipeline ordering is therefore keyed by workspace-relative path (with the registration id only as a tie-breaker), never by `FileId` alone — ids are append-only, so removing and restoring a byte-identical file would otherwise reorder the corpus, move the LSH star centre, and change rendered ranges and metrics for identical source. Rendered occurrence order follows the same path-ordered corpus. Pinned by the LSP `history_determinism` suite, which cycles a config exclusion over live files and asserts the restored report is field-for-field identical.

A cluster id names exactly one finding. It is derived from the smallest member's digest and the members' workspace-relative paths, and — for every cluster after the first sharing both — from its position rank among them: two copies of one shape inside one file feed the digest the same shape and the same path, and rank is what still tells them apart. The first cluster of a source is named by the source alone, so a finding keeps its id when another copy of its shape appears after it, and an edit above a finding does not rename it. Implemented in `cluster/identity.rs`; pinned by `cluster_id_uniqueness::no_two_published_clusters_share_one_id` and `two_same_shape_copies_in_one_file_get_two_ids`.

### [PIPELINE-OBSERVABILITY-STAGES] Long stages emit bounded aggregate records, never per-item events

Every corpus-scale stage reports what it did as aggregate gate counters in a completion record at `info`, plus fixed-interval progress records for stages long enough to be mistaken for a hang — so a default-level run of a large corpus is distinguishable from a stuck one, and the record volume is bounded by how long a stage runs, never by how much work it does. Per-item events in corpus-scale hot paths are `trace`: one `debug!` per measured pair produced 793,076 records on the corpus that motivated this, burying the stage events and measurably slowing the stage being diagnosed. Records carry counts, elapsed milliseconds, and substage attribution (`read_ms`/`parse_ms`/`fingerprint_ms`/`signature_ms` on `fingerprint corpus built`; gate counters on the shared-subtree rescue tally; `stage`/`clusters`/`elapsed_ms` on `cluster stage complete`) — never file contents or user paths. A completion record is emitted even when a stage found nothing: an absent event and an empty population are otherwise indistinguishable in a log.

#### [OBSERVE-FOOTPRINT] Memory figures are the process's physical footprint, read in-process

Stage records log memory as `footprint_mib`: the figure the operating system holds against the process, the one Activity Monitor and Task Manager show. macOS reads `proc_pid_rusage` `ri_phys_footprint`, which counts compressed and swapped pages; Linux reads `VmRSS` plus `VmSwap` from `/proc/self/status`; Windows reads the private commit. The read is one system call, never a child process. The figure it replaced was `ps`'s resident set, spawned per record: it left compressed memory out, so a server the OS charged 2.1 GB logged 105 MB. `footprint_sees_memory_the_process_touches` pins that memory the process touches shows up in the figure.

#### [PERF-FLUTTER-TODO-MEMORY] Every corpus-scale collection is held once, at its exact size, for as long as it is needed

A large workspace has about a million fingerprints. At that size, each spare copy or idle buffer costs hundreds of megabytes, so every stage that holds corpus-wide data follows four rules.

- **One copy at a time.** Records build straight into their final layout. Parallel shards merge in order into vectors sized to the exact total, so no stage holds a per-file buffer beside the flat one. Signatures stay in one contiguous segment per shard (per file when the parse store is in use), read through a borrowed view, rather than being merged into a second vector. Repeated signatures are dropped as each file is parsed ([LSH-SIGNATURE-INTERN]), never held raw until the shards merge.
- **Exact size.** Collections that live for the whole scan, such as tree child lists and the store's entry lists, are shrunk to their length. Collections a live edit reshapes give back spare capacity after a burst ([LIVE-SCHEDULER-HEAP-STEADY]).
- **Never past last use.** Normalised trees are not kept between passes; a pass parses them from held sources when it needs them ([PIPELINE-INCREMENTAL-ANALYSIS-TREES]). Candidate pairs stream from band collisions into the gated set, with no unfiltered pair vector in between.
- **Caches have a budget.** A tree-sitter tree costs about forty times its source. So the re-parse cache keeps trees up to a fixed number of source bytes and evicts the least recently used file. Per-range memos and the overlap measurer's endpoint views are capped too. An evicted entry is re-derived when it is next needed, so a budget costs time, never a result.

Stages record memory at their boundaries as `footprint_mib` ([OBSERVE-FOOTPRINT]). A live session's ceiling is in [LIVE-SCHEDULER-MEMORY-CEILING]. Pinned by `cluster_filters/snippets/tree_store/tests.rs` (eviction, re-insertion and over-budget files), `pipeline/session/store_segment_tests.rs` (segmented signatures), `pipeline/corpus/shards/tests.rs` (no raw signature per record) and the `memory`, `memory_live` and `memory_lsp` heap targets ([TEST-MEMORY-BINARY]).

#### [PIPELINE-SHARD-PERSISTENT-POOL] Parallel stages share one persistent worker pool

Every sharded pipeline stage — fingerprinting, candidate-pair measurement, copy recovery, content gating, noise splitting and cluster folding — dispatches work onto one process-wide persistent worker pool owned by `crates/deslop-core/src/state.rs` and sized by `worker_budget()` ([CLI-ARG-JOBS]). Calling `std::thread::scope` inside a per-batch loop spawns fresh OS threads on every iteration, churning per-thread allocator state and inflating physical footprint. A single persistent pool creates its threads once, reuses them for every subsequent stage and live edit, propagates pool-creation failure through `CoreError::WorkerPool` rather than silently falling back, preserves worker spawn order independent of completion timing, and exposes a monotonic `threads_spawned` counter logged at `render complete`. Pinned by `shard::tests::repeated_map_chunks_reuses_persistent_pool_threads` and `shard::tests::worker_states_follow_spawn_order_not_finish_order`. The rule and its history: [DECISION-WORKER-POOL](decisions.md).

### [PIPELINE-INCREMENTAL] Persisted processing — the parse store
Deslop persists processing to disk and re-derives only what changed. Each stored artefact is a computation result addressed by exactly the content that determines it, and [PIPELINE-DETERMINISM] makes the stored result bit-identical to recomputing it — a content-addressed store with correctness invariants, not a discardable accelerator hint. "Cache" survives in the surface names (`.deslop/cache/`, `cache_stats`, `FingerprintCache`) and in hit/miss vocabulary; the semantics are the ones this section states.

The parse store holds one blob per `(language_id, tool_version, min_nodes, source_byte_hash)`. The hash is `blake3` over the file's **raw bytes** — never over a decoded string. A lossy decode collapses every maximal invalid UTF-8 subsequence to one U+FFFD, making the key non-injective: byte-distinct files share one entry and the second is served the first's tree and fingerprints (gh #382, pinned by `crates/deslop/tests/cache_key_lossy_utf8_collision.rs`). A hit rehydrates the structural fingerprints, the normalised AST, and the per-fingerprint MinHash signatures ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]) from a compact little-endian binary blob, so unchanged files skip tree-sitter *and* signature construction entirely; a miss parses the file, builds fingerprints and signatures, and persists the bundle. Before a hit is served, the fingerprints are re-derived from the rehydrated tree and compared with the stored records: any disagreement voids the blob — the stored signatures are positionally bound to the stored fingerprint list, so they are unattributable the moment that list cannot be reproduced — and the file takes the miss path, whose store self-heals the blob. Any mismatch on the key — tool upgrade, grammar pin, `--min-nodes` change, source edit — degrades gracefully to a miss; stale blobs never leak into a run.

**Activation.** On by default on every surface. Incremental analysis is a first-class path, not a bolt-on: the LSP runs on it permanently, and a batch CLI run is just "incremental starting from an empty store". `deslop --no-incremental` opts out per invocation for callers that must not write to the tree at all; `[analysis] incremental = false` in `.deslop.toml` ([CONFIG-INCREMENTAL-OPTOUT]) opts the whole workspace out on every surface without a flag. Stats land on every report as `cache_stats { hits, misses }` at top level. Text renderer surfaces them as `cache: N hit / M miss`.

**[PIPELINE-INCREMENTAL-INVALIDATION] Invalidation is addressing, not bookkeeping.** The store cannot serve a stale parse, because a stale parse is *unaddressable*: the blob's filename is `blake3(file contents)`, under path segments for language, tool version, and `min_nodes`. Edit a file with nothing watching — an agent writing, a `git checkout`, an editor with the LSP stopped — and its content hash changes, so the lookup lands on a path that does not exist and the file is re-parsed from disk. There is no mtime heuristic, no watcher-maintained index, and no invalidation step that could be skipped or get out of sync.

Two further properties make persistence-on-by-default safe for the CLI:

- **Corpus membership never comes from the store.** Every run performs a fresh discovery walk, so files added or deleted while nothing was watching are picked up regardless of store state. A deleted file's blob is orphaned — never consulted, kept as revert reuse until [PIPELINE-INCREMENTAL-RETENTION] prunes it.
- **A warm run and a cold run agree.** Wiping `.deslop/cache/` changes the `cache_stats` counters and nothing else about the report. The store never defines results — the source tree is the only source of truth; persistence only decides how much of it must be re-derived.

The one artefact that *can* go stale is the live state file `live-report.json` ([LIVE-STATE-FILE]) — a whole-report snapshot, not a content-addressed entry. The CLI never reads it. The LSP seeds from it for instant warm-start and immediately runs a cold pass that replaces it, reporting `Running` until that pass installs ([LIVE-CACHE-SEED]).

**Layout.** `<root>/.deslop/cache/fingerprints/<language_id>/<tool_version>/<min_nodes>/<source_byte_hash>.bin`. Shares `.deslop/cache/` with the embedding cache from [FUSED-EMBED-PROVIDER]; the two layers invalidate independently.

**Format.** `u32` magic, then a 32-byte **binding digest** ([PIPELINE-INCREMENTAL-INTEGRITY]), then the payload: a recursive `NormalizedNode` tree (`u32 kind_len`, kind UTF-8 bytes, `u64 start`, `u64 end`, `u32 child_count`, children...), then `u64 fingerprint_count` followed by one `{ [u8;32] hash, u64 start, u64 end, u64 node_count }` record per fingerprint, then `u64 signature_count` followed by one 128×`u64` MinHash signature per fingerprint, positionally 1:1 with the fingerprint records. Decode rejects any blob whose signature count disagrees with its fingerprint count, and any blob whose payload does not consume the file exactly. No serde, no schema drift: the magic + tool-version path segment bracket every format change — the pre-signature and pre-digest layouts' magics decode as a plain miss and their blobs are rewritten in the current format.

### [PIPELINE-INCREMENTAL-INTEGRITY] A blob is bound to its address

The filename alone proves nothing about the bytes inside it: a corrupted payload keeps its filename, and a blob moved, swapped, or copied to another valid address decodes cleanly there. Both were reproduced serving wrong reports — corrupted MinHash payloads flipped `token_jaccard`, and a two-blob swap exchanged two files' rendered spans and buckets — so blob trust is part of the accuracy surface, not an optimisation detail.

Every blob therefore carries a BLAKE3 **binding digest** over its payload and the full address that wrote it: language id, `min_nodes`, source-byte hash, the layout revision (the magic), the signature width, and a **semantic epoch** — a constant bumped when parsing, normalisation, fingerprinting, or signature construction changes meaning without changing layout, deliberately independent of the reused `0.0.0-dev` package version in the directory path. A lookup recomputes the digest from its *own* address before decoding anything. Corruption anywhere in the file, a blob under the wrong source hash, a blob copied across a language or `min_nodes` partition, trailing bytes, and a stale epoch all fail identically: a plain miss that re-parses from source and self-heals the blob, with the next pass hitting cleanly.

Corrupt bytes may never crash the run either, and the digest is verified **before** a single payload byte is decoded — so ordinary corruption never reaches an allocation path at all. The bounds behind it hold even for a payload whose digest checks out:

- **The read is bounded on the read, not on a prior measurement.** One handle does both jobs: the length comes off the opened file and the read is taken one byte *past* `MAX_BLOB_BYTES` (256 MiB), so a file that another binary grows mid-read is observable and refused rather than silently truncated into a valid-looking prefix. The buffer is reserved fallibly — an allocation the machine cannot satisfy is a miss, not an abort.
- **Every decode-side length field is proven against the bytes actually remaining** before it sizes an allocation, so a corrupt count degrades to `InvalidData` rather than a capacity-overflow abort.
- **A global node budget bounds the whole tree** (`MAX_DECODED_NODES`, 4 M). The byte bound alone is not enough: an encoded node costs 24 bytes on disk but a resident one costs several times that, so counts that pass the remaining-bytes test could still multiply into an allocation many times the file size. The budget is claimed per node *including the child slots that follow it*, so an absurd child count is refused before its `Vec` is reserved. `MAX_AST_DEPTH` bounds one path; this bounds a wide-but-shallow tree, which the depth guard cannot see.

After the digest verifies, the served hit is still cross-checked by re-deriving fingerprints from the rehydrated tree ([PIPELINE-INCREMENTAL]), defence in depth against an encoder bug the digest would faithfully sign.

**The semantic epoch is the one lever no equivalence test can pull.** Every other invalidation axis is addressed: change the source, the language, `min_nodes` or the blob layout and the lookup lands somewhere else. Change what a parse *means* — normalisation rules, a grammar pin, fingerprinting, signature construction — without changing the layout, and in a development build (where `tool_version` is the permanently-reused `0.0.0-dev`) every stored blob stays addressable. A warm run then serves the pre-change analysis, and no warm-versus-cold comparison can detect it because both sides are stale together. Release builds are stamped with their own version and partitioned on their own, so this can only ever mislead a development store. What catches a forgotten bump is the goldens that pin the pre-change analysis: the per-language `Sample.expected.ast` dumps ([PIPELINE-NORMALIZE-AST]) for parsing and normalisation, and the two committed report goldens for fingerprinting and signature construction. Each names the constant in its failure message, so the change that must bump it is the change that is told to, and `fpcache::tests::the_blob_format_revisions_are_pinned` makes the bump itself deliberate from the other direction.

Pinned end-to-end by `crates/deslop/tests/cache_blob_integrity.rs` (tampered signature payload, same-partition blob swap, cross-language blob copy, truncation / trailing garbage / zeroed interior — each asserting exact miss accounting, truth-report equality, and clean healing) and at the unit level by `crates/deslop-core/src/fpcache/tests.rs` (wrong-address bindings, superseded magics, count and length bombs with valid digests, oversized files).

**Failure modes.**

- Corrupt, truncated, misaddressed, or oversized blob → treated as a miss, logged at `warn!`, overwritten by the next successful parse.
- Cache directory unavailable (permissions, read-only fs) → `FingerprintCache::open` fails, the pipeline falls back to the full parse path for the affected language, logs `warn!`, keeps running.
- Blob write fails (e.g. disk full) → `warn!`, return the in-memory result, pipeline continues.

Zero-zero stats indicate the pass ran without the store (`--no-incremental` passed, the `[analysis] incremental = false` config opt-out ([CONFIG-INCREMENTAL-OPTOUT]) applied, or discovery yielded nothing). Any non-zero counter proves the store was consulted.

**Scope.** [PIPELINE-INCREMENTAL] governs persistence for the parse stage and for the per-fingerprint MinHash signatures stored beside it ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]) — the dominant cost of the LSH block. Everything further downstream recomputes in full on every pass regardless of how many files changed, except candidate pairing inside a live session ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]). Making that remaining cost track the size of the change is the rest of [PIPELINE-INCREMENTAL-ANALYSIS].

### [PIPELINE-INCREMENTAL-RETENTION] The store prunes itself after every full pass

A full pass is the one moment the live blob set is exactly known — every admissible file was read, so every blob the corpus can address is enumerable. Retention runs there and only there: never on a single-file change pass, and never when the store is disabled (the opt-out leaves the store untouched, [CONFIG-INCREMENTAL-OPTOUT]).

- **Nothing is deleted while the store is under budget.** Two classes of blob look useless and are not. An **orphan** — a blob in the current partition whose source bytes left the corpus — is exactly the content-addressed reuse set for a revert or a branch switch, and [PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE] asserts a revert full-hits the store, so eager removal is a recall regression against that contract. A blob under **another tool version** is unaddressable by *this* binary but may belong to a different one still running against the same workspace — an LSP from the installed VSIX beside a freshly-built CLI. Deleting it destroys that binary's store for no space gain, so retention classifies it and leaves it.
- **Over budget, eviction is by class, then age.** The classes in precedence order: **other-version** blobs first (this binary can never address them), then **orphans** (the current corpus does not reference them), then **live**. Within a class, oldest modification time first, path as the deterministic tie-break, stopping the moment the store fits. Class outranks age in both directions: the newest other-version blob is evicted before the oldest live one. Blobs under other `min_nodes` partitions of the current version count as live — a different invocation may still address them — and are age-ranked only. Evicting any blob is correctness-free: the next pass that addresses it misses, rebuilds from source, and self-heals ([PIPELINE-INCREMENTAL-INVALIDATION]).
- **The budget is 2 GiB** over the whole fingerprint store (~11× the pinned tokio benchmark's 185.8 MiB store), so ordinary repositories never see an eviction at all.
- Only `.bin` blobs are retention's to manage; foreign files are never touched. Every step is best-effort — an unremovable entry is skipped, never an error. The sweep logs counts only: `fingerprint store swept { other_version_blobs, orphan_blobs, evicted_blobs, store_bytes }`.

Pinned end-to-end by `crates/deslop/tests/cache_retention.rs` (an edit cycle whose kept orphan lets the revert full-hit, live blobs byte-unchanged across sweeps, disabled-store passes leaving the store untouched) and at the unit level by `crates/deslop-core/src/fpcache/retention/tests.rs` (another tool version's partition classified but never swept under budget, class-before-age eviction across all three classes, orphan-before-live order, oldest-first fallback, budget stop condition, foreign-file safety, other-`min_nodes` liveness).

### [PIPELINE-INCREMENTAL-ANALYSIS] Incremental analysis
⏳ **Partially implemented.** Signature reuse ([PIPELINE-INCREMENTAL-ANALYSIS-REUSE]) is implemented and pinned by `crates/deslop/tests/signature_reuse.rs`. The equivalence contract is enforced end-to-end on both reuse paths: across separate processes by `crates/deslop/tests/incremental_equivalence.rs` (the on-disk parse store), inside one long-lived session by `crates/deslop/tests/live_session_equivalence.rs` (the in-memory splice), and across six languages sharing one store by `crates/deslop/tests/incremental_multilang_golden.rs` (committed cold golden, warm reproduction) and `crates/deslop/tests/incremental_multilang_matrix.rs` (per-language touch, delete, revert, edit-chain and parser-partition scenarios). The remaining downstream stages are tracked by gh #383.

An **incremental pass** is one that is given the set of files whose content changed since a previous pass over the same corpus, and is permitted to reuse work from that pass. A **cold pass** reuses nothing.

**[PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE] An incremental pass owes the cold report.** For any corpus state reachable by any sequence of edits, the report produced by an incremental pass must equal the report a cold pass produces for that same state — field for field: admitted pair records, cluster ids, occurrence paths and byte ranges, mass, ranking order, `metrics`, and `clusters_hidden`. `cache_stats` is the sole permitted difference. This follows from [PIPELINE-DETERMINISM] holding over corpus *state* rather than edit history: if two paths to the same state can produce different reports, the incremental path is wrong, not the cold one. A performance gain that costs equivalence is not a gain.

**Any sequence of edits, not any sequence of processes.** There are two reuse paths and the contract binds both. A fresh batch invocation rebuilds its in-memory corpus from discovery and reuses only the on-disk parse store. A live session (`PipelineSession`) keeps the flat fingerprint / signature / tree store, the per-file sources, languages, line counts, boilerplate ranges and path map alive in memory and *splices* one file's records per change — a far larger reuse surface, and one no parse-store integrity check can vouch for, because the store was never consulted for the state a splice carried forward. `live_session_equivalence.rs` drives that path through the binary (`--rerun-add` / `--rerun-remove` mutate the tree between `initialise` and `update_files`) and compares the spliced report against a cold pass over a fresh tree in the same state: add, edit, remove, all three in one pass, edit-then-revert, and an add whose path sorts *ahead* of every existing file. The last one is not a variation for its own sake — the store holds one span per file in ascending workspace-relative-path order and a render borrows those slices as they are, so a splice that appends rather than inserting at the file's sort position renders that occurrence, and the `summary` line built from it, out of order while every other reading stays identical.

**[PIPELINE-INCREMENTAL-ANALYSIS-REUSE] What may be reused.** Any value that is a pure function of content that did not change. Concretely: a MinHash signature is determined by one subtree's normalised token k-grams; a pair's structural and token-Jaccard scores are determined by its two subtrees. Neither depends on the rest of the corpus, so neither needs recomputing when the rest of the corpus is untouched. Values that depend on corpus-wide state — cluster mass, repo metrics, and the duplication percentage — are derived from the assembled cluster set and are recomputed every pass.

*Implemented for per-language MinHash signatures.* Each file's signatures are built once at parse/load time and persisted in its parse-store blob, positionally 1:1 with its fingerprints ([PIPELINE-INCREMENTAL] Format); a warm pass attaches them instead of rebuilding, on both the batch and the live splice path. The reuse is observable as the `signatures_built` / `signatures_reused` structured fields on the `fingerprint corpus built` tracing event — a fully-warm pass reports `signatures_built=0` with `signatures_reused` equal to the fingerprint count. Cross-language signatures ([CONFIG-CROSS-LANGUAGE]) are opt-in audit state and stay render-time.

**[PIPELINE-INCREMENTAL-ANALYSIS-PAIRS] A live edit re-pairs only what it touched.** Before Deslop measures anything, it picks *candidate pairs*: pieces of code worth comparing. Two kinds of grouping propose them. Code with an identical structure lands in one group, and code with similar tokens lands in the same group in one of 32 similarity bands. Each group proposes its first member, in workspace path order, paired with every other member (a star), plus the cross-file pairs the structural rule owes a member that shares the first member's file ([FUSED-CANDIDATE-BUCKET-STAR]). Whether a proposed pair is kept depends only on its two pieces of code.

So an edit can only change the pairs of the groups that held the edited files' code, before or after the edit. A live session (`deslop-lsp`, `deslop-mcp`, `AnalysisSession`) keeps the pairs it found last time, each marked with the groups that proposed it. On an edit it drops every pair touching an edited file, then redraws each affected group: the star the group's unedited members alone would draw loses the group's mark, and the group's full star sets it. A pair that no group marks any more is dropped. Every other group and its pairs are left as they were. The result is exactly the pair set a fresh scan finds ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]).

- **When it applies.** Only to a session built to take edits. A one-shot CLI or CI run pairs the whole corpus once and keeps nothing.
- **When the session pairs everything again.** When there is no previous pair set (the first scan, or the pass before failed), after a `.deslop.toml` or ignore-rule reload, while embeddings are on (their pairs come from a nearest-neighbour search, not from groups), and while the cross-language audit is on ([CONFIG-CROSS-LANGUAGE]).
- **What `candidate_pairs` counts.** The `input` of the `candidate_pairs` stage record is the number of code pieces whose pairs this pass worked out: every piece on a full pass, and only the members of the affected groups after an edit. `pairs: post-lsh` keeps its fields on both paths (`footprint_mib`, `kept`, `lsh_scanned`); after an edit `lsh_scanned` counts only the band pairs redrawn, and a `pairs: re-paired after edit` record adds `re_paired`.
- **What still runs over everything.** Only pairing is incremental. The stages after it (shared-subtree rescue, copy recovery, the content gate, clustering, ranking, metrics and rendering) still run over the whole corpus on every edit.

Pinned by `crates/deslop-core/tests/live/edit_cost.rs` (an edit to one file pairs only that file), `crates/deslop-core/tests/live/edit_equivalence.rs` (every edit that moves a star matches a fresh scan) and `crates/deslop-core/tests/live/edit_fallbacks.rs` (embeddings on, an edit after a failed pass, a byte change that leaves the code pieces unchanged).

**[PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS] A live edit re-measures only the pairs it could have changed.** Two stages measure each candidate pair on its own: the shared-subtree rescue, which checks whether two near copies still share a copied core, and the content gate, which checks that the pair's actual code agrees. Each verdict reads the pair's two files and the exact copies that sit inside or around its two pieces of code.

An exact copy between two files the edit did not touch can only appear or disappear when a group holding one of its pieces was redrawn ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]), or when copy recovery added or dropped a pair touching it. So a live session keeps each pair's rescue outcome and gate verdict. After an edit it reuses them for every pair whose two files are unchanged and whose pieces overlap none of the redrawn or recovery-touched pieces, and measures every other pair again. The report is exactly what a fresh scan produces ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]).

- **What the stage records count.** The `input` of the `shared_subtree_rescue` and `pair_content_gate` stage records is the number of pairs the stage measured: every pair on a full pass, and only the re-measured pairs after an edit. `output` is still the stage's whole result.
- **When nothing is reused.** Whenever the pass pairs from scratch ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]: no previous pairs, a configuration or ignore-rule reload, embeddings on, the cross-language audit on, or a one-shot run).
- **What still runs over everything.** Shape-family closure, the noise and structural splits, naming, ranking, metrics and rendering. The syntax trees these stages read are parsed on demand ([PIPELINE-INCREMENTAL-ANALYSIS-TREES]). The ranked build's per-group fold and copy recovery's per-family walk are reused under [PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS] and [PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY].

Pinned by `crates/deslop-core/tests/live/edit_stage_cost.rs` (an unrelated one-file edit re-measures no more pairs than that file holds on its own) and by the equality suites named under [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS].

**[PIPELINE-INCREMENTAL-ANALYSIS-CLUSTERS] A live edit re-folds only the clusters it could have changed.** Building the ranked report starts with a fold: each connected group of matching code is split into reportable clusters and given its clone kind, by comparing its members with each other. That comparison reads the members' own files and the same nearby exact copies the per-pair stages read ([PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]).

So a live session keeps each group's fold, keyed by its exact member set and by whether it is a clone or an informational group. After an edit it reuses the fold of every group whose members are all unchanged and settled under the gate's rule, and folds every other group again. Naming the clusters, joining copied runs, cross-cluster subsumption and ranking still run over the whole set, so ids and ranks are exactly a fresh scan's.

- **What the stage record counts.** The `input` of the `ranked_build` stage record is the number of groups folded: every group on a full pass, and only the re-folded ones after an edit.
- **When nothing is reused.** Whenever the pass pairs from scratch ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]).

Pinned by `crates/deslop-core/tests/live/edit_stage_cost.rs` and the equality suites named under [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS].

**[PIPELINE-INCREMENTAL-ANALYSIS-RECOVERY] A live edit re-walks only the copy families it could have changed.** Pairing joins every copy of a piece of code to the first copy only, so copy recovery walks each family of near-identical code that is missing a pair between two copies, and adds the pairs the content gate accepts. A family's walk reads its members, the pairs already among them, and the exact copies around them: the same inputs the rescue reads ([PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]).

So a live session keeps each family's recovered pairs, keyed by its exact member set. After an edit it reuses them for every family whose members are all unchanged and settled under the rescue's rule, and walks every other family again. The recovered pairs join the candidate list in the same order a fresh scan adds them.

- **What the stage record counts.** The `input` of the `shape_families_and_copy_recovery` stage record is the number of families walked: every incomplete family on a full pass, and only the re-walked ones after an edit.

Pinned by `crates/deslop-core/tests/live/edit_stage_cost.rs` (`an_edit_to_one_file_walks_only_the_copy_families_it_touches`) and the equality suites named under [PIPELINE-INCREMENTAL-ANALYSIS-PAIRS].

**[PIPELINE-INCREMENTAL-ANALYSIS-TREES] A live edit parses only the trees it reads.** Measuring a pair, a family or a cluster reads the normalised syntax trees of its files. A tree takes several times the memory of its source (about 0.4 GB across a 2,500-file Rust workspace), so a session holds sources and parses a file's tree the first time a pass asks for it, once per pass, then drops every tree when the pass ends. A cold pass reads every file that holds a candidate; an edit that reuses the untouched verdicts, folds and families above reads only the files of what it re-measures. Parsing is a pure function of the held bytes, so a tree parsed late equals one parsed up front and the report is unchanged ([PIPELINE-INCREMENTAL-ANALYSIS-EQUIVALENCE]).

- **What the render record counts.** The `render complete` record carries `trees_parsed` (trees this pass parsed) and `trees_available` (files that could yield one), beside `footprint_mib` ([OBSERVE-FOOTPRINT]).
- **Answers read off an unchanged file are kept, not re-read.** Two stages ask a question of every pair or family on every pass: whether each end of an exact copy is a run of whole functions, and whether a same-shape family could hold an informational pair. Both answers depend only on the files involved, so a live session keeps them and asks again only where a file changed. Without this, every edit parsed every file that holds an exact copy.
- **What an edit still parses.** The files of the pairs it re-measures under [PIPELINE-INCREMENTAL-ANALYSIS-VERDICTS]. Measured on osprey (2,474 files): the cold pass parses 2,159 trees; a one-file edit parses 208 to 723, depending on how many pairs the edited file's records take part in.
- **A file that no longer parses fails the pass.** A held source the corpus build parsed cannot fail to parse again; if one does, the pass fails with the file's language rather than measure without the tree.

Pinned by `crates/deslop-core/tests/live/edit_tree_cost.rs` (an edit to one file parses no more trees than that file costs alone, and fewer than the cold pass).

**[PIPELINE-INCREMENTAL-ANALYSIS-ADDRESSING] Reuse is addressed, not bookkept.** Reused artefacts follow [PIPELINE-INCREMENTAL-INVALIDATION]: each is stored under a key derived from the content that determines it, so a stale artefact is *unaddressable* rather than merely unused. No mtime heuristics, no watcher-maintained validity index, no invalidation step that could be skipped or drift. A key derived from anything other than that content — a version string, a path, a lossy transform of the bytes — does not satisfy this and is a defect, not an optimisation. The key's language component is load-bearing in the same way: two byte-identical files routed to different parsers must occupy two entries, or the second is served a tree built under a grammar it was never parsed with. `crates/deslop/tests/incremental_multilang_matrix.rs` pins that partition against a mixed six-language corpus.

**Corpus membership never comes from reuse.** As with the parse cache, every pass performs a fresh discovery walk. Files added or removed while nothing was watching are picked up regardless of what state was carried forward.

**What is left, and what it was measured against (gh #383).** Everything downstream of signatures still recomputes corpus-wide on every pass, except live-session candidate pairing ([PIPELINE-INCREMENTAL-ANALYSIS-PAIRS]). The attribution that ordered this work, taken on the pinned tokio corpus (release, `--embeddings off`), is what any future phase should re-measure against rather than re-derive:

| stage, warm pass | share |
|---|---|
| parse-store load (decode, digest verify, fingerprint re-derivation) | ~23% |
| LSH band enumeration | ~12–14% (was ~44% before `band_key` identity concatenation) |
| pair classification + metrics + JSON write | ~25% |
| candidate scoring, closure, rank, content | ~5% |

Signature construction — ~69% of the LSH block before this work — is gone from the warm path entirely. Two design decisions are settled and should not be relitigated without new numbers. **Full signatures, not band hashes, are what the blob persists**: `estimate_jaccard` consumes full signatures for every candidate pair that reaches scoring, so persisting only the 32 band hashes per fingerprint (256 B against 1 KB) would force full-signature reconstruction for exactly the pairs that matter. **The recorded alternative for the banding phase** is to persist the band index (band → bucket → fingerprint hash) instead: an incremental pass evicts the changed files' fingerprints from their buckets, inserts the new ones, and reads off only the collisions involving them — O(k·N) rather than O(N²), which is what makes cost track change size. If that lands, the per-fingerprint signatures stop earning their bytes (~85% of the 185.8 MiB tokio store) and the blob can drop back to roughly its pre-signature shape.

### [PIPELINE-DIFF-INGEST] Unified-diff ingestion and verification

> **Status: shipped.** Pinned by `crates/deslop-core/src/diff_scope/` unit tests, `crates/deslop/tests/diff_scoped_reporting.rs`, `crates/deslop/tests/diff_scoped_ingest.rs` (the stale-diff refusal) and `crates/deslop/tests/diff_ingest_refusals.rs`.

`--diff` ([cli.md §CLI-ARG-DIFF](cli.md)) is consumed by a strict line-oriented parser — exact structural prefixes and integer parsing, never pattern matching; an unrecognised construct rejects the whole diff (exit `2`) rather than guessing at spans. Recognised grammar: `diff --git` headers, `---`/`+++` file targets with `a/`/`b/` prefixes and C-quoted paths, rename/copy/similarity and `Binary files` lines, `@@ -l[,n] +l[,n] @@` hunks, and ` `/`+`/`-`/`\` body lines. Outside a copy section, only new-side **added** lines produce spans — context and deletions scope nothing, so a pure rename or a deletion-only hunk tags nothing. Spans are merged and sorted per file. Paths resolve against the working directory, then re-relativise to the scan root — the same form `ReportOccurrence.path` carries.

**A hunk requires a target.** Any `diff ` line opens a file section, so junk followed by a valid-looking hunk would otherwise assemble a *pathless* section — one the verifier has no file to check and therefore skips, silently dropping its added lines from the scope and from `added_loc`, which lets `--fail-over 0` pass a run it should gate. A `@@` header in a section that has not seen a `+++` line is refused (exit `2`) naming that line. `+++ /dev/null` counts as seen: a deletion *has* a target line, it just names no new-side file. A section with no hunks at all needs no target.

**A corpus miss is triaged, never blanket-ignored.** A repo-root diff legitimately touches files the scan never sees, so three misses stay ignorable and are counted on the `diff ingested` tracing event: a path outside the scan root, a path whose extension no registered language parser claims, and a path present on disk that discovery deliberately excluded ([EXCLUSION-CONFIG] or gitignore). A section claiming no new-side line at all — every hunk removes — is likewise nothing to verify. But a **supported, in-root** target the tree does not hold is a *stale diff*, not an out-of-scope file: it is refused (exit `2`) naming path and line, because ignoring it would silently zero the very scope a merge gate reads.

**A git copy adds its whole target.** `copy from` / `copy to` are payload, not inert metadata. The target of a copy did not exist before the change, so every one of its lines is content this change introduced, and git states that in both of its copy shapes: a metadata-only copy (`similarity index 100%`, no hunks) asserts the target byte-equals the source, and a copy *with* hunks describes the target as the source plus a delta. Either way both halves are resolved, the byte-equality claim is verified against the tree, and the target's full `1..=line_count` range is added; hunks, when present, are verified like any other hunk but project nothing of their own, so the full range is never counted twice. The source is untouched by the copy and stays out of the scope. A dangling or duplicated copy half, a source or target the tree does not hold, and a `100%` claim the bytes contradict all refuse with exit `2`.

`\ No newline at end of file` annotates the terminator of the line above it rather than being a body line of its own. It is recognised wherever it appears inside a file section — `git` emits it after the last line of a hunk, by which point the hunk's declared counts are already satisfied — and it consumes no count on either side, because counting it would shift every new-side line number after it and mis-tag the occurrences those numbers address. With no file section above it, it is junk like any other unrecognised line and rejects the diff.

**The diff must describe the scanned tree.** Every context and added line of every hunk must byte-match the scanned file at the claimed new-side line number (line terminator excluded). The first mismatch aborts with exit `2` naming the file and line: a stale diff would tag the wrong occurrences, and under `--only-changed` a mis-tag is a silent false negative in a merge gate.

### [PIPELINE-RANK-WORST-FIRST] Ranking: worst offenders first
Before ranking, each cluster's occurrences are reduced to one member per **transitively overlapping run** per file. Fingerprinting emits one subtree per AST node, so a duplicated region yields a nest of overlapping windows over the same bytes; publishing more than one inflates the occurrence count, the cluster size, and the duplication percentage. Overlap is transitive, so the run's frontier is tracked separately from its representative: for `[0,100]`, `[90,110]`, `[105,200]` the bridging window is the narrowest and loses the width contest, and a sweep that tests the next window against the representative alone reports one region as two. The widest window of each run is the reported location; a cluster left with one location is not a duplicate and is dropped. Pinned by `crates/deslop-core/tests/cluster_overlap_collapse.rs`.

Apply the eligibility rules in [CLONE-BUCKETS-STRUCTURAL-ONLY](taxonomy.md#clone-buckets-structural-only-shape-only-is-not-duplication), then rank eligible clones by [RANK-MASS-SUM]. Hidden occurrences follow [EXCLUSION-CONFIG].

The engine assigns each eligible clone a one-based `rank`. Every consumer displays that rank rather than numbering its filtered rows. Informational findings have no clone rank.

### [RANK-MASS-SUM] Rank by duplicated mass only

Weight describes how much duplication an actual clone adds to the codebase. Keep the existing mass formula: canonical AST nodes × additional visible copies. AST node count measures code size; it does not prove duplication. Non-clones have zero duplication weight, however large their matching structure. Rank eligible clones by mass descending, then stable id. Print mass as a whole number.

**For AI.** For eligible clones, `weight = mass = canonical_node_count × max(visible_members − 1, 0)`. Non-clones have zero duplication weight and are excluded from clone ranking and percentages. No confidence multiplier or evidence tie-break is added. Informational records may carry AST size for inspection, but must not claim positive duplicated mass.

### [RANK-CATEGORY] Category never changes mass

A detection-time finding kind may drive an explicit exclusion before ranking. It is not carried as clone-cluster similarity metadata and never multiplies, discounts, boosts, or tie-breaks cluster mass. Every surviving cluster is ranked by [RANK-MASS-SUM].

### [RANK-STRUCTURAL-ONLY] Shape-only information is outside duplicate ranking

Apply [CLONE-BUCKETS-STRUCTURAL-ONLY] before clone ranking and counting. Required CLI coverage belongs with `rank_structural_only_policy.rs` and `cli/bucket_groups.rs` under [CLONE-KIND-TESTING](taxonomy.md#clone-kind-testing-required-examples-and-assertions).

#### [RANK-STRUCTURAL-ONLY-CLONE-GUARD] A proven copy stays visible

The single-file sibling-declaration hide applies only to shape-only findings. A cluster already classified as a clone stays visible even when its occurrences span sibling declarations in one file. A wider cross-file clone does not erase the separate, authored same-file pair. The two-provider CLI fixture in `same_file_rescue.rs` checks both findings and the resulting duplicated lines.

### [RANK-STRUCTURAL-ONLY-FORWARDING] Proving a declaration is family noise

The single-file hide in [RANK-STRUCTURAL-ONLY] needs a proof that a member is scaffolding. Two window shapes qualify, and both are AST facts about what the fingerprint window *covers* — never a count of cluster members and never a count of statements:

1. **Plural siblings.** The window intersects two or more named members of one declaration container (`class_body`, `declaration_list`, …). Container members are counted rather than per-language declaration node kinds, because tree-sitter-dart has no `method_declaration` at all: a Dart class member is a generic node identified by the `function_body` it carries.
2. **One forwarding declaration.** The window covers exactly one member whose body is `return <expr>;`, `<binding> = <expr>; return <reads binding>;`, or a bare arrow expression; consists **only** of nodes from a closed declarative allowlist — calls, member access, awaits, literals, payload collections, casts and adapter lambdas; and in which **every call is transport**.

   A call is transport when it **delegates to a collaborator** — a member-access call whose receiver identifier names an instance field of the enclosing container (a declared field or a `this.x` constructor parameter) or one of the member's own formal parameters — or when it **only consumes what a delegation produced**: it reaches a delegation at all, and every argument it passes derives from one. Delegated data is the result of a delegating call, a local binding whose initialiser reaches one, and the parameters of any callback declared in the body.

   Both halves are load-bearing. Containing a call is not forwarding: a pair of one-line siblings that hand different literals to a *sibling helper on the same class* is parameterisable business logic, and a bare identifier callee, a `this.method(...)` self-call and a static `Type.factory(...)` all fail the receiver resolution. Nor is one delegating call a licence for the rest of the body: `client.fetch(order)` followed by `applyMarkup(gross, "standard", 100)` delegates and still hides a liftable pair, because the literals the sibling helper receives are what parameterising it would absorb. A literal, a member parameter, or a bare sibling reference in argument position is the class computing on its own inputs.

Shape 2 is what the real #197 surface is. Its `resetX` wrappers are one statement each, so every window covers one declaration and shape 1 can never reach them. They also show why a **call count** cannot stand in for the transport test: every one of them makes two calls — `_getTask(http.deleteMethod(route))` wraps the client call in a sibling helper, and `IndexSettings.fromMap(response.data!)` decodes what came back. Both consume only the client's response, so both are transport, and requiring a single call per body would convict the family this filter exists for.

Branches, loops, arithmetic, comparisons, mutation and every node kind outside the allowlist — including a parse `ERROR` — disprove forwarding. The predicate therefore fails open: a body the walk does not fully understand keeps its cluster visible. That direction is mandatory for a filter that deletes output.

**A statement count may not stand in for this.** "One or two statements means scaffolding" convicts a short body carrying a loop and an accumulator, and acquits a wrapper that spends two statements on a temporary response. The proof matches the data-flow shape instead, which is what separates a REST wrapper from a parameterisable method whose body binds locals, calls several collaborators and branches.

One further guard bounds the hide: **no two proven wrappers may share a body**. Two sibling wrappers forwarding to the same route are a copy-paste bug — one of those calls is dead or misaimed — and one shared body disqualifies the suppression for the whole family. The comparison is on bodies, not on pair evidence or reported cluster scores. Pair content evidence has already been consumed by admission and is unavailable to this post-closure filter.

Languages without a wired grammar table return false for shape 2, so their single-declaration windows are never hidden.

### [RANK-LITERAL-FAMILY] Literal families use the same mass formula

Literal-family findings ([CLONE-CATEGORY-REGISTRY](taxonomy.md#clone-category-registry-other-finding-kinds) kinds `magic_literal`, `shadowed_constant`, `constant_duplicate`, `constant_drift`, and `constant_alias`) use the same mass definition without becoming clone closure components. A literal is one canonical node, so its mass is `visible_occurrences - 1`. A literal finding with fewer than two visible occurrences is dropped and counted in `literal_findings_hidden`. Length, file spread, kind, and policy never multiply, discount, boost, or tie-break its mass.

Detection-time noise rules and explicit pre-ranking exclusion may decide whether a literal finding is visible. The retired `demote`, `magic_literal_weight`, and `constant_findings_weight` settings are forbidden because a surviving finding keeps its mass without modification.

### [RANK-UNUSED-PUBLIC] Unused-public markers never change mass

The [LITERAL-UNUSED-MARKER] may label or filter a constant-family finding, but it never changes mass. The retired `unused_public = "boost"` mode and `unused_public_weight` setting are forbidden.

### [STATE-FILE-REGISTRY] File registry (the only global state)
`deslop-core::state::FileRegistry` maps `FileId ↔ PathBuf`. This is the *only* place mutable state associated with a pipeline run may live. Instances are per-run (not process-global) so a future long-running daemon can keep multiple analyses side-by-side.

### [OUTPUT-SCHEMA-JSON] Canonical JSON schema
JSON is the canonical report format ([PRINCIPLES-AUDIENCE-AGENT]). Text and HTML are derived from it — nothing lives in two places. Text is terse and AI-readable (ASCII, line-oriented, no colour). HTML is single-file, inline-CSS, and human-readable; its schema-reference section renders only when the report carries a non-empty `schema_doc`, which the CLI's rendered reports do not (see below).

Top level:

- `tool_version: String` — producer binary version.
- `min_nodes: u32` — subtree size floor used for the run.
- `files_analysed: usize` — count of files actually parsed.
- `clusters_hidden: usize` — clusters that existed but were suppressed from `clusters` because every occurrence matched a [EXCLUSION-CONFIG] `report_hide` pattern. Surfaces the volume of ignored duplication without leaking the content.
- `cache_stats: { hits: usize, misses: usize }` — incremental fingerprint-cache telemetry per [PIPELINE-INCREMENTAL]. Both zero when `--no-incremental` was passed; otherwise `hits + misses == files_analysed` for files whose language has a registered parser.
- `metrics: RepoMetrics` — repo-wide duplication totals per [METRICS-REPO]. Always populated; zero when no duplication exists.
- `schema_doc: String` — markdown explaining every field, signal, threshold, ranking formula, byte-range convention, and clone taxonomy, sourced via `include_str!` from `REPORTING-CONTEXT.md` so it cannot drift from the schema. The CLI ships the field **present but empty** in every rendered report (#110/#111) — inlining ~13 KB into each report drowns the actual content — and the document is served on demand instead (`schema-doc` tool, `deslop://schema` resource per [MCP-*]). Pinned by the committed report golden.
- `embedding_provenance: Option<EmbeddingProvenance>` — provider/model identity plus `attempted_subtrees`, `succeeded_subtrees`, `indexed_subtrees`, and `failed_subtrees` so embedding coverage is visible. The first, second and fourth count **occurrences** and satisfy `attempted = succeeded + failed`; `indexed_subtrees` counts **distinct index points** and satisfies `indexed <= succeeded`. Mixing the two units is how a collapsed pass comes to look like a lossy one — `indexed/attempted` is not a coverage ratio. Duplicate successful snippets collapse before ANN indexing, and provider-rejected subtrees are omitted from the embedding ANN input; they are never represented as zero vectors.
- `clusters: Vec<ReportCluster>` — eligible clones ranked by [PIPELINE-RANK-WORST-FIRST], with any informational shape-only entries clearly distinguished and placed last. Informational entries are excluded from clone counts and receive no duplicate rank; any retained duplicate-mass field is zero.
- `literal_findings: Vec<LiteralFinding>` — dedicated literal and constant findings per [LITERAL-WIRE], separate from clone clusters.
- `literal_findings_total: usize` and `literal_findings_hidden: usize` — visible and omitted literal-finding counts; neither contributes to `clusters_total`.
- `literal_findings_capped: bool` and `literal_max_findings: usize` — whether [LITERAL-NOISE]'s per-kind cap omitted findings and the configured cap that produced the report; `literal_max_findings == 0` means unlimited.

`ReportCluster`:

- `id`, `mass`, `canonical_node_count`, `rank` — identity, duplicated mass, AST size, and clone ranking metadata. AST size may describe an informational finding; positive duplicated mass and clone ranking may not.
- `kind` — engine-authored category from [CLONE-KIND-LABELS](taxonomy.md#clone-kind-labels-use-the-same-names-everywhere); eligibility and informational handling follow [CLONE-BUCKETS-STRUCTURAL-ONLY].
- `occurrences: Vec<ReportOccurrence>` — each with `path`, `start_byte`, `end_byte`, and `hidden: bool` (true when the occurrence matched a `report_hide` pattern per [EXCLUSION-CONFIG]).

`ReportCluster` carries identity, canonical extent, occurrence membership, mass, rank, and the folded clone kind. Pair evidence values are returned only by an explicit comparison of two occurrences.

Default output paths, the format suppressors, and `--from-report` re-rendering are invocation behaviour, owned by [cli.md §OUTPUT-FORMAT-DERIVED](cli.md).

#### [OUTPUT-SCHEMA-PATH-SEPARATOR] How a path is spelled

Every workspace-relative path a report publishes — occurrence, per-file metric row, folder rollup, boilerplate hint, and the file named in a stale-diff refusal — is spelled with `/` between its segments, on every platform.

A report is read somewhere other than the machine that wrote it: a Windows developer's report opened by a Linux merge gate, two platforms' reports compared in one dashboard, a path pasted from a report into a tool. A path is therefore part of the output contract and cannot be spelled the host's way. Rendering `src\billing\Invoice.cs` on one host and `src/billing/Invoice.cs` on another gives a consumer two different strings for one file, and every comparison it makes across the two is wrong.

Only separators change. A Windows drive or UNC prefix keeps its own spelling, because it names a volume rather than a segment. Nothing is canonicalised, no `.`/`..` is collapsed, and no case is folded, so a spelled path still names exactly the file it named — which is what lets it stay a map key beside paths that were never spelled.

This governs paths Deslop *publishes*. Paths Deslop *opens* keep the host's own separators, and so do diagnostics about the local filesystem, which name a location on this machine rather than a place in the analysed workspace.

`deslop-core::paths::reported` is the single implementation; `report_render::relative_to_scan_root` and the diff verifier's `resolve_to_scan_root` are the only two callers, so every published path is built through one of them. Pinned end-to-end by `crates/deslop/tests/location_rendering.rs`, which sweeps every `path` in a rendered JSON report over a two-level corpus and re-asserts the spelling in the derived text and HTML.

#### [OUTPUT-SCHEMA-DIFF-TAGS] Diff-scope tags

> **Status: shipped.** Field presence and absence are both pinned by `crates/deslop/tests/diff_scoped_reporting.rs`.

Under `--diff` ([cli.md §CLI-ARG-DIFF](cli.md)) the report carries the diff verdicts; without it every field below is **absent**, never defaulted `false` — a run given no diff asserts nothing about one. Intersection is closed-interval over the 1-indexed `start_line`/`end_line` the occurrence already carries; one added line inside an occurrence tags it, because touching a clone counts as touching the clone. `intersects_diff` ignores `hidden` occurrences, matching the [METRICS-REPO] projection; `is_newly_introduced` does **not** — a hidden pre-existing copy vetoes the flag, because content that already existed anywhere in the tree did not arrive with this change, and claiming otherwise in a merge gate would be a false accusation.

- `ReportOccurrence.in_diff: Option<bool>` — the occurrence's lines intersect an added span for its path.
- `ReportCluster.intersects_diff: Option<bool>` — ≥ 1 non-hidden occurrence in diff.
- `ReportCluster.is_newly_introduced: Option<bool>` — `intersects_diff` holds **and** every occurrence, hidden included, is in diff (#364's "all occurrences" definition).
- `clusters_outside_diff: Option<usize>` (top level) — clusters `--only-changed` omitted from `clusters`.
- `metrics.diff: Option<DiffMetrics>` — [METRICS-DIFF-SCOPE].

Modelled in [live-ipc.td](../models/live-ipc.td), regenerated, never hand-written; live/LSP/MCP sessions carry `None` throughout. Text and HTML derive from the tags: occurrence badges (`[in diff]` / `[existing]`) through the one shared occurrence renderer, a CSS-only "only diff-affected" toggle in HTML, and the `--only-changed` stderr delta summary ([cli.md §CLI-ARG-ONLY-CHANGED](cli.md)).

### [OUTPUT-DIR] Workspace output directory
Everything Deslop writes for a scanned workspace lands under a single `.deslop/` directory at the **scan root**, so a user has exactly one path to gitignore, inspect, or delete, and the three surfaces never disagree about where a workspace's artefacts live:

```text
<scan-root>/
  .deslop.toml                     # config — user-authored, tracked, NOT output
  .deslop/                         # everything Deslop writes
    deslop-report.{json,txt,html}  # rendered reports ([OUTPUT-SCHEMA-JSON])
    deslop-report.delta.json       # generation delta, when `--rerun-touch` ran ([LIVE-DELTA])
    logs/deslop-<unix-seconds>.log # tracing sink ([UX-LOG-CONSOLE])
    cache/                         # derived state — safe to delete, always rebuildable
      fingerprints/                # [PIPELINE-INCREMENTAL]
      embeddings/                  # [FUSED-EMBED-PROVIDER]
      live-report.json             # [LIVE-STATE-FILE]
      deslop.sock deslop.port      # [LIVE-IPC-SOCKET], [LIVE-IPC-TCP]
```

`deslop-core::paths` is the single source of truth for this layout; the CLI, LSP, and MCP all resolve through it rather than joining path literals of their own. Three consequences are normative:

- **The scan root, not the working directory, anchors the default.** `deslop /other/repo` writes into `/other/repo/.deslop/`, matching where the LSP and MCP already read and write for that workspace. A CLI run therefore never litters the directory the operator happened to be standing in.
- **`--output <prefix>` overrides the report base, and the logs follow it** into `<prefix-dir>/logs/`. It is the only knob: the cache stays at `<scan-root>/.deslop/cache` because the LSP and MCP must locate it from the scan root alone, with no flags to consult.
- **Logs get their own subdirectory.** Report file names are fixed and few; log file names are timestamped and accumulate, so they never bury the three files a user actually opens.

`.deslop/` is dot-prefixed, so the discovery pass's hidden-directory prune keeps Deslop's own artefacts out of the corpus it analyses. The `.gitignore` entry the VSIX offers to write is the directory-only form `.deslop/` ([VSIX-CACHE-IGNORE]), which leaves the sibling `.deslop.toml` config file tracked.

### [OUTPUT-HUMAN-HTML] Human-readable HTML mode

The default HTML renderer embeds, for each occurrence, the source bytes covered by `[start_byte, end_byte)` inside a collapsible `<details>` panel with line numbers and tree-sitter-driven syntax highlighting (server-side, no JS). Snippets are computed at render time from the source tree — not added to the JSON schema. `--human=off` falls back to the terse byte-offset-only HTML.

#### [OUTPUT-HUMAN-HTML-LANGUAGE-SECTIONS] Per-language sections

`[report] split_by_language` in `.deslop.toml` (default `false`, with a `--split-by-language` CLI mirror) divides the report body into one `<section>` per language instead of the single `Duplicate groups` section. Within each section, cards sit in one expander per clone kind present ([FACET-HTML]) and keep engine mass order inside each expander. With the flag off, output is byte-identical to the single-section form. With it on, `write_clusters` groups clusters by the stable first occurrence's `language_for_path(...)`, emits one heading per language with its group count, preserves engine rank within each section, and orders sections by the lowest engine rank they contain.

### [METRICS-REPO] Repo-wide duplication metrics

One repository duplication percentage is computed deterministically from visible, established clone occurrences and carried at `Report.metrics`. It is pure line coverage and drives the single fail-over gate in [EXIT-CODES]. Which clone kinds feed it is a configuration choice — the include set — fixed by [METRICS-TOTAL-INCLUDE]; by default only Identical and Nearly identical lines count. Shape-only information is excluded before counting, even when visible or enabled as diagnostics ([CLONE-BUCKETS-STRUCTURAL-ONLY]); it can never join the include set. Any relation with no or negligible content similarity and no independent clone proof contributes nothing, regardless of its display label. Admitted clone lines count equally; evidence never scales them.

`RepoMetrics` fields:

- `analysed_loc: u64` — code lines ([METRICS-CODE-LINES]) across every analysed file the report does not hide. Counted once per file, regardless of clustering.
- `duplicated_loc: u64` — code lines ([METRICS-CODE-LINES]) covered by **≥ 2 established clone occurrences of the kinds the include set names**, deduplicated per file through a `BTreeSet<line>`. Exclude shape-only/non-clone relations before projecting occurrences; visibility alone is not eligibility. Hidden occurrences (`[EXCLUSION-CONFIG]` `report_hide`) and dedicated literal findings ([RANK-LITERAL-FAMILY]) are also excluded. Preserve independently established clone subsets in mixed groups; a line supported by a real clone counts once even if an informational finding overlaps it. Shape-only source lines remain in `analysed_loc`. Required black-box CLI assertions under [CLONE-KIND-TESTING] cover a shape-only-only corpus with zero duplication, a mixed corpus with unchanged true-clone coverage, exact per-file/folder/diff values, clone counts, paths, ordering and threshold verdicts.
- `duplication_percent: f64` — `100.0 × duplicated_loc / analysed_loc`, clamped into `[0.0, 100.0]`. Zero when `analysed_loc == 0`. Rounded to two decimals in text + HTML; carried at full `f64` precision in JSON.
- `clusters_total: usize` — count of non-hidden clone clusters, excluding all informational shape-only groups. It must not be obtained by counting a mixed list of clones and non-clones. Under `--only-changed`, the repo-wide clone count is recovered as `clusters_total + clusters_outside_diff` ([METRICS-DIFF-SCOPE]); both counts exclude informational findings. Any informational group count is labelled separately and never called a clone count.
- `duplicated_files: usize` — count of files with nonzero eligible `duplicated_loc` under the include set; a file containing only excluded-kind or shape-only findings is not duplicated. Upper-bounded by `files_analysed`.
- `total_includes: Vec<ClusterKind>` — the include set itself, in category display order, so clients grey out excluded kinds instead of re-deriving the set. An explicit empty list excludes every clone kind and is captioned "No clone kinds"; the complete set is captioned "All clone kinds".
- `per_kind: Vec<KindMetric>` — one row per clone kind with a visible cluster, in category display order, each `{ kind, duplicated_loc, duplication_percent, included_in_total, threshold }` over the same repo denominator. An excluded kind keeps its row and its figures; only its membership in the total changes.
- `per_file: Vec<FileMetric>` — per-file breakdown, one `FileMetric { path, analysed_loc, duplicated_loc, duplication_percent }` per analysed file the report does not hide (clean files included with `duplicated_loc == 0` so percentage denominators stay exact). Same per-file line-set computation as the repo aggregate, scoped to one file and to the include set; `duplication_percent` uses that file's own `analysed_loc` as the denominator. Sorted by `duplication_percent` desc, path tiebreaker. **`path` is rendered relative to the scan root**, the same form `ReportOccurrence.path` carries, so a consumer that opens a `FileMetric` must resolve it against the workspace exactly as it resolves an occurrence — treating it as absolute names a file that does not exist. Powers the per-file rows in [VSIX-METRICS-PANEL].
- `folders: Vec<FileMetric>` — engine-computed per-folder rollup, one row per folder prefix containing at least one duplicated line. Each row sums the `analysed_loc` and `duplicated_loc` of every `per_file` row under the prefix — clean files included, keeping the denominator exact — and derives `duplication_percent` through the **same single `percent` function** as the repo and per-file figures. Consumers render these rows verbatim; recomputing a folder percentage (or re-summing folder LOC) outside the engine is prohibited — every duplication percentage on every surface traces back to this one function. Paths are scan-root-relative folder prefixes joined with `/` on every platform; sorted `duplication_percent` desc, path tiebreaker, exactly as `per_file`. Zero-duplication folders are omitted. Powers the folder rows in [VSIX-METRICS-PANEL].

#### [METRICS-CODE-LINES] Both halves count the same lines

A percentage compares like with like: every line that can appear below the division can also appear above it.

- **Only code lines count.** A line counts when it holds at least one character that is neither whitespace nor part of a comment. A blank or comment-only line counts nowhere, whether it sits above a function or inside a copied one. Adding a licence header never lowers the figure.
- **Only files the report shows count.** A file hidden by `report_hide` ([EXCLUSION-CONFIG]) or by a generator's banner ([EXCLUSION-GENERATED-BANNER]) is in neither half and has no `per_file` row. Adding generated code never lowers the figure.

A string is code, so a Python docstring counts. Two files holding one copied function and nothing else read 100%, with or without comments and generated files beside them.

Comments come from the grammar's own comment nodes, read in the parse every file already gets, and travel in the fingerprint cache. Code: `source_facts.rs`, `report_metrics.rs`. Tests: `metrics_code_lines.rs`, `source_facts/tests.rs`.

#### [METRICS-TOTAL-INCLUDE] Which kinds count toward the total

> **Status: shipped.** Pinned by `crates/deslop/tests/cli/metrics.rs` and `crates/deslop/tests/cli/thresholds.rs`.

The `.deslop.toml` `[total]` section chooses the kinds whose lines feed `duplicated_loc`, every per-file and folder numerator, and `duplicated_files`:

```toml
[total]
include = ["identical", "nearly_identical"]   # the default
```

- Valid keys are the four clone kinds: `identical`, `nearly_identical`, `loosely_similar`, `same_behavior`. An empty list is legal — the total reads zero. Unknown keys and duplicates are rejected at config load; `structural_only` is refused with a message naming [CLONE-BUCKETS-STRUCTURAL-ONLY](taxonomy.md#clone-buckets-structural-only-shape-only-is-not-duplication), because shape-only is permanently not duplication.
- Naming every clone kind reproduces the all-clones total exactly — the include set partitions the same line projection, it never recomputes lines.
- Excluded kinds keep their clusters, their `per_kind` figures and their ranking. Only the headline number, per-file/folder numerators and `duplicated_files` change.
- Every surface states what the total counts (text and HTML print `total counts: <kinds>`) and marks excluded kinds wherever kinds are listed: greyed groups in the HTML report, greyed tree rows with no bubbles in VS Code. Clients read `total_includes` from the wire; none re-derives the set.

#### [METRICS-TOTAL-COUNTED] One marker for every kind that does not count

A kind's lines are in the headline figure only when it is a clone kind the include set names. Every other kind present in a report — a clone kind the set leaves out, and shape-only, which can never join the set — is shown the same way on every surface that groups by kind: the words `not counted in total`, muted styling, and a group that starts collapsed. Kinds that count are listed first; each run keeps the category display order ([CLONE-KIND-LABELS]), so shape-only stays last.

A reader must never have to work out whether a group is in the number. Marking Similar code "excluded" while leaving 4,595 shape-only rows unmarked and expanded made the panel contradict itself (gh #633).

One function per language decides it: `report_facts::kind_counts_toward_total` in Rust (HTML report) and `kindCountsTowardTotal` in the VS Code client (tree, report webview, kind filter). Both read `metrics.total_includes`. Tests: `crates/deslop/tests/cli/bucket_groups/counted.rs`, `tree.topOffenders.groups.unit.test.ts`, `facets.unit.test.ts`.

#### [METRICS-REPO-WEIGHTED] Evidence weighting is prohibited

There is no evidence-weighted duplication percentage. Evidence decides whether a relation is a clone; shape-only non-clones are excluded before line counting, not discounted by a small weight. Every eligible clone line counts equally. `bucket_weights`, `category_weights`, `WeightedMetrics`, `weighted_duplicated_loc`, `weighted_duplication_percent`, and a `[metrics]` weight table are forbidden wire and configuration fields. Unknown root configuration fields and threshold keys fail configuration parsing before analysis; retired settings must never be silently accepted.

The text renderer prints one line: `repo: 12.4% duplicated (1 843 / 14 876 LOC, 27 clusters across 11 files)`. HTML renders the same engine-computed metric and colours it by the one fail-over threshold. JSON carries the same canonical value. No surface computes a companion figure.

#### [METRICS-DIFF-SCOPE] Diff-scoped duplication percentage

> **Status: shipped.** Pinned by `crates/deslop/tests/diff_scoped_reporting.rs`.

Under `--diff`, `RepoMetrics` gains `diff: DiffMetrics { added_loc: u64, duplicated_added_loc: u64, duplication_percent: f64, threshold: ThresholdSummary }` — absent without the flag. Numerator: added lines covered by the same eligible clone occurrences as `duplicated_loc`; shape-only information, hidden occurrences and literal families are excluded. Denominator: the added code lines ([METRICS-CODE-LINES]) of every analysed file the report does not hide, including shape-only source. The same clamp, rounding, and zero-denominator rules apply. The repository-wide fields are byte-identical with and without `--diff`; informational display and diagnostic settings cannot change `duplication_percent`.

Under `--only-changed` the [EXIT-CODES] mechanical gate reads `diff.duplication_percent` against the same threshold sources, and the report header names the scope (`threshold: 10.00% of added lines (ok)`). Without `--only-changed` the gate is untouched even when `--diff` is present — tagging alone must not move a CI verdict.

`--only-changed` leaves repository line metrics unchanged. `clusters_total` counts eligible clones in the filtered list; `clusters_outside_diff` counts omitted eligible clones. Both exclude informational findings. Their sum is the repository clone count. Under `--only-changed`, the diff threshold controls the exit code and every displayed verdict. The summary shows intersecting clones = newly introduced + cross-file-with-untouched-code, plus omitted clones. An empty filtered view says "no diff-affected duplication", not that the repository is clean.

### [EXIT-CODES] CLI exit codes and fail-over threshold

Deslop's default exit code is `0` on a successful analysis regardless of how much duplication exists — the tool is diagnostic, not opinionated. Opt-in CI gating is expressed through a single flag and a single config key.

Exit codes:

- `0` — analysis succeeded; no enabled gate breached.
- `1` — unexpected runtime error (parse failure, I/O error, cache corruption that couldn't be recovered). Pre-existing behaviour; unchanged by this spec.
- `2` — invalid CLI invocation (bad flag, incompatible combination, missing required argument). Pre-existing behaviour; unchanged.
- `3` — **duplication threshold breached.** `metrics.duplication_percent > threshold` after a successful analysis, or any per-kind limit breached ([EXIT-CODES-KINDS]). Under `--only-changed` the gate reads the diff-scoped percentage instead ([METRICS-DIFF-SCOPE]). The report is still written to disk in full so CI can surface the offenders.

Threshold sources, highest precedence first:

1. `--fail-over <percent>` CLI flag. Accepts a finite float in `[0.0, 100.0]`. `--fail-over 0` means "fail on any duplication". Invalid values → exit `2` with a named error.
2. `[threshold] max_duplication_percent` in `.deslop.toml` (or the file passed via `--config`). Same validation rules.
3. Absent — no threshold is enforced; exit `3` is unreachable and the text/HTML headers render the metric without a pass/fail verdict.

A `--no-fail-over` flag (mutually exclusive with `--fail-over`) overrides a config-file threshold and restores the "report only" behaviour, so a developer can run the CLI locally against a repo whose CI gate they don't want to trip. It clears every per-kind limit in the same stroke.

#### [EXIT-CODES-KINDS] Per-kind limits

> **Status: shipped.** Pinned by `crates/deslop/tests/cli/thresholds.rs`.

`[threshold.kinds]` gives each clone kind its own optional limit, read against that kind's own `per_kind.duplication_percent` — not the repo total:

```toml
[threshold.kinds]
identical = 3
nearly_identical = 5
loosely_similar = 7
same_behavior = 9
```

Every key defaults to unset — no per-kind gate exists until the user writes one. A set limit breaches independently of the total: a repo can pass `max_duplication_percent` while one kind fails its own limit, and either breach exits `3`. Each verdict is carried on that kind's `per_kind[].threshold` with source `config`; there is no CLI flag for per-kind limits. Unknown keys are rejected at config load, and `structural_only` has no key to set ([CLONE-BUCKETS-STRUCTURAL-ONLY](taxonomy.md#clone-buckets-structural-only-shape-only-is-not-duplication)): shape-only can never breach a threshold. A kind excluded from the total can still be gated — its own figures are exact whatever the include set ([METRICS-TOTAL-INCLUDE]).

`--from-report` preserves the stored measurements and resolves current per-kind limits, like the total limit. Text reports show kind-only gates even with no total gate; any breached kind makes the HTML banner breached, including when the total gate passes. Pinned by `cli::from_report::include` and `cli::thresholds::render`.

**[OUTPUT-REPLAY-REQUIRED-FIELDS]** A saved report carries every field the engine writes, and replay requires each one. `--from-report` refuses a report that lacks any of them — `total_includes`, `per_kind`, `per_file`, `folders`, `files_skipped`, `files_misread`, `routing`, an embedding provenance's `succeeded_subtrees`, an occurrence's `language` — with usage exit `2`. The message names the report, the missing field and the remedy: re-scan to write a fresh report. No report is written, and no absent field is filled with an assumed value. `--no-fail-over` clears every gate and replays without loading a threshold configuration file. Asserted by `replay_refuses_a_report_missing_any_field_the_engine_writes`.

#### [EXIT-CODES-WEIGHTED] Evidence-weighted gates are prohibited

There is no `--fail-over-weighted`, `max_weighted_duplication_percent`, or weighted threshold on the wire. [EXIT-CODES] owns the one duplication-percentage gate, calculated from eligible clone lines only. Shape-only information cannot cause a threshold breach; no evidence multiplier alters the gate.

The renderer always states the active threshold in the report header (`threshold: 10.00% (breached)` / `threshold: 10.00% (ok)` / `threshold: none`) so the report is self-explanatory when read out of context. The threshold value and breach flag are carried on `Report.metrics.threshold { percent: f64, breached: bool, source: "cli" | "config" | "none" }` so downstream tools do not re-derive the verdict.
