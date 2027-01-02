---
trigger: glob
description: "Detection pipeline"
globs: "crates/deslop-core/**, crates/deslop-index/**, corpus/**, docs/specs/languages.md"
paths:
  - "crates/deslop-core/**"
  - "crates/deslop-index/**"
  - "corpus/**"
  - "docs/specs/languages.md"
---

# Detection pipeline

🚨 Could this code produce a false positive or negative? → [accuracy quarantine](../../AGENTS.md#accuracy-quarantine)  
⚖ Over-normalizing manufactures false positives, under-normalizing false negatives  
🏆 Ranking changes change every report: write new assertions, don't adjust old ones  
🧩 New language: implement `LanguageParser`, pin the grammar, follow [languages.md](../../docs/specs/languages.md)  
🎚 Every threshold is a named, config-overridable default  
📊 "Compare to version X" means only `scripts/compare-versions.sh <X> HEAD` ([CORPUS-SCORE-COMPARE]), never an LLM or code review. Point the user at its reports in `.corpus/version-compare/reports/` ([CORPUS-REPORT])  
🎯 No rule keyed on a project's name, a literal or a test input: fix the rule, not the case

```mermaid
flowchart LR
    discover[Discover] --> parse[tree-sitter parse] --> normalize[Normalize AST] --> fingerprint[Fingerprint] --> cluster[Cluster] --> lsh[Token LSH] --> embed[Embeddings] --> fuse[Fuse] --> rank[Rank] --> render[Render]
```
