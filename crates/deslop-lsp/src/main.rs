//! Process adapter for the `deslop-lsp` application layer.
//!
//! [LIVE-BINARY] `deslop-lsp` is the single executable that owns the live
//! `AnalysisSession`, file watcher, and scheduler; the LSP client and the
//! agent-facing MCP both delegate to this process.

use std::{env, process::ExitCode};

use anyhow::Result;
use deslop_lsp::app::LspStartup;

/// macOS `libmalloc` flag enabling aggressive `madvise` reclamation of empty
/// xzone segments ([DECISION-ALLOCATOR], [LIVE-SCHEDULER-HEAP-RETURN]).
#[cfg(target_os = "macos")]
const SPACE_EFFICIENT_ENV: &str = "MallocSpaceEfficient";
/// Value activating macOS space-efficient allocation when unset by the caller.
#[cfg(target_os = "macos")]
const SPACE_EFFICIENT_ENABLED: &str = "1";

fn main() -> ExitCode {
    deslop_lsp::app::run_process(env::args(), std::io::stdout(), run_stdio_process)
}

/// Thin process-only adapter that binds the app layer to real stdio, and
/// reports the exit code the base protocol fixes for how the session ended
/// ([LSP-LIFECYCLE]).
fn run_stdio_process(startup: LspStartup) -> Result<ExitCode> {
    #[cfg(target_os = "macos")]
    ensure_space_efficient_allocator();
    deslop_lsp::app::run_startup_with(startup, deslop_lsp::run_stdio)
        .map(deslop_lsp::ServeEnd::exit_code)
}

/// Re-execs the stdio server once on macOS with `MallocSpaceEfficient=1`
/// unless the caller already configured `MallocSpaceEfficient`
/// ([DECISION-ALLOCATOR], [LIVE-SCHEDULER-HEAP-RETURN]).
///
/// Apple's `libmalloc` reads `MallocSpaceEfficient` before `main` runs, so
/// replacing the process image via `exec` preserves the PID, parent PID, and
/// stdio descriptors while ensuring empty xzone segments return to the OS.
#[cfg(target_os = "macos")]
fn ensure_space_efficient_allocator() {
    use std::os::unix::process::CommandExt as _;
    if env::var_os(SPACE_EFFICIENT_ENV).is_some() {
        return;
    }
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let mut command = std::process::Command::new(exe);
    let mut args = env::args_os();
    if let Some(arg0) = args.next() {
        let _configured = command.arg0(arg0);
    }
    let _configured = command
        .args(args)
        .env(SPACE_EFFICIENT_ENV, SPACE_EFFICIENT_ENABLED);
    let error = command.exec();
    tracing::warn!(%error, "could not re-exec deslop-lsp with MallocSpaceEfficient=1");
}
