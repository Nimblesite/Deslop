# Deployment contract

Deslop adopts Deployment Toolkit as the release authority for every shippable binary and IDE package. This spec covers the product contract introduced by GitHub issues #37, #38, #39, #40, and #41.

### [DEPLOY-MANIFEST] Manifest authority

`shipwright.json` at the repository root is the single source of truth for deployable components, expected versions, host startup checks, package contents, and CI release gates.

The Deslop manifest must describe, at minimum:

- `deslop` as the CLI component.
- `deslop-lsp` as the LSP component.
- `deslop-mcp` as the MCP component.
- `deslop-vscode` as the VS Code extension component.
- `deslop-jetbrains` as the JetBrains extension component.
- `hosts.vscode.activationVerifies = ["deslop-lsp", "deslop-mcp"]`.
- `hosts.jetbrains.activationVerifies = ["deslop-lsp"]`.
- `hosts.cli.activationVerifies = ["deslop"]`.

Release code must not maintain a second hand-written manifest for VSIX, JetBrains, CI, or package verification. Derived copies inside artifacts must be the same contract.

### [DEPLOY-VERSION-CONTRACT] Binary version contract

Each required executable component must support:

```text
<binary> --version
```

The first stdout line must be exact:

```text
<component-id> <semantic-version>
```

For Deslop `0.1.0`, that means:

- `deslop 0.1.0`
- `deslop-lsp 0.1.0`
- `deslop-mcp 0.1.0`

The version path must exit before tracing setup, workspace parsing, LSP startup, MCP startup, file scanning, cache writes, or network access.

Each required executable must also support:

```text
<binary> --version --json
```

The JSON output must validate against Deployment Toolkit's `schemas/version-manifest.schema.json` and include at minimum `manifestVersion`, `name`, `version`, `kind`, `language`, and `product = "deslop"`.

### [DEPLOY-BINARY-FILE-NAME] How a platform names a binary

A component's file name is its `binaryName` plus, on Windows and only on Windows, `.exe`. The same name identifies the file `make build` leaves in `target/release`, the file a package must bundle under `bin/<platform>/`, and the file a gate looks for. There is one implementation of this rule and every gate reads it from there.

The reason it is a rule rather than a convenience: a gate that carries its own copy, or leaves the rule out, reports a missing binary on the one platform that has it — a red gate for a green artifact, or worse, a check quietly performed against nothing.

### [DEPLOY-GATE-PORTABILITY] Every gate runs everywhere the product ships

A deployment gate must run on every platform this project publishes for, and must depend only on programs those platforms have. Reading and writing the archive formats we ship — a VSIX and a JetBrains plugin are both zip archives — happens in-process. Where a POSIX shell is genuinely required, it is resolved rather than named, so the shell that runs is the one the build already depends on.

Two failures this prevents, both seen:

- A gate that shells out to a program the platform does not ship does not report a weaker answer. It aborts before it checks anything, which is indistinguishable from having no gate — and it did so on the very platform whose artifact it exists to verify.
- A gate that starts a subject the platform cannot execute gets an empty result and compares that against its expectation. Two empty strings are equal, so the gate passes while proving nothing. This is the more dangerous of the two, because it is green.

A gate is therefore held to the platform it runs on: a proof that has to execute a staged binary uses a binary this host can run, and a rule about a *target* platform — how that platform names a file, which artifact it publishes — is proved for every published platform from any host, because such a proof needs to run nothing.

### [DEPLOY-PROTOCOL-VERSION] Protocol initialize version

Long-running protocol binaries must report the same version during initialize as they report through `--version`.

- `deslop-lsp` must set `InitializeResult.serverInfo.name = "deslop-lsp"` and `InitializeResult.serverInfo.version` to the manifest version.
- `deslop-mcp` must set initialize `serverInfo.name = "deslop-mcp"` and `serverInfo.version` to the manifest version.

Tests must fail if package version, manifest version, plain version output, JSON version output, or protocol metadata drift apart.

### [DEPLOY-RESOLVER] Host resolver contract

IDE hosts must load `shipwright.json` before reporting ready or starting required integrations. The host then reads its `activationVerifies` list and verifies every required component for the current platform.

