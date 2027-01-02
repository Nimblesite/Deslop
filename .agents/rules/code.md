---
trigger: glob
description: "Code"
globs: "crates/**, clients/**, scripts/**, site/**/*.js, site/**/*.css, proofs/**"
paths:
  - "crates/**"
  - "clients/**"
  - "scripts/**"
  - "site/**/*.js"
  - "site/**/*.css"
  - "proofs/**"
---

# Code

♻ Run Deslop on itself: `find-similar` before writing, `top-offenders` after. Never raise `max_duplication_percent`  
🧹 Fix substandard code now. Delete dead code, unused imports, stale comments  
✂ Files < 500 LOC, functions < 20 LOC. Named constants, tests included. Global state in one file per language  
🚨 Lint warnings are errors. No suppressions, placeholders or silent no-ops  
📦 Few third-party dependencies
