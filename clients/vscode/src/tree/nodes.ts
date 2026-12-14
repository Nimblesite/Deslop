// Tree node classes for the Duplicate Clusters activity-bar container.
// Behavioural shape and label rules are spec'd in
// docs/specs/vsix.md under [VSIX-TOP-OFFENDERS-GROUPING],
// [VSIX-TOP-OFFENDERS-CLUSTER-MODE], [VSIX-TOP-OFFENDERS-FILE-MODE],
// and [VSIX-TOP-OFFENDERS-RANK-GLOBAL].

import * as vscode from "vscode";

import { clusterSlug } from "../clusterHover";
import { KIND_ICON, KIND_THEME_COLOR, SEVERITY_DOT } from "../design";
import { occurrenceDisplayLocation } from "../locations";
import { resolveWorkspacePath } from "../pathUtils";
import { ERROR_ICON_ID, type StatusKind } from "../scanState";
import { formatMass, formatPercent } from "../types/format";
import { languageForPath } from "../types/languages";
import { languageIconUri } from "../types/languageIcons";
import {
  ClusterKind,
  clusterSeverity,
  FileMetric,
  kindChip,
  kindTaxonomy,
  kindTitle,
  NOT_COUNTED_MARKER,
  isClone,
  INFORMATIONAL_FINDING,
  occurrenceCount,
  ReportCluster,
  ReportOccurrence,
  Severity,
} from "../types/report";
import { baseName, displayPath, representativePath } from "./paths";
import type { ThresholdStatus } from "./threshold";

/** [METRICS-TOTAL-COUNTED] Kind-group tooltip lines: every group states
 * plainly whether its lines are in the headline figure. */
const COUNTED_TOOLTIP = "Counted in the duplication total.";
const NOT_COUNTED_TOOLTIP = "Not counted in the duplication total.";

// Re-exported so existing import sites (`../tree/nodes`) keep resolving
// after the helpers moved to the cycle-free `./paths` leaf module.
export { displayPath, representativePath } from "./paths";

const TREE_ITEM_ROLE = "treeitem";
const FILE_NODE_KIND = "file";
const CANONICAL_OCCURRENCE_INDEX = 0;
const STATUS_CONTEXT_PREFIX = "deslop.status.";
const ERROR_FOREGROUND_COLOR = "errorForeground";
const REVEAL_LOG_COMMAND = "deslop.revealLog";
const REVEAL_LOG_TITLE = "Reveal Deslop log";

// [VSIX-LANGUAGE-ICONS] Use the same artwork as every webview surface.
export function languageIcon(language: string): vscode.Uri {
  return vscode.Uri.parse(languageIconUri(language));
}

export type Node =
  | ClusterNode
  | OccurrenceNode
  | FileNode
  | FolderNode
  | KindGroupNode
  | MetricsHeadlineNode
  | FolderMetricNode
  | FileMetricNode
  | SessionFieldNode
  | StatusNode;

// [CLONE-KIND-COLOR] The row icon is the cluster's clone kind: one codicon
// and one contributed theme colour per kind, from the single paint table
// in design.ts. Rank never chooses a colour. Excluded kinds render greyed out.
export function kindIcon(kind: ClusterKind, excluded = false): vscode.ThemeIcon {
  const color = excluded
    ? new vscode.ThemeColor("disabledForeground")
    : new vscode.ThemeColor(KIND_THEME_COLOR[kind]);
  return new vscode.ThemeIcon(KIND_ICON[kind], color);
}

// [VSIX-TOP-OFFENDERS-CLUSTER-ID] The bold label leads with the cluster's
// stable slug (shared with the hover bubble via `clusterSlug`) — rank #N
// is volatile (re-numbered on every snapshot) and would mislead humans
// and AI consumers if it took the id slot.
// [VSIX-TOP-OFFENDERS-CLUSTER-MODE] / [VSIX-TOP-OFFENDERS-FILE-MODE]
// File mode passes `file: undefined` so the redundant `· <file>`
// suffix is dropped under a parent FileNode; cluster mode passes the
// display path. Tooltip is built separately and stays mode-invariant.
// [CLONE-KIND-LABELS] The title names the category; the glyph shows diagnostic severity.

export function clusterRowLabel(args: {
  slug: string;
  severity: Severity;
  kind: ClusterKind;
  file?: string;
}): string {
  // [VSIX-CLONE-TYPE-CHIP] Native tree labels cannot paint a pill, so delimit the same taxonomy.
  const head = `${args.slug} [${kindChip(args.kind)}] ${SEVERITY_DOT[args.severity]} ${kindTitle(args.kind)}`;
  return args.file ? `${head} · ${args.file}` : head;
}

export interface ClusterNodeOptions {
  showFile?: boolean;
  excluded?: boolean;
}

