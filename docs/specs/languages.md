# Language contracts

The parser interface is [PIPELINE-LANG-TRAIT]; shared normalization follows [PIPELINE-NORMALIZE-AST]. These contracts preserve the shipped language behavior formerly documented in the language roadmap. Grammar versions remain defined in `Cargo.toml`.

## [LANG-CAND-OSPREY] Osprey

Files ending in `.osp` use Osprey's native default-flavor tree-sitter grammar. Identifier leaves collapse to `__ident__`; numbers, booleans, strings, string contents and escape sequences collapse to `__literal__`. So does the text of an ML discipline line (`theorem …`, `uses lean`), which the grammar keeps as one opaque run: two theorems are compared by what they state, not by both being theorems (pinned by `different_theorems_are_not_copies`). Line, documentation and inner documentation comments disappear. Qualified names, type wrappers, effects, handlers, patterns and expression structure remain. String interpolation retains its expression descendants and operator fields; it must never become an opaque literal. Imports are scaffolding rather than copied implementation.

All three source flavors have separate registered parser identities: `osprey`, `osprey-ml` and `osprey-python`. Native ML `.ospml` uses its own grammar, verified against the upstream source corpus and structural checks before registration. ML block comments are trivia; layout, interpolation and flat-versus-curried syntax remain structural. A parse containing error or missing nodes must return an error before ML normalization.

**[LANG-CAND-OSPREY-RECOVERY]** An unfinished declaration never hides intact neighbours: `osprey.rs::intact_root` keeps only the top-level declarations tree-sitter parsed without error, so clones in intact functions are still reported; matches are never invented inside erroneous syntax, and a file with no intact declaration falls under [LANG-CAND-OSPREY-UNPARSED] (pinned by `cli::detection::osprey_recovery`).

**[LANG-CAND-OSPREY-UNPARSED]** A file that cannot be analysed, because its parse has errors or it nests too deeply, is skipped and the scan carries on. One broken file, including one half-typed in the editor, never stops a CLI run or the live server. Nothing is hidden: the report lists every skipped file and why in `files_skipped`, the CLI and the text and HTML reports print them, the VS Code Session panel counts them, and they are left out of `files_analysed` and the duplication percentage. A skipped file returns to the analysis as soon as it parses (pinned by `malformed_osprey_ml_is_skipped_visibly_and_the_scan_continues`).

Ordinary `.py` files remain Python unless a leading parsed comment `# osprey: flavor=python`, an explicit `[project].python_sources` path or a Python `[project].entry` opts them into Osprey. These paths are literal file paths relative to `osprey.toml`, not glob patterns. Project `flavor` accepts the compiler's five names, `default`, `ml`, `python`, `typescript` and `dart`, and overrides syntax for claimed sources. Without that override, a contradictory or unknown flavor marker in an `.osp` or `.ospml` file is an explicit error, and any marker other than `flavor=python` in an unclaimed `.py` file is an ordinary comment, so the file stays Python (pinned by `foreign_markers_leave_ordinary_python_analysable`). An `osprey.toml` that cannot be read or parsed is an explicit error for the `.osp` and `.ospml` files under its directory, and only for them: the scan of anything else continues (pinned by `broken_project_manifests_leave_ordinary_python_analysable` and `broken_nested_manifests_leave_sources_outside_them_analysable`). An unknown project `flavor` is an error for the sources that project claims. An `osprey.toml` under a path the exclusion config excludes is outside the analysed workspace: it can neither fail the scan nor select a flavor (pinned by `excluded_project_manifests_never_block_or_steer_the_scan`).

Project source roots default to `src` when that directory exists, otherwise the manifest directory; explicit `source_roots` replaces that default. Nested projects take precedence. Saved manifest changes must flow through watcher, scheduler, session, broadcast and UI. Report occurrences and file metrics retain the selected parser identity under [REPORT-CONTEXT-CLUSTER]. Cross-flavor clone equivalence is not established by sharing a display name or normalization helper.

Implemented by `crates/deslop-core/src/lang/osprey.rs` and `osprey_selection.rs`; exercised through the CLI in `crates/deslop/tests/cli/detection/osprey.rs` and `osprey_flavors.rs`, with real LSP/MCP coverage in `crates/deslop-mcp/tests/languages/labels.rs`. Osprey receives the official Osprey icon and prominent registry placement under [VSIX-LANGUAGE-ICONS]; language identity never alters clone scores or ranking. Osprey's Python parser does not inherit Python refactoring actions.

