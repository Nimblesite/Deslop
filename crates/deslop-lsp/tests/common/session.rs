//! One fixture-backed `deslop-lsp` session — the copied workspace, the
//! reaped child, its stdio, and the `initialize` response — so an
//! editor-surface scenario opens in a single call instead of repeating
//! the spawn / handshake / code-action prelude.

use std::{
    fs,
    io::BufReader,
    path::Path,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
};

use anyhow::{anyhow, Context, Result};
use lsp_types::Uri;
use serde_json::Value;

use super::{
    call, call_capturing, code_action_params, handshake, handshake_request, initialize_request,
    initialize_request_with_params, json_u64, request, request_then_notify, rewrite_offer,
    spawn_lsp_on_fixture, spawn_lsp_on_fixture_guarded, wait_for_actions, workspace_file_uri,
    LspGuard,
};

/// Rust source file extension copied into temporary multi-file workspaces.
const RUST_EXTENSION: &str = "rs";
/// Environment variable stripped when verifying the binary's own allocator setup.
const SPACE_EFFICIENT_ENV: &str = "MallocSpaceEfficient";

/// Spawns the real LSP with observable startup logs and caller-selected flags.
pub fn spawn_logging_lsp(workspace: &Path, args: &[&str]) -> Result<Child> {
    Ok(Command::new(assert_cmd::cargo::cargo_bin("deslop-lsp"))
        .arg(workspace)
        .args(args)
        .env("RUST_LOG", "info")
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?)
}

/// Takes stdin and buffered stdout, leaving stderr for the caller to capture.
pub fn take_stdin_stdout(child: &mut Child) -> Result<(ChildStdin, BufReader<ChildStdout>)> {
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("child stdin missing"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("child stdout missing"))?;
    Ok((stdin, BufReader::new(stdout)))
}

/// Sends shutdown, retains the response for assertions, then notifies exit.
pub fn shutdown(stdin: &mut ChildStdin, reader: &mut BufReader<ChildStdout>) -> Result<Value> {
    const SHUTDOWN: &str = "shutdown";
    const EXIT: &str = "exit";
    request_then_notify(stdin, reader, request(SHUTDOWN, &Value::Null)?, EXIT)
}

/// A spawned LSP past the `initialize` handshake whose process the test
/// itself inspects or ends: the child and its stdio, with the workspace
/// bound inside so it outlives the server. Reaping is the caller's job.
pub struct HandshakenLsp {
    /// The copied workspace; deleted when this drops.
    pub workspace: tempfile::TempDir,
    /// The server process.
    pub child: Child,
    /// The child's stdin.
    pub stdin: ChildStdin,
    /// The child's buffered stdout.
    pub stdout: BufReader<ChildStdout>,
    /// The child's stderr pipe, held open: dropping it closes the pipe and
    /// the server's next log write fails, ending it with the wrong code.
    pub stderr: ChildStderr,
}

/// Copies `fixture`, spawns an unguarded LSP on it and completes the
/// handshake — for the suites that end the process themselves.
pub fn spawn_handshaken_lsp_on_fixture(fixture: &str) -> Result<HandshakenLsp> {
    let (workspace, child, mut stdin, mut stdout, stderr) = spawn_lsp_on_fixture(fixture)?;
    let _init = handshake(&mut stdin, &mut stdout)?;
    Ok(HandshakenLsp {
        workspace,
        child,
        stdin,
        stdout,
        stderr,
    })
}

/// Title of the lazily resolved merge offer ([AUTOFIX-MERGE-CODE-ACTION]).
pub const MERGE_OFFER_TITLE: &str = "Merge duplicates into one parameterised helper";

/// Title of the lazily resolved consolidation offer
/// ([AUTOFIX-CONSOLIDATE-SURFACE]).
pub const CONSOLIDATE_OFFER_TITLE: &str =
    "Consolidate identical duplicates into one canonical definition";

/// Recursively copies every `.rs` file from `source` into `destination`.
pub fn copy_rust_tree(source: &Path, destination: &Path) -> Result<usize> {
    fs::create_dir_all(destination)?;
    let mut copied = 0_usize;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied = copied.saturating_add(copy_rust_tree(&path, &target)?);
        } else if path.extension().and_then(std::ffi::OsStr::to_str) == Some(RUST_EXTENSION) {
            let _bytes = fs::copy(&path, &target)?;
            copied = copied.saturating_add(1);
        }
    }
    Ok(copied)
}

/// Direct `deslop-lsp` child over a caller-built workspace, reaped on drop.
/// Field order drops `stdin` before `child` so EOF closes cleanly before reap.
pub struct DirectLspServer {
    /// Framed LSP request sink.
    pub stdin: ChildStdin,
    /// Framed LSP response reader.
    pub stdout: BufReader<ChildStdout>,
    /// Live `deslop-lsp` child process, reaped on drop.
    child: Child,
}

impl Drop for DirectLspServer {
    fn drop(&mut self) {
        let _status = deslop_test_support::reap::reap(&mut self.child);
    }
}

