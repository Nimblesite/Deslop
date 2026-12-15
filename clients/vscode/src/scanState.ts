// [VSIX-SCAN-STATE] [VSIX-SCAN-STATE-UPDATING] [VSIX-STATUS-BAR]
// Pure, vscode-free presentation of the server's scan state. Every VSIX
// surface — tree providers, status bar, and webviews — reads from this single
// module so labels and icons can never drift or show an update as a full scan.

import type { AnalysisPass, AnalysisState } from "./types/wire-generated";

/** Closed client scan-state union driven exclusively by `deslop/analysisState`. */
export type LifecyclePhase =
  | { kind: "starting" }
  | { kind: "fullScan" }
  | { kind: "updating"; changedFiles: number | null }
  | { kind: "ready" }
  | { kind: "failed"; message: string };

export type StatusKind = "busy" | "error" | "info";

export interface ScanStatePresentation {
  readonly label: string;
  readonly iconId: string;
  readonly kind: StatusKind;
}

export const SYNC_SPIN_ICON_ID = "sync~spin";
export const UPDATING_ICON_ID = "arrow-circle-up";
export const ERROR_ICON_ID = "error";

export const BUSY_STATUS_KIND: StatusKind = "busy";
export const ERROR_STATUS_KIND: StatusKind = "error";
export const INFO_STATUS_KIND: StatusKind = "info";

export const STARTING_LABEL = "Starting…";
export const FULL_SCAN_LABEL = "Scanning workspace…";
export const UPDATING_LABEL = "Updating results…";
export const STOPPED_PREFIX = "Stopped: ";
/** [VSIX-SCAN-STATE] The server is idle, but its report has not landed here yet. */
export const WAITING_LABEL = "Waiting for results…";

const UPDATING_PREFIX = "Updating results";
const SINGLE_FILE_COUNT = 1;
const ZERO_FILES = 0;
const FILE_SINGULAR = "file";
const FILE_PLURAL = "files";
const CHANGED_SUFFIX = "changed…";
const MIDDLE_DOT = " · ";
const DEDUP_PREFIX = "dedup";
const STARTING_STATUS_WORD = "starting…";
const SCANNING_WORKSPACE_WORDS = "scanning workspace…";
const UPDATING_WORD = "updating";
const ELLIPSIS = "…";

const FULL_SCAN_PASS = "full_scan" as const;
const UPDATE_PASS = "update" as const;
const RUNNING_WIRE_STATE = "running" as const;
const IDLE_WIRE_STATE = "idle" as const;
const ERRORED_WIRE_STATE = "errored" as const;

/** [VSIX-STATUS-BAR] Full-scan status-bar text (replaces the findings count). */
export const STATUS_BAR_FULL_SCAN = `$(${SYNC_SPIN_ICON_ID}) ${DEDUP_PREFIX} ${SCANNING_WORKSPACE_WORDS}`;

/** [VSIX-STATUS-BAR] Starting status-bar text before the server announces a pass kind. */
export const STATUS_BAR_STARTING = `$(${SYNC_SPIN_ICON_ID}) ${DEDUP_PREFIX} ${STARTING_STATUS_WORD}`;

/** [VSIX-STATUS-BAR] Update suffix appended when the server has not reported a file count. */
export const STATUS_BAR_UPDATING_SUFFIX = `${MIDDLE_DOT}$(${UPDATING_ICON_ID}) ${UPDATING_WORD}`;

/** [VSIX-STATUS-BAR] Idle status-bar text when no report is loaded. */
export const STATUS_BAR_IDLE = DEDUP_PREFIX;

function fileCountPhrase(count: number): string {
  const noun = count === SINGLE_FILE_COUNT ? FILE_SINGULAR : FILE_PLURAL;
  return `${count} ${noun}`;
}

function updatingLabel(changedFiles: number | null): string {
  if (changedFiles === null || changedFiles <= ZERO_FILES) return UPDATING_LABEL;
  return `${UPDATING_PREFIX}${MIDDLE_DOT}${fileCountPhrase(changedFiles)} ${CHANGED_SUFFIX}`;
}

