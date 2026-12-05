---
layout: layouts/docs.njk
docFilm: ai-integration
title: AI Agents — MCP setup for Claude Code, Cursor, and Copilot
description: Connect the Deslop MCP server to Claude Code, Cursor, Continue, Copilot, or Codex so agents can call find-similar before writing duplicate code.
eleventyNavigation:
  key: AI Agents
  order: 3
icon: smart_toy
docsGroup: guides
---

# AI Agents

**Deslop tells your coding agent when similar code already exists, before it writes another copy.** The agent asks; Deslop answers from the live analysis of the repository the agent is working in. Nothing is scheduled, nothing is batched, and no one has to remember to run a scan.

**This page is for you, the human wiring it up.** It covers what the MCP server offers and how to connect each client to it.

The instructions for the agent itself — the rule it follows before writing code, the similarity thresholds, the CLI fallback when MCP is unavailable, and how to parse the report — are on **[For AI](/docs/for-ai/)**. That page is written in the second person and addressed to the machine. Point your agent at that URL.

The paste-ready rule block for your project's `AGENTS.md` / `CLAUDE.md` is in the [agent recipe](https://github.com/Nimblesite/Deslop/blob/main/docs/snippets/agents-md-recipe.md). It works with Claude Code, Cursor, Copilot, Continue, and Codex.

{% include "partials/doc-film.njk" %}

## The MCP tools, all live

Only `find-similar` belongs in the authoring inner loop. Everything else is a read-only report query or a config tool you reach for on demand, so the agent's working context stays lean instead of carrying a wall of tool output.

| Tool | When to call it |
| --- | --- |
| `find-similar` | **Before** writing new code — does an equivalent already exist? This is the prevention tool. |
| `duplicates` | Ranked clusters, worst first. Start with a small summary; narrow by path, language, or `kinds`. Omitted kinds inherit configuration, normally identical and nearly identical. |
| `cluster-by-id` | Full member list for one cluster you are about to merge. Evidence belongs to `compare-pair`, never to a cluster. |
| `compare-pair` | Why two specific occurrences were admitted as duplicates of each other. |
| `merge-plan` | Read-only mechanical merge plan for a cluster, before you hand-edit. |
| `rescan` | Force-refresh after large external changes. |
| `session` | Session metadata; list the semantic models a provider advertises, or switch to one you picked. |
| `schema-doc` | Authoritative JSON schema for every response. Call **once** per session, not per response. |

Every response is computed against the **live** workspace state. The editor server holds the live report in memory and refreshes it on every change (debounced, with a hard cap); the MCP server reads that live state over the local IPC endpoint on the next tool call. macOS and Linux use `.deslop/cache/deslop.sock`; Windows uses a token-gated TCP loopback endpoint discovered through `.deslop/cache/deslop.port`. There is no batch step.

## Wire `deslop-mcp` into your client — point at the VSIX-bundled binary

