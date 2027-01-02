---
trigger: glob
description: "Specs and docs"
globs: "docs/**, **/*.md"
paths:
  - "docs/**"
  - "**/*.md"
---

# Specs and docs

🧵 Spec IDs: hierarchical, non-numeric (`[GROUP-TOPIC-DETAIL]`), unique per section, cited in spec, plan, code and tests so `grep [RANK-` finds them all. Same group sits adjacent. ❌ Issue numbers, except in explicit regression tests  
🧑 Humans first: specs, PRs, HTML reports. Jargon goes in a separate "For AI" section  
✂ 🗑 Fluff that specifies nothing. Prose wraps naturally, ❌ hard-wrap  
📐 [typeDiagram](https://typediagram.dev/docs/language-reference.html) for data types, else mermaid. ❌ ASCII art  
📣 User-facing text → read [messaging.md](../../docs/messaging.md) first  
🔌 Point external MCP clients at the absolute VSIX path `~/.vscode/extensions/nimblesite.deslop-live-<VERSION>[-<platform>]/bin/<platform>/deslop-mcp` (Windows likewise). Marketplace installs append `-<platform>`, `--install-extension <file>.vsix` omits it. A `PATH` binary drifts off the wire contract  
🔐 Bare `deslop-mcp` only for release-locked installs: Homebrew, Scoop, the published fail-closed curl installer ([DEPLOY-EXTERNAL-MCP-CONSUMER])
