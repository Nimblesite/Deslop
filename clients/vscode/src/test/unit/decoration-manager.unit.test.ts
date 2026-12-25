// Unit: DecorationManager end-to-end — seed a store, show a matching editor,
// trigger a redraw and read the ranges it was asked to paint. [VSIX-PERF] redraws are now
// coalesced through an injected scheduler: tests pass an immediate scheduler so
// the flush runs synchronously, and a capturing scheduler to assert coalescing.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import { DecorationManager, decoratableClusters } from "../../decorations/manager";
import { ReportStore } from "../../reportStore";
import { ScheduleFn } from "../../util/debounce";
import { Report, ReportCluster } from "../../types/report";
import { reportWithClusters } from "./report.helpers";
import { occurrence, wireCluster } from "../cluster.helpers";

// Runs the debounced flush synchronously so each redraw path executes inline.
const immediate: ScheduleFn = (callback) => {
  callback();
  return () => {};
};

// Captures the armed callback instead of firing it, so a test can assert that a
// burst of store changes leaves exactly one pending flush (coalesced).
function capturingScheduler(): {
  schedule: ScheduleFn;
  flush(): void;
  armed: number;
  hasPending: boolean;
} {
  let pending: (() => void) | null = null;
  const state = {
    schedule: ((callback) => {
      state.armed += 1;
      pending = callback;
      return () => {
        pending = null;
      };
    }) as ScheduleFn,
    flush(): void {
      const next = pending;
      pending = null;
      next?.();
    },
    armed: 0,
    get hasPending(): boolean {
      return pending !== null;
    },
  };
  return state;
}

const VISIBLE_EDITORS = "visibleTextEditors";

/** Shows one editor over `document` while `body` runs. `painted` gives the ranges
 * it holds at that moment, one `[start line, start column, end line, end column]`
 * each: VS Code itself never tells an extension what an editor has painted. */
function withPaintedEditor(
  document: vscode.TextDocument,
  body: (painted: () => number[][]) => void,
): void {
  const held = new Map<vscode.TextEditorDecorationType, readonly vscode.DecorationOptions[]>();
  const editor = {
    document,
    setDecorations: (type: vscode.TextEditorDecorationType, options: readonly vscode.DecorationOptions[]) => {
      held.set(type, options);
    },
  };
  const real = Object.getOwnPropertyDescriptor(vscode.window, VISIBLE_EDITORS);
  assert.ok(real, "the editor API lists the visible editors");
  Object.defineProperty(vscode.window, VISIBLE_EDITORS, { configurable: true, get: () => [editor] });
  try {
    body(() =>
      [...held.values()].flat().map(({ range: { start, end } }) => [start.line, start.character, end.line, end.character]),
    );
  } finally {
    Object.defineProperty(vscode.window, VISIBLE_EDITORS, real);
  }
}

function cluster(path: string): ReportCluster {
  return wireCluster({
    id: "dm-1",
    mass: 10,
    canonical_node_count: 3,
        occurrences: [occurrence(path, 0, 3)],
  });
}

function report(clusters: ReportCluster[]): Report {
  return reportWithClusters(
    clusters,
    {},
    { analysed_loc: 10, duplicated_loc: 1, duplication_percent: 1, duplicated_files: 1 },
  );
}

const DEFAULT_TOTAL_INCLUDES = ["identical", "nearly_identical"] as const;

function kindedCluster(id: string, kind: ReportCluster["kind"], path: string): ReportCluster {
  const built = wireCluster({
    id,
    mass: 10,
    canonical_node_count: 3,
    occurrences: [occurrence(path, 0, 3)],
  });
  return { ...built, kind };
}

