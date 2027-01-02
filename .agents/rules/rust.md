---
trigger: glob
description: "Rust"
globs: "**/*.rs, **/Cargo.toml, clippy.toml, rust-toolchain.toml"
paths:
  - "**/*.rs"
  - "**/Cargo.toml"
  - "clippy.toml"
  - "rust-toolchain.toml"
---

# Rust

💥 Errors are `Result<T, E>`: `thiserror` in `deslop-core`, `anyhow` in the `deslop` binary  
❌ `unwrap()`/`expect()` in production; tests may `expect` with a message  
❌ `panic!`/`todo!`/`unimplemented!`/`unreachable!`, except the accuracy quarantine's `panic!`  
❌ `unsafe {}` (`unsafe_code = "deny"`)  
📖 `///` docs on public items (`missing_docs = "deny"`)  
✨ Pattern matching over casting, expressions over statements, iterator chains over loops, early return with `?`. Single-letter names only in closures  
🌐 Global state only in `crates/deslop-core/src/state.rs`  
🪵 Log through `tracing` only, ❌ `println!`/`eprintln!`; the sink is configuration. Fields (`tracing::info!(file_count = 42)`) at entry/exit of significant operations: counts and hashes, ❌ file contents, user paths, secrets  
📤 Reports are output (stdout or `--output <path>`), not logs  
📌 One exact Rust version everywhere ([DEPLOY-RUST-PIN])