impl DirectLspServer {
    /// Spawns `deslop-lsp` on `workspace` with `MallocSpaceEfficient` stripped
    /// and completes the LSP handshake.
    pub fn spawn_clean_env(workspace: &Path) -> Result<Self> {
        let mut child = Command::new(assert_cmd::cargo::cargo_bin("deslop-lsp"))
            .arg(workspace)
            .env_remove(SPACE_EFFICIENT_ENV)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn deslop-lsp")?;
        let (mut stdin, mut stdout) = take_stdin_stdout(&mut child)?;
        let _init = handshake(&mut stdin, &mut stdout)?;
        Ok(Self {
            stdin,
            stdout,
            child,
        })
    }

    /// Child OS process identifier for footprint/memory reads.
    pub fn child_id(&self) -> u32 {
        self.child.id()
    }

    /// Queries the server's current generation and `analysed_buffers` via `deslop/reportDelta`.
    pub fn generation_and_buffers(&mut self) -> Result<(u64, Value)> {
        let params = serde_json::json!({ "since_generation": 0 });
        let response = call(
            &mut self.stdin,
            &mut self.stdout,
            "deslop/reportDelta",
            &params,
        )?;
        let generation = json_u64(&response, "/result/to_generation")?;
        let buffers = response
            .pointer("/result/analysed_buffers")
            .cloned()
            .unwrap_or(Value::Null);
        Ok((generation, buffers))
    }
}

/// A live LSP on a copied fixture, past the `initialize` handshake.
///
/// Field order is drop order: the child's stdin closes first so it sees
/// EOF, the guard then reaps it, and only then does the workspace go.
pub struct FixtureSession {
    /// The child's stdin.
    pub stdin: ChildStdin,
    /// The child's buffered stdout.
    pub stdout: BufReader<ChildStdout>,
    /// Reaps the child on drop.
    _guard: LspGuard,
    /// The copied workspace; deleted when the session drops.
    pub workspace: tempfile::TempDir,
    /// The server's `initialize` response.
    pub init: Value,
}

impl FixtureSession {
    /// Copies `fixture`, spawns the LSP on it, and completes the handshake.
    pub fn open(fixture: &str) -> Result<Self> {
        Self::open_with_request(fixture, initialize_request()?)
    }

    /// Opens the real server with the client's supported capabilities and settings.
    pub fn open_with_initialization(fixture: &str, params: &Value) -> Result<Self> {
        Self::open_with_request(fixture, initialize_request_with_params(params)?)
    }

    fn open_with_request(fixture: &str, request: (i64, String)) -> Result<Self> {
        let (workspace, guard, mut stdin, mut stdout) = spawn_lsp_on_fixture_guarded(fixture)?;
        let init = handshake_request(&mut stdin, &mut stdout, request)?;
        Ok(Self {
            stdin,
            stdout,
            _guard: guard,
            workspace,
            init,
        })
    }

    /// Sends `method` and returns the paired response.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value> {
        call(&mut self.stdin, &mut self.stdout, method, params)
    }

    /// Sends `method` and returns the paired response together with every
    /// server-initiated frame emitted before it.
    pub fn call_capturing(&mut self, method: &str, params: &Value) -> Result<(Value, Vec<Value>)> {
        call_capturing(&mut self.stdin, &mut self.stdout, method, params)
    }

    /// The LSP `Uri` of `file_name` inside the workspace.
    pub fn file_uri(&self, file_name: &str) -> Result<Uri> {
        workspace_file_uri(self.workspace.path(), file_name)
    }

    /// The `textDocument/codeAction` params over `lines` of `file_name`.
    pub fn code_action_params(&self, file_name: &str, lines: (u32, u32)) -> Result<Value> {
        let uri = self.file_uri(file_name)?;
        Ok(code_action_params(uri.as_str(), lines.0, lines.1))
    }

    /// Polls the code actions over `lines` of `file_name` until the first
    /// analysis pass offers one.
    pub fn wait_for_actions(&mut self, file_name: &str, lines: (u32, u32)) -> Result<Vec<Value>> {
        let params = self.code_action_params(file_name, lines)?;
        wait_for_actions(&mut self.stdin, &mut self.stdout, &params)
    }

    /// The lazily resolved `refactor.rewrite` offer titled `title` over
    /// `lines` of `file_name`.
    pub fn rewrite_offer(
        &mut self,
        file_name: &str,
        lines: (u32, u32),
        title: &str,
    ) -> Result<Value> {
        let actions = self.wait_for_actions(file_name, lines)?;
        rewrite_offer(&actions, title).cloned()
    }

    /// [`Self::rewrite_offer`] run through `codeAction/resolve`.
    pub fn resolved_offer(
        &mut self,
        file_name: &str,
        lines: (u32, u32),
        title: &str,
    ) -> Result<Value> {
        let offer = self.rewrite_offer(file_name, lines, title)?;
        self.call("codeAction/resolve", &offer)
    }
}
