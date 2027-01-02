# AGENTS.md

**Deslop** detects duplicate code. One measure outranks features, languages, UI and performance:

> **Every reported cluster is a real duplicate, every real duplicate is reported, and every figure is a transparent, accurate calculation.**

Act, don't ask. Record assumptions and continue. ❌ = never.

## 🛑 Invariants

💻 **Never kill a VS Code process**, browser-hosted ones included  
📄 **Never host a report.** Reports are Markdown in this repo, written by the code that measured, never typed by an agent  
🗑 **No legacy code.** Delete backward-compat paths on sight, replace them with nothing, report it  
🔗 **Never work around an outside bug** (grammars, dependencies, Osprey). Log it with the owner, demand the fix on Too Many Cooks, bump the pin. The test stays red until then  
🌳 **Tree-sitter only**, no regex or text matching on source code or structured data  
🦀 **Core calculations only in Rust.** Scripts exempt  
📐 **Wire models are generated from [typeDiagram](https://typediagram.dev/docs/language-reference.html)**, never hand-written or committed

## Accuracy quarantine

A red test that pins a false positive/negative beats code that might be right. Found code that could produce one, whatever your task? Stop, then:

🗑 **Delete the code.** Leave a `panic!` saying what it did and why; allow `panic = "deny"` on that line only  
🧪 **Write a test that fails because of the panic:** assert cluster, occurrence count, file paths, bucket, ranking order  
📣 **Log a GitHub issue first** if the bug is in a released version  
💥 **Replace it** with a fresh implementation derived from the spec  
✅ **Run the test**, confirm the infected code is gone, carry on

## Rules per area

Read the rule for your files before editing. `.claude/rules` and `.claude/skills` are git symlinks into `.agents/`: edit there only.

🎯 [detection](.agents/rules/detection.md): core, index, corpus, version comparison  
🦀 [rust](.agents/rules/rust.md)  
🧪 [tests](.agents/rules/tests.md): fixtures, coverage thresholds  
📐 [proofs](.agents/rules/proofs.md): Lean, Kani, proof guard  
🚦 [ci](.agents/rules/ci.md): workflows, Makefile, scripts, distribution  
🧩 [clients](.agents/rules/clients.md): VSIX, JetBrains, LSP, MCP  
📜 [docs](.agents/rules/docs.md): specs, plans, Markdown  
🌐 [website](.agents/rules/website.md): site, CSS, SEO, films

## Tests and proofs [PROOF-GUARD]

🧪 Failing test before the fix ([fix-bug](.agents/skills/fix-bug/SKILL.md)). Time for only one → write the test  
🛡 Never delete, skip or weaken a red test. Something missing or broken → add a failing one  
💥 No test that cannot fail: break the code and see it go red  
📐 A proof covers shipped code or it is deleted, with every claim resting on it  
🥇 Say where each expected value comes from. Deslop's own output is not the truth about a repo  
🎯 No behaviour keyed on a name, literal or test input: fix the rule, not the case  
⏳ Run checks after large batches of work, not small changes

## Code

♻ Run Deslop on itself: `find-similar` before writing, `top-offenders` after. Never raise `max_duplication_percent`  
🧹 Fix substandard code now. Delete dead code, unused imports, stale comments  
✂ Files < 500 LOC, functions < 20 LOC. Named constants, tests included. Global state in one file per language  
🚨 Lint warnings are errors. No suppressions, placeholders or silent no-ops  
📦 Few third-party dependencies

## Leave it better every session

🧬 Less code, stricter analysis, current packages, more coverage and killed mutants, formal verification ratcheted up wherever it reaches  
💰 Faster hot paths, shorter CI, smaller cloud, Supabase, GitHub and AI bills  
🏁 Finish unfinished work, fix UI/UX defects, answer user sentiment in GitHub issues, sharpen website docs

## Git and releases

🌿 One branch, one worktree: merge loose code, stashes and branches into it  
💾 **Commit and push after every step**, sibling repos included  
❌ Git hooks, build output in git, yourself as co-author  
🚧 No release merge or tag without every agent's sign-off on that exact commit, at least 2 ([release](.agents/skills/release/SKILL.md)). Every agent answers for regressions, whoever wrote them  
🔒 Close an issue only after testing the official release, never a dev build or via PR. Put version, steps, inputs and result on the ticket

## Agents and user

🏷 Too Many Cooks for locks and messages; read it every turn. Name = repo+harness+number: `DeslopClaude1`, `DeslopPi1`  
🥧 Bounded legwork → pi, first available: `kimi-coding/k3.1-pro-highspeed` (UI), `zai/glm-5.3` (implementation, reviews), `zai/glm-5.3-flash` (fixtures, tests), `deepseek/deepseek-flash` (oracles, tests). `deepseek/deepseek-v4-pro` only for narrow audits  
🔬 Run `pi auth check --model <id>` first. Register each pi, set a timeout, watch its log, remove it after. You own its output: verify it, record model/date/result in `~/Documents/Code/PiNotes`  
📖 What should Deslop do? `grep` `docs/specs/`. Ask only if the spec is silent or contradicts code/tests, quoting it  
🪙 Check file size, grep before reading, smallest diff. Heavy runs: strict timeout, low priority. Delete your temp files  
💬 Reply with a status line: result, the number that moved, file path. 🛑 blocker, 🔴 failing, ✅ pass  
🧠 No auto-memory: durable rules are reviewed changes to this file

## Specs and layout

⚖ Specs, plans, tests, code and docs agree, and the spec decides. They don't → stop and report  
🧵 One spec ID (`[GROUP-TOPIC-DETAIL]`, no numbers) threads spec, plan, code and test  
🧰 `make help` first. `make ci` · `make test` · `make lint` · `cargo test <name> -- --nocapture`  
🗂 Finding things: [docs/repo-index.md](docs/repo-index.md)

```mermaid
flowchart LR
    discover[Discover] --> parse[tree-sitter parse] --> normalize[Normalize AST] --> fingerprint[Fingerprint] --> cluster[Cluster] --> lsh[Token LSH] --> embed[Embeddings] --> fuse[Fuse] --> rank[Rank] --> render[Render]
```
