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
❌ `unwrap()`, `expect()`, `panic!`, `todo!`, `unimplemented!`, `unreachable!`, `unsafe`. Exceptions: `expect` with a message in tests, the quarantine's `panic!`  
📖 `///` docs on public items  
✨ Pattern matching over casting, expressions over statements, iterator chains over loops, early return with `?`. Single-letter names only in closures  
🌐 Global state only in `crates/deslop-core/src/state.rs`  
🪵 Log through `tracing`, never `println!`/`eprintln!`. Fields at entry/exit of significant operations: counts and hashes, never file contents, user paths or secrets. Reports go to stdout or `--output <path>`  
📌 One exact Rust version everywhere ([DEPLOY-RUST-PIN])
