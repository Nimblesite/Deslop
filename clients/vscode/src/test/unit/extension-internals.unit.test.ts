// Unit: internal helpers in extension.ts — safe to call under vscode-test.

import * as assert from "node:assert/strict";
import * as ts from "typescript";
import * as vscode from "vscode";
import { notifyingClient, recordingClient, rejectingClient, respondingClient, setEmbeddingConfig } from "./client.helpers";
import { descendants, extensionPath, parseTypeScriptSource } from "./webview-source.helpers";
import {
  surfaceStartupFailure,
  currentExtensionVersion,
  revealActiveBinary,
  tryResolveOptional,
  seedInitialReport,
  buildServerArgs,
  syncEmbeddingSettingsToLsp,
  resolveWorkspaceRoot,
  watchReportReadyContext,
} from "../../extension";
import { wireNotifications } from "../../notifications";
import { ReportStore } from "../../reportStore";
import { emptyReport, repoMetrics } from "./report.helpers";
import {
  BundledBinaryMissingError,
  UnsupportedPlatformError,
} from "../../binary";

const OLLAMA_PROVIDER_ID = "ollama";
const DEFAULT_EMBEDDING_MODEL = "nomic-embed-text";
const TEST_BINARY_VERSION = "1.0.0";
const MCP_COMPONENT_ID = "deslop-mcp";
const DEFAULT_EMBEDDING_ENDPOINT = "http://127.0.0.1:11434";
const TEST_WORKSPACE_ROOT = "/tmp/deslop-workspace";
const DESLOP_CONFIGURATION_NAMESPACE = "deslop";

function fakeCtx(version: unknown): vscode.ExtensionContext {
  return {
    extension: { packageJSON: { version } },
  } as unknown as vscode.ExtensionContext;
}

const LEGACY_LSP_FLAGS = [
  "--min-nodes",
  "--embeddings",
  "--embedding-provider",
  "--embedding-model",
  "--embedding-endpoint",
  // [RANK-MASS-SUM] Retired with the `[ranking]` section; the server refuses it.
  "--ranking-structural-only",
] as const;

function assertNoLegacyLspFlags(args: string[]): void {
  for (const flag of LEGACY_LSP_FLAGS) {
    assert.equal(
      args.includes(flag),
      false,
      `issue #83: buildServerArgs must not pass legacy ${flag}: ${JSON.stringify(args)}`,
    );
  }
}

