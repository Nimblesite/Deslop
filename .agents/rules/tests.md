---
trigger: glob
description: "Tests"
globs: "**/tests/**, **/*.test.*, **/tests.rs, crates/deslop-test-support/**, .github/coverage-thresholds.json"
paths:
  - "**/tests/**"
  - "**/*.test.*"
  - "**/tests.rs"
  - "crates/deslop-test-support/**"
  - ".github/coverage-thresholds.json"
---

# Tests

🎭 Coarse black-box E2E: drive the CLI against fixture repos, assert on rendered reports. ❌ Reach into internals. Unit tests only to isolate one function  
🏋 Many input permutations, user interactions and assertions per test  
➕ Expand an existing test before adding a file  
🔍 Every confirmed false positive/negative earns a fixture that would have caught it  
💬 Assert positive, human-readable values, ❌ the absence of AI-style labels  
🔌 No fake LSP/MCP. UI and extension tests build and install the latest binaries first  
🎲 Deterministic: ❌ `sleep`, timing dependencies, random state  
🗂 Logical folders and names, ❌ named after an issue or regression (a subtle issue-number mention is fine)  
🧊 `tests/examples/` is duplicated on purpose: ❌ deduplicate  
⚡ `make test` is fail-fast and enforces coverage. ❌ `--no-fail-fast`  
📈 Thresholds live only in `.github/coverage-thresholds.json`, ❌ env vars, GitHub variables, CI YAML. They only rise (−1% rounding allowance); below = pipeline fails