Resolver inputs are not bypasses. A configured path, environment path, environment directory, PATH candidate, or bundled binary must still prove the expected component id and version.

For Deslop's migration issues, mismatch behavior is:

- An explicit user setting mismatch is a hard activation error.
- `DESLOP_LSP_PATH`, `DESLOP_MCP_PATH`, and `DESLOP_BINARY_DIR` mismatches are hard activation errors for required components.
- VS Code does not probe PATH for activation binaries. It resolves explicit user/env overrides or the bundled path under the installed extension.
- A mismatched bundled binary is a package/release failure and blocks activation.

Errors must include product/extension version, component id, expected version, found version or `not found`, candidate path/source, and the next action.

### [DEPLOY-MANIFEST-SOURCES] A component's sources describe what ships

A component's `sources` list the places a host may resolve it from, in order, so they must agree with what is actually shipped:

- `cargo-bin` is never a source. A source build is pinned to no release, and `cargo install --path crates/deslop-*` is forbidden.
- A component declares a `bundled` block exactly when `bundled` is one of its sources. Every binary the VSIX ships — `deslop`, `deslop-lsp` and `deslop-mcp` ([DEPLOY-VSIX-PACKAGE]) — is a bundled component.
- When both are listed, `bundled` comes before `path`: a release-locked PATH install ([DEPLOY-EXTERNAL-MCP-CONSUMER]) is a fallback for the standalone CLI, never a shadow over the bundle.
- Every component an IDE host (`vscode`, `jetbrains`) verifies declares a bundle, because an IDE host resolves only overrides and the bundle ([DEPLOY-RESOLVER]); the VS Code host reads no other source, whatever `sources` lists.

The bundled `deslop` CLI is not in the VS Code host's `activationVerifies`: the extension never runs it, and the package verifier already refuses a VSIX whose bundled binaries report the wrong version. Enforced by `scripts/deployment/verify-deployment-manifest.mjs`; its rules are proven by `scripts/deployment/test-verifiers.mjs`.

A version probe that never replies is **inconclusive, not a mismatch**. Every bundled binary in a freshly installed package is on its first execution, and macOS validates an unsigned multi-megabyte binary before running it (Gatekeeper / `syspolicyd`) — hundreds of milliseconds, and more on a loaded machine. A host that reports that stall as a version mismatch fails the very first activation after install, with an error naming a cause that is not true. Hosts must therefore retry a timed-out probe once on a budget wide enough for first-exec validation before concluding anything, and keep the warm budget tight so a genuinely hung binary is still caught quickly. Only a probe that replies with the wrong id/version is a mismatch.

### [DEPLOY-VSIX-PACKAGE] VSIX package contract

Each platform-specific VSIX artifact must be built with `vsce package --target` for the target platform and must include:

- `extension/shipwright.json`.
- `deslop`, `deslop-lsp`, and `deslop-mcp` for exactly one target platform under `extension/bin/<platform>/`.
- No undeclared executable under `extension/bin/<platform>/`.
- No binaries for any other platform.

Package tests must inspect the produced `.vsix`, not only the staging directory. They must fail on a missing manifest, missing binary, extra binary, non-executable binary where executability is meaningful, or wrong-version binary.

### [DEPLOY-VSIX-INSTALL-PROFILES] Installing the VSIX repairs every profile that had it

VS Code unpacks an extension once, into a single directory under `~/.vscode/extensions`, and every profile that has that extension points at the same directory. A local install removes those directories first, so a higher Marketplace version cannot keep winning after `code --install-extension --force` reports success — and that command then registers the replacement in the default profile alone.

The install must therefore name every profile that already had Deslop.live, and no profile that did not: repairing an install is not permission to add one where the developer never asked for it. Profile names come from VS Code's own `userDataProfiles` record, read as JSON.

The install fails when any profile is left naming a directory that is not on disk. Reporting success while a profile shows "Unable to read file '.../package.json'" and has no working extension is the failure this rule exists to prevent.

Code: `scripts/repository/install-vsix-profiles.mjs`, invoked by `_vsix-install-code`. Assertions: `scripts/repository/install-vsix-profiles.test.mjs`.

