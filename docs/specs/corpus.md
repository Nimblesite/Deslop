# Real-repository corpus gate

Fixture repos prove the pipeline runs. They cannot prove it is *right*: a fixture is written by the same person who wrote the detector, and it never has 6,000 files. The corpus suite scans real public codebases and asserts what the fixtures cannot — that hand-verified duplicates are actually reported, that scaffolding does not outrank copy-paste, and that a scan of a real repository fits in a CI runner.

### [CORPUS-PIN] Pinned repositories

Each repository is one `corpus/<name>.json` manifest naming a `url`, a `tag`, **and** the commit `sha` that tag pointed at when the duplicates were curated. `scripts/corpus/fetch-corpus.mjs` clones through the tag (shallow, cheap) and then verifies `HEAD` against the pinned `sha`.

A moved or re-cut upstream tag is a **hard error that deletes the clone**, never a silent re-baseline. Curated line ranges and `must_find` paths are only meaningful against the commit they were verified on; accepting a drifted tag would silently convert a recall assertion into a coin flip.

Clones live in git-ignored `.corpus/`. A missing clone is a hard error naming `make test-corpus`, never a skipped test.

Not every file under `corpus/` and `corpus/register/` names a repository — a few hold settings. `corpus/not-a-repository.json` is the one place that distinction is written down, and it names itself, because it is one of them. The fetch and the Rust harness both read it; neither keeps a copy. A copy is what breaks: the fetch's own stale copy sent it to clone the judging queue, which pins no repository, and it aborted before a single accuracy check ran (gh #530). Everything not on that list is held to the full manifest contract — a missing `url` or `sha` is an error where it is read, never a file quietly treated as settings.

### [CORPUS-CEILINGS] Resource budget

Every manifest carries `ceilings.max_wall_seconds` and `ceilings.max_peak_rss_mb`, measured by running the release binary under the platform's measurement ([CORPUS-MEASURE]).

That measurement must report a **true** peak, never a sampled one. A sample taken on an interval is a lower bound, and a lower bound on a ceiling assertion produces false passes — sampling `WorkingSet64` during a flutter scan read 3,629 MB where the OS's own peak counter read 4,818 MB. Both supported platforms therefore read a counter the kernel maintains: POSIX wraps the scan in `/usr/bin/time` (`-v` GNU, `-l` BSD), and Windows, which has no such tool, spawns the scan directly and watches `PeakWorkingSet64` for its pid via `scripts/corpus/process-monitor.ps1`. Both emit the same `Maximum resident set size (kbytes):` line, so one parser reads either.

A measurement that never arrived is an error, never a zero. A zero would parse as a real number and clear every memory ceiling in the corpus at once.

The memory ceiling is **sized per repository, in `corpus/*.json`** — a function of the corpus's own scale, never of the machine that happens to host the test, and never a shared standard number: every repo is different. A ceiling copied from a CI runner says nothing about Deslop: it is either so loose it never fires or so tight it fails for reasons that are not the product's. Each manifest's own `rationale` records why its number is what it is. The wall ceiling is deliberately loose: it exists to catch a hang, not to police throughput.

### [CORPUS-MEASURE] What a scan cost, measured the same way everywhere

Every corpus scan records four figures, and each means the same thing on Windows, macOS and Linux:

- **Wall time** — how long the scan took, start to exit.
- **CPU time** — user plus system time across every core. POSIX reads it from `/usr/bin/time`; Windows reads the process's own processor-time totals after it exits, through `scripts/corpus/process-monitor.ps1`, which prints them in the same `User time (seconds):` / `System time (seconds):` form GNU `time` uses. One parser reads every platform.
- **Peak CPU** — the busiest half-second of the scan, in percent of one core: `400%` means four cores were busy for that whole half-second. It is the one sampled figure, because no operating system keeps a peak CPU rate the way it keeps a peak working set ([CORPUS-MEASURE-PEAK-CPU]).
- **Peak memory** — the true peak resident set, per [CORPUS-CEILINGS].

**[CORPUS-MEASURE-PEAK-CPU] One implementation samples peak CPU on every platform.** Every half-second it reads the total CPU time of the scan's process tree, and the peak is the largest rise over one interval divided by that interval's wall time. On POSIX the spawned process is `time` and the scan is its child, which is why the tree is summed. A scan shorter than one interval has no peak and says so.

A figure that was not measured is an error or an explicit absence, never a zero: a zero reads as a scan that cost nothing. Implemented in `crates/deslop-test-support/src/corpus_measure.rs` and `corpus_measure/cpu.rs`; pinned by `corpus_measure/tests.rs`, including `gnu_and_windows_cpu_time_is_user_plus_system` and `peak_cpu_is_the_busiest_window_in_percent_of_one_core`.

### [CORPUS-MEASURE-HOST] A measured scan shares its machine

Corpus runs execute on developer machines beside editors, builds and other agents, and a run that takes every core starves them and makes every timing on the machine meaningless, its own included. So the harness that spawns every measured scan (`corpus_measure::measured_run`, used by `corpus-score measure` and the corpus ceiling suite) owes the host four things:

- **Lowest priority.** POSIX scans run under `/usr/bin/nice -n 19`, which execs `/usr/bin/time` in its place so the measured tree is unchanged. Windows scans start in `BELOW_NORMAL_PRIORITY_CLASS`.
- **One at a time.** Every measured scan on the machine takes one lock (`/tmp/deslop-corpus-measure.lock`, or the temp directory on Windows) holding its pid, and waits while a live process holds it. A lock left by an exited process is taken over. Two overlapping runs would corrupt each other's timing.
- **A deadline.** A scan still running after an hour has its whole process tree killed, and the run fails naming the deadline. Every corpus ceiling sits far below it, so only a hung scan reaches it.
- **The load it started under.** `timing.json` records the one-minute load average at start (`load_at_start`) and the logical cores it is read against (`logical_cores`), so a timing taken on a contended host can be read as one. Both are required: a record without them is regenerated by a fresh corpus run, never read with assumed values.

The CLI's own thread cap is `--jobs` ([CLI-ARG-JOBS]). The harness does not pass it, because a version comparison scans with an older binary that has no such flag, and capping only one side would bias the comparison. Pinned by `crates/deslop-test-support/src/corpus_measure/host/tests.rs`.

### [CORPUS-SCOPE] The scan happened

Every other check here reads the clusters a report contains, and none of them can see the report that contains *nothing*: a scan that analysed zero files renders cleanly, exits 0, and satisfies recall, precision, confidence and ceilings at once, because each iterates a set that is empty. gh #342 shipped exactly that — a repository under any folder named `dist`, `build` or `target` analysed as zero files.

Every manifest therefore carries two curated bounds, and both are **required**:

- `expect_files_min` — the floor `files_analysed` must clear. Under it, discovery lost part of the repository.
- `expect_clusters` — a `{ min, max }` band the rendered cluster count must sit inside, inclusive at both ends. Below it, detection stopped finding duplicates; above it, something started manufacturing them. Both are repository-wide swings that no per-cluster check can see, because each of those judges only the clusters that *are* there.

