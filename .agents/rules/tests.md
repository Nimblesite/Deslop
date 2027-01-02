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

💥 No test that cannot fail: break the code and see it go red. No swallowed errors, no expected value computed by the code under test  
🥇 Say where each expected value comes from. Deslop's own output is not the truth about a repo  
🎯 No behaviour keyed on a test input to make a check pass  
🎭 Black-box E2E: drive the CLI against fixture repos, assert on rendered reports. Unit tests only to isolate one function  
🏋 Many inputs, interactions and assertions per test. Expand an existing test before adding a file  
🔍 Every confirmed false positive/negative earns a fixture that would have caught it  
💬 Assert positive, human-readable values, not the absence of AI-style labels  
🔌 No fake LSP/MCP. UI and extension tests build and install the latest binaries first  
🎲 Deterministic: no `sleep`, timing dependencies or random state  
🗂 Logical folders and names, never named after an issue or regression  
🧊 `tests/examples/` is duplicated on purpose: leave it  
📈 `make test` is fail-fast; never `--no-fail-fast`. Target 💯 coverage. Thresholds live only in `.github/coverage-thresholds.json` and only rise (−1% rounding allowance)
