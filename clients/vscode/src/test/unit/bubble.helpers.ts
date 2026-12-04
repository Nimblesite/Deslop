import { FIXTURE_ROUTING } from "../cluster.helpers";
// Shared live-surface test scaffolding: a decoration-capturing editor and
// a signal-explicit cluster builder. Every bubble suite asserts against
// the same rendered strings instead of restating the harness.

import * as assert from "node:assert/strict";
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";
import { BudgetScheduler, LiveBubble } from "../../bubble/live";
import { ReportStore } from "../../reportStore";
import { kindTitle, Report, ReportCluster } from "../../types/report";
import { repoMetrics, reportWithClusters } from "./report.helpers";
import { FIXTURE_KIND, occurrence, wireCluster } from "../cluster.helpers";

/** The verdict every bubble surface renders for a fixture cluster: the
 * title of its clone kind ([CLONE-KIND-LABELS], [VSIX-LIVE-BUBBLE]). */
export const FIXTURE_KIND_TITLE = kindTitle(FIXTURE_KIND);

export interface ClusterFixtureOptions {
  /** The engine's global worst-first rank, when the suite stages more
   * than one candidate and pins which wins. */
  rank?: number;
  occurrenceTotal?: number;
}

const FIXTURE_TEN = 10;
export const DEFAULT_BUBBLE_CLUSTER_MASS = FIXTURE_TEN;
export const PRIMARY_BUBBLE_CLUSTER_ID = "c-a";
const FIXTURE_OCCURRENCE_END_BYTE = FIXTURE_TEN;
const FIXTURE_ANALYSED_LOC = FIXTURE_TEN;
const FIXTURE_LINE_LENGTH = FIXTURE_TEN;
const EXECUTE_INLAY_HINT_PROVIDER = "vscode.executeInlayHintProvider";
/** The primary cluster's occurrence count as the bubble prints it. */
const REFRESHED_OCCURRENCE_COUNT = /×\s*5/;
/** The pair-signal bar glyphs no cluster surface may render. */
const SIGNAL_BAR_GLYPHS = /[▁▂▃▄▅▆▇█]/u;

/** Query the real editor surface through one shared command boundary. */
export async function queryBubbleInlayHints(doc: vscode.TextDocument, range: vscode.Range) {
  return await vscode.commands.executeCommand<vscode.InlayHint[]>(EXECUTE_INLAY_HINT_PROVIDER, doc.uri, range);
}

// Builds a two-occurrence cluster carrying only cluster-owned facts:
// rank, mass, and the occurrence count. Admission is the engine's
// rank-band decision; pair signals never ride on a cluster
// ([FACET-MODEL]).
export function bubbleCluster(
  id: string,
  mass: number,
  options: ClusterFixtureOptions = {},
): ReportCluster {
  const total = options.occurrenceTotal ?? 2;
  return wireCluster({
    id,
    rank: options.rank ?? 1,
    mass,
    occurrences: [
      occurrence("/tmp/A.cs", 0, FIXTURE_OCCURRENCE_END_BYTE),
      occurrence("/tmp/B.cs", 0, FIXTURE_OCCURRENCE_END_BYTE),
    ],
    occurrences_total: total,
    occurrence_count: total,
  });
}

// The probe-shaped cluster the live-surface suites drive renders with:
// a default whose occurrence total is only set when a test is pinning
// the report-vs-probe count contract.
export function probeCluster(
  id: string,
  mass: number,
  occurrenceTotal?: number,
): ReportCluster {
  const built = bubbleCluster(id, mass, {
    occurrenceTotal: occurrenceTotal ?? 2,
  });
  return { ...built, occurrences_total: occurrenceTotal ?? 0 };
}

// A one-cluster snapshot whose canonical entry carries five occurrences,
// so a probe claiming a different count is visibly wrong.
export function probeReport(): Report {
  return reportWithClusters(
    [probeCluster(PRIMARY_BUBBLE_CLUSTER_ID, DEFAULT_BUBBLE_CLUSTER_MASS, 5)],
    {},
    {
      analysed_loc: FIXTURE_ANALYSED_LOC,
      duplicated_loc: 2,
      duplication_percent: 20,
      duplicated_files: 2,
    },
  );
}

