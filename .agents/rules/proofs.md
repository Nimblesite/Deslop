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

# Proofs [PROOF-GUARD]

📐 A proof covers shipped code or it is deleted, with every claim resting on it  
🔁 A hand-written copy or model counts for nothing until a test replays its printed cases on the shipped function. Delete a fake, don't relabel it "a model"  
⏳ An unfinished Kani harness is `pending`, never a proof  
⚖ Spec and proof agree, code doesn't → investigate the code before touching the proof  
🚦 CI runs `proof-guard.sh`, `proof-guard/Audit.lean` and `formal-verification-ratchet.mjs` from `scripts/repository/`, plus ESLint `deslop-local/no-hollow-assertion`  
🕳 Never use `proof-guard/allow.txt` to keep a real claim. A fake got through → plant it in the guard's test first
