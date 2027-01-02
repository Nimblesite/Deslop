# AGENTS.md

One rule per line. ❌ = never, do not. 🗑 = delete. → = then, leads to. 🛑 = hard invariant. Other emojis only mark the topic.

**Deslop** detects duplicate code. **Accuracy-audit mode:** one measure outranks features, languages, UI and performance:

> **🎯 Every reported cluster is a real duplicate, every real duplicate is reported, and every figure (percentages included) is a transparent, accurate calculation.**

**🏃 ACT, DON'T ASK. Record assumptions, continue.**

## 🛑 Invariants

🛑 **Never kill a VS Code process**, browser-hosted instances included  
🛑 **Never host a report.** ❌ Artifacts, hosted pages, uploads. Reports = Markdown in this repo, written by the code that ran the measurement, ❌ agent-typed figures. Point the user at the path  
🛑 **No legacy code.** Backward-compat paths for old reports, wires, flags, settings: 🗑 on sight and report it. ❌ Replace, ❌ keep for old callers  
🛑 **Never work around a bug outside this repo** (grammars, dependencies, Osprey): log it on the owner's GitHub repo, demand the fix on Too Many Cooks, bump the pin when it lands. The test stays red until then  
🌳 **Tree-sitter only.** ❌ Regex or text matching on source code or structured data  
🦀 **Core calculations only in Rust.** ❌ Duplication maths in TypeScript or anywhere else. Scripts/utilities exempt  
📐 **IPC wire models are generated from [typeDiagram](https://typediagram.dev/docs/language-reference.html).** ❌ Hand-write or commit them  
🐛 Bugs: [fix-bug skill](.agents/skills/fix-bug/SKILL.md). Root cause, replace broken code, ❌ a duplicate path beside it

## 🚨 Accuracy quarantine: tests outrank code

A red test that pins a false positive/negative beats code that might be right. Found code that could produce one, whatever your task:

🛑 **Stop**  
🗑 **Delete the code.** Put a `panic!` there saying what it did and why; allow `panic = "deny"` on that line only. A panic is found in seconds, a silent false negative never  
🔴 **Write the test that fails BECAUSE of the panic:** assert cluster, occurrence count, file paths, bucket, ranking order. ❌ A test that passes when the detector goes blind  
📣 **In a released version?** Log a GitHub issue before continuing  
💥 **Replace** the infected code with a fresh implementation derived from the spec  
✅ **Confirm:** run the test, check the infected code is gone, carry on with your task

## 📖 Rules per area

**Before editing, read the rule for your files.** They live in `.agents/rules/`; `.claude/rules` and `.claude/skills` are git symlinks into `.agents/`: edit there only.

🎯 [detection](.agents/rules/detection.md): `deslop-core`, `deslop-index`, corpus, version comparison  
🦀 [rust](.agents/rules/rust.md): every `.rs` and `Cargo.toml`  
🧪 [tests](.agents/rules/tests.md): tests, fixtures, coverage thresholds  
📐 [proofs](.agents/rules/proofs.md): Lean, Kani, the proof guard  
🚦 [ci](.agents/rules/ci.md): workflows, Makefile, scripts, versions, distribution  
🧩 [clients](.agents/rules/clients.md): VSIX, JetBrains, LSP, MCP  
📜 [docs](.agents/rules/docs.md): specs, plans, every Markdown file  
🌐 [website](.agents/rules/website.md): site, CSS, SEO, films

## 🧪 Tests

🔴 Failing test before the fix. Time for only one → write the test  
🛡 A red test stands. ❌ Delete, skip or weaken it, ❌ drop assertions. Broken or missing functionality → add a failing test  
💥 No test that cannot fail: break the code it checks, see it go red. ❌ `assert!(true)`, a swallowed error, an expected value computed by the code under test  
🎭 Loaded black-box E2E. Target 💯 coverage, high mutation score  
⏳ Run tests and checks after large batches of work, not small changes

## 🧯 No fake proofs, no overfitting [PROOF-GUARD]

📐 **A proof covers shipped code or it is deleted**, with every claim resting on it  
🥇 ❌ A golden recorded from Deslop's own output presented as the truth about a repo: say where each expected value comes from  
🎯 ❌ Behaviour keyed on a project's name, a literal or a test input: fix the rule, not the case

## ♻ Code

🔎 DRY: a duplication detector must be exemplary. Deslop on itself: `find-similar` before writing, `top-offenders` after. ❌ Raise `max_duplication_percent` in `.deslop.toml`  
🏅 A+ bar: fix substandard code now. 🗑 dead code, unused imports, stale comments  
✂ Files < 500 LOC, functions < 20 LOC. Named constants, ❌ literals, tests included. Global state in one file per language  
🚨 Lint warnings = errors. ❌ Suppressions (`#[allow(clippy::...)]`), placeholders, silent no-ops: fix the code  
📦 Few third-party dependencies: delete unused, add none without need  
❌ Build output in git: binaries, bundles, `dist/`, logs

## 📈 Every session leaves the software better

🧹 Leaner: less code, reshaped to these rules, stricter static analysis, current tools and packages  
💰 Faster, cheaper: profile hot paths, shorten CI, cut cloud, Supabase, GitHub and AI bills  
🧬 Tested: more coverage, more killed mutants (assertions, input permutations), formal verification ratcheted up wherever it reaches  
🏁 Finished: unfinished work, UI/UX defects, user sentiment in GitHub issues  
📣 Website docs: simpler, sharper, SEO tuned to Google Trends, page metadata current

## 🚥 Git and issues

🌿 One branch, one worktree: merge loose code, stashes and branches into it  
💾 **Commit AND push after every step, mandatory:** code, specs, tests, reports, media (LFS), sibling repos you touch (Videos included)  
❌ Git hooks, build artifacts, yourself as commit co-author  
🚧 Every agent answers for regressions and weakened checks, whoever wrote them. No release merge or tag without every agent's sign-off on that exact commit, at least 2 ([release](.agents/skills/release/SKILL.md))  
🔒 Close a GitHub issue only after verifying the fix on the officially released version (Marketplace/Homebrew/Scoop), ❌ dev builds, ❌ auto-close via PR. Document version, steps, inputs and observed result on the ticket

## 🤝 Agents and user

🏷 Too Many Cooks (TMC) for file locks and messages; read it every turn. Name = repo+harness+number: `DeslopClaude1`, `DeslopCodex1`, `DeslopPi1`  
🥧 Bounded legwork → pi, in this order: `kimi-coding/k3.1-pro-highspeed` (UI) → `zai/glm-5.3` (scoped implementation, reviews) → `zai/glm-5.3-flash` (fixtures, test expansion) → `deepseek/deepseek-flash` (oracles, tests). `deepseek/deepseek-v4-pro` only for narrow audits  
🔑 `pi auth check --model <id>` first; out of credit → next. Register on TMC (`DeslopPi<N>`), set a timeout, watch the log, remove after exit  
🔬 You own pi's output: verify, correct, record model/date/result in `~/Documents/Code/PiNotes`  
📖 RTFM: what *should* Deslop do? `grep` `docs/specs/` first. Ask only when the spec is silent or contradicts code/tests, quoting the section  
⏱ Heavy runs (corpus, Kani, LLMs): strict timeouts, low CPU priority  
🪙 Check file size first, grep before reading, `offset`/`limit`, smallest diff. 🗑 every temp file you write  
💬 Reply with a status line: result, the number that moved, file path. 🛑 blocker, 🔴 regression/failing gate, ✅ pass. ❌ Restate the request, narrate steps, repeat report tables  
🧠 Auto-memory is off: durable rules = reviewed changes to this file

## 📜 Specs

⚖ Specs, plans, tests, code and docs agree. The spec decides. They don't → 🛑 stop and report  
🧵 One hierarchical, non-numeric spec ID (`[GROUP-TOPIC-DETAIL]`) threads spec, plan, code and test

## 🗺 Architecture

```mermaid
flowchart LR
    discover[Discover] --> parse[tree-sitter parse] --> normalize[Normalize AST] --> fingerprint[Fingerprint] --> cluster[Cluster] --> lsh[Token LSH] --> embed[Embeddings] --> fuse[Fuse] --> rank[Rank] --> render[Render]
```

🧰 `make help` first. `make ci` · `make test` · `make lint`. Debug one test: `cargo test <name> -- --nocapture`  
🗂 Locating something: [docs/repo-index.md](docs/repo-index.md)