## [LANG-CAND-C] C

Files ending in `.c` use the C grammar; `.h` is shared with C++ and routed per file ([LANG-CAND-CPP-HEADER]). Identifier leaves — `identifier`, `field_identifier`, `type_identifier`, `statement_identifier`, `primitive_type` and `sized_type_specifier` — collapse to `__ident__`, so renaming a function, a struct member, a typedef, a `goto` label or swapping `int` for `long` never hides a clone. A `sized_type_specifier` is one leaf whatever the grammar nests in it: `unsigned long`, `long int` and `short` each name one type, exactly as `int` does (gh #734, pinned by `a_copy_with_wider_types_is_a_renamed_copy` for C and C++). `number_literal`, `character`, `string_content`, `escape_sequence`, `system_lib_string`, `true`, `false` and `null` collapse to `__literal__`; the `string_literal`, `char_literal` and `concatenated_string` wrappers stay structural, so adjacent-string concatenation keeps a shape distinct from one literal. Comments disappear. Pointer, array and function declarators, casts, `sizeof`, compound literals, initializer lists, designators, storage classes, type qualifiers and every statement form remain structural.

**[LANG-CAND-C-PREPROC]** The grammar never parses what a macro expands to: `#define` bodies are opaque `preproc_arg` leaves, so two unrelated macros would otherwise fingerprint identically. `preproc_include`, `preproc_def` and `preproc_function_def` are therefore import-style scaffolding ([PIPELINE-BOILERPLATE-FILTER]): they are never clone evidence and never appear in a cluster on their own. Conditional blocks (`preproc_if`, `preproc_ifdef`, `preproc_elif`, `preproc_else`) contain real code and stay structural. Duplicated macro bodies are a known, documented false negative, not a tolerated false positive. A header's include guard wraps the whole file in one `preproc_ifdef`; the guard is never evidence on its own because its `#define` is scaffolding and the declarations inside it are compared on their own shape.

**[LANG-CAND-C-PROTOTYPE]** A function prototype — a `declaration` whose declarator is a `function_declarator`, possibly behind a `pointer_declarator` — is scaffolding ([PIPELINE-BOILERPLATE-FILTER]). After normalisation every one-argument prototype has the same shape, so a header listing `sqrt`, `exp` and `log` would otherwise cluster with any header listing three unrelated functions; Osprey's `klee/include/math.h` showed exactly that. The prototype promises a body that lives elsewhere, and the body is the evidence, so prototypes never appear in a cluster and a header made only of an include guard and prototypes reports nothing. A parenthesised declarator — `int (*on_open)(const char *, int);` — declares a variable holding a function pointer, not a prototype: a copied table of hook variables is reported like any other copied code (pinned by `copied_c_function_pointer_tables_are_reported_but_prototypes_are_not`).

Function bodies are the function-scope unit for the signature-only filters: `function_definition` exposes a `body` field ([CLONE-NOISE-SIGNATURE-ONLY]).

Implemented by `crates/deslop-core/src/lang/c.rs`; exercised through the CLI in `crates/deslop/tests/cli/detection/c.rs` with the `c-small`, `c-type3`, `c-dissimilar-functions`, `c-prologue-false-positive` and `c-headers` fixtures, and the C AST golden in `crates/deslop/tests/cli/debug_ast.rs`. VS Code activation, editor synchronization and JetBrains file matching register `c` and `h`.

## [LANG-CAND-CPP] C++

Files ending in `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.ipp`, `.tpp`, `.ixx` and `.cppm` use the C++ grammar. C++ is C plus more: both languages are built from **one** set of comment, identifier and literal tables in `crates/deslop-core/src/lang/c.rs`, so a rule fixed for one is fixed for the other. On top of C's leaves, `namespace_identifier`, `operator_name` and `auto` collapse to `__ident__`, and `raw_string_content`, `raw_string_delimiter` and `literal_suffix` collapse to `__literal__`: renaming a namespace or editing a raw string never hides a clone, and `operator==` against `operator<` is a difference of names, measured as content. A lambda's default capture is behaviour and keeps its spelling: `[=]` and `[&]` are different code ([PIPELINE-NORMALIZE-AST-OPERATOR]). A named capture by reference against by value (`[&total]`, `[total]`) is not yet told apart, and `long` or `unsigned` against `int` changes the tree's shape (gh #734). Templates, lambdas, qualified names and class structure stay structural.

The grammar is pinned to an exact upstream git revision rather than a crates.io release, because the newest published crate cannot parse `export module`, `if consteval` or explicit object parameters; a file that fails to parse yields no trustworthy fingerprints.

`#include`, `#define`, `using` declarations, namespace aliases and module `import` are import-style scaffolding ([PIPELINE-BOILERPLATE-FILTER]).

**[LANG-CAND-CPP-PROTOTYPE]** A member function declared without a body inside a class is a prototype exactly like [LANG-CAND-C-PROTOTYPE], including behind a pointer or a reference return type: two unrelated classes that list the same number of methods are not clones. A member with `= default`, `= delete` or `= 0` in place of a body is the same promise, and a class holding nothing but such members behind access labels is an interface and is scaffolding as a whole; one data member or one written body keeps the class as evidence. Only a declaration outside every function body can be a prototype: `LockGuard guard(mutex);` inside a body is spelled the same way but builds an object, so it normalises to `object_declaration` and stays evidence. `function_definition` and `lambda_expression` are the function-scope units for the signature-only filters ([CLONE-NOISE-SIGNATURE-ONLY]).

Implemented by `CPP_SPEC` in `crates/deslop-core/src/lang/c.rs`; exercised through the CLI in `crates/deslop/tests/cli/detection/cpp.rs` and `permutations/cpp.rs` beside it (every claimed extension, layout, rename and operator edit) and the C++ AST golden in `crates/deslop/tests/cli/debug_ast.rs`, and real LSP/MCP coverage in `crates/deslop-mcp/tests/languages/labels.rs`.

### [LANG-CAND-CPP-MISREAD] A C++ file with macros may be misread, and the report says so

The C++ grammar never expands a macro. `class LIB_API Widget : public Base {` leaves broken nodes in the tree, and `struct LIB_API Widget {` reads as a function with no parameter list. Either way a copy can look different from its original and go unreported (gh #740). Deslop still analyses the file and reports what it finds, and it warns the reader. `files_misread` lists every analysed C++ file whose tree holds a broken or missing node, or a function definition that declares a bare name, in path order. The warning and the files appear in the terminal summary and in the text and HTML reports, the VS Code Session panel counts them, and MCP pages carry the list. A file with an ordinary syntax error is listed too, because the tree cannot tell the two apart. The check reads the syntax tree and never the text. Pinned by `cpp_files_with_macros_are_named_in_every_report`.

### [LANG-CAND-CPP-HEADER] `.h` belongs to whichever grammar parses it better

A `.h` file may be C or C++ and nothing in its name says which. Each `.h` is parsed with the C grammar first. If that parse is clean the file is C. Otherwise it is parsed as C++ and becomes C++ only when the C++ parse has **strictly fewer** error and missing nodes; a tie stays C. The decision is per file, depends on nothing but the file's own bytes, and is the same in a full run, a live pass and `--debug-ast`. Pinned by the `cpp-header-routing` fixture (a class header routed to C++, a plain C header that stays C, and a header both grammars misread equally, which stays C) and the unchanged `c-headers` fixture.

## [LANG-CAND-BASH] Bash and POSIX shell

Files ending in `.sh` and `.bash` use the Bash grammar. zsh is not claimed: the grammar does not parse zsh-only syntax. Variable names (`variable_name`, `special_variable_name`) and heredoc delimiters collapse to `__ident__`. Shell has no syntactic difference between a command name, a flag and a path, since each is a `word`, so words collapse to `__literal__` together with numbers, raw and ANSI-C strings, string content, heredoc bodies (quoted or not), regexes, extglob patterns and file descriptors. Two scripts that run the same pipeline shape with different commands therefore share structure and are separated by content, the same way literal edits separate any other language: `rm -rf "$dir"` and `cp -r "$dir"` are at most a near copy, never an identical one. An empty heredoc body is a zero-width node and is dropped ([PIPELINE-NORMALIZE-AST]).

**[LANG-CAND-BASH-OPERATORS]** Shell keeps behaviour in tokens the grammar leaves unnamed or names as leaves, and all of them survive as operator leaves ([PIPELINE-NORMALIZE-AST-OPERATOR]): `&&` and `||` in a list, `|` and `|&` in a pipeline, the redirection operators (`>`, `>>`, `<`, `2>&1` forms, heredoc `<<` and `<<-`), `until` against `while`, `=` against `+=` in an assignment, the declaration command (`local`, `export`, `readonly`, `declare`), every test operator (`-f`, `-d`, `-eq`, `-nt`, …), the bracket that opens a test (`[` compares literally, `[[` matches patterns), the direction of a process substitution (`<(` reads, `>(` writes), and a `case` arm that falls through (`;&`, `;;&`) against one that ends (`;;`). `[ -f "$path" ]` and `[ -d "$path" ]` are different checks and never report as identical. The `;` and `in` of a `for` loop are framing and stay out, so a loop written on one line and the same loop written on three normalise identically.

`function_definition` is the function-scope unit for the signature-only filters ([CLONE-NOISE-SIGNATURE-ONLY]). Implemented by `crates/deslop-core/src/lang/bash.rs`; exercised through the CLI in `crates/deslop/tests/cli/detection/bash.rs` and `permutations/bash.rs` beside it (every claimed extension, layout, rename and operator edit) and the Bash AST golden in `crates/deslop/tests/cli/debug_ast.rs`, and real LSP/MCP coverage in `crates/deslop-mcp/tests/languages/labels.rs`.

## [LANG-CAND-CSHARP] C#

**[LANG-CAND-CSHARP-RAW-STRING]** A C# raw string literal (`"""…"""`) collapses to `__literal__` like every other C# string form. It was left as a structural kind, so its text never reached the content frontier: two different multi-line SQL queries assigned to `CommandText` measured as identical content and reported as Nearly identical, charging every line of both queries as duplicated (DataProvider, gh #581). Implemented by `crates/deslop-core/src/lang/csharp.rs`; pinned by `crates/deslop/tests/literal_carried_endpoints.rs`.

## [LANG-CAND-DART] Dart

Files ending in `.dart` use the Dart grammar. Identifier leaves collapse to `__ident__`; numeric, boolean, null, symbol, and string literals collapse to `__literal__`; comments disappear. Type wrappers, interpolation expressions, records, and patterns retain their structure. Renamed declaration signatures are scaffolding, not proof of copied bodies.

Implemented by `crates/deslop-core/src/lang/dart.rs`; exercised by `crates/deslop/tests/dart_signatures.rs`, `embedding_role_mismatch.rs`, and the Dart golden in `cli/debug_ast.rs`.

## [LANG-CAND-GO] Go

Files ending in `.go` use the Go grammar. Identifier leaves, including package, type, field, blank, and label identifiers, collapse to `__ident__`. Constants and string contents collapse to `__literal__`; comments disappear. Composite literals and function literals retain their structure. The mandatory package clause is excluded from whole-file clone views under [PIPELINE-FINGERPRINT-MERKLE-ROOT].

Implemented by `crates/deslop-core/src/lang/go.rs`; exercised by the Go CLI detection and AST-golden cases in `crates/deslop/tests/cli/`, including closure-body and package-clause coverage.

## [LANG-CAND-JAVASCRIPT] JavaScript and JSX

`.js`, `.mjs`, `.cjs`, and `.jsx` files use the JavaScript grammar. JavaScript shares its normalization table with TypeScript: identifier leaves collapse, literals and textual JSX content collapse, and comments and hashbangs disappear. Qualified names and template substitutions retain their structure. JSX uses the JavaScript grammar rather than the TypeScript grammar.

Implemented by `lang/javascript.rs` and `lang/ecmascript.rs` in `deslop-core`; exercised by `js_language_features.rs`, `js_ts_extensions.rs`, `jsx_tsx_components.rs`, and the JavaScript/JSX AST goldens in `deslop`'s CLI suite.

## [LANG-CAND-TYPESCRIPT] TypeScript and TSX

`.ts` files use the TypeScript grammar; `.tsx` files use its TSX entry point. Both share the JavaScript normalization table. Identifier and literal spelling is erased while type annotations, qualified names, JSX structure, and interpolated expressions remain structural.

Implemented by `lang/typescript.rs` and `lang/ecmascript.rs` in `deslop-core`; exercised by `typescript_features.rs`, `jsx_tsx_components.rs`, `js_ts_signatures.rs`, and the TypeScript/TSX AST goldens in `deslop`'s CLI suite.

## [LANG-CAND-RUST] Rust

**[LANG-CAND-RUST-STRING-PARTS]** A Rust string collapses to `__literal__`; its `string_content` and `escape_sequence` parts stay structural kinds beneath it. Collapsing the parts too raised token overlap on every string-bearing pair and dropped two judged Serde token-run clones (gh #640), so the parts are left alone and unrelated escape-heavy strings are refused by [FUSED-CONTENT-GATE-LITERAL-BOUND] instead (Osprey, gh #626). Implemented by `crates/deslop-core/src/lang/rust_lang.rs`; pinned by `crates/deslop/tests/rust_escaped_string_literals.rs`, which holds the Serde token runs at their exact members and ranks.

## [LANG-CAND-JAVA] Java

Files ending in `.java` use the Java grammar. Identifier leaves — `identifier`, `type_identifier`, `integral_type`, `floating_point_type` and `boolean_type` — collapse to `__ident__`, so renaming variables, classes, methods or swapping primitive widths (`int` for `long`) never hides a clone; `void_type`, `scoped_identifier` and `scoped_type_identifier` remain structural. Numeric (decimal, hex, octal, binary integer and decimal/hex floating-point), character, boolean (`true`, `false`), `null_literal`, and string literals (`string_literal`, `string_fragment`, `multiline_string_fragment`, `escape_sequence`) collapse to `__literal__`; `string_interpolation` inside Java 21 templates retains its expression descendants. Line and block comments (including Javadoc) disappear.

`package_declaration` and `import_declaration` are boilerplate carriers ([PIPELINE-BOILERPLATE-FILTER]), and `package_declaration` is a mandated prologue ([PIPELINE-FINGERPRINT-MERKLE-ROOT]) so whole-file views never claim the package header. Bodiless interface and abstract `method_declaration` nodes (and interfaces whose bodies hold only bodiless signatures) are treated as prototype scaffolding like [LANG-CAND-C-PROTOTYPE], while interfaces carrying `default` or `static` bodies stay visible. Value-class field/constructor/getter/setter scaffolding shares [CLONE-NOISE-PHP-ACCESSORS] in `cluster_filters/accessors.rs`; a setter stores with a plain `=`, so a compound assignment such as `this.total += amount` is logic and stays visible. `update_expression` (`++`/`--`) is unfielded in `tree-sitter-java` and is keyed in [PIPELINE-NORMALIZE-AST-OPERATOR] so increment and decrement keep distinct operator leaves. `method_declaration`, `constructor_declaration` and `compact_constructor_declaration` supply the function-scope units for [CLONE-NOISE-SIGNATURE-ONLY] (with bodyless interface/abstract `method_declaration` treated as a required signature), and `@Override` inside `modifiers` supplies the compiler-enforced override proof for [CLONE-NOISE-POLYMORPHIC-CONTRACT]. Known grammar gap: `tree-sitter-java 0.23.5` parses Java 25 `import module` as an error node.

Implemented by `crates/deslop-core/src/lang/java.rs`; exercised through the CLI in `crates/deslop/tests/cli/detection/java.rs` and `permutations/java.rs` beside it (every claimed extension, layout, rename and operator edit), the Java AST golden in `crates/deslop/tests/cli/debug_ast.rs`, `crates/deslop/tests/generated_banner/languages.rs`, and real LSP/MCP coverage in `crates/deslop-mcp/tests/languages/labels.rs`. VS Code activation, editor synchronization, Seti artwork and JetBrains file matching register `java`.

## [LANG-CAND-KOTLIN] Kotlin is not registered

Kotlin is not a supported parser in [PIPELINE-LANG-TRAIT]. A live `find_similar` request naming Kotlin must return `UnsupportedLanguage`, rather than an empty match list. `crates/deslop-core/tests/live.rs` pins that refusal; adding Kotlin requires a parser and the same fixture coverage as a shipped language.

## [PARSE-FSHARP-NORMALIZE] F# normalization

`.fs` and `.fsx` use the F# source grammar. Identifier and operator-identifier leaves collapse to `__ident__`; numeric, character, boolean, unit, and string literals collapse to `__literal__`. Line comments, block comments, and XML documentation disappear. Qualified names, interpolation expressions, active patterns, computation expressions, pipelines, units of measure, and quotations retain their structure.

Implemented by `crates/deslop-core/src/lang/fsharp.rs`; the F# AST golden in `crates/deslop/tests/cli/debug_ast.rs` pins normalized output.

## [PARSE-PHP-NORMALIZE] PHP normalization

`.php` files use the PHP grammar. Name leaves collapse to `__ident__`, including the name inside a variable. Numeric, boolean, null, and string-family nodes collapse to `__literal__`; their children still undergo normalization. Comments and documentation comments disappear; remaining named nodes retain their structure.

Implemented by `crates/deslop-core/src/lang/php.rs`; the PHP AST golden in `crates/deslop/tests/cli/debug_ast.rs` pins normalized output.