suite("extension internals", () => {
  test("currentExtensionVersion reads packageJSON.version", () => {
    assert.equal(currentExtensionVersion(fakeCtx("1.2.3")), "1.2.3");
  });

  test("currentExtensionVersion falls back to 0.0.0 when absent", () => {
    assert.equal(currentExtensionVersion(fakeCtx(undefined)), "0.0.0");
    assert.equal(currentExtensionVersion(fakeCtx(42)), "0.0.0");
  });

  test("surfaceStartupFailure handles a BundledBinaryMissingError", () => {
    surfaceStartupFailure(new BundledBinaryMissingError("/nowhere"));
  });

  test("surfaceStartupFailure handles an UnsupportedPlatformError", () => {
    surfaceStartupFailure(new UnsupportedPlatformError("plan9", "arm64"));
  });

  test("surfaceStartupFailure handles a generic error", () => {
    surfaceStartupFailure(new Error("boom"));
  });

  test("revealActiveBinary with both resolved", () => {
    revealActiveBinary(
      {
        kind: "lsp",
        componentId: "deslop-lsp",
        source: "bundled",
        path: "/tmp/lsp",
        version: TEST_BINARY_VERSION,
      },
      {
        kind: "mcp",
        componentId: MCP_COMPONENT_ID,
        source: "bundled",
        path: "/tmp/mcp",
        version: TEST_BINARY_VERSION,
      },
    );
  });

  test("revealActiveBinary handles a missing mcp binary", () => {
    revealActiveBinary(
      {
        kind: "lsp",
        componentId: "deslop-lsp",
        source: "env-dir",
        path: "/tmp/lsp",
        version: TEST_BINARY_VERSION,
      },
      undefined,
    );
  });

  test("revealActiveBinary handles a missing lsp binary", () => {
    revealActiveBinary(undefined, undefined);
  });

  test("tryResolveOptional swallows failure and returns undefined", () => {
    const saved = { ...process.env };
    delete process.env["DESLOP_BINARY_DIR"];
    process.env["PATH"] = "/nope";
    try {
      const result = tryResolveOptional("/nonexistent/extension", "mcp", optionalManifest());
      assert.equal(result, undefined);
    } finally {
      process.env = saved;
    }
  });

  test("buildServerArgs keeps issue #83 legacy flags out of fresh VSIX sessions", async () => {
    await setEmbeddingConfig({ mode: "off" });
    const args = buildServerArgs("/tmp/deslop-workspace", false);
    assert.deepEqual(args, [TEST_WORKSPACE_ROOT]);
    assertNoLegacyLspFlags(args);
  });

  test("buildServerArgs keeps issue #83 legacy flags out of debug VSIX sessions", async () => {
    await setEmbeddingConfig({ mode: "auto" });
    const args = buildServerArgs("/tmp/deslop-workspace", true);
    assert.deepEqual(args, [TEST_WORKSPACE_ROOT, "--debug"]);
    assertNoLegacyLspFlags(args);
  });

  test("buildServerArgs forwards issue #28 LSP throttle settings", async () => {
    const cfg = vscode.workspace.getConfiguration(DESLOP_CONFIGURATION_NAMESPACE);
    await cfg.update("lsp.workerThreads", 2, vscode.ConfigurationTarget.Global);
    await cfg.update("lsp.nice", 5, vscode.ConfigurationTarget.Global);
    try {
      const args = buildServerArgs("/tmp/deslop-workspace", false);
      assert.deepEqual(args, [
        TEST_WORKSPACE_ROOT,
        "--worker-threads",
        "2",
        "--nice",
        "5",
      ]);
      assertNoLegacyLspFlags(args);
    } finally {
      await cfg.update("lsp.workerThreads", 0, vscode.ConfigurationTarget.Global);
      await cfg.update("lsp.nice", 0, vscode.ConfigurationTarget.Global);
    }
  });

  test("wireNotifications registers handlers without throwing", () => {
    const { client, registered } = notifyingClient();
    wireNotifications(client, new ReportStore());
    assert.ok(registered("deslop/reportChanged"));
    assert.ok(registered("deslop/analysisState"));
    assert.ok(registered("deslop/embeddingProgress"));
  });

  test("syncEmbeddingSettingsToLsp forwards shared workspace settings", async () => {
    await setEmbeddingConfig({ mode: "auto" });
    const { calls, client } = recordingClient(() => null);
    const store = new ReportStore();
    await syncEmbeddingSettingsToLsp(store, () => client);
    assert.deepEqual(calls, [
      {
        method: "deslop/embeddingSetModel",
        params: {
          provider_id: OLLAMA_PROVIDER_ID,
          model_id: DEFAULT_EMBEDDING_MODEL,
          endpoint: DEFAULT_EMBEDDING_ENDPOINT,
        },
      },
    ]);
    assert.equal(store.current.pendingEmbeddingModel, DEFAULT_EMBEDDING_MODEL);
  });

  test("wireNotifications embeddingProgress handler pushes the payload into the store", () => {
    const { client, notify } = notifyingClient();
    const store = new ReportStore();
    wireNotifications(client, store);
    notify("deslop/embeddingProgress", {
      phase: "starting",
      provider_id: OLLAMA_PROVIDER_ID,
      model_id: DEFAULT_EMBEDDING_MODEL,
      done: 0,
      total: 100,
    });
    assert.equal(store.current.embeddingProgress?.total, 100);
    notify("deslop/embeddingProgress", {
      phase: "complete",
      provider_id: OLLAMA_PROVIDER_ID,
      model_id: DEFAULT_EMBEDDING_MODEL,
      done: 100,
      total: 100,
    });
    // After complete, the store clears the progress so the Session panel
    // falls back to the fresh report.
    assert.equal(store.current.embeddingProgress, null);
  });

  test("wireNotifications embeddingProgress complete refreshes the report", async () => {
    const { calls, client, notify } = notifyingClient(() =>
      emptyReport({
        tool_version: "v",
        files_analysed: 7,
        metrics: repoMetrics(),
        embedding_provenance: {
          provider_id: "ollama",
          model_id: "nomic-embed-text",
          model_version: "test",
          dimensions: 768,
          attempted_subtrees: 1,
          succeeded_subtrees: 1,
          indexed_subtrees: 1,
          failed_subtrees: 0,
        },
      }),
    );
    const store = new ReportStore();
    const schedule = wireNotifications(client, store);
    notify("deslop/embeddingProgress", {
      phase: "complete",
      provider_id: OLLAMA_PROVIDER_ID,
      model_id: DEFAULT_EMBEDDING_MODEL,
      done: 1,
      total: 1,
    });
    // The refresh runs on the serialised queue; awaiting the schedule is the
    // deterministic completion point (no microtask counting, no timers).
    await schedule.settled();
    assert.ok(calls.some((call) => call.method === "deslop/reportGet"));
    assert.equal(store.current.report?.files_analysed, 7);
  });

  test("wireNotifications analysisState handler updates lifecycle and ignores malformed payloads without throwing", () => {
    const { client, notify } = notifyingClient();
    const store = new ReportStore();
    wireNotifications(client, store);
    notify("deslop/analysisState", "running");
    assert.deepEqual(store.current.lifecycle, { kind: "starting" });
    notify("deslop/analysisState", {
      state: "running",
      started_at_ms: 1,
      pass: "full_scan",
      changed_files: undefined,
    });
    assert.deepEqual(store.current.lifecycle, { kind: "fullScan" });
    notify("deslop/analysisState", {
      state: "running",
      started_at_ms: 2,
      pass: "update",
      changed_files: 1,
    });
    assert.deepEqual(store.current.lifecycle, { kind: "updating", changedFiles: 1 });
  });

  test("extension registers notification handlers before client.start() ([VSIX-SCAN-STATE-UPDATING])", () => {
    const source = parseTypeScriptSource(extensionPath("src/extension.ts"), ts.ScriptKind.TS);
    const wireCalls = descendants(
      source,
      (node): node is ts.CallExpression =>
        ts.isCallExpression(node) &&
        ts.isIdentifier(node.expression) &&
        node.expression.text === "wireNotifications",
    );
    const startCalls = descendants(
      source,
      (node): node is ts.CallExpression =>
        ts.isCallExpression(node) &&
        ts.isPropertyAccessExpression(node.expression) &&
        node.expression.name.text === "start" &&
        ts.isIdentifier(node.expression.expression) &&
        node.expression.expression.text === "client",
    );
    const [wireCall] = wireCalls;
    const [startCall] = startCalls;
    assert.ok(wireCall, "activate must wire LSP notifications");
    assert.ok(startCall, "activate must start the LSP client");
    assert.ok(
      wireCall.getStart(source) < startCall.getStart(source),
      "deslop/analysisState must be registered before client.start() so the first state is never missed",
    );
  });

  test("seedInitialReport stores the returned snapshot", async () => {
    const client = respondingClient(() => emptyReport({
          tool_version: "v",
          files_analysed: 2,
          metrics: repoMetrics(),
        }));
    const store = new ReportStore();
    await seedInitialReport(client, store);
    assert.equal(store.current.report?.files_analysed, 2);
  });

  test("seedInitialReport swallows a rejected request", async () => {
    const client = rejectingClient("no backend");
    await seedInitialReport(client, new ReportStore());
  });

  test("resolveWorkspaceRoot returns the fsPath of the first workspace folder when present", () => {
    // Under the test runner the workspace always points at the csharp-small
    // fixture (configured via DESLOP_TEST_FIXTURE / vscode-test.mjs), so
    // resolveWorkspaceRoot must hand back that directory's fsPath.
    const folders = vscode.workspace.workspaceFolders;
    assert.ok(
      folders && folders.length > 0,
      "vscode-test runner must open a workspace folder — resolveWorkspaceRoot cannot be exercised otherwise",
    );
    const first = folders[0];
    assert.ok(first, "workspaceFolders[0] must exist");
    assert.equal(resolveWorkspaceRoot(), first.uri.fsPath);
  });
});