### [DEPLOY-EXTERNAL-MCP-CONSUMER] External MCP clients consume the VSIX-bundled binary

Every MCP client that runs outside the VS Code host process — Claude Code (CLI), Claude Desktop, Codex, Cursor, Continue — must reference `deslop-mcp` by an **absolute path into the unpacked VSIX**:

```
~/.vscode/extensions/nimblesite.deslop-live-<VERSION>[-<platform>]/bin/<platform>/deslop-mcp
```

Marketplace installs unpack with the `-<platform>` suffix (`nimblesite.deslop-live-<VERSION>-<platform>`); `--install-extension <file>.vsix` unpacks without it (`nimblesite.deslop-live-<VERSION>`).

The unpacked VSIX is the canonical distribution surface per [DEPLOY-VSIX-PACKAGE]. Pointing an MCP client at any other binary breaks [DEPLOY-VERSION-CONTRACT] + [DEPLOY-PROTOCOL-VERSION]: a locally-built `target/release/deslop-mcp` would shadow the shipright-versioned bundle and silently drift the agent's analysis off the extension's wire contract. PATH-resolved deslop is supported only from release-locked installers: Homebrew and Scoop, which version the binary lock-step with the release, and the published fail-closed curl installer ([DEPLOY-DOCS-INSTALLER-FAILCLOSED]), which pins a `DESLOP_TAG` and verifies a SHA-256 before anything reaches `~/.local/bin`.

Consequences for this repo:

