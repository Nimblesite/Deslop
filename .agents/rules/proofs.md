---
trigger: glob
description: "Proofs"
globs: "proofs/**, crates/deslop-index/**, scripts/repository/proof-guard/**, scripts/repository/proof-guard*, scripts/repository/formal-verification-ratchet.mjs, .github/formal-verification-ratchet.json"
paths:
  - "proofs/**"
  - "crates/deslop-index/**"
  - "scripts/repository/proof-guard/**"
  - "scripts/repository/proof-guard*"
  - "scripts/repository/formal-verification-ratchet.mjs"
  - ".github/formal-verification-ratchet.json"
---

# Proofs

📐 [PROOF-GUARD] in [AGENTS.md](../../AGENTS.md) decides what counts  
🔁 A hand-written copy or model counts for nothing until a test replays its printed cases on the shipped function. ❌ Relabel a fake ("a model", "a sketch")  
⏳ A Kani harness that has not finished is `pending`, never a proof  
⚖ Spec and proof agree, code doesn't → the code is most likely wrong: investigate it, ❌ touch the proof first  
🚦 CI enforces it: `scripts/repository/proof-guard.sh`, `scripts/repository/proof-guard/Audit.lean`, `scripts/repository/formal-verification-ratchet.mjs`, ESLint `deslop-local/no-hollow-assertion`  
🕳 ❌ A line in `scripts/repository/proof-guard/allow.txt` to keep a real claim. A fake got through → plant it in the guard's test first