export class ClusterNode extends vscode.TreeItem {
  /** The engine's global worst-first rank for this cluster
   * ([VSIX-TOP-OFFENDERS-RANK-GLOBAL]). Read off the wire, never
   * re-numbered from this row's position in the tree. */
  readonly rank: number;

  constructor(
    readonly cluster: ReportCluster,
    options: ClusterNodeOptions = {},
  ) {
    const filePath = representativePath(cluster);
    const fileLabel = displayPath(filePath);
    const showFile = options.showFile ?? true;
    const excluded = options.excluded ?? false;
    const slug = clusterSlug(cluster);
    const severity = clusterSeverity(cluster);
    const kind = cluster.kind;
    const title = kindTitle(kind);
    const labelArgs = showFile ? { slug, severity, kind, file: fileLabel } : { slug, severity, kind };
    super(clusterRowLabel(labelArgs), vscode.TreeItemCollapsibleState.Collapsed);
    const rank = cluster.rank;
    this.rank = rank;
    const baseDesc = isClone(cluster) ? `rank #${rank} · ${occurrenceCount(cluster)} copies` : INFORMATIONAL_FINDING;
    this.description = excluded ? `${baseDesc} · ${NOT_COUNTED_MARKER}` : baseDesc;
    this.contextValue =
      occurrenceCount(cluster) > 1 ? "deslop.clusterComparable" : "deslop.clusterSingle";
    this.iconPath = kindIcon(kind, excluded);
    this.accessibilityInformation = {
      label: `${kindChip(kind)}, ${title} in ${fileLabel}, cluster ${cluster.id}, ${this.description}`,
      role: TREE_ITEM_ROLE,
    };
    // Tooltip is the AI-scrapable hover surface and stays mode-invariant
    // — always carries the full file path. [VSIX-TOP-OFFENDERS-FILE-MODE]
    this.tooltip = new vscode.MarkdownString(
      `**${title}** (${kindTaxonomy(kind)})\n\n` +
        `file: \`${filePath}\`\n\n` +
        (isClone(cluster) ? `rank #${rank} · mass: \`${formatMass(cluster.mass)}\` · nodes: \`${cluster.canonical_node_count}\` · copies: \`${occurrenceCount(cluster)}\`\n\n` : `${INFORMATIONAL_FINDING}\n\n`) +
        `cluster id: \`${cluster.id}\``,
    );
    this.command = {
      command: "deslop.openCluster",
      title: "Open cluster",
      arguments: [cluster.id],
    };
  }
}

export class OccurrenceNode extends vscode.TreeItem {
  constructor(
    readonly occurrence: ReportOccurrence,
    parentCluster?: ReportCluster,
    parentRank?: number,
    occurrenceIndex?: number,
    canonicalOccurrence: ReportOccurrence | null = parentCluster?.occurrences[CANONICAL_OCCURRENCE_INDEX] ?? null,
  ) {
    const location = occurrenceDisplayLocation(occurrence);
    super(location?.label ?? occurrence.path, vscode.TreeItemCollapsibleState.None);
    this.iconPath = languageIcon(languageForPath(occurrence.path, occurrence.language));
    if (location) this.description = location.description;
    this.contextValue =
      parentCluster !== undefined && occurrence === canonicalOccurrence
        ? "deslop.occurrenceCanonical"
        : "deslop.occurrence";
    if (parentCluster !== undefined && occurrenceIndex !== undefined) {
      const total = occurrenceCount(parentCluster);
      const rankText = isClone(parentCluster) && parentRank !== undefined ? `rank #${parentRank} · ` : "";
      this.tooltip = new vscode.MarkdownString(
        `**${rankText}${kindTitle(parentCluster.kind)}** · occurrence ${occurrenceIndex + 1} of ${total}`,
      );
    }
    this.command = {
      command: "deslop.openOccurrence",
      title: location?.commandTitle ?? "Open occurrence",
      arguments: [occurrence],
    };
  }
}

// [VSIX-TOP-OFFENDERS-FILE-MODE] Top-level row in file mode. The caller
// passes the mass of the file's worst cluster — the engine's figure,
// read off the lowest-ranked member — so "impact at a glance" matches
// the sort key without any mass being recomputed here.
export class FileNode extends vscode.TreeItem {
  constructor(
    readonly filePath: string,
    readonly clusters: ReportCluster[],
    worstMass: number,
  ) {
    const label = displayPath(filePath);
    const clusterCount = clusters.length;
    const noun = clusterCount === 1 ? "cluster" : "clusters";
    const hasClones = clusters.some(isClone);
    super(`${label} · ${clusterCount} ${noun}`, vscode.TreeItemCollapsibleState.Collapsed);
    this.description = hasClones ? `worst mass ${formatMass(worstMass)}` : INFORMATIONAL_FINDING;
    this.contextValue = "deslop.fileGroup";
    this.iconPath = languageIcon(languageForPath(filePath, clusters.flatMap(cluster => cluster.occurrences).find(occurrence => occurrence.path === filePath)?.language));
    this.tooltip = hasClones ? pathRollupTooltip(filePath, `${clusterCount} ${noun}`, worstMass) : new vscode.MarkdownString(INFORMATIONAL_FINDING);
    this.accessibilityInformation = {
      label: `${label}, ${clusterCount} ${noun}. ${hasClones ? "" : INFORMATIONAL_FINDING}`,
      role: TREE_ITEM_ROLE,
    };
  }
}

