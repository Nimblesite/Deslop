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

🏗 Three phases: build, analyze, cache → parallel tests with coverage on the cached build → coverage gate  
⏱ Aim for test jobs ≤ 15 min, whole run ≤ 20. Over → fix CI speed or split the suite, ❌ raise the timeout  
🛡 ❌ Weaken a gate (rulesets, `if:`, timeouts), ❌ merge red, ❌ rerun a flake: fix it  
💰 Cache downloads, keep runner minutes low  
📌 Versions in sync across `Cargo.toml`, `.github/workflows/ci.yml`, `.devcontainer/`; `make lint` fails on Rust drift ([DEPLOY-RUST-PIN])  
📦 VSIX only, plus Homebrew/Scoop for the CLI. Build output under `target/`. ❌ `cargo install --path crates/deslop-*`