export function span(startChar: number): vscode.Range {
  return new vscode.Range(
    new vscode.Position(0, startChar),
    new vscode.Position(0, startChar + 4),
  );
}

export async function setBubbleMode(mode: "inline" | "ghost"): Promise<void> {
  await vscode.workspace
    .getConfiguration("deslop")
    .update("liveBubble.mode", mode, vscode.ConfigurationTarget.Workspace);
}

export interface DecorationCall {
  texts: string[];
  hovers: (vscode.MarkdownString | undefined)[];
}

export interface BubbleCapture {
  editor: vscode.TextEditor;
  calls: DecorationCall[];
  // Text of the bubble currently on screen, or undefined when cleared.
  visible(): string | undefined;
  // Hover card attached to the visible bubble, if any.
  visibleHover(): vscode.MarkdownString | undefined;
  // Every non-empty decoration text rendered so far, oldest first.
  history(): string[];
}

function decorationShape(option: unknown): {
  renderOptions?: { after?: { contentText?: string } };
  hoverMessage?: vscode.MarkdownString;
} {
  return option as {
    renderOptions?: { after?: { contentText?: string } };
    hoverMessage?: vscode.MarkdownString;
  };
}

function collect(options: readonly unknown[]): DecorationCall {
  const texts: string[] = [];
  const hovers: (vscode.MarkdownString | undefined)[] = [];
  for (const option of options) {
    const shape = decorationShape(option);
    const text = shape.renderOptions?.after?.contentText;
    if (text !== undefined) texts.push(text);
    hovers.push(shape.hoverMessage);
  }
  return { texts, hovers };
}

// `render` and `clearBubble` each touch both decoration surfaces, so the
// live state is whichever of the last two calls carried content.
function activeCall(calls: DecorationCall[]): DecorationCall {
  for (const call of calls.slice(-2)) {
    if (call.texts.length > 0) return call;
  }
  return { texts: [], hovers: [] };
}

// A single line of known content so `probe()` can compute ranges and UTF-8
// byte offsets deterministically against the capturing editor.
const FAKE_DOCUMENT_LINE = "0123456789abcdefghijklmnopqrstuvwxyz";

function fakeDocument(file: string): vscode.TextDocument {
  return {
    uri: vscode.Uri.file(file),
    version: 1,
    offsetAt: (position: vscode.Position) => position.character,
    positionAt: (offset: number) =>
      new vscode.Position(0, Math.min(offset, FAKE_DOCUMENT_LINE.length)),
    getText: (range?: vscode.Range) =>
      range
        ? FAKE_DOCUMENT_LINE.slice(range.start.character, range.end.character)
        : FAKE_DOCUMENT_LINE,
    lineAt: () => ({
      range: new vscode.Range(
        new vscode.Position(0, 0),
        new vscode.Position(0, FIXTURE_LINE_LENGTH),
      ),
    }),
  } as unknown as vscode.TextDocument;
}

// The content-change event `onEdit` hands to `probe`: an insertion of
// `text` at `startChar` on the fake document's single line.
export function editAt(
  startChar: number,
  text: string,
): vscode.TextDocumentContentChangeEvent {
  const start = new vscode.Position(0, startChar);
  return {
    range: new vscode.Range(start, start),
    rangeOffset: startChar,
    rangeLength: 0,
    text,
  };
}

export interface DeferredProbeRequest {
  params: { path: string; start_byte: number; end_byte: number };
  token: vscode.CancellationToken;
  resolve(clusters: ReportCluster[]): void;
  reject(error: Error): void;
}

// A fake LSP client whose reportForRange responses are deferred promises the
// test settles by hand — the deterministic way to stage out-of-order probe
// completions. No timers, no sleeps: the test holds each probe() promise
// and awaits it only after settling that probe's deferred response.
export function deferredProbeClient(): {
  client: LanguageClient;
  requests: DeferredProbeRequest[];
} {
  const requests: DeferredProbeRequest[] = [];
  const client = {
    sendRequest: (
      _method: string,
      params: DeferredProbeRequest["params"],
      token: vscode.CancellationToken,
    ) =>
      new Promise((resolve, reject) => {
        requests.push({ params, token, resolve, reject });
      }),
  } as unknown as LanguageClient;
  return { client, requests };
}