**Neither bound is the measured number, and neither is a golden.** Nobody knows how many clusters Flutter *should* have. A measurement is only what this detector reports today, and today's detector has known defects — `[PIPELINE-CLUSTER-CLOSURE]` moved tokio's count from 2,155 to 2,568 in one commit. Pinning a measurement would convert whatever is currently wrong into the contract, and the corpus gate would then defend the bug.

So both bounds are deliberately loose rails, each sized to the failure it exists to catch. `expect_files_min` sits at roughly three quarters of the measured `files_analysed`, rounded down: enough to catch discovery losing a chunk of the repository — an exclusion pattern, an extension map, the whole tree (gh #342) — while tolerating the handful of files a legitimate new generated-file rule removes. `expect_clusters` runs from half the measured count to double it, because neither a collapse nor an explosion fits inside a factor of two and ordinary tuning does. What that band asserts is what is actually knowable: the number is not zero, not half, and not double. Re-curate when a deliberate change moves a repository outside its rails, and say in the commit which change moved it.

An absent bound is not a repository with no opinion about its own size — it is a check that cannot fire, so a manifest that omits one fails the gate rather than passing it, and `corpus_manifest_contract.rs` refuses it before any scan runs.

### [CORPUS-RECALL] Curated duplicates

Curated recall uses the same published-clone classification rule as the independent register scorer ([CORPUS-SCORE]): informational `structural_only` findings and absent or unknown classifications cannot satisfy a duplicate claim. Curated precision fails closed instead. Only a cluster positively classified as informational is excused from a non-duplicate claim; a cluster with no classification, or one the scorer does not recognise, breaches it, and the failure names that classification. A renamed or dropped label therefore fails the check rather than silencing it. The cluster contract still inspects informational records: their duplicated mass and clone rank must both be zero ([RANK-STRUCTURAL-ONLY]). Implemented by `corpus_score/coverage.rs::is_informational_finding` and `corpus_precision/curated.rs`. Pinned by `corpus_confidence::tests::recall::information` (including `only_an_informational_family_is_excused_from_curated_precision`) and `corpus_confidence::tests::liveness::information`.

`must_find` lists duplicates a human confirmed byte-for-byte, each with the `diff` that proved it. Two check ids judge it:

- `recall` — some cluster spans every path in the entry. Anything less is a false negative on code known to be duplicated.
- `recall_quality` — every curated byte-identical endpoint relation is classified `identical`, every curated occurrence is shown in the same component, and that component is within the entry's optional `max_rank` ceiling.

`recall` alone used to be the whole assertion. A 137-line byte-identical pair that compared as `loosely_similar`, hid one of its two occurrences and landed in a component ranked #900 satisfied it completely. The byte-identical case is the easier proof and must not hold the weaker contract. `identical` is the only classification a byte-identical pair may reach; that classification is asserted on the exact curated endpoints, never on their closure component. `max_rank` is optional per entry, because only the entries a human ranked get a rank assertion — ranking is the product, and a finding a user never scrolls to is a finding they do not get.

**An empty `must_find` asserts nothing, and the suite says so out loud** — such a run prints `ACCURACY UNASSERTED` and has proven only that the scan fit its budget. A green corpus test is not evidence of accuracy unless the repository has curated entries. An entry that lists no files fails rather than passing vacuously.

`must_find_type2` is the same contract for renames: each human-verified pair carries `verified`, `why`, `files`, and `min_nodes`. The entry passes only when that exact pair is admitted with the required structural and content evidence, both curated occurrences are visible in the same closure component, and the reported extent reaches the node floor. Assertions read the pair record for evidence and the cluster record for visibility, extent, and mass; they never read pair scores from a cluster.

`must_find_type2_status` states the curation position in words and must not contradict the list. Because an empty list silently asserts nothing, the manifests are themselves under test: curated Type-2 ground truth must exist in at least two languages, and every entry must name at least two distinct files with its human evidence and its `min_nodes` extent attached.

### [CORPUS-PRECISION] Ranking rules

Ranking *is* the product, so the head of the report is where a false positive does the most damage. Two rules apply to the top-ranked clusters:

- `must_not_rank_first` names framework-mandated shapes for that language. Such code cannot be extracted or merged, so it must never outrank genuine copy-paste. Compare [CLONE-NOISE-*](noise.md).

  `forbidden_top_supertypes` is a list of **base-type names**, matched as an AST predicate: a ranked cluster fails when the type declaration its first occurrence overlaps names one of them in the language's heritage clause. The language is that of the first occurrence's file, resolved the way the engine maps files to parsers; a cluster carries no language of its own, and an occurrence in a file no parser claims fails the gate rather than passing it. Both the declaration containing the occurrence and any declaration the occurrence contains count, because the ranked occurrence is usually the mandated *member* — Flutter's `createState` — not the class header that makes it mandated.

  It is never matched against source text. The rule shipped as `text.contains("extends StatefulWidget")` and was wrong in both directions (gh #401): it fired on a comment or string literal that merely mentioned the supertype, and it missed a declaration whose clause was wrapped across lines. Type arguments are not base types — `extends State<LedgerView>` names `State` — and a language with no curated heritage grammar fails the gate rather than passing it, so a rule that cannot fire is never mistaken for a rule that found nothing.
- Language-agnostic: a top-ranked cluster whose first occurrence is a **table of literals** — a collection whose every element is a literal, or a run of at least three declarations whose every value is one — is a data table ranked as logic, and the gate fails. The verdict is read from the occurrence's parse tree, never from characters of source text: the rule that counted digits and separators scored a table of state names 0.00 and ordinary arithmetic under a version-matrix comment 0.74 (gh #452). A span that calls anything is code however many literals it holds, and a language with no curated table grammar fails the gate rather than passing it, for the same reason as the heritage rule above. Any visible closure component keeps its full mass and carries no data category. Implemented in `crates/deslop-test-support/src/corpus_data_table.rs`, with its per-language grammars beside it; every corpus language is asserted in both directions by its tests.

### [CORPUS-PRECISION-CURATED] Curated non-duplicates

`must_not_cluster` lists pairs a human confirmed are **not** duplication, each with `why`, `verified` (how it was checked) and `files`. The `precision` check fails when a single shown cluster spans every path in an entry.

This is [CORPUS-RECALL]'s predicate read backwards — the same "does a shown cluster span every curated path" question, opposite verdict — and visibility works the same way for the same reason: a false positive nobody is shown is not a false positive, so a cluster whose curated side is entirely hidden does not breach the entry. Suppressing it is the fix, not a loophole.

Without this field no manifest could express the thing seven open false-positive issues all say — *these are not duplicates and Deslop clustered them* — so none of them could be pinned on the repository it was reported against. An entry naming fewer than two files fails rather than passing vacuously: one path cannot describe a pair the engine wrongly joined.

### [CORPUS-CHECK-FIELDS] Every field a check reads is one the report writes

A check that reads a field the report never writes sees zero, silently. The data-table rule read `size` and `category` that way for months: it called a cluster of 34 copies "a cluster of 0 occurrences", and the exemption it keyed on `category` could never open (gh #540).

So the fields the corpus checks read are listed once, as a closed set, and the checks read a report only through that list. A test renders real reports and asserts every listed field is present, in the shape the checks read it as, wherever it should sit: on the report, in its `metrics`, on every cluster, on every occurrence. It then pins the values a check would see, so renaming a field fails one named test instead of reading as zero in every check.

#### For AI

`crates/deslop-test-support/src/report_field.rs` (`ReportField`, `ReportField::ALL`); enumeration test `crates/deslop/tests/corpus_report_fields.rs`. Add a field to the enum, never read a report with a string literal.

### [CORPUS-REGISTER] The clone register — independent ground truth

`must_find` and `must_not_cluster` are curated by whoever is working on Deslop, which is the problem: read the engine's code and you start writing down the engine's opinion of itself. A register is the same idea with the contamination removed.

Registers live in `corpus/register/<name>.json`, pinned to the commit they were judged at. Each entry names two or more ranges as `path:startLine-endLine`, with `why` (the judgement in plain English) and `verified` (the diff that was actually run, and what it returned).

**Three verdicts.** CLEARLY IN is an obvious clone — failing to report it is a false negative. CLEARLY OUT is a pairing that would be plainly wrong — reporting it is a false positive. NOT CLEAR is everything the judging rules do not settle; it is recorded so nobody re-litigates it and it asserts nothing. The rules measure before anyone hesitates ([CORPUS-REGISTER-CRITERIA]): two non-overlapping ranges of at least six non-blank, non-comment lines that diff empty, or differ only by one consistent renaming, are CLEARLY IN wherever they live, tests included; a ragged boundary around such a core is still CLEARLY IN, with the core named in `verified`; shorter idioms and hesitant edited copies are NOT CLEAR. Every NOT CLEAR filed before these rules (3,334 pairs) was cleared from the registers on 2026-11-08 so those pairs are judged again under them; CLEARLY IN and CLEARLY OUT entries were untouched. Each cleared pair, with its pinned commit, ranges and original note, is kept in `corpus/history/not-clear-cleared-2026-11-08.json` to be requeued. Most pairs are NOT CLEAR, and that is the healthy outcome: the register is worth something because it is small and unarguable.

**The judge never sees this codebase.** Judging happens in a folder built outside this repository by `make _judging-folder`, holding one directory per repository — the target source, two reports labelled A and B by a sealed coin flip, and candidate pairs rendered as source only — no rank, no mass, no band, no node count, no provenance. Loading any Deslop source or spec into the judge's context is contamination: the pass aborts and every verdict from it is discarded. The full protocol is `.agents/skills/clone-register-prepare` (preparer) and `.agents/skills/judge-clone-pairs` (judge).

**One predicate, both directions.** An entry is *matched* when some published cluster shows a distinct visible source location overlapping each listed range. One broad occurrence spanning both ranges, or two identical records of that location, do not show a pair. Occurrences with missing or inverted line coordinates cannot match. A matched CLEARLY IN is correct and an unmatched one is a false negative; a matched CLEARLY OUT is a false positive and an unmatched one is correct. Overlap rather than exact line equality is what makes the assertion non-fragile — it survives extent drift, rank movement, band movement and occurrence-count changes, and breaks only when the engine stops pairing two regions it must pair, or starts pairing two it must not.

**It is the only evidence of an accuracy change.** `scripts/compare-versions.sh` scores both engines against the register on every run and states the verdict. A version degraded against another only if it introduces a false negative or a false positive against the judged pairs; cluster totals, duplication percentages and rank movement are description, never verdict. A CLEARLY IN neither version finds, or a CLEARLY OUT both report, is a standing defect — real, and not slippage.

An empty `clearly_out` list must carry `clearly_out_status` prose saying so, for the reason `must_find_status` exists: emptiness is not evidence that precision is good.

**One register is not blinded.** `corpus/register/deslop.json` is Deslop scanned by itself, pinned at a `main` commit. A judge of this repository cannot avoid reading the engine, so its entries are filed by the maintainer from tracked issues — a false-positive issue becomes a CLEARLY OUT entry, a byte-identical pair the self-scan reports becomes a CLEARLY IN entry — each with the diff run at the pinned commit recorded under `verified`, and the register says so under `provenance`. It is scored like every other register, in the CI slice, so the engine is held to the pairs those issues settled. Nothing enters it without an issue number.

The protocol lives in two skills, deliberately split so neither role can drift into the other: `.agents/skills/clone-register-prepare` builds the workspace and files what comes back, and `.agents/skills/judge-clone-pairs` is the judging protocol, which never names this project and is copied to the root of the handed-over folder as `JUDGING.md`. Each repository directory links to that file, so a judge never reaches back here to read it. The A/B key and the pinned checkouts are written beside that folder and never inside it.

### [CORPUS-REGISTER-TYPE] Pinning a clone type

A CLEARLY IN entry may carry a `type`: `Type I`, `Type II`, `Type III` or `Type IV`, spelled exactly so, meaning what [CLONE-TYPE-TAXONOMY](taxonomy.md#clone-type-taxonomy-how-this-relates-to-the-research) says they mean. A blank or absent type means any type is acceptable. CLEARLY OUT and NOT CLEAR entries never carry one: a pair that is not a clone has no clone type.

**Judges always name it.** The judging protocol asks for a type on every CLEARLY IN, gives each type's definition, and settles it from the diff: the lowest type that accounts for every difference.

**A typed pair is found only under its own type.** The scorer counts a typed CLEARLY IN as reported only when the matching cluster's kind reports that type, by the [CLONE-KIND-LABELS](taxonomy.md#clone-kind-labels-use-the-same-names-everywhere) table:

| `type` | Found by a cluster of kind |
|---|---|
| `Type I` | `identical` |
| `Type II` | `nearly_identical` |
| `Type III` | `nearly_identical` or `loosely_similar` |
| `Type IV` | `same_behavior` |

So renamed code published as identical code is a false negative for a `Type II` entry: the engine reported the pair, but claimed it was something it is not. The scorecard prints the pinned type beside every such miss, with the kind the engine did report the pair under — `(Type I; reported as nearly_identical)` — so a reader can see why a pair the engine did report still counts against it. An untyped entry is found by any clone kind, exactly as before.

**A type the sources do not agree on is left unspecified.** When verdicts are merged ([CORPUS-REGISTER-MERGE]), the verdict alone decides whether a pair enters the register. Its type is written only when every source gave the same valid type — the standing register included, and a blank counts as a vote. `Type I` against `Type II`, a typed ruling against a blank one, or a label outside the four all leave the pair filed with no type, which means any type is acceptable. A standing entry whose type a later pass contradicts loses its type the same way; nothing else about it changes. Every pair filed without a type that some source did name is listed under `types_left_unspecified` in `docs/reports/verdict-merge.md`, with each source's type.

A type on anything but a CLEARLY IN is never written by the merge, and fails the scorer and `corpus_register_contract` if it ever reaches a register. Implemented in `crates/deslop-test-support/src/corpus_score/clone_type.rs` and `scripts/corpus/merge-verdicts/pass.mjs`; asserted by `corpus_score/tests/clone_type.rs`, `every_pinned_clone_type_is_a_research_type_on_a_clearly_in`, and `scripts/repository/verdict-merge-types.test.mjs`.

### [CORPUS-REGISTER-COVERAGE] How far the register is meant to go

The register is built up over time, never in one pass. The shape it is growing towards:

- **Two to three repositories per language, of visibly different size.** A single repository teaches the register that language's house style, not the language. A small library and a large application disagree about what repetition is normal, and the register needs both.
- **Roughly 100 CLEARLY IN and 100 CLEARLY OUT entries per repository.** Reaching that takes several judging passes at different seeds; a pass that yields a dozen firm verdicts out of two hundred candidates is doing well, not badly.
- **About 200 candidates per repository per pass, as a ceiling.** Past that a repository stops paying for the time. `scripts/corpus/register-workspace.mjs` caps the draw there. `make _judging-folder JUDGING_CANDIDATES=<n>` asks for a shorter pass, from 1 up to that ceiling; anything else is refused rather than clamped.

**Breadth beats depth.** When the choice is another pass on a repository already judged versus a first pass on a language with no register at all, the new language wins. A false positive that only appears in Kotlin is invisible until some Kotlin is judged, however deep the Python register goes.

Progress is measured against that shape, not against a percentage. A language with no register is a hole; a language with one small repository is a partial answer. `corpus/register/README.md` carries the current standing so the next pass can be chosen without re-deriving it.

Two rules hold at every size. **The register never grows by relaxing certainty** — a pass that produced four entries produced four entries, and topping it up with arguable ones destroys the only property that makes it worth having. And **an entry is never deleted or softened to make a run pass**; a contradicted CLEARLY IN means either the engine is wrong or the entry was never certain, and settling that needs a fresh workspace and a fresh reading of the source.

### [CORPUS-REGISTER-WORKSPACE] The folder a judge is handed

`make _judging-folder` produces one folder, and that folder is the whole of what a judge gets. It holds three things and nothing else:

- **The repositories.** Each checked out at its pinned commit, source only, no git history.
- **The reports.** Two pair lists per repository, cut down to which regions were grouped together. Rank, band, mass, node and occurrence counts, thresholds, timings, versions and cache statistics are all the engine's opinion of itself, and every one of them is stripped. The two lists are labelled A and B by a coin flip, and neither letter means "newer".
- **The judging protocol**, copied to the root as `JUDGING.md`, with a root `README.md` and a link named `JUDGING.md` in each repository directory. The root holds only those two files and the repository directories. Each repository holds only its source, reports, candidates, pinned commit, verdicts, and protocol link. This exact layout is required by the protocol before any verdict is made.

Four rules make the folder worth having, and each is enforced rather than trusted:

0. **Every word the judge reads is a copy.** The protocol and guide are files in `.agents/skills/judge-clone-pairs/`, copied across byte for byte — the protocol from `SKILL.md`, the guide from `handover/root/README.md`. Nothing is composed while the folder is built: prose written at run time is prose nobody reviewed, and two passes a month apart would hand two different folders to two judges.
1. **It never names this project.** The builder scans everything it wrote and refuses to finish if the name appears. A judge who learns what produced the reports is judging the tool, not the code.
2. **The key stays outside it.** Which engine got which letter is written to a sibling directory, never inside. Inside, it is the answer sheet.
3. **It lives outside this checkout.** A judge who can walk up into this source is contaminated, and every verdict from that pass is void.

Candidates are drawn up to a ceiling of 200 per repository, stratified across where a pair came from and how large it is, then shuffled — so one pass cannot end up all one engine's findings or all one size of block. Where a pair came from drives the sampling and is then discarded; the judge sees a number.

Built by `scripts/corpus/prepare-judging.sh` and `scripts/corpus/register-workspace.mjs`, asserted by `scripts/repository/judging-workspace.test.mjs`, and described for the two roles in `.agents/skills/clone-register-prepare` and `.agents/skills/judge-clone-pairs`.

### [CORPUS-REGISTER-QUEUE] How a new repository gets in

A repository cannot become a register until a judge has ruled on its pairs, and a judge cannot rule on pairs until a comparison has produced two reports for it. Left there, the corpus could never grow: the comparison would only ever scan repositories that already have a register.

`corpus/judging-queue.json` breaks that circle. It lists repositories waiting on a first pass — url, commit id, language, and why this one — and the comparison scans everything in it alongside the registers. Each queued repository then gets a workspace from `make _judging-folder` exactly like a judged one.

A repository leaves the queue once its register holds at least one CLEARLY IN. Until then it may already have a register holding only the CLEARLY OUT and NOT CLEAR pairs its judges agreed on. That is better than nothing, but it cannot catch a missed clone, so the repository stays queued for another pass, and the comparison scans it once, as its register. `crates/deslop/tests/corpus_commit_pins.rs` asserts that a queued repository's register holds no CLEARLY IN, and `crates/deslop/tests/corpus_register_contract.rs` asserts that a register with no CLEARLY IN is still queued, so the queue drains rather than growing a second copy of the corpus. Entries are pinned to a full commit id for the same reason a register is: the judge and the scan have to read one identical tree.

The CI accuracy gate does **not** scan the queue. It runs a small slice of judged registers, because a repository with no verdicts can answer no questions and would only cost time on every push.

### [CORPUS-REGISTER-MERGE] Getting verdicts back in

Several judges are sent the same folder and rule independently. Their answers become ground truth only where they **agree**: two judges who file one pair under two verdicts have between them said something false, and taking either answer would write that falsehood into the register and score every engine against it from then on.

`scripts/corpus/merge-verdicts.mjs` is the only way a verdict reaches a register.

**A pair is imported only when every source agrees on it** — this repository's existing registers and all the judged folders together. Each supplied judging folder must be distinct and file exactly one ruling on that candidate, including the source ranges it saw. A missing or repeated ruling leaves the pair out, as does a ruling without those ranges. Three sources agreeing with a verdict the register already holds leave it exactly as it is; two judged folders agreeing on a pair the register does not hold add it. Anything else is left out and written to the report. There is no majority, no tie-break and no preferred judge: a pair two readers see differently is exactly the pair a register must assert nothing about.

What counts as not agreeing, each named after the comparison that found it:

- `clearly_in/clearly_out` — one judge's CLEARLY IN against another's CLEARLY OUT. A claim about the source that cannot be half true.
- `clearly_in/not_clear`, `clearly_out/not_clear` — one judge committed where another would not.
- `occurrences_mismatch` — the ranges a judge filed against a candidate number are not the ranges `candidates/pairs.json` associates with it. A set comparison between two files that must agree; the report prints both range lists and infers nothing about why they differ.
- `register_conflict` — an earlier pass and this one read the same lines differently, one of them firmly. A standing NOT CLEAR is not a conflict: it asserts nothing, so when every new source agrees on CLEARLY IN or CLEARLY OUT the pair is promoted out of `not_clear` and counted as `pairs_promoted` ([CORPUS-REGISTER-CRITERIA]; `a standing NOT CLEAR is promoted when every new judge agrees on a firm verdict` in `scripts/repository/verdict-merge.test.mjs`).
- `duplicate_pair` — the draw showed one pair of regions under two candidate numbers, and they were answered differently.
- `incomplete_independent_passes` — one or more supplied folders omitted the pair or repeated its ruling; no verdict from that candidate is imported.

The rest of the rules:

- **At least two judges must have ruled.** One reader with a firm opinion is an opinion; two arriving at it separately is evidence.
- **Prose.** A scored entry states its judgement and its diff at length. NOT CLEAR is held to a note instead: it asserts nothing, so there is no assertion to state, and refusing a terse note would throw away the record that stops the next pass re-reading a pair somebody has already ruled on.
- **One tree.** Every judged folder and the register must name the same commit. A line number means nothing without the tree it was read in.
- **Judges must have been shown the same candidates.** Candidate numbers are the only handle a verdict has on a pair, so two workspaces with different pair lists would have their verdicts cross-matched into disagreements that never happened. The run refuses outright.
- **Judges must finish the same repositories.** A repository absent from one folder is an unfinished pass, not an empty verdict. The merge refuses the whole run before creating or draining any register.
- A repository whose register now holds a CLEARLY IN leaves `corpus/judging-queue.json` in the same run. One whose agreed pairs are all CLEARLY OUT or NOT CLEAR is filed and stays queued, per [CORPUS-REGISTER-QUEUE].

A clone type the sources did not all agree on never leaves a pair out: the pair is filed without a type ([CORPUS-REGISTER-TYPE]).

`docs/reports/verdict-merge.md` holds what was left out, and which pairs were filed without the type some source named. Every string in it is a column header, a label derived from the verdicts themselves, or a value read out of a judging folder — the only sentences are the judges' own, quoted. Rows are sorted by kind, repository and candidate, so two runs over the same verdicts produce the same document.

Asserted by `scripts/repository/verdict-merge.test.mjs`, which drives the script against throwaway judging folders that agree and that do not.

### [CORPUS-SCORE-RENDER] The scorecard formats figures and never derives one

The scorecard is written by the run that took the measurements ([CORPUS-SCORE]), and the module that writes it is allowed to format and nothing else. Every number it prints was computed upstream, so the markdown a human reads and the JSON scorecard beside it cannot disagree — there is no second implementation of the arithmetic to drift.

Tables read **side by side**: the corpus standing is one measure per row with a column per engine, and each per-repository table is one repository with a column per engine. A reader compares two builds by moving along a row, never by holding two documents open. Missing figures render as an explicit absence rather than a zero, because "not measured" and "measured as none" are different claims about a run.

Implemented in `crates/deslop-test-support/src/corpus_score/render.rs` (document shape) and `render/cells.rs` (cell formatting), pinned by `corpus_score/tests/render.rs`.

### [CORPUS-SCORE] The accuracy score

The register says which pairs are real. The score says how the engine is doing against them, in one number per repository and one for the corpus.

**The number.** `score = 100 × correct / judged`, where `judged` is every CLEARLY IN and CLEARLY OUT entry and `correct` is the ones the engine answered right. A CLEARLY IN it reports is correct; one it misses is a **false negative**. A CLEARLY OUT it stays silent on is correct; one it reports is a **false positive**. Both wrong answers are bugs, and each costs exactly one judged pair — no weighting, no partial credit.

**A typed CLEARLY IN is answered only by a cluster of its type** — see [CORPUS-REGISTER-TYPE].

**A report answers a clone verdict only through a clone finding.** Each judged range must overlap a different visible occurrence in the same cluster. The scorer reads the cluster classification from `kind` alone, through the shared clone-kind registry. A report with a cluster that carries no `kind` fails the scoring run with an error naming the repository and the cluster; it is never scored as "no clone" (`a_report_without_kind_fails_the_run_and_names_the_cluster`, `only_the_kind_field_classifies_a_cluster`). `structural_only` means matching shape without verified copied content, so its occurrences cannot satisfy CLEARLY IN or breach CLEARLY OUT. An unknown classification cannot certify a clone either. If an informational family also contains a real clone pair, a separately published clone cluster must show that pair; the informational family alone is not proof. Asserted by `informational_findings_cannot_satisfy_either_verdict` and `only_a_clone_finding_certifies_a_pair_inside_a_mixed_family` under [CORPUS-SCORE].

A register with no entries scores **nothing**, never 100%. Being asked no questions is not the same as answering them all correctly, which is why the denominator is printed beside every figure.

**The corpus score is `correct / judged` over every judged pair**, not the mean of the per-repository scores. Averaging percentages would let a repository with two judged pairs outvote one with two hundred.

**Matched-range coverage is description.** For each judged range, the scorer counts the union of its lines overlapped by visible occurrences of a matching cluster; it sums those covered lines and the inclusive judged lines across the ranges. When several clusters match, it shows the one covering the most judged lines, retaining report order for a tie. The markdown scorecard shows both counts and their percentage beside each engine's verdict. The corpus standing also sums covered and judged lines across reported CLEARLY IN pairs, excluding missed and CLEARLY OUT pairs; the JSON scorecard carries the same aggregate. A one-line overlap remains a match, but the reader can see that it covers little of the judged source. Coverage never changes a verdict or gate. Implemented in `crates/deslop-test-support/src/corpus_score/coverage.rs` and `gate.rs`, and asserted by `the_scorecard_describes_how_much_of_each_pair_was_reported` under [CORPUS-SCORE-RENDER].

**Cost is measured and reported, never scored.** Every scan runs under the same measurement the ceiling suite uses ([CORPUS-MEASURE]), recording wall time, CPU time, peak CPU and peak memory. They sit beside the score so two runs can be compared honestly; a slower engine that finds the same pairs has not become less accurate. Cluster and pair totals are description in exactly the same way.

**[CORPUS-SCORE-COST-COMPLETE] An incomplete measurement is absent, never fast.** Aggregate wall time is shown only when every scanned repository has a timing file. Aggregate CPU time, peak CPU and peak memory additionally require that every such file measured that field. The JSON scorecard records an absent aggregate as `null`, and the Markdown shows `—`; neither turns a missing run into zero cost. The strict score gate fails when a judged run lacks its timing file, while a comparison can still render the available per-repository measurements without publishing a partial aggregate.

**The gate is the judged pair record.** Every judged pair is held to its own last recorded outcome in `corpus/register/outcomes.json` — see [CORPUS-SCORE-OUTCOMES]. There is no count allowance and no minimum-score percentage. A score is `100 * (judged - false negatives - false positives) / judged`, so a percentage threshold is a defect allowance divided by the size of the register: the number on the page never changes while what it permits multiplies as the register grows. A per-repository count is better but still blind: one pair fixed and another broken in the same change leave it exactly where it was. Only a record of each pair can tell a regression from a defect that was already there.

**The report is mechanical, and it lives in the repository.** The markdown and JSON scorecards are written by the run that took the measurements, not by whoever is reading them. No figure in either document is transcribed, summarised or re-typed by hand or by an agent, and **neither is ever hosted, uploaded or published anywhere** — a report you cannot re-run, diff and reproduce from the tool is not evidence, it is somebody's recollection. Point at the path.

**The scorecard states its own scope.** Before any figure, the scorecard says how many repositories were scanned, how many distinct languages they cover, and names those languages. A run over part of the corpus is the normal case — the whole corpus takes far longer than anyone waits — so a scorecard that opens on a score invites a partial run to be read as a full one. This is the same reason [CORPUS-CI] makes a scheduled run name the repositories it skipped. Rendered by `[CORPUS-SCORE-RENDER]` in `crates/deslop-test-support/src/corpus_score/render.rs`; asserted by `the_scorecard_states_how_many_repositories_and_languages_it_covers`, which counts three repositories across two languages so a count cannot be right by accident.

**Comparisons read side by side.** Every table in the scorecard gives each engine its own column: the corpus standing is one measure per row, and each per-repository table is one repository per row. Two figures a reader is meant to compare never sit a row apart, because a comparison split across rows is one the reader has to reassemble by eye. The per-repository table also says whether each defect is **new** against the first engine or **standing** in both, so a regression is never confused with a bug that was already there.

**One implementation.** The scoring, the gate and the scorecard markdown are all `deslop-test-support`'s `corpus_score` module, run through the `corpus-score` binary. Nothing outside Rust computes a count, a percentage or a delta; the shell measures and orchestrates, and `scripts/compare-versions-summary.mjs` reads the scorecard rather than deriving anything from it, so the two documents cannot disagree. The scorer is deliberately built from the working tree and never from a compared engine's source: two engines in a comparison must be scored by one identical scorer.

**Three entry points, one report.** `scripts/corpus/score-gate.sh` scans the register-backed targets with the current build and holds every judged pair to its record — this is what CI runs, on a small slice. `scripts/compare-versions.sh` scans the same targets with two engines and additionally reports whether the second lost ground against the first. The `corpus_*` tests behind `make test-corpus` file each scan they make into the same scorecard ([CORPUS-REPORT]). All three write the same run manifest and render it through the same code.

### [CORPUS-SCORE-OUTCOMES] Every judged pair's outcome is on record

`corpus/register/outcomes.json` lists every judged pair a corpus run has scored: its repository, its verdict and its ranges, whether the engine answered it right (`pass`) or wrong (`fail`), when that outcome was recorded (`since`, the timestamp of the run that recorded it), the engine that run scored, and the `commit` — and release `version`, when there is one — that engine was built from ([CORPUS-HISTORY-SOURCE]). Only a run tied to a commit writes it. It answers two questions at a glance: which judged pairs fail today, and how long each has failed.

**How a run is held to it.** A run scores every judged pair, then reads the last engine's answer against the record:

| Answer now | On record | Standing | The run |
|---|---|---|---|
| right | failing | fixed | passes; the pair goes on record as passing |
| right | passing, or not recorded | passing | passes; a new pair goes on record as passing |
| wrong | failing | still failing | passes; the scorecard lists the pair as a known defect, tracked |
| wrong | not recorded | not on record | **fails** until explicitly accepted |
| wrong | passing | regressed | **fails** |

**Every pair stands alone.** No count, score or net figure gates the run: one regressed or unrecorded pair fails it however many other pairs the same run fixed (`a_fixed_pair_never_offsets_a_regression_and_every_result_is_listed`). A fixed pair changes the record, and CI fails until that record is committed, so a gain is never silent either. Every scorecard ends its record section with **Every judged pair**: one row per scored pair with its result and its standing.

**Unaccepted failures and regressions fail the run.** A newly judged false negative or false positive fails even when it has never passed before. Only a judged pair explicitly recorded as failing is tolerated. A pair that has passed once must keep passing.

**The record only tightens.** Every run writes the record back. A fixed pair and a newly judged passing pair go on record as passing, and a pair its register no longer judges leaves the record. A regression is never written over the pass it broke, and a repository the run did not scan keeps its entries untouched. A failing pair goes on record only through `make _accept-corpus-failures RUN=<run.json>`, which re-scores a finished run without scanning again and records its unrecorded failures as failing. It never moves a passing pair to failing: a regression is fixed, never accepted. Accepting is the admission that a defect shipped, and it shows in the diff for review.

**CI refuses an uncommitted change.** The `corpus-score` job fails when its run changed the record. A fix left off the record would keep the pair on record as failing, and its next regression would pass as the old tolerated defect.

**Pairs are keyed so every run agrees.** A pair is its repository — named as its register file is, in lower case — its verdict and its ranges, sorted. The record is written sorted by that key, so two runs over the same answers write the same file.

**The scorecard shows it.** The JSON scorecard writes every judged pair once, under its repository ([CORPUS-REPORT-ENTRY]), and every failure under `verdict.failures` with whether it is a regression. The markdown's **Judged pair record** section says whether the run kept to the record and lists every pair it fixed, and each wrongly answered pair in the defect list says how it stands against the record.

#### For AI

- Implemented in `crates/deslop-test-support/src/corpus_score/outcomes.rs` (`standings`, `record`), `run.rs` (`write_scorecard`, `Scoring`) and `render/outcomes.rs`. `corpus-score score --gate` exits non-zero on an `unrecorded` or `regressed` pair (`Standing::fails_the_run`) or any failed curated check; `--accept-failures` cannot be combined with it.
- Pinned end to end by `corpus_score/run/tests/record.rs`, over the file on disk by `every_recorded_pair_is_a_pair_its_register_judges` and `the_record_holds_one_outcome_per_pair_in_one_stable_order_and_nothing_else` in `crates/deslop/tests/corpus_register_contract.rs`, and in CI wiring by `scripts/repository/score-gate-source.test.mjs`.

### [CORPUS-SCORE-GATE-SLICE] The default gate covers every register judging 50+ pairs

The default `score-gate.sh` slice is exactly the registers that judge at least 50 pairs CLEARLY IN or CLEARLY OUT — today fifteen, covering JavaScript, TypeScript, C#, F#, Go, Rust, Dart, PHP, Python and C. A register under 50 judgments is scored by `make compare` and `make _score-corpus` but does not gate CI: too few verdicts score an engine on luck. A register that reaches 50 joins the slice; `scripts/repository/score-gate-source.test.mjs` fails until it does, and fails if a thinner register is added. `--list-default-targets` prints each target's URL, exact judged commit and language directly from its register without building or scanning.

### [CORPUS-SCORE-GATE-SHARD] CI scores each gate repository in parallel

CI builds the engine and the scorer once (`corpus-targets`), publishes both as one artifact, and fans `corpus-score` out as a matrix from `score-gate.sh --list-ci-matrix`: one job per slice repository, `fail-fast: false`, each running `score-gate.sh <that repository>` with `SCORE_GATE_PREBUILT=1`. Scoring one repository leaves every other repository's record untouched ([CORPUS-SCORE-OUTCOMES]), so each shard holds its own pairs to the record and fails on a regression or an unrecorded failure. Any failing shard fails `corpus-score`, which the aggregate `ci` job requires. Each shard writes its scorecard to the job summary, so every judged pair's result and standing is listed on the run page, pass or fail. A local run never uses prebuilt binaries ([CORPUS-HISTORY-SOURCE]).

### [CORPUS-SCORE-GATE-JUDGED] The gate scans judged repositories, and fails when it judged nothing

A gate can only score pairs a judge ruled on, so `score-gate.sh` scans only repositories whose register judges at least one pair CLEARLY IN or CLEARLY OUT. This holds for the default slice, `--all-judged` and targets named on the command line alike.

The gate fails rather than shrinking its scan:

- a target with no register, or one holding only NOT CLEAR verdicts, fails the run and names the target;
- a register that cannot be read, or is missing its url, commit or language, fails the run. It never drops that register, or the ones listed after it, from the scan;
- an empty target list fails the run;
- `corpus-score score --gate` refuses a run that scored no judged pair and writes no scorecard, so it can never be headed PASSED. An ungated `corpus_*` test still reports a repository no register judges ([CORPUS-REPORT]).

Implemented by `resolve_targets` in `scripts/corpus/score-gate.sh`, `require_judged`, `judged_names` and `register_targets` in `scripts/corpus/target-repos.sh`, and `write_scorecard` / `nothing_judged` in `crates/deslop-test-support/src/corpus_score/run.rs`. Pinned by `scripts/repository/score-gate-targets.test.mjs` and `corpus_score/run/tests/gate.rs`.

### [CORPUS-SCORE-COMPARE] Comparing two engines

**Degradation has a hard definition.** Version B degraded against version A only if B misses a CLEARLY IN that A found, or reports a CLEARLY OUT that A stayed silent on. A defect both engines share is a **standing defect** — real, and reported as such, but not slippage.

**The default run produces a score.** With no target named, `scripts/compare-versions.sh` compares the two engines over every judged register. Environment variables override its defaults, and positional arguments override both.

**Every comparison states its provenance.** The report carries both Deslop commit ids in full, each target repository's exact commit, and the sha256 of each binary that produced the figures. `scripts/compare-versions-summary.mjs` lifts every figure verbatim from the engine's report JSON or from the scorecard; the only thing it works out itself is which published cluster ids the two engines share.

### [CORPUS-REPORT] Every corpus run writes the same report

Whichever way the corpus is run — `make score-gate`, `make compare`, `make test-corpus`, `make _test-corpus-ci`, or one `corpus_*` test on its own — it ends in the same markdown and JSON scorecard, rendered by `crates/deslop-test-support/src/corpus_score/run.rs`. Each one reports, per repository and for the whole run:

- **accuracy** — the clone-register score where a register judges the repository ([CORPUS-SCORE]), and the curated checks where a corpus test ran them ([CORPUS-REPORT-CHECKS]);
- **wall time**, **CPU time**, **peak CPU** and **peak memory** ([CORPUS-MEASURE]).

A repository with no register is still listed. Its accuracy is its curated checks, and its cost is its cost; leaving it out would make a run over flutter produce an empty scorecard.

**A crashed scan is a result.** A scan that exits non-zero — an out-of-memory abort above all — is filed with a failed `scan` check that quotes everything the scan wrote to stderr, and with the wall time, CPU time, peak CPU and peak memory it reached before it stopped. The test then fails on it. A crash that left no row would read as a repository nobody scanned, and the memory figure of a scan that ran out of memory is the one that matters most. Under the strict score gate, a judged run with no report is an error rather than an unscored row.

**Every run writes its own scorecard, named after what ran and when**, in UTC with the time's colons written as dashes so the name is legal on Windows. No run overwrites another, and the names sort in the order the runs happened.

| Run | Scorecard |
|---|---|
| `make score-gate` | `.corpus/score-gate/score-gate-2026-09-27T03-35-02Z.md` |
| `make _score-corpus` | `.corpus/score-gate/score-corpus-2026-09-27T03-35-02Z.md` |
| `make compare` | `.corpus/version-compare/reports/compare-2026-09-27T03-35-02Z.md` |
| a `corpus_*` test, alone or under `make test-corpus` / `make _test-corpus-ci` | `.corpus/test-corpus/corpus_flutter_dart-2026-09-27T03-35-02Z.md` |

Each markdown scorecard has a `.json` twin of the same name. A corpus test is named by the test itself — libtest runs each test on a thread carrying its name — so the name cannot drift from a copy typed at a call site.

**A corpus test's scorecard covers what that test scanned.** Before it asserts anything, the test writes its scorecard and, in a directory of the same name beside it, what the scorecard was rendered from — the scan's report, its cost, its curated-check outcome and the run manifest — so a failing test still leaves the document that says why, and any scorecard can be re-rendered later. The corpus workflow keeps `.corpus/test-corpus/` out of its cache, so a job's summary prints only the scorecards that job wrote. Implemented in `crates/deslop-test-support/src/corpus_record.rs`, with the file-then-judge order every test follows in `corpus_judge.rs`; pinned by `corpus_record/tests.rs` and by `an_unregistered_repository_reports_its_checks_and_its_cost` in `corpus_score/run/tests.rs`.

**[CORPUS-REPORT-ENTRY] A judged pair is written as pass or fail.** A judged pair is answered exactly or it fails, so the JSON scorecard writes each one as its verdict, its ranges and `outcome`: `pass` or `fail`. A failure adds `failed`, the one thing that failed: `not reported` (a CLEARLY IN no cluster shows), `reported as <kind>, judged <type>` (a typed CLEARLY IN shown only under another kind), or `reported in cluster <id>` (a CLEARLY OUT a cluster shows). The scorer's working — the matching cluster, its coverage, the judge's reason — is not written per pair; the markdown scorecard shows it where it explains a result, and the register holds the reason. Implemented in `crates/deslop-test-support/src/corpus_score/written_entry.rs`; pinned by `corpus_score/tests/written.rs` and by the scorecard sections asserted in `corpus_score/run/tests/history.rs`.

**[CORPUS-REPORT-CHECKS] Curated checks sit beside the register score.** For every repository a corpus test scanned, the scorecard lists how many of the `corpus/<name>.json` checks passed and names each failure, marked `known` when `corpus/known-failures.json` tracks it and `NEW` when it does not. A repository whose manifest curates no accuracy claim is marked `ceilings only`, because its pass says nothing about whether detection there is correct. A check whose curated input is empty is listed as `unasserted` and counted as neither passed nor failed, and the ratchet never reports it as possibly fixed. Implemented by `corpus_judge::asserts_something`; pinned by `corpus_judge/tests.rs`. A run that evaluated no curated checks shows `—` rather than a pass. The determinism tests file their own record, labelled `<repo> (determinism)` and not scored against the register, so one register is never counted twice.

**[CORPUS-REPORT-VERDICT] The scorecard opens with its verdict.** The first line says whether the run passed — `# ✅ PASSED — Corpus accuracy scorecard` or `# 🔴 FAILED — Corpus accuracy scorecard`. An unrecorded incorrect judgment, a regression against the pair record or run history, or any failed curated check fails the verdict. Tracking a check in `corpus/known-failures.json` does not make the verdict pass. Under FAILED, a red caution block counts and lists every blocking failure: the repository, check or judged pair, and what was observed. Only explicitly accepted judged failures follow in a separate note; these remain bugs but are tolerated until fixed. Failed checks come first, repository by repository, then judged pairs. Only the last engine is judged. JSON carries every failure in `verdict.failures`; `regression` distinguishes prior passes that failed from other blocking failures. Implemented in `crates/deslop-test-support/src/corpus_score/verdict.rs` and `render/verdict.rs`; pinned by `corpus_score/tests/verdict.rs`, `tests/verdict/gate.rs` and `run/tests/verdict.rs`.

### [CORPUS-HISTORY] The whole judged corpus, tracked run over run

`make _score-corpus` (`scripts/corpus/score-gate.sh --all-judged`) scans every register that judges at least one pair CLEARLY IN or CLEARLY OUT, and no repository without judgments. `--list-judged-targets` prints that list without building or scanning. CI does not run it: the CI gate is the slice in [CORPUS-SCORE-GATE-SLICE], sharded per [CORPUS-SCORE-GATE-SHARD].

**Read it in `corpus/history/HISTORY.md`.** The page is rendered again from every run record each time a run is added, and is never edited by hand. Newest run first, it has:

- **Runs** — one row per run: when it ran, its source (the release version when there is one, then the commit), passed or failed, correct / judged, score, regressions, other defects without a recorded prior pass, total wall time, total CPU time, peak memory and the machine;
- **By repository** — one table per repository, one row per run: whether it matched its judgments, correct / judged, CLEARLY IN found, CLEARLY OUT absent, false negatives, false positives, wall time, CPU time, peak CPU and peak memory;
- **Judged pairs the latest run gets wrong** — each marked as a regression or a known defect, with what failed;
- **Regressions** — every judged pair any run found going backwards, with the run it passed in.

**Each run is recorded in its own file**, `corpus/history/runs/score-corpus-<UTC timestamp>.json`, committed so the history is tracked. A record holds when the run was generated, the scorecard it wrote, the engine, its source ([CORPUS-HISTORY-SOURCE]), the machine (operating system and version, architecture, CPU model, logical CPUs, physical cores, memory — CPU and memory figures only compare on one machine), the run's totals, how many regressions and other defects without a recorded prior pass it had, every repository's counts and cost, every judged pair — its repository, verdict and ranges, and `pass` or `fail`; a failure also names what failed and, only when it passed before, `regression: true` — and every backslide.

**One judgment going backwards fails the run.** A judged pair that passed in any earlier recorded run, at the same commit, and fails now is a **backslide**. There is no allowance and no way to accept one: once a pass is recorded, every later run of that commit is held to it. A pair judged at a different commit is a different pair. A failed run is still recorded, with `passed: false`, matching the full scorecard verdict including curated checks. A newly unrecorded incorrect judgment fails without being counted as a regression. The JSON field `known_defects` retains its original name for compatibility and counts failed judgments without a recorded prior pass, whether accepted or unaccepted; the human table labels it **other defects**.

The scorecard of a run held to the history has a **Run history** section: the source, the machine, one row per repository saying whether it matched its judgments with its score and cost, and either a PASS line or every backslide. Each backslide is also listed in the verdict at the top, and `corpus-score score` exits non-zero on it.

- Implemented in `crates/deslop-test-support/src/corpus_score/history.rs`, `history/store.rs`, `render/history.rs` and `render/history_log.rs`, wired through `run.rs` (`write_scorecard`, `Scoring::history`) and `corpus-score score --history`, which requires `--gate`. Targets come from `judged_targets` in `scripts/corpus/target-repos.sh`.
- Pinned end to end by `corpus_score/run/tests/history.rs`.

### [CORPUS-HISTORY-SOURCE] Every result is tied to a commit

Every recorded result names the commit of the engine that produced it, in full, and the release version beside it when a release tag (`v*`) points at that commit. A version is only a name for a commit, and a name can be re-pointed; the commit is the source. The run manifest names both on each engine; a run history record, every `corpus/register/outcomes.json` entry and both scorecards carry them.

- **A run tied to no commit records nothing.** It still writes its scorecard, but it neither writes the judged pair record nor joins the run history; asked to accept failures or to join the history, it is refused.
- **A local run refuses uncommitted changes.** `score-gate.sh` (both modes) and `compare-versions.sh` stop before building when the working tree has any uncommitted change, naming each one: a commit does not name source nobody committed.
- **A local run rebuilds from nothing.** `score-gate.sh` cleans the release build of `deslop`, `deslop-core` and `deslop-test-support` before it builds, so the binaries that run are the committed source. `compare-versions.sh` already builds each engine from a fresh extract of its commit.
- CI's checkout and build are fresh on every run, so CI is not held to the last two rules; it is told apart by the `CI` environment variable.
- Implemented in `corpus_score/source.rs`, `outcomes.rs` (`write_back`) and `history.rs` (`hold`); in scripts by `is_local`, `require_clean_tree` and `release_version` in `scripts/corpus/target-repos.sh`. Pinned by `corpus_score/run/tests/history.rs` and the record field list in `crates/deslop/tests/corpus_register_contract.rs`.

### [CORPUS-BASELINE] The known-failures ratchet

`corpus/known-failures.json` records checks that already fail, each mapped to a tracked issue.

- **Locally, `make test-corpus` ignores the file entirely** and fails on everything. Local runs stay honest.
- **`make _test-corpus-ci` reads it** and fails only on checks *not* recorded — that is the regression gate, and it is what the scheduled workflow runs.
- Adding an entry is admitting a defect shipped. Fixing it and deleting the entry is the only correct exit. Widening a ceiling or deleting an assertion to clear an entry is prohibited.
- `_checks` describes exactly the checks the gates evaluate. A retired check leaves the file and the gate together, so the scorecard never counts a pass for a check that did not run. Pinned by `corpus_manifest_contract.rs`.
- Check ids are rank-independent by construction: ranks move between runs while [PIPELINE-DETERMINISM] is unmet, so a rank-bearing key would churn the baseline into uselessness.

### [CORPUS-CI] Scheduled, never blocking

The corpus workflow is scheduled and dispatchable, and has **no `pull_request` trigger**. It reports; it does not gate. Merges must not depend on a suite that is red on tracked defects, and a suite that is red on tracked defects must not be quietly weakened to make it green.

Scheduled runs scan a slice sized to finish in about a minute, not the whole corpus. The job summary names every repository scanned and every one skipped, both read from the Makefile by `make _corpus-coverage`, so a green scheduled run is never misread as full coverage. Pinned by `scripts/repository/test-selection.test.mjs`. The slice is selected by `--exact`, never by substring: a filter that matches part of a test name selects nothing the day a test is renamed, and an empty run reports green (gh #412).

Every test in the suite is `#[ignore]`d under [SKIP-TOO-LARGE-FOR-CI] and cites **gh #422**, which records why — each scan's measured cost is its manifest's `ceilings` (`corpus/flutter.json` alone needs gigabytes of memory and minutes of wall time, far past a hosted runner) — and the memory work that would let these tests move into the PR gate. `--ignored` is what selects them; nothing is selected by name. See [release.md §TEST-SELECTION-SKIP](release.md).

`make test` and `make lint` still **compile and lint** the target. Skipping costs coverage of the suite's execution, never of its compilation: the earlier `required-features` gate removed it from `--all-targets` entirely, and commit `77bcbaed5` left it uncompilable, with nothing to notice until someone ran `make test-corpus`.
