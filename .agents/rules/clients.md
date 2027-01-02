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

🧩 VSIX first; IntelliJ and other plugins in progress. Panel consistency is critical  
🔗 One shared function renders each text or link (clusters, occurrences), reused everywhere  
🖱 Context menus always include "Copy Context For AI"  
🦀 ❌ Duplication maths here: clients show what Rust calculated  
📐 Wire models are generated from typeDiagram, ❌ hand-written or committed  
🤖 Raw JSON reports target AI: complete enough to reconstruct the human view  
🔄 "Deslop.live" = the whole reactive loop: watcher → scheduler → session → broadcast → UI refresh