// [VSIX-TOP-OFFENDERS-FILE-MODE] The tooltip both path-keyed rollup rows
// render: the path on its own line, then a one-line summary ending in the
// row's worst mass. One function so a file row and a folder row can never
// drift into describing the same figure two different ways.
function pathRollupTooltip(
  rowPath: string,
  summary: string,
  worstMass: number,
): vscode.MarkdownString {
  return new vscode.MarkdownString(
    `\`${rowPath}\`\n\n${summary} · worst mass \`${formatMass(worstMass)}\``,
  );
}

// Shared group-row machinery for the kind grouping axis: file-mode kind
// sections and kind roots render through this one base.
// Display-only: clusters carry the navigation command; the group row
// carries the shared label and live count.
export class GroupNode extends vscode.TreeItem {
  constructor(
    title: string,
    readonly clusters: ReportCluster[],
    contextValue: string,
    /** Whether child cluster rows show their file suffix — true when
     * the group is a root (no file ancestor implies the file). */
    readonly showFileInChildren: boolean,
    icon?: vscode.ThemeIcon | vscode.Uri,
    collapsibleState: vscode.TreeItemCollapsibleState = vscode.TreeItemCollapsibleState.Expanded,
  ) {
    super(`${title} (${clusters.length})`, collapsibleState);
    this.contextValue = contextValue;
    if (icon) this.iconPath = icon;
    this.accessibilityInformation = {
      label: `${title}, ${clusters.length} clusters`,
      role: TREE_ITEM_ROLE,
    };
  }
}

// [VSIX-TOP-OFFENDERS-FILE-MODE] Kind section under a FileNode, and kind
// root in kind grouping mode ([FACET-GROUP-BY-KIND]) — one node for both
// axes, titled and coloured by the clone kind.
// `showFileInChildren` is true only for root mode, where no file
// ancestor implies the file.
export class KindGroupNode extends GroupNode {
  constructor(
    readonly kind: ClusterKind,
    clusters: ReportCluster[],
    showFileInChildren = false,
    readonly excluded = false,
  ) {
    super(
      kindTitle(kind),
      clusters,
      "deslop.kindGroup",
      showFileInChildren,
      kindIcon(kind, excluded),
      // [METRICS-TOTAL-COUNTED] A kind the total does not count starts
      // collapsed — the default view leads with the kinds that count.
      excluded
        ? vscode.TreeItemCollapsibleState.Collapsed
        : vscode.TreeItemCollapsibleState.Expanded,
    );
    if (excluded) this.description = NOT_COUNTED_MARKER;
    const counted = excluded ? NOT_COUNTED_TOOLTIP : COUNTED_TOOLTIP;
    this.tooltip = new vscode.MarkdownString(`**${kindTitle(kind)}** — ${kindTaxonomy(kind)}\n\n*${counted}*`);
  }
}

// [VSIX-TOP-OFFENDERS-FOLDER-MODE] Folder row in folder mode. Children
// are pre-built (sub-folders and FileNodes) so the provider returns
// `node.children` directly. `label` is the compressed segment chain.
export class FolderNode extends vscode.TreeItem {
  constructor(
    readonly folderPath: string,
    label: string,
    readonly children: Node[],
    worstMass: number,
    fileCount: number,
    hasClones = true,
  ) {
    super(label, vscode.TreeItemCollapsibleState.Collapsed);
    const noun = fileCount === 1 ? FILE_NODE_KIND : "files";
    this.description = hasClones ? `worst mass ${formatMass(worstMass)} · ${fileCount} ${noun}` : INFORMATIONAL_FINDING;
    this.contextValue = "deslop.folderGroup";
    this.iconPath = vscode.ThemeIcon.Folder;
    this.tooltip = hasClones ? pathRollupTooltip(
      folderPath,
      `${fileCount} ${noun} with duplication`,
      worstMass,
    ) : new vscode.MarkdownString(INFORMATIONAL_FINDING);
    this.accessibilityInformation = {
      label: `${label}, ${fileCount} ${noun}. ${hasClones ? "" : INFORMATIONAL_FINDING}`,
      role: TREE_ITEM_ROLE,
    };
  }
}

