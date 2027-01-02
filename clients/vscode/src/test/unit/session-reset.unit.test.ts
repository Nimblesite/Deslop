// Unit: LSP session restart resets the report store ([VSIX-STATE]).
// vscode-languageclient auto-restarts a crashed server, and generations
// count per server session. Without a reset, a store at generation 100
// rejects the restarted server's generation-1 snapshot through the
// rollback guard and pins the dead session's findings on every surface.
// Runs under vscode-test so the transitive `vscode` module resolves.

import * as assert from "node:assert/strict";
import { LanguageClient, State } from "vscode-languageclient/node";
import { ReportStore } from "../../reportStore";
import { refreshAfterChange, wireSessionReset } from "../../notifications";
import { Report, ReportCluster } from "../../types/report";
import { emptyReport, repoMetrics } from "./report.helpers";
import { occurrence, wireCluster } from "../cluster.helpers";

type StateChange = { oldState: State; newState: State };

/** A fake client exposing only the state-change feed the wiring consumes. */
function fakeClient(): { client: LanguageClient; fire: (change: StateChange) => void } {
  let handler: ((change: StateChange) => void) | undefined;
  const client = {
    onDidChangeState: (cb: (change: StateChange) => void) => {
      handler = cb;
      return { dispose: () => (handler = undefined) };
    },
  } as unknown as LanguageClient;
  return {
    client,
    fire: (change) => handler?.(change),
  };
}

function wiredSession() {
  const store = new ReportStore();
  const { client, fire } = fakeClient();
  wireSessionReset(client, store);
  return { store, fire };
}

function cluster(id: string, path: string): ReportCluster {
  return wireCluster({
    id,
    mass: 10,
    canonical_node_count: 40,
    occurrences: [occurrence(path, 0, 10), occurrence(path, 20, 30)],
  });
}

function report(clusterId: string, path: string): Report {
  return emptyReport({
    tool_version: "tool-v1",
    files_analysed: 1,
    files_skipped: [],
    files_misread: [],
    metrics: repoMetrics({
      analysed_loc: 100,
      duplicated_loc: 10,
      duplication_percent: 10,
      clusters_total: 1,
      duplicated_files: 1,
    }),
    clusters: [cluster(clusterId, path)],
  });
}

function assertNewSessionAccepted(store: ReportStore, message: string): void {
  assert.equal(store.setSnapshot(report("new-server", "new.cs"), 1), true, message);
  assert.equal(store.current.generation, 1);
  assert.equal(store.current.report?.clusters[0]?.id, "new-server");
}

const running: StateChange = { oldState: State.Starting, newState: State.Running };
const stopped: StateChange = { oldState: State.Running, newState: State.Stopped };
const starting: StateChange = { oldState: State.Stopped, newState: State.Starting };

function seedSnapshot(store: ReportStore, clusterId: string, file: string, generation: number): void {
  assert.equal(store.setSnapshot(report(clusterId, file), generation), true);
}

function assertStoredHead(store: ReportStore, clusterId: string, generation: number, message?: string): void {
  assert.equal(store.current.report?.clusters[0]?.id, clusterId, message);
  assert.equal(store.current.generation, generation);
}

suite("session reset on LSP restart", () => {
  test("a restarted session's generation-1 snapshot replaces the old generation-100 report", () => {
    const { store, fire } = wiredSession();

    fire(running); // initial session
    seedSnapshot(store, "old-server", "old.cs", 100);
    assertStoredHead(store, "old-server", 100);
    const revisionBefore = store.current.revision;

    // Pre-fix behaviour pinned by contradiction: without the reset the
    // rollback guard rejects the new session's snapshot outright.
    fire(stopped);
    fire(starting);
    fire(running); // auto-restart → second session

    assert.equal(store.current.report, null, "old report must be cleared on restart");
    assert.equal(store.current.generation, 0, "generation must restart with the session");
    assert.equal(store.current.retractedClusters.size, 0, "retraction ledger must clear");
    assert.equal(
      store.current.lifecycle.kind,
      "starting",
      "restart returns to starting until the new server announces its pass kind ([VSIX-SCAN-STATE-UPDATING])",
    );
    assert.equal(store.current.pendingEmbeddingModel, null);
    assert.equal(store.current.embeddingProgress, null);
    assert.equal(
      store.current.revision,
      revisionBefore + 1,
      "revision must advance (never rewind) so in-flight probes go stale",
    );

    assertNewSessionAccepted(store, "the new session's generation-1 snapshot must be accepted");
    assert.equal(
      store.current.lifecycle.kind,
      "starting",
      "landing a snapshot alone must not settle lifecycle ([VSIX-SCAN-STATE])",
    );
    store.setLifecycle({ kind: "ready" });
    const restored = store.current;
    assert.equal(restored.lifecycle.kind, "ready");
  });

  test("the initial Running transition does not clobber the activation-seeded store", () => {
    const { store, fire } = wiredSession();

    seedSnapshot(store, "seeded", "seed.cs", 3);
    fire(running); // first session — no reset

    assertStoredHead(store, "seeded", 3);
  });

  test("Stopped and Starting transitions alone never reset the store", () => {
    const { store, fire } = wiredSession();

    fire(running);
    seedSnapshot(store, "held", "held.cs", 7);
    fire(stopped);
    fire(starting);

    assertStoredHead(
      store,
      "held",
      7,
      "a stopped server still shows the last report until the new session is Running",
    );
  });

  test("an in-flight old-session refresh resolving after the reset is inert", async () => {
    const store = new ReportStore();
    // A deferred client: the refresh's snapshot request stays pending until
    // the test settles it — after the restart reset — mimicking a dead
    // session answering late.
    let settleSnapshot: ((snapshot: Report) => void) | undefined;
    const client = {
      sendRequest: (name: string) => {
        if (name === "deslop/reportDelta") return Promise.resolve(null);
        return new Promise<Report>((resolvePromise) => {
          settleSnapshot = resolvePromise;
        });
      },
    } as unknown as LanguageClient;

    const inflight = refreshAfterChange(client, store, {
      generation: 100,
      summary: { clusters_added: 0, clusters_removed: 0, clusters_updated: 0,
    literal_findings_added: 0,
    literal_findings_removed: 0,
    literal_findings_updated: 0, worst_mass: 0 },
    });
    // Flush microtasks (no timers) until the delta await settles and the
    // snapshot request is dispatched — in the OLD session.
    for (let flushes = 0; flushes < 10 && !settleSnapshot; flushes += 1) await Promise.resolve();
    assert.ok(settleSnapshot, "the refresh must have dispatched its snapshot request");
    // The server restarts while the old session's answer is still pending.
    store.resetForNewSession();
    settleSnapshot?.(report("old-server", "old.cs"));
    await inflight;

    assert.equal(
      store.current.report,
      null,
      "the dead session's generation-100 snapshot must not land after the reset",
    );
    assert.equal(store.current.generation, 0, "the store stays at the new session's baseline");

    assertNewSessionAccepted(store, "the new session's generation-1 snapshot must still be accepted");
  });

  test("disposing the wiring stops restart transitions from resetting", () => {
    const store = new ReportStore();
    const { client, fire } = fakeClient();
    const wiring = wireSessionReset(client, store);

    fire(running);
    seedSnapshot(store, "kept", "kept.cs", 5);
    wiring.dispose();
    fire(stopped);
    fire(running);

    assertStoredHead(store, "kept", 5);
  });
});