function optionalManifest() {
  return {
    manifestVersion: 1,
    product: { id: DESLOP_CONFIGURATION_NAMESPACE, version: "0.1.0" },
    components: [
      {
        id: MCP_COMPONENT_ID,
        kind: "mcp",
        language: "rust",
        binaryName: MCP_COMPONENT_ID,
        expectedVersion: "0.1.0",
        bundled: { bundlePath: "bin/${platform}/${binaryName}${exe}" },
        required: true,
      },
    ],
    hosts: {},
  };
}

suite("report-ready context key", () => {
  const TYPED_VERSIONS = [2, 3, 4, 5, 6];
  const EDITED_FILE = "/workspace/Edited.cs";

  test("[VSIX-STATE-DIRTY] is set once per change, never per keystroke", () => {
    const store = new ReportStore();
    const sent: boolean[] = [];
    const stop = watchReportReadyContext(store, (ready) => sent.push(ready));
    assert.deepEqual(sent, [false], "the key is seeded once at activation");

    for (const version of TYPED_VERSIONS) store.markFileDirty(EDITED_FILE, version);
    assert.deepEqual(sent, [false], "typing changes no report, so nothing is re-sent");

    store.setSnapshot(emptyReport(), 1);
    assert.deepEqual(sent, [false, true], "the first report flips the key once");

    for (const version of TYPED_VERSIONS) store.markFileDirty(EDITED_FILE, version);
    store.clearFileDirty(EDITED_FILE);
    store.setSnapshot(emptyReport(), 2);
    assert.deepEqual(sent, [false, true], "edits and later generations leave a ready report ready");

    stop();
    store.dispose();
  });
});