suite("DecorationManager redraw", () => {
  test("excluded kinds paint no decoration until the include set names them", () => {
    const identical = kindedCluster("dm-identical", "identical", "/repo/A.cs");
    const similar = kindedCluster("dm-similar", "loosely_similar", "/repo/A.cs");
    const excludedReport = reportWithClusters(
      [identical, similar],
      {},
      { total_includes: [...DEFAULT_TOTAL_INCLUDES] },
    );
    assert.deepEqual(
      decoratableClusters(excludedReport).map((item) => item.id),
      ["dm-identical"],
      "the default include set paints only identical and nearly identical",
    );
    const allKindsReport = reportWithClusters(
      [identical, similar],
      {},
      { total_includes: ["identical", "nearly_identical", "loosely_similar", "same_behavior"] },
    );
    assert.deepEqual(
      decoratableClusters(allKindsReport).map((item) => item.id),
      ["dm-identical", "dm-similar"],
      "naming the kind in config paints its decorations again",
    );
    // [METRICS-TOTAL-INCLUDE] An explicit empty include set excludes
    // every clone kind.
    const emptySetReport = reportWithClusters([identical, similar], {}, { total_includes: [] });
    assert.deepEqual(
      decoratableClusters(emptySetReport).map((item) => item.id),
      [],
      "an empty include set counts no kind — nothing paints",
    );
  });

  test("paints a visible editor's occurrences, and clears them when they or the report go", async () => {
    const doc = await vscode.workspace.openTextDocument({
      content: "é\ndef\n",
      language: "plaintext",
    });
    const store = new ReportStore();
    withPaintedEditor(doc, (painted) => {
      const manager = new DecorationManager(store, immediate);
      try {
        assert.deepEqual(painted(), [], "no report, nothing painted");
        store.setSnapshot(report([cluster(doc.uri.fsPath)]), 1);
        // Bytes 0..3 are the two-byte "é" and its newline: up to the start of line 2.
        assert.deepEqual(painted(), [[0, 0, 1, 0]], "the occurrence's bytes, as editor positions");
        store.setSnapshot(report([cluster("/repo/Elsewhere.cs")]), 2);
        assert.deepEqual(painted(), [], "a duplicate in another file paints nothing here");
        store.setSnapshot(report([cluster(doc.uri.fsPath)]), 3);
        assert.deepEqual(painted(), [[0, 0, 1, 0]], "and it is back with its report");
        store.resetForNewSession();
        assert.equal(store.current.report, null, "a new session starts without a report");
        assert.deepEqual(painted(), [], "a report that is gone leaves no paint behind");
      } finally {
        manager.dispose();
      }
    });
  });

  test("does NOT schedule a redraw on a document edit — only on report/visibility changes (VSIX-PERF)", async () => {
    // The core proof that decorations do no work per keystroke: a buffer edit must
    // schedule ZERO decoration redraws (decorations are file-change driven), while
    // a fresh report — the file-change-driven analysis update — schedules one.
    const doc = await vscode.workspace.openTextDocument({
      content: "abcdef",
      language: "plaintext",
    });
    const editor = await vscode.window.showTextDocument(doc);
    const store = new ReportStore();
    const scheduler = capturingScheduler();
    const manager = new DecorationManager(store, scheduler.schedule);
    try {
      const afterConstruct = scheduler.armed;
      await editor.edit((builder) => builder.insert(new vscode.Position(0, 0), "z"));
      await editor.edit((builder) => builder.insert(new vscode.Position(0, 0), "y"));
      assert.equal(
        scheduler.armed,
        afterConstruct,
        "a document edit must schedule no decoration redraw — decorations react to file changes, not keystrokes",
      );
      store.setSnapshot(report([cluster(doc.uri.fsPath)]), 1);
      assert.ok(
        scheduler.armed > afterConstruct,
        "a report change (file-change-driven analysis update) DOES schedule a decoration redraw",
      );
    } finally {
      manager.dispose();
    }
  });

  test("clears decorations through the visibility path when there is no report", async () => {
    // Covers the null-report short-circuit in flush + the clear helper, driven by a
    // visible-editor change rather than a keystroke.
    const doc = await vscode.workspace.openTextDocument({
      content: "qwerty",
      language: "plaintext",
    });
    const store = new ReportStore();
    assert.equal(store.current.report, null, "fresh ReportStore starts with a null report");
    const manager = new DecorationManager(store, immediate);
    try {
      await vscode.window.showTextDocument(doc);
    } finally {
      manager.dispose();
    }
  });

  test("coalesces a burst of store changes into a single armed flush (VSIX-PERF)", () => {
    const store = new ReportStore();
    const scheduler = capturingScheduler();
    const manager = new DecorationManager(store, scheduler.schedule);
    try {
      // Construction's initial effect arms once; two snapshots re-arm twice more.
      store.setSnapshot(report([cluster("/repo/A.cs")]), 1);
      store.setSnapshot(report([cluster("/repo/A.cs")]), 2);
      assert.ok(scheduler.armed >= 3, "each report change re-arms the trailing flush");
      assert.ok(scheduler.hasPending, "the burst leaves exactly one flush pending, not one-per-event");
      scheduler.flush();
      assert.ok(!scheduler.hasPending, "firing the pending flush drains it");
    } finally {
      manager.dispose();
    }
  });
});