- The Makefile must not provide a target that puts source-built `deslop`, `deslop-lsp`, or `deslop-mcp` binaries onto the user's `PATH`. There is no `make install-binary` target. `cargo install --path crates/deslop-*` is forbidden.
- Nothing in this repo removes an install from a release-locked channel. Agents on the developer's machine run those copies, and a test run that uninstalled them broke every agent's MCP server (#611). Tests are kept off `PATH` copies by the guard in [DEPLOY-EXTENSION-BUNDLED-TESTS] instead.
- Every doc that shows an MCP wiring snippet (`README.md`, `clients/vscode/README.md`, `docs/snippets/agents-md-recipe.md`, `site/src/docs/ai-integration.md`) leads with the absolute VSIX path and documents the release-locked PATH forms (brew/scoop, the published curl installer) as the only secondary alternatives.

### [DEPLOY-EXTENSION-BUNDLED-TESTS] Extension tests must use bundled binaries

IDE extension tests must run against binaries bundled inside the extension artifact or extension development directory. They must not point resolver environment variables at `target/release`, cargo installs, package-manager installs, or any other PATH-visible binary.

For VS Code, `vsix-test`, `vsix-coverage`, and `vsix-test-ollama` must stage `deslop`, `deslop-lsp`, and `deslop-mcp` under `clients/vscode/bin/<platform>/` before activation, clear `DESLOP_BINARY_DIR`, `DESLOP_LSP_PATH`, and `DESLOP_MCP_PATH`, and assert that the resolved LSP and MCP sources are `bundled`.

Every test entry point runs with a guard directory first on `PATH` (`make _guard-path-binaries`, then `GUARDED_PATH` on the recipe line). The guard holds stubs named `deslop`, `deslop-lsp` and `deslop-mcp` that refuse to run and cite this rule, and the target fails unless each name resolves to its stub. This keeps extension tests honest: a missing or stale bundle cannot be masked by a developer machine install. The guard never uninstalls or deletes anything; Homebrew, Scoop and curl-installer copies stay where they are, behind it. Code: `scripts/repository/guard-path-binaries.sh`. Assertions: `scripts/repository/guard-path-binaries.test.mjs`.

A rebuild must also scrub *running* Deslop processes before it cleans anything. A `deslop`, `deslop-lsp`, or `deslop-mcp` left behind by an editor session or an abandoned test shadows the bundle the rebuild is about to produce, starves socket-bound integration tests, and on Windows — where the loader keeps an open handle to every running image — stops `cargo clean` from emptying `target/release` at all. Matching is by exact process name, so `cargo build -p deslop-lsp` survives untouched; a process that outlives a forced kill fails the target rather than being ignored. The matching, the terminate-then-force sequence, and the fail-closed re-check live in `scripts/repository/kill-deslop-processes.sh` so they can be tested without the target's destructive side effect, and `scripts/repository/kill-deslop-processes.test.mjs` (a `make lint` gate) drives that detection against a fixture process it owns and reaps.

Every recipe in the `Makefile` is POSIX shell, so Windows runs them under Git Bash, found by absolute path through the overridable `GIT_BASH` variable. Resolving `bash.exe` by name instead finds WSL's copy in `System32`, which mounts a different filesystem and cannot see the checkout; handing the recipes to `powershell.exe` cannot work either, since PowerShell parses none of the `case`, `for`, `[ -f ]`, or `||` the recipes are built from. The same gate asserts both, together with the POSIX spelling of the `RM` and `MKDIR` helpers that recipes interpolate into those constructs.

### [DEPLOY-RUST-PIN] One exact Rust toolchain

Every build uses the same exact Rust release, named once in `rust-toolchain.toml` (`channel = "1.100.1"`). `Cargo.toml`'s `rust-version`, every workflow's `dtolnay/rust-toolchain` step and the devcontainer's Rust feature name that same full version. A floating (`stable`, `1-bookworm`) or partial (`1.100`) pin fails `make lint` (`scripts/repository/rust-pin-gate.mjs`). Upgrading Rust means changing every pin in one commit.

### [DEPLOY-JETBRAINS-PACKAGE] JetBrains package contract

The JetBrains plugin package must include `shipwright.json` at plugin root and verify `deslop-lsp` before creating or starting the LSP descriptor.

If the package bundles native helpers under plugin-root `bin/<platform>/`, each helper must be listed in the manifest. Startup failure must surface through a JetBrains notification or Event Log entry with the same expected/found/path details required by [DEPLOY-RESOLVER].

### [DEPLOY-DOCS-INSTALLER-FAILCLOSED] Published curl installer fails closed

The docs pages (`site/src/docs/getting-started.md`, `site/src/zh/docs/getting-started.md`) publish one command, `curl -fsSL https://raw.githubusercontent.com/Nimblesite/Deslop/main/scripts/deployment/install.sh | bash`, and link the script. `install.sh` is a published contract: when version resolution, either download, or SHA-256 verification fails, nothing may be extracted and nothing may be installed. It runs under `set -euo pipefail`, its body is one `main` function called on the last line (so a truncated download runs nothing), downloads into a `mktemp -d` work directory removed by an `EXIT` trap, and only reaches `tar` and `install` after the checksum check passes. `DESLOP_TAG` pins a release; `DESLOP_INSTALL_DIR` installs into that directory without `sudo`; `DESLOP_RELEASE_BASE` overrides the release mirror and doubles as the offline test seam. Enforced by `scripts/deployment/installer-snippet.test.mjs` (a `make lint` gate), which pipes the script into bash against a local fixture release and proves a bad checksum yields a non-zero exit with no extraction, no install, and no leaked work directory.

### [DEPLOY-CI-GATES] CI and release gates

CI and release jobs must fail fast on deployment drift.

Required gates:

- Validate `shipwright.json` with the Deployment Toolkit schema.
- Verify `deslop`, `deslop-lsp`, and `deslop-mcp` plain and JSON version output after release binaries are built.
- Verify LSP and MCP initialize metadata against the manifest version.
- Verify the produced VSIX package contents.
- Verify the produced JetBrains package contents before publishing.

When shared `deploy-toolkit` CLI commands are available, Deslop should call them directly. Until then, product-local tests must prove the same behavior.

**Private Deployment Toolkit docs.**

Deployment Toolkit documentation and fixtures live in the private `Nimblesite/Shipwright` repository (formerly `MelbourneDeveloper/deployment_toolkit`). Agents working these issues must use authenticated `gh` access to read the docs and fixtures; they must not rely on local absolute paths or assume the GitHub URLs are public.

Relevant private docs include:

- `docs/specs/binary-version-contract.md`
- `docs/specs/ide-extension-deployment.md`
- `docs/specs/acceptance-gates.md`
- `docs/agents/product-repo-adoption-guide.md`
- `docs/plans/product-migration-tickets.md`
- `schemas/version-manifest.schema.json`
- `fixtures/manifests/deslop.json`
