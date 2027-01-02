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
♻ [code](.agents/rules/code.md): every language  
🦀 [rust](.agents/rules/rust.md)  
🧪 [tests](.agents/rules/tests.md): fixtures, coverage thresholds  
📐 [proofs](.agents/rules/proofs.md): Lean, Kani, proof guard  
🚦 [ci](.agents/rules/ci.md): workflows, Makefile, scripts, distribution  
🧩 [clients](.agents/rules/clients.md): VSIX, JetBrains, LSP, MCP  
📜 [docs](.agents/rules/docs.md): specs, plans, Markdown  
🌐 [website](.agents/rules/website.md): site, CSS, SEO, films

## Tests

🧪 Failing test before the fix ([fix-bug](.agents/skills/fix-bug/SKILL.md)). Time for only one → write the test  
🛡 Never delete, skip or weaken a red test. Something missing or broken → add a failing one  
⏳ Run checks after large batches of work, not small changes

## Leave it better every session

🧬 Less code, stricter analysis, current packages, more coverage and killed mutants, formal verification ratcheted up wherever it reaches  
💰 Faster hot paths, shorter CI, smaller cloud, Supabase, GitHub and AI bills  
🏁 Finish unfinished work, fix UI/UX defects, answer user sentiment in GitHub issues, sharpen website docs

## Git and releases

🌿 One branch, one worktree: merge loose code, stashes and branches into it  
💾 **Commit and push after every step**, sibling repos included  
❌ Git hooks, build output in git, yourself as co-author  
🔒 Close an issue only after testing the official release, never a dev build or via PR. Put version, steps, inputs and result on the ticket

## Agents and user

🏷 Too Many Cooks for locks and messages; read it every turn. Name = repo+harness+number: `DeslopClaude1`, `DeslopPi1`  
🥧 Bounded legwork → pi: read [pi](.agents/rules/pi.md) first  
📖 What should Deslop do? `grep` `docs/specs/`. Ask only if the spec is silent or contradicts code/tests, quoting it  
🪙 Check file size, grep before reading, smallest diff. Heavy runs: strict timeout, low priority. Delete your temp files  
💬 Reply with a status line: result, the number that moved, file path. 🛑 blocker, 🔴 failing, ✅ pass  
🧠 No auto-memory: durable rules are reviewed changes to this file

## Layout

⚖ Specs, plans, tests, code and docs agree, and the spec decides. They don't → stop and report  
🧰 `make help` first. `make ci` · `make test` · `make lint` · `cargo test <name> -- --nocapture`  
🗂 Finding things: [docs/repo-index.md](docs/repo-index.md)