export async function resolveProbe(
  request: DeferredProbeRequest | undefined,
  probe: Promise<void>,
  cancellationExpected?: boolean,
  clusters: ReportCluster[] = [probeCluster(PRIMARY_BUBBLE_CLUSTER_ID, DEFAULT_BUBBLE_CLUSTER_MASS)],
): Promise<void> {
  assert.ok(request !== undefined, "probe request must exist");
  if (cancellationExpected !== undefined) {
    assert.equal(
      request.token.isCancellationRequested,
      cancellationExpected,
      `request cancellation must be ${cancellationExpected}`,
    );
  }
  request.resolve(clusters);
  await probe;
}

/**
 * The re-issued probe is answered with the primary cluster and settles: the
 * bubble this edit earned is on screen, with the clone kind verdict and the
 * report's occurrence count.
 */
export async function answerReissuedProbe(
  capture: BubbleCapture,
  request: DeferredProbeRequest | undefined,
  why: string,
  countWhy: string,
): Promise<string> {
  request?.resolve([probeCluster(PRIMARY_BUBBLE_CLUSTER_ID, DEFAULT_BUBBLE_CLUSTER_MASS)]);
  await settled();
  const rendered = capture.visible();
  assert.ok(rendered !== undefined, why);
  assert.match(rendered, new RegExp(FIXTURE_KIND_TITLE), "with the clone kind verdict");
  assert.match(rendered, REFRESHED_OCCURRENCE_COUNT, countWhy);
  return rendered;
}

export interface BubbleFixture {
  store: ReportStore;
  capture: BubbleCapture;
  bubble: LiveBubble;
}

export async function openLiveDocument(content: string): Promise<{
  doc: vscode.TextDocument;
  editor: vscode.TextEditor;
  store: ReportStore;
}> {
  const doc = await vscode.workspace.openTextDocument({
    content,
    language: "csharp",
  });
  const editor = await vscode.window.showTextDocument(doc);
  const store = new ReportStore();
  store.setSnapshot(probeReport(), 0);
  return { doc, editor, store };
}

// One assembled live-bubble rig: a store seeded with `snapshot` (pass
// null for the no-report case), the decoration capture, and the bubble
// under test, with the render mode already applied. Every live-surface
// test opens with this — the five-line preamble it replaces was the
// repo's third-worst duplication cluster.
export async function bubbleFixture(
  options: BubbleFixtureOptions = {},
): Promise<BubbleFixture> {
  const store = new ReportStore();
  const snapshot =
    options.snapshot === undefined ? probeReport() : options.snapshot;
  if (snapshot) store.setSnapshot(snapshot, options.generation ?? 0);
  await setBubbleMode(options.mode ?? "inline");
  return {
    store,
    capture: capturingEditor(),
    bubble: new LiveBubble(store, () => options.client, options.budget),
  };
}

// Asserts a bubble is on screen carrying `title`, and returns its text so
// the caller can keep asserting against the same rendered string.
/** Everything `bubbleFixture` accepts, named so `withBubble` can forward it. */
export interface BubbleFixtureOptions {
  snapshot?: Report | null;
  generation?: number;
  mode?: "inline" | "ghost";
  client?: LanguageClient;
  budget?: BudgetScheduler;
}

/** Opens a bubble fixture, hands it to `body`, and always disposes the bubble
 * and restores inline mode afterwards — the try/finally every live-bubble test
 * repeated. Cleanup runs even when an assertion fails, so a ghost-mode test can
 * no longer leak its mode into the next one. */
export async function withBubble(
  options: BubbleFixtureOptions,
  body: (fixture: BubbleFixture) => Promise<void> | void,
): Promise<void> {
  const fixture = await bubbleFixture(options);
  try {
    await body(fixture);
  } finally {
    await setBubbleMode("inline");
    fixture.bubble.dispose();
  }
}

export function assertBubbleShows(
  capture: BubbleCapture,
  title: string,
  context: string,
): string {
  const visible = capture.visible();
  assert.ok(visible !== undefined, `${context}: expected a visible bubble`);
  assert.match(
    visible ?? "",
    new RegExp(title),
    `${context}: expected the ${title} title`,
  );
  return visible ?? "";
}

/**
 * One step of a live editing journey: paints `clusters` at `startChar`
 * and returns the text on screen, failing `context` when the surface
 * stays empty ([VSIX-LIVE-BUBBLE]).
 */
