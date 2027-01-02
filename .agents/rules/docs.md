---
trigger: glob
description: "Specs and docs"
globs: "docs/**, **/*.md"
paths:
  - "docs/**"
  - "**/*.md"
---

# Specs and docs

🧵 One hierarchical spec ID per section (`[GROUP-TOPIC-DETAIL]`, no numbers) threads spec, plan, code and test. Same group sits adjacent. Only explicit regression tests cite issue numbers  
🧑 Humans first. Jargon goes in a separate "For AI" section. Cut fluff, don't hard-wrap prose  
📐 [typeDiagram](https://typediagram.dev/docs/language-reference.html) for data types, else mermaid. No ASCII art  
📣 User-facing text: read [messaging.md](../../docs/messaging.md) first  
🔌 Point external MCP clients at `~/.vscode/extensions/nimblesite.deslop-live-<VERSION>[-<platform>]/bin/<platform>/deslop-mcp` (Windows likewise). Marketplace installs append `-<platform>`, `.vsix` installs omit it  
🔐 Bare `deslop-mcp` only for Homebrew, Scoop or the published fail-closed curl installer ([DEPLOY-EXTERNAL-MCP-CONSUMER])
