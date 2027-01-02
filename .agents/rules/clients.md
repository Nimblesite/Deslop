---
trigger: glob
description: "Editor clients, LSP and MCP"
globs: "clients/**, crates/deslop-lsp/**, crates/deslop-mcp/**, docs/models/**"
paths:
  - "clients/**"
  - "crates/deslop-lsp/**"
  - "crates/deslop-mcp/**"
  - "docs/models/**"
---

# Editor clients, LSP and MCP

📐 **Wire models are generated from [typeDiagram](https://typediagram.dev/docs/language-reference.html)**, never hand-written or committed  
🧩 VSIX first; IntelliJ and others in progress. Keep panels consistent  
🔗 One shared function renders each text or link (clusters, occurrences)  
🖱 Context menus always include "Copy Context For AI"  
🦀 No duplication maths here: show what Rust calculated  
🤖 Raw JSON reports target AI: complete enough to rebuild the human view  
🔄 "Deslop.live" = the reactive loop: watcher → scheduler → session → broadcast → UI refresh
