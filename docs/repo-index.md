# Repo index

Reference material for agents. Read it when you need to locate something — it is not required reading.

## Paths

| Path | Role |
|---|---|
| `crates/deslop-core` | Analysis library. Everything non-trivial lives here. |
| `crates/deslop` | Thin CLI binary, <50 LOC of glue. Cold-cache path for CI gates and one-shot audits. |
| `crates/deslop-lsp` | Streams live clone warnings to any LSP-capable editor. |
| `crates/deslop-mcp` | Lets agents query the running analysis mid-generation, before a paste happens. |
| `clients/vscode` | VSIX; bundles the LSP + MCP binaries. |
| `crates/deslop-test-support` | Shared test harness: process reap, fixtures, and the pinned-corpus accuracy gates. |
| `site/` | Eleventy static site. Zero duplicate CSS, hard budget 2.5k LOC. |
| `tests/examples/` | Hand-written fixtures, one folder per clone bucket. Deliberately duplicated — never deduplicate them. |
| `corpus/` | Pinned real-world repos (sha + runtime ceilings) the accuracy gate scans. |
| `scripts/` | Measurement, release, issue-atlas, and typediagram generation. |
| `docs/reports/` | Measurement reports, each emitted by the script that took the measurement. |
| `docs/book/` | *The Deslop Book* manuscript. |
| `docs/specs/SPEC.md` | Full research + design spec. |
| `docs/plans/` | Remaining work in five grouped files: [accuracy](plans/accuracy.md) (rename recall, embedding pairs, tuning levers), [corpus](plans/corpus.md) (gate and clone register), [performance](plans/performance.md) (Flutter, lspkit), [clients](plans/clients.md) (VSIX, JetBrains, LSP wire, MCP) and [features](plans/features.md) (literals, AI extract, languages, TUI). Finished work leaves the plans; it lives in specs and tests. |
| `docs/snippets/agents-md-recipe.md` | Paste-ready Rule-zero recipe for other repos. |
| `.agents/rules/` | Tight rules per area, loaded by path. `.claude/rules` is a git symlink to it. |
| `.agents/skills/` | `.claude/skills` is a git symlink to it. Agent workflows: ci-prep, clone-register-prepare, code-dedup, fix-bug, judge-clone-pairs, log-issue, spec-check, submit-pr, triage, upgrade-packages, website-audit. |
| `.github/coverage-thresholds.json` | Single source of truth for coverage. |
| `Cargo.toml` | Workspace + strict lints. |
| `.github/workflows/ci.yml` · `.devcontainer/` | CI and the dev container that mirrors it. Both install tools with `scripts/ci/install-tools.sh`; `make ci-linux` runs `ci.yml`'s Linux jobs in the container. |

## Pipeline stages

- **`LanguageParser`** is the single extension point. New language = implement the trait + pin the grammar in `Cargo.toml`, CI, and Dockerfile.
- **Normalization** strips identifiers, literals, and trivia so renamed-clone (Type-2) detection works. Per-language rules, identical output format across languages.
- **Fingerprinting** operates on AST subtrees, not lines. Minimum node count is configurable.
- **Ranking** weights clone size × clone count × spanned LOC, worst offenders first.

Languages: C, C++, C#, Rust, Python, Dart, JavaScript, TypeScript/TSX, PHP, F#, Go, Java, Bash, and all three Osprey flavors (`.osp`, native `.ospml`, and explicitly selected `.py`). Ordinary `.py` remains Python. All three Osprey identities, C, C++, Java and Bash have CLI and real LSP/MCP language-label coverage. See [language contracts](specs/languages.md), the [user guide](../site/src/docs/osprey.md) and [launch article](../site/src/blog/osprey-first-class.md) for selection rules and delivery constraints. Detection and ranking ship today; dedup actions are roadmap.

## Migration to `lspkit`

The LSP+MCP scaffolding here is the "one engine, two surfaces" pattern being distilled into the sibling `lspkit-*` workspace. Analysis code — parsing, fingerprinting, clustering, ranking, embeddings — is accuracy-critical and stays here; only protocol shells move. Prefer `lspkit-*` for new infrastructure; when patching existing scaffolding, flag `lspkit` overlap in the PR and reference the upstream crate.

| Current path | Toolkit crate |
|---|---|
| `live/api.rs` `LiveApi` | `lspkit::EngineApi` — the headline contract |
| `live/session.rs` `AnalysisSession` + `LiveService` | `lspkit-live::Session` + consumer `Analyzer` |
| `live/watcher.rs` | `lspkit-live::watcher::FileWatcher` |
| `live/scheduler.rs` | `lspkit-live::scheduler::spawn` |
| `deslop-lsp/src/server.rs` + `server/` + `client.rs` | **Done:** `lspkit-server` framing, `Dispatcher` and cancellation ([LSP-TRANSPORT-DISPATCH]) |
| `deslop-mcp/src/server.rs` + `protocol.rs` | `lspkit-mcp` (rmcp behind a newtype wall) |
| `deslop-mcp/src/tools/mod.rs` | `lspkit-mcp::tools::ToolRegistry` |
| `config.rs` `.deslop.toml` loader | `lspkit-config::load_from_ancestor` |
| `deslop-lsp/src/observability.rs` | `lspkit::tracing_setup::TracingBuilder` |

`state.rs` `FileRegistry` and the `LiveBackend` query path stay engine-internal. Nothing here is being removed — this repo stays canonical until the toolkit matures.