function statusBarUpdatingWithoutBase(changedFiles: number | null): string {
  const prefix = `$(${UPDATING_ICON_ID}) ${DEDUP_PREFIX} ${UPDATING_WORD}`;
  if (changedFiles === null || changedFiles <= ZERO_FILES) return `${prefix}${ELLIPSIS}`;
  return `${prefix} ${fileCountPhrase(changedFiles)}`;
}

function runningPhase(
  pass: AnalysisPass,
  changedFiles: number | null | undefined,
): LifecyclePhase | null {
  switch (pass) {
    case FULL_SCAN_PASS:
      return { kind: "fullScan" };
    case UPDATE_PASS:
      return { kind: "updating", changedFiles: changedFiles ?? null };
  }
}

/**
 * [LIVE-PASS-KIND] [VSIX-SCAN-STATE] Maps the server's `deslop/analysisState`
 * payload onto the closed client `LifecyclePhase` union. Treats JSON `null`
 * and `undefined` `changed_files` alike.
 */
export function lifecycleFromAnalysisState(state: AnalysisState): LifecyclePhase | null {
  if (typeof state !== "object" || state === null) return null;
  switch (state.state) {
    case RUNNING_WIRE_STATE:
      return runningPhase(state.pass, state.changed_files);
    case IDLE_WIRE_STATE:
      return { kind: "ready" };
    case ERRORED_WIRE_STATE:
      return { kind: "failed", message: state.message };
  }
}

/**
 * [VSIX-SCAN-STATE] [VSIX-SCAN-STATE-UPDATING] Returns the exact label,
 * codicon id, and status kind for `state`, or `null` when `ready`.
 */
export function scanStatePresentation(
  state: LifecyclePhase,
  _frame?: number,
): ScanStatePresentation | null {
  switch (state.kind) {
    case "starting":
      return { label: STARTING_LABEL, iconId: SYNC_SPIN_ICON_ID, kind: BUSY_STATUS_KIND };
    case "fullScan":
      return { label: FULL_SCAN_LABEL, iconId: SYNC_SPIN_ICON_ID, kind: BUSY_STATUS_KIND };
    case "updating":
      return {
        label: updatingLabel(state.changedFiles),
        iconId: UPDATING_ICON_ID,
        kind: BUSY_STATUS_KIND,
      };
    case "failed":
      return {
        label: `${STOPPED_PREFIX}${state.message}`,
        iconId: ERROR_ICON_ID,
        kind: ERROR_STATUS_KIND,
      };
    case "ready":
      return null;
  }
}

/**
 * [VSIX-STATUS-BAR] Suffix appended to the findings summary during an update.
 * Never carries a spinner or scanning wording.
 */
export function statusBarUpdateSuffix(changedFiles: number | null): string {
  if (changedFiles === null || changedFiles <= ZERO_FILES) return STATUS_BAR_UPDATING_SUFFIX;
  return `${STATUS_BAR_UPDATING_SUFFIX} ${fileCountPhrase(changedFiles)}`;
}

/**
 * [VSIX-STATUS-BAR] Renders status-bar item text from the shared scan state:
 * a full scan replaces the item; an update keeps `baseText` intact and appends
 * the static update suffix.
 */
export function statusBarScanText(state: LifecyclePhase, baseText: string | null): string {
  switch (state.kind) {
    case "fullScan":
      return STATUS_BAR_FULL_SCAN;
    case "starting":
      return baseText === null
        ? STATUS_BAR_STARTING
        : `${baseText}${MIDDLE_DOT}$(${SYNC_SPIN_ICON_ID}) ${STARTING_STATUS_WORD}`;
    case "updating":
      return baseText === null
        ? statusBarUpdatingWithoutBase(state.changedFiles)
        : `${baseText}${statusBarUpdateSuffix(state.changedFiles)}`;
    case "failed":
      return `$(${ERROR_ICON_ID}) ${DEDUP_PREFIX} ${STOPPED_PREFIX}${state.message}`;
    case "ready":
      return baseText ?? STATUS_BAR_IDLE;
  }
}