> **`deslop-mcp` requires a running `deslop-lsp` for the same `--root`.** It has no analysis engine of its own — every analysis tool delegates over local IPC to `deslop-lsp` (only `schema-doc` and `deslop://schema` answer without one). Opening the repository in VS Code starts `deslop-lsp` automatically; for terminal or headless sessions without an editor, see [Running headless without an editor](#running-headless-without-an-editor) below.

`deslop-mcp` ships **inside the VS Code extension VSIX**. After you install the extension, every external MCP client (Claude Code, Claude Desktop, Codex, Cursor, Continue) should reference the unpacked VSIX binary by absolute path so the agent runs the exact binary the extension ships — version-locked to the VSIX, no `PATH` drift.

Once the extension is installed, the binary lives at:

```
~/.vscode/extensions/nimblesite.deslop-live-<VERSION>[-<platform>]/bin/<platform>/deslop-mcp
```

Marketplace installs append `-<platform>` to the extension directory (`nimblesite.deslop-live-<VERSION>-<platform>`); `--install-extension <file>.vsix` omits it (`nimblesite.deslop-live-<VERSION>`). `<platform>` is `darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`, or `win32-x64`. `<VERSION>` is the installed extension version — bump it whenever you update the VSIX.

### Claude Code

```bash
claude mcp add deslop -s user -- \
  ~/.vscode/extensions/nimblesite.deslop-live-<VERSION>-darwin-arm64/bin/darwin-arm64/deslop-mcp \
  --root .
```

### Codex (`~/.codex/config.toml`)

```toml
[mcp_servers.deslop]
command = "/Users/you/.vscode/extensions/nimblesite.deslop-live-<VERSION>-darwin-arm64/bin/darwin-arm64/deslop-mcp"
args    = ["--root", "."]
```

### Claude Desktop (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "deslop": {
      "command": "/Users/you/.vscode/extensions/nimblesite.deslop-live-<VERSION>-darwin-arm64/bin/darwin-arm64/deslop-mcp",
      "args": ["--root", "/absolute/path/to/your/repo"]
    }
  }
}
```

> **Do not point an MCP client at a `cargo install` or `target/release` build.** Building Deslop from source is for testing the change you just made; it is not a distribution channel. The repo deliberately ships no `make install-binary` target.

## Homebrew / Scoop CLI users — point at the bare `deslop-mcp` on `$PATH`

If you installed the CLI with `brew install nimblesite/tap/deslop` or `scoop install deslop`, the package also puts **`deslop-mcp` and `deslop-lsp` on your `$PATH`** alongside `deslop` — the tap formula and Scoop manifest install all three binaries, version-locked to the release. No VSIX, no extension directory, no absolute path. Use the bare command:

```bash
claude mcp add deslop -s user -- deslop-mcp --root .
```

```json
{
  "mcpServers": {
    "deslop": {
      "command": "deslop-mcp",
      "args": ["--root", "."]
    }
  }
}
```

The same `"command": "deslop-mcp"` form works in Codex (`~/.codex/config.toml`), Cursor, and Continue, on any machine where Deslop came from Homebrew or Scoop. Do not put it in a checked-in `.mcp.json` or a shared team config: teammates who use the VS Code extension have nothing on `$PATH`, and the extension's absolute path differs by version and platform. Have each person register the server for themselves instead, with `claude mcp add … -s user` or their client's user-level config.

Two things to know:

- **There is no `deslop mcp` subcommand.** The `deslop` CLI runs one-shot and CI audits only; MCP is served by the **separate `deslop-mcp` binary**.
- **Building from source does not put anything on `$PATH`.** Only the release-locked installers do: `brew`, `scoop`, and the published curl installer, which pins a release and verifies its checksum. A `cargo build` is pinned to nothing.

### Running headless without an editor

If no editor is open on the repository (for example, a terminal Claude Code session or a headless agent host), nothing has started `deslop-lsp` yet and analysis tool calls will return `LSP is not running`. Start `deslop-lsp <repo>` against the same root as `deslop-mcp --root <repo>` with its standard input held open so it stays alive until you stop it (no LSP client handshake is required):

```bash
# macOS / Linux — holds stdin open while deslop-lsp serves IPC for deslop-mcp
tail -f /dev/null | deslop-lsp /absolute/path/to/your/repo &
```

When you only need a one-shot report in CI rather than live MCP queries, run `deslop /path/to/your/repo` directly instead of keeping a background language server running.

## The agent loop

The headline workflow is reactive, not batch:

1. The agent proposes a change. Before it writes the new code, it calls `find-similar` over the proposed snippet.
2. If `find-similar` returns a cluster above the similarity floor, the agent reuses the canonical occurrence or rewrites the call site.
3. As the agent edits files, the file watcher fires and the analysis refreshes. The MCP server serves the new state on the next tool call.
4. The agent re-queries `duplicates` to confirm the cluster is gone. No re-run, no flag, no batch CLI invocation.

When MCP fails, the agent first reads an existing JSON report and checks its version, paths, and freshness. If none is usable, it runs the matching bundled `deslop` CLI to generate `.deslop/deslop-report.json`. Persisted caching is enabled by default unless repository configuration disables it, so subsequent scans reuse unchanged parse results. A snapshot cannot answer an unwritten-snippet query. The full startup and recovery procedure is on [For AI](/docs/for-ai/).

{# [DOC-FILMS-COVERAGE] A second film: the agent loop on a real finding. #}
{% set docFilm = "for-ai" %}
{% include "partials/doc-film.njk" %}

## What Deslop deliberately does not do

- It does not rewrite your code. Deslop finds, ranks, compares, and prevents duplication; extraction is your call.
- It does not fail CI unless you set a threshold yourself.
- It does not assume "near-miss = bug." Some duplication is intentional (test fixtures, bootstrapping). Deslop reports; you decide.
- It does not talk to the network unless you explicitly pick a remote embedding model.