export function renderStep(
  capture: BubbleCapture,
  bubble: LiveBubble,
  startChar: number,
  clusters: ReportCluster[],
  context: string,
): string {
  bubble.render(capture.editor, span(startChar), clusters);
  return assertBubbleShows(capture, FIXTURE_KIND_TITLE, context);
}

/**
 * What an inline step shows for a reported cluster ([VSIX-LIVE-BUBBLE]): `count`
 * copies, the canonical file, a hover card, and no pair signal strip
 * ([FUSED-PAIR-SIGNALS]). Returns the text on screen.
 */
export function expectInlineStep(
  capture: BubbleCapture,
  bubble: LiveBubble,
  startChar: number,
  clusters: ReportCluster[],
  context: string,
  count: number,
): string {
  const rendered = renderStep(capture, bubble, startChar, clusters, context);
  assert.doesNotMatch(rendered, SIGNAL_BAR_GLYPHS, `${context}: no signal bar glyph may ever render`);
  assert.match(rendered, occurrenceCount(count), `${context}: carries the count`);
  assert.match(rendered, /A\.cs/, `${context}: names the canonical file`);
  assert.ok(capture.visibleHover() !== undefined, `${context}: carries a hover card`);
  return rendered;
}

/** How the bubble prints a cluster's `count` copies. */
export function occurrenceCount(count: number): RegExp {
  return new RegExp(`×\\s*${count}`);
}

/**
 * The same step for a cluster the surface must not offer: paints, then
 * asserts nothing reached the screen.
 */
export function renderStepOffersNothing(
  capture: BubbleCapture,
  bubble: LiveBubble,
  startChar: number,
  clusters: ReportCluster[],
  context: string,
): void {
  bubble.render(capture.editor, span(startChar), clusters);
  assert.equal(capture.visible(), undefined, context);
}

export function renderFullConfidenceBubble(
  capture: BubbleCapture,
  bubble: LiveBubble,
  startChar: number,
  clusterId: string,
): string {
  bubble.render(capture.editor, span(startChar), [
    probeCluster(clusterId, DEFAULT_BUBBLE_CLUSTER_MASS),
  ]);
  // [VSIX-LIVE-BUBBLE] The inline surface and the hover card both carry
  // the cluster's clone kind as the verdict.
  const visible = assertBubbleShows(
    capture,
    FIXTURE_KIND_TITLE,
    `expected ${clusterId} at character ${startChar}`,
  );
  const hover = capture.visibleHover();
  assert.ok(hover !== undefined, "a rendered bubble must attach its hover card");
  assert.match(
    hover?.value ?? "",
    new RegExp(FIXTURE_KIND_TITLE),
    "the hover card must carry the clone kind title",
  );
  return visible;
}

/** One macrotask turn, so a probe continuation the store itself triggered
 * has settled before the test reads the surface. Not a wait on time: every
 * pending microtask runs first, whatever the host's speed. */
export function settled(): Promise<void> {
  return new Promise((resolve) => {
    setImmediate(resolve);
  });
}

export function retractCluster(store: ReportStore, clusterId: string): void {
  store.applyDelta({
      routing: FIXTURE_ROUTING,
    from_generation: 1,
    to_generation: 2,
    clusters_added: [],
    clusters_removed: [clusterId],
    clusters_updated: [],
    literal_findings_added: [],
    literal_findings_removed: [],
    literal_findings_updated: [],
    metrics: repoMetrics({ analysed_loc: FIXTURE_ANALYSED_LOC }),
    cache_stats: { hits: 0, misses: 0 },
    tool_version: "v2",
  });
}

export function capturingEditor(file = "/tmp/A.cs"): BubbleCapture {
  const calls: DecorationCall[] = [];
  const editor = {
    document: fakeDocument(file),
    setDecorations: (
      _type: vscode.TextEditorDecorationType,
      options: readonly unknown[],
    ) => {
      calls.push(collect(options));
    },
  } as unknown as vscode.TextEditor;
  return {
    editor,
    calls,
    visible: () => activeCall(calls).texts[0],
    visibleHover: () => activeCall(calls).hovers[0],
    history: () => calls.flatMap((call) => call.texts),
  };
}