// The one percentage formatter lives in the vscode-free `types` layer so
// the webviews share it ([METRICS-REPO]). Re-exported here because every
// existing tree-side import reads it from this module.
export { formatPercent };

// [VSIX-METRICS-PANEL] Headline row of the Duplication panel: the
// repo-wide duplication percentage plus the configured duplication gate
// (always shown when a gate exists, breached or not). Activating it opens
// the report webview ([VSIX-METRICS-REPORT]).
export class MetricsHeadlineNode extends vscode.TreeItem {
  constructor(percent: number, detail: string, status: ThresholdStatus) {
    super(`${formatPercent(percent)} duplicated`, vscode.TreeItemCollapsibleState.None);
    this.description = status.configured ? `${detail} · ${status.label}` : detail;
    this.contextValue = "deslop.metricsHeadline";
    this.iconPath = new vscode.ThemeIcon(
      status.breached ? "warning" : "graph",
      status.breached ? new vscode.ThemeColor("errorForeground") : undefined,
    );
    this.tooltip = new vscode.MarkdownString(
      `**${formatPercent(percent)} of analysed lines are duplicated.**\n\n${detail}\n\n` +
        (status.configured ? `${status.label}\n\n` : "") +
        "Open the full duplication report for the per-folder and per-file breakdown.",
    );
    this.command = {
      command: "deslop.openDuplicationReport",
      title: "Open duplication report",
    };
  }
}

// [VSIX-METRICS-PANEL] Folder row in the Duplication panel. `percent`
// is the exact rollup over every file beneath it. Children are the
// dup-bearing sub-folders and files.
export class FolderMetricNode extends vscode.TreeItem {
  constructor(
    readonly folderPath: string,
    label: string,
    readonly children: Node[],
    percent: number,
    analysedLoc: number,
    duplicatedLoc: number,
  ) {
    super(label, vscode.TreeItemCollapsibleState.Collapsed);
    this.description = `${formatPercent(percent)} duplicated`;
    this.contextValue = "deslop.folderMetric";
    this.iconPath = vscode.ThemeIcon.Folder;
    this.tooltip = new vscode.MarkdownString(
      `\`${folderPath}\`\n\n${formatPercent(percent)} duplicated · ${duplicatedLoc} / ${analysedLoc} LOC`,
    );
    this.accessibilityInformation = {
      label: `${label}, ${formatPercent(percent)} duplicated`,
      role: TREE_ITEM_ROLE,
    };
  }
}

// [VSIX-METRICS-PANEL] File row in the Duplication panel. Activating it
// opens the file.
export class FileMetricNode extends vscode.TreeItem {
  constructor(readonly metric: FileMetric) {
    super(baseName(displayPath(metric.path)), vscode.TreeItemCollapsibleState.None);
    this.description = `${formatPercent(metric.duplication_percent)} · ${metric.duplicated_loc}/${metric.analysed_loc} LOC`;
    this.contextValue = "deslop.fileMetric";
    this.iconPath = languageIcon(languageForPath(metric.path, metric.language));
    // `metric.path` is rendered relative to the scan root by the engine, so
    // it must be resolved against the workspace before it names a file on
    // disk — otherwise the row opens a phantom path at the filesystem root
    // ([Deslop#328]).
    const fileUri = vscode.Uri.file(resolveWorkspacePath(metric.path));
    this.resourceUri = fileUri;
    this.tooltip = new vscode.MarkdownString(
      `\`${metric.path}\`\n\n` +
        `${formatPercent(metric.duplication_percent)} duplicated · ${metric.duplicated_loc} / ${metric.analysed_loc} LOC`,
    );
    this.command = {
      command: "vscode.open",
      title: "Open file",
      arguments: [fileUri],
    };
  }
}

export class SessionFieldNode extends vscode.TreeItem {
  constructor(label: string, value: string, commandId?: string) {
    super(label, vscode.TreeItemCollapsibleState.None);
    this.description = value;
    if (commandId) {
      this.command = { command: commandId, title: label };
    }
  }
}

export class StatusNode extends vscode.TreeItem {
  constructor(
    message: string,
    kind: StatusKind,
    tooltip?: string,
    iconId?: string,
  ) {
    super(message, vscode.TreeItemCollapsibleState.None);
    this.contextValue = `${STATUS_CONTEXT_PREFIX}${kind}`;
    if (kind === "error") {
      this.iconPath = new vscode.ThemeIcon(
        iconId ?? ERROR_ICON_ID,
        new vscode.ThemeColor(ERROR_FOREGROUND_COLOR),
      );
      this.command = {
        command: REVEAL_LOG_COMMAND,
        title: REVEAL_LOG_TITLE,
      };
    } else if (iconId) {
      this.iconPath = new vscode.ThemeIcon(iconId);
    }
    if (tooltip) this.tooltip = tooltip;
  }
}
