// Pure probe and cluster-selection helpers for the live duplication bubble
// ([VSIX-LIVE-BUBBLE]). Kept separate from `LiveBubble` lifecycle state.

import * as vscode from "vscode";

import {
  ClusterKind,
  ReportCluster,
  compareClusterRank,
  kindCountsTowardTotal,
} from "../types/report";

// [VSIX-LIVE-BUBBLE] The bubble fires only when the range belongs to a
// reported duplicate component: a probe hit that the visible report
// does not confirm has no engine verdict behind it and does not render.
// Counts come from the report's cluster, never the probe's own shape.
export function bestBubbleCluster(
  reportClusters: ReportCluster[],
  probeClusters: ReportCluster[],
  dismissedClusters: Set<string>,
  retractedClusters: ReadonlySet<string>,
  totalIncludes: readonly ClusterKind[],
): ReportCluster | undefined {
  const byId = new Map(reportClusters.map((cluster) => [cluster.id, cluster]));
  return probeClusters
    .map((cluster) => byId.get(cluster.id))
    .filter((cluster): cluster is ReportCluster => cluster !== undefined)
    .filter((cluster) => !retractedClusters.has(cluster.id))
    .filter((cluster) => !dismissedClusters.has(cluster.id))
    .filter((cluster) => kindCountsTowardTotal(cluster.kind, totalIncludes))
    // Worst first is the engine's ranking, tie-break included.
    .sort(compareClusterRank)[0];
}

// The probed range: from the edit's start through the inserted text.
export function probeRange(
  doc: vscode.TextDocument,
  change: vscode.TextDocumentContentChangeEvent,
): vscode.Range {
  const start = change.range.start;
  const end = doc.positionAt(doc.offsetAt(start) + change.text.length);
  return new vscode.Range(start, end);
}

// Wire params for deslop/reportForRange: byte offsets, because the
// LSP indexes by UTF-8 bytes while VS Code positions are UTF-16 based.
export function requestParams(
  doc: vscode.TextDocument,
  range: vscode.Range,
): { path: string; start_byte: number; end_byte: number } {
  return {
    path: doc.uri.fsPath,
    start_byte: utf8ByteOffset(doc, range.start),
    end_byte: utf8ByteOffset(doc, range.end),
  };
}

export function utf8ByteOffset(
  doc: vscode.TextDocument,
  position: vscode.Position,
): number {
  const text = doc.getText(
    new vscode.Range(new vscode.Position(0, 0), position),
  );
  return Buffer.byteLength(text, "utf8");
}
