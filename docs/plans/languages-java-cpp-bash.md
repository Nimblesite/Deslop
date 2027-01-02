# Java, C++ and Bash support

Adds three parsers under [PIPELINE-LANG-TRAIT]. Contracts land in [languages.md](../specs/languages.md) as `[LANG-CAND-JAVA]`, `[LANG-CAND-CPP]` and `[LANG-CAND-BASH]`. This plan records what was measured before any code was written, the decisions taken, and the work split.

Every finding below was measured by parsing real samples with the pinned grammars, not read off documentation. Each stage is reviewed adversarially by a pi agent before the next starts; reviews are logged in `~/Documents/Code/PiNotes`.

## [LANG-PLAN-GRAMMARS] Grammar pins

| Grammar | Pin | Released | ABI | Measured gaps |
|---|---|---|---|---|
| `tree-sitter-java` | `=0.23.5` (crates.io, latest) | 2024-12 | 14 | `import module java.base;` (Java 25) is an error node. Records, sealed types, switch patterns, text blocks, `_` and record patterns parse clean. |
| `tree-sitter-bash` | `=0.25.1` (crates.io, latest) | 2025-12 | 15 | None on a 45-line script covering heredocs, `[[ ]]`, `(( ))`, arrays, process substitution and `case`. zsh syntax fails (4 errors in 8 lines). |
| `tree-sitter-cpp` | git `rev` on upstream `master` | 2026-12 | 15 | crates.io `0.23.4` is from 2024-11 and fails on `export module`, `if consteval` and explicit object parameters. Upstream fixed all three, plus two scanner memory-safety fixes (#370, #372), and never published. |

- The C++ pin is a git revision, the same shape as the Osprey grammar pin. The CI "Verify grammar pins" step must accept it.
- The CI pin gate must list all three grammars, and accept the C++ git-revision pin as exact.
- `tree-sitter` 0.26 loads ABI 14 and 15; C# and TypeScript already ship on ABI 14.

## [LANG-PLAN-GOTCHAS] Gotchas found

### All three

- **Parse errors are silent.** Outside Osprey, an `ERROR` node is kept as an ordinary structural kind. Unsupported syntax therefore degrades one region of a file instead of skipping the file. Unchanged by this work; each contract names the syntax known to fail.
- **Noise filters are keyed by language.** A new language gets none of them until a row is added, so it fails open: more is reported, nothing is hidden. Each row added below arrives with the fixture that needs it.
- **Registration is spread over about twenty places** (parser registry, boilerplate, signature filter, snippet grammar map, operator table, display names, highlighter, MCP limits, VS Code manifest and registry JSON, JetBrains file matching, language icons, CI pin gate). `lang_registry_vsix_parity.rs` and `analysedLanguages.unit.test.ts` catch the editor half.

### Java

- **`i++` and `i--` would be the same code.** `update_expression` leaves its operator unfielded, so it needs a row in `UNFIELDED_OPERATOR_PRODUCTIONS`. Binary, unary and assignment operators are fielded.
- **Interface and abstract methods are C prototypes again.** A bodiless `method_declaration` has the same kind as a real method and every one-argument one has the same shape. It becomes scaffolding, as [LANG-CAND-C-PROTOTYPE] did for C.
- **`package` is mandated prologue** (the directory dictates it), like Go's package clause. `import` is import boilerplate.
- **Accessor runs.** Getter and setter runs match across every value class. PHP already has [CLONE-NOISE-PHP-ACCESSORS]; Java needs the same rule, shared rather than copied.
- **`@Override` is contract proof.** [CLONE-NOISE-POLYMORPHIC-CONTRACT] reads Dart, C# and TypeScript markers today; Java's annotation joins them, and Java types join the contract index.

### C++

- **`.h` is ambiguous.** The C grammar gives 7 errors on a 14-line C++ header; the C++ grammar gives 0. The C++ grammar is not a safe replacement either: C that uses `class`, `new` or `template` as names, and K&R definitions, fail under it (5 errors on a 16-line C file).
- **C++ is C plus 73 node kinds.** Only two C kinds are missing from the published C++ grammar (`macro_type_specifier`, `variadic_parameter`). One set of kind tables serves both grammars, because a grammar never emits a kind it does not have.
- **Preprocessor and prototype rules carry over unchanged.** In-class member declarations (`void draw() const;`, constructors, destructors, pure virtuals) are prototypes too.
- **`using namespace x;` and `using x::y;` are imports.** `using Alias = …` declares a type and stays evidence.
- **Type-level tokens collapse by existing doctrine.** `&` against `&&` in a declarator, `operator==` against `operator<`, `override`, `public`, `static`: all are names or qualifiers, which already collapse for C. No operator rows are added for them.
- **Uppercase `.C` and `.H`** mean C++ by convention, but extensions are matched lowercase, so they stay C.

### Bash

- **Named operators lose their text.** `-f`, `-d`, `-gt`, `-lt`, `=~` are named `test_operator` leaves, and normalisation keeps only a node's kind. `[ -f x ]` and `[ -d x ]` would be identical code. The operator walk reads anonymous tokens only, so a named leaf in an operator field needs its own rule, and that rule needs the source text.
- **Nine productions carry unfielded behaviour:** `&&` against `||` (`list`), `|` against `|&` (`pipeline`), `>` against `>>` against `<` (`file_redirect`), `while` against `until`, `for` against `select`, `=` against `+=`, `declare`/`local`/`export`/`readonly`, and `<<` against `<<-`.
- **Everything is a `word`:** command names, flags and arguments. The command name stays under its `command_name` wrapper as literal content, so `rm -rf "$x"` and `cp -r "$x"` are never called a renamed copy. Variable names collapse to identifiers.
- **No import carrier.** `source lib.sh` is an ordinary command and nothing in the grammar marks it. A known gap, stated in the contract.
- **Discovery is by extension.** `.sh` and `.bash` are claimed. A script with a shebang and no extension is not found, and `.zsh` is not claimed because the grammar cannot read it.
- **The shebang is a comment** in this grammar and drops as trivia.

## [LANG-PLAN-DECISIONS] Decisions

1. **Shared C family module.** `lang/c.rs` becomes the home of both specs: one identifier table, one literal table, one comment table, two `LanguageSpec` values differing only in id, extensions and grammar. Every dispatch arm written `"c"` becomes `"c" | "cpp"`.
2. **`.h` goes to whichever grammar reads it.** Parsed as C first. Only when that parse has errors is it parsed as C++, and C++ wins only with strictly fewer errors. A tie stays C, so no existing C result moves.
3. **Named operator leaves.** A childless named node sitting in an `operator` field normalises to `__op__<its text>`, decided by the field, never by a per-language list.
4. **Extensions.** Java: `java`. C++: `cpp`, `cc`, `cxx`, `hpp`, `hh`, `hxx`, `ipp`, `tpp`, `ixx`, `cppm`. Bash: `sh`, `bash`.
5. **Refactor actions** (extract, merge) are not offered for the three languages.

## [LANG-PLAN-FIXTURES] Fixtures per language

The C set is the template: `<lang>-small` (a real copy is reported with exact files, count and bucket), `<lang>-type3`, `<lang>-dissimilar-functions` (nothing reported), one fixture per gotcha above, an AST golden, and an MCP language test. Tests assert rendered reports through the CLI.

## [LANG-PLAN-SPLIT] Work split

- **Claude:** shared C family, C++ contract, `.h` routing, named operator leaves, Bash contract, their fixtures and specs.
- **Antigravity:** editor, JetBrains, icon, CI pin gate and site registration for all three; Java depth: bodiless methods, accessors, `@Override` and contract index, Java fixtures and tests.
- **pi:** Bash fixtures and test expansion; hostile review of every stage.

## Checklist

- [x] Measure the three grammars against modern samples
- [x] Hostile review of this plan and implementation (`zai/glm-5.4`, logged in `~/Documents/Code/PiNotes/2026-12-31-deslop-java-cpp-bash-review.md`; CRITICAL live `.h` routing + MEDIUM M1/M2/M5/M6 fixed and pinned)
- [x] Registration scaffold: pins, specs, registry, dispatch arms, editor registration, CI pin gate
- [x] Shared C family and C++ contract with fixtures
- [x] `.h` routing with fixtures for a C header, a C++ header, a tie, and live incremental edits
- [x] Named operator leaves and the Bash operator rows
- [x] Bash contract with fixtures
- [x] Java contract with fixtures: bodiless methods, accessors, `@Override`
- [x] Docs: languages.md, pipeline.md, for-ai.md, repo-index.md, site language pages, icons
- [x] One judged corpus repository per language ([CORPUS-REPORT]) — two each: `gson` & `jsoup` (Java, 100%), `spdlog` (100%) & `yaml-cpp` (95.9%, 0 FPs) (C++), `acme.sh` (100%) & `bash-it` (98.9%, 0 FPs) (Bash)
- [x] `make ci` green — its CI equivalent passed 45/45 on PR #746 (`c5e91038`); released as v0.55.0 (`43745ff4`). Open follow-ups: #740, #741, #742, #743, #744, #745, #748
