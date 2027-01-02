---
trigger: glob
description: "CI, make targets and distribution"
globs: ".github/**, Makefile, scripts/**, .devcontainer/**, action.yml, **/shipwright.json"
paths:
  - ".github/**"
  - "Makefile"
  - "scripts/**"
  - ".devcontainer/**"
  - "action.yml"
  - "**/shipwright.json"
---

# CI, make targets and distribution

🏗 Build, analyze, cache → parallel tests with coverage on that build → coverage gate  
⏱ Aim for test jobs ≤ 15 min, whole run ≤ 20. Over → speed up or split the suite, don't raise the timeout  
🛡 Never weaken a gate, merge red or rerun a flake: fix it  
💰 Cache downloads, keep runner minutes low  
📌 Versions in sync across `Cargo.toml`, `.github/workflows/ci.yml`, `.devcontainer/` ([DEPLOY-RUST-PIN])  
📦 Ship the VSIX only, plus Homebrew/Scoop for the CLI. Build into `target/`, never `cargo install --path crates/deslop-*`  
🚧 Every agent answers for regressions, whoever wrote them: [release sign-off](../skills/release/SKILL.md)
