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

🚨 Could this code produce a false positive or negative? → [accuracy quarantine](../../AGENTS.md#-accuracy-quarantine-tests-outrank-code)  
⚠ Every stage can lose accuracy: over-normalizing manufactures false positives, under-normalizing false negatives  
🏆 Ranking changes change every report → new assertions, ❌ adjusted ones  
🧩 New language = implement `LanguageParser` and pin the grammar; contract in [languages.md](../../docs/specs/languages.md)  
🎚 Every threshold is a named, config-overridable default  
🎯 ❌ Rules shaped to one corpus repo, name or literal  
📊 "Compare to version X" = **only** `scripts/compare-versions.sh <X> HEAD` ([CORPUS-SCORE-COMPARE]), both builds scored against `corpus/register/`. ❌ An LLM, subagent or code review instead  
📁 It writes `compare-<UTC>.md` + `.json` ([CORPUS-REPORT]), `INDEX.md` and per-repo `SUMMARY.md` under `.corpus/version-compare/reports/`: point the user there
